//! Import des réglages et sauvegardes d'un émulateur vers un autre (ex. ton ancien Dolphin -> celui du launcher)
//! (port de lib/userdata.js). Prévisualisation d'abord ; rien n'est écrasé sans accord, et tout fichier
//! remplacé est sauvegardé.
//!
//! Pour chaque émulateur : `root(dossier de l'exécutable)` est l'endroit où il range ses données en mode
//! portable (celui des installations du launcher), `standard()` les emplacements des installations
//! classiques, `items` ce qu'on importe (réglages, cartes mémoire, sauvegardes).
//! Les BIOS et clés ne sont pas concernés : voir l'onglet « BIOS & clés ».

use lr_base::profiles::profile_for_exe;
use lr_base::Emulator;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

use crate::util::{self, appdata, docs};

/// Où un émulateur range ses données.
pub(crate) struct Spec {
    pub root: fn(&Path) -> PathBuf,
    pub standard: fn() -> Vec<PathBuf>,
    pub items: &'static [&'static str],
}

fn same_dir(d: &Path) -> PathBuf {
    d.to_path_buf()
}

/// Table SPECS (par nom de profil).
pub(crate) fn spec(name: &str) -> Option<Spec> {
    Some(match name {
        "Dolphin" => Spec {
            root: |d| d.join("User"),
            standard: || vec![appdata().join("Dolphin Emulator"), docs().join("Dolphin Emulator")],
            items: &["Config", "GC", "Wii", "StateSaves"],
        },
        "PCSX2" => Spec {
            root: same_dir,
            standard: || vec![docs().join("PCSX2")],
            items: &["inis", "memcards", "sstates", "gamesettings", "cheats", "patches"],
        },
        "DuckStation" => Spec {
            root: same_dir,
            standard: || vec![docs().join("DuckStation")],
            items: &["settings.ini", "memcards", "savestates", "gamesettings"],
        },
        "PPSSPP" => Spec {
            root: |d| d.join("memstick"),
            standard: || vec![docs().join("PPSSPP")],
            items: &["PSP/SYSTEM", "PSP/SAVEDATA", "PSP/PPSSPP_STATE"],
        },
        "melonDS" => Spec { root: same_dir, standard: || vec![appdata().join("melonDS")], items: &["melonDS.ini"] },
        "Azahar / Citra" => Spec {
            root: |d| d.join("user"),
            standard: || ["Azahar", "Citra", "Lime3DS"].iter().map(|n| appdata().join(n)).collect(),
            items: &["config", "sdmc", "nand"],
        },
        "Cemu" => Spec {
            root: |d| if d.join("portable").exists() { d.join("portable") } else { d.to_path_buf() },
            standard: || vec![appdata().join("Cemu")],
            items: &["settings.xml", "controllerProfiles", "mlc01/usr/save"],
        },
        "Flycast" => Spec { root: same_dir, standard: Vec::new, items: &["emu.cfg"] },
        "RetroArch" => Spec {
            root: same_dir,
            standard: || vec![appdata().join("RetroArch")],
            items: &["retroarch.cfg", "config", "saves", "states"],
        },
        _ => return None,
    })
}

pub(crate) fn spec_of(emu: &Emulator) -> Option<Spec> {
    profile_for_exe(&emu.exe).and_then(|p| spec(p.name))
}

/// Émulateurs pour lesquels l'import est disponible.
pub fn can_import(emu: &Emulator) -> bool {
    spec_of(emu).is_some()
}

struct FileOf {
    rel: PathBuf,
    abs: PathBuf,
    size: u64,
}

/// Fichiers d'un élément (fichier ou dossier).
fn files_of(abs: &Path) -> std::io::Result<Vec<FileOf>> {
    let st = fs::metadata(abs)?;
    if st.is_file() {
        return Ok(vec![FileOf { rel: PathBuf::new(), abs: abs.to_path_buf(), size: st.len() }]);
    }
    fn walk(dir: &Path, rel: &Path, out: &mut Vec<FileOf>) -> std::io::Result<()> {
        for e in fs::read_dir(dir)? {
            let e = e?;
            let a = e.path();
            let t = e.file_type()?;
            if t.is_dir() {
                walk(&a, &rel.join(e.file_name()), out)?;
            } else if t.is_file() {
                out.push(FileOf { rel: rel.join(e.file_name()), size: fs::metadata(&a)?.len(), abs: a });
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    walk(abs, Path::new(""), &mut out)?;
    Ok(out)
}

fn join_opt(base: &Path, rel: &Path) -> PathBuf {
    if rel.as_os_str().is_empty() {
        base.to_path_buf()
    } else {
        base.join(rel)
    }
}

/// Même contenu (un gros fichier de même taille est considéré identique).
pub(crate) fn same_content(a: &Path, b: &Path) -> std::io::Result<bool> {
    let sa = fs::metadata(a)?.len();
    if sa != fs::metadata(b)?.len() {
        return Ok(false);
    }
    if sa > 32 * 1024 * 1024 {
        return Ok(true);
    }
    Ok(fs::read(a)? == fs::read(b)?)
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FileCounts {
    pub new: u32,
    pub same: u32,
    pub diff: u32,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct PlanItem {
    pub id: String,
    pub label: String,
    pub files: FileCounts,
}

/// Résultat de `plan_import` (`{ ok, error?, srcRoot, destRoot, items }`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ImportPlan {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub src_root: String,
    #[serde(default)]
    pub dest_root: String,
    #[serde(default)]
    pub items: Vec<PlanItem>,
}

impl ImportPlan {
    fn fail(msg: String) -> Self {
        Self { ok: false, error: Some(msg), ..Default::default() }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct FailedFile {
    pub file: String,
    pub error: String,
}

/// Résultat de `apply_import` (`{ ok, error?, copied, replaced, skipped, failed }`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ImportResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub copied: u32,
    pub replaced: u32,
    pub skipped: u32,
    pub failed: Vec<FailedFile>,
}

/// Compare la source et la destination.
/// `target` : émulateur installé qui reçoit les réglages ; `source_dir` : dossier de l'autre émulateur.
pub fn plan_import(target: &Emulator, source_dir: &str) -> ImportPlan {
    let Some(spec) = spec_of(target) else {
        let name = if target.name.is_empty() { "cet émulateur" } else { &target.name };
        return ImportPlan::fail(format!("Pas d'import de réglages pour {name}."));
    };
    if source_dir.is_empty() || !Path::new(source_dir).exists() {
        return ImportPlan::fail("Dossier source introuvable.".into());
    }
    let source = Path::new(source_dir);
    let dest_root = (spec.root)(&util::dirname(Path::new(&target.exe)));
    let mut all = vec![(spec.root)(source), source.to_path_buf()];
    all.extend((spec.standard)());
    let mut candidates: Vec<PathBuf> = Vec::new();
    for c in all {
        if !candidates.iter().any(|x| util::same_resolved(x, &c)) && !util::same_resolved(&c, &dest_root) {
            candidates.push(c);
        }
    }
    let items_at = |root: &Path| -> Vec<&'static str> { spec.items.iter().copied().filter(|rel| util::join_rel(root, rel).exists()).collect() };
    let Some(src_root) = candidates.iter().find(|c| c.exists() && !items_at(c).is_empty()) else {
        let list: Vec<String> = candidates.iter().map(|c| util::lossy(c)).collect();
        return ImportPlan::fail(format!("Aucun réglage ni sauvegarde trouvé (cherché dans : {}).", list.join(" ; ")));
    };

    let items = items_at(src_root)
        .into_iter()
        .map(|rel| {
            let src = util::join_rel(src_root, rel);
            let dest = util::join_rel(&dest_root, rel);
            let mut files = FileCounts::default();
            for f in files_of(&src).unwrap_or_default() {
                let to = join_opt(&dest, &f.rel);
                if !to.exists() {
                    files.new += 1;
                    files.bytes += f.size;
                } else if same_content(&f.abs, &to).unwrap_or(false) {
                    files.same += 1;
                } else {
                    files.diff += 1;
                    files.bytes += f.size;
                }
            }
            PlanItem { id: rel.to_string(), label: rel.to_string(), files }
        })
        .collect();
    ImportPlan { ok: true, error: None, src_root: util::lossy(src_root), dest_root: util::lossy(&dest_root), items }
}

/// Copie un fichier sans écraser une destination existante (`COPYFILE_EXCL`).
fn copy_excl(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut src = fs::File::open(from)?;
    let mut dst = fs::OpenOptions::new().write(true).create_new(true).open(to)?;
    std::io::copy(&mut src, &mut dst)?;
    Ok(())
}

/// Copie les éléments choisis. Un fichier déjà présent et différent n'est remplacé que si son élément
/// est dans `replace_ids` ; l'ancien est alors gardé à côté en « .bak-launcher ».
pub fn apply_import(target: &Emulator, source_dir: &str, ids: &[String], replace_ids: &[String]) -> ImportResult {
    let plan = plan_import(target, source_dir);
    if !plan.ok {
        return ImportResult { ok: false, error: plan.error, ..Default::default() };
    }
    let mut res = ImportResult { ok: true, ..Default::default() };
    let stamp = util::iso_stamp();
    let (src_root, dest_root) = (PathBuf::from(&plan.src_root), PathBuf::from(&plan.dest_root));
    for item in &plan.items {
        if !ids.contains(&item.id) {
            continue;
        }
        let replace = replace_ids.contains(&item.id);
        let src = util::join_rel(&src_root, &item.id);
        let dest = util::join_rel(&dest_root, &item.id);
        let files = match files_of(&src) {
            Ok(f) => f,
            Err(e) => {
                res.failed.push(FailedFile { file: util::lossy(&src), error: e.to_string() });
                continue;
            }
        };
        for f in files {
            let to = join_opt(&dest, &f.rel);
            let r: std::io::Result<()> = (|| {
                if to.exists() {
                    if same_content(&f.abs, &to)? || !replace {
                        res.skipped += 1;
                        return Ok(());
                    }
                    let mut bak = to.clone().into_os_string();
                    bak.push(format!(".{stamp}.bak-launcher"));
                    fs::copy(&to, PathBuf::from(bak))?;
                    fs::copy(&f.abs, &to)?;
                    res.replaced += 1;
                } else {
                    if let Some(p) = to.parent() {
                        fs::create_dir_all(p)?;
                    }
                    copy_excl(&f.abs, &to)?;
                    res.copied += 1;
                }
                Ok(())
            })();
            if let Err(e) = r {
                res.failed.push(FailedFile { file: util::lossy(&to), error: e.to_string() });
            }
        }
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    // Port de test/smoke.js : import des réglages / sauvegardes d'un autre émulateur
    #[test]
    fn import_dolphin() {
        let tmp = tempfile::tempdir().unwrap();
        let _env = util::testenv::isolate(&tmp.path().join("home"));
        let base = tmp.path().join("import");
        let w = |rel: &str, txt: &str| {
            let p = util::join_rel(&base, rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, txt).unwrap();
        };
        w("ancien/Dolphin.exe", "");
        w("ancien/User/Config/Dolphin.ini", "mes reglages");
        w("ancien/User/Config/GFX.ini", "gfx");
        w("ancien/User/GC/carte.raw", "sauvegarde");
        w("neuf/Dolphin.exe", "");
        w("neuf/User/Config/Dolphin.ini", "reglages par defaut");
        w("neuf/User/Config/GFX.ini", "gfx");
        let target = Emulator { name: "Dolphin".into(), exe: util::lossy(&base.join("neuf").join("Dolphin.exe")), ..Default::default() };
        let source = util::lossy(&base.join("ancien"));

        assert!(can_import(&target));
        assert!(!can_import(&Emulator { name: "Mesen".into(), exe: "C:\\x\\Mesen.exe".into(), ..Default::default() }));
        let plan = plan_import(&target, &source);
        assert!(plan.ok, "{plan:?}");
        let cfg = plan.items.iter().find(|i| i.id == "Config").unwrap();
        assert_eq!([cfg.files.new, cfg.files.diff, cfg.files.same], [0, 1, 1]);
        assert_eq!(plan.items.iter().find(|i| i.id == "GC").unwrap().files.new, 1);
        assert!(!base.join("neuf/User/GC").exists(), "l'aperçu ne copie rien");

        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let r = apply_import(&target, &source, &s(&["Config", "GC"]), &[]);
        assert_eq!(r.copied, 1);
        assert_eq!(fs::read_to_string(base.join("neuf/User/Config/Dolphin.ini")).unwrap(), "reglages par defaut", "jamais écrasé sans accord");
        assert_eq!(fs::read_to_string(base.join("neuf/User/GC/carte.raw")).unwrap(), "sauvegarde");

        let r = apply_import(&target, &source, &s(&["Config"]), &s(&["Config"]));
        assert_eq!(r.replaced, 1);
        assert_eq!(fs::read_to_string(base.join("neuf/User/Config/Dolphin.ini")).unwrap(), "mes reglages");
        let baks: Vec<String> = util::ls(&base.join("neuf/User/Config")).into_iter().filter(|f| f.ends_with(".bak-launcher")).collect();
        assert_eq!(baks.len(), 1);
        assert_eq!(fs::read_to_string(base.join("neuf/User/Config").join(&baks[0])).unwrap(), "reglages par defaut", "l'ancien fichier est conservé");

        let me = plan_import(&target, &util::lossy(&base.join("neuf")));
        assert!(!me.ok || !me.src_root.starts_with(&util::lossy(&base.join("neuf"))), "la destination n'est jamais sa propre source");
    }
}
