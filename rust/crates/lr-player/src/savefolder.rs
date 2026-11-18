//! Dossier de sauvegarde d'un jeu, pour l'émulateur qui le lance (port de lib/savefolder.js).
//! Rien n'est écrit : on lit seulement les réglages de l'émulateur et l'en-tête de la ROM (identifiant du jeu).
//!
//! find_save(emu, rom) → Ok(SaveLocation { path, file, exact, reason? }) ou Err(message)
//!   path   dossier à ouvrir, ou fichier à montrer dans son dossier (file: true)
//!   exact  true : la sauvegarde de ce jeu ; false : l'endroit le plus proche
//!   reason 'nosave' (pas encore de sauvegarde : dossier où elle ira), 'shared' (carte mémoire commune
//!          à tous les jeux), 'unknown' (jeu non identifié : dossier des sauvegardes de l'émulateur)

use aes::cipher::{BlockDecrypt, BlockEncrypt, KeyInit};
use aes::Aes128;
use anyhow::{anyhow, Result};
use lr_base::profiles::profile_for_exe;
use lr_base::Emulator;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use unicode_normalization::UnicodeNormalization;

use crate::gamelists;
use crate::util::{self, appdata, docs, exists, ext_lower, is_dir, latin1, ls, read_bytes, read_text_or_empty, stem};

/// Où sont les sauvegardes d'un jeu.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct SaveLocation {
    pub path: String,
    pub file: bool,
    pub exact: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

fn read_text(p: &Path) -> String {
    read_text_or_empty(Some(p))
}

/// Valeur d'une clé `cle = valeur` (ini, cfg ; guillemets retirés), dans une section si demandée.
pub fn ini_value(text: &str, key: &str, section: Option<&str>) -> Option<String> {
    static SEC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\[(.*)\]\s*$").unwrap());
    static KV: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*([^=]+?)\s*=\s*(.*?)\s*$").unwrap());
    static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^"(.*)"$"#).unwrap());
    let mut in_sec = section.is_none();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if let Some(s) = SEC.captures(line) {
            in_sec = section.is_none_or(|sec| s[1].to_lowercase() == sec.to_lowercase());
            continue;
        }
        if !in_sec {
            continue;
        }
        if let Some(m) = KV.captures(line) {
            if m[1].to_lowercase() == key.to_lowercase() {
                return Some(QUOTED.replace(&m[2], "$1").into_owned());
            }
        }
    }
    None
}

fn non_empty(v: Option<String>) -> Option<String> {
    v.filter(|s| !s.is_empty())
}

fn under(base: &Path, rel: Option<String>) -> PathBuf {
    match rel {
        Some(r) if Path::new(&r).is_absolute() => PathBuf::from(r),
        Some(r) => base.join(r),
        None => base.to_path_buf(),
    }
}

// Résultats
fn found(p: PathBuf) -> SaveLocation {
    let file = !is_dir(&p);
    found_as(p, file)
}
fn found_as(p: PathBuf, file: bool) -> SaveLocation {
    SaveLocation { path: util::lossy(&p), file, exact: true, reason: None }
}
fn shared(p: PathBuf) -> Option<SaveLocation> {
    exists(&p).then(|| SaveLocation { file: !is_dir(&p), path: util::lossy(&p), exact: false, reason: Some("shared".into()) })
}
/// Pas (encore) de sauvegarde : l'endroit existant le plus proche de celui où elle ira, sans remonter au-dessus de `root`.
fn nearest(expected: PathBuf, root: &Path, reason: &str) -> Option<SaveLocation> {
    let mut p = expected;
    let r = util::lossy(&util::resolve(root)).to_lowercase();
    while !exists(&p) {
        let up = p.parent()?.to_path_buf();
        if up == p || up.as_os_str().is_empty() || !util::lossy(&util::resolve(&up)).to_lowercase().starts_with(&r) {
            return None;
        }
        p = up;
    }
    Some(SaveLocation { file: !is_dir(&p), path: util::lossy(&p), exact: false, reason: Some(reason.into()) })
}
/// Fichier de sauvegarde au nom de la ROM dans `dir` (Pokémon.sav, Pokémon.srm…).
fn same_name_in(dir: &Path, rom: &Path) -> Option<PathBuf> {
    let want = format!("{}.", stem(rom).to_lowercase());
    let exts = [".sav", ".srm", ".dsv", ".sav1"];
    ls(dir).into_iter().find(|n| n.to_lowercase().starts_with(&want) && exts.contains(&util::ext_of_name(n).as_str())).map(|f| dir.join(f))
}

// ---------- Identifiant du jeu, lu dans la ROM ----------

/// Wii U : identifiant du titre (16 hex, minuscules).
pub fn wiiu_title_id(rom: &Path) -> Result<Option<String>> {
    static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<title_id[^>]*>\s*([0-9a-f]{16})\s*<").unwrap());
    static WUA: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r"(?i-u)(0005000[0-9a-f])([0-9a-f]{8})_v\d+").unwrap());
    let e = ext_lower(rom);
    if e == ".rpx" {
        let title = util::dirname(&util::dirname(rom)); // …/Jeu/code/jeu.rpx
        for f in [title.join("meta").join("meta.xml"), title.join("code").join("app.xml")] {
            if let Some(m) = TITLE.captures(&read_text(&f)) {
                return Ok(Some(m[1].to_lowercase()));
            }
        }
        return Ok(None);
    }
    if e == ".wua" {
        // archive Cemu : les dossiers s'appellent <titre>_v<version>, table des noms en fin de fichier
        let size = fs::metadata(rom)?.len();
        let len = size.min(8 * 1024 * 1024);
        let tail = read_bytes(rom, size - len, len as usize)?;
        let ids: Vec<(String, String)> = WUA
            .captures_iter(&tail)
            .map(|m| (String::from_utf8_lossy(&m[1]).to_lowercase(), String::from_utf8_lossy(&m[2]).to_lowercase()))
            .collect();
        let game = ids.iter().find(|m| m.0 == "00050000").or(ids.first()); // le jeu, pas sa mise à jour / ses DLC
        return Ok(game.map(|g| format!("00050000{}", g.1)));
    }
    Ok(None)
}

/// 3DS : identifiant du titre (16 hex, minuscules) — en-tête NCSD (.3ds/.cci) ou NCCH (.cxi), jamais chiffré.
pub fn ctr_title_id(rom: &Path) -> Result<Option<String>> {
    let h = read_bytes(rom, 0x100, 0x20)?;
    let at = match latin1(&h, 0, 4).as_str() {
        "NCSD" => 0x08,
        "NCCH" => 0x18,
        _ => return Ok(None),
    };
    Ok(util::u64_le(&h, at).map(|v| format!("{v:016x}")))
}

/// GameCube / Wii : identifiant à 6 caractères (ex. GALE01) et s'il s'agit d'un jeu Wii.
pub fn disc_game_id(rom: &Path) -> Result<Option<(String, bool)>> {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z0-9]{6}$").unwrap());
    let at: u64 = match ext_lower(rom).as_str() {
        ".iso" | ".gcm" => 0,
        ".wbfs" => 0x200,
        ".ciso" => 0x8000,
        ".rvz" | ".wia" => 0x58,
        _ => return Ok(None),
    };
    let id = latin1(&read_bytes(rom, at, 6)?, 0, 6);
    if !ID.is_match(&id) {
        return Ok(None);
    }
    let magic = util::u32_be(&read_bytes(rom, at + 0x18, 4)?, 0).ok_or_else(|| anyhow!("en-tête trop court"))?;
    Ok(Some((id, magic == 0x5d1c_9ea3)))
}

/// ISO 9660 : contenu d'un fichier à la racine (petits fichiers).
fn iso_root_file(rom: &Path, name: &str) -> Result<Option<Vec<u8>>> {
    let short = || anyhow!("ISO tronquée");
    let pvd = read_bytes(rom, 16 * 2048, 2048)?;
    if latin1(&pvd, 1, 6) != "CD001" {
        return Ok(None);
    }
    let lba = util::u32_le(&pvd, 156 + 2).ok_or_else(short)? as u64;
    let size = util::u32_le(&pvd, 156 + 10).ok_or_else(short)? as usize;
    let dir = read_bytes(rom, lba * 2048, size.min(64 * 1024))?;
    let mut i = 0usize;
    while i < dir.len() {
        let len = dir[i] as usize;
        if len == 0 {
            i = (i / 2048 + 1) * 2048;
            continue;
        }
        let nlen = *dir.get(i + 32).ok_or_else(short)? as usize;
        let n = latin1(&dir, i + 33, i + 33 + nlen);
        let n = n.strip_suffix(";1").unwrap_or(&n);
        if n.to_uppercase() == name {
            let at = util::u32_le(&dir, i + 2).ok_or_else(short)? as u64;
            let sz = util::u32_le(&dir, i + 10).ok_or_else(short)? as usize;
            return Ok(Some(read_bytes(rom, at * 2048, sz.min(4096))?));
        }
        i += len;
    }
    Ok(None)
}

/// PSP : identifiant du jeu (ex. ULUS10041).
pub fn psp_game_id(rom: &Path) -> Result<Option<String>> {
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Z]{4})-?(\d{5})").unwrap());
    if ext_lower(rom) != ".iso" {
        return Ok(None);
    }
    Ok(iso_root_file(rom, "UMD_DATA.BIN")?.and_then(|b| {
        let t = latin1(&b, 0, b.len());
        ID.captures(&t).map(|m| format!("{}{}", &m[1], &m[2]))
    }))
}

// Switch : l'identifiant est dans le nom du fichier ([0100…]), sinon dans le nom du ticket (.nsp),
// sinon dans l'en-tête des NCA (chiffré avec la clé header_key de prod.keys, celle de l'émulateur).

fn base_id(id: &str) -> String {
    let v = u64::from_str_radix(id, 16).unwrap_or(0) & !0x1fff;
    format!("{v:016X}")
}

struct HfsEntry {
    name: String,
    offset: u64,
}

fn hfs_entries(file: &Path, at: u64) -> Result<Vec<HfsEntry>> {
    let short = || anyhow!("en-tête tronqué");
    let h = read_bytes(file, at, 16)?;
    let magic = latin1(&h, 0, 4);
    if magic != "PFS0" && magic != "HFS0" {
        return Ok(vec![]);
    }
    let n = util::u32_le(&h, 4).ok_or_else(short)? as usize;
    let str_size = util::u32_le(&h, 8).ok_or_else(short)? as usize;
    let esz = if magic == "PFS0" { 0x18 } else { 0x40 };
    if n > 4096 {
        return Ok(vec![]);
    }
    let t = read_bytes(file, at + 16, n * esz + str_size)?;
    let data = at + 16 + (n * esz + str_size) as u64;
    (0..n)
        .map(|i| {
            let e = i * esz;
            let no = n * esz + util::u32_le(&t, e + 16).ok_or_else(short)? as usize;
            let end = t.get(no..).and_then(|s| s.iter().position(|&c| c == 0)).map(|p| no + p).unwrap_or(t.len());
            let name = String::from_utf8_lossy(t.get(no.min(end)..end).unwrap_or(&[])).into_owned();
            Ok(HfsEntry { name, offset: data + util::u64_le(&t, e).ok_or_else(short)? })
        })
        .collect()
}

/// Multiplication par α dans GF(2^128) (tweak XTS, petit-boutiste).
fn xts_next(t: &mut [u8; 16]) {
    let carry = t[15] >> 7;
    for i in (1..16).rev() {
        t[i] = (t[i] << 1) | (t[i - 1] >> 7);
    }
    t[0] = (t[0] << 1) ^ (carry * 0x87);
}

/// AES-128-XTS sur des blocs entiers (clé de 32 octets : données puis tweak) ; `tweak` = IV de 16 octets.
pub(crate) fn aes_xts(key: &[u8; 32], tweak: [u8; 16], data: &mut [u8], encrypt: bool) {
    let k1 = Aes128::new(key[..16].into());
    let k2 = Aes128::new(key[16..].into());
    let mut t = tweak;
    k2.encrypt_block((&mut t).into());
    for block in data.as_chunks_mut::<16>().0 {
        for (b, x) in block.iter_mut().zip(t.iter()) {
            *b ^= x;
        }
        if encrypt {
            k1.encrypt_block(block.into());
        } else {
            k1.decrypt_block(block.into());
        }
        for (b, x) in block.iter_mut().zip(t.iter()) {
            *b ^= x;
        }
        xts_next(&mut t);
    }
}

fn nca_program_id(file: &Path, at: u64, header_key: &[u8; 32]) -> Option<String> {
    let mut sec = read_bytes(file, at + 0x200, 0x200).ok()?;
    if sec.len() != 0x200 {
        return None;
    }
    let mut iv = [0u8; 16];
    iv[12..].copy_from_slice(&1u32.to_be_bytes()); // secteur 1 (0x200-0x400), numéroté en gros-boutiste
    aes_xts(header_key, iv, &mut sec, false);
    let magic = latin1(&sec, 0, 4);
    if !(magic.starts_with("NCA") && matches!(magic.as_bytes().get(3), Some(b'0'..=b'3'))) {
        return None;
    }
    util::u64_le(&sec, 0x10).map(|v| format!("{v:016X}"))
}

/// Identifiants possibles du jeu (16 hex, majuscules), du plus probable au moins probable.
pub fn switch_title_ids(rom: &Path, keys_file: Option<&Path>) -> Vec<String> {
    static FROM_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?-u:\b)(01[0-9a-f]{14})(?-u:\b)").unwrap());
    static TIK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(01[0-9a-f]{14})[0-9a-f]{16}\.tik$").unwrap());
    static NCA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.nca$").unwrap());
    static HK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?im)^\s*header_key\s*=\s*([0-9a-f]{64})\s*$").unwrap());
    if let Some(m) = FROM_NAME.captures(&util::base_name(rom)) {
        return vec![base_id(&m[1])];
    }
    let e = ext_lower(rom);
    let files: Result<Vec<HfsEntry>> = (|| {
        if e == ".nsp" || e == ".nsz" {
            return hfs_entries(rom, 0);
        }
        if e == ".xci" || e == ".xcz" {
            let at = util::u64_le(&read_bytes(rom, 0x130, 8)?, 0).ok_or_else(|| anyhow!("en-tête tronqué"))?;
            let root = hfs_entries(rom, at)?;
            if let Some(secure) = root.iter().find(|p| p.name == "secure") {
                return hfs_entries(rom, secure.offset);
            }
        }
        Ok(vec![])
    })();
    let Ok(files) = files else { return vec![] };
    let mut count: Vec<(String, usize)> = Vec::new();
    let mut add = |id: &str| {
        let b = base_id(id);
        match count.iter_mut().find(|(k, _)| *k == b) {
            Some(c) => c.1 += 1,
            None => count.push((b, 1)),
        }
    };
    for f in &files {
        if let Some(m) = TIK.captures(&f.name) {
            add(&m[1]);
        }
    }
    let hk = keys_file.map(read_text).and_then(|t| HK.captures(&t).and_then(|m| hex::decode(&m[1]).ok()));
    if let Some(key) = hk.and_then(|k| <[u8; 32]>::try_from(k).ok()) {
        for f in files.iter().filter(|x| NCA.is_match(&x.name)).take(16) {
            if let Some(id) = nca_program_id(rom, f.offset, &key) {
                add(&id);
            }
        }
    }
    count.sort_by_key(|a| std::cmp::Reverse(a.1));
    count.into_iter().map(|(id, _)| id).collect()
}

// ---------- Émulateurs ----------

fn exe_dir(emu: &Emulator) -> PathBuf {
    util::dirname(Path::new(&emu.exe))
}
fn portable_dir(emu: &Emulator, name: &str) -> Option<PathBuf> {
    let p = exe_dir(emu).join(name);
    is_dir(&p).then_some(p)
}

/// Fichier de réglages et dossier de données (« user ») d'un émulateur Switch / 3DS.
pub struct EmuData {
    pub cfg: Option<PathBuf>,
    pub data: PathBuf,
}

/// Dossier de données de Yuzu et forks : sert aux sauvegardes et aux dossiers de mods.
pub fn yuzu_data(emu: &Emulator) -> EmuData {
    let cfg = gamelists::settings_file(emu);
    let data = match &cfg {
        Some(c) => util::dirname(&util::dirname(c)),
        None => portable_dir(emu, "user").unwrap_or_else(|| appdata().join(stem(Path::new(&emu.exe)))),
    };
    EmuData { cfg, data }
}
/// Dossier de données de Ryujinx.
pub fn ryujinx_data(emu: &Emulator) -> PathBuf {
    portable_dir(emu, "portable").unwrap_or_else(|| appdata().join("Ryujinx"))
}
/// Dossier de données d'Azahar / Citra.
pub fn azahar_data(emu: &Emulator) -> EmuData {
    let cfg = gamelists::settings_file(emu);
    let data = match &cfg {
        Some(c) => util::dirname(&util::dirname(c)),
        None => portable_dir(emu, "user")
            .or_else(|| ["Azahar", "Citra", "Lime3DS"].iter().map(|n| appdata().join(n)).find(|p| is_dir(p)))
            .unwrap_or_else(|| appdata().join("Azahar")),
    };
    EmuData { cfg, data }
}

type Finder = fn(&Emulator, &Path) -> Result<Option<SaveLocation>>;

fn finder(name: &str) -> Option<Finder> {
    Some(match name {
        "Cemu" => cemu,
        "Yuzu (fork)" => yuzu,
        "Ryujinx" => ryujinx,
        "Azahar / Citra" => azahar,
        "Dolphin" => dolphin,
        "PCSX2" => pcsx2,
        "DuckStation" => duckstation,
        "PPSSPP" => ppsspp,
        "Flycast" => flycast,
        "RetroArch" => retroarch,
        "melonDS" => melonds,
        _ => return None,
    })
}

fn cemu(emu: &Emulator, rom: &Path) -> Result<Option<SaveLocation>> {
    static MLC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<mlc_path>\s*([^<]+?)\s*</mlc_path>").unwrap());
    let s = gamelists::settings_file(emu);
    let data = match &s {
        Some(s) => util::dirname(s),
        None => portable_dir(emu, "portable").unwrap_or_else(|| appdata().join("Cemu")),
    };
    let text = read_text_or_empty(s.as_deref());
    let custom = MLC.captures(&text).map(|m| PathBuf::from(&m[1]));
    let saves = custom.unwrap_or_else(|| data.join("mlc01")).join("usr").join("save");
    let Some(id) = wiiu_title_id(rom)? else { return Ok(nearest(saves, &data, "unknown")) };
    let dir = saves.join(&id[..8]).join(&id[8..]);
    if exists(&dir.join("user")) {
        return Ok(Some(found(dir.join("user"))));
    }
    Ok(nearest(dir, &data, "nosave"))
}

fn yuzu(emu: &Emulator, rom: &Path) -> Result<Option<SaveLocation>> {
    static CUSTOM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^nand_directory\\default\s*=\s*false").unwrap());
    static USER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[0-9a-f]{32}$").unwrap());
    let EmuData { cfg, data } = yuzu_data(emu);
    let text = read_text_or_empty(cfg.as_deref());
    let custom = if CUSTOM.is_match(&text) { non_empty(ini_value(&text, "nand_directory", None)) } else { None };
    let nand = custom.map(PathBuf::from).unwrap_or_else(|| data.join("nand"));
    let saves = nand.join("user").join("save").join("0000000000000000");
    let ids = switch_title_ids(rom, Some(&data.join("keys").join("prod.keys")));
    if ids.is_empty() {
        return Ok(nearest(saves, &data, "unknown"));
    }
    let users: Vec<String> = ls(&saves).into_iter().filter(|u| USER.is_match(u)).collect();
    for id in &ids {
        for u in &users {
            if let Some(t) = ls(&saves.join(u)).into_iter().find(|n| n.to_uppercase() == *id) {
                return Ok(Some(found(saves.join(u).join(t))));
            }
        }
    }
    let at = if users.len() == 1 { saves.join(&users[0]) } else { saves };
    Ok(nearest(at, &data, "nosave"))
}

fn ryujinx(emu: &Emulator, _rom: &Path) -> Result<Option<SaveLocation>> {
    let data = ryujinx_data(emu);
    Ok(nearest(data.join("bis").join("user").join("save"), &data, "unknown"))
}

fn azahar(emu: &Emulator, rom: &Path) -> Result<Option<SaveLocation>> {
    static CUSTOM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^use_custom_storage\s*=\s*true").unwrap());
    let EmuData { cfg, data } = azahar_data(emu);
    let text = read_text_or_empty(cfg.as_deref());
    let custom = if CUSTOM.is_match(&text) { non_empty(ini_value(&text, "sdmc_directory", None)) } else { None };
    let zeros = "0".repeat(32);
    let titles = custom.map(PathBuf::from).unwrap_or_else(|| data.join("sdmc")).join("Nintendo 3DS").join(&zeros).join(&zeros).join("title");
    let Some(id) = ctr_title_id(rom).ok().flatten() else { return Ok(nearest(titles, &data, "unknown")) };
    let dir = titles.join(&id[..8]).join(&id[8..]).join("data");
    if exists(&dir) {
        return Ok(Some(found(dir)));
    }
    Ok(nearest(dir, &data, "nosave"))
}

fn dolphin(emu: &Emulator, rom: &Path) -> Result<Option<SaveLocation>> {
    let d = exe_dir(emu);
    let user = if exists(&d.join("portable.txt")) {
        d.join("User")
    } else {
        [appdata().join("Dolphin Emulator"), docs().join("Dolphin Emulator")].into_iter().find(|p| is_dir(p)).unwrap_or_else(|| d.join("User"))
    };
    let Some((id, wii)) = disc_game_id(rom).ok().flatten() else { return Ok(nearest(user.join("GC"), &user, "unknown")) };
    if wii {
        let dir = user.join("Wii").join("title").join("00010000").join(hex::encode(&id.as_bytes()[..4])).join("data");
        if exists(&dir) {
            return Ok(Some(found(dir)));
        }
        return Ok(nearest(dir, &user, "nosave"));
    }
    let region = match id.as_bytes()[3] {
        b'E' => "USA",
        b'J' => "JAP",
        b'K' => "KOR",
        _ => "EUR",
    };
    let card = user.join("GC").join(region).join("Card A");
    let prefix = format!("{}-{}-", &id[4..], &id[..4]);
    if let Some(gci) = ls(&card).into_iter().find(|n| n.to_uppercase().starts_with(&prefix)) {
        return Ok(Some(found_as(card.join(gci), true)));
    }
    Ok(shared(user.join("GC").join(format!("MemoryCardA.{region}.raw"))).or_else(|| nearest(card, &user, "nosave")))
}

fn pcsx2(emu: &Emulator, _rom: &Path) -> Result<Option<SaveLocation>> {
    let d = exe_dir(emu);
    let data = if exists(&d.join("portable.ini")) || exists(&d.join("portable.txt")) { d } else { docs().join("PCSX2") };
    let ini = read_text(&data.join("inis").join("PCSX2.ini"));
    let cards = under(&data, Some(non_empty(ini_value(&ini, "MemoryCards", Some("Folders"))).unwrap_or_else(|| "memcards".into())));
    let slot1 = cards.join(non_empty(ini_value(&ini, "Slot1_Filename", Some("MemoryCards"))).unwrap_or_else(|| "Mcd001.ps2".into()));
    Ok(shared(slot1).or_else(|| nearest(cards, &data, "nosave")))
}

/// Mots d'un titre (minuscules, sans accents, au moins 2 caractères).
fn words(t: &str) -> HashSet<String> {
    let plain: String = t.to_lowercase().nfd().filter(|c| !('\u{300}'..='\u{36f}').contains(c)).collect();
    plain.split(|c: char| !c.is_ascii_lowercase() && !c.is_ascii_digit()).filter(|w| w.len() > 1).map(String::from).collect()
}

fn duckstation(emu: &Emulator, rom: &Path) -> Result<Option<SaveLocation>> {
    static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(.*?\)|\[.*?\]").unwrap());
    static SLOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"_\d+$").unwrap());
    let s = gamelists::settings_file(emu);
    let data = s.as_deref().map(util::dirname).unwrap_or_else(|| exe_dir(emu));
    let text = read_text_or_empty(s.as_deref());
    let cards = under(&data, Some(non_empty(ini_value(&text, "Directory", Some("MemoryCards"))).unwrap_or_else(|| "memcards".into())));
    // Carte par jeu (réglage par défaut) : « <Titre du jeu>_1.mcd » ; on compare les mots du nom
    let want = words(&TAGS.replace_all(&stem(rom), ""));
    let mut best: Option<String> = None;
    let mut score = 0.0f64;
    for f in ls(&cards).into_iter().filter(|n| util::ext_of_name(n) == ".mcd" && !n.to_lowercase().starts_with("shared_card")) {
        let have = words(&SLOT.replace(&stem(Path::new(&f)), ""));
        let common = want.iter().filter(|w| have.contains(*w)).count();
        let sc = common as f64 / want.len().max(have.len()).max(1) as f64;
        if sc > score {
            best = Some(f);
            score = sc;
        }
    }
    if let Some(b) = best.filter(|_| score >= 0.5) {
        return Ok(Some(found_as(cards.join(b), true)));
    }
    Ok(nearest(cards, &data, "nosave"))
}

fn ppsspp(emu: &Emulator, rom: &Path) -> Result<Option<SaveLocation>> {
    let d = exe_dir(emu);
    let stick = if !exists(&d.join("installed.txt")) && is_dir(&d.join("memstick")) { d.join("memstick") } else { docs().join("PPSSPP") };
    let saves = stick.join("PSP").join("SAVEDATA");
    let Some(id) = psp_game_id(rom).ok().flatten() else { return Ok(nearest(saves, &stick, "unknown")) };
    let mine: Vec<String> = ls(&saves).into_iter().filter(|n| n.to_uppercase().starts_with(&id)).collect();
    match mine.len() {
        0 => Ok(nearest(saves, &stick, "nosave")),
        1 => Ok(Some(found(saves.join(&mine[0])))),
        _ => Ok(Some(found_as(saves.join(&mine[0]), true))), // plusieurs : montrés dans SAVEDATA
    }
}

fn flycast(emu: &Emulator, rom: &Path) -> Result<Option<SaveLocation>> {
    let s = gamelists::settings_file(emu);
    let data = s.as_deref().map(util::dirname).unwrap_or_else(|| exe_dir(emu)).join("data");
    let want = stem(rom).to_lowercase();
    if let Some(own) = ls(&data).into_iter().find(|n| n.to_lowercase().starts_with(&want) && util::ext_of_name(n) == ".bin") {
        return Ok(Some(found_as(data.join(own), true)));
    }
    let up = util::dirname(&data);
    Ok(shared(data.join("vmu_save_A1.bin")).or_else(|| nearest(data, &up, "nosave")))
}

/// Dossier d'un réglage de RetroArch (« default », « :\dossier » relatif à RetroArch, ou chemin).
pub(crate) fn retroarch_dir(d: &Path, v: Option<&str>, fallback: PathBuf) -> PathBuf {
    match v {
        None | Some("") | Some("default") => fallback,
        Some(v) if v.starts_with(':') => {
            let rest = &v[1..];
            d.join(rest.strip_prefix(['\\', '/']).unwrap_or(rest))
        }
        Some(v) => PathBuf::from(v),
    }
}

/// Cœur RetroArch d'après « -L cores\x_libretro.dll » dans les arguments.
pub(crate) fn retroarch_core(args: &str) -> Option<String> {
    static CORE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)cores[\\/]+([\w-]+)_libretro\.dll").unwrap());
    CORE.captures(args).map(|m| m[1].to_string())
}

fn retroarch(emu: &Emulator, rom: &Path) -> Result<Option<SaveLocation>> {
    let d = exe_dir(emu);
    let cfg_file = [d.join("retroarch.cfg"), appdata().join("RetroArch").join("retroarch.cfg")].into_iter().find(|p| exists(p));
    let cfg = read_text_or_empty(cfg_file.as_deref());
    let rom_dir = util::dirname(rom);
    let in_content = ini_value(&cfg, "savefiles_in_content_dir", None).as_deref() == Some("true");
    let saves = if in_content { rom_dir.clone() } else { retroarch_dir(&d, ini_value(&cfg, "savefile_directory", None).as_deref(), rom_dir.clone()) };
    // Sous-dossier par cœur (« mGBA ») ou par dossier de la ROM, selon les réglages : on regarde partout
    let mut dirs = vec![saves.clone()];
    dirs.extend(ls(&saves).into_iter().map(|n| saves.join(n)).filter(|p| is_dir(p)));
    for dir in &dirs {
        if let Some(f) = same_name_in(dir, rom) {
            return Ok(Some(found_as(f, true)));
        }
    }
    let core_name = retroarch_core(&emu.args)
        .and_then(|core| non_empty(ini_value(&read_text(&d.join("info").join(format!("{core}_libretro.info"))), "corename", None)));
    let sorted = !in_content && ini_value(&cfg, "sort_savefiles_enable", None).as_deref() == Some("true");
    let sub = match core_name {
        Some(c) if sorted => saves.join(c),
        _ => saves.clone(),
    };
    let root = if saves == rom_dir { rom_dir } else { d };
    Ok(nearest(sub, &root, "nosave"))
}

fn melonds(emu: &Emulator, rom: &Path) -> Result<Option<SaveLocation>> {
    static SAVE_PATH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^\s*SaveFilePath\s*=\s*"?([^"\r\n]*)"?"#).unwrap());
    let d = exe_dir(emu);
    let a = appdata().join("melonDS");
    let cfg_file = [d.join("melonDS.toml"), d.join("melonDS.ini"), a.join("melonDS.toml"), a.join("melonDS.ini")].into_iter().find(|p| exists(p));
    let cfg = read_text_or_empty(cfg_file.as_deref());
    let dir = SAVE_PATH.captures(&cfg).map(|m| m[1].to_string()).filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(|| util::dirname(rom));
    if let Some(f) = same_name_in(&dir, rom) {
        return Ok(Some(found_as(f, true)));
    }
    Ok(nearest(dir.clone(), &dir, "nosave"))
}

/// Où sont les sauvegardes de ce jeu dans cet émulateur ?
pub fn find_save(emu: &Emulator, rom: &str) -> Result<SaveLocation> {
    let rom = Path::new(rom);
    let f = profile_for_exe(&emu.exe).and_then(|p| finder(p.name));
    let r = match f {
        Some(f) => f(emu, rom).map_err(|e| anyhow!("Impossible de trouver les sauvegardes : {e}"))?,
        // émulateur inconnu : sauvegarde au nom de la ROM, à côté d'elle
        None => same_name_in(&util::dirname(rom), rom).map(|p| found_as(p, true)),
    };
    r.ok_or_else(|| match f {
        Some(_) => anyhow!("{} n'a encore rien sauvegardé : lance le jeu une première fois et sauvegarde.", emu.name),
        None => anyhow!("Je ne sais pas où {} range ses sauvegardes.", emu.name),
    })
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
    fn loc(p: &Path, file: bool, exact: bool, reason: Option<&str>) -> SaveLocation {
        SaveLocation { path: s(p), file, exact, reason: reason.map(String::from) }
    }

    /// En-tête PFS0 : [(nom, données)].
    fn pfs0(files: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut names: Vec<u8> = files.iter().flat_map(|f| f.0.bytes().chain([0])).collect();
        names.resize(names.len() + (16 - names.len() % 16) % 16, 0);
        let mut h = vec![0u8; 16 + files.len() * 0x18];
        h[..4].copy_from_slice(b"PFS0");
        h[4..8].copy_from_slice(&(files.len() as u32).to_le_bytes());
        h[8..12].copy_from_slice(&(names.len() as u32).to_le_bytes());
        let (mut off, mut no) = (0u64, 0u32);
        for (i, f) in files.iter().enumerate() {
            let e = 16 + i * 0x18;
            h[e..e + 8].copy_from_slice(&off.to_le_bytes());
            h[e + 8..e + 16].copy_from_slice(&(f.1.len() as u64).to_le_bytes());
            h[e + 16..e + 20].copy_from_slice(&no.to_le_bytes());
            off += f.1.len() as u64;
            no += f.0.len() as u32 + 1;
        }
        let mut out = h;
        out.extend(names);
        for f in files {
            out.extend(&f.1);
        }
        out
    }

    // Port de test/smoke.js : dossier de sauvegarde d'un jeu
    #[test]
    fn dossiers_de_sauvegarde() {
        let tmp = tempfile::tempdir().unwrap();
        let _env = util::testenv::isolate(&tmp.path().join("home-saves"));
        let sv = tmp.path().join("sv");
        let p = |parts: &[&str]| parts.iter().fold(sv.clone(), |a, b| a.join(b));
        let emu = |dir: &str, exe: &str, args: &str| Emulator {
            name: exe.into(),
            exe: s(&put(&p(&[dir, exe]), "x")),
            args: args.into(),
            ..Default::default()
        };

        // Cemu (portable)
        let cemu = emu("cemu", "Cemu.exe", "");
        put(&p(&["cemu", "portable", "settings.xml"]), "<content><mlc_path></mlc_path></content>");
        let rpx = put(&p(&["roms", "BOTW", "code", "U-King.rpx"]), "x");
        put(&p(&["roms", "BOTW", "meta", "meta.xml"]), r#"<menu><title_id type="hexBinary" length="8">00050000101C9500</title_id></menu>"#);
        let botw = p(&["cemu", "portable", "mlc01", "usr", "save", "00050000", "101c9500", "user"]);
        fs::create_dir_all(botw.join("80000001")).unwrap();
        assert_eq!(find_save(&cemu, &s(&rpx)).unwrap(), loc(&botw, false, true, None));
        let mut wua = vec![0u8; 5000];
        wua.extend(b"0005000e1019e600_v81\x00000500001019e600_v81\x00");
        let wua = put(&p(&["roms", "TP HD.wua"]), wua);
        assert_eq!(wiiu_title_id(&wua).unwrap().as_deref(), Some("000500001019e600"), "le jeu, pas sa mise à jour");
        let tp = find_save(&cemu, &s(&wua)).unwrap();
        assert_eq!((tp.exact, tp.reason.as_deref(), tp.path), (false, Some("nosave"), s(&p(&["cemu", "portable", "mlc01", "usr", "save", "00050000"]))));

        // RetroArch
        let ra = emu("ra", "retroarch.exe", r#"-L "{emudir}\cores\mgba_libretro.dll" -f "{rom}""#);
        put(&p(&["ra", "retroarch.cfg"]), "savefile_directory = \":\\saves\"\nsort_savefiles_enable = \"true\"\n");
        put(&p(&["ra", "info", "mgba_libretro.info"]), "corename = \"mGBA\"\n");
        let leaf = put(&p(&["roms", "Pokémon Vert Feuille.gba"]), "x");
        let srm = put(&p(&["ra", "saves", "mGBA", "Pokémon Vert Feuille.srm"]), "x");
        assert_eq!(find_save(&ra, &s(&leaf)).unwrap(), loc(&srm, true, true, None));
        let rouge = put(&p(&["roms", "Pokémon Rouge Feu.gba"]), "x");
        assert_eq!(find_save(&ra, &s(&rouge)).unwrap(), loc(&p(&["ra", "saves", "mGBA"]), false, false, Some("nosave")));

        // melonDS et émulateur inconnu
        let nds = put(&p(&["roms", "Platine.nds"]), "x");
        let melon = emu("melon", "melonDS.exe", "");
        let r = find_save(&melon, &s(&nds)).unwrap();
        assert_eq!((r.path, r.reason.as_deref()), (s(&p(&["roms"])), Some("nosave")));
        let sav = put(&p(&["roms", "Platine.sav"]), "x");
        assert_eq!(find_save(&melon, &s(&nds)).unwrap(), loc(&sav, true, true, None));
        let mgba = emu("mgba", "mgba.exe", "");
        assert_eq!(find_save(&mgba, &s(&nds)).unwrap(), loc(&sav, true, true, None));
        assert!(find_save(&mgba, &s(&leaf)).unwrap_err().to_string().contains("ne sais pas"));

        // Yuzu et forks (portable)
        let suyu = emu("suyu", "suyu.exe", "");
        put(&p(&["suyu", "user", "config", "qt-config.ini"]), "[Data%20Storage]\n");
        let users = p(&["suyu", "user", "nand", "user", "save", "0000000000000000", "6B1780ACE5A42A59A2729883815FC137"]);
        fs::create_dir_all(users.join("0100B3F000BE2000")).unwrap();
        let pokken = put(&p(&["roms", "Pokken [0100b3f000be2000][v0].nsp"]), "x");
        assert_eq!(find_save(&suyu, &s(&pokken)).unwrap(), loc(&users.join("0100B3F000BE2000"), false, true, None));
        let ticket = put(&p(&["roms", "ticket.nsp"]), pfs0(&[("01006a800016e0000000000000000005.tik", vec![0; 0x40])]));
        assert_eq!(switch_title_ids(&ticket, None), ["01006A800016E000"]);
        let key: [u8; 32] = std::array::from_fn(|i| (i as u8).wrapping_mul(37).wrapping_add(11));
        put(&p(&["suyu", "user", "keys", "prod.keys"]), format!("header_key_source = {}\nheader_key = {}\n", "00".repeat(32), hex::encode(key)));
        let mut plain = vec![0u8; 0x200];
        plain[..4].copy_from_slice(b"NCA3");
        plain[0x10..0x18].copy_from_slice(&0x0100_0b90_0d8b_0800u64.to_le_bytes()); // mise à jour du jeu
        let mut iv = [0u8; 16];
        iv[12..].copy_from_slice(&1u32.to_be_bytes());
        aes_xts(&key, iv, &mut plain, true);
        let mut nca: Vec<u8> = (0..0x200).map(|i| (i * 7) as u8).collect();
        nca.extend(plain);
        nca.extend(vec![0u8; 0x800]);
        let cadence = put(&p(&["roms", "Cadence of Hyrule.nsp"]), pfs0(&[("a1b2c3.nca", nca)]));
        fs::create_dir_all(users.join("01000B900D8B0000")).unwrap();
        assert_eq!(find_save(&suyu, &s(&cadence)).unwrap(), loc(&users.join("01000B900D8B0000"), false, true, None), "NCA déchiffré, identifiant du jeu de base");
        let autre = put(&p(&["roms", "Autre [0100aaaa00000000].nsp"]), "x");
        assert_eq!(find_save(&suyu, &s(&autre)).unwrap(), loc(&users, false, false, Some("nosave")));

        // Azahar (portable)
        let aza = emu("aza", "azahar.exe", "");
        let mut ncsd = vec![0u8; 0x200];
        ncsd[0x100..0x104].copy_from_slice(b"NCSD");
        ncsd[0x108..0x110].copy_from_slice(&0x0004_0000_0005_5d00u64.to_le_bytes());
        let x3ds = put(&p(&["roms", "Pokémon X.3ds"]), ncsd);
        let zeros = "0".repeat(32);
        let aza_save = p(&["aza", "user", "sdmc", "Nintendo 3DS", &zeros, &zeros, "title", "00040000", "00055d00", "data"]);
        fs::create_dir_all(&aza_save).unwrap();
        assert_eq!(find_save(&aza, &s(&x3ds)).unwrap(), loc(&aza_save, false, true, None));

        // Dolphin (portable)
        let dol = emu("dol", "Dolphin.exe", "");
        put(&p(&["dol", "portable.txt"]), "");
        let mut wii_iso = vec![0u8; 0x40];
        wii_iso[..6].copy_from_slice(b"RSBE01");
        wii_iso[0x18..0x1c].copy_from_slice(&0x5d1c_9ea3u32.to_be_bytes());
        let wii_save = p(&["dol", "User", "Wii", "title", "00010000", "52534245", "data"]);
        fs::create_dir_all(&wii_save).unwrap();
        let brawl = put(&p(&["roms", "Brawl.iso"]), wii_iso);
        assert_eq!(find_save(&dol, &s(&brawl)).unwrap(), loc(&wii_save, false, true, None));
        let mut gc = vec![0u8; 0x40];
        gc[..6].copy_from_slice(b"GALE01");
        let gc_rom = put(&p(&["roms", "Melee.iso"]), gc);
        let raw = put(&p(&["dol", "User", "GC", "MemoryCardA.USA.raw"]), "x");
        assert_eq!(find_save(&dol, &s(&gc_rom)).unwrap(), loc(&raw, true, false, Some("shared")));
        let gci = put(&p(&["dol", "User", "GC", "USA", "Card A", "01-GALE-SuperSmashBros0110290334.gci"]), "x");
        assert_eq!(find_save(&dol, &s(&gc_rom)).unwrap(), loc(&gci, true, true, None));

        // PCSX2, DuckStation
        let ps2 = emu("ps2", "pcsx2-qt.exe", "");
        put(&p(&["ps2", "portable.ini"]), "");
        let mcd = put(&p(&["ps2", "memcards", "Mcd001.ps2"]), "x");
        let gt4 = put(&p(&["roms", "GT4.iso"]), "x");
        assert_eq!(find_save(&ps2, &s(&gt4)).unwrap(), loc(&mcd, true, false, Some("shared")));
        let duck = emu("duck", "duckstation-qt-x64-ReleaseLTCG.exe", "");
        put(&p(&["duck", "portable.txt"]), "");
        put(&p(&["duck", "settings.ini"]), "[Main]\n");
        let card = put(&p(&["duck", "memcards", "Crash Bandicoot_1.mcd"]), "x");
        put(&p(&["duck", "memcards", "shared_card_1.mcd"]), "x");
        let crash = put(&p(&["roms", "Crash Bandicoot (Europe).cue"]), "x");
        assert_eq!(find_save(&duck, &s(&crash)).unwrap(), loc(&card, true, true, None));
        let spyro = put(&p(&["roms", "Spyro (Europe).cue"]), "x");
        assert_eq!(find_save(&duck, &s(&spyro)).unwrap().path, s(&p(&["duck", "memcards"])));

        // PPSSPP (portable)
        let mut iso = vec![0u8; 2048 * 24];
        iso[16 * 2048..16 * 2048 + 6].copy_from_slice(b"\x01CD001");
        iso[16 * 2048 + 156] = 34;
        iso[16 * 2048 + 158..16 * 2048 + 162].copy_from_slice(&20u32.to_le_bytes());
        iso[16 * 2048 + 166..16 * 2048 + 170].copy_from_slice(&2048u32.to_le_bytes());
        let nm = b"UMD_DATA.BIN;1";
        let r0 = 20 * 2048;
        iso[r0] = 33 + nm.len() as u8;
        iso[r0 + 2..r0 + 6].copy_from_slice(&21u32.to_le_bytes());
        iso[r0 + 10..r0 + 14].copy_from_slice(&64u32.to_le_bytes());
        iso[r0 + 32] = nm.len() as u8;
        iso[r0 + 33..r0 + 33 + nm.len()].copy_from_slice(nm);
        let umd = b"ULUS-10041|0000000000000001|0001|G";
        iso[21 * 2048..21 * 2048 + umd.len()].copy_from_slice(umd);
        let ppsspp = emu("ppsspp", "PPSSPPWindows64.exe", "");
        let psp_save = p(&["ppsspp", "memstick", "PSP", "SAVEDATA", "ULUS10041DATA00"]);
        fs::create_dir_all(&psp_save).unwrap();
        let cc = put(&p(&["roms", "Crisis Core.iso"]), iso);
        assert_eq!(find_save(&ppsspp, &s(&cc)).unwrap(), loc(&psp_save, false, true, None));
    }

    #[test]
    fn xts_aller_retour() {
        let key = [7u8; 32];
        let mut data: Vec<u8> = (0..64).collect();
        let orig = data.clone();
        aes_xts(&key, [0; 16], &mut data, true);
        assert_ne!(data, orig);
        aes_xts(&key, [0; 16], &mut data, false);
        assert_eq!(data, orig);
        // Vecteur 1 de l'IEEE 1619 (XTS-AES-128, clés et tweak nuls)
        let mut zero = [0u8; 32];
        aes_xts(&[0u8; 32], [0; 16], &mut zero, true);
        assert_eq!(hex::encode(zero), "917cf69ebd68b2ec9b9fe9a3eadda692cd43d2f59598ed858c02c2652fbf922e");
    }
}
