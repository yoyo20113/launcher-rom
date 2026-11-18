//! Profils d'émulateurs connus, détection automatique et lancement (port de lib/emulators.js).
//!
//! Placeholders utilisables dans les arguments :
//!   {rom}     chemin complet de la ROM
//!   {romdir}  dossier de la ROM
//!   {romname} nom du fichier sans extension (utile pour MAME)
//!   {emudir}  dossier de l'émulateur
//!
//! Les profils (exécutable, consoles, arguments) sont dans `lr_base::profiles`.

use anyhow::{anyhow, bail, Result};
use lr_base::profiles::{self, Profile, PROFILES};
use lr_base::Emulator;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::{Command as Process, Stdio};
use std::sync::LazyLock;
use std::time::Instant;

const SKIP_DIRS: &[&str] = &["windows", "$recycle.bin", "node_modules", "system volume information", "cache", "shaders", "logs"];

/// Profils autres que RetroArch (`PRESETS` en JS).
pub fn presets() -> impl Iterator<Item = &'static Profile> {
    profiles::presets()
}

fn retroarch() -> &'static Profile {
    PROFILES.iter().find(|p| p.is_retroarch()).expect("profil RetroArch absent")
}

/// Nouvel identifiant d'émulateur (UUID v4, comme `crypto.randomUUID()`).
pub fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// Chemin en texte (les chemins de la config sont des chaînes).
pub(crate) fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `path.dirname` : dossier parent, « . » si aucun.
pub(crate) fn dirname(p: &str) -> String {
    match Path::new(p).parent() {
        Some(d) if !d.as_os_str().is_empty() => path_str(d),
        _ => ".".to_string(),
    }
}

/// `path.basename` : nom du fichier (vide si aucun).
pub(crate) fn basename(p: &str) -> String {
    Path::new(p).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Exécutables (.exe) d'un dossier, jusqu'à `max_depth` sous-dossiers.
pub fn find_exes(root: &Path, max_depth: usize) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: usize, max: usize, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let name = e.file_name().to_string_lossy().to_lowercase();
            let full = e.path();
            if ft.is_file() && name.ends_with(".exe") {
                out.push(full);
            } else if ft.is_dir() && depth < max && !SKIP_DIRS.contains(&name.as_str()) {
                walk(&full, depth + 1, max, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, 0, max_depth, &mut out);
    out
}

/// Une entrée par cœur RetroArch présent dans `<dossier>\cores` (consoles regroupées par cœur choisi).
fn retroarch_entries(exe: &Path) -> Vec<Emulator> {
    let cores_dir = exe.parent().unwrap_or(Path::new(".")).join("cores");
    let mut available = HashSet::new();
    if let Ok(entries) = std::fs::read_dir(&cores_dir) {
        for e in entries.flatten() {
            let f = e.file_name().to_string_lossy().to_lowercase();
            if let Some(core) = f.strip_suffix("_libretro.dll") {
                available.insert(core.to_string());
            }
        }
    }
    let ra = retroarch();
    let mut by_core: Vec<(&str, Vec<String>)> = Vec::new();
    for (system, cores) in ra.cores.unwrap_or(&[]) {
        let Some(core) = cores.iter().find(|c| available.contains(**c)) else { continue };
        match by_core.iter_mut().find(|(c, _)| c == core) {
            Some((_, list)) => list.push(system.to_string()),
            None => by_core.push((core, vec![system.to_string()])),
        }
    }
    by_core
        .into_iter()
        .map(|(core, systems)| Emulator {
            id: new_id(),
            name: format!("RetroArch ({core})"),
            exe: path_str(exe),
            args: format!(r#"-L "{{emudir}}\cores\{core}_libretro.dll" -f "{{rom}}""#),
            systems,
            ..Default::default()
        })
        .collect()
}

/// Cherche les émulateurs connus dans un dossier (et ses sous-dossiers).
pub fn detect_emulators(root: &Path) -> Vec<Emulator> {
    let ra = retroarch();
    let mut found = Vec::new();
    for exe in find_exes(root, 4) {
        let file = exe.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        if ra.exe.is_match(&file) {
            found.extend(retroarch_entries(&exe));
            continue;
        }
        if let Some(p) = presets().find(|p| p.exe.is_match(&file)) {
            found.push(Emulator {
                id: new_id(),
                name: p.name.to_string(),
                exe: path_str(&exe),
                args: p.args.to_string(),
                systems: p.systems.iter().map(|s| s.to_string()).collect(),
                ..Default::default()
            });
        }
    }
    found
}

static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""([^"]*)"|(\S+)"#).unwrap());
static PLACEHOLDER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{(rom|romdir|romname|emudir)\}").unwrap());

/// Découpe une ligne d'arguments en respectant les guillemets.
pub fn tokenize(template: &str) -> Vec<String> {
    TOKEN
        .captures_iter(template)
        .map(|c| c.get(1).or_else(|| c.get(2)).map(|m| m.as_str().to_string()).unwrap_or_default())
        .collect()
}

/// Ligne de commande prête à lancer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Command {
    pub exe: String,
    pub args: Vec<String>,
    pub cwd: String,
}

pub fn build_command(emu: &Emulator, rom_path: &str) -> Command {
    let rom = Path::new(rom_path);
    let romname = rom.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let romdir = dirname(rom_path);
    let emudir = dirname(&emu.exe);
    let template = if emu.args.is_empty() { r#""{rom}""# } else { emu.args.as_str() };
    let args = tokenize(template)
        .into_iter()
        .map(|t| {
            PLACEHOLDER
                .replace_all(&t, |c: &regex::Captures| match &c[1] {
                    "rom" => rom_path.to_string(),
                    "romdir" => romdir.clone(),
                    "romname" => romname.clone(),
                    _ => emudir.clone(),
                })
                .into_owned()
        })
        .collect();
    Command { exe: emu.exe.clone(), args, cwd: emudir }
}

/// Processus détaché (comme `detached: true` de Node) : il survit au launcher.
fn detach(cmd: &mut Process) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
}

/// Rappel de fin de session : durée de jeu en millisecondes.
pub type OnExit = Box<dyn FnOnce(u64) + Send + 'static>;

/// Lance le jeu. Erreur avec un message clair si quelque chose manque.
/// `on_exit(ms)` : appelé (depuis un thread) quand l'émulateur se ferme, avec la durée de la session
/// (temps de jeu) ; c'est là que l'app ajoute le temps de jeu et envoie « game:exited ».
pub fn launch(emu: &Emulator, rom_path: &str, on_exit: Option<OnExit>) -> Result<Command> {
    if !Path::new(rom_path).exists() {
        bail!("ROM introuvable : {rom_path}");
    }
    if emu.exe.is_empty() || !Path::new(&emu.exe).exists() {
        bail!("Émulateur introuvable : {}", if emu.exe.is_empty() { "(chemin vide)" } else { &emu.exe });
    }
    let cmd = build_command(emu, rom_path);
    let mut p = Process::new(&cmd.exe);
    p.args(&cmd.args).current_dir(&cmd.cwd);
    detach(&mut p);
    let mut child = p.spawn().map_err(|e| anyhow!("Impossible de lancer {} : {e}", emu.name))?;
    let start = Instant::now();
    std::thread::spawn(move || {
        let _ = child.wait();
        if let Some(f) = on_exit {
            f(start.elapsed().as_millis() as u64);
        }
    });
    Ok(cmd)
}

/// Ouvre l'émulateur seul (sans ROM), pour ses propres réglages (`openEmulator` de main.js).
/// Renvoie le nom de l'émulateur. L'app synchronise RetroAchievements avant d'appeler ceci.
pub fn open_alone(emu: Option<&Emulator>) -> Result<String> {
    let Some(emu) = emu.filter(|e| !e.exe.is_empty() && Path::new(&e.exe).exists()) else {
        bail!("Exécutable introuvable.");
    };
    let mut p = Process::new(&emu.exe);
    p.current_dir(dirname(&emu.exe));
    detach(&mut p);
    let mut child = p.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(emu.name.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    pub(crate) fn touch(p: &Path) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, b"").unwrap();
    }

    #[test]
    fn tokenize_quotes() {
        assert_eq!(tokenize(r#"-L "a b\c.dll" -f "{rom}""#), vec!["-L", r"a b\c.dll", "-f", "{rom}"]);
        assert_eq!(tokenize(""), Vec::<String>::new());
        assert_eq!(tokenize(r#"-rompath "{romdir}" {romname}"#), vec!["-rompath", "{romdir}", "{romname}"]);
    }

    #[test]
    fn detection_and_command() {
        let tmp = tempfile::tempdir().unwrap();
        let emus = tmp.path().join("Emulateurs");
        touch(&emus.join("RetroArch").join("retroarch.exe"));
        touch(&emus.join("RetroArch").join("cores").join("snes9x_libretro.dll"));
        touch(&emus.join("RetroArch").join("cores").join("genesis_plus_gx_libretro.dll"));
        touch(&emus.join("Dolphin-x64").join("Dolphin.exe"));
        touch(&emus.join("pcsx2").join("pcsx2-qt.exe"));
        touch(&emus.join("ppsspp").join("PPSSPPWindows64.exe"));
        touch(&emus.join("ppsspp").join("unins000.exe"));
        let found = detect_emulators(&emus);
        assert!(found.iter().any(|e| e.name == "RetroArch (snes9x)" && e.systems.contains(&"snes".into())));
        assert!(found.iter().any(|e| e.name == "RetroArch (genesis_plus_gx)" && e.systems.contains(&"megadrive".into())));
        assert!(found.iter().any(|e| e.name == "Dolphin"));
        assert!(found.iter().any(|e| e.name == "PCSX2"));
        assert!(found.iter().any(|e| e.name == "PPSSPP"));
        assert_eq!(found.len(), 5);

        let ra = found.iter().find(|e| e.name == "RetroArch (snes9x)").unwrap();
        let rom = path_str(&tmp.path().join("ROMs").join("Super Mario World (USA).sfc"));
        let cmd = build_command(ra, &rom);
        let ra_dir = path_str(&emus.join("RetroArch"));
        assert_eq!(cmd.args, vec!["-L".to_string(), format!(r"{ra_dir}\cores\snes9x_libretro.dll"), "-f".into(), rom.clone()]);
        assert_eq!(cmd.cwd, ra_dir);

        let mame = Emulator { exe: r"C:\mame\mame.exe".into(), args: r#"-rompath "{romdir}" {romname}"#.into(), ..Default::default() };
        let c = build_command(&mame, r"D:\ROMs\arcade\sf2.zip");
        assert_eq!(c.args, vec!["-rompath", r"D:\ROMs\arcade", "sf2"]);
        let plain = Emulator { exe: r"C:\x\x.exe".into(), ..Default::default() };
        assert_eq!(build_command(&plain, r"C:\r\a b.iso").args, vec![r"C:\r\a b.iso"]);
    }

    /// Faux émulateur : le binaire de test lui-même, relancé sur ce seul test (ignoré en temps normal).
    /// Il écrit le dernier argument reçu (la ROM) dans « <rom>.lance.txt ».
    #[test]
    #[ignore]
    fn faux_emulateur() {
        if let Some(rom) = std::env::args().next_back().filter(|a| a.ends_with(".sfc") && Path::new(a).exists()) {
            fs::write(format!("{rom}.lance.txt"), &rom).unwrap();
        }
    }

    #[test]
    fn vrai_lancement() {
        let tmp = tempfile::tempdir().unwrap();
        let rom = tmp.path().join("ROMs avec espace").join("Super Mario World (USA).sfc");
        touch(&rom);
        let rom = path_str(&rom);
        let me = path_str(&std::env::current_exe().unwrap());
        let fake = Emulator {
            name: "Faux émulateur".into(),
            exe: me,
            args: r#"--ignored --exact emulators::tests::faux_emulateur --test-threads=1 "{rom}""#.into(),
            ..Default::default()
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let cmd = launch(&fake, &rom, Some(Box::new(move |ms| tx.send(ms).unwrap()))).unwrap();
        assert_eq!(cmd.args.last().unwrap(), &rom);
        let _ms = rx.recv_timeout(std::time::Duration::from_secs(30)).expect("fin de session signalée");
        assert_eq!(fs::read_to_string(format!("{rom}.lance.txt")).unwrap(), rom, "l'émulateur reçoit le chemin exact de la ROM");

        let absent = path_str(&tmp.path().join("absente.sfc"));
        assert!(launch(&fake, &absent, None).unwrap_err().to_string().contains("ROM introuvable"));
        let nope = Emulator { exe: r"C:\nope\x.exe".into(), ..fake.clone() };
        assert!(launch(&nope, &rom, None).unwrap_err().to_string().contains("Émulateur introuvable"));
        assert!(open_alone(Some(&nope)).is_err());
    }
}
