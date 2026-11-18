//! Assemblage fait par main.js autour du scan (pas de module JS propre) : base de jaquettes + listes officielles +
//! identification, et la taille d'un jeu sur le disque (`game:info`).
//!
//!   let lib = Library::new(store, paths::cache_dir(), CoverDb::default_dir(), default_http());
//!   let r = lib.scan(&dossiers);                       // library:scan (instantané : cache seulement)
//!   if lib.identifier.needs_work(&r.games) {           // puis, dans un thread :
//!       let changed = lib.identifier.prepare(&r.games, &|p| …);   // library:identifyProgress
//!       if changed { /* library:identified -> l'interface rescanne */ }
//!   }

use crate::coverdb::CoverDb;
use crate::gamedb::GameDb;
use crate::http::SharedHttp;
use crate::identify::Identifier;
use crate::scanner::{scan_library, RomFolder, ScanOptions, ScanResult};
use crate::util::extname;
use lr_base::Store;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

/// Ce que main.js crée au démarrage pour la bibliothèque.
pub struct Library {
    pub store: Store,
    pub cover_db: Arc<CoverDb>,
    pub gamedb: Arc<GameDb>,
    pub identifier: Arc<Identifier>,
}

impl Library {
    /// `cache_dir` = %APPDATA%\launcher-rom\cache ; `covers_dir` = base de jaquettes (jaquettes/).
    pub fn new(store: Store, cache_dir: impl Into<PathBuf>, covers_dir: impl Into<PathBuf>, http: SharedHttp) -> Self {
        let cache_dir = cache_dir.into();
        let cover_db = Arc::new(CoverDb::new(covers_dir));
        let gamedb = Arc::new(GameDb::new(&cache_dir, Some(cover_db.clone()), http));
        let identifier = Arc::new(Identifier::new(store.clone(), &cache_dir, gamedb.clone()));
        Self { store, cover_db, gamedb, identifier }
    }

    /// Dossiers de ROMs de la config (`romFolders`).
    pub fn rom_folders(&self) -> Vec<RomFolder> {
        self.store.get("romFolders").unwrap_or_default()
    }

    /// `library:scan` : jeux avec jaquettes et identification (d'après le cache, sans lecture lente).
    pub fn scan(&self, rom_folders: &[RomFolder]) -> ScanResult {
        let ident = self.identifier.for_scan();
        scan_library(rom_folders, &ScanOptions { cover_db: Some(&self.cover_db), identify: Some(&ident) })
    }
}

/// `game:info` : le fichier existe-t-il, et sa taille (un .cue/.gdi/.m3u compte aussi les fichiers qu'il référence).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameInfo {
    pub exists: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<u64>,
}

static CUE_REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)^\s*FILE\s+"([^"]+)""#).unwrap());
static GDI_REF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^\s*\d+\s+\d+\s+\d+\s+\d+\s+(?:"([^"]+)"|(\S+))"#).unwrap());

/// Taille sur le disque (avec les pistes référencées par un .cue / .gdi / .m3u).
pub fn disk_size(file: &Path, depth: u32) -> std::io::Result<u64> {
    let mut size = std::fs::metadata(file)?.len();
    let ext = extname(&file.to_string_lossy()).to_lowercase();
    if depth > 1 || ![".cue", ".gdi", ".m3u"].contains(&ext.as_str()) {
        return Ok(size);
    }
    let text = std::fs::read_to_string(file)?;
    let mut refs: Vec<PathBuf> = vec![];
    for line in text.lines() {
        let r = match ext.as_str() {
            ".cue" => CUE_REF.captures(line).map(|m| m[1].to_string()),
            ".gdi" => GDI_REF.captures(line).and_then(|m| m.get(1).or(m.get(2)).map(|x| x.as_str().to_string())),
            _ => Some(line.trim().to_string()).filter(|t| !t.is_empty() && !t.starts_with('#')),
        };
        if let Some(r) = r {
            let p = file.parent().unwrap_or(Path::new(".")).join(r);
            if !refs.contains(&p) {
                refs.push(p);
            }
        }
    }
    for f in refs {
        if let Ok(s) = disk_size(&f, depth + 1) {
            size += s;
        }
    }
    Ok(size)
}

pub fn game_info(game_path: &str) -> GameInfo {
    match disk_size(Path::new(game_path), 0) {
        Ok(size) => GameInfo { exists: true, size: Some(size) },
        Err(_) => GameInfo { exists: Path::new(game_path).exists(), size: None },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_and_sizes() {
        let tmp = tempfile::tempdir().unwrap();
        let d = tmp.path().join("PS1");
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("jeu.cue"), "FILE \"jeu.bin\" BINARY\r\n").unwrap();
        std::fs::write(d.join("jeu.bin"), vec![0u8; 1000]).unwrap();
        let cue = d.join("jeu.cue");
        let cue_len = "FILE \"jeu.bin\" BINARY\r\n".len() as u64;
        assert_eq!(game_info(&cue.to_string_lossy()).size, Some(1000 + cue_len), "le .cue compte sa piste");
        assert!(!game_info("Z:\\nulle\\part.sfc").exists);

        let store = Store::memory(serde_json::json!({ "romFolders": [{ "path": tmp.path().to_string_lossy(), "system": "auto" }] }));
        let lib = Library::new(store, tmp.path().join("cache"), tmp.path().join("jaquettes"), crate::http::fn_http(|_| anyhow::bail!("hors ligne")));
        let folders = lib.rom_folders();
        assert_eq!(folders.len(), 1);
        let r = lib.scan(&folders);
        assert_eq!(r.games.len(), 1);
        assert_eq!(r.games[0].system, "ps1");
    }
}
