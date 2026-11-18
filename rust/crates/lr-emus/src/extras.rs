//! Fichiers complémentaires (BIOS, clés, firmware) (port de lib/extras.js) : on donne un dossier, chaque
//! fichier reconnu est copié au bon endroit de l'émulateur qui en a besoin.
//! Ces fichiers viennent de TA console : ils ne sont pas fournis par le launcher.

use crate::emulators::{basename, path_str};
use crate::installer;
use anyhow::{bail, Result};
use lr_base::profiles::{profile_by_name, Profile};
use lr_base::Emulator;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const MB: u64 = 1024 * 1024;
const MAX_DEPTH: usize = 4;
/// Un vrai firmware Switch contient plus de 200 fichiers .nca.
const NCA_MIN: usize = 50;

/// Une règle : quel fichier (`matches`), pour quel émulateur (`profile` = nom d'un profil),
/// et où le ranger par rapport au dossier de l'exécutable (`dest`).
pub struct Rule {
    pub id: &'static str,
    pub label: &'static str,
    pub profile: &'static str,
    /// (nom, taille) -> reconnu ? (None pour un firmware)
    pub matches: Option<fn(&str, u64) -> bool>,
    pub dest: fn(&Path) -> PathBuf,
    /// Dossiers où chercher le fichier déjà installé (par défaut : `dest`).
    pub where_: Option<fn(&Path) -> Vec<PathBuf>>,
    /// Fichier vraiment requis (par défaut : `matches`).
    pub required: Option<fn(&str, u64) -> bool>,
    pub why: &'static str,
    /// Jamais signalé comme manquant.
    pub no_warn: bool,
    /// Firmware Switch : un .zip « firmware » ou un dossier de .nca.
    pub firmware: bool,
    /// À installer depuis l'émulateur lui-même (`how` explique comment).
    pub manual: bool,
    pub how: Option<&'static str>,
}

macro_rules! re {
    ($name:ident, $pat:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($pat).unwrap());
    };
}
re!(PS1_NAME, r"(?i)^(scph\d+|psx|ps-?\d|ps1|psone)");
re!(BIN, r"(?i)\.bin$");
re!(PS2_BIOS, r"(?i)^scph\d+.*\.bin$");
re!(PS2_EXTRA, r"(?i)\.(rom1|rom2|erom|nvm|mec)$");
re!(WIIU_KEYS, r"(?i)^keys\.txt$");
re!(DS3_FILES, r"(?i)^(aes_keys\.txt|seeddb\.bin|boot9\.bin|sector0x58\.bin)$");
re!(DS3_KEYS, r"(?i)^aes_keys\.txt$");
re!(DC_FILES, r"(?i)^dc_(boot|flash)\.bin$");
re!(DC_BOOT, r"(?i)^dc_boot\.bin$");
re!(SWITCH_KEYS, r"(?i)^(prod|title)\.keys$");
re!(PROD_KEYS, r"(?i)^prod\.keys$");
re!(NDS_FILES, r"(?i)^(bios7|bios9|firmware|dsi_bios7|dsi_bios9|dsi_firmware|dsi_nand)\.bin$");
re!(NCA, r"(?i)\.nca$");
re!(FIRMWARE, r"(?i)firmware");
re!(ZIP, r"(?i)\.zip$");

fn ps2_required(n: &str, size: u64) -> bool {
    PS2_BIOS.is_match(n) && size as f64 >= 3.5 * MB as f64
}

fn rule(id: &'static str, label: &'static str, profile: &'static str, dest: fn(&Path) -> PathBuf, why: &'static str) -> Rule {
    Rule { id, label, profile, matches: None, dest, where_: None, required: None, why, no_warn: false, firmware: false, manual: false, how: None }
}

pub static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    vec![
        Rule {
            matches: Some(|n, size| size == 512 * 1024 && PS1_NAME.is_match(n) && BIN.is_match(n)),
            ..rule("ps1-bios", "BIOS PlayStation", "DuckStation", |d| d.join("bios"), "obligatoire pour lancer les jeux PS1")
        },
        Rule {
            matches: Some(|n, size| ps2_required(n, size) || PS2_EXTRA.is_match(n)),
            required: Some(ps2_required),
            ..rule("ps2-bios", "BIOS PlayStation 2", "PCSX2", |d| d.join("bios"), "obligatoire pour lancer les jeux PS2")
        },
        Rule {
            matches: Some(|n, _| WIIU_KEYS.is_match(n)),
            // Mode portable : Cemu lit ses fichiers dans <cemu>\portable
            where_: Some(|d| vec![d.join("portable"), d.to_path_buf()]),
            ..rule(
                "wiiu-keys",
                "Clés Wii U",
                "Cemu",
                |d| if d.join("portable").exists() { d.join("portable") } else { d.to_path_buf() },
                "nécessaire pour les jeux Wii U chiffrés",
            )
        },
        Rule {
            matches: Some(|n, _| DS3_FILES.is_match(n)),
            required: Some(|n, _| DS3_KEYS.is_match(n)),
            ..rule(
                "3ds-keys",
                "Clés / fichiers système 3DS",
                "Azahar / Citra",
                |d| d.join("user").join("sysdata"),
                "nécessaire pour les jeux chiffrés et le déchiffreur",
            )
        },
        Rule {
            matches: Some(|n, _| DC_FILES.is_match(n)),
            required: Some(|n, _| DC_BOOT.is_match(n)),
            ..rule("dc-bios", "BIOS Dreamcast", "Flycast", |d| d.join("data"), "demandé par certains jeux")
        },
        Rule {
            matches: Some(|n, _| SWITCH_KEYS.is_match(n)),
            required: Some(|n, _| PROD_KEYS.is_match(n)),
            ..rule("switch-keys-ryujinx", "Clés Switch", "Ryujinx", |d| d.join("portable").join("system"), "obligatoire pour lancer les jeux Switch")
        },
        Rule {
            matches: Some(|n, _| SWITCH_KEYS.is_match(n)),
            required: Some(|n, _| PROD_KEYS.is_match(n)),
            ..rule("switch-keys-yuzu", "Clés Switch", "Yuzu (fork)", |d| d.join("user").join("keys"), "obligatoire pour lancer les jeux Switch")
        },
        // BIOS / firmware de la DS : melonDS marche sans (BIOS libre), mais certains jeux et la DSi en ont besoin
        Rule {
            matches: Some(|n, _| NDS_FILES.is_match(n)),
            no_warn: true,
            ..rule(
                "nds-bios",
                "BIOS / firmware Nintendo DS",
                "melonDS",
                |d| d.to_path_buf(),
                "recommandé : sans eux, melonDS utilise un BIOS libre (certains jeux ne marchent pas)",
            )
        },
        // Firmware Switch : un .zip « Firmware xx.x.x » ou un dossier de fichiers .nca
        Rule {
            firmware: true,
            ..rule(
                "switch-firmware-yuzu",
                "Firmware Switch",
                "Yuzu (fork)",
                |d| d.join("user").join("nand").join("system").join("Contents").join("registered"),
                "obligatoire pour la plupart des jeux Switch",
            )
        },
        Rule {
            firmware: true,
            manual: true,
            how: Some("À installer depuis Ryujinx : menu Outils → Installer le firmware (choisis le .zip)"),
            ..rule(
                "switch-firmware-ryujinx",
                "Firmware Switch",
                "Ryujinx",
                |d| d.join("portable").join("bis").join("system").join("Contents").join("registered"),
                "obligatoire pour la plupart des jeux Switch",
            )
        },
    ]
});

/// État d'un élément du plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Status {
    /// À copier.
    New,
    /// Déjà là, identique.
    Same,
    /// Déjà là, différent : jamais écrasé.
    Exists,
    /// Aucun émulateur configuré pour ce fichier.
    NoEmulator,
    /// À installer depuis l'émulateur (voir `how`).
    Manual,
}

/// Source d'un firmware : `zip` ou dossier de .nca.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Zip,
    Dir,
}

/// Un fichier reconnu : `{ src, name, rule, label, wanted?, emulator?, dest?, status, kind?, how?, count? }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanItem {
    pub src: String,
    pub name: String,
    pub rule: String,
    pub label: String,
    /// Profil attendu quand aucun émulateur ne convient.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wanted: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub emulator: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dest: Option<String>,
    pub status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<Kind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
    /// Firmware : nombre de .nca copiés (après `apply_extras`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
}

struct FileInfo {
    path: PathBuf,
    name: String,
    size: u64,
}

/// Fichiers du dossier (récursif, profondeur limitée).
fn list_files(root: &Path) -> Vec<FileInfo> {
    fn walk(dir: &Path, depth: usize, out: &mut Vec<FileInfo>) {
        let Ok(entries) = fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let full = e.path();
            if ft.is_file() {
                if let Ok(m) = fs::metadata(&full) {
                    out.push(FileInfo { name: e.file_name().to_string_lossy().into_owned(), path: full, size: m.len() });
                }
            } else if ft.is_dir() && depth < MAX_DEPTH {
                walk(&full, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(root, 0, &mut out);
    out
}

/// Fichiers .nca d'un dossier (récursif).
fn list_nca(root: &Path, depth: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(entries) = fs::read_dir(root) else { return out };
    for e in entries.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let full = e.path();
        if ft.is_file() && NCA.is_match(&e.file_name().to_string_lossy()) {
            out.push(full);
        } else if ft.is_dir() && depth < 6 {
            out.extend(list_nca(&full, depth + 1));
        }
    }
    out
}

struct FwSource {
    path: PathBuf,
    name: String,
    kind: Kind,
}

/// Firmware Switch présents dans la liste de fichiers : un .zip « firmware » ou un dossier de .nca.
fn firmware_sources(files: &[FileInfo]) -> Vec<FwSource> {
    let mut out: Vec<FwSource> = files
        .iter()
        .filter(|f| FIRMWARE.is_match(&f.name) && ZIP.is_match(&f.name))
        .map(|f| FwSource { path: f.path.clone(), name: f.name.clone(), kind: Kind::Zip })
        .collect();
    let mut per_dir: Vec<(PathBuf, usize)> = Vec::new();
    for f in files.iter().filter(|f| NCA.is_match(&f.name)) {
        let dir = f.path.parent().unwrap_or(Path::new(".")).to_path_buf();
        match per_dir.iter_mut().find(|(d, _)| *d == dir) {
            Some((_, n)) => *n += 1,
            None => per_dir.push((dir, 1)),
        }
    }
    for (dir, n) in per_dir {
        if n >= NCA_MIN {
            let name = dir.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            out.push(FwSource { path: dir, name, kind: Kind::Dir });
        }
    }
    out
}

fn profile_of_rule(r: &Rule) -> &'static Profile {
    profile_by_name(r.profile).expect("profil de règle inconnu")
}

fn emulators_for<'a>(prof: &Profile, emulators: &'a [Emulator]) -> Vec<&'a Emulator> {
    emulators.iter().filter(|e| !e.exe.is_empty() && prof.exe.is_match(&basename(&e.exe))).collect()
}

fn exe_dir(e: &Emulator) -> PathBuf {
    Path::new(&e.exe).parent().unwrap_or(Path::new(".")).to_path_buf()
}

/// Analyse un dossier : pour chaque fichier reconnu, l'émulateur visé et la destination.
/// L'aperçu ne copie rien.
pub fn plan_extras(folder: &Path, emulators: &[Emulator]) -> Vec<PlanItem> {
    let mut items = Vec::new();
    let files = list_files(folder);
    for f in &files {
        for rule in RULES.iter() {
            let Some(m) = rule.matches else { continue };
            if rule.firmware || !m(&f.name, f.size) {
                continue;
            }
            let base = PlanItem {
                src: path_str(&f.path),
                name: f.name.clone(),
                rule: rule.id.into(),
                label: rule.label.into(),
                wanted: None,
                emulator: None,
                dest: None,
                status: Status::New,
                kind: None,
                how: None,
                count: None,
            };
            let emus = emulators_for(profile_of_rule(rule), emulators);
            if emus.is_empty() {
                items.push(PlanItem { wanted: Some(rule.profile.into()), status: Status::NoEmulator, ..base });
                continue;
            }
            let mut seen = HashSet::new();
            for emu in emus {
                let dest = (rule.dest)(&exe_dir(emu)).join(&f.name);
                if !seen.insert(path_str(&dest).to_lowercase()) {
                    continue;
                }
                let status = match fs::metadata(&dest) {
                    Ok(m) if m.len() == f.size => Status::Same,
                    Ok(_) => Status::Exists,
                    Err(_) if dest.exists() => Status::Exists,
                    Err(_) => Status::New,
                };
                items.push(PlanItem { emulator: Some(emu.name.clone()), dest: Some(path_str(&dest)), status, ..base.clone() });
            }
        }
    }

    // Firmware (zip ou dossier de .nca)
    for src in firmware_sources(&files) {
        for rule in RULES.iter().filter(|r| r.firmware) {
            let base = PlanItem {
                src: path_str(&src.path),
                name: src.name.clone(),
                rule: rule.id.into(),
                label: rule.label.into(),
                wanted: None,
                emulator: None,
                dest: None,
                status: Status::New,
                kind: Some(src.kind),
                how: None,
                count: None,
            };
            let emus = emulators_for(profile_of_rule(rule), emulators);
            if emus.is_empty() {
                items.push(PlanItem { wanted: Some(rule.profile.into()), status: Status::NoEmulator, ..base });
                continue;
            }
            let mut seen = HashSet::new();
            for emu in emus {
                let dest = (rule.dest)(&exe_dir(emu));
                if !seen.insert(path_str(&dest).to_lowercase()) {
                    continue;
                }
                let status = if rule.manual {
                    Status::Manual
                } else if list_nca(&dest, 0).len() >= NCA_MIN {
                    Status::Same
                } else {
                    Status::New
                };
                items.push(PlanItem {
                    emulator: Some(emu.name.clone()),
                    dest: Some(path_str(&dest)),
                    status,
                    how: rule.how.map(String::from),
                    ..base.clone()
                });
            }
        }
    }
    items
}

/// Copie sans jamais écraser (`COPYFILE_EXCL`).
fn copy_excl(from: &Path, to: &Path) -> Result<()> {
    let mut src = fs::File::open(from)?;
    let mut dst = fs::OpenOptions::new().write(true).create_new(true).open(to)?;
    if let Err(e) = std::io::copy(&mut src, &mut dst) {
        drop(dst);
        let _ = fs::remove_file(to);
        return Err(e.into());
    }
    Ok(())
}

/// Copie les fichiers .nca d'un firmware (zip extrait d'abord) vers le dossier de l'émulateur.
/// Renvoie le nombre copié.
fn install_firmware(it: &PlanItem) -> Result<usize> {
    let dest = PathBuf::from(it.dest.as_deref().unwrap_or_default());
    let mut tmp = None;
    let mut from = PathBuf::from(&it.src);
    if it.kind == Some(Kind::Zip) {
        let t = std::env::temp_dir().join(format!(
            "launcher-fw-{}-{}",
            std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0)
        ));
        fs::create_dir_all(&t)?;
        tmp = Some(t.clone());
        if let Err(e) = installer::extract(&from, &t) {
            let _ = fs::remove_dir_all(&t);
            return Err(e);
        }
        from = t;
    }
    let r = (|| {
        let ncas = list_nca(&from, 0);
        if ncas.is_empty() {
            bail!("aucun fichier .nca dans ce firmware");
        }
        fs::create_dir_all(&dest)?;
        let mut n = 0;
        for f in ncas {
            let to = dest.join(f.file_name().unwrap_or_default());
            if to.exists() {
                continue;
            }
            copy_excl(&f, &to)?;
            n += 1;
        }
        Ok(n)
    })();
    if let Some(t) = tmp {
        let _ = fs::remove_dir_all(t);
    }
    r
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failed {
    pub name: String,
    pub error: String,
}

/// Résultat de `apply_extras` : `{ copied, failed }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Applied {
    pub copied: Vec<PlanItem>,
    pub failed: Vec<Failed>,
}

/// Copie les éléments « new » du plan.
pub fn apply_extras(plan: Vec<PlanItem>) -> Applied {
    let mut out = Applied::default();
    for mut it in plan {
        if it.status != Status::New {
            continue;
        }
        let r = if it.kind.is_some() {
            install_firmware(&it).map(|n| it.count = Some(n))
        } else {
            let dest = PathBuf::from(it.dest.as_deref().unwrap_or_default());
            (|| {
                if let Some(p) = dest.parent() {
                    fs::create_dir_all(p)?;
                }
                copy_excl(Path::new(&it.src), &dest)
            })()
        };
        match r {
            Ok(()) => out.copied.push(it),
            Err(e) => out.failed.push(Failed { name: it.name.clone(), error: format!("{e:#}") }),
        }
    }
    out
}

/// Fichier requis manquant : `{ label, why, dest, how? }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Missing {
    pub label: String,
    pub why: String,
    pub dest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub how: Option<String>,
}

/// Fichiers requis qui manquent pour un émulateur.
/// Vide si l'exécutable est introuvable (c'est déjà signalé ailleurs) ou si rien ne manque.
pub fn missing_dependencies(emu: Option<&Emulator>) -> Vec<Missing> {
    let Some(emu) = emu.filter(|e| !e.exe.is_empty() && Path::new(&e.exe).exists()) else { return vec![] };
    let dir = exe_dir(emu);
    let file = basename(&emu.exe);
    let mut out = Vec::new();
    for rule in RULES.iter() {
        if rule.no_warn || !profile_of_rule(rule).exe.is_match(&file) {
            continue;
        }
        let dest = (rule.dest)(&dir);
        if rule.firmware {
            if list_nca(&dest, 0).is_empty() {
                out.push(Missing { label: rule.label.into(), why: rule.why.into(), dest: path_str(&dest), how: rule.how.map(String::from) });
            }
            continue;
        }
        let test = rule.required.or(rule.matches).expect("règle sans test");
        let wheres = rule.where_.map(|w| w(&dir)).unwrap_or_else(|| vec![dest.clone()]);
        let ok = wheres.iter().any(|d| {
            let Ok(entries) = fs::read_dir(d) else { return false };
            entries.flatten().any(|e| {
                let size = fs::metadata(e.path()).map(|m| m.len()).unwrap_or(0);
                test(&e.file_name().to_string_lossy(), size)
            })
        });
        if !ok {
            out.push(Missing { label: rule.label.into(), why: rule.why.into(), dest: path_str(&dest), how: None });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn put(base: &Path, rel: &str, size: usize, byte: u8) -> PathBuf {
        let p = base.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, vec![byte; size]).unwrap();
        p
    }

    fn emu(name: &str, exe: &Path) -> Emulator {
        Emulator { name: name.into(), exe: path_str(exe), ..Default::default() }
    }

    #[test]
    fn bios_et_cles() {
        let tmp = tempfile::tempdir().unwrap();
        let x = tmp.path().join("extras");
        put(&x, "scph5501.bin", 512 * 1024, 1); // BIOS PS1
        put(&x, "Sony/scph70012.bin", 4 * 1024 * 1024, 1); // BIOS PS2 (sous-dossier)
        put(&x, "keys.txt", 10, 1); // Wii U
        put(&x, "aes_keys.txt", 10, 1); // 3DS
        put(&x, "dc_boot.bin", 2 * 1024 * 1024, 1); // Dreamcast (pas d'émulateur configuré)
        put(&x, "hasard.bin", 512 * 1024, 1); // ignoré : nom inconnu
        let ex2 = tmp.path().join("ex-emus");
        let exe = |rel: &str| put(&ex2, rel, 0, 0);
        let emus2 = vec![
            emu("DuckStation", &exe("ds/duckstation-qt-x64-ReleaseLTCG.exe")),
            emu("PCSX2", &exe("pcsx2/pcsx2-qt.exe")),
            emu("Cemu", &exe("cemu/Cemu.exe")),
            emu("Azahar / Citra", &exe("azahar/azahar.exe")),
        ];
        fs::create_dir_all(ex2.join("cemu").join("portable")).unwrap();
        let plan = plan_extras(&x, &emus2);
        let by = |n: &str| plan.iter().find(|i| i.name == n).unwrap().clone();
        assert_eq!(plan.len(), 5, "hasard.bin ignoré");
        let s = |p: PathBuf| path_str(&p);
        assert_eq!(by("scph5501.bin").dest.unwrap(), s(ex2.join("ds").join("bios").join("scph5501.bin")));
        assert_eq!(by("scph70012.bin").dest.unwrap(), s(ex2.join("pcsx2").join("bios").join("scph70012.bin")));
        assert_eq!(by("keys.txt").dest.unwrap(), s(ex2.join("cemu").join("portable").join("keys.txt")), "Cemu portable");
        assert_eq!(by("aes_keys.txt").dest.unwrap(), s(ex2.join("azahar").join("user").join("sysdata").join("aes_keys.txt")));
        assert_eq!(by("dc_boot.bin").status, Status::NoEmulator);
        let v = serde_json::to_value(by("dc_boot.bin")).unwrap();
        assert_eq!(v["status"], "no-emulator");
        assert_eq!(v["wanted"], "Flycast");
        let res = apply_extras(plan.clone());
        assert_eq!(res.copied.len(), 4);
        assert!(Path::new(&by("aes_keys.txt").dest.unwrap()).exists());
        let again = plan_extras(&x, &emus2);
        assert!(again.iter().filter(|i| i.status != Status::NoEmulator).all(|i| i.status == Status::Same), "rien à refaire");
        fs::write(by("keys.txt").dest.unwrap(), "autre contenu").unwrap();
        assert_eq!(plan_extras(&x, &emus2).iter().find(|i| i.name == "keys.txt").unwrap().status, Status::Exists, "jamais écrasé");

        // Dépendances manquantes (après la copie : PS1, PS2, Cemu, Azahar sont complets)
        assert!(emus2.iter().flat_map(|e| missing_dependencies(Some(e))).next().is_none());
        let flycast = emu("Flycast", &exe("flycast/flycast.exe"));
        let miss = missing_dependencies(Some(&flycast));
        assert_eq!(miss.len(), 1);
        assert_eq!(miss[0].label, "BIOS Dreamcast");
        assert!(missing_dependencies(Some(&emu("Flycast", &ex2.join("absent").join("flycast.exe")))).is_empty(), "exécutable introuvable : déjà signalé ailleurs");
        assert!(missing_dependencies(None).is_empty());
        fs::remove_dir_all(ex2.join("azahar").join("user")).unwrap();
        assert_eq!(missing_dependencies(Some(&emus2[3]))[0].label, "Clés / fichiers système 3DS");
    }

    #[test]
    fn firmware_switch_et_bios_ds() {
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path().join("fw");
        let emus_dir = base.join("emus");
        let yuzu = emu("Eden", &emus_dir.join("eden").join("eden.exe"));
        let ryu = emu("Ryujinx", &emus_dir.join("ryu").join("Ryujinx.exe"));
        let melon = emu("melonDS", &emus_dir.join("melon").join("melonDS.exe"));
        for e in [&yuzu, &ryu, &melon] {
            fs::create_dir_all(Path::new(&e.exe).parent().unwrap()).unwrap();
            fs::write(&e.exe, vec![7u8; 4]).unwrap();
        }

        // 1) firmware en zip
        fs::create_dir_all(base.join("src")).unwrap();
        let zp = base.join("src").join("Firmware 19.0.1.zip");
        {
            let mut w = zip::ZipWriter::new(fs::File::create(&zp).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            for n in ["aaaa.nca", "bbbb.cnmt.nca", "cccc.nca"] {
                w.start_file(n, o).unwrap();
                w.write_all(&[7u8; 4]).unwrap();
            }
            w.finish().unwrap();
        }
        put(&base, "src/bios9.bin", 4096, 7);
        put(&base, "src/firmware.bin", 262144, 7);

        let plan = plan_extras(&base.join("src"), &[yuzu.clone(), ryu.clone(), melon.clone()]);
        let fw_yuzu = plan.iter().find(|i| i.rule == "switch-firmware-yuzu").unwrap().clone();
        assert_eq!(fw_yuzu.status, Status::New);
        let fw_dest = emus_dir.join("eden").join("user").join("nand").join("system").join("Contents").join("registered");
        assert_eq!(fw_yuzu.dest.as_deref().unwrap(), path_str(&fw_dest));
        assert_eq!(plan.iter().find(|i| i.rule == "switch-firmware-ryujinx").unwrap().status, Status::Manual, "Ryujinx : installation depuis son menu");
        assert_eq!(plan.iter().filter(|i| i.rule == "nds-bios").count(), 2, "bios9.bin + firmware.bin vers melonDS");
        assert!(!fw_dest.exists(), "l'aperçu ne copie rien");

        let res = apply_extras(plan);
        assert!(res.failed.is_empty(), "{:?}", res.failed);
        let mut names: Vec<_> = fs::read_dir(&fw_dest).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, vec!["aaaa.nca", "bbbb.cnmt.nca", "cccc.nca"]);
        assert_eq!(res.copied.iter().find(|i| i.rule == "switch-firmware-yuzu").unwrap().count, Some(3));
        assert!(emus_dir.join("melon").join("firmware.bin").exists());
        assert!(!emus_dir.join("ryu").join("portable").exists(), "Ryujinx : rien copié");

        // 2) dossier de .nca (>= 50 fichiers)
        for i in 0..55 {
            put(&base, &format!("src2/Firmware/{i}.nca"), 4, 7);
        }
        let plan2 = plan_extras(&base.join("src2"), std::slice::from_ref(&yuzu));
        let fw2: Vec<_> = plan2.iter().filter(|i| i.rule == "switch-firmware-yuzu").collect();
        assert_eq!(fw2.len(), 1);
        assert_eq!(fw2[0].kind, Some(Kind::Dir));
        apply_extras(plan2.clone());
        assert_eq!(fs::read_dir(&fw_dest).unwrap().count(), 3 + 55);
        assert_eq!(
            plan_extras(&base.join("src2"), std::slice::from_ref(&yuzu)).iter().find(|i| i.rule == "switch-firmware-yuzu").unwrap().status,
            Status::Same,
            "déjà installé"
        );

        // 3) dépendances manquantes : Ryujinx sans firmware, melonDS jamais signalé
        let miss = missing_dependencies(Some(&ryu));
        assert!(miss.iter().any(|m| m.label == "Firmware Switch" && m.how.as_deref().unwrap_or("").contains("Installer le firmware")));
        assert!(missing_dependencies(Some(&melon)).is_empty());
        assert!(!missing_dependencies(Some(&yuzu)).iter().any(|m| m.label == "Firmware Switch"), "Eden a son firmware");
    }
}
