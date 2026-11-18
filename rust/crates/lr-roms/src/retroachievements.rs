//! Succès RetroAchievements d'un jeu, affichés dans sa page (port de lib/retroachievements.js).
//! Les succès se débloquent dans l'émulateur (à connecter à ton compte) : ici on ne fait que les lire.
//!
//! Le site identifie un jeu par l'empreinte (MD5) de la ROM, pas par son nom :
//!   1. on calcule l'empreinte pour les consoles à cartouche (voir hash_rom) ;
//!   2. on la cherche dans la liste des jeux de la console (API_GetGameList, gardée 7 jours sur disque) ;
//!   3. sinon on retombe sur le titre (même clé de titre que la base de jaquettes).
//!
//! Il faut le pseudo et la clé Web API du compte (retroachievements.org > Réglages > Clés).

use crate::gamecontent::official_title;
use crate::http::SharedHttp;
use crate::util::{extname, read_json, stem, system_clock, write_atomic, Clock};
use anyhow::{bail, Result};
use lr_base::titlematch::{deaccent, title_key};
use lr_base::{Game, Store};
use md5::{Digest, Md5};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

const API: &str = "https://retroachievements.org/API";
const MEDIA: &str = "https://media.retroachievements.org";
const LIST_TTL: i64 = 7 * 24 * 3600 * 1000;
const PROGRESS_TTL: i64 = 5 * 60 * 1000;
const MAX_HASH_BYTES: u64 = 128 * 1024 * 1024;

/// id de console du launcher -> id de console RetroAchievements.
pub fn ra_console(system: &str) -> Option<u32> {
    Some(match system {
        "megadrive" => 1,
        "n64" => 2,
        "snes" => 3,
        "gb" => 4,
        "gba" => 5,
        "gbc" => 6,
        "nes" => 7,
        "mastersystem" => 11,
        "gamegear" => 15,
        "ps1" => 12,
        "ps2" => 21,
        "psp" => 41,
        "nds" => 18,
        "dreamcast" => 40,
        "gamecube" => 16,
        "wii" => 19,
        _ => return None,
    })
}

fn md5_hex(parts: &[&[u8]]) -> String {
    let mut h = Md5::new();
    for p in parts {
        h.update(p);
    }
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

pub use crate::romid::n64_to_big_endian;

/// Nintendo DS : le site hache l'en-tête (0x160 octets), le code ARM9, le code ARM7 et l'icône (0xA00 octets).
fn hash_nds(file: &Path) -> Result<Option<String>> {
    if extname(&file.to_string_lossy()).to_lowercase() != ".nds" {
        return Ok(None);
    }
    let mut f = std::fs::File::open(file)?;
    let mut head = vec![0u8; 0x200];
    if f.read(&mut head)? < 0x200 {
        return Ok(None);
    }
    let le = |at: usize| u32::from_le_bytes(head[at..at + 4].try_into().unwrap()) as u64;
    let mut read = |pos: u64, len: u64| -> Result<Vec<u8>> {
        let mut b = vec![0u8; len as usize];
        f.seek(SeekFrom::Start(pos))?;
        let mut got = 0;
        while got < b.len() {
            let n = f.read(&mut b[got..])?;
            if n == 0 {
                break;
            }
            got += n;
        }
        Ok(b)
    };
    let arm9 = (le(0x20), le(0x2c));
    let arm7 = (le(0x30), le(0x3c));
    let icon = le(0x68);
    if arm9.1 > 16 * 1024 * 1024 || arm7.1 > 16 * 1024 * 1024 {
        return Ok(None);
    }
    let a9 = read(arm9.0, arm9.1)?;
    let a7 = read(arm7.0, arm7.1)?;
    let ic = if icon != 0 { read(icon, 0xa00)? } else { vec![] };
    Ok(Some(md5_hex(&[&head[..0x160], &a9, &a7, &ic])))
}

/// Empreinte de la ROM pour une console à cartouche, ou None si on ne sait pas (disques, archives...).
pub fn hash_rom(file: &Path, system: &str) -> Result<Option<String>> {
    if system == "nds" {
        return hash_nds(file);
    }
    const PLAIN: &[&str] = &["gb", "gbc", "gba", "megadrive", "mastersystem", "gamegear"];
    if !["nes", "snes", "n64"].contains(&system) && !PLAIN.contains(&system) {
        return Ok(None);
    }
    let ext = extname(&file.to_string_lossy()).to_lowercase();
    if [".zip", ".7z", ".smd"].contains(&ext.as_str()) {
        return Ok(None);
    }
    let size = std::fs::metadata(file)?.len();
    if size > MAX_HASH_BYTES || size == 0 {
        return Ok(None);
    }
    let buf = std::fs::read(file)?;
    let mut b: &[u8] = &buf;
    if system == "nes" && b.starts_with(b"NES\x1a") {
        b = &b[16.min(b.len())..];
    }
    if system == "snes" && b.len() % 8192 == 512 {
        b = &b[512..];
    }
    if system == "n64" {
        return Ok(Some(md5_hex(&[&n64_to_big_endian(b)])));
    }
    Ok(Some(md5_hex(&[b])))
}

/// Un succès, tel qu'affiché.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Achievement {
    pub id: Value,
    pub title: String,
    pub description: String,
    pub points: f64,
    /// Nombre de joueurs qui l'ont obtenu.
    pub awarded: f64,
    pub earned: Option<String>,
    pub hardcore: Option<String>,
    pub badge: String,
}

/// Succès d'un jeu et progression du compte.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RaProgress {
    pub id: Value,
    pub title: String,
    pub icon: Option<String>,
    pub total: usize,
    pub earned: usize,
    pub points: f64,
    pub earned_points: f64,
    pub url: String,
    pub achievements: Vec<Achievement>,
}

/// Réponse de `for_game` : status = nocreds | unsupported | nogame | error | ok (+ by = hash | title et la progression).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RaGameResult {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(flatten, default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<RaProgress>,
}
impl RaGameResult {
    fn status(s: &str) -> Self {
        Self { status: s.into(), ..Default::default() }
    }
}

/// Réponse de `test` (vérification du pseudo et de la clé).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RaTest {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub points: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// `ra:save` avec pseudo et clé vides : compte oublié.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cleared: Option<bool>,
}

/// `ra:status` : { user, hasKey }.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RaStatus {
    pub user: String,
    pub has_key: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ListGame {
    id: Value,
    title: String,
    hashes: Vec<String>,
}

// Noms français des jeux les plus courants -> nom du site (qui est en anglais)
static ALIASES: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        ("rom helio", ""),
        ("vert feuille", "leafgreen"),
        ("rouge feu", "firered"),
        ("emeraude", "emerald"),
        ("rubis", "ruby"),
        ("saphir", "sapphire"),
        ("version noire 2", "black 2"),
        ("version blanche 2", "white 2"),
        ("version noire", "black"),
        ("version blanche", "white"),
        ("version platine", "platinum"),
        ("version diamant", "diamond"),
        ("version perle", "pearl"),
        ("or heartgold", "heartgold"),
        ("argent soulsilver", "soulsilver"),
        ("version or", "gold"),
        ("version argent", "silver"),
        ("version rouge", "red"),
        ("version bleue?", "blue"),
        ("version jaune", "yellow"),
        ("version cristal", "crystal"),
    ]
    .iter()
    .map(|(re, to)| (Regex::new(re).unwrap(), *to))
    .collect()
});
static TILDE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^~[^~]*~\s*").unwrap());

fn aliased(name: &str) -> String {
    let mut n = deaccent(name).to_lowercase();
    for (re, to) in ALIASES.iter() {
        n = re.replace_all(&n, *to).into_owned();
    }
    n
}
fn words(name: &str) -> HashSet<String> {
    title_key(&aliased(name)).split(' ').filter(|w| !w.is_empty() && *w != "version").map(str::to_string).collect()
}
fn site_title(t: &str) -> String {
    TILDE.replace(t, "").into_owned()
}

/// Même jeu à quelques mots près (« Pokemon FireRed » ~ « Pokemon FireRed Version »), l'écart le plus petit gagne.
fn fuzzy_title<'a>(list: &'a [ListGame], names: &[String]) -> Option<&'a ListGame> {
    let mut best: Option<(&ListGame, usize)> = None;
    for name in names {
        let a = words(name);
        if a.len() < 2 {
            continue;
        }
        for g in list {
            let b = words(&site_title(&g.title));
            let (small, big) = if a.len() <= b.len() { (&a, &b) } else { (&b, &a) };
            if !small.iter().all(|w| big.contains(w)) {
                continue;
            }
            let gap = big.len() - small.len();
            if gap <= 2 && best.is_none_or(|(_, bg)| gap < bg) {
                best = Some((g, gap));
            }
        }
    }
    best.map(|(g, _)| g)
}

fn match_game<'a>(list: &'a [ListGame], hash: Option<&str>, names: &[String]) -> Option<(&'a ListGame, &'static str)> {
    if let Some(h) = hash {
        if let Some(g) = list.iter().find(|g| g.hashes.iter().any(|x| x == h)) {
            return Some((g, "hash"));
        }
    }
    let keys: Vec<String> = names.iter().map(|n| title_key(n)).filter(|k| !k.is_empty()).collect();
    if let Some(g) = list.iter().find(|g| keys.contains(&title_key(&site_title(&g.title)))) {
        return Some((g, "title"));
    }
    fuzzy_title(list, names).map(|g| (g, "title"))
}

fn num(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0.0),
        Some(Value::Bool(b)) => *b as u8 as f64,
        _ => 0.0,
    }
}
fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(x) => x.to_string(),
    }
}
fn opt_text(v: Option<&Value>) -> Option<String> {
    match v {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn normalize(raw: &Value) -> RaProgress {
    let mut list: Vec<&Value> = match raw.get("Achievements") {
        Some(Value::Object(m)) => m.values().collect(),
        Some(Value::Array(a)) => a.iter().collect(),
        _ => vec![],
    };
    list.sort_by(|a, b| {
        let k = |x: &Value| (num(x.get("DisplayOrder")), num(x.get("ID")));
        k(a).partial_cmp(&k(b)).unwrap_or(std::cmp::Ordering::Equal)
    });
    let achievements: Vec<Achievement> = list
        .iter()
        .map(|a| {
            let earned = opt_text(a.get("DateEarned"));
            Achievement {
                id: a.get("ID").cloned().unwrap_or(Value::Null),
                title: text(a.get("Title")),
                description: text(a.get("Description")),
                points: num(a.get("Points")),
                awarded: num(a.get("NumAwarded")),
                hardcore: opt_text(a.get("DateEarnedHardcore")),
                badge: format!("{MEDIA}/Badge/{}{}.png", text(a.get("BadgeName")), if earned.is_some() { "" } else { "_lock" }),
                earned,
            }
        })
        .collect();
    let id = raw.get("ID").cloned().unwrap_or(Value::Null);
    let id_text = match &id {
        Value::String(s) => s.clone(),
        v => v.to_string(),
    };
    RaProgress {
        title: text(raw.get("Title")),
        icon: opt_text(raw.get("ImageIcon")).map(|i| format!("{MEDIA}{i}")),
        total: achievements.len(),
        earned: achievements.iter().filter(|a| a.earned.is_some()).count(),
        points: achievements.iter().map(|a| a.points).sum(),
        earned_points: achievements.iter().filter(|a| a.earned.is_some()).map(|a| a.points).sum(),
        url: format!("https://retroachievements.org/game/{id_text}"),
        id,
        achievements,
    }
}

pub struct RetroAchievements {
    store: Store,
    cache_dir: PathBuf,
    http: SharedHttp,
    now: Clock,
    // cache des progressions : id -> (date, données)
    memory: Mutex<HashMap<String, (i64, RaProgress)>>,
}

impl RetroAchievements {
    pub fn new(store: Store, cache_dir: impl Into<PathBuf>, http: SharedHttp) -> Self {
        Self::with_clock(store, cache_dir, http, system_clock())
    }
    pub fn with_clock(store: Store, cache_dir: impl Into<PathBuf>, http: SharedHttp, now: Clock) -> Self {
        Self { store, cache_dir: cache_dir.into(), http, now, memory: Mutex::new(HashMap::new()) }
    }

    fn creds(&self) -> Option<(String, String)> {
        let c = self.store.raw("retroAchievements")?;
        let user = c.get("user")?.as_str().filter(|s| !s.is_empty())?;
        let key = c.get("key")?.as_str().filter(|s| !s.is_empty())?;
        Some((user.trim().to_string(), key.trim().to_string()))
    }

    pub fn has_credentials(&self) -> bool {
        self.creds().is_some()
    }

    /// `ra:status` : pseudo enregistré et présence d'une clé (la clé ne quitte jamais le backend).
    pub fn status(&self) -> RaStatus {
        let c = self.store.raw("retroAchievements").unwrap_or(Value::Null);
        RaStatus {
            user: c.get("user").and_then(Value::as_str).unwrap_or("").to_string(),
            has_key: c.get("key").and_then(Value::as_str).is_some_and(|k| !k.is_empty()),
        }
    }

    fn get_json(&self, endpoint: &str, params: &[(&str, String)]) -> Result<Value> {
        let mut q = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in params {
            q.append_pair(k, v);
        }
        let url = format!("{API}/{endpoint}?{}", q.finish());
        let res = self.http.get(&url, &[])?;
        if res.status == 401 || res.status == 403 {
            bail!("Pseudo ou clé API refusés par RetroAchievements.");
        }
        if !res.ok() {
            bail!("RetroAchievements a répondu {}.", res.status);
        }
        res.json()
    }

    /// Jeux de la console (avec succès et empreintes), lus sur disque s'ils ont moins de 7 jours.
    fn game_list(&self, console: u32, key: &str) -> Result<Vec<ListGame>> {
        let file = self.cache_dir.join(format!("ra-games-{console}.json"));
        if let Some(c) = read_json::<Value>(&file) {
            if c.get("at").and_then(Value::as_i64).is_some_and(|at| (self.now)() - at < LIST_TTL) {
                if let Some(g) = c.get("games").and_then(|g| serde_json::from_value(g.clone()).ok()) {
                    return Ok(g);
                }
            }
        }
        let games = self.get_json("API_GetGameList.php", &[("y", key.to_string()), ("i", console.to_string()), ("f", "1".into()), ("h", "1".into())])?;
        let Some(arr) = games.as_array() else { bail!("Réponse inattendue de RetroAchievements (clé API invalide ?).") };
        let slim: Vec<ListGame> = arr
            .iter()
            .map(|g| ListGame {
                id: g.get("ID").cloned().unwrap_or(Value::Null),
                title: text(g.get("Title")),
                hashes: g.get("Hashes").and_then(Value::as_array).map(|h| h.iter().map(|x| text(Some(x)).to_lowercase()).collect()).unwrap_or_default(),
            })
            .collect();
        let _ = write_atomic(&file, json!({ "at": (self.now)(), "games": slim }).to_string().as_bytes());
        Ok(slim)
    }

    /// Succès du jeu et progression du compte (bloquant). game = { path, file, name, system, ident? }.
    pub fn for_game(&self, game: &Game) -> RaGameResult {
        let Some((user, key)) = self.creds() else { return RaGameResult::status("nocreds") };
        let Some(console) = ra_console(&game.system) else { return RaGameResult::status("unsupported") };
        let run = || -> Result<RaGameResult> {
            // illisible : on cherchera par titre
            let hash = hash_rom(Path::new(&game.path), &game.system).ok().flatten();
            let list = self.game_list(console, &key)?;
            let base = stem(&game.file).to_string();
            // Titre officiel d'abord (jeu identifié par son contenu), puis le nom du fichier et le nom affiché
            let names: Vec<String> = [official_title(game), Some(base), Some(game.name.clone())].into_iter().flatten().filter(|s| !s.is_empty()).collect();
            let Some((found, by)) = match_game(&list, hash.as_deref(), &names) else { return Ok(RaGameResult::status("nogame")) };
            let gid = match &found.id {
                Value::String(s) => s.clone(),
                v => v.to_string(),
            };
            let cached = self.memory.lock().unwrap().get(&gid).filter(|(at, _)| (self.now)() - at < PROGRESS_TTL).map(|(_, d)| d.clone());
            let data = match cached {
                Some(d) => d,
                None => {
                    let raw = self.get_json("API_GetGameInfoAndUserProgress.php", &[("y", key.clone()), ("u", user.clone()), ("g", gid.clone())])?;
                    let d = normalize(&raw);
                    self.memory.lock().unwrap().insert(gid, ((self.now)(), d.clone()));
                    d
                }
            };
            Ok(RaGameResult { status: "ok".into(), by: Some(by.into()), error: None, progress: Some(data) })
        };
        run().unwrap_or_else(|e| RaGameResult { status: "error".into(), error: Some(e.to_string()), ..Default::default() })
    }

    /// Vérifie le pseudo et la clé (appelé depuis les réglages).
    pub fn test(&self, user: &str, key: &str) -> RaTest {
        match self.get_json("API_GetUserProfile.php", &[("y", key.trim().to_string()), ("u", user.trim().to_string())]) {
            Ok(r) => match r.get("User").and_then(Value::as_str).filter(|u| !u.is_empty()) {
                Some(u) => RaTest { ok: true, user: Some(u.to_string()), points: r.get("TotalPoints").cloned(), ..Default::default() },
                None => RaTest { ok: false, error: Some("Compte introuvable.".into()), ..Default::default() },
            },
            Err(e) => RaTest { ok: false, error: Some(e.to_string()), ..Default::default() },
        }
    }

    /// `ra:save` : pseudo + clé vides = effacer ; clé vide = garder l'ancienne ; enregistré seulement si le site l'accepte.
    pub fn save(&self, user: &str, key: &str) -> RaTest {
        let u = user.trim().to_string();
        let old_key = self.store.raw("retroAchievements").and_then(|c| c.get("key").and_then(Value::as_str).map(str::to_string)).unwrap_or_default();
        let k = if key.trim().is_empty() { old_key } else { key.trim().to_string() };
        if u.is_empty() && k.is_empty() {
            self.store.update(json!({ "retroAchievements": {} }));
            self.forget();
            return RaTest { ok: true, cleared: Some(true), ..Default::default() };
        }
        let r = self.test(&u, &k);
        if r.ok {
            self.store.update(json!({ "retroAchievements": { "user": u, "key": k } }));
            self.forget();
        }
        r
    }

    /// Oublie les progressions gardées en mémoire.
    pub fn forget(&self) {
        self.memory.lock().unwrap().clear();
    }
}
