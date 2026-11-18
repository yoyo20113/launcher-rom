//! Téléchargement et installation des émulateurs depuis leurs sources officielles (port de lib/installer.js).
//! Seuls les émulateurs (logiciels libres) sont fournis : BIOS, clés et jeux restent à toi.
//!
//! L'extraction est faite en Rust (crates `zip` et `sevenz-rust2`) au lieu de 7zip-bin : `.zip` et `.7z`
//! (LZMA, LZMA2, BCJ, BCJ2, Deflate, PPMd…). Le RAR n'est pas pris en charge.

use crate::emulators::{detect_emulators, path_str};
use crate::registry::Registry;
use anyhow::{anyhow, bail, Context, Result};
use lr_base::profiles::{self, Profile, Source};
use lr_base::{Emulator, OnProgress, Progress, Store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const UA: &str = "launcher-rom";

/// Catalogue = les profils qui ont une source de téléchargement (voir lr_base::profiles), dans cet ordre.
pub const CATALOG_ORDER: &[&str] = &["retroarch", "duckstation", "pcsx2", "dolphin", "ppsspp", "melonds", "azahar", "cemu", "flycast"];

/// Élément du catalogue (profil + nom et consoles affichés).
#[derive(Debug, Clone)]
pub struct CatalogEntry {
    pub id: &'static str,
    /// `catalogName` s'il existe, sinon le nom du profil.
    pub name: &'static str,
    pub systems: Vec<&'static str>,
    pub profile: &'static Profile,
}

pub static CATALOG: LazyLock<Vec<CatalogEntry>> = LazyLock::new(|| {
    CATALOG_ORDER
        .iter()
        .map(|id| {
            let p = profiles::profile_by_id(id).expect("profil du catalogue absent");
            CatalogEntry { id: p.id.unwrap(), name: p.catalog_name.unwrap_or(p.name), systems: profiles::systems_of(p), profile: p }
        })
        .collect()
});

/// Élément du catalogue par id (`byId` en JS).
pub fn by_id(id: &str) -> Option<&'static CatalogEntry> {
    CATALOG.iter().find(|c| c.id == id)
}

/// Ce que l'interface affiche (`catalog:list`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CatalogItem {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<String>,
    pub systems: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bios: Option<String>,
}

pub fn catalog_for_ui() -> Vec<CatalogItem> {
    CATALOG
        .iter()
        .map(|c| CatalogItem {
            id: c.id.into(),
            name: c.name.into(),
            size: c.profile.size.map(String::from),
            systems: c.systems.iter().map(|s| s.to_string()).collect(),
            note: c.profile.note.clone(),
            bios: c.profile.bios.map(String::from),
        })
        .collect()
}

/// Un fichier à télécharger.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadFile {
    pub url: String,
    pub name: String,
    /// Cœur RetroArch (extrait dans `cores`, ignoré s'il échoue).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub core: bool,
}

/// Dernière version d'un émulateur : `{ version, build }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub version: String,
    pub build: String,
}

/// Résultat de `resolve_downloads` : `{ version, build, files }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    pub version: String,
    pub build: String,
    pub files: Vec<DownloadFile>,
}

/// Installation enregistrée dans `config.installed[id]` : `{ version, build, dir, date }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    #[serde(default)]
    pub version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    #[serde(default)]
    pub dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<u64>,
}

/// Lecture JSON d'une URL (remplaçable dans les tests).
pub type GetJson<'a> = &'a dyn Fn(&str) -> Result<Value>;

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_connect(Some(Duration::from_secs(30)))
        .build()
        .into()
}

/// GET JSON avec l'en-tête de l'API GitHub.
pub fn fetch_json(url: &str) -> Result<Value> {
    let mut r = agent()
        .get(url)
        .header("User-Agent", UA)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| anyhow!("{url} → {e}"))?;
    let status = r.status().as_u16();
    if !(200..300).contains(&status) {
        bail!("{url} → HTTP {status}");
    }
    r.body_mut().with_config().limit(50 * 1024 * 1024).read_json::<Value>().map_err(|e| anyhow!("{url} → {e}"))
}

fn s<'a>(v: &'a Value, k: &str) -> &'a str {
    v.get(k).and_then(Value::as_str).unwrap_or("")
}

/// Fichiers à télécharger et version pour un élément du catalogue.
pub fn resolve_downloads(entry: &CatalogEntry, get_json: GetJson) -> Result<Release> {
    match entry.profile.source.as_ref() {
        Some(Source::Github { repo, asset }) => {
            let rel = get_json(&format!("https://api.github.com/repos/{repo}/releases/latest"))?;
            let tag = s(&rel, "tag_name");
            let empty = vec![];
            let assets = rel.get("assets").and_then(Value::as_array).unwrap_or(&empty);
            let a = assets
                .iter()
                .find(|a| asset.is_match(s(a, "name")))
                .ok_or_else(|| anyhow!("Aucune version Windows trouvée pour {} ({tag}).", entry.name))?;
            // Certaines versions « roulantes » (DuckStation : tag « latest ») gardent le même tag à chaque build :
            // on affiche alors la date, et on compare l'identifiant du fichier publié.
            let rolling = !tag.chars().any(|c| c.is_ascii_digit());
            let version = if rolling {
                let d = [s(a, "updated_at"), s(&rel, "published_at")].into_iter().find(|x| !x.is_empty()).unwrap_or("");
                d.chars().take(10).collect()
            } else {
                tag.to_string()
            };
            let id = a.get("id").map(|v| match v {
                Value::String(s) => s.clone(),
                v => v.to_string(),
            });
            Ok(Release {
                version,
                build: format!("{tag}#{}", id.unwrap_or_else(|| "undefined".into())),
                files: vec![DownloadFile { url: s(a, "browser_download_url").into(), name: s(a, "name").into(), core: false }],
            })
        }
        Some(Source::Dolphin) => {
            let rel = get_json("https://dolphin-emu.org/update/latest/beta")?;
            let empty = vec![];
            let arts = rel.get("artifacts").and_then(Value::as_array).unwrap_or(&empty);
            let art = arts
                .iter()
                .find(|a| s(a, "system").to_lowercase().contains("windows x64"))
                .or_else(|| arts.iter().find(|a| s(a, "url").ends_with("-x64.7z")))
                .ok_or_else(|| anyhow!("Version Windows de Dolphin introuvable."))?;
            let url = s(art, "url");
            let name = url.rsplit(['/', '\\']).next().unwrap_or(url);
            let shortrev = rel.get("shortrev").map(|v| v.as_str().map(String::from).unwrap_or_else(|| v.to_string())).unwrap_or_default();
            let hash = s(&rel, "hash");
            Ok(Release {
                build: if hash.is_empty() { shortrev.clone() } else { hash.to_string() },
                version: shortrev,
                files: vec![DownloadFile { url: url.into(), name: name.into(), core: false }],
            })
        }
        Some(Source::RetroArch) => {
            let rel = get_json("https://api.github.com/repos/libretro/RetroArch/releases/latest")?;
            let tag = s(&rel, "tag_name");
            let v = tag.strip_prefix('v').unwrap_or(tag);
            let mut files = vec![DownloadFile {
                url: format!("https://buildbot.libretro.com/stable/{v}/windows/x86_64/RetroArch.7z"),
                name: "RetroArch.7z".into(),
                core: false,
            }];
            for c in entry.profile.install_cores {
                files.push(DownloadFile {
                    url: format!("https://buildbot.libretro.com/nightly/windows/x86_64/latest/{c}_libretro.dll.zip"),
                    name: format!("{c}_libretro.dll.zip"),
                    core: true,
                });
            }
            Ok(Release { version: tag.into(), build: tag.into(), files })
        }
        None => bail!("Source inconnue"),
    }
}

/// Dernière version disponible, sans rien télécharger (`get_json` : `fetch_json` en vrai).
pub fn latest_version_with(id: &str, get_json: GetJson) -> Result<Version> {
    let entry = by_id(id).ok_or_else(|| anyhow!("Émulateur inconnu : {id}"))?;
    let r = resolve_downloads(entry, get_json)?;
    Ok(Version { version: r.version, build: r.build })
}

/// Dernière version disponible (réseau).
pub fn latest_version(id: &str) -> Result<Version> {
    latest_version_with(id, &fetch_json)
}

/// Compare une installation à la dernière version.
/// Les installations faites avant l'ajout de « build » sont comparées par numéro de version.
pub fn is_up_to_date(installed: Option<&Installed>, latest: Option<&Version>) -> bool {
    let (Some(i), Some(l)) = (installed, latest) else { return false };
    match i.build.as_deref().filter(|b| !b.is_empty()) {
        Some(b) => b == l.build,
        None => i.version == l.version && i.version.chars().any(|c| c.is_ascii_digit()),
    }
}

fn now_ms() -> u128 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

/// Télécharge dans un fichier temporaire unique (.part), vérifie la taille, puis renomme.
/// Deux téléchargements ne peuvent donc jamais écrire dans le même fichier.
pub fn download_once(url: &str, dest: &Path, on_bytes: &dyn Fn(u64, u64)) -> Result<()> {
    let mut r = agent()
        .get(url)
        .header("User-Agent", UA)
        .header("Accept-Encoding", "identity")
        .call()
        .map_err(|e| anyhow!("Téléchargement impossible ({e}) : {url}"))?;
    let status = r.status().as_u16();
    if !(200..300).contains(&status) {
        bail!("Téléchargement impossible ({status}) : {url}");
    }
    let encoded = r.headers().get("content-encoding").is_some_and(|v| v.as_bytes() != b"identity");
    let total: u64 = if encoded {
        0
    } else {
        r.headers().get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok()).unwrap_or(0)
    };
    let part = PathBuf::from(format!("{}.{}.{}.part", dest.display(), std::process::id(), now_ms()));
    let res = (|| -> Result<()> {
        let mut out = std::io::BufWriter::new(File::create(&part)?);
        let mut reader = r.body_mut().as_reader();
        let mut buf = vec![0u8; 256 * 1024];
        let mut done = 0u64;
        loop {
            let n = reader.read(&mut buf)?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n])?;
            done += n as u64;
            on_bytes(done, total);
        }
        out.flush()?;
        drop(out);
        let size = fs::metadata(&part)?.len();
        if total != 0 && size != total {
            bail!("Téléchargement incomplet ({size} / {total} octets)");
        }
        fs::rename(&part, dest)?;
        Ok(())
    })();
    if res.is_err() {
        let _ = fs::remove_file(&part);
    }
    res
}

/// Télécharge puis extrait, avec jusqu'à 3 essais si l'archive arrive abîmée.
fn download_and_extract(url: &str, archive: &Path, dest: &Path, on_bytes: &dyn Fn(u64, u64), on_extract: &dyn Fn()) -> Result<()> {
    let mut last = None;
    for attempt in 1..=3 {
        let r = download_once(url, archive, on_bytes).and_then(|_| {
            on_extract();
            extract(archive, dest)
        });
        let _ = fs::remove_file(archive);
        match r {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!("Essai {attempt}/3 échoué pour {url} : {e}");
                last = Some(e);
            }
        }
    }
    Err(last.unwrap())
}

/// Chemin sûr d'une entrée d'archive sous `dest` (refuse « .. » et les chemins absolus).
fn safe_join(dest: &Path, name: &str) -> Option<PathBuf> {
    let mut out = dest.to_path_buf();
    let mut any = false;
    for c in Path::new(&name.replace('\\', "/")).components() {
        match c {
            Component::Normal(p) => {
                out.push(p);
                any = true;
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    any.then_some(out)
}

fn extract_zip(file: File, dest: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(file).context("archive zip illisible")?;
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let Some(path) = safe_join(dest, f.name()) else { continue };
        if f.is_dir() {
            fs::create_dir_all(&path)?;
            continue;
        }
        if let Some(p) = path.parent() {
            fs::create_dir_all(p)?;
        }
        let mut out = File::create(&path).with_context(|| format!("écriture impossible : {}", path.display()))?;
        std::io::copy(&mut f, &mut out).with_context(|| format!("extraction de {}", f.name()))?;
    }
    Ok(())
}

fn extract_7z(file: File, dest: &Path) -> Result<()> {
    sevenz_rust2::decompress_with_extract_fn(file, dest, |entry, reader, _| {
        let Some(path) = safe_join(dest, entry.name()) else {
            std::io::copy(reader, &mut std::io::sink()).map_err(sevenz_rust2::Error::io)?;
            return Ok(true);
        };
        if entry.is_directory() {
            fs::create_dir_all(&path).map_err(sevenz_rust2::Error::io)?;
        } else {
            if let Some(p) = path.parent() {
                fs::create_dir_all(p).map_err(sevenz_rust2::Error::io)?;
            }
            let mut out = std::io::BufWriter::new(File::create(&path).map_err(|e| sevenz_rust2::Error::io_msg(e, path_str(&path)))?);
            std::io::copy(reader, &mut out).map_err(sevenz_rust2::Error::io)?;
            out.flush().map_err(sevenz_rust2::Error::io)?;
        }
        Ok(true)
    })
    .map_err(|e| anyhow!("{e}"))
}

/// Extrait une archive `.zip` ou `.7z` (reconnue à son contenu, pas à son extension) dans `dest`,
/// en écrasant les fichiers existants (comme `7za x -y`).
pub fn extract(archive: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    let mut f = File::open(archive).with_context(|| format!("Extraction échouée : archive illisible {}", archive.display()))?;
    let mut magic = [0u8; 6];
    let n = f.read(&mut magic)?;
    f.rewind()?;
    let r = if n >= 6 && magic == [b'7', b'z', 0xBC, 0xAF, 0x27, 0x1C] {
        extract_7z(f, dest)
    } else if n >= 4 && magic[0] == b'P' && magic[1] == b'K' {
        extract_zip(f, dest)
    } else if n >= 4 && &magic[..4] == b"Rar!" {
        Err(anyhow!("les archives RAR ne sont pas prises en charge (utilise un .zip ou un .7z)"))
    } else {
        Err(anyhow!("format d'archive non reconnu"))
    };
    r.map_err(|e| anyhow!("Extraction échouée : {e:#}"))
}

/// Cherche un fichier par nom (sans casse) jusqu'à `depth` sous-dossiers, fichiers du dossier d'abord.
pub fn find_file(root: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    let target = name.to_lowercase();
    fn walk(dir: &Path, d: usize, depth: usize, target: &str) -> Option<PathBuf> {
        let entries: Vec<_> = fs::read_dir(dir).ok()?.flatten().collect();
        for e in &entries {
            if e.file_type().is_ok_and(|t| t.is_file()) && e.file_name().to_string_lossy().to_lowercase() == target {
                return Some(e.path());
            }
        }
        if d >= depth {
            return None;
        }
        for e in &entries {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                if let Some(hit) = walk(&e.path(), d + 1, depth, target) {
                    return Some(hit);
                }
            }
        }
        None
    }
    walk(root, 0, depth, &target)
}

/// Résultat de `install` : `{ version, build, dir, emulators }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallResult {
    pub version: String,
    pub build: String,
    pub dir: String,
    /// Émulateurs détectés, prêts à être ajoutés à la config.
    pub emulators: Vec<Emulator>,
}

fn fmt_mo(bytes: u64) -> String {
    format!("{:.1} Mo", bytes as f64 / 1_048_576.0)
}

/// Progression d'installation : `stage` = phase, `ratio` = pct / 100, `message` = libellé affiché
/// (« phase — x Mo / y Mo » comme `progressLabel` de l'interface JS).
fn progress(id: &str, phase: &str, pct: Option<f64>, bytes: Option<(u64, u64)>) -> Progress {
    let message = match bytes {
        Some((done, total)) if total > 0 => format!("{phase} — {} / {}", fmt_mo(done), fmt_mo(total)),
        _ => phase.to_string(),
    };
    Progress { id: id.into(), stage: phase.into(), ratio: pct.map(|p| (p / 100.0).clamp(0.0, 1.0)), message }
}

/// Mode portable : réglages et sauvegardes rangés à côté de l'émulateur.
pub fn apply_portable(profile: &Profile, emulators: &[Emulator]) {
    let mut dirs: Vec<PathBuf> = Vec::new();
    for e in emulators {
        let d = Path::new(&e.exe).parent().unwrap_or(Path::new(".")).to_path_buf();
        if !dirs.contains(&d) {
            dirs.push(d);
        }
    }
    for exe_dir in dirs {
        for f in profile.portable.files {
            let p = exe_dir.join(f);
            if !p.exists() {
                let _ = fs::write(&p, b"");
            }
        }
        for d in profile.portable.dirs {
            let _ = fs::create_dir_all(exe_dir.join(d));
        }
    }
}

/// Installe (ou met à jour) un émulateur dans `<install_root>/<id>`.
/// Une mise à jour écrase les fichiers du programme mais garde tes réglages et sauvegardes.
pub fn install(id: &str, install_root: &Path, on_progress: OnProgress) -> Result<InstallResult> {
    install_with(id, install_root, on_progress, &fetch_json)
}

/// Comme `install`, avec une lecture JSON fournie.
pub fn install_with(id: &str, install_root: &Path, on_progress: OnProgress, get_json: GetJson) -> Result<InstallResult> {
    let entry = by_id(id).ok_or_else(|| anyhow!("Émulateur inconnu : {id}"))?;
    let dir = install_root.join(id);
    let tmp = install_root.join("_telechargements");
    fs::create_dir_all(&tmp)?;

    on_progress(progress(id, "Recherche de la dernière version…", Some(0.0), None));
    let Release { version, build, files } = resolve_downloads(entry, get_json)?;

    let main: Vec<_> = files.iter().filter(|f| !f.core).collect();
    let cores: Vec<_> = files.iter().filter(|f| f.core).collect();
    let steps = (main.len() + cores.len()).max(1) as f64;
    let uniq = |name: &str| tmp.join(format!("{}-{}-{name}", std::process::id(), now_ms()));

    // Limite le nombre de messages de progression (le JS en envoie un par paquet reçu)
    let last_tick = Mutex::new(Instant::now() - Duration::from_secs(1));
    for (step, f) in main.iter().enumerate() {
        let archive = uniq(&f.name);
        let phase = format!("Téléchargement de {} {version}", entry.name);
        let step = step as f64;
        download_and_extract(
            &f.url,
            &archive,
            &dir,
            &|done, total| {
                let mut t = last_tick.lock().unwrap();
                if t.elapsed() < Duration::from_millis(100) && done != total {
                    return;
                }
                *t = Instant::now();
                let pct = (total > 0).then(|| ((step + (done as f64 / total as f64) * 0.9) / steps) * 100.0);
                on_progress(progress(id, &phase, pct, Some((done, total))));
            },
            &|| on_progress(progress(id, "Extraction…", Some(((step + 0.9) / steps) * 100.0), None)),
        )?;
    }

    if !cores.is_empty() {
        let exe = find_file(&dir, "retroarch.exe", 4).ok_or_else(|| anyhow!("retroarch.exe introuvable après extraction."))?;
        let cores_dir = exe.parent().unwrap_or(&dir).join("cores");
        for (i, f) in cores.iter().enumerate() {
            let step = (main.len() + i) as f64;
            on_progress(progress(id, &format!("Cœur {}", f.name.replace("_libretro.dll.zip", "")), Some((step / steps) * 100.0), None));
            let archive = uniq(&f.name);
            if let Err(e) = download_and_extract(&f.url, &archive, &cores_dir, &|_, _| {}, &|| {}) {
                eprintln!("Cœur ignoré ({}) : {e}", f.name);
            }
        }
    }

    let emulators = detect_emulators(&dir);
    apply_portable(entry.profile, &emulators);

    on_progress(progress(id, "Terminé", Some(100.0), None));
    Ok(InstallResult { version, build, dir: path_str(&dir), emulators })
}

/// Résultat de `catalog:install` pour l'interface (sans `ra` ni `config`, ajoutés par l'app).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Installation {
    pub version: String,
    pub added: Vec<Emulator>,
}

/// `catalog:check` : par émulateur installé, `{ latest, upToDate }` ou `{ error }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CheckResult {
    Ok {
        latest: Version,
        #[serde(rename = "upToDate")]
        up_to_date: bool,
    },
    Error {
        error: String,
    },
}

/// Ce que `catalog:check` et `catalog:install` de main.js faisaient autour de l'installeur :
/// cache des dernières versions (30 min, l'API GitHub limite à 60 requêtes/heure), installations
/// en cours, enregistrement dans `config.installed` et ajout des émulateurs au registre.
/// Dernière version connue (ou l'erreur) et quand elle a été lue.
type Cached = (Instant, std::result::Result<Version, String>);

pub struct Catalog {
    cache: Mutex<HashMap<String, Cached>>,
    installing: Mutex<std::collections::HashSet<String>>,
}

const CACHE: Duration = Duration::from_secs(30 * 60);

impl Default for Catalog {
    fn default() -> Self {
        Self::new()
    }
}

impl Catalog {
    pub fn new() -> Self {
        Catalog { cache: Mutex::new(HashMap::new()), installing: Mutex::new(Default::default()) }
    }

    /// `catalog:check` (réseau ; à appeler hors du thread de l'interface).
    pub fn check(&self, store: &Store, force: bool) -> serde_json::Map<String, Value> {
        self.check_with(store, force, &fetch_json)
    }

    pub fn check_with(&self, store: &Store, force: bool, get_json: GetJson) -> serde_json::Map<String, Value> {
        let installed: HashMap<String, Installed> = store.get("installed").unwrap_or_default();
        let mut ids: Vec<&String> = installed.keys().collect();
        ids.sort();
        let mut out = serde_json::Map::new();
        for id in ids {
            let cached = self.cache.lock().unwrap().get(id).cloned();
            let fresh = cached.filter(|(at, _)| !force && at.elapsed() < CACHE);
            let res = match fresh {
                Some((_, r)) => r,
                None => {
                    let r = latest_version_with(id, get_json);
                    let (at, r) = match r {
                        Ok(v) => (Instant::now(), Ok(v)),
                        // réessaie au bout d'1 min
                        Err(e) => (Instant::now().checked_sub(CACHE - Duration::from_secs(60)).unwrap_or_else(Instant::now), Err(e.to_string())),
                    };
                    self.cache.lock().unwrap().insert(id.clone(), (at, r.clone()));
                    r
                }
            };
            let v = match res {
                Ok(latest) => CheckResult::Ok { up_to_date: is_up_to_date(installed.get(id), Some(&latest)), latest },
                Err(error) => CheckResult::Error { error },
            };
            out.insert(id.clone(), serde_json::to_value(v).unwrap_or(Value::Null));
        }
        out
    }

    /// `catalog:install` : installe dans `config.installRoot`, ajoute les émulateurs détectés au registre et
    /// enregistre l'installation. En cas d'erreur, envoie la phase « Erreur » et renvoie le message.
    pub fn install(&self, registry: &Registry, id: &str, on_progress: OnProgress) -> Result<Installation> {
        self.install_with(registry, id, on_progress, &fetch_json)
    }

    pub fn install_with(&self, registry: &Registry, id: &str, on_progress: OnProgress, get_json: GetJson) -> Result<Installation> {
        if !self.installing.lock().unwrap().insert(id.to_string()) {
            bail!("Installation déjà en cours.");
        }
        let store = registry.store();
        let root = store.get::<String>("installRoot").map(PathBuf::from).unwrap_or_else(lr_base::paths::default_install_root);
        let r = (|| {
            let res = install_with(id, &root, on_progress, get_json)?;
            self.cache
                .lock()
                .unwrap()
                .insert(id.to_string(), (Instant::now(), Ok(Version { version: res.version.clone(), build: res.build.clone() })));
            if res.emulators.is_empty() {
                bail!("L'archive a été extraite mais aucun exécutable reconnu n'a été trouvé.");
            }
            let added = registry.add_detected(res.emulators).added;
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
            store.with_mut(|d| {
                let inst = d.entry("installed").or_insert_with(|| json!({}));
                if !inst.is_object() {
                    *inst = json!({});
                }
                inst.as_object_mut().unwrap().insert(id.to_string(), json!({ "version": res.version, "build": res.build, "dir": res.dir, "date": now }));
            });
            Ok(Installation { version: res.version, added })
        })();
        if r.is_err() {
            on_progress(Progress { id: id.into(), stage: "Erreur".into(), ratio: None, message: "Erreur".into() });
        }
        self.installing.lock().unwrap().remove(id);
        r
    }
}

/// Nettoie les téléchargements interrompus d'une session précédente (au démarrage de l'app).
pub fn clean_downloads(install_root: &Path) {
    let _ = fs::remove_dir_all(install_root.join("_telechargements"));
}

#[cfg(test)]
mod tests {
    use super::*;
    use lr_base::profiles::PROFILES;

    fn fake(url: &str) -> Result<Value> {
        if url.contains("PCSX2/pcsx2") {
            return Ok(json!({ "tag_name": "v2.0.1", "assets": [{ "name": "pcsx2-v2.0.1-windows-x64-Qt.7z", "id": 7, "browser_download_url": "http://x/pcsx2.7z" }] }));
        }
        if url.contains("stenzek/duckstation") {
            return Ok(json!({ "tag_name": "latest", "published_at": "2026-01-02T00:00:00Z", "assets": [{ "name": "duckstation-windows-x64-release.zip", "id": 9, "updated_at": "2026-03-04T00:00:00Z", "browser_download_url": "http://x/ds.zip" }] }));
        }
        if url.contains("libretro/RetroArch") {
            return Ok(json!({ "tag_name": "v1.19.0" }));
        }
        if url.contains("dolphin-emu.org") {
            return Ok(json!({ "shortrev": "2412", "hash": "abc", "artifacts": [{ "system": "Windows x64", "url": "http://x/dolphin-x64.7z" }] }));
        }
        bail!("url inattendue : {url}")
    }

    #[test]
    fn catalogue_et_profils() {
        for c in CATALOG.iter() {
            assert!(!c.systems.is_empty(), "{} : au moins une console", c.id);
            assert!(PROFILES.iter().any(|p| p.id == Some(c.id)), "{} : un profil avec exécutable", c.id);
        }
        assert_eq!(by_id("retroarch").unwrap().systems, vec!["nes", "snes", "n64", "gb", "gbc", "gba", "megadrive", "mastersystem", "gamegear", "arcade"]);
        assert_eq!(by_id("azahar").unwrap().name, "Azahar");
        let ui = catalog_for_ui();
        assert_eq!(ui.len(), CATALOG_ORDER.len());
        assert_eq!(ui[0].id, "retroarch");
        let v = serde_json::to_value(&ui[1]).unwrap();
        assert_eq!(v["bios"], "BIOS PS1 requis (ex : scph5502.bin), à copier dans le dossier « bios » de DuckStation.");
        assert!(v.get("note").is_none());
    }

    #[test]
    fn sources_de_release() {
        let pcsx2 = resolve_downloads(by_id("pcsx2").unwrap(), &fake).unwrap();
        assert_eq!(pcsx2.version, "v2.0.1");
        assert_eq!(pcsx2.files[0].url, "http://x/pcsx2.7z");
        let ds = resolve_downloads(by_id("duckstation").unwrap(), &fake).unwrap();
        assert_eq!(ds.version, "2026-03-04", "tag « latest » : on affiche la date");
        assert_eq!(ds.build, "latest#9");
        let ra = resolve_downloads(by_id("retroarch").unwrap(), &fake).unwrap();
        assert_eq!(ra.files.len(), 1 + 7, "RetroArch + 7 cœurs");
        assert_eq!(ra.files[0].url, "https://buildbot.libretro.com/stable/1.19.0/windows/x86_64/RetroArch.7z");
        let dol = latest_version_with("dolphin", &fake).unwrap();
        assert_eq!(dol.version, "2412");
        assert_eq!(dol.build, "abc");
        let dsv = Version { version: ds.version.clone(), build: ds.build.clone() };
        assert!(is_up_to_date(Some(&Installed { build: Some("latest#9".into()), ..Default::default() }), Some(&dsv)));
        assert!(!is_up_to_date(Some(&Installed { build: Some("latest#8".into()), ..Default::default() }), Some(&dsv)));
        assert!(is_up_to_date(Some(&Installed { version: "2412".into(), ..Default::default() }), Some(&dol)), "ancienne installation sans build");
        assert!(!is_up_to_date(None, Some(&dol)));
        assert!(latest_version_with("inconnu", &fake).unwrap_err().to_string().contains("Émulateur inconnu"));
        let err = resolve_downloads(by_id("melonds").unwrap(), &|_| Ok(json!({ "tag_name": "1.0", "assets": [] }))).unwrap_err();
        assert_eq!(err.to_string(), "Aucune version Windows trouvée pour melonDS (1.0).");
    }

    #[test]
    fn verification_du_catalogue() {
        let store = Store::memory(json!({ "installed": { "duckstation": { "version": "x", "build": "latest#9", "dir": "d" }, "pcsx2": { "version": "v1", "dir": "p" } } }));
        let cat = Catalog::new();
        let out = cat.check_with(&store, false, &fake);
        assert_eq!(out["duckstation"]["upToDate"], true);
        assert_eq!(out["duckstation"]["latest"]["version"], "2026-03-04");
        assert_eq!(out["pcsx2"]["upToDate"], false);
        // le cache sert sans réseau
        let out2 = cat.check_with(&store, false, &|u| bail!("pas de réseau : {u}"));
        assert_eq!(out2, out);
        let out3 = cat.check_with(&store, true, &|_| bail!("HTTP 403"));
        assert_eq!(out3["pcsx2"]["error"], "HTTP 403");
    }

    #[test]
    fn extraction_zip_et_7z() {
        let tmp = tempfile::tempdir().unwrap();
        // .zip
        let zp = tmp.path().join("a.zip");
        {
            let mut w = zip::ZipWriter::new(File::create(&zp).unwrap());
            let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            w.add_directory("sous/", o).unwrap();
            w.start_file("sous/b.txt", o).unwrap();
            w.write_all(b"bonjour").unwrap();
            w.start_file("../evasion.txt", o).unwrap();
            w.write_all(b"non").unwrap();
            w.finish().unwrap();
        }
        let out = tmp.path().join("out");
        extract(&zp, &out).unwrap();
        assert_eq!(fs::read_to_string(out.join("sous").join("b.txt")).unwrap(), "bonjour");
        assert!(!tmp.path().join("evasion.txt").exists(), "jamais hors du dossier");
        // écrase comme 7za x -y
        fs::write(out.join("sous").join("b.txt"), "vieux").unwrap();
        extract(&zp, &out).unwrap();
        assert_eq!(fs::read_to_string(out.join("sous").join("b.txt")).unwrap(), "bonjour");

        // .7z (LZMA2)
        let src = tmp.path().join("src");
        fs::create_dir_all(src.join("pcsx2").join("resources")).unwrap();
        fs::write(src.join("pcsx2").join("pcsx2-qt.exe"), vec![0x90u8; 100_000]).unwrap();
        fs::write(src.join("pcsx2").join("resources").join("x.txt"), "ok").unwrap();
        let sp = tmp.path().join("pcsx2.7z");
        sevenz_rust2::compress_to_path(&src, &sp).unwrap();
        let out7 = tmp.path().join("out7");
        extract(&sp, &out7).unwrap();
        let exe = find_file(&out7, "PCSX2-QT.EXE", 4).expect("exécutable extrait");
        assert_eq!(fs::read(&exe).unwrap().len(), 100_000);
        assert_eq!(fs::read_to_string(exe.parent().unwrap().join("resources").join("x.txt")).unwrap(), "ok");
        assert_eq!(detect_emulators(&out7).len(), 1);

        // pas une archive
        let bad = tmp.path().join("pas.zip");
        fs::write(&bad, "texte").unwrap();
        assert!(extract(&bad, &out).unwrap_err().to_string().starts_with("Extraction échouée"));
    }

    /// Archives faites avec le vrai 7-Zip (BCJ / BCJ2, comme les .7z de PCSX2, Dolphin et RetroArch).
    /// Variable `LR_7ZA` = chemin de 7za.exe ; sinon node_modules/7zip-bin du dépôt s'il existe.
    #[test]
    fn extraction_7z_faite_par_7zip() {
        let sevenza = std::env::var_os("LR_7ZA").map(PathBuf::from).unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../node_modules/7zip-bin/win/x64/7za.exe")
        });
        if !sevenza.exists() {
            eprintln!("7za.exe absent : test ignoré");
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(src.join("bin")).unwrap();
        // faux exécutable x86 (appels E8 / sauts E9 : de quoi faire travailler BCJ/BCJ2)
        let mut exe = b"MZ".to_vec();
        for i in 0..200_000u32 {
            exe.extend_from_slice(&[0xE8, (i & 0xff) as u8, (i >> 8 & 0xff) as u8, 0, 0, 0x90, 0xE9, 1, 2, 0, 0]);
        }
        fs::write(src.join("bin").join("pcsx2-qt.exe"), &exe).unwrap();
        fs::write(src.join("bin").join("lisez-moi.txt"), "émulateur".repeat(1000)).unwrap();
        for (name, args) in [
            ("defaut.7z", vec!["-mx9"]),
            ("bcj2.7z", vec!["-m0=BCJ2", "-m1=LZMA2", "-m2=LZMA", "-m3=LZMA", "-mb0:1", "-mb0s1:2", "-mb0s2:3"]),
            ("ppmd.7z", vec!["-m0=PPMd"]),
            ("deflate.zip", vec!["-tzip", "-mm=Deflate64"]),
        ] {
            let archive = tmp.path().join(name);
            let st = std::process::Command::new(&sevenza)
                .arg("a")
                .args(&args)
                .arg(&archive)
                .arg(src.join("bin"))
                .stdout(std::process::Stdio::null())
                .status()
                .unwrap();
            assert!(st.success(), "7za {name}");
            let out = tmp.path().join(format!("out-{name}"));
            extract(&archive, &out).unwrap_or_else(|e| panic!("{name} : {e}"));
            assert_eq!(fs::read(out.join("bin").join("pcsx2-qt.exe")).unwrap(), exe, "{name}");
            assert_eq!(fs::read_to_string(out.join("bin").join("lisez-moi.txt")).unwrap(), "émulateur".repeat(1000), "{name}");
        }
    }

    #[test]
    fn mode_portable() {
        let tmp = tempfile::tempdir().unwrap();
        let exe = tmp.path().join("cemu").join("Cemu.exe");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"").unwrap();
        let emus = detect_emulators(tmp.path());
        apply_portable(by_id("cemu").unwrap().profile, &emus);
        assert!(tmp.path().join("cemu").join("portable").is_dir());
        let exe = tmp.path().join("pcsx2").join("pcsx2-qt.exe");
        fs::create_dir_all(exe.parent().unwrap()).unwrap();
        fs::write(&exe, b"").unwrap();
        apply_portable(by_id("pcsx2").unwrap().profile, &detect_emulators(&tmp.path().join("pcsx2")));
        assert!(tmp.path().join("pcsx2").join("portable.ini").is_file());
    }

    /// Vrai téléchargement (réseau) : `cargo test -p lr-emus -- --ignored vraie_installation`.
    #[test]
    #[ignore]
    fn vraie_installation() {
        let tmp = tempfile::tempdir().unwrap();
        for id in ["pcsx2", "duckstation"] {
            let r = install(id, tmp.path(), &|p| eprintln!("{} {:?} {}", p.id, p.ratio, p.message)).unwrap();
            assert!(!r.emulators.is_empty(), "{id}");
        }
    }
}
