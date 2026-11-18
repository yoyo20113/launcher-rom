//! Liste des consoles reconnues (port de lib/systems.js).
//! - ext     : extensions qui identifient la console SANS ambiguïté
//! - shared  : extensions partagées avec d'autres consoles (.iso, .chd, .zip...)
//!   -> la console est alors déduite du nom du dossier (aliases)
//! - aliases : noms de dossiers qui désignent cette console

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct System {
    pub id: &'static str,
    pub name: &'static str,
    pub color: &'static str,
    pub ext: &'static [&'static str],
    pub shared: &'static [&'static str],
    pub aliases: &'static [&'static str],
}

const Z: &[&str] = &[".zip", ".7z"];
const DISC: &[&str] = &[".iso", ".rvz", ".ciso"];

pub static SYSTEMS: &[System] = &[
    System { id: "nes", name: "NES", color: "#c0392b", ext: &[".nes", ".fds", ".unf"], shared: Z, aliases: &["nes", "famicom", "nintendo"] },
    System { id: "snes", name: "Super Nintendo", color: "#6c5ce7", ext: &[".sfc", ".smc"], shared: Z, aliases: &["snes", "super nintendo", "super famicom", "sfc"] },
    System { id: "n64", name: "Nintendo 64", color: "#27ae60", ext: &[".n64", ".z64", ".v64"], shared: Z, aliases: &["n64", "nintendo 64", "nintendo64"] },
    System { id: "gb", name: "Game Boy", color: "#7f8c8d", ext: &[".gb"], shared: Z, aliases: &["gb", "game boy", "gameboy"] },
    System { id: "gbc", name: "Game Boy Color", color: "#16a085", ext: &[".gbc"], shared: Z, aliases: &["gbc", "game boy color", "gameboy color"] },
    System { id: "gba", name: "Game Boy Advance", color: "#8e44ad", ext: &[".gba"], shared: Z, aliases: &["gba", "game boy advance", "gameboy advance"] },
    System { id: "nds", name: "Nintendo DS", color: "#95a5a6", ext: &[".nds"], shared: Z, aliases: &["nds", "ds", "nintendo ds"] },
    System { id: "3ds", name: "Nintendo 3DS", color: "#e74c3c", ext: &[".3ds", ".cci", ".cia", ".3dsx", ".cxi"], shared: &[], aliases: &["3ds", "nintendo 3ds"] },
    System { id: "gamecube", name: "GameCube", color: "#5b4b9e", ext: &[".gcm", ".gcz"], shared: DISC, aliases: &["gamecube", "gc", "ngc", "game cube"] },
    System { id: "wii", name: "Wii", color: "#3498db", ext: &[".wbfs", ".wad"], shared: DISC, aliases: &["wii"] },
    System { id: "wiiu", name: "Wii U", color: "#0097a7", ext: &[".wua", ".wux", ".wud", ".rpx"], shared: &[], aliases: &["wiiu", "wii u"] },
    System { id: "switch", name: "Nintendo Switch", color: "#e60012", ext: &[".nsp", ".xci", ".nsz", ".xcz"], shared: &[], aliases: &["switch", "nintendo switch", "nx"] },
    System { id: "ps1", name: "PlayStation", color: "#636e72", ext: &[".pbp", ".cue", ".ecm"], shared: &[".chd", ".bin", ".iso", ".m3u", ".img"], aliases: &["ps1", "psx", "playstation", "playstation 1", "ps one"] },
    System { id: "ps2", name: "PlayStation 2", color: "#2d3436", ext: &[], shared: &[".iso", ".chd", ".cso", ".bin", ".gz"], aliases: &["ps2", "playstation 2", "playstation2"] },
    System { id: "psp", name: "PSP", color: "#34495e", ext: &[], shared: &[".iso", ".cso", ".chd", ".pbp"], aliases: &["psp", "playstation portable"] },
    System { id: "megadrive", name: "Mega Drive", color: "#1e272e", ext: &[".md", ".gen", ".smd"], shared: &[".zip", ".7z", ".bin"], aliases: &["megadrive", "mega drive", "genesis", "md"] },
    System { id: "mastersystem", name: "Master System", color: "#d63031", ext: &[".sms"], shared: Z, aliases: &["mastersystem", "master system", "sms"] },
    System { id: "gamegear", name: "Game Gear", color: "#2c3e50", ext: &[".gg"], shared: Z, aliases: &["gamegear", "game gear", "gg"] },
    System { id: "dreamcast", name: "Dreamcast", color: "#e67e22", ext: &[".gdi", ".cdi"], shared: &[".chd"], aliases: &["dreamcast", "dc"] },
    System { id: "arcade", name: "Arcade", color: "#f39c12", ext: &[], shared: Z, aliases: &["arcade", "mame", "fbneo", "neogeo", "neo geo", "cps1", "cps2", "cps3"] },
];

/// Console d'après son id (`byId` en JS).
pub fn by_id(id: &str) -> Option<&'static System> {
    SYSTEMS.iter().find(|s| s.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lookup() {
        assert_eq!(SYSTEMS.len(), 20);
        assert_eq!(by_id("ps2").unwrap().name, "PlayStation 2");
        assert!(by_id("xbox").is_none());
    }
}
