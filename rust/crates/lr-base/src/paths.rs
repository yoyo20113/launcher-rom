//! Dossiers de l'application. Mêmes données que la version Electron : %APPDATA%\launcher-rom
//! (config.json, covers, cache, mods, emulateurs, jaquettes). `LAUNCHER_ROM_DATA` remplace ce dossier (essais, tests).

use std::path::PathBuf;

pub fn user_data() -> PathBuf {
    if let Some(d) = std::env::var_os("LAUNCHER_ROM_DATA") {
        return PathBuf::from(d);
    }
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join("launcher-rom")
}

pub fn config_file() -> PathBuf {
    user_data().join("config.json")
}
pub fn cache_dir() -> PathBuf {
    user_data().join("cache")
}
/// Jaquettes choisies à la main.
pub fn covers_dir() -> PathBuf {
    user_data().join("covers")
}
pub fn mods_dir() -> PathBuf {
    user_data().join("mods")
}
/// Dossier d'installation des émulateurs par défaut.
pub fn default_install_root() -> PathBuf {
    user_data().join("emulateurs")
}
/// Base de jaquettes téléchargée (libretro-thumbnails).
pub fn cover_db_dir() -> PathBuf {
    user_data().join("jaquettes")
}
