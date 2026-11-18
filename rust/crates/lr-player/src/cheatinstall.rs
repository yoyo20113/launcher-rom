//! « Utiliser dans l'émulateur » : ajoute un code de triche dans les fichiers de triches de l'émulateur
//! et y active les triches, pour qu'il s'applique tout seul au prochain lancement du jeu (port de lib/cheatinstall.js).
//!
//!  - melonDS   : <ROM>.mch (à côté de la ROM, ou dans CheatFilePath), rubrique « Launcher ROM ».
//!    Codes Action Replay « XXXXXXXX YYYYYYYY ». Triches activées : EnableCheats = true.
//!  - RetroArch : <cheat_database_path>/<nom du cœur>/<ROM>.cht, chargé tout seul au lancement du jeu.
//!    Triches appliquées au lancement : apply_cheats_after_load = "true" (retroarch.cfg).
//!
//! `single` : l'émulateur n'accepte qu'un code actif à la fois -> les autres sont retirés avant d'ajouter.
//! Aucun des deux n'a cette limite aujourd'hui, mais un futur émulateur n'a qu'à le déclarer.

use anyhow::{bail, Result};
use lr_base::profiles::profile_for_exe;
use lr_base::Emulator;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;

use crate::savefolder::{retroarch_core, retroarch_dir};
use crate::util::{self, appdata, localappdata};

fn read_text(f: &Path) -> Option<String> {
    util::read_text(f)
}
fn rom_stem(rom: &Path) -> String {
    let b = util::base_name(rom);
    match b.rfind('.') {
        Some(i) if i + 1 < b.len() => b[..i].to_string(),
        _ => b,
    }
}
fn eol(text: &str) -> &'static str {
    if text.contains("\r\n") {
        "\r\n"
    } else {
        "\n"
    }
}

/// Code comparable : chiffres hexa / lettres seulement, en majuscules (« 9201A570+0000D1F8 » = « 9201a570 0000d1f8 »).
pub fn norm_code(code: &str) -> String {
    code.to_uppercase().chars().filter(|c| c.is_ascii_digit() || c.is_ascii_uppercase()).collect()
}

/// Un code de triche (forme de content:cheats) : description, code, champs RetroArch en plus.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Cheat {
    #[serde(default)]
    pub desc: String,
    #[serde(default)]
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Map<String, Value>>,
}

/// Écrit un fichier sans jamais laisser un fichier à moitié écrit.
fn write_safe(file: &Path, text: &str) -> Result<()> {
    if let Some(d) = file.parent() {
        fs::create_dir_all(d)?;
    }
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".tmp");
    fs::write(&tmp, text)?;
    fs::rename(&tmp, file)?;
    Ok(())
}

/// Met `key = value` dans la section `section` d'un fichier ini / toml (ajoutée si absente).
pub fn set_ini_key(text: &str, section: Option<&str>, key: &str, value: &str) -> String {
    static HEADER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\[([^\]]*)\]\s*$").unwrap());
    static EQ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*=\s*").unwrap());
    static ANY_SECTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\[").unwrap());
    let nl = eol(text);
    let mut lines: Vec<String> = if text.is_empty() { vec![] } else { text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect() };
    let key_line = Regex::new(&format!(r"^\s*{}\s*=", regex::escape(key))).unwrap();
    let mut in_sec = section.is_none();
    let mut sec_at: Option<usize> = None;
    for i in 0..lines.len() {
        if let Some(s) = HEADER.captures(&lines[i]) {
            in_sec = section.is_some_and(|sec| s[1].trim() == sec);
            if in_sec {
                sec_at = Some(i);
            }
            continue;
        }
        if in_sec && key_line.is_match(&lines[i]) {
            let sep = EQ.find(&lines[i]).map(|m| m.as_str().to_string()).unwrap_or_else(|| " = ".into());
            lines[i] = format!("{key}{sep}{value}");
            return lines.join(nl);
        }
    }
    let line = format!("{key} = {value}");
    match (section, sec_at) {
        (None, _) => {
            // clé hors section : avant la première section
            let first = lines.iter().position(|l| ANY_SECTION.is_match(l)).unwrap_or(lines.len());
            lines.insert(first, line);
        }
        (Some(_), Some(at)) => lines.insert(at + 1, line),
        (Some(sec), None) => {
            while lines.last().is_some_and(|l| l.is_empty()) {
                lines.pop();
            }
            lines.extend([String::new(), format!("[{sec}]"), line, String::new()]);
        }
    }
    lines.join(nl)
}

// ---------- melonDS ----------

/// Un code d'un fichier .mch.
#[derive(Debug, Clone, PartialEq)]
pub struct MchCode {
    pub enabled: bool,
    pub name: String,
    pub lines: Vec<String>,
}

/// Une rubrique d'un fichier .mch (en-tête gardé tel quel).
#[derive(Debug, Clone, PartialEq)]
pub struct MchCat {
    pub header: String,
    pub name: String,
    pub codes: Vec<MchCode>,
}

const MELON_CAT: &str = "Launcher ROM";

/// Fichier .mch : rubriques et codes.
pub fn parse_mch(text: &str) -> Vec<MchCat> {
    static CAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^CAT\b").unwrap());
    static CAT_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^CAT\s+(\d+\s+)?").unwrap());
    static CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^CODE\b").unwrap());
    static CODE_FULL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^CODE\s+(\d+)\s*(.*)$").unwrap());
    let mut cats: Vec<MchCat> = Vec::new();
    let mut in_code = false;
    for raw in text.split('\n') {
        let line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if CAT.is_match(line) {
            cats.push(MchCat { header: line.into(), name: CAT_NAME.replace(line, "").into_owned(), codes: vec![] });
            in_code = false;
        } else if CODE.is_match(line) {
            let (num, name) = match CODE_FULL.captures(line) {
                Some(m) => (m[1].to_string(), m[2].to_string()),
                None => ("0".into(), line[4..].trim().to_string()),
            };
            if cats.is_empty() {
                cats.push(MchCat { header: format!("CAT {MELON_CAT}"), name: MELON_CAT.into(), codes: vec![] });
            }
            cats.last_mut().unwrap().codes.push(MchCode { enabled: num != "0", name, lines: vec![] });
            in_code = true;
        } else if in_code {
            if let Some(c) = cats.last_mut().and_then(|c| c.codes.last_mut()) {
                c.lines.push(line.into());
            }
        }
    }
    cats
}

pub fn write_mch(cats: &[MchCat]) -> String {
    let mut out = String::new();
    for c in cats {
        out += &format!("{}\r\n\r\n", c.header);
        for code in &c.codes {
            out += &format!("CODE {} {}\r\n{}\r\n\r\n", if code.enabled { 1 } else { 0 }, code.name, code.lines.join("\r\n"));
        }
    }
    out
}

/// « A+B+C+D » -> ["A B", "C D"] ; None si ce n'est pas un code Action Replay DS.
pub fn ar_pairs(code: &str) -> Option<Vec<String>> {
    let parts: Vec<&str> = code.split(|c: char| c == '+' || c.is_whitespace()).filter(|s| !s.is_empty()).collect();
    if parts.is_empty() || !parts.len().is_multiple_of(2) || !parts.iter().all(|p| p.len() == 8 && p.chars().all(|c| c.is_ascii_hexdigit())) {
        return None;
    }
    Some(parts.chunks(2).map(|p| format!("{} {}", p[0].to_uppercase(), p[1].to_uppercase())).collect())
}

/// melonDS n'accepte-t-il qu'un code actif à la fois ? (non ; réglable pour les tests)
pub static MELON_SINGLE: AtomicBool = AtomicBool::new(false);
pub static RETROARCH_SINGLE: AtomicBool = AtomicBool::new(false);

mod melon {
    use super::*;

    pub fn config(emu: &Emulator) -> PathBuf {
        let d = util::dirname(Path::new(&emu.exe));
        let found = [
            d.join("melonDS.toml"),
            appdata().join("melonDS").join("melonDS.toml"),
            localappdata().join("melonDS").join("melonDS.toml"),
            d.join("melonDS.ini"),
            appdata().join("melonDS").join("melonDS.ini"),
        ]
        .into_iter()
        .find(|f| f.exists());
        // Jamais lancé : réglages créés à côté de l'exécutable (melonDS les y lit en priorité)
        found.unwrap_or_else(|| d.join("melonDS.toml"))
    }

    pub fn file(emu: &Emulator, rom: &Path) -> PathBuf {
        static CHEAT_PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^\s*CheatFilePath\s*=\s*"?([^"\r\n]*)"?"#).unwrap());
        let cfg_file = config(emu);
        let cfg = read_text(&cfg_file).unwrap_or_default();
        let mut dir = CHEAT_PATH.captures(&cfg).map(|m| m[1].trim().to_string()).unwrap_or_default();
        if !dir.is_empty() && util::ext_lower(&cfg_file) == ".toml" {
            dir = dir.replace("\\\\", "\\"); // chaîne toml : « C:\\Jeux »
        }
        let base = if dir.is_empty() { util::dirname(rom) } else { PathBuf::from(dir) };
        base.join(format!("{}.mch", rom_stem(rom)))
    }

    pub fn active(emu: &Emulator, rom: &Path) -> Vec<String> {
        parse_mch(&read_text(&file(emu, rom)).unwrap_or_default())
            .into_iter()
            .flat_map(|c| c.codes)
            .filter(|c| c.enabled)
            .map(|c| norm_code(&c.lines.join("")))
            .collect()
    }

    pub fn set(emu: &Emulator, rom: &Path, cheat: &Cheat, on: bool) -> Result<()> {
        let file = file(emu, rom);
        let mut cats = parse_mch(&read_text(&file).unwrap_or_default());
        let key = norm_code(&cheat.code);
        let same = |c: &MchCode| norm_code(&c.lines.join("")) == key;
        if on && MELON_SINGLE.load(Ordering::SeqCst) {
            // un seul code : les nôtres sont supprimés, ceux ajoutés à la main seulement désactivés
            for c in cats.iter_mut().filter(|c| c.name == MELON_CAT) {
                c.codes.retain(same);
            }
            for c in cats.iter_mut().flat_map(|x| x.codes.iter_mut()) {
                if !same(c) {
                    c.enabled = false;
                }
            }
        }
        if on {
            let mut hit = false;
            for c in cats.iter_mut().flat_map(|x| x.codes.iter_mut()).filter(|c| same(c)) {
                c.enabled = true;
                hit = true;
            }
            if !hit {
                let at = match cats.iter().position(|c| c.name == MELON_CAT) {
                    Some(i) => i,
                    None => {
                        cats.push(MchCat { header: format!("CAT {MELON_CAT}"), name: MELON_CAT.into(), codes: vec![] });
                        cats.len() - 1
                    }
                };
                static NL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\r\n]+").unwrap());
                let name: String = NL.replace_all(&cheat.desc, " ").chars().take(120).collect();
                cats[at].codes.push(MchCode { enabled: true, name, lines: ar_pairs(&cheat.code).unwrap_or_default() });
            }
        } else {
            // Retirer : supprimé de notre rubrique, seulement désactivé ailleurs (codes ajoutés à la main)
            for c in cats.iter_mut() {
                if c.name == MELON_CAT {
                    c.codes.retain(|x| !same(x));
                }
            }
            for c in cats.iter_mut().flat_map(|x| x.codes.iter_mut()) {
                if same(c) {
                    c.enabled = false;
                }
            }
        }
        cats.retain(|c| !c.codes.is_empty() || c.name != MELON_CAT);
        write_safe(&file, &write_mch(&cats))?;
        if on {
            let cfg = config(emu);
            let text = read_text(&cfg).unwrap_or_default();
            // melonDS 1.x (toml) : réglage de la fenêtre (Instance0), et à la racine pour les versions qui l'y lisent.
            // melonDS 0.9 (ini) : EnableCheats=1.
            let next = if util::ext_lower(&cfg) == ".ini" {
                static ONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^EnableCheats = 1$").unwrap());
                ONE.replace(&set_ini_key(&text, None, "EnableCheats", "1"), "EnableCheats=1").into_owned()
            } else {
                set_ini_key(&set_ini_key(&text, None, "EnableCheats", "true"), Some("Instance0"), "EnableCheats", "true")
            };
            write_safe(&cfg, &next)?;
        }
        Ok(())
    }
}

// ---------- RetroArch ----------

/// Un code d'un fichier .cht : (clé sans le préfixe « cheatN_ », valeur), dans l'ordre du fichier.
pub type ChtEntry = Vec<(String, String)>;

fn get<'a>(e: &'a ChtEntry, k: &str) -> Option<&'a str> {
    e.iter().find(|(x, _)| x == k).map(|(_, v)| v.as_str())
}
fn set(e: &mut ChtEntry, k: &str, v: String) {
    match e.iter_mut().find(|(x, _)| x == k) {
        Some(slot) => slot.1 = v,
        None => e.push((k.to_string(), v)),
    }
}

/// Fichier .cht de RetroArch -> liste de codes.
pub fn parse_cht_entries(text: &str) -> Vec<ChtEntry> {
    static KV: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^\s*([A-Za-z0-9_]+)\s*=\s*"?(.*?)"?\s*$"#).unwrap());
    static CHEAT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^cheat(\d+)_([A-Za-z0-9_]+)$").unwrap());
    let mut kv: ChtEntry = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(m) = KV.captures(line) {
            set(&mut kv, &m[1], m[2].to_string());
        }
    }
    let n = get(&kv, "cheats").and_then(|v| v.trim().parse::<f64>().ok()).filter(|n| n.is_finite() && *n > 0.0).map(|n| n.ceil() as usize).unwrap_or(0);
    (0..n)
        .map(|i| {
            let mut e = ChtEntry::new();
            for (k, v) in &kv {
                if let Some(m) = CHEAT.captures(k) {
                    if m[1].parse::<usize>().ok() == Some(i) {
                        set(&mut e, &m[2], v.clone());
                    }
                }
            }
            e
        })
        .collect()
}

pub fn write_cht_entries(entries: &[ChtEntry]) -> String {
    let mut out = format!("cheats = {}\n\n", entries.len());
    for (i, e) in entries.iter().enumerate() {
        for (k, v) in e {
            out += &format!("cheat{i}_{k} = \"{}\"\n", v.replace('"', "'"));
        }
        out.push('\n');
    }
    out
}

fn value_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".into(),
        other => other.to_string(),
    }
}

mod retroarch {
    use super::*;

    pub struct Dirs {
        pub cfg_file: PathBuf,
        pub cheats: PathBuf,
    }

    pub fn dirs(emu: &Emulator) -> Dirs {
        static DB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^\s*cheat_database_path\s*=\s*"([^"]*)""#).unwrap());
        let d = util::dirname(Path::new(&emu.exe));
        let cfg_file = [d.join("retroarch.cfg"), appdata().join("RetroArch").join("retroarch.cfg")].into_iter().find(|f| f.exists());
        let cfg = cfg_file.as_deref().and_then(read_text).unwrap_or_default();
        let v = DB.captures(&cfg).map(|m| m[1].to_string());
        let cheats = retroarch_dir(&d, v.as_deref(), d.join("cheats"));
        Dirs { cfg_file: cfg_file.unwrap_or_else(|| d.join("retroarch.cfg")), cheats }
    }

    /// Nom du cœur tel que RetroArch range les triches (« mGBA », « Snes9x »), d'après « -L cores\x_libretro.dll ».
    pub fn core_name(emu: &Emulator) -> Option<String> {
        static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^\s*corename\s*=\s*"([^"]+)""#).unwrap());
        let core = retroarch_core(&emu.args)?;
        let info = read_text(&util::dirname(Path::new(&emu.exe)).join("info").join(format!("{core}_libretro.info"))).unwrap_or_default();
        NAME.captures(&info).map(|m| m[1].to_string())
    }

    pub fn file(emu: &Emulator, rom: &Path) -> Result<PathBuf> {
        let Some(core) = core_name(emu) else {
            bail!("Cœur RetroArch inconnu : ajoute « -L cores\\…_libretro.dll » aux arguments de l'émulateur.");
        };
        Ok(dirs(emu).cheats.join(core).join(format!("{}.cht", rom_stem(rom))))
    }

    pub fn active(emu: &Emulator, rom: &Path) -> Result<Vec<String>> {
        let f = file(emu, rom)?;
        Ok(parse_cht_entries(&read_text(&f).unwrap_or_default())
            .iter()
            .filter(|e| get(e, "enable") == Some("true"))
            .map(|e| norm_code(get(e, "code").unwrap_or("")))
            .collect())
    }

    pub fn set_cheat(emu: &Emulator, rom: &Path, cheat: &Cheat, on: bool) -> Result<()> {
        static APPLY_TRUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^\s*apply_cheats_after_load\s*=\s*"true""#).unwrap());
        static APPLY_ANY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*apply_cheats_after_load\s*=").unwrap());
        static APPLY_VALUE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^(\s*apply_cheats_after_load\s*=\s*)"[^"]*""#).unwrap());
        let file = file(emu, rom)?;
        let mut entries = parse_cht_entries(&read_text(&file).unwrap_or_default());
        let key = norm_code(&cheat.code);
        let same = |e: &ChtEntry| norm_code(get(e, "code").unwrap_or("")) == key;
        if on {
            if RETROARCH_SINGLE.load(Ordering::SeqCst) {
                entries.retain(same);
            }
            match entries.iter_mut().find(|e| same(e)) {
                Some(hit) => set(hit, "enable", "true".into()),
                None => {
                    let mut e: ChtEntry = cheat.extra.iter().flatten().map(|(k, v)| (k.clone(), value_string(v))).collect();
                    set(&mut e, "desc", cheat.desc.clone());
                    set(&mut e, "code", cheat.code.clone());
                    set(&mut e, "enable", "true".into());
                    entries.push(e);
                }
            }
        } else {
            entries.retain(|e| !same(e));
        }
        write_safe(&file, &write_cht_entries(&entries))?;
        if on {
            let cfg_file = dirs(emu).cfg_file;
            if let Some(text) = read_text(&cfg_file) {
                if !APPLY_TRUE.is_match(&text) {
                    let next = if APPLY_ANY.is_match(&text) {
                        APPLY_VALUE.replace(&text, "${1}\"true\"").into_owned()
                    } else {
                        let nl = eol(&text);
                        format!("{}{nl}apply_cheats_after_load = \"true\"{nl}", text.trim_end())
                    };
                    write_safe(&cfg_file, &next)?;
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Writer {
    MelonDS,
    RetroArch,
}

fn writer_for(emu: &Emulator) -> Option<Writer> {
    match profile_for_exe(&emu.exe)?.name {
        "melonDS" => Some(Writer::MelonDS),
        "RetroArch" => Some(Writer::RetroArch),
        _ => None,
    }
}

impl Writer {
    fn single(self) -> bool {
        match self {
            Writer::MelonDS => MELON_SINGLE.load(Ordering::SeqCst),
            Writer::RetroArch => RETROARCH_SINGLE.load(Ordering::SeqCst),
        }
    }
    fn can_use(self, cheat: &Cheat) -> bool {
        match self {
            Writer::MelonDS => ar_pairs(&cheat.code).is_some(),
            Writer::RetroArch => !cheat.code.is_empty(),
        }
    }
    fn active(self, emu: &Emulator, rom: &Path) -> Result<Vec<String>> {
        match self {
            Writer::MelonDS => Ok(melon::active(emu, rom)),
            Writer::RetroArch => retroarch::active(emu, rom),
        }
    }
    fn file(self, emu: &Emulator, rom: &Path) -> Result<PathBuf> {
        match self {
            Writer::MelonDS => Ok(melon::file(emu, rom)),
            Writer::RetroArch => retroarch::file(emu, rom),
        }
    }
    fn set(self, emu: &Emulator, rom: &Path, cheat: &Cheat, on: bool) -> Result<()> {
        match self {
            Writer::MelonDS => melon::set(emu, rom, cheat, on),
            Writer::RetroArch => retroarch::set_cheat(emu, rom, cheat, on),
        }
    }
}

/// L'émulateur sait-il recevoir des codes ?
pub fn supports(emu: &Emulator) -> bool {
    match writer_for(emu) {
        Some(Writer::RetroArch) => retroarch::core_name(emu).is_some(),
        Some(Writer::MelonDS) => true,
        None => false,
    }
}

/// Codes actifs dans l'émulateur pour cette ROM (codes normalisés).
pub fn active_cheats(emu: &Emulator, rom: &str) -> Vec<String> {
    writer_for(emu).and_then(|w| w.active(emu, Path::new(rom)).ok()).unwrap_or_default()
}

/// Résultat de `use_cheat` : codes actifs, fichier de triches, un seul code à la fois ?
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct UseCheat {
    pub active: Vec<String>,
    pub file: String,
    pub single: bool,
}

fn emu_name(emu: &Emulator) -> &str {
    if emu.name.is_empty() {
        "Cet émulateur"
    } else {
        &emu.name
    }
}

/// Ajoute (`on`) ou retire un code. Renvoie la nouvelle liste des codes actifs.
pub fn use_cheat(emu: &Emulator, rom: &str, cheat: &Cheat, on: bool) -> Result<UseCheat> {
    let Some(w) = writer_for(emu) else { bail!("{} ne sait pas encore recevoir les codes automatiquement.", emu_name(emu)) };
    if on && !w.can_use(cheat) {
        bail!("Ce code n'est pas dans un format que {} comprend.", emu.name);
    }
    let rom = Path::new(rom);
    w.set(emu, rom, cheat, on)?;
    Ok(UseCheat { active: w.active(emu, rom)?, file: util::lossy(&w.file(emu, rom)?), single: w.single() })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cheat(desc: &str, code: &str) -> Cheat {
        Cheat { desc: desc.into(), code: code.into(), extra: None }
    }

    // Port de test/cheatinstall.js
    #[test]
    fn triches_dans_l_emulateur() {
        let tmp = tempfile::tempdir().unwrap();
        let _env = util::testenv::isolate(&tmp.path().join("home")); // aucune config « globale » de l'utilisateur
        let write = |p: &str, text: &str| {
            let f = util::join_rel(tmp.path(), p);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(&f, text).unwrap();
            util::lossy(&f)
        };
        let read = |p: &str| fs::read_to_string(util::join_rel(tmp.path(), p)).unwrap();
        let re = |p: &str, t: &str| assert!(Regex::new(p).unwrap().is_match(t), "{p} ne correspond pas à {t:?}");
        let money = cheat("Max Money", "94000130+FFFB0000+B2101D40+00000000");
        let walls = cheat("Walk Through Walls", "1205DAA2+00000200");

        // ---------- melonDS ----------
        let melon = Emulator { name: "melonDS".into(), exe: write("melonds/melonDS.exe", ""), args: "\"{rom}\"".into(), ..Default::default() };
        let rom = write("roms/Pokémon Version Noire - ROM Hélio.nds", "");
        assert!(supports(&melon));

        let r = use_cheat(&melon, &rom, &money, true).unwrap();
        assert_eq!(r.active, [norm_code(&money.code)]);
        assert_eq!(r.file, util::lossy(&tmp.path().join("roms").join("Pokémon Version Noire - ROM Hélio.mch")), ".mch à côté de la ROM");
        assert_eq!(read("roms/Pokémon Version Noire - ROM Hélio.mch"), "CAT Launcher ROM\r\n\r\nCODE 1 Max Money\r\n94000130 FFFB0000\r\nB2101D40 00000000\r\n\r\n");
        re(r"(?m)^EnableCheats = true$[\s\S]*\[Instance0\]\r?\nEnableCheats = true", &read("melonds/melonDS.toml"));

        use_cheat(&melon, &rom, &walls, true).unwrap();
        assert_eq!(active_cheats(&melon, &rom).len(), 2, "plusieurs codes à la fois");
        use_cheat(&melon, &rom, &money, true).unwrap();
        assert_eq!(parse_mch(&read("roms/Pokémon Version Noire - ROM Hélio.mch"))[0].codes.len(), 2, "pas de doublon");

        let r = use_cheat(&melon, &rom, &money, false).unwrap();
        assert_eq!(r.active, [norm_code(&walls.code)], "retiré");

        // Codes ajoutés à la main dans melonDS : gardés ; retirer un des leurs le désactive seulement
        let rom2 = write("roms/Autre.nds", "");
        write("roms/Autre.mch", "CAT Mes codes\r\n\r\nCODE 1 Infinite HP\r\n12345678 00000063\r\n\r\n");
        use_cheat(&melon, &rom2, &money, true).unwrap();
        let cats = parse_mch(&read("roms/Autre.mch"));
        let summary: Vec<(String, usize)> = cats.iter().map(|c| (c.name.clone(), c.codes.len())).collect();
        assert_eq!(summary, [("Mes codes".to_string(), 1), ("Launcher ROM".to_string(), 1)]);
        use_cheat(&melon, &rom2, &cheat("Infinite HP", "12345678+00000063"), false).unwrap();
        let cats = parse_mch(&read("roms/Autre.mch"));
        assert!(!cats[0].codes[0].enabled, "code de l'utilisateur désactivé, pas supprimé");

        // Config existante : réglages gardés, EnableCheats remplacé
        let toml = util::join_rel(tmp.path(), "melonds/melonDS.toml");
        fs::write(&toml, "SaveFilePath = \"\"\n\n[Instance0]\nEnableCheats = false\nAudio = 1\n\n[Instance0.Keyboard]\nA = 65\n").unwrap();
        use_cheat(&melon, &rom, &money, true).unwrap();
        let t = read("melonds/melonDS.toml");
        re(r"\[Instance0\]\nEnableCheats = true\nAudio = 1", &t);
        re(r"\[Instance0\.Keyboard\]\nA = 65", &t);
        assert_eq!(t.matches("EnableCheats").count(), 2);

        // Dossier de triches choisi dans melonDS
        let mch_dir = util::lossy(&tmp.path().join("mch"));
        fs::write(&toml, format!("[Instance0]\nCheatFilePath = \"{}\"\n", mch_dir.replace('\\', "\\\\"))).unwrap();
        assert_eq!(
            use_cheat(&melon, &rom, &money, true).unwrap().file,
            util::lossy(&tmp.path().join("mch").join("Pokémon Version Noire - ROM Hélio.mch")),
            "CheatFilePath (chaîne toml échappée)"
        );

        // Code qui n'est pas de l'Action Replay DS
        assert!(use_cheat(&melon, &rom, &cheat("Game Genie", "SXIOPO"), true).unwrap_err().to_string().contains("format"));

        // Un seul code à la fois : l'ancien est supprimé avant d'ajouter le nouveau
        let rom3 = write("roms/Unique.nds", "");
        MELON_SINGLE.store(true, Ordering::SeqCst);
        use_cheat(&melon, &rom3, &money, true).unwrap();
        let r = use_cheat(&melon, &rom3, &walls, true).unwrap();
        MELON_SINGLE.store(false, Ordering::SeqCst);
        assert_eq!(r.active, [norm_code(&walls.code)]);
        assert_eq!(parse_mch(&fs::read_to_string(&r.file).unwrap())[0].codes.len(), 1, "l'ancien code est supprimé");

        // ---------- RetroArch ----------
        let ra = write("RetroArch/retroarch.exe", "");
        write("RetroArch/info/mgba_libretro.info", "display_name = \"Nintendo - Game Boy Advance (mGBA)\"\ncorename = \"mGBA\"\n");
        write("RetroArch/retroarch.cfg", "apply_cheats_after_load = \"false\"\ncheat_database_path = \":\\cheats\"\nvideo_fullscreen = \"true\"\n");
        let rae = Emulator { name: "RetroArch (mgba)".into(), exe: ra.clone(), args: "-L \"{emudir}\\cores\\mgba_libretro.dll\" -f \"{rom}\"".into(), ..Default::default() };
        let gba = write("roms/Pokemon - Emerald Version (USA, Europe).gba", "");
        assert!(supports(&rae));
        assert!(!supports(&Emulator { name: "RetroArch".into(), exe: ra.clone(), args: "\"{rom}\"".into(), ..Default::default() }), "sans cœur : on ne sait pas où ranger");

        let mut extra = Map::new();
        extra.insert("handler".into(), Value::from("0"));
        extra.insert("address".into(), Value::from("0"));
        let gs = Cheat { desc: "Infinite Money".into(), code: "82025838+0000".into(), extra: Some(extra) };
        let r = use_cheat(&rae, &gba, &gs, true).unwrap();
        assert_eq!(r.file, util::lossy(&tmp.path().join("RetroArch").join("cheats").join("mGBA").join("Pokemon - Emerald Version (USA, Europe).cht")));
        let entries = parse_cht_entries(&fs::read_to_string(&r.file).unwrap());
        let want: ChtEntry = [("handler", "0"), ("address", "0"), ("desc", "Infinite Money"), ("code", "82025838+0000"), ("enable", "true")]
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        assert_eq!(entries, vec![want]);
        re(r#"(?m)^apply_cheats_after_load = "true"$"#, &read("RetroArch/retroarch.cfg"));
        re(r#"(?m)^video_fullscreen = "true"$"#, &read("RetroArch/retroarch.cfg"));
        use_cheat(&rae, &gba, &cheat("Max Items", "82005274+0063"), true).unwrap();
        assert_eq!(active_cheats(&rae, &gba).len(), 2);
        assert_eq!(use_cheat(&rae, &gba, &gs, false).unwrap().active, [norm_code("82005274+0063")]);

        // Émulateur sans écriture automatique
        let duck = Emulator { name: "DuckStation".into(), exe: "C:/x/duckstation-qt-x64-ReleaseLTCG.exe".into(), ..Default::default() };
        assert!(!supports(&duck));
        assert!(use_cheat(&duck, "x.cue", &money, true).unwrap_err().to_string().contains("pas encore"));
    }
}
