//! Petits outils communs aux modules de la crate (chemins façon Node, lecture de fichiers, dossiers Windows).
//! Les dossiers « AppData », « Documents »… sont relus à chaque appel dans les variables d'environnement,
//! comme en JS (les tests les font pointer vers un dossier temporaire).

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

fn env_dir(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// Dossier personnel (`os.homedir()` : USERPROFILE sous Windows).
pub fn home() -> PathBuf {
    env_dir("USERPROFILE").or_else(|| env_dir("HOME")).unwrap_or_else(|| PathBuf::from("."))
}
/// %APPDATA% (Roaming).
pub fn appdata() -> PathBuf {
    env_dir("APPDATA").unwrap_or_else(|| home().join("AppData").join("Roaming"))
}
/// %LOCALAPPDATA%.
pub fn localappdata() -> PathBuf {
    env_dir("LOCALAPPDATA").unwrap_or_else(|| home().join("AppData").join("Local"))
}
/// Documents de l'utilisateur.
pub fn docs() -> PathBuf {
    home().join("Documents")
}

/// `path.resolve` : chemin absolu normalisé (sans `..`).
pub fn resolve(p: &Path) -> PathBuf {
    if p.as_os_str().is_empty() {
        return std::env::current_dir().unwrap_or_default();
    }
    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Barres obliques en avant.
pub fn fwd(s: &str) -> String {
    s.replace('\\', "/")
}

/// Chemin comparable : absolu, en `/`, sans `/` final, en minuscules.
pub fn norm(p: &str) -> String {
    let r = resolve(Path::new(p));
    fwd(&r.to_string_lossy()).trim_end_matches('/').to_lowercase()
}

/// Même chemin (casse et séparateurs ignorés) ; faux si l'un est vide.
pub fn same_path(a: &str, b: &str) -> bool {
    !a.is_empty() && !b.is_empty() && norm(a) == norm(b)
}

/// `file` est-il dans le dossier `dir` (à n'importe quelle profondeur) ?
pub fn inside(file: &str, dir: &str) -> bool {
    !dir.is_empty() && norm(file).starts_with(&(norm(dir) + "/"))
}

/// Même chemin résolu, sans tenir compte de la casse (`path.resolve(a).toLowerCase() === …`).
pub fn same_resolved(a: &Path, b: &Path) -> bool {
    lossy(&resolve(a)).to_lowercase() == lossy(&resolve(b)).to_lowercase()
}

pub fn lossy(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn exists(p: &Path) -> bool {
    !p.as_os_str().is_empty() && p.exists()
}

pub fn is_dir(p: &Path) -> bool {
    p.is_dir()
}

/// Noms des entrées d'un dossier (vide s'il est illisible).
pub fn ls(dir: &Path) -> Vec<String> {
    match fs::read_dir(dir) {
        Ok(rd) => rd.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect(),
        Err(_) => Vec::new(),
    }
}

/// Texte d'un fichier (UTF-8, octets invalides remplacés), None s'il est illisible.
pub fn read_text(p: &Path) -> Option<String> {
    if p.as_os_str().is_empty() {
        return None;
    }
    fs::read(p).ok().map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// Texte d'un fichier, ou "" s'il est illisible.
pub fn read_text_or_empty(p: Option<&Path>) -> String {
    p.and_then(read_text).unwrap_or_default()
}

/// Lit au plus `len` octets à partir de `offset` (moins si le fichier est plus court).
pub fn read_bytes(file: &Path, offset: u64, len: usize) -> std::io::Result<Vec<u8>> {
    let mut f = fs::File::open(file)?;
    f.seek(SeekFrom::Start(offset))?;
    let mut buf = Vec::with_capacity(len.min(1 << 24));
    f.take(len as u64).read_to_end(&mut buf)?;
    Ok(buf)
}

/// Extension en minuscules avec le point (« .iso »), ou "".
pub fn ext_lower(p: &Path) -> String {
    match p.extension() {
        Some(e) => format!(".{}", e.to_string_lossy().to_lowercase()),
        None => String::new(),
    }
}

/// Extension en minuscules d'un nom de fichier.
pub fn ext_of_name(name: &str) -> String {
    ext_lower(Path::new(name))
}

/// Nom du fichier sans son extension (`path.basename(f, path.extname(f))`).
pub fn stem(p: &Path) -> String {
    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Nom du fichier (`path.basename`).
pub fn base_name(p: &Path) -> String {
    p.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Dossier parent (`path.dirname`) ; le chemin lui-même s'il n'en a pas.
pub fn dirname(p: &Path) -> PathBuf {
    match p.parent() {
        Some(d) => d.to_path_buf(),
        None => p.to_path_buf(),
    }
}

/// Joint des segments séparés par `/` (chemins venant d'une liste en dur).
pub fn join_rel(base: &Path, rel: &str) -> PathBuf {
    let mut p = base.to_path_buf();
    for part in rel.split('/').filter(|s| !s.is_empty()) {
        p.push(part);
    }
    p
}

/// Horodatage ISO pour les noms de copies de secours (`new Date().toISOString().replace(/[:.]/g, '-')`).
pub fn iso_stamp() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H-%M-%S-%3fZ").to_string()
}

/// Millisecondes depuis 1970 (`Date.now()`).
pub fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0)
}

/// Commande sans fenêtre de console (comme `windowsHide: true`).
pub fn hidden(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// Lecture d'un entier little-endian dans un tampon (None si hors limites).
pub fn u32_le(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at.checked_add(4)?).map(|s| u32::from_le_bytes(s.try_into().unwrap()))
}
pub fn u32_be(b: &[u8], at: usize) -> Option<u32> {
    b.get(at..at.checked_add(4)?).map(|s| u32::from_be_bytes(s.try_into().unwrap()))
}
pub fn u64_le(b: &[u8], at: usize) -> Option<u64> {
    b.get(at..at.checked_add(8)?).map(|s| u64::from_le_bytes(s.try_into().unwrap()))
}

/// Texte latin1 d'une tranche (bornes ramenées dans le tampon, comme `buf.toString('latin1', a, b)`).
pub fn latin1(b: &[u8], start: usize, end: usize) -> String {
    let end = end.min(b.len());
    let start = start.min(end);
    b[start..end].iter().map(|&c| c as char).collect()
}

#[cfg(test)]
pub mod testenv {
    //! Les tests qui changent APPDATA / USERPROFILE passent l'un après l'autre.
    use std::path::Path;
    use std::sync::{Mutex, MutexGuard};

    static LOCK: Mutex<()> = Mutex::new(());

    pub struct Env {
        _guard: MutexGuard<'static, ()>,
        saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
    }

    /// Fait pointer AppData, LocalAppData et le dossier personnel vers `home` le temps du test.
    pub fn isolate(home: &Path) -> Env {
        let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let keys = ["APPDATA", "LOCALAPPDATA", "USERPROFILE", "HOME"];
        let saved = keys.iter().map(|k| (*k, std::env::var_os(k))).collect();
        std::env::set_var("APPDATA", home.join("Roaming"));
        std::env::set_var("LOCALAPPDATA", home.join("Local"));
        std::env::set_var("USERPROFILE", home);
        std::env::set_var("HOME", home);
        Env { _guard: guard, saved }
    }

    impl Drop for Env {
        fn drop(&mut self) {
            for (k, v) in &self.saved {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }
}
