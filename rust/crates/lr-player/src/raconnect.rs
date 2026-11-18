//! Connexion du compte RetroAchievements dans les émulateurs installés (port de lib/raconnect.js).
//!
//! On se connecte une fois avec le pseudo et le mot de passe : RetroAchievements renvoie un jeton de
//! connexion, celui que chaque émulateur garde après s'être connecté lui-même. Le mot de passe n'est
//! jamais enregistré ; le jeton est gardé chiffré par Windows (trait `Protect`, `DpapiProtect` dans l'appli).
//!
//! Le jeton est ensuite écrit dans le fichier de réglages de chaque émulateur compatible, au format de
//! cet émulateur (vérifié dans leur code source). Comme pour la liste de jeux : on ne crée jamais le
//! fichier principal d'un émulateur jamais ouvert (il sera connecté plus tard, voir sync_all), on n'écrit
//! pas pendant qu'il tourne, et l'ancien fichier est gardé en « .bak-launcher ».
//!
//! Le jeton enregistré par la version Electron (safeStorage) n'est pas lisible ici : `status()` répond alors
//! « non connecté » et il suffit de se reconnecter.

use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes::Aes128;
use anyhow::{anyhow, bail, Result};
use base64::Engine;
use lr_base::profiles::profile_for_exe;
use lr_base::{Emulator, Store};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use crate::gamelists::{self, append_to_section, key_re, section_of, split_lines};
use crate::util::{self, appdata};

pub const LOGIN_URL: &str = "https://retroachievements.org/dorequest.php";
const USER_AGENT: &str = "LauncherROM/1.0";
const B64: base64::engine::GeneralPurpose = base64::engine::general_purpose::STANDARD;

fn unix() -> String {
    (util::now_ms() / 1000).to_string()
}

// ---------- INI ----------

/// Valeur d'une clé dans une section ("" si absente).
pub fn ini_get(text: &str, section: &str, key: &str) -> String {
    let (_, lines) = split_lines(text);
    let Some((s, e)) = section_of(&lines, section) else { return String::new() };
    let re = key_re(key);
    lines[s + 1..e].iter().find_map(|l| re.captures(l).map(|m| m[1].to_string())).unwrap_or_default()
}

/// Remplace ou ajoute des clés dans une section (créée si absente).
pub fn ini_set(text: &str, section: &str, values: &[(&str, String)]) -> String {
    let (eol, mut lines) = split_lines(text);
    let mut missing = Vec::new();
    for (key, value) in values {
        let re = key_re(key);
        let at = section_of(&lines, section).and_then(|(s, e)| (s + 1..e).find(|&i| re.is_match(&lines[i])));
        match at {
            Some(i) => lines[i] = format!("{key} = {value}"),
            None => missing.push(format!("{key} = {value}")),
        }
    }
    if !missing.is_empty() {
        append_to_section(&mut lines, section, missing);
    }
    lines.join(eol)
}

// RetroArch (retroarch.cfg) : pas de sections, valeurs entre guillemets
fn cfg_re(key: &str) -> Regex {
    Regex::new(&format!(r#"^\s*{}\s*=\s*"?(.*?)"?\s*$"#, regex::escape(key))).unwrap()
}
pub fn cfg_get(text: &str, key: &str) -> String {
    let re = cfg_re(key);
    split_lines(text).1.iter().find_map(|l| re.captures(l).map(|m| m[1].to_string())).unwrap_or_default()
}
pub fn cfg_set(text: &str, values: &[(&str, String)]) -> String {
    let (eol, mut lines) = split_lines(text);
    for (key, value) in values {
        let line = format!("{key} = \"{value}\"");
        let re = cfg_re(key);
        match lines.iter().position(|l| re.is_match(l)) {
            Some(i) => lines[i] = line,
            None => {
                while lines.last().is_some_and(|l| l.trim().is_empty()) {
                    lines.pop();
                }
                lines.push(line);
                lines.push(String::new());
            }
        }
    }
    lines.join(eol)
}

// ---------- DuckStation : jeton chiffré (copie exacte de Achievements::EncryptLoginToken) ----------
// Clé = SHA-256(identifiant de la machine + pseudo) puis 100 tours de SHA-256 ; AES-128-CBC
// (clé = 16 premiers octets, IV = 16 suivants), complété par des zéros, en base64.
// En mode portable (cas des installations du launcher), l'identifiant de la machine n'est pas utilisé.

/// Identifiant de la machine (registre HKLM\SOFTWARE\Microsoft\Cryptography\MachineGuid).
pub fn machine_guid() -> String {
    static GUID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"MachineGuid\s+REG_SZ\s+(\S+)").unwrap());
    let mut cmd = std::process::Command::new("reg");
    cmd.args(["query", r"HKLM\SOFTWARE\Microsoft\Cryptography", "/v", "MachineGuid"]);
    match util::hidden(&mut cmd).output() {
        Ok(out) => GUID.captures(&String::from_utf8_lossy(&out.stdout)).map(|m| m[1].to_string()).unwrap_or_default(),
        Err(_) => String::new(),
    }
}

/// Fournit l'identifiant de la machine (remplaçable dans les tests).
pub type GuidFn = Arc<dyn Fn() -> String + Send + Sync>;

fn duckstation_key(user: &str, portable: bool, guid: Option<&GuidFn>) -> [u8; 32] {
    let mut h = Sha256::new();
    let g = if portable {
        String::new()
    } else {
        match guid {
            Some(f) => f(),
            None => machine_guid(),
        }
    };
    if !g.is_empty() {
        // RegGetValueA compte le zéro final
        h.update(g.chars().map(|c| c as u32 as u8).collect::<Vec<u8>>());
        h.update([0u8]);
    }
    h.update(user.as_bytes());
    let mut key: [u8; 32] = h.finalize().into();
    for _ in 0..100 {
        key = Sha256::digest(key).into();
    }
    key
}

pub fn duckstation_encrypt(token: &str, user: &str, portable: bool, guid: Option<&GuidFn>) -> String {
    let key = duckstation_key(user, portable, guid);
    let cipher = Aes128::new(key[..16].into());
    let mut data = token.as_bytes().to_vec();
    data.resize(data.len().div_ceil(16) * 16, 0);
    let mut prev: [u8; 16] = key[16..].try_into().unwrap();
    for block in data.as_chunks_mut::<16>().0 {
        for (b, p) in block.iter_mut().zip(prev.iter()) {
            *b ^= p;
        }
        cipher.encrypt_block(block.into());
        prev.copy_from_slice(block);
    }
    B64.encode(data)
}

pub fn duckstation_decrypt(enc: &str, user: &str, portable: bool, guid: Option<&GuidFn>) -> Result<String> {
    let key = duckstation_key(user, portable, guid);
    let cipher = Aes128::new(key[..16].into());
    let mut data = B64.decode(enc.trim())?;
    if data.len() % 16 != 0 {
        bail!("jeton DuckStation invalide");
    }
    let mut prev: [u8; 16] = key[16..].try_into().unwrap();
    for block in data.as_chunks_mut::<16>().0 {
        let saved: [u8; 16] = *block;
        cipher.decrypt_block(block.into());
        for (b, p) in block.iter_mut().zip(prev.iter()) {
            *b ^= p;
        }
        prev = saved;
    }
    while data.last() == Some(&0) {
        data.pop();
    }
    Ok(String::from_utf8_lossy(&data).into_owned())
}

// ---------- Chiffrement du jeton dans config.json ----------

/// Chiffre / déchiffre le jeton gardé dans config.raLogin.token.
pub trait Protect: Send + Sync {
    fn encrypt(&self, plain: &str) -> Result<String>;
    fn decrypt(&self, encrypted: &str) -> Result<String>;
}

/// Chiffrement Windows (DPAPI, lié au compte Windows) : « dpapi:<base64> ».
/// Un jeton écrit par Electron (safeStorage) n'a pas ce préfixe : il est refusé (il faudra se reconnecter).
pub struct DpapiProtect;

const DPAPI_PREFIX: &str = "dpapi:";

#[cfg(windows)]
mod dpapi {
    use anyhow::{bail, Result};
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};

    fn run(data: &[u8], protect: bool) -> Result<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
        let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
        // SAFETY : tampons valides pendant l'appel ; la sortie allouée par Windows est libérée par LocalFree.
        let ok = unsafe {
            if protect {
                CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            } else {
                CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
            }
        };
        if ok == 0 || out.pbData.is_null() {
            bail!("Chiffrement Windows indisponible.");
        }
        let bytes = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
        unsafe { LocalFree(out.pbData as _) };
        Ok(bytes)
    }
    pub fn protect(data: &[u8]) -> Result<Vec<u8>> {
        run(data, true)
    }
    pub fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
        run(data, false)
    }
}

impl Protect for DpapiProtect {
    fn encrypt(&self, plain: &str) -> Result<String> {
        #[cfg(windows)]
        {
            Ok(format!("{DPAPI_PREFIX}{}", B64.encode(dpapi::protect(plain.as_bytes())?)))
        }
        #[cfg(not(windows))]
        {
            let _ = plain;
            bail!("Chiffrement Windows indisponible.")
        }
    }
    fn decrypt(&self, encrypted: &str) -> Result<String> {
        let Some(b) = encrypted.strip_prefix(DPAPI_PREFIX) else {
            bail!("Jeton enregistré par l'ancienne version du launcher : reconnecte-toi.");
        };
        #[cfg(windows)]
        {
            Ok(String::from_utf8(dpapi::unprotect(&B64.decode(b)?)?)?)
        }
        #[cfg(not(windows))]
        {
            let _ = b;
            bail!("Chiffrement Windows indisponible.")
        }
    }
}

// ---------- Émulateurs compatibles ----------

/// Compte en clair, et ce que l'écriture doit savoir.
#[derive(Clone)]
pub struct Account {
    pub user: String,
    pub token: String,
}

struct WriteCtx<'a> {
    user: &'a str,
    token: &'a str,
    portable: bool,
    guid: Option<&'a GuidFn>,
}

/// file(emu) : fichier à modifier (None si l'émulateur n'a jamais été ouvert)
/// user(text) : pseudo déjà connecté ; has_token(text, file) : un jeton est-il déjà là ?
/// write(text, compte) : nouveau texte ; extra(file, compte) : fichiers annexes
struct Spec {
    file: fn(&Emulator) -> Option<PathBuf>,
    create: bool,
    user: fn(&str) -> String,
    has_token: fn(&str, &Path) -> bool,
    write: fn(&str, &WriteCtx) -> String,
    extra: Option<fn(&Path, &Account) -> Result<()>>,
}

fn spec(name: &str) -> Option<Spec> {
    Some(match name {
        "RetroArch" => Spec {
            file: |emu| {
                [util::dirname(Path::new(&emu.exe)).join("retroarch.cfg"), appdata().join("RetroArch").join("retroarch.cfg")]
                    .into_iter()
                    .find(|f| f.exists())
            },
            create: false,
            user: |t| cfg_get(t, "cheevos_username"),
            has_token: |t, _| !cfg_get(t, "cheevos_token").is_empty(),
            write: |t, a| {
                cfg_set(
                    t,
                    &[("cheevos_enable", "true".into()), ("cheevos_username", a.user.into()), ("cheevos_token", a.token.into()), ("cheevos_password", String::new())],
                )
            },
            extra: None,
        },
        "DuckStation" => Spec {
            file: gamelists::settings_file,
            create: false,
            user: |t| ini_get(t, "Cheevos", "Username"),
            has_token: |t, _| !ini_get(t, "Cheevos", "Token").is_empty(),
            write: |t, a| {
                ini_set(
                    t,
                    "Cheevos",
                    &[
                        ("Enabled", "true".into()),
                        ("Username", a.user.into()),
                        ("Token", duckstation_encrypt(a.token, a.user, a.portable, a.guid)),
                        ("LoginTimestamp", unix()),
                    ],
                )
            },
            extra: None,
        },
        // PCSX2 déplace lui-même un jeton trouvé dans PCSX2.ini vers son fichier de secrets au démarrage
        "PCSX2" => Spec {
            file: gamelists::settings_file,
            create: false,
            user: |t| ini_get(t, "Achievements", "Username"),
            has_token: |t, _| !ini_get(t, "Achievements", "Token").is_empty() || !ini_get(t, "Achievements", "LoginTimestamp").is_empty(),
            write: |t, a| {
                ini_set(t, "Achievements", &[("Enabled", "true".into()), ("Username", a.user.into()), ("Token", a.token.into()), ("LoginTimestamp", unix())])
            },
            extra: None,
        },
        // Dolphin : fichier à part, RetroAchievements.ini, à côté de Dolphin.ini (créé s'il manque)
        "Dolphin" => Spec {
            file: |emu| gamelists::settings_file(emu).map(|main| util::dirname(&main).join("RetroAchievements.ini")),
            create: true,
            user: |t| ini_get(t, "Achievements", "Username"),
            has_token: |t, _| !ini_get(t, "Achievements", "ApiToken").is_empty(),
            write: |t, a| ini_set(t, "Achievements", &[("Enabled", "True".into()), ("Username", a.user.into()), ("ApiToken", a.token.into())]),
            extra: None,
        },
        // PPSSPP : pseudo dans ppsspp.ini, jeton dans ppsspp_retroachievements.dat à côté
        "PPSSPP" => Spec {
            file: gamelists::settings_file,
            create: false,
            user: |t| ini_get(t, "Achievements", "AchievementsUserName"),
            has_token: |_, file| fs::metadata(util::dirname(file).join("ppsspp_retroachievements.dat")).is_ok_and(|m| m.len() > 0),
            write: |t, a| ini_set(t, "Achievements", &[("AchievementsEnable", "True".into()), ("AchievementsUserName", a.user.into())]),
            extra: Some(|file, a| Ok(fs::write(util::dirname(file).join("ppsspp_retroachievements.dat"), &a.token)?)),
        },
        "Flycast" => Spec {
            file: gamelists::settings_file,
            create: false,
            user: |t| ini_get(t, "achievements", "UserName"),
            has_token: |t, _| !ini_get(t, "achievements", "Token").is_empty(),
            write: |t, a| ini_set(t, "achievements", &[("Enabled", "yes".into()), ("UserName", a.user.into()), ("Token", a.token.into())]),
            extra: None,
        },
        _ => return None,
    })
}

fn spec_of(emu: &Emulator) -> Option<Spec> {
    profile_for_exe(&emu.exe).and_then(|p| spec(p.name))
}

/// L'émulateur sait-il recevoir le compte ?
pub fn supports(emu: &Emulator) -> bool {
    spec_of(emu).is_some()
}

/// Résultat pour un émulateur : status = connected | already | noconfig | running | unsupported | error.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ConnectResult {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ConnectResult {
    fn of(status: &str) -> Self {
        Self { status: status.into(), error: None }
    }
}

/// Connecte un émulateur au compte.
pub fn connect_emulator(emu: &Emulator, account: &Account, running: &dyn Fn(&str) -> bool, guid: Option<&GuidFn>) -> ConnectResult {
    let Some(spec) = spec_of(emu) else { return ConnectResult::of("unsupported") };
    let r: Result<ConnectResult> = (|| {
        let Some(file) = (spec.file)(emu) else { return Ok(ConnectResult::of("noconfig")) };
        let exists = file.exists();
        if !exists && !spec.create {
            return Ok(ConnectResult::of("noconfig"));
        }
        let text = if exists { String::from_utf8_lossy(&fs::read(&file)?).into_owned() } else { String::new() };
        // Déjà connecté à ce compte (par le launcher ou dans l'émulateur) : on n'y touche pas
        if exists && (spec.user)(&text).to_lowercase() == account.user.to_lowercase() && (spec.has_token)(&text, &file) {
            return Ok(ConnectResult::of("already"));
        }
        if running(&emu.exe) {
            return Ok(ConnectResult::of("running"));
        }
        // DuckStation : clé différente en mode portable (réglages à côté de l'exécutable)
        let portable = util::same_path(&util::lossy(&util::dirname(&file)), &util::lossy(&util::dirname(Path::new(&emu.exe))));
        let next = (spec.write)(&text, &WriteCtx { user: &account.user, token: &account.token, portable, guid });
        let with = |suffix: &str| {
            let mut s = file.clone().into_os_string();
            s.push(suffix);
            PathBuf::from(s)
        };
        if exists {
            fs::copy(&file, with(".bak-launcher"))?;
        }
        fs::write(with(".tmp-launcher"), next)?;
        fs::rename(with(".tmp-launcher"), &file)?;
        if let Some(extra) = spec.extra {
            extra(&file, account)?;
        }
        Ok(ConnectResult::of("connected"))
    })();
    r.unwrap_or_else(|e| ConnectResult { status: "error".into(), error: Some(e.to_string()) })
}

/// Un émulateur dans la réponse de sync_all : `{ id, name, status, error? }`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct EmulatorConnect {
    pub id: String,
    pub name: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `ra:connectStatus` sans la liste : `{ user, connected }`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct RaStatus {
    pub user: String,
    pub connected: bool,
}

/// Réponse de `login` : `{ ok, error?, user?, emulators? }`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct LoginResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emulators: Option<Vec<EmulatorConnect>>,
}

impl LoginResult {
    fn fail(e: impl Into<String>) -> Self {
        Self { ok: false, error: Some(e.into()), ..Default::default() }
    }
}

/// Réponse HTTP du site : statut et JSON (None si la réponse n'en est pas).
pub struct FetchReply {
    pub status: u16,
    pub json: Option<Value>,
}

/// Envoie un POST (adresse, corps application/x-www-form-urlencoded).
pub type FetchFn = Arc<dyn Fn(&str, &str) -> Result<FetchReply> + Send + Sync>;
pub type RunningFn = Arc<dyn Fn(&str) -> bool + Send + Sync>;

fn http_post(url: &str, body: &str) -> Result<FetchReply> {
    let agent: ureq::Agent = ureq::Agent::config_builder().http_status_as_error(false).build().into();
    let mut res = agent
        .post(url)
        .header("Content-Type", "application/x-www-form-urlencoded")
        .header("User-Agent", USER_AGENT)
        .send(body)
        .map_err(|e| anyhow!("{e}"))?;
    let status = res.status().as_u16();
    let json = res.body_mut().read_json::<Value>().ok();
    Ok(FetchReply { status, json })
}

/// Compte RetroAchievements des émulateurs, rangé dans config.raLogin = { user, token (chiffré) }.
pub struct RaConnect {
    store: Store,
    protect: Arc<dyn Protect>,
    fetch: FetchFn,
    running: RunningFn,
    guid: Option<GuidFn>,
}

impl RaConnect {
    pub fn new(store: Store, protect: Arc<dyn Protect>) -> Self {
        Self { store, protect, fetch: Arc::new(http_post), running: Arc::new(gamelists::is_running), guid: None }
    }
    /// Remplace l'accès réseau (tests).
    pub fn with_fetch(mut self, fetch: FetchFn) -> Self {
        self.fetch = fetch;
        self
    }
    /// Remplace le test « l'émulateur tourne-t-il ? » (tests).
    pub fn with_running(mut self, running: RunningFn) -> Self {
        self.running = running;
        self
    }
    /// Remplace l'identifiant de la machine (tests).
    pub fn with_guid(mut self, guid: GuidFn) -> Self {
        self.guid = Some(guid);
        self
    }

    fn login_data(&self) -> (String, String) {
        let l = self.store.raw("raLogin").unwrap_or(Value::Null);
        let get = |k: &str| l.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        (get("user"), get("token"))
    }

    fn account(&self) -> Option<Account> {
        let (user, token) = self.login_data();
        if user.is_empty() || token.is_empty() {
            return None;
        }
        // jeton illisible (autre compte Windows, ancienne version...) : il faudra se reconnecter
        self.protect.decrypt(&token).ok().map(|token| Account { user, token })
    }

    pub fn supports(&self, emu: &Emulator) -> bool {
        supports(emu)
    }

    /// Connecte chaque émulateur (un seul passage par exécutable : RetroArch a une entrée par cœur).
    /// `emulators` : None = ceux de la config.
    pub fn sync_all(&self, emulators: Option<&[Emulator]>) -> Vec<EmulatorConnect> {
        let Some(a) = self.account() else { return vec![] };
        let owned: Vec<Emulator>;
        let list = match emulators {
            Some(l) => l,
            None => {
                owned = self.store.get("emulators").unwrap_or_default();
                &owned
            }
        };
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for emu in list {
            if emu.exe.is_empty() || !supports(emu) || !seen.insert(emu.exe.to_lowercase()) {
                continue;
            }
            let name = profile_for_exe(&emu.exe).map(|p| p.name.to_string()).unwrap_or_default();
            let r = connect_emulator(emu, &a, &*self.running, self.guid.as_ref());
            out.push(EmulatorConnect { id: emu.id.clone(), name, status: r.status, error: r.error });
        }
        out
    }

    /// Connecte un seul émulateur (avant de lancer un jeu, après un ajout). None : pas de compte ou pas compatible.
    pub fn sync(&self, emu: &Emulator) -> Option<ConnectResult> {
        let a = self.account()?;
        supports(emu).then(|| connect_emulator(emu, &a, &*self.running, self.guid.as_ref()))
    }

    pub fn status(&self) -> RaStatus {
        RaStatus { user: self.login_data().0, connected: self.account().is_some() }
    }

    /// Pseudo + mot de passe -> jeton (le mot de passe n'est pas gardé), puis connexion des émulateurs.
    /// Bloquant (réseau) : à appeler hors du thread UI.
    pub fn login(&self, user: &str, password: &str) -> LoginResult {
        let u = user.trim();
        if u.is_empty() || password.is_empty() {
            return LoginResult::fail("Pseudo et mot de passe requis.");
        }
        let body = url::form_urlencoded::Serializer::new(String::new()).append_pair("r", "login2").append_pair("u", u).append_pair("p", password).finish();
        let res = match (self.fetch)(LOGIN_URL, &body) {
            Ok(r) => r,
            Err(e) => return LoginResult::fail(format!("RetroAchievements injoignable : {e}")),
        };
        let j = res.json.unwrap_or(Value::Null);
        let success = j.get("Success").is_some_and(|v| v.as_bool().unwrap_or(false));
        let token = j.get("Token").and_then(|v| v.as_str()).unwrap_or("");
        if !success || token.is_empty() {
            let err = j.get("Error").and_then(|v| v.as_str()).unwrap_or("");
            let refused = res.status == 401 || err.to_lowercase().contains("invalid user/password");
            return LoginResult::fail(if refused {
                "Pseudo ou mot de passe incorrect.".to_string()
            } else if !err.is_empty() {
                err.to_string()
            } else {
                format!("RetroAchievements a répondu {}.", res.status)
            });
        }
        let name = j.get("User").and_then(|v| v.as_str()).filter(|s| !s.is_empty()).unwrap_or(u).to_string();
        let enc = match self.protect.encrypt(token) {
            Ok(e) => e,
            Err(e) => return LoginResult::fail(e.to_string()),
        };
        self.store.update(json!({ "raLogin": { "user": name, "token": enc } }));
        LoginResult { ok: true, error: None, user: Some(name), emulators: Some(self.sync_all(None)) }
    }

    /// Oublie le compte dans le launcher (les émulateurs gardent leur propre connexion).
    pub fn logout(&self) {
        self.store.update(json!({ "raLogin": {} }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct FakeProtect;
    impl Protect for FakeProtect {
        fn encrypt(&self, s: &str) -> Result<String> {
            Ok(format!("chiffré:{}", hex::encode(s)))
        }
        fn decrypt(&self, s: &str) -> Result<String> {
            Ok(String::from_utf8(hex::decode(s.strip_prefix("chiffré:").ok_or_else(|| anyhow!("illisible"))?)?)?)
        }
    }

    const TOK: &str = "AbCdEf0123456789xyz";

    #[test]
    fn duckstation_jeton() {
        let enc = duckstation_encrypt(TOK, "Joueur", true, None);
        assert_eq!(B64.decode(&enc).unwrap().len(), 32);
        assert_eq!(duckstation_decrypt(&enc, "Joueur", true, None).unwrap(), TOK);
        assert_ne!(duckstation_decrypt(&enc, "Autre", true, None).unwrap_or_default(), TOK, "le pseudo sert de sel");
        let guid: GuidFn = Arc::new(|| "0f1e2d3c-aaaa-bbbb-cccc-0123456789ab".into());
        assert_ne!(duckstation_encrypt(TOK, "Joueur", false, Some(&guid)), enc, "hors mode portable, la machine compte aussi");
        assert_eq!(duckstation_decrypt(&duckstation_encrypt(TOK, "Joueur", false, Some(&guid)), "Joueur", false, Some(&guid)).unwrap(), TOK);
    }

    #[cfg(windows)]
    #[test]
    fn dpapi_aller_retour() {
        let p = DpapiProtect;
        let enc = p.encrypt(TOK).unwrap();
        assert!(enc.starts_with("dpapi:") && !enc.contains(TOK));
        assert_eq!(p.decrypt(&enc).unwrap(), TOK);
        // Jeton de la version Electron (safeStorage, « v10 » + AES-GCM en base64) : refusé proprement
        assert!(p.decrypt("djEwAAAAAAAAAAAAAAAAAAAAAAAA").is_err());
    }

    #[test]
    fn jeton_electron_illisible_non_connecte() {
        let store = Store::memory(json!({ "raLogin": { "user": "Joueur", "token": "djEwc2FmZVN0b3JhZ2U=" } }));
        let rc = RaConnect::new(store, Arc::new(DpapiProtect));
        assert_eq!(rc.status(), RaStatus { user: "Joueur".into(), connected: false });
        assert!(rc.sync_all(Some(&[])).is_empty());
    }

    // Port de test/smoke.js : compte RetroAchievements connecté dans les émulateurs
    #[test]
    fn connexion_des_emulateurs() {
        let tmp = tempfile::tempdir().unwrap();
        let _env = util::testenv::isolate(&tmp.path().join("home-ra"));
        let root = tmp.path().join("emus-ra");
        let touch = |p: &Path, c: &str| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, c).unwrap();
        };
        let mk = |dir: &str, exe: &str, files: &[(&str, &str)]| {
            touch(&root.join(dir).join(exe), "");
            for (f, c) in files {
                touch(&util::join_rel(&root.join(dir), f), c);
            }
            Emulator { id: dir.into(), name: dir.into(), exe: util::lossy(&root.join(dir).join(exe)), ..Default::default() }
        };
        let read = |dir: &str, f: &str| fs::read_to_string(util::join_rel(&root.join(dir), f)).unwrap();
        let mut emus = vec![
            mk("ra", "retroarch.exe", &[("retroarch.cfg", "video_fullscreen = \"false\"\ncheevos_enable = \"false\"\n")]),
            Emulator { id: "ra-2".into(), ..mk("ra", "retroarch.exe", &[]) },
            mk("duck", "duckstation-qt-x64-ReleaseLTCG.exe", &[("settings.ini", "[Main]\nA = 1\n\n[Cheevos]\nEnabled = false\n")]),
            mk("pcsx2", "pcsx2-qt.exe", &[("portable.ini", ""), ("inis/PCSX2.ini", "[UI]\nX = 1\n")]),
            mk("dolphin", "Dolphin.exe", &[("portable.txt", ""), ("User/Config/Dolphin.ini", "[General]\n")]),
            mk("ppsspp", "PPSSPPWindows64.exe", &[("memstick/PSP/SYSTEM/ppsspp.ini", "[General]\nA = 1\n")]),
            mk("flycast", "flycast.exe", &[("emu.cfg", "[config]\nrend.Resolution = 480\n")]),
            mk("cemu", "Cemu.exe", &[("portable/settings.xml", "<content/>")]),
        ];
        touch(&root.join("pcsx2b").join("pcsx2-qt.exe"), "");
        touch(&root.join("pcsx2b").join("portable.ini"), "");
        emus.push(Emulator { id: "pcsx2b".into(), exe: util::lossy(&root.join("pcsx2b").join("pcsx2-qt.exe")), ..Default::default() });

        let store = Store::memory(json!({ "emulators": emus }));
        let calls: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let c2 = calls.clone();
        let fetch: FetchFn = Arc::new(move |url, body| {
            c2.lock().unwrap().push((url.to_string(), body.to_string()));
            let p: std::collections::HashMap<String, String> = url::form_urlencoded::parse(body.as_bytes()).into_owned().collect();
            let ok = p["r"] == "login2" && p["u"].to_lowercase() == "joueur" && p["p"] == "secret";
            Ok(FetchReply {
                status: if ok { 200 } else { 401 },
                json: Some(if ok { json!({"Success": true, "User": "Joueur", "Token": TOK}) } else { json!({"Success": false, "Error": "Invalid user/password combination."}) }),
            })
        });
        let open: Arc<Mutex<String>> = Arc::default();
        let o2 = open.clone();
        let running: RunningFn = Arc::new(move |exe| {
            let o = o2.lock().unwrap();
            !o.is_empty() && exe.contains(o.as_str())
        });
        let rc = RaConnect::new(store.clone(), Arc::new(FakeProtect)).with_fetch(fetch).with_running(running);
        assert_eq!(rc.sync_all(None), vec![], "pas de compte : rien à faire");

        let bad = rc.login("joueur", "faux");
        assert!(!bad.ok);
        assert_eq!(bad.error.as_deref(), Some("Pseudo ou mot de passe incorrect."));
        assert!(!rc.status().connected);

        let r = rc.login("joueur", "secret");
        assert!(r.ok, "{r:?}");
        assert_eq!(r.user.as_deref(), Some("Joueur"), "pseudo tel que renvoyé par le site");
        assert!(!calls.lock().unwrap()[1].0.contains("secret"), "mot de passe dans le corps de la requête, pas dans l'adresse");
        let saved = serde_json::to_string(&store.snapshot()).unwrap();
        assert!(!saved.contains("secret"), "mot de passe jamais enregistré");
        assert!(!saved.contains(TOK) && store.raw("raLogin").unwrap()["token"].as_str().unwrap().starts_with("chiffré:"), "jeton enregistré chiffré");

        let st: std::collections::BTreeMap<String, String> = r.emulators.as_ref().unwrap().iter().map(|e| (e.id.clone(), e.status.clone())).collect();
        let want: std::collections::BTreeMap<String, String> = [
            ("ra", "connected"),
            ("duck", "connected"),
            ("pcsx2", "connected"),
            ("dolphin", "connected"),
            ("ppsspp", "connected"),
            ("flycast", "connected"),
            ("pcsx2b", "noconfig"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        assert_eq!(st, want);
        assert_eq!(r.emulators.as_ref().unwrap().iter().filter(|e| e.name == "RetroArch").count(), 1, "RetroArch une seule fois");

        let re = |p: &str, t: &str| assert!(Regex::new(p).unwrap().is_match(t), "{p} ne correspond pas à {t:?}");
        re(r#"video_fullscreen = "false"\ncheevos_enable = "true"\n[\s\S]*cheevos_username = "Joueur"\ncheevos_token = "AbCdEf0123456789xyz"\ncheevos_password = """#, &read("ra", "retroarch.cfg"));
        let duck = read("duck", "settings.ini");
        re(r"\[Cheevos\]\nEnabled = true\nUsername = Joueur\nToken = (\S+)\nLoginTimestamp = \d+", &duck);
        let tok = Regex::new(r"Token = (\S+)").unwrap().captures(&duck).unwrap()[1].to_string();
        assert_eq!(duckstation_decrypt(&tok, "Joueur", true, None).unwrap(), TOK, "DuckStation portable : relisible");
        re(r"\[Achievements\]\nEnabled = true\nUsername = Joueur\nToken = AbCdEf0123456789xyz\nLoginTimestamp = \d+", &read("pcsx2", "inis/PCSX2.ini"));
        assert_eq!(read("dolphin", "User/Config/RetroAchievements.ini"), "[Achievements]\nEnabled = True\nUsername = Joueur\nApiToken = AbCdEf0123456789xyz\n");
        re(r"\[Achievements\]\nAchievementsEnable = True\nAchievementsUserName = Joueur", &read("ppsspp", "memstick/PSP/SYSTEM/ppsspp.ini"));
        assert_eq!(read("ppsspp", "memstick/PSP/SYSTEM/ppsspp_retroachievements.dat"), TOK);
        re(r"\[achievements\]\nEnabled = yes\nUserName = Joueur\nToken = AbCdEf0123456789xyz", &read("flycast", "emu.cfg"));
        assert_eq!(read("duck", "settings.ini.bak-launcher"), "[Main]\nA = 1\n\n[Cheevos]\nEnabled = false\n", "ancien fichier gardé");
        assert_eq!(read("cemu", "portable/settings.xml"), "<content/>", "émulateur sans RetroAchievements : pas touché");

        // Deuxième passage : rien n'est réécrit
        let before = read("duck", "settings.ini");
        assert!(rc.sync_all(None).iter().all(|e| e.status == "already" || e.status == "noconfig"));
        assert_eq!(read("duck", "settings.ini"), before);

        // PCSX2 ouvert une première fois depuis : connecté au passage suivant, mais pas pendant qu'il tourne
        let last = emus.last().unwrap().clone();
        touch(&root.join("pcsx2b").join("inis").join("PCSX2.ini"), "[UI]\n");
        *open.lock().unwrap() = "pcsx2b".into();
        assert_eq!(rc.sync(&last).unwrap().status, "running");
        assert_eq!(read("pcsx2b", "inis/PCSX2.ini"), "[UI]\n");
        open.lock().unwrap().clear();
        assert_eq!(rc.sync(&last).unwrap().status, "connected");

        // Déjà connecté à ce compte dans l'émulateur lui-même : on n'y touche pas
        touch(&root.join("pcsx2b").join("inis").join("PCSX2.ini"), "[Achievements]\nUsername = joueur\nLoginTimestamp = 1\n");
        assert_eq!(rc.sync(&last).unwrap().status, "already");
        // Connecté à un autre compte : remplacé par le compte du launcher
        touch(&root.join("flycast").join("emu.cfg"), "[achievements]\nEnabled = yes\nUserName = Autre\nToken = zzz\n");
        let fly = emus.iter().find(|e| e.id == "flycast").unwrap();
        assert_eq!(rc.sync(fly).unwrap().status, "connected");
        re(r"UserName = Joueur\nToken = AbCdEf0123456789xyz", &read("flycast", "emu.cfg"));

        rc.logout();
        assert!(!rc.status().connected);
        assert_eq!(rc.sync(&emus[0]), None);
    }
}
