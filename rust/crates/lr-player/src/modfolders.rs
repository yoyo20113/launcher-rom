//! Mods en dossier (romfs / exefs / cheats) : copiés là où l'émulateur les cherche pour ce jeu (port de lib/modfolders.js).
//!
//!  - Yuzu et forks : <user>/load/<ID du jeu>/<nom du mod>/
//!  - Ryujinx       : <données>/mods/contents/<ID du jeu>/<nom du mod>/
//!  - Azahar / Citra : <user>/load/mods/<ID du jeu>/ (un seul dossier par jeu : les mods s'y mélangent)
//!
//! Désactiver un mod retire exactement les fichiers qu'il a copiés.

use anyhow::{anyhow, bail, Result};
use lr_base::profiles::profile_for_exe;
use lr_base::Emulator;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::savefolder::{azahar_data, ctr_title_id, ryujinx_data, switch_title_ids, yuzu_data};
use crate::util;

const PARTS: [&str; 4] = ["romfs", "exefs", "cheats", "plugins"];
const NO_SWITCH_ID: &str = "Impossible de lire l'identifiant de ce jeu Switch (renseigne prod.keys dans l'émulateur, ou mets l'identifiant [0100…] dans le nom du fichier).";

struct Target {
    dir: PathBuf,
    per_mod: bool,
}

fn target(name: &str, emu: &Emulator, rom: &Path) -> Option<Result<Target>> {
    Some(match name {
        "Yuzu (fork)" => {
            let data = yuzu_data(emu).data;
            switch_title_ids(rom, Some(&data.join("keys").join("prod.keys")))
                .into_iter()
                .next()
                .map(|id| Target { dir: data.join("load").join(id), per_mod: true })
                .ok_or_else(|| anyhow!(NO_SWITCH_ID))
        }
        "Ryujinx" => {
            let data = ryujinx_data(emu);
            switch_title_ids(rom, Some(&data.join("system").join("prod.keys")))
                .into_iter()
                .next()
                .map(|id| Target { dir: data.join("mods").join("contents").join(id.to_lowercase()), per_mod: true })
                .ok_or_else(|| anyhow!(NO_SWITCH_ID))
        }
        "Azahar / Citra" => {
            let data = azahar_data(emu).data;
            ctr_title_id(rom)
                .ok()
                .flatten()
                .map(|id| Target { dir: data.join("load").join("mods").join(id.to_uppercase()), per_mod: false })
                .ok_or_else(|| anyhow!("Impossible de lire l'identifiant de ce jeu 3DS (il doit être déchiffré : .3ds, .cci ou .cxi)."))
        }
        _ => return None,
    })
}

fn name_of(emu: &Emulator) -> &'static str {
    profile_for_exe(&emu.exe).map(|p| p.name).unwrap_or("")
}

/// L'émulateur sait-il recevoir des mods en dossier ?
pub fn supports(emu: &Emulator) -> bool {
    matches!(name_of(emu), "Yuzu (fork)" | "Ryujinx" | "Azahar / Citra")
}

/// Dossier d'un mod qui contient romfs / exefs / cheats (le plus proche de la racine), ou None.
pub fn find_root(dir: &Path, depth: u32) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    let dirs: Vec<(String, PathBuf)> = entries
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    if dirs.iter().any(|(n, _)| PARTS.contains(&n.to_lowercase().as_str())) {
        return Some(dir.to_path_buf());
    }
    if depth == 0 {
        return None;
    }
    dirs.iter().find_map(|(_, p)| find_root(p, depth - 1))
}

/// Nom utilisable comme dossier Windows.
pub fn safe(name: &str) -> String {
    static BAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).unwrap());
    static TRAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[. ]+$").unwrap());
    let r = BAD.replace_all(name, "_");
    let r = TRAIL.replace(r.trim(), "").into_owned();
    if r.is_empty() {
        "mod".into()
    } else {
        r
    }
}

fn list_files(root: &Path, rel: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    for e in fs::read_dir(root.join(rel))? {
        let e = e?;
        let r = rel.join(e.file_name());
        if e.file_type()?.is_dir() {
            out.extend(list_files(root, &r)?);
        } else {
            out.push(r);
        }
    }
    Ok(out)
}

/// Ce qu'un mod en dossier a copié chez l'émulateur (gardé dans config.mods[].installed).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Installed {
    pub emulator: String,
    pub dir: String,
    pub files: Vec<String>,
}

/// Copie le mod (dossier `root`) chez l'émulateur. Renvoie les fichiers copiés, à repasser à `uninstall`.
/// Les fichiers déjà présents (d'un autre mod) sont remplacés.
pub fn install(emu: &Emulator, rom: &str, mod_name: &str, root: &str) -> Result<Installed> {
    let Some(t) = target(name_of(emu), emu, Path::new(rom)) else {
        let who = if emu.name.is_empty() { "Cet émulateur" } else { &emu.name };
        bail!("{who} ne sait pas encore recevoir les mods en dossier.");
    };
    let t = t?;
    let base = if t.per_mod { t.dir.join(safe(mod_name)) } else { t.dir.clone() };
    let root = Path::new(root);
    let mut files = Vec::new();
    let r: Result<()> = (|| {
        for rel in list_files(root, Path::new(""))? {
            let to = base.join(&rel);
            if let Some(p) = to.parent() {
                fs::create_dir_all(p)?;
            }
            fs::copy(root.join(&rel), &to)?;
            files.push(util::lossy(&to));
        }
        Ok(())
    })();
    let installed = Installed { emulator: emu.name.clone(), dir: util::lossy(&t.dir), files };
    if let Err(e) = r {
        uninstall(Some(&installed));
        return Err(e);
    }
    Ok(installed)
}

/// Retire les fichiers copiés par `install` et les dossiers laissés vides.
pub fn uninstall(installed: Option<&Installed>) {
    let Some(installed) = installed else { return };
    let low = |p: &Path| util::lossy(&util::resolve(p)).to_lowercase();
    let stop = low(&util::dirname(Path::new(&installed.dir)));
    for f in &installed.files {
        let _ = fs::remove_file(f);
        let mut d = util::dirname(Path::new(f));
        loop {
            let l = low(&d);
            if l == stop || !l.starts_with(&stop) || fs::remove_dir(&d).is_err() {
                break; // pas vide : on s'arrête
            }
            match d.parent() {
                Some(p) => d = p.to_path_buf(),
                None => break,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(f: &Path, d: impl AsRef<[u8]>) -> PathBuf {
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, d).unwrap();
        f.to_path_buf()
    }

    // Port de test/mods.js : mods en dossier, copiés chez l'émulateur, retirés à l'identique
    #[test]
    fn copie_et_retrait() {
        let tmp = tempfile::tempdir().unwrap();
        let _env = util::testenv::isolate(&tmp.path().join("home"));
        let t = tmp.path();
        let mod_src = t.join("Mod Texture");
        put(&mod_src.join("Pack v2").join("romfs").join("img").join("a.bin"), "A");
        put(&mod_src.join("Pack v2").join("exefs").join("code.ips"), "B");
        assert_eq!(find_root(&mod_src, 4), Some(mod_src.join("Pack v2")));
        fs::create_dir_all(t.join("mods")).unwrap();
        assert_eq!(find_root(&t.join("mods"), 4), None);

        let case = |exe_name: &str, emu_name: &str, portable: &str, rom: &Path, expect: &[&str]| {
            let emu_dir = t.join(exe_name);
            let exe = put(&emu_dir.join(format!("{exe_name}.exe")), "x");
            fs::create_dir_all(emu_dir.join(portable)).unwrap();
            let emu = Emulator { name: emu_name.into(), exe: util::lossy(&exe), ..Default::default() };
            assert!(supports(&emu));
            let inst = install(&emu, &util::lossy(rom), "Mod Texture", &util::lossy(&mod_src.join("Pack v2"))).unwrap();
            assert_eq!(inst.files.len(), 2);
            let want = expect.iter().fold(emu_dir.join(portable), |a, b| a.join(b));
            for f in &inst.files {
                assert!(Path::new(f).starts_with(&want), "{f}");
                assert!(Path::new(f).exists());
            }
            uninstall(Some(&inst));
            assert!(!want.exists(), "tout est retiré, dossier vide compris");
            assert!(emu_dir.join(portable).exists(), "mais pas le dossier de l'émulateur");
        };
        let mut ncsd = vec![0u8; 0x200];
        ncsd[0x100..0x104].copy_from_slice(b"NCSD");
        ncsd[0x108..0x110].copy_from_slice(&0x0004_0000_0012_3400u64.to_le_bytes());
        case("azahar", "Azahar / Citra", "user", &put(&t.join("Zelda 3D.3ds"), ncsd), &["load", "mods", "0004000000123400"]);
        let nsp = put(&t.join("Mario [0100152000022000][v0].nsp"), "x");
        case("yuzu", "Yuzu", "user", &nsp, &["load", "0100152000022000", "Mod Texture"]);
        case("Ryujinx", "Ryujinx", "portable", &nsp, &["mods", "contents", "0100152000022000", "Mod Texture"]);
        assert!(!supports(&Emulator { exe: "C:/mgba.exe".into(), ..Default::default() }));
    }
}
