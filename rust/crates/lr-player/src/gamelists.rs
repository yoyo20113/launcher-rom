//! Ajoute un jeu à la liste de jeux d'un émulateur (dans son propre fichier de réglages), pour que
//! ses réglages par jeu (clic droit -> Propriétés, profil de jeu...) soient accessibles (port de lib/gamelists.js).
//!
//! On ne crée jamais un fichier de réglages : s'il n'existe pas, l'émulateur n'a jamais été ouvert et
//! c'est lui qui doit le créer (premier lancement, assistant de configuration). On n'ajoute qu'une ligne,
//! et l'ancien fichier est gardé à côté en « .bak-launcher ».
//!
//! Ouverture directe de la fenêtre du jeu dans l'émulateur (`open_in_emulator`) : le script PowerShell
//! `uiauto.ps1` de la version JS est embarqué tel quel dans la crate (`include_bytes!`), écrit dans le dossier
//! temporaire puis lancé avec `powershell.exe`, comme en JS. Il pilote l'interface de l'émulateur par
//! UI Automation et messages Win32 (mémoire allouée dans le processus de l'émulateur pour la liste de Cemu) :
//! le garder à l'identique évite de refaire, sans pouvoir le tester ici, un pilotage déjà mis au point.

use anyhow::{bail, Result};
use lr_base::profiles::profile_for_exe;
use lr_base::Emulator;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::util::{self, appdata, docs, fwd, inside, localappdata, same_path};

// ---------- INI ligne à ligne (on garde tout le reste du fichier tel quel) ----------

/// Fin de ligne du texte et ses lignes.
pub fn split_lines(text: &str) -> (&'static str, Vec<String>) {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    (eol, text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string()).collect())
}

static SECTION_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\[.*\]\s*$").unwrap());

/// Section `[name]` : (ligne de l'en-tête, fin exclue, sans les lignes vides de fin).
pub fn section_of(lines: &[String], name: &str) -> Option<(usize, usize)> {
    let want = format!("[{}]", name.to_lowercase());
    let start = lines.iter().position(|l| l.trim().to_lowercase() == want)?;
    let mut end = lines.iter().enumerate().position(|(i, l)| i > start && SECTION_LINE.is_match(l)).unwrap_or(lines.len());
    while end - 1 > start && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    Some((start, end))
}

/// `cle = valeur` (insensible à la casse) ; la valeur est le groupe 1.
pub fn key_re(key: &str) -> Regex {
    Regex::new(&format!(r"(?i)^\s*{}\s*=\s*(.*?)\s*$", regex::escape(key))).unwrap()
}

fn values_of(lines: &[String], sec: (usize, usize), key: &str) -> Vec<String> {
    let re = key_re(key);
    lines[sec.0 + 1..sec.1].iter().filter_map(|l| re.captures(l).map(|c| c[1].to_string())).collect()
}

/// Ajoute `new_lines` à la fin de la section (créée si absente).
pub fn append_to_section(lines: &mut Vec<String>, name: &str, new_lines: Vec<String>) {
    if let Some((_, end)) = section_of(lines, name) {
        lines.splice(end..end, new_lines);
    } else {
        while lines.last().is_some_and(|l| l.trim().is_empty()) {
            lines.pop();
        }
        lines.push(format!("[{name}]"));
        lines.extend(new_lines);
        lines.push(String::new());
    }
}

// ---------- Une fonction par format : (texte, jeu) -> nouveau texte, ou None si le jeu y est déjà ----------

/// Le jeu à ajouter : la ROM et le dossier à déclarer.
#[derive(Debug, Clone)]
pub struct GameRef {
    pub rom: String,
    pub dir: String,
}

pub mod edits {
    use super::*;

    static ISO_PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*ISOPath(\d+)\s*=\s*(.*?)\s*$").unwrap());
    static RECURSIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*RecursiveISOPaths\s*=\s*true\s*$").unwrap());
    static ISO_COUNT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*ISOPaths\s*=").unwrap());

    /// Dolphin : [General] ISOPaths = N, ISOPath0 = dossier...
    pub fn dolphin(text: &str, g: &GameRef) -> Result<Option<String>> {
        let (eol, mut lines) = split_lines(text);
        let sec = section_of(&lines, "General");
        let mut paths = Vec::new();
        let mut recursive = false;
        if let Some((s, e)) = sec {
            for l in &lines[s + 1..e] {
                if let Some(m) = ISO_PATH.captures(l) {
                    paths.push(m[2].to_string());
                }
                if RECURSIVE.is_match(l) {
                    recursive = true;
                }
            }
        }
        if paths.iter().any(|p| same_path(p, &g.dir) || (recursive && inside(&g.dir, p))) {
            return Ok(None);
        }
        let n = paths.len();
        if let Some((s, e)) = sec {
            if let Some(at) = (s + 1..e).find(|&i| ISO_COUNT.is_match(&lines[i])) {
                lines.remove(at);
            }
        }
        append_to_section(&mut lines, "General", vec![format!("ISOPaths = {}", n + 1), format!("ISOPath{n} = {}", fwd(&g.dir))]);
        Ok(Some(lines.join(eol)))
    }

    /// PCSX2 et DuckStation : [GameList] Paths = dossier (une ligne par dossier), RecursivePaths = dossier
    pub fn game_list_paths(text: &str, g: &GameRef) -> Result<Option<String>> {
        let (eol, mut lines) = split_lines(text);
        if let Some(sec) = section_of(&lines, "GameList") {
            let plain = values_of(&lines, sec, "Paths");
            let recursive = values_of(&lines, sec, "RecursivePaths");
            if plain.iter().any(|p| same_path(p, &g.dir)) || recursive.iter().any(|p| same_path(p, &g.dir) || inside(&g.dir, p)) {
                return Ok(None);
            }
        }
        append_to_section(&mut lines, "GameList", vec![format!("Paths = {}", g.dir)]);
        Ok(Some(lines.join(eol)))
    }

    static FILE_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*FileName(\d+)\s*=\s*(.*?)\s*$").unwrap());

    /// PPSSPP : pas de dossiers de jeux, mais une liste « Récents » ([Recent] FileName0 = jeu, ...) affichée à l'accueil
    pub fn ppsspp(text: &str, g: &GameRef) -> Result<Option<String>> {
        let (eol, mut lines) = split_lines(text);
        let mut files: BTreeMap<u64, String> = BTreeMap::new();
        if let Some((s, e)) = section_of(&lines, "Recent") {
            for i in (s + 1..e).rev() {
                if let Some(m) = FILE_NAME.captures(&lines[i]) {
                    files.insert(m[1].parse().unwrap_or(u64::MAX), m[2].to_string());
                    lines.remove(i);
                }
            }
        }
        let list: Vec<String> = files.into_values().filter(|f| !f.is_empty()).collect();
        if list.iter().any(|f| same_path(f, &g.rom)) {
            return Ok(None);
        }
        let all: Vec<String> = std::iter::once(fwd(&g.rom)).chain(list).enumerate().map(|(i, f)| format!("FileName{i} = {f}")).collect();
        append_to_section(&mut lines, "Recent", all);
        Ok(Some(lines.join(eol)))
    }

    fn xml_esc(s: &str) -> String {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
    }
    fn xml_unesc(s: &str) -> String {
        s.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
    }
    static GAME_PATHS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"([ \t]*)<GamePaths\s*/>|([ \t]*)<GamePaths>([\s\S]*?)</GamePaths>").unwrap());
    static ENTRY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<Entry>([\s\S]*?)</Entry>").unwrap());

    /// Cemu : <GamePaths><Entry>dossier</Entry></GamePaths> dans settings.xml (dossiers parcourus en profondeur)
    pub fn cemu(text: &str, g: &GameRef) -> Result<Option<String>> {
        let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let block = GAME_PATHS.captures(text);
        let entries: Vec<String> = block
            .as_ref()
            .and_then(|b| b.get(3))
            .map(|inner| ENTRY.captures_iter(inner.as_str()).map(|m| xml_unesc(m[1].trim())).collect())
            .unwrap_or_default();
        if entries.iter().any(|e| same_path(e, &g.dir) || inside(&g.dir, e)) {
            return Ok(None);
        }
        let indent = match &block {
            Some(b) => b.get(1).or(b.get(2)).map(|m| m.as_str()).unwrap_or(""),
            None => "    ",
        };
        let all: Vec<String> = entries.iter().cloned().chain(std::iter::once(fwd(&g.dir))).map(|e| format!("{indent}    <Entry>{}</Entry>", xml_esc(&e))).collect();
        let xml = format!("{indent}<GamePaths>{eol}{}{eol}{indent}</GamePaths>", all.join(eol));
        if let Some(b) = &block {
            return Ok(Some(text.replacen(b.get(0).unwrap().as_str(), &xml, 1)));
        }
        if !text.contains("</content>") {
            bail!("settings.xml de Cemu non reconnu.");
        }
        Ok(Some(text.replacen("</content>", &format!("{xml}{eol}</content>"), 1)))
    }

    static QT_SIZE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^\s*Paths\\gamedirs\\size\s*=").unwrap());
    static QT_DIR: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)^\s*Paths\\gamedirs\\(\d+)\\(path|deep_scan)\s*=\s*(.*?)\s*$").unwrap());

    /// Azahar / Citra / Yuzu et forks (Qt) : [UI] Paths\gamedirs\size=N, Paths\gamedirs\1\path=dossier...
    pub fn qt_game_dirs(text: &str, g: &GameRef) -> Result<Option<String>> {
        let (eol, mut lines) = split_lines(text);
        let Some((s, e)) = section_of(&lines, "UI") else { bail!("section [UI] introuvable.") };
        let size_at = (s + 1..e).find(|&i| QT_SIZE.is_match(&lines[i]));
        let mut last: Option<usize> = size_at;
        let mut dirs: BTreeMap<u64, (Option<String>, Option<String>)> = BTreeMap::new();
        for (i, l) in lines.iter().enumerate().take(e).skip(s + 1) {
            let Some(m) = QT_DIR.captures(l) else { continue };
            last = Some(i);
            let d = dirs.entry(m[1].parse().unwrap_or(u64::MAX)).or_default();
            if m[2].eq_ignore_ascii_case("path") {
                d.0 = Some(m[3].to_string());
            } else {
                d.1 = Some(m[3].to_string());
            }
        }
        let known: Vec<_> = dirs.into_values().collect();
        let hit = known.iter().any(|(path, deep)| {
            let p = path.as_deref().unwrap_or("");
            same_path(p, &g.dir) || (deep.as_deref().is_some_and(|d| d.to_lowercase().contains("true")) && inside(&g.dir, p))
        });
        if hit {
            return Ok(None);
        }
        let declared = size_at
            .and_then(|i| lines[i].split('=').nth(1).and_then(|v| v.trim().parse::<f64>().ok()))
            .filter(|n| n.is_finite())
            .map(|n| n as i64)
            .unwrap_or(0);
        let n = (known.len() as i64).max(declared) + 1;
        let k = format!("Paths\\gamedirs\\{n}");
        let entry = vec![
            format!("{k}\\path={}", fwd(&g.dir)),
            format!("{k}\\deep_scan\\default=true"),
            format!("{k}\\deep_scan=false"),
            format!("{k}\\expanded\\default=true"),
            format!("{k}\\expanded=true"),
        ];
        let at = last.map(|l| l + 1).unwrap_or(e);
        lines.splice(at..at, entry);
        let size_line = format!("Paths\\gamedirs\\size={n}");
        match size_at {
            Some(i) => lines[i] = size_line,
            None => lines.insert(s + 1, size_line),
        }
        Ok(Some(lines.join(eol)))
    }

    /// Ryujinx : "game_dirs": [ ... ] dans Config.json
    pub fn ryujinx(text: &str, g: &GameRef) -> Result<Option<String>> {
        let mut cfg: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))?;
        let dirs: Vec<serde_json::Value> = cfg.get("game_dirs").and_then(|v| v.as_array()).cloned().unwrap_or_default();
        if dirs.iter().any(|d| d.as_str().is_some_and(|d| same_path(d, &g.dir))) {
            return Ok(None);
        }
        let mut all = dirs;
        all.push(serde_json::Value::from(g.dir.clone()));
        match cfg.as_object_mut() {
            Some(o) => {
                o.insert("game_dirs".into(), serde_json::Value::Array(all));
            }
            None => bail!("Config.json de Ryujinx non reconnu."),
        }
        Ok(Some(serde_json::to_string_pretty(&cfg)?))
    }

    /// Flycast : [config] Dreamcast.ContentPath = dossier1;dossier2
    pub fn flycast(text: &str, g: &GameRef) -> Result<Option<String>> {
        let (eol, mut lines) = split_lines(text);
        let re = key_re("Dreamcast.ContentPath");
        let at = section_of(&lines, "config").and_then(|(s, e)| (s + 1..e).find(|&i| re.is_match(&lines[i])));
        let list: Vec<String> = match at {
            Some(i) => re.captures(&lines[i]).unwrap()[1].split(';').filter(|s| !s.is_empty()).map(String::from).collect(),
            None => vec![],
        };
        if list.iter().any(|p| same_path(p, &g.dir) || inside(&g.dir, p)) {
            return Ok(None);
        }
        let mut all = list;
        all.push(g.dir.clone());
        let line = format!("Dreamcast.ContentPath = {}", all.join(";"));
        match at {
            Some(i) => lines[i] = line,
            None => append_to_section(&mut lines, "config", vec![line]),
        }
        Ok(Some(lines.join(eol)))
    }
}

// ---------- Émulateurs : où est le fichier, quel format, où trouver les réglages du jeu ----------

type EditFn = fn(&str, &GameRef) -> Result<Option<String>>;

/// L'émulateur sait être piloté par uiauto.ps1 (`kind`) ; regex des entrées de son menu clic droit.
#[derive(Debug, Clone, Copy)]
pub struct Auto {
    pub kind: &'static str,
    pub settings: Option<&'static str>,
    pub graphic_packs: Option<&'static str>,
}

pub struct Spec {
    pub edit: EditFn,
    pub hint: &'static str,
    portable: Option<fn(&Path) -> bool>,
    files: fn(&Path, &Path) -> Vec<PathBuf>,
    pub auto: Option<Auto>,
}

const QT_AUTO: Auto = Auto { kind: "qt", settings: Some("^(Properties|Propri[ée]t[ée]s)$"), graphic_packs: None };
const PROPS: &str = "clic droit sur le jeu → Propriétés";

fn has(d: &Path, name: &str) -> bool {
    d.join(name).exists()
}

/// Table SPECS (par nom de profil).
pub fn spec(name: &str) -> Option<Spec> {
    Some(match name {
        "Dolphin" => Spec {
            edit: edits::dolphin,
            hint: PROPS,
            portable: Some(|d| has(d, "portable.txt")),
            files: |d, _| {
                vec![
                    d.join("User").join("Config").join("Dolphin.ini"),
                    appdata().join("Dolphin Emulator").join("Config").join("Dolphin.ini"),
                    docs().join("Dolphin Emulator").join("Config").join("Dolphin.ini"),
                ]
            },
            auto: None,
        },
        "PCSX2" => Spec {
            edit: edits::game_list_paths,
            hint: PROPS,
            portable: Some(|d| has(d, "portable.ini") || has(d, "portable.txt")),
            files: |d, _| vec![d.join("inis").join("PCSX2.ini"), docs().join("PCSX2").join("inis").join("PCSX2.ini")],
            auto: None,
        },
        "DuckStation" => Spec {
            edit: edits::game_list_paths,
            hint: PROPS,
            portable: Some(|d| has(d, "portable.txt") || has(d, "settings.ini")),
            files: |d, _| {
                vec![d.join("settings.ini"), docs().join("DuckStation").join("settings.ini"), localappdata().join("DuckStation").join("settings.ini")]
            },
            auto: None,
        },
        "PPSSPP" => Spec {
            edit: edits::ppsspp,
            hint: "onglet « Récents » : clique sur le jeu → Créer une config de jeu",
            portable: Some(|d| !has(d, "installed.txt")),
            files: |d, _| {
                vec![
                    d.join("memstick").join("PSP").join("SYSTEM").join("ppsspp.ini"),
                    docs().join("PPSSPP").join("PSP").join("SYSTEM").join("ppsspp.ini"),
                ]
            },
            auto: None,
        },
        "Cemu" => Spec {
            edit: edits::cemu,
            hint: "clic droit sur le jeu → Edit game profile",
            portable: Some(|d| has(d, "portable")),
            files: |d, _| vec![d.join("portable").join("settings.xml"), d.join("settings.xml"), appdata().join("Cemu").join("settings.xml")],
            auto: Some(Auto { kind: "cemu", settings: Some("game profile|profil"), graphic_packs: Some("graphic|graphique") }),
        },
        "Azahar / Citra" => Spec {
            edit: edits::qt_game_dirs,
            hint: PROPS,
            portable: Some(|d| has(d, "user")),
            files: |d, _| {
                let mut v = vec![d.join("user").join("config").join("qt-config.ini")];
                v.extend(["Azahar", "Citra", "Lime3DS"].iter().map(|n| appdata().join(n).join("config").join("qt-config.ini")));
                v
            },
            auto: Some(QT_AUTO),
        },
        "Yuzu (fork)" => Spec {
            edit: edits::qt_game_dirs,
            hint: PROPS,
            portable: Some(|d| has(d, "user")),
            files: |d, exe| {
                vec![d.join("user").join("config").join("qt-config.ini"), appdata().join(util::stem(exe)).join("config").join("qt-config.ini")]
            },
            auto: Some(QT_AUTO),
        },
        "Ryujinx" => Spec {
            edit: edits::ryujinx,
            hint: "clic droit sur le jeu",
            portable: Some(|d| has(d, "portable")),
            files: |d, _| vec![d.join("portable").join("Config.json"), appdata().join("Ryujinx").join("Config.json")],
            auto: None,
        },
        "Flycast" => Spec {
            edit: edits::flycast,
            hint: "le jeu est dans sa liste",
            portable: None,
            files: |d, _| vec![d.join("emu.cfg"), appdata().join("flycast").join("emu.cfg")],
            auto: None,
        },
        _ => return None,
    })
}

fn spec_of(emu: &Emulator) -> Option<Spec> {
    profile_for_exe(&emu.exe).and_then(|p| spec(p.name))
}

/// Dossier à ajouter pour ce jeu. Jeu Wii U en dossier (…/Jeu/code/jeu.rpx) : le dossier qui contient « Jeu ».
pub fn game_dir(rom: &str) -> String {
    let p = Path::new(rom);
    let dir = util::dirname(p);
    if util::ext_lower(p) == ".rpx" && util::base_name(&dir).to_lowercase() == "code" {
        return util::lossy(&util::dirname(&util::dirname(&dir)));
    }
    util::lossy(&dir)
}

/// Fichier de réglages actuel de l'émulateur (None s'il n'a jamais été ouvert).
/// Émulateur portable (cas des installations du launcher) : uniquement le sien, jamais celui d'une autre installation.
pub fn settings_file(emu: &Emulator) -> Option<PathBuf> {
    let spec = spec_of(emu)?;
    let exe = Path::new(&emu.exe);
    let d = util::dirname(exe);
    let files = (spec.files)(&d, exe);
    let portable = spec.portable.is_some_and(|f| f(&d));
    let n = if portable { 1 } else { files.len() };
    files.into_iter().take(n).find(|f| f.exists())
}

/// L'émulateur tourne-t-il ? (il réécrirait ses réglages en quittant et ne verrait pas le jeu)
pub fn is_running(exe: &str) -> bool {
    let name = util::base_name(Path::new(exe));
    if name.is_empty() {
        return false;
    }
    let mut cmd = std::process::Command::new("tasklist");
    cmd.args(["/FI", &format!("IMAGENAME eq {name}"), "/NH", "/FO", "CSV"]);
    match util::hidden(&mut cmd).output() {
        Ok(out) => String::from_utf8_lossy(&out.stdout).to_lowercase().contains(&format!("\"{}\"", name.to_lowercase())),
        Err(_) => false,
    }
}

/// Résultat de `add_to_game_list` : status = added | present | running | noconfig | unsupported | error.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct GameListResult {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Ajoute le jeu à la liste de l'émulateur.
pub fn add_to_game_list(emu: &Emulator, rom: &str) -> GameListResult {
    add_to_game_list_with(emu, rom, &is_running)
}

/// Comme `add_to_game_list`, avec un test « l'émulateur tourne-t-il ? » donné (tests).
pub fn add_to_game_list_with(emu: &Emulator, rom: &str, running: &dyn Fn(&str) -> bool) -> GameListResult {
    let Some(spec) = spec_of(emu) else { return GameListResult { status: "unsupported".into(), ..Default::default() } };
    let hint = Some(spec.hint.to_string());
    let Some(file) = settings_file(emu) else { return GameListResult { status: "noconfig".into(), hint, ..Default::default() } };
    let file_s = Some(util::lossy(&file));
    let r: Result<&str> = (|| {
        let text = String::from_utf8_lossy(&fs::read(&file)?).into_owned();
        let Some(next) = (spec.edit)(&text, &GameRef { rom: rom.to_string(), dir: game_dir(rom) })? else { return Ok("present") };
        if running(&emu.exe) {
            return Ok("running");
        }
        let with = |suffix: &str| {
            let mut s = file.clone().into_os_string();
            s.push(suffix);
            PathBuf::from(s)
        };
        fs::copy(&file, with(".bak-launcher"))?;
        fs::write(with(".tmp-launcher"), next)?;
        fs::rename(with(".tmp-launcher"), &file)?;
        Ok("added")
    })();
    match r {
        Ok(status) => GameListResult { status: status.into(), hint, file: file_s, error: None },
        Err(e) => GameListResult { status: "error".into(), hint, file: file_s, error: Some(e.to_string()) },
    }
}

/// Dossier des packs graphiques de Cemu (à côté de son settings.xml), et s'il en contient.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct GraphicPacks {
    pub dir: String,
    pub installed: bool,
}

pub fn cemu_graphic_packs(emu: &Emulator) -> GraphicPacks {
    let base = settings_file(emu).map(|f| util::dirname(&f)).unwrap_or_else(|| util::dirname(Path::new(&emu.exe)));
    let dir = base.join("graphicPacks");
    GraphicPacks { installed: !util::ls(&dir).is_empty(), dir: util::lossy(&dir) }
}

/// Fenêtre à ouvrir dans l'émulateur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    Settings,
    GraphicPacks,
}

fn menu_of(emu: &Emulator, what: Window) -> Option<(Auto, &'static str)> {
    let auto = spec_of(emu)?.auto?;
    let menu = match what {
        Window::Settings => auto.settings,
        Window::GraphicPacks => auto.graphic_packs,
    }?;
    Some((auto, menu))
}

/// Peut-on ouvrir directement cette fenêtre du jeu dans cet émulateur ?
pub fn can_open_in_emulator(emu: &Emulator, what: Window) -> bool {
    menu_of(emu, what).is_some()
}

/// Réponse du script : { ok, step, error? }.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct AutoResult {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub step: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

static UIAUTO: &[u8] = include_bytes!("uiauto.ps1");

/// Écrit le script embarqué dans le dossier temporaire (une fois par contenu).
fn uiauto_script() -> Result<PathBuf> {
    use sha1::{Digest, Sha1};
    let id = hex::encode(&Sha1::digest(UIAUTO)[..6]);
    let path = std::env::temp_dir().join(format!("launcher-rom-uiauto-{id}.ps1"));
    if fs::read(&path).ok().as_deref() != Some(UIAUTO) {
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::write(&tmp, UIAUTO)?;
        if fs::rename(&tmp, &path).is_err() {
            let _ = fs::remove_file(&tmp); // un autre appel l'a écrit en même temps
        }
    }
    Ok(path)
}

/// Ouvre la fenêtre de réglages du jeu dans l'émulateur (déjà lancé ou en train de se lancer) : trouve le jeu
/// dans sa liste et choisit l'entrée de son menu clic droit. Uniquement par messages aux fenêtres de
/// l'émulateur (la souris ne bouge pas). Bloquant (jusqu'à `timeout_sec` + 15 s) : à appeler hors du thread UI.
pub fn open_in_emulator(emu: &Emulator, rom: &str, what: Window, timeout_sec: u64) -> AutoResult {
    let Some((auto, menu)) = menu_of(emu, what) else { return AutoResult { ok: false, step: "unsupported".into(), error: None } };
    let fail = |e: String| AutoResult { ok: false, step: "script".into(), error: Some(e) };
    let script = match uiauto_script() {
        Ok(s) => s,
        Err(e) => return fail(e.to_string()),
    };
    let mut args: Vec<String> = ["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-File"].iter().map(|s| s.to_string()).collect();
    args.push(util::lossy(&script));
    for (k, v) in [("-Exe", emu.exe.clone()), ("-Kind", auto.kind.into()), ("-Rom", rom.into()), ("-Menu", menu.into()), ("-TimeoutSec", timeout_sec.to_string())] {
        args.push(k.into());
        args.push(v);
    }
    if auto.kind == "cemu" {
        let base = settings_file(emu).map(|f| util::dirname(&f)).unwrap_or_else(|| util::dirname(Path::new(&emu.exe)));
        args.push("-CachePath".into());
        args.push(util::lossy(&base.join("title_list_cache.xml")));
    }
    let mut cmd = std::process::Command::new("powershell.exe");
    cmd.args(&args).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    let mut child = match util::hidden(&mut cmd).spawn() {
        Ok(c) => c,
        Err(e) => return fail(e.to_string()),
    };
    let mut stdout = child.stdout.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut s = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stdout, &mut s);
        s
    });
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(timeout_sec + 15);
    let mut err: Option<String> = None;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if std::time::Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                err = Some("délai dépassé".into());
                break;
            }
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(100)),
            Err(e) => {
                err = Some(e.to_string());
                break;
            }
        }
    }
    let out = String::from_utf8_lossy(&reader.join().unwrap_or_default()).into_owned();
    let line = out.trim().lines().last().unwrap_or("").trim_start_matches('\u{feff}').trim().to_string();
    match serde_json::from_str::<AutoResult>(&line) {
        Ok(r) => r,
        Err(_) => fail(err.unwrap_or_else(|| "réponse inattendue".into())),
    }
}

#[cfg(test)]
mod tests {
    use super::edits as e;
    use super::*;

    fn g(rom: &str, dir: &str) -> GameRef {
        GameRef { rom: rom.into(), dir: dir.into() }
    }
    fn emu(exe: &str) -> Emulator {
        Emulator { exe: exe.into(), ..Default::default() }
    }

    // Port de test/smoke.js : formats des listes de jeux
    #[test]
    fn formats() {
        let gc = g("D:\\ROMs\\GC\\Zelda.rvz", "D:\\ROMs\\GC");
        let re = |p: &str, t: &str| assert!(Regex::new(p).unwrap().is_match(t), "{p} ne correspond pas à {t:?}");

        let t = e::dolphin("[Analytics]\r\nID = 1\r\n", &gc).unwrap().unwrap();
        re(r"\[General\]\r\nISOPaths = 1\r\nISOPath0 = D:/ROMs/GC", &t);
        assert_eq!(e::dolphin(&t, &gc).unwrap(), None);
        let t = e::dolphin("[General]\nISOPaths = 1\nISOPath0 = E:/Wii\nRecursiveISOPaths = False\n[Core]\nX = 1\n", &gc).unwrap().unwrap();
        re(r"ISOPath0 = E:/Wii\nRecursiveISOPaths = False\nISOPaths = 2\nISOPath1 = D:/ROMs/GC\n\[Core\]", &t);
        assert_eq!(e::dolphin("[General]\nISOPath0 = D:/ROMs\nRecursiveISOPaths = True\n", &gc).unwrap(), None, "dossier parent récursif");

        let t = e::game_list_paths("[Main]\nA = 1\n\n[GameList]\nRecursivePaths = E:\\PS2\n\n[UI]\nB = 2\n", &gc).unwrap().unwrap();
        re(r"RecursivePaths = E:\\PS2\nPaths = D:\\ROMs\\GC\n\n\[UI\]", &t);
        assert_eq!(e::game_list_paths(&t, &gc).unwrap(), None);
        assert_eq!(e::game_list_paths("[GameList]\nRecursivePaths = D:\\ROMs\n", &gc).unwrap(), None);

        let t = e::ppsspp("[Recent]\nFileName0 = E:/a.iso\nFileName1 = E:/b.iso\n[Other]\n", &gc).unwrap().unwrap();
        re(r"\[Recent\]\nFileName0 = D:/ROMs/GC/Zelda\.rvz\nFileName1 = E:/a\.iso\nFileName2 = E:/b\.iso\n\[Other\]", &t);
        assert_eq!(e::ppsspp(&t, &gc).unwrap(), None);

        let rom = "D:\\ROMs\\cemu\\BOTW & co\\code\\U-King.rpx";
        let wiiu = g(rom, &game_dir(rom));
        assert_eq!(wiiu.dir, "D:\\ROMs\\cemu");
        let t = e::cemu("<content>\n    <RecentNFCFiles/>\n    <GamePaths/>\n    <GameCache/>\n</content>\n", &wiiu).unwrap().unwrap();
        re(r"    <GamePaths>\n        <Entry>D:/ROMs/cemu</Entry>\n    </GamePaths>\n    <GameCache/>", &t);
        assert_eq!(e::cemu(&t, &wiiu).unwrap(), None);
        let ab = g("", "E:\\A&B");
        let t = e::cemu(&t, &ab).unwrap().unwrap();
        re(r"<Entry>D:/ROMs/cemu</Entry>\n        <Entry>E:/A&amp;B</Entry>", &t);
        assert_eq!(e::cemu(&t, &ab).unwrap(), None, "les & sont relus correctement");

        let qt = "[UI]\nPaths\\gamedirs\\size=2\nX=1\nPaths\\gamedirs\\1\\path=SDMC\nPaths\\gamedirs\\1\\deep_scan=false\nPaths\\gamedirs\\2\\path=E:/Switch\nPaths\\gamedirs\\2\\deep_scan=true\nY=2\n[Web]\n";
        let t = e::qt_game_dirs(qt, &gc).unwrap().unwrap();
        re(r"Paths\\gamedirs\\size=3\n", &t);
        re(r"deep_scan=true\nPaths\\gamedirs\\3\\path=D:/ROMs/GC\nPaths\\gamedirs\\3\\deep_scan\\default=true\n.*\nPaths\\gamedirs\\3\\expanded\\default=true\nPaths\\gamedirs\\3\\expanded=true\nY=2", &t);
        assert_eq!(e::qt_game_dirs(&t, &gc).unwrap(), None);
        assert_eq!(e::qt_game_dirs(qt, &g("", "E:\\Switch\\RPG")).unwrap(), None, "sous-dossier d'un dossier parcouru en profondeur");

        let t = e::ryujinx(r#"{"version":50,"game_dirs":["E:\\NX"]}"#, &gc).unwrap().unwrap();
        let v: serde_json::Value = serde_json::from_str(&t).unwrap();
        assert_eq!(v["game_dirs"], serde_json::json!(["E:\\NX", "D:\\ROMs\\GC"]));
        assert_eq!(e::ryujinx(&t, &gc).unwrap(), None);
        let t = e::flycast("[config]\nDreamcast.ContentPath = E:\\DC\n", &gc).unwrap().unwrap();
        re(r"Dreamcast\.ContentPath = E:\\DC;D:\\ROMs\\GC", &t);
        assert_eq!(e::flycast(&t, &gc).unwrap(), None);
    }

    // Port de test/smoke.js : bout en bout sur de vrais fichiers (AppData isolé)
    #[test]
    fn bout_en_bout() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().join("home");
        let _env = util::testenv::isolate(&home);
        let touch = |p: &Path| {
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "").unwrap();
        };
        let rom = "D:\\ROMs\\GC\\Zelda.rvz";
        let installed_ini = home.join("Roaming").join("Dolphin Emulator").join("Config").join("Dolphin.ini");
        touch(&installed_ini);

        let dol = tmp.path().join("Dolphin-x64");
        touch(&dol.join("Dolphin.exe"));
        touch(&dol.join("portable.txt"));
        let ini = dol.join("User").join("Config").join("Dolphin.ini");
        let em = Emulator { name: "Dolphin".into(), exe: util::lossy(&dol.join("Dolphin.exe")), ..Default::default() };
        assert_eq!(add_to_game_list_with(&em, rom, &|_| false).status, "noconfig", "jamais de fichier créé");
        assert!(!ini.exists());
        assert_eq!(fs::read_to_string(&installed_ini).unwrap(), "", "l'autre installation n'est pas touchée");
        fs::remove_file(dol.join("portable.txt")).unwrap();
        assert_eq!(settings_file(&em), Some(installed_ini.clone()));
        touch(&dol.join("portable.txt"));
        fs::create_dir_all(ini.parent().unwrap()).unwrap();
        fs::write(&ini, "[Analytics]\nID = 1\n").unwrap();
        assert_eq!(add_to_game_list_with(&em, rom, &|_| true).status, "running");
        assert_eq!(fs::read_to_string(&ini).unwrap(), "[Analytics]\nID = 1\n", "rien écrit si l'émulateur tourne");
        let added = add_to_game_list_with(&em, rom, &|_| false);
        assert_eq!(added.status, "added");
        assert!(added.hint.unwrap().contains("Propriétés"));
        assert!(fs::read_to_string(&ini).unwrap().contains("ISOPath0 = D:/ROMs/GC"));
        assert_eq!(fs::read_to_string(ini.with_extension("ini.bak-launcher")).unwrap(), "[Analytics]\nID = 1\n", "ancien fichier gardé");
        assert_eq!(add_to_game_list_with(&em, rom, &|_| true).status, "present");
        assert_eq!(add_to_game_list(&emu("C:\\x\\melonDS.exe"), rom).status, "unsupported");

        assert!(can_open_in_emulator(&emu("C:\\x\\Cemu.exe"), Window::GraphicPacks));
        assert!(can_open_in_emulator(&emu("C:\\x\\Cemu.exe"), Window::Settings));
        assert!(can_open_in_emulator(&emu("C:\\x\\suyu.exe"), Window::Settings) && can_open_in_emulator(&emu("C:\\x\\azahar.exe"), Window::Settings));
        assert!(!can_open_in_emulator(&emu("C:\\x\\suyu.exe"), Window::GraphicPacks), "packs graphiques : Cemu seulement");
        assert!(!can_open_in_emulator(&em, Window::Settings), "Dolphin : pas encore");
        assert_eq!(&UIAUTO[..3], &[0xef, 0xbb, 0xbf], "uiauto.ps1 en UTF-8 avec BOM (sinon Windows PowerShell lit mal les accents)");
        assert_eq!(open_in_emulator(&em, rom, Window::Settings, 45).step, "unsupported");

        // Émulateur absent : le script répond proprement (JSON) au lieu de rester bloqué
        #[cfg(windows)]
        {
            let r = open_in_emulator(&emu(&util::lossy(&tmp.path().join("Cemu").join("Cemu.exe"))), rom, Window::GraphicPacks, 1);
            assert_eq!((r.ok, r.step.as_str()), (false, "process"), "{r:?}");
        }
    }
}
