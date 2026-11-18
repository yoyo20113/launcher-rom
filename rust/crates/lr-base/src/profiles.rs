//! Profils d'émulateurs : une seule table pour la détection, le lancement ET l'installation (port de lib/profiles.js).
//! Ajouter un émulateur = ajouter un profil ici.
//!   id       présent seulement si le launcher sait l'installer (avec `source`)
//!   exe      regex du nom de l'exécutable (détection)
//!   args     modèle d'arguments ({rom} {romdir} {romname} {emudir})
//!   source   où télécharger : github | dolphin | retroarch (absent = détection seule)
//!   portable fichiers/dossiers créés à côté de l'exécutable (mode portable)
//!   cores    (RetroArch) cœurs préférés par console, par ordre ; install_cores = ceux installés par le launcher

use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

#[derive(Debug, Clone)]
pub enum Source {
    Github { repo: &'static str, asset: Regex },
    Dolphin,
    RetroArch,
}

#[derive(Debug, Clone, Default)]
pub struct Portable {
    pub files: &'static [&'static str],
    pub dirs: &'static [&'static str],
}

#[derive(Debug, Clone)]
pub struct Profile {
    /// Nom affiché (et clé des tables SPECS/WRITERS des autres modules).
    pub name: &'static str,
    /// Nom dans le catalogue s'il diffère (`catalogName`).
    pub catalog_name: Option<&'static str>,
    pub id: Option<&'static str>,
    pub size: Option<&'static str>,
    pub exe: Regex,
    /// Consoles (vide pour RetroArch : voir `systems_of`).
    pub systems: &'static [&'static str],
    pub args: &'static str,
    pub source: Option<Source>,
    pub portable: Portable,
    pub bios: Option<&'static str>,
    pub note: Option<String>,
    /// RetroArch seulement : (console, cœurs préférés).
    pub cores: Option<&'static [(&'static str, &'static [&'static str])]>,
    pub install_cores: &'static [&'static str],
}

impl Profile {
    pub fn is_retroarch(&self) -> bool {
        self.cores.is_some()
    }
    /// Cœurs préférés de RetroArch pour une console.
    pub fn cores_for(&self, system: &str) -> &'static [&'static str] {
        self.cores
            .and_then(|c| c.iter().find(|(s, _)| *s == system).map(|(_, l)| *l))
            .unwrap_or(&[])
    }
}

/// Cœurs RetroArch par console, par ordre de préférence.
pub static RETROARCH_CORES: &[(&str, &[&str])] = &[
    ("nes", &["mesen", "nestopia", "fceumm"]),
    ("snes", &["snes9x", "bsnes", "bsnes_hd_beta"]),
    ("n64", &["mupen64plus_next", "parallel_n64"]),
    ("gb", &["gambatte", "sameboy", "mgba"]),
    ("gbc", &["gambatte", "sameboy", "mgba"]),
    ("gba", &["mgba", "vba_next", "gpsp"]),
    ("nds", &["melonds", "melondsds", "desmume"]),
    ("ps1", &["swanstation", "pcsx_rearmed", "mednafen_psx_hw", "mednafen_psx"]),
    ("psp", &["ppsspp"]),
    ("megadrive", &["genesis_plus_gx", "picodrive"]),
    ("mastersystem", &["genesis_plus_gx", "picodrive"]),
    ("gamegear", &["genesis_plus_gx"]),
    ("dreamcast", &["flycast"]),
    ("arcade", &["fbneo", "mame"]),
    ("gamecube", &["dolphin"]),
    ("wii", &["dolphin"]),
];
pub static RETROARCH_INSTALL_CORES: &[&str] = &["mesen", "snes9x", "mupen64plus_next", "gambatte", "mgba", "genesis_plus_gx", "fbneo"];

fn re(s: &str) -> Regex {
    Regex::new(s).expect("regex de profil invalide")
}

fn gh(repo: &'static str, asset: &str) -> Option<Source> {
    Some(Source::Github { repo, asset: re(asset) })
}

#[allow(clippy::too_many_arguments)]
fn p(name: &'static str, exe: &str, systems: &'static [&'static str], args: &'static str) -> Profile {
    Profile {
        name,
        catalog_name: None,
        id: None,
        size: None,
        exe: re(&format!("(?i){exe}")),
        systems,
        args,
        source: None,
        portable: Portable::default(),
        bios: None,
        note: None,
        cores: None,
        install_cores: &[],
    }
}

pub static PROFILES: LazyLock<Vec<Profile>> = LazyLock::new(|| {
    let mut list = Vec::new();
    list.push(Profile {
        id: Some("retroarch"),
        size: Some("~90 Mo"),
        cores: Some(RETROARCH_CORES),
        install_cores: RETROARCH_INSTALL_CORES,
        source: Some(Source::RetroArch),
        note: Some(format!(
            "Un seul programme pour toutes les consoles rétro. Installé avec les cœurs : {}.",
            RETROARCH_INSTALL_CORES.join(", ")
        )),
        ..p("RetroArch", r"^retroarch\.exe$", &[], "")
    });
    list.push(Profile {
        id: Some("dolphin"),
        size: Some("~25 Mo"),
        source: Some(Source::Dolphin),
        portable: Portable { files: &["portable.txt"], dirs: &[] },
        ..p("Dolphin", r"^dolphin\.exe$", &["gamecube", "wii"], r#"-b -e "{rom}""#)
    });
    list.push(Profile {
        id: Some("pcsx2"),
        size: Some("~30 Mo"),
        source: gh("PCSX2/pcsx2", r"^pcsx2-v[\d.]+-windows-x64-Qt\.7z$"),
        portable: Portable { files: &["portable.ini"], dirs: &[] },
        bios: Some("BIOS PS2 requis, à copier dans le dossier « bios » de PCSX2."),
        ..p("PCSX2", r"^pcsx2(-qt)?(-[\w-]+)?\.exe$", &["ps2"], r#"-batch -fullscreen "{rom}""#)
    });
    list.push(Profile {
        id: Some("duckstation"),
        size: Some("~40 Mo"),
        source: gh("stenzek/duckstation", r"^duckstation-windows-x64-release\.zip$"),
        portable: Portable { files: &["portable.txt"], dirs: &[] },
        bios: Some("BIOS PS1 requis (ex : scph5502.bin), à copier dans le dossier « bios » de DuckStation."),
        ..p("DuckStation", r"^duckstation-qt[\w-]*\.exe$", &["ps1"], r#"-batch -fullscreen "{rom}""#)
    });
    list.push(Profile {
        id: Some("ppsspp"),
        size: Some("~30 Mo"),
        source: gh("hrydgard/ppsspp", r"^PPSSPP-v[\d.]+-Windows-x64\.zip$"),
        ..p("PPSSPP", r"^ppssppwindows(64)?\.exe$", &["psp"], r#"--fullscreen "{rom}""#)
    });
    list.push(Profile {
        id: Some("cemu"),
        size: Some("~15 Mo"),
        source: gh("cemu-project/Cemu", r"^cemu-[\d.]+-windows-x64\.zip$"),
        portable: Portable { files: &[], dirs: &["portable"] },
        bios: Some("Les jeux chiffrés nécessitent les clés de ta console (keys.txt)."),
        ..p("Cemu", r"^cemu\.exe$", &["wiiu"], r#"-f -g "{rom}""#)
    });
    list.push(p("Ryujinx", r"^ryujinx\.exe$", &["switch"], r#""{rom}""#));
    list.push(p("Yuzu (fork)", r"^(yuzu|suyu|sudachi|citron|eden)\.exe$", &["switch"], r#"-f -g "{rom}""#));
    list.push(Profile {
        catalog_name: Some("Azahar"),
        id: Some("azahar"),
        size: Some("~30 Mo"),
        source: gh("azahar-emu/azahar", r"^azahar-windows-msvc-[\d.]+\.zip$"),
        portable: Portable { files: &[], dirs: &["user"] },
        bios: Some("Les jeux doivent être déchiffrés."),
        ..p("Azahar / Citra", r"^(azahar|citra-qt|lime3ds(-gui|-qt)?)\.exe$", &["3ds"], r#""{rom}""#)
    });
    list.push(Profile {
        id: Some("melonds"),
        size: Some("~15 Mo"),
        source: gh("melonDS-emu/melonDS", r"^melonDS-[\d.]+-windows-x86_64\.zip$"),
        ..p("melonDS", r"^melonds\.exe$", &["nds"], r#""{rom}""#)
    });
    list.push(p("DeSmuME", r"^desmume[\w-]*\.exe$", &["nds"], r#""{rom}""#));
    list.push(p("mGBA", r"^mgba\.exe$", &["gb", "gbc", "gba"], r#"-f "{rom}""#));
    list.push(p("Snes9x", r"^snes9x(-x64)?\.exe$", &["snes"], r#""{rom}""#));
    list.push(p("Project64", r"^project64\.exe$", &["n64"], r#""{rom}""#));
    list.push(p("Mesen", r"^mesen\.exe$", &["nes", "snes", "gb", "gbc", "gba", "mastersystem", "gamegear"], r#""{rom}""#));
    list.push(p("FCEUX", r"^fceux(64)?\.exe$", &["nes"], r#""{rom}""#));
    list.push(p("Kega Fusion", r"^fusion\.exe$", &["megadrive", "mastersystem", "gamegear"], r#""{rom}""#));
    list.push(Profile {
        id: Some("flycast"),
        size: Some("~15 Mo"),
        source: gh("flyinghead/flycast", r"^flycast-win64-[\d.]+\.zip$"),
        bios: Some("Certains jeux demandent le BIOS Dreamcast (dc_boot.bin)."),
        ..p("Flycast", r"^flycast\.exe$", &["dreamcast"], r#""{rom}""#)
    });
    list.push(p("Redream", r"^redream\.exe$", &["dreamcast"], r#""{rom}""#));
    list.push(p("MAME", r"^mame(64)?\.exe$", &["arcade"], r#"-rompath "{romdir}" {romname}"#));
    list
});

/// Consoles d'un profil. RetroArch : celles qui ont au moins un cœur installé par le launcher.
pub fn systems_of(p: &Profile) -> Vec<&'static str> {
    match p.cores {
        None => p.systems.to_vec(),
        Some(cores) => cores
            .iter()
            .filter(|(_, l)| l.iter().any(|c| p.install_cores.contains(c)))
            .map(|(s, _)| *s)
            .collect(),
    }
}

/// Profil d'après le nom de l'exécutable (None si inconnu ou vide).
pub fn profile_for_exe(exe: &str) -> Option<&'static Profile> {
    if exe.is_empty() {
        return None;
    }
    let base = Path::new(exe).file_name()?.to_string_lossy().to_string();
    PROFILES.iter().find(|p| p.exe.is_match(&base))
}

/// Profil d'après son id de catalogue.
pub fn profile_by_id(id: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.id == Some(id))
}

/// Profil d'après son nom affiché.
pub fn profile_by_name(name: &str) -> Option<&'static Profile> {
    PROFILES.iter().find(|p| p.name == name)
}

/// Profils autres que RetroArch (`PRESETS` en JS).
pub fn presets() -> impl Iterator<Item = &'static Profile> {
    PROFILES.iter().filter(|p| !p.is_retroarch())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detect() {
        assert_eq!(profile_for_exe(r"C:\emus\PCSX2-qt.exe").unwrap().name, "PCSX2");
        assert_eq!(profile_for_exe("duckstation-qt-x64-ReleaseLTCG.exe").unwrap().name, "DuckStation");
        assert!(profile_for_exe("").is_none());
        assert!(profile_for_exe("notepad.exe").is_none());
    }
    #[test]
    fn retroarch_systems() {
        let ra = profile_by_id("retroarch").unwrap();
        let s = systems_of(ra);
        assert!(s.contains(&"nes") && s.contains(&"arcade"));
        assert!(!s.contains(&"psp"));
    }
}
