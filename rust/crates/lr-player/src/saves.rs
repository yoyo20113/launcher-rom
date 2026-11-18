//! Export / import des sauvegardes de tous les jeux, dans un zip rangé ainsi (port de lib/saves.js) :
//!   Saves/<console>/<jeu>/<fichier de sauvegarde>
//!
//! Chaque émulateur range ses sauvegardes à sa façon. Deux familles sont gérées :
//!  - par nom de ROM (« <rom>.srm », « <rom>.sav », états « <rom>.state1 »…), à côté de la ROM ou dans les dossiers
//!    saves / states de RetroArch (et Saves de Snes9x) ;
//!  - par identifiant du jeu, lu dans la ROM : Wii (Dolphin), PSP (PPSSPP), 3DS (Azahar / Citra), Wii U (Cemu, jeu décompressé).
//!
//! Les cartes mémoire partagées (PS1, PS2, GameCube, VMU Dreamcast) ne sont pas liées à un jeu : elles vont dans
//! « (Cartes mémoire) » de leur console. Le zip est écrit et lu avec la crate `zip`.

use anyhow::{anyhow, bail, Context, Result};
use lr_base::profiles::profile_for_exe;
use lr_base::systems::{by_id, SYSTEMS};
use lr_base::{Emulator, Game};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::userdata;
use crate::util::{self, latin1, read_bytes};

const ROOT: &str = "Saves";
const CARDS: &str = "(Cartes mémoire)";
/// Fin d'un nom de sauvegarde liée au nom de la ROM.
static SUFFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(\.(?:srm|sav|dsv|eep|fla|mpk|sra|rtc|mcr|nv)|\.state\d*|\.state\.auto)$").unwrap());

// ---------- Zip ----------

/// Un fichier à mettre dans le zip : chemin dans le zip (avec /) et fichier source.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SaveItem {
    pub name: String,
    pub abs: String,
    #[serde(default)]
    pub size: u64,
}

fn zip_time(file: &Path) -> zip::DateTime {
    use chrono::{Datelike, Timelike};
    let Ok(m) = fs::metadata(file).and_then(|m| m.modified()) else { return zip::DateTime::default() };
    let d: chrono::DateTime<chrono::Local> = m.into();
    let y = d.year().clamp(1980, 2107) as u16;
    zip::DateTime::from_date_and_time(y, d.month() as u8, d.day() as u8, d.hour() as u8, d.minute() as u8, d.second() as u8).unwrap_or_default()
}

/// Écrit un zip (compressé, ou stocké tel quel quand la compression n'apporte rien).
pub fn write_zip(dest: &Path, entries: &[SaveItem]) -> Result<()> {
    let mut zip = zip::ZipWriter::new(fs::File::create(dest)?);
    for e in entries {
        let data = fs::read(&e.abs)?;
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(&data)?;
        let smaller = enc.finish()?.len() < data.len();
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(if smaller { zip::CompressionMethod::Deflated } else { zip::CompressionMethod::Stored })
            .last_modified_time(zip_time(Path::new(&e.abs)))
            .large_file(data.len() as u64 >= u32::MAX as u64);
        zip.start_file(e.name.as_str(), opts)?;
        zip.write_all(&data)?;
    }
    zip.finish()?;
    Ok(())
}

// ---------- Outils ----------

static UNSAFE_CHARS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).unwrap());
static TRAILING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[. ]+$").unwrap());

/// Nom utilisable comme dossier / fichier Windows.
fn clean(s: &str) -> String {
    let r = UNSAFE_CHARS.replace_all(s, "_");
    let r = TRAILING.replace(&r, "");
    let r = r.trim();
    if r.is_empty() {
        "_".into()
    } else {
        r.to_string()
    }
}
fn low(s: &str) -> String {
    s.to_lowercase()
}

/// Segments d'un chemin venant d'un zip, ou None s'ils sortent du dossier voulu.
fn safe_parts(rel: &str) -> Option<Vec<String>> {
    let parts: Vec<String> = rel.split('/').filter(|p| !p.is_empty()).map(String::from).collect();
    if parts.is_empty() || parts.iter().any(|p| p == "." || p == ".." || p.contains(':') || p.contains('\0')) {
        return None;
    }
    Some(parts)
}

struct FileRef {
    parts: Vec<String>,
    abs: PathBuf,
}

fn walk_files(dir: &Path) -> Vec<FileRef> {
    fn walk(d: &Path, rel: &[String], out: &mut Vec<FileRef>) {
        let Ok(list) = fs::read_dir(d) else { return };
        for e in list.filter_map(|e| e.ok()) {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(t) = e.file_type() else { continue };
            let mut parts = rel.to_vec();
            parts.push(name);
            if t.is_dir() {
                walk(&e.path(), &parts, out);
            } else if t.is_file() {
                out.push(FileRef { parts, abs: e.path() });
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, &[], &mut out);
    out
}

fn prof_name(emu: &Emulator) -> Option<&'static str> {
    profile_for_exe(&emu.exe).map(|p| p.name)
}
fn exe_dir(emu: &Emulator) -> PathBuf {
    util::dirname(Path::new(&emu.exe))
}

/// Dossier de données d'un émulateur (installation portable du launcher, sinon emplacement classique).
fn data_root(emu: &Emulator) -> PathBuf {
    let d = exe_dir(emu);
    let Some(spec) = prof_name(emu).and_then(userdata::spec) else { return d };
    let mut list = vec![(spec.root)(&d)];
    list.extend((spec.standard)());
    list.iter().find(|p| p.exists()).cloned().unwrap_or_else(|| list.swap_remove(0))
}

// ---------- Identifiants lus dans les ROMs ----------

/// Wii : identifiant à 6 caractères (ISO, WBFS, RVZ / WIA).
pub fn wii_game_id(file: &Path) -> Option<String> {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z0-9]{6}$").unwrap());
    let offset = match util::ext_lower(file).as_str() {
        ".wbfs" => 0x200,
        ".rvz" | ".wia" => 0x58,
        ".iso" | ".gcm" => 0,
        _ => return None,
    };
    let b = read_bytes(file, offset, 6).ok()?;
    let id = latin1(&b, 0, 6);
    ID.is_match(&id).then_some(id)
}

/// PSP : identifiant (ex. ULUS10041) lu dans UMD_DATA.BIN d'une ISO.
pub fn psp_game_id(file: &Path) -> Option<String> {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z]{4}\d{5}$").unwrap());
    static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r";\d+$").unwrap());
    if util::ext_lower(file) != ".iso" {
        return None;
    }
    let pvd = read_bytes(file, 16 * 2048, 2048).ok()?;
    if latin1(&pvd, 1, 6) != "CD001" {
        return None;
    }
    let root = pvd.get(156..190)?;
    let dir = read_bytes(file, util::u32_le(root, 2)? as u64 * 2048, (util::u32_le(root, 10)? as usize).min(1 << 20)).ok()?;
    let mut p = 0usize;
    while p < dir.len() {
        let len = dir[p] as usize;
        if len == 0 {
            p = (p / 2048 + 1) * 2048;
            continue;
        }
        let nlen = *dir.get(p + 32)? as usize;
        let name = VERSION.replace(&latin1(&dir, p + 33, p + 33 + nlen), "").to_uppercase();
        if name == "UMD_DATA.BIN" {
            let txt = latin1(&read_bytes(file, util::u32_le(&dir, p + 2)? as u64 * 2048, 64).ok()?, 0, 64);
            let id = txt.split('|').next().unwrap_or("").trim().to_string();
            return ID.is_match(&id).then_some(id);
        }
        p += len;
    }
    None
}

/// 3DS : identifiant de titre sur 16 caractères hexadécimaux (.3ds / .cci / .cxi).
pub fn three_ds_title_id(file: &Path) -> Option<String> {
    let h = read_bytes(file, 0x100, 0x20).ok()?;
    let at = match latin1(&h, 0, 4).as_str() {
        "NCSD" => 8,
        "NCCH" => 0x18,
        _ => return None,
    };
    util::u64_le(&h, at).map(|v| format!("{v:016x}"))
}

/// Wii U (jeu décompressé <jeu>/code/*.rpx) : identifiant de titre dans meta/meta.xml.
pub fn wiiu_title_id(file: &Path) -> Option<String> {
    static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<title_id[^>]*>\s*([0-9a-fA-F]{16})\s*<").unwrap());
    if util::ext_lower(file) != ".rpx" {
        return None;
    }
    let xml = fs::read_to_string(util::dirname(file).join("..").join("meta").join("meta.xml")).ok()?;
    TITLE.captures(&xml).map(|m| m[1].to_lowercase())
}

// ---------- Sauvegardes liées à l'identifiant du jeu ----------

#[derive(Clone, Copy, PartialEq)]
enum Hook {
    DolphinWii,
    Ppsspp,
    Azahar,
    Cemu,
}

enum Accept {
    All,
    Prefix(String),
    Data,
}

impl Accept {
    fn ok(&self, parts: &[String]) -> bool {
        match self {
            Accept::All => true,
            Accept::Prefix(id) => parts.len() > 1 && parts[0].to_uppercase().starts_with(id.as_str()),
            Accept::Data => parts.len() > 1 && parts[0] == "data",
        }
    }
}

/// Dossier de sauvegarde du jeu et ce qu'on y prend.
struct IdBase {
    dir: PathBuf,
    accept: Accept,
}

fn by_id_for(emu: &Emulator, system: &str) -> Option<Hook> {
    match (prof_name(emu)?, system) {
        ("Dolphin", "wii") => Some(Hook::DolphinWii),
        ("PPSSPP", "psp") => Some(Hook::Ppsspp),
        ("Azahar / Citra", "3ds") => Some(Hook::Azahar),
        ("Cemu", "wiiu") => Some(Hook::Cemu),
        _ => None,
    }
}

fn hook_base(h: Hook, emu: &Emulator, game: &Game, write: bool) -> Option<IdBase> {
    let rom = Path::new(&game.path);
    match h {
        Hook::DolphinWii => {
            let id = wii_game_id(rom)?;
            let dir = data_root(emu).join("Wii").join("title").join("00010000").join(hex::encode(&id.as_bytes()[..4]));
            Some(IdBase { dir, accept: Accept::All })
        }
        Hook::Ppsspp => {
            let id = psp_game_id(rom)?;
            Some(IdBase { dir: data_root(emu).join("PSP").join("SAVEDATA"), accept: Accept::Prefix(id) })
        }
        Hook::Azahar => {
            let id = three_ds_title_id(rom)?;
            let tail = Path::new("title").join(&id[..8]).join(&id[8..]);
            let nand = data_root(emu).join("sdmc").join("Nintendo 3DS");
            let mut dir = None;
            for a in util::ls(&nand) {
                for b in util::ls(&nand.join(&a)) {
                    let cand = nand.join(&a).join(&b).join(&tail);
                    if cand.exists() {
                        dir = Some(cand);
                    }
                }
            }
            if dir.is_none() && write {
                let z = "0".repeat(32);
                dir = Some(nand.join(&z).join(&z).join(&tail));
            }
            Some(IdBase { dir: dir?, accept: Accept::Data })
        }
        Hook::Cemu => {
            let id = wiiu_title_id(rom)?;
            let dir = data_root(emu).join("mlc01").join("usr").join("save").join(&id[..8]).join(&id[8..]);
            Some(IdBase { dir, accept: Accept::All })
        }
    }
}

// ---------- Cartes mémoire partagées ----------

struct CardSpec {
    dir: PathBuf,
    re: &'static Regex,
}

static RE_PS1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(mcd|mcr|mc)$").unwrap());
static RE_PS2: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(ps2|mc2|mcd)$").unwrap());
static RE_GC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(raw|gcp)$").unwrap());
static RE_VMU: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^vmu_save.*\.bin$").unwrap());

fn cards_for(emu: &Emulator, system: &str) -> Option<CardSpec> {
    Some(match (prof_name(emu)?, system) {
        ("DuckStation", "ps1") => CardSpec { dir: data_root(emu).join("memcards"), re: &RE_PS1 },
        ("PCSX2", "ps2") => CardSpec { dir: data_root(emu).join("memcards"), re: &RE_PS2 },
        ("Dolphin", "gamecube") => CardSpec { dir: data_root(emu).join("GC"), re: &RE_GC },
        ("Flycast", "dreamcast") => CardSpec { dir: exe_dir(emu).join("data"), re: &RE_VMU },
        _ => return None,
    })
}

// ---------- Sauvegardes liées au nom de la ROM ----------

/// Dossiers saves / states (émulateurs qui rangent les sauvegardes au nom de la ROM dans un dossier à eux).
fn name_systems_dirs(name: Option<&str>) -> Option<(&'static str, &'static str)> {
    (name == Some("RetroArch")).then_some(("saves", "states"))
}

/// Où une sauvegarde « <rom>.<ext> » est rangée pour cet émulateur.
fn name_dir(emu: &Emulator, game: &Game, is_state: bool) -> PathBuf {
    let name = prof_name(emu);
    if let Some((save, state)) = name_systems_dirs(name) {
        return data_root(emu).join(if is_state { state } else { save });
    }
    if name == Some("Snes9x") {
        return exe_dir(emu).join("Saves");
    }
    util::dirname(Path::new(&game.path))
}

fn name_search_dirs(emus: &[&Emulator], game: &Game) -> Vec<PathBuf> {
    let mut dirs = vec![util::dirname(Path::new(&game.path))];
    for emu in emus {
        if let Some((save, state)) = name_systems_dirs(prof_name(emu)) {
            dirs.push(data_root(emu).join(save));
            dirs.push(data_root(emu).join(state));
        }
        if prof_name(emu) == Some("Snes9x") {
            dirs.push(exe_dir(emu).join("Saves"));
        }
    }
    dirs
}

/// Ce que l'export et l'import ont besoin de connaître : la bibliothèque et les émulateurs.
#[derive(Debug, Clone, Default)]
pub struct SavesCtx {
    pub games: Vec<Game>,
    pub emulators: Vec<Emulator>,
    /// Émulateur par défaut de chaque console (config.defaults : console -> id).
    pub defaults: HashMap<String, String>,
}

impl SavesCtx {
    fn emus_for(&self, system: &str) -> Vec<&Emulator> {
        self.emulators.iter().filter(|e| !e.exe.is_empty() && e.systems.iter().any(|s| s == system)).collect()
    }
    fn pick_emu(&self, system: &str) -> Option<&Emulator> {
        let list = self.emus_for(system);
        let def = self.defaults.get(system);
        list.iter().find(|e| Some(&e.id) == def).or(list.first()).copied()
    }
}

fn system_name(system: &str) -> String {
    by_id(system).map(|s| s.name.to_string()).unwrap_or_else(|| system.to_string())
}

// ---------- Export ----------

/// Sauvegardes trouvées : fichiers à mettre dans le zip, nombre de jeux et de consoles concernés.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Collected {
    pub items: Vec<SaveItem>,
    pub games: usize,
    pub consoles: usize,
}

/// Cherche les sauvegardes de toute la bibliothèque.
pub fn collect_saves(ctx: &SavesCtx) -> Collected {
    let mut items: Vec<SaveItem> = Vec::new();
    let mut games_with: HashSet<String> = HashSet::new();
    let mut consoles: HashSet<String> = HashSet::new();
    let mut add = |items: &mut Vec<SaveItem>, system: &str, folder: &str, files: Vec<FileRef>| -> usize {
        let mut seen = HashSet::new();
        let mut n = 0;
        for f in files {
            if !seen.insert(low(&f.parts.join("/"))) {
                continue;
            }
            let mut name = vec![ROOT.to_string(), clean(&system_name(system)), folder.to_string()];
            name.extend(f.parts.iter().map(|p| clean(p)));
            let size = fs::metadata(&f.abs).map(|m| m.len()).unwrap_or(0);
            items.push(SaveItem { name: name.join("/"), abs: util::lossy(&f.abs), size });
            n += 1;
        }
        if n > 0 {
            consoles.insert(system.to_string());
        }
        n
    };

    let mut list_cache: HashMap<PathBuf, Vec<String>> = HashMap::new();
    let mut list_dir = |d: &Path| -> Vec<String> { list_cache.entry(d.to_path_buf()).or_insert_with(|| util::ls(d)).clone() };

    let mut used: HashMap<String, HashSet<String>> = HashMap::new(); // console -> noms de dossiers déjà pris
    for game in &ctx.games {
        let taken = used.entry(game.system.clone()).or_default();
        let mut folder = clean(&game.name);
        if taken.contains(&low(&folder)) {
            let f = if game.file.is_empty() { &game.base } else { &game.file };
            folder = format!("{folder} [{}]", clean(f));
        }
        while taken.contains(&low(&folder)) {
            folder.push('_');
        }
        taken.insert(low(&folder));

        let emus = ctx.emus_for(&game.system);
        let mut files = Vec::new();
        let base = low(&game.base);
        for dir in name_search_dirs(&emus, game) {
            for f in list_dir(&dir) {
                if let Some(m) = SUFFIX.find(&f) {
                    if low(&f).starts_with(&base) && low(&f[..m.start()]) == base {
                        files.push(FileRef { abs: dir.join(&f), parts: vec![f] });
                    }
                }
            }
        }
        for emu in &emus {
            let Some(b) = by_id_for(emu, &game.system).and_then(|h| hook_base(h, emu, game, false)) else { continue };
            if !b.dir.exists() {
                continue;
            }
            files.extend(walk_files(&b.dir).into_iter().filter(|f| b.accept.ok(&f.parts)));
        }
        if add(&mut items, &game.system, &folder, files) > 0 {
            games_with.insert(game.path.clone());
        }
    }

    let mut systems: Vec<&str> = Vec::new();
    for g in &ctx.games {
        if !systems.contains(&g.system.as_str()) {
            systems.push(&g.system);
        }
    }
    for system in systems {
        for emu in ctx.emus_for(system) {
            let Some(c) = cards_for(emu, system) else { continue };
            let files = list_dir(&c.dir).into_iter().filter(|f| c.re.is_match(f)).map(|f| FileRef { abs: c.dir.join(&f), parts: vec![f] }).collect();
            add(&mut items, system, CARDS, files);
        }
    }
    let consoles = consoles.len();
    Collected { items, games: games_with.len(), consoles }
}

/// Écrit le zip (d'abord en .part, renommé à la fin).
pub fn write_export(items: &[SaveItem], dest: &Path) -> Result<()> {
    let mut part = dest.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    let r = write_zip(&part, items).and_then(|_| fs::rename(&part, dest).map_err(Into::into));
    if r.is_err() {
        let _ = fs::remove_file(&part);
    }
    r
}

// ---------- Import ----------

fn console_of(label: &str) -> Option<&'static str> {
    let l = low(label).trim().to_string();
    SYSTEMS
        .iter()
        .find(|s| l == s.id || l == low(s.name) || l == low(&clean(s.name)) || s.aliases.contains(&l.as_str()))
        .map(|s| s.id)
}

fn find_games<'a>(games: &'a [Game], system: Option<&str>, label: &str) -> Vec<&'a Game> {
    let l = low(label);
    let hit = |g: &Game| low(&clean(&g.name)) == l || low(&clean(&g.base)) == l || low(&g.base) == l || low(&g.name) == l;
    games.iter().filter(|g| system.is_none_or(|s| g.system == s) && hit(g)).collect()
}

enum Written {
    New,
    Replaced,
    Same,
}

/// Écrit un fichier ; l'ancien, s'il est différent, est gardé à côté en « .bak-launcher ».
fn write_safe(dest: &Path, data: &[u8], stamp: &str) -> std::io::Result<Written> {
    if dest.exists() {
        if fs::metadata(dest)?.len() == data.len() as u64 && fs::read(dest)? == data {
            return Ok(Written::Same);
        }
        let mut bak = dest.as_os_str().to_owned();
        bak.push(format!(".{stamp}.bak-launcher"));
        fs::copy(dest, PathBuf::from(bak))?;
        fs::write(dest, data)?;
        return Ok(Written::Replaced);
    }
    if let Some(p) = dest.parent() {
        fs::create_dir_all(p)?;
    }
    fs::write(dest, data)?;
    Ok(Written::New)
}

/// Destination d'un fichier de sauvegarde d'un jeu (Err : raison du refus).
fn dest_for(ctx: &SavesCtx, game: &Game, parts: &[String]) -> std::result::Result<PathBuf, String> {
    let emu = ctx.pick_emu(&game.system);
    if parts.len() == 1 {
        if let Some(m) = SUFFIX.find(&parts[0]) {
            // liée au nom : on la renomme d'après la ROM de la bibliothèque
            let is_state = m.as_str().to_lowercase().contains(".state");
            let dir = match emu {
                Some(e) => name_dir(e, game, is_state),
                None => util::dirname(Path::new(&game.path)),
            };
            return Ok(dir.join(format!("{}{}", game.base, m.as_str())));
        }
    }
    let h = emu.and_then(|e| by_id_for(e, &game.system));
    let b = match (emu, h) {
        (Some(e), Some(h)) => hook_base(h, e, game, true),
        _ => None,
    };
    let Some(b) = b else {
        return Err(if h.is_some() {
            format!("identifiant de « {} » illisible dans la ROM", game.name)
        } else {
            let who = emu.map(|e| e.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| system_name(&game.system));
            format!("emplacement inconnu pour {who}")
        });
    };
    if !b.accept.ok(parts) {
        return Err("ne correspond pas à ce jeu".into());
    }
    let abs = parts.iter().fold(b.dir.clone(), |a, p| a.join(p));
    if !util::resolve(&abs).starts_with(util::resolve(&b.dir)) {
        return Err("chemin refusé".into());
    }
    Ok(abs)
}

fn card_dest(ctx: &SavesCtx, system: &str, name: &str) -> std::result::Result<PathBuf, String> {
    for emu in ctx.emus_for(system) {
        if let Some(c) = cards_for(emu, system) {
            if c.re.is_match(name) {
                return Ok(c.dir.join(name));
            }
        }
    }
    Err("aucune carte mémoire connue pour cette console".into())
}

/// Fichier refusé à l'import, et pourquoi.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Skipped {
    pub name: String,
    pub reason: String,
}

/// Bilan d'un import : `{ placed, replaced, same, skipped }`.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ImportReport {
    pub placed: usize,
    pub replaced: usize,
    pub same: usize,
    pub skipped: Vec<Skipped>,
}

/// Ce qu'on fait d'un fichier venant de l'import.
enum Plan {
    Skip(String),
    Put(std::result::Result<PathBuf, String>),
}

impl ImportReport {
    fn skip(&mut self, name: &str, reason: impl Into<String>) {
        self.skipped.push(Skipped { name: name.to_string(), reason: reason.into() });
    }
    fn put(&mut self, label: &str, dest: PathBuf, data: &[u8], stamp: &str) {
        match write_safe(&dest, data, stamp) {
            Ok(Written::New) => self.placed += 1,
            Ok(Written::Replaced) => self.replaced += 1,
            Ok(Written::Same) => self.same += 1,
            Err(e) => self.skip(label, e.to_string()),
        }
    }
    fn apply(&mut self, label: &str, plan: Plan, read: impl FnOnce() -> Result<Vec<u8>>, stamp: &str) {
        match plan {
            Plan::Skip(reason) => self.skip(label, reason),
            Plan::Put(dest) => match read() {
                Err(e) => self.skip(label, e.to_string()),
                Ok(data) => match dest {
                    Err(reason) => self.skip(label, reason),
                    Ok(d) => self.put(label, d, &data, stamp),
                },
            },
        }
    }
}

/// Sauvegarde seule, rangée dans le jeu de la bibliothèque qui porte son nom.
fn loose(ctx: &SavesCtx, file_name: &str) -> Plan {
    let Some(m) = SUFFIX.find(file_name) else { return Plan::Skip("type de sauvegarde non reconnu".into()) };
    let found = find_games(&ctx.games, None, &file_name[..m.start()]);
    match found.len() {
        0 => Plan::Skip("aucun jeu de ta bibliothèque ne porte ce nom".into()),
        1 => Plan::Put(dest_for(ctx, found[0], &[file_name.to_string()])),
        _ => {
            let names: Vec<String> = found.iter().map(|g| system_name(&g.system)).collect();
            Plan::Skip(format!("plusieurs jeux portent ce nom ({})", names.join(", ")))
        }
    }
}

/// Importe des fichiers : un zip d'export (Saves/<console>/<jeu>/…) ou des sauvegardes seules,
/// rangées dans le bon jeu d'après leur nom.
pub fn import_saves(files: &[String], ctx: &SavesCtx) -> Result<ImportReport> {
    let mut res = ImportReport::default();
    let stamp = util::iso_stamp();
    for file in files {
        let path = Path::new(file);
        let head = read_bytes(path, 0, 2).with_context(|| format!("Fichier illisible : {file}"))?;
        let is_zip = util::ext_lower(path) == ".zip" || head == b"PK";
        if !is_zip {
            let name = util::base_name(path);
            let plan = loose(ctx, &name);
            res.apply(&name, plan, || fs::read(path).map_err(Into::into), &stamp);
            continue;
        }
        let mut zip = zip::ZipArchive::new(fs::File::open(path)?).map_err(|_| anyhow!("Ce fichier n'est pas un zip valide."))?;
        for i in 0..zip.len() {
            let (name, is_dir) = match zip.by_index_raw(i) {
                Ok(e) => (e.name().replace('\\', "/"), e.is_dir()),
                Err(_) => bail!("Zip abîmé."),
            };
            if is_dir {
                continue;
            }
            let Some(mut parts) = safe_parts(&name) else {
                res.skip(&name, "chemin refusé");
                continue;
            };
            if low(&parts[0]) == low(ROOT) && parts.len() > 1 {
                parts.remove(0);
            }
            let plan = if parts.len() == 1 {
                loose(ctx, &parts[0])
            } else if let Some(system) = console_of(&parts[0]) {
                if low(&parts[1]) == low(CARDS) && parts.len() == 3 {
                    Plan::Put(card_dest(ctx, system, &parts[2]))
                } else {
                    match find_games(&ctx.games, Some(system), &parts[1]).first() {
                        None => Plan::Skip(format!("« {} » n'est pas dans ta bibliothèque", parts[1])),
                        Some(g) => Plan::Put(dest_for(ctx, g, &parts[2..])),
                    }
                }
            } else {
                Plan::Skip(format!("console « {} » inconnue", parts[0]))
            };
            let read = || -> Result<Vec<u8>> {
                let mut e = zip.by_index(i).map_err(|e| anyhow!("{e}"))?;
                let mut data = Vec::new();
                e.read_to_end(&mut data).map_err(|_| anyhow!("Fichier abîmé dans le zip : {name}"))?;
                Ok(data)
            };
            res.apply(&name, plan, read, &stamp);
        }
    }
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(f: &Path, data: impl AsRef<[u8]>) -> PathBuf {
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, data).unwrap();
        f.to_path_buf()
    }
    fn s(p: &Path) -> String {
        util::lossy(p)
    }

    // Port de test/saves.js
    #[test]
    fn export_puis_import() {
        let tmp = tempfile::tempdir().unwrap();
        let _env = util::testenv::isolate(&tmp.path().join("home"));
        let p = |parts: &[&str]| parts.iter().fold(tmp.path().to_path_buf(), |a, b| a.join(b));

        // --- Jeux ---
        let gba = put(&p(&["roms", "gba", "Zelda - Minish Cap (Europe).gba"]), "rom");
        let snes = put(&p(&["roms", "snes", "Super Mario World (USA).sfc"]), "rom");
        let mut wii_data = b"RSBE01".to_vec();
        wii_data.extend([0u8; 100]);
        let wii = put(&p(&["roms", "wii", "Super Smash.iso"]), wii_data);
        let nds = put(&p(&["roms", "nds", "Zelda - Minish Cap (Europe).nds"]), "rom");

        let mut iso = vec![0u8; 2048 * 24];
        iso[16 * 2048..16 * 2048 + 6].copy_from_slice(b"\x01CD001");
        let r = 16 * 2048 + 156;
        iso[r] = 34;
        iso[r + 2..r + 6].copy_from_slice(&20u32.to_le_bytes());
        iso[r + 10..r + 14].copy_from_slice(&2048u32.to_le_bytes());
        let nm = b"UMD_DATA.BIN;1";
        let d = 20 * 2048;
        iso[d] = (33 + nm.len()) as u8;
        iso[d + 2..d + 6].copy_from_slice(&21u32.to_le_bytes());
        iso[d + 10..d + 14].copy_from_slice(&64u32.to_le_bytes());
        iso[d + 32] = nm.len() as u8;
        iso[d + 33..d + 33 + nm.len()].copy_from_slice(nm);
        let umd = b"ULUS10041|0000000000000000|0000|G";
        iso[21 * 2048..21 * 2048 + umd.len()].copy_from_slice(umd);
        let psp = put(&p(&["roms", "psp", "Persona.iso"]), iso);

        let mut ncsd = vec![0u8; 0x200];
        ncsd[0x100..0x104].copy_from_slice(b"NCSD");
        let mut id = hex::decode("0004000000123400").unwrap();
        id.reverse();
        ncsd[0x108..0x110].copy_from_slice(&id);
        let ds3 = put(&p(&["roms", "3ds", "Zelda 3D.3ds"]), ncsd);

        let rpx = put(&p(&["roms", "wiiu", "Mario Kart", "code", "game.rpx"]), "x");
        put(&p(&["roms", "wiiu", "Mario Kart", "meta", "meta.xml"]), r#"<menu><title_id type="hexBinary" length="8">00050000101C9500</title_id></menu>"#);
        let crash = put(&p(&["roms", "ps1", "Crash.cue"]), "cue");

        let g = |file: &Path, system: &str, name: &str| Game {
            path: s(file),
            file: util::base_name(file),
            base: util::stem(file),
            name: name.into(),
            system: system.into(),
            ..Default::default()
        };
        let games = vec![
            g(&gba, "gba", "The Legend of Zelda - Minish Cap"),
            g(&nds, "nds", "The Legend of Zelda - Minish Cap"),
            g(&snes, "snes", "Super Mario World"),
            g(&wii, "wii", "Super Smash"),
            g(&psp, "psp", "Persona"),
            g(&ds3, "3ds", "Zelda 3D"),
            g(&rpx, "wiiu", "Mario Kart"),
            g(&crash, "ps1", "Crash"),
        ];

        // --- Émulateurs ---
        let exe = |id: &str, name: &str, dir: &str, file: &str, system: &str| Emulator {
            id: id.into(),
            name: name.into(),
            exe: s(&put(&p(&["emus", dir, file]), "exe")),
            systems: vec![system.into()],
            ..Default::default()
        };
        let emulators = vec![
            exe("ra", "RetroArch (snes9x)", "ra", "retroarch.exe", "snes"),
            exe("mgba", "mGBA", "mgba", "mGBA.exe", "gba"),
            exe("dol", "Dolphin", "dol", "Dolphin.exe", "wii"),
            exe("ppsspp", "PPSSPP", "pp", "PPSSPPWindows64.exe", "psp"),
            exe("azahar", "Azahar", "az", "azahar.exe", "3ds"),
            exe("cemu", "Cemu", "cemu", "Cemu.exe", "wiiu"),
            exe("duck", "DuckStation", "duck", "duckstation-qt-x64-ReleaseLTCG.exe", "ps1"),
            exe("melon", "melonDS", "melon", "melonDS.exe", "nds"),
        ];
        let ctx = SavesCtx { games, emulators, defaults: HashMap::new() };

        // --- Sauvegardes ---
        let a32 = "a".repeat(32);
        let b32 = "b".repeat(32);
        let files: Vec<(PathBuf, &str)> = vec![
            (p(&["roms", "gba", "Zelda - Minish Cap (Europe).sav"]), "zelda-gba"),
            (p(&["roms", "nds", "Zelda - Minish Cap (Europe).sav"]), "zelda-nds"),
            (p(&["emus", "ra", "saves", "Super Mario World (USA).srm"]), "smw"),
            (p(&["emus", "ra", "states", "Super Mario World (USA).state1"]), "smw-state"),
            (p(&["emus", "dol", "User", "Wii", "title", "00010000", "52534245", "data", "save.bin"]), "wii"),
            (p(&["emus", "pp", "memstick", "PSP", "SAVEDATA", "ULUS10041DATA00", "DATA.BIN"]), "psp"),
            (p(&["emus", "pp", "memstick", "PSP", "SAVEDATA", "ULUS99999DATA00", "DATA.BIN"]), "autre jeu"),
            (p(&["emus", "az", "user", "sdmc", "Nintendo 3DS", &a32, &b32, "title", "00040000", "00123400", "data", "00000001.sav"]), "3ds"),
            (p(&["emus", "cemu", "portable", "mlc01", "usr", "save", "00050000", "101c9500", "user", "80000001", "game.sav"]), "wiiu"),
            (p(&["emus", "duck", "memcards", "shared_card_1.mcd"]), "card"),
        ];
        for dir in [p(&["emus", "dol", "User"]), p(&["emus", "pp", "memstick"]), p(&["emus", "az", "user"]), p(&["emus", "cemu", "portable"])] {
            fs::create_dir_all(dir).unwrap();
        }
        for (f, c) in &files {
            put(f, c);
        }

        // --- Identifiants lus dans les ROMs ---
        assert_eq!(wii_game_id(&wii).as_deref(), Some("RSBE01"));
        assert_eq!(psp_game_id(&psp).as_deref(), Some("ULUS10041"));
        assert_eq!(three_ds_title_id(&ds3).as_deref(), Some("0004000000123400"));
        assert_eq!(wiiu_title_id(&rpx).as_deref(), Some("00050000101c9500"));

        // --- Export ---
        let found = collect_saves(&ctx);
        let mut names: Vec<&str> = found.items.iter().map(|i| i.name.as_str()).collect();
        names.sort();
        let mut want = vec![
            "Saves/Nintendo 3DS/Zelda 3D/data/00000001.sav",
            "Saves/Game Boy Advance/The Legend of Zelda - Minish Cap/Zelda - Minish Cap (Europe).sav",
            "Saves/Nintendo DS/The Legend of Zelda - Minish Cap/Zelda - Minish Cap (Europe).sav",
            "Saves/PSP/Persona/ULUS10041DATA00/DATA.BIN",
            "Saves/PlayStation/(Cartes mémoire)/shared_card_1.mcd",
            "Saves/Super Nintendo/Super Mario World/Super Mario World (USA).srm",
            "Saves/Super Nintendo/Super Mario World/Super Mario World (USA).state1",
            "Saves/Wii U/Mario Kart/user/80000001/game.sav",
            "Saves/Wii/Super Smash/data/save.bin",
        ];
        want.sort();
        assert_eq!(names, want);
        assert_eq!(found.games, 7);

        let zip_path = p(&["out", "export.zip"]);
        fs::create_dir_all(p(&["out"])).unwrap();
        write_export(&found.items, &zip_path).unwrap();
        assert!(!p(&["out", "export.zip.part"]).exists());

        // Le zip est un vrai zip : relu en entier (contrôle CRC compris)
        let mut z = zip::ZipArchive::new(fs::File::open(&zip_path).unwrap()).unwrap();
        assert_eq!(z.len(), 9);
        for i in 0..z.len() {
            let mut e = z.by_index(i).unwrap();
            let mut buf = Vec::new();
            e.read_to_end(&mut buf).unwrap();
        }

        // --- Import après avoir perdu les sauvegardes ---
        let backup: Vec<(PathBuf, String)> = files.iter().map(|(f, _)| (f.clone(), fs::read_to_string(f).unwrap())).collect();
        for (f, _) in &files {
            fs::remove_file(f).unwrap();
        }
        let zp = s(&zip_path);
        let r = import_saves(std::slice::from_ref(&zp), &ctx).unwrap();
        assert_eq!(r.skipped, vec![]);
        assert_eq!(r.placed, 9);
        for (f, c) in &backup {
            if s(f).contains("ULUS99999") {
                assert!(!f.exists(), "la sauvegarde d'un autre jeu n'est pas exportée");
            } else {
                assert_eq!(&fs::read_to_string(f).unwrap(), c, "{f:?}");
            }
        }

        // Rejouer l'import : rien de changé
        let again = import_saves(std::slice::from_ref(&zp), &ctx).unwrap();
        assert_eq!(again.same, 9);
        assert_eq!(again.placed + again.replaced, 0);

        // Une sauvegarde différente est remplacée, l'ancienne gardée
        let smw = p(&["emus", "ra", "saves", "Super Mario World (USA).srm"]);
        fs::write(&smw, "autre").unwrap();
        let rep = import_saves(std::slice::from_ref(&zp), &ctx).unwrap();
        assert_eq!(rep.replaced, 1);
        assert_eq!(fs::read_to_string(&smw).unwrap(), "smw");
        assert!(util::ls(smw.parent().unwrap()).iter().any(|f| f.ends_with(".bak-launcher")));

        // --- Sauvegardes seules ---
        let lone = put(&p(&["in", "Super Mario World (USA).srm"]), "loose");
        let lr = import_saves(&[s(&lone)], &ctx).unwrap();
        assert_eq!(lr.replaced, 1);
        assert_eq!(fs::read_to_string(&smw).unwrap(), "loose");
        let by_name = put(&p(&["in", "Super Mario World.sav"]), "by-name");
        import_saves(&[s(&by_name)], &ctx).unwrap();
        assert_eq!(fs::read_to_string(p(&["emus", "ra", "saves", "Super Mario World (USA).sav"])).unwrap(), "by-name");
        let amb = import_saves(&[s(&put(&p(&["in", "Zelda - Minish Cap (Europe).sav"]), "x"))], &ctx).unwrap();
        assert_eq!(amb.skipped.len(), 1);
        assert!(amb.skipped[0].reason.contains("plusieurs jeux"));
        let unknown = import_saves(&[s(&put(&p(&["in", "Inconnu.srm"]), "x")), s(&put(&p(&["in", "note.txt"]), "x"))], &ctx).unwrap();
        assert_eq!(unknown.skipped.len(), 2);

        // --- Zip piégé : rien ne sort du dossier ---
        let evil = s(&put(&p(&["in", "evil.txt"]), "evil"));
        let evil_zip = p(&["in", "evil.zip"]);
        let item = |name: &str| SaveItem { name: name.into(), abs: evil.clone(), size: 0 };
        write_zip(&evil_zip, &[item("Saves/Wii/Super Smash/../../../../evil.txt"), item("Saves/Wii/Super Smash/data/../../x.bin"), item("../../evil.srm")]).unwrap();
        let er = import_saves(&[s(&evil_zip)], &ctx).unwrap();
        assert_eq!(er.placed + er.replaced, 0);
        assert_eq!(er.skipped.len(), 3);
        assert!(!p(&["evil.txt"]).exists() && !tmp.path().join("..").join("evil.txt").exists());

        // --- Zip fait par un autre outil : dossiers listés, fichiers stockés sans compression ---
        let other = p(&["in", "seven.zip"]);
        {
            let mut w = zip::ZipWriter::new(fs::File::create(&other).unwrap());
            let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            w.add_directory("Saves/", o).unwrap();
            w.add_directory("Saves/Game Boy Advance/", o).unwrap();
            w.add_directory("Saves/Game Boy Advance/The Legend of Zelda - Minish Cap/", o).unwrap();
            w.start_file("Saves/Game Boy Advance/The Legend of Zelda - Minish Cap/Zelda.srm", o).unwrap();
            w.write_all(b"via-7z").unwrap();
            w.finish().unwrap();
        }
        let sr = import_saves(&[s(&other)], &ctx).unwrap();
        assert_eq!(sr.skipped, vec![]);
        assert_eq!(fs::read_to_string(p(&["roms", "gba", "Zelda - Minish Cap (Europe).srm"])).unwrap(), "via-7z", "renommée d'après la ROM");
        assert_eq!(fs::read_to_string(p(&["roms", "gba", "Zelda - Minish Cap (Europe).sav"])).unwrap(), "zelda-gba");
    }
}
