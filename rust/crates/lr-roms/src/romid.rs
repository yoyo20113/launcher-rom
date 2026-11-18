//! Lecture de ce qui identifie une ROM dans son contenu, sans se fier à son nom de fichier (port de lib/romid.js).
//!
//!   read_rom_info(fichier, console) -> RomInfo { crc, crc_alt, serial, sha1, title_id, short_name, hints, inner }
//!     crc / crc_alt : CRC32 du jeu (cartouches ; crc_alt = sans en-tête de copieur / dans l'ordre .z64)
//!     serial        : code du jeu lu dans l'en-tête (GALE, SLUS-00708, CTR-P-AXCE, NO7P…)
//!     sha1          : empreinte du disque gardée dans l'en-tête d'un .chd (PS2, PSP)
//!     title_id      : id de titre Switch (nom de fichier ou ticket du .nsp)
//!     short_name    : nom court d'un jeu d'arcade (sf2ce)
//!     hints         : titres lus dans la ROM (bannière DS, en-tête GameCube…), pour la recherche par nom
//!     inner         : nom du fichier dans une archive .zip / .7z (souvent le nom officiel)
//!
//!   sniff_system(fichier) -> console d'un .iso / .bin / .chd… rangé hors d'un dossier de console, ou None
//!
//! Tout est lu en quelques petites lectures, sauf le CRC des cartouches (fichier entier, 64 Mo au plus).
//! Les entrées des .7z sont lues en Rust (sevenz-rust2), sans 7-Zip.

use crate::util::{basename, extname, latin1, stem};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const MAX_CRC_BYTES: u64 = 64 * 1024 * 1024;
const CHUNK: u64 = 8 * 1024 * 1024;
const CARTRIDGE: &[&str] = &["nes", "snes", "n64", "gb", "gbc", "gba", "megadrive", "mastersystem", "gamegear"];
const NOT_ROMS: &[&str] = &[".txt", ".nfo", ".diz", ".xml", ".dat", ".jpg", ".png", ".pdf", ".htm", ".html", ".url", ".sav", ".srm"];

/// Ce que le contenu d'une ROM dit d'elle (même forme que l'objet JS, gardé dans cache/romid.json).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RomInfo {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crc_alt: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha1: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_name: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hints: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inner: Option<String>,
    /// Console déduite du contenu (disques PS1 / PS2 / PSP, GameCube / Wii).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id6: Option<String>,
}

impl RomInfo {
    /// `clean` du JS : valeurs vides retirées ; listes sans doublons ni textes d'un caractère.
    fn cleaned(mut self) -> Self {
        let fix = |o: &mut Option<String>| {
            if o.as_deref() == Some("") {
                *o = None;
            }
        };
        for o in [&mut self.crc, &mut self.crc_alt, &mut self.serial, &mut self.sha1, &mut self.title_id, &mut self.short_name, &mut self.inner, &mut self.system, &mut self.id6] {
            fix(o);
        }
        let mut seen = std::collections::HashSet::new();
        self.hints.retain(|h| h.trim().chars().count() > 1 && seen.insert(h.clone()));
        self
    }
    pub fn is_empty(&self) -> bool {
        *self == RomInfo::default()
    }
}

// ---------- CRC32 ----------
/// CRC32 (zlib), en continuant `prev` comme `zlib.crc32(buf, prev)`.
pub fn crc32(buf: &[u8], prev: u32) -> u32 {
    let mut h = crc32fast::Hasher::new_with_initial(prev);
    h.update(buf);
    h.finalize()
}
pub fn hex8(n: u32) -> String {
    format!("{n:08X}")
}

// ---------- lecture ----------
/// Fichier ouvert en lecture aléatoire (petites lectures).
pub struct RomFile {
    f: RefCell<File>,
    pub size: u64,
}

impl RomFile {
    pub fn open(p: &Path) -> Option<Self> {
        let f = File::open(p).ok()?;
        let size = f.metadata().ok()?.len();
        Some(Self { f: RefCell::new(f), size })
    }
    /// Lit `len` octets à `pos` (moins en fin de fichier, rien hors du fichier).
    pub fn read(&self, pos: i64, len: u64) -> Vec<u8> {
        if pos < 0 || pos as u64 >= self.size {
            return vec![];
        }
        let pos = pos as u64;
        let n = len.min(self.size - pos) as usize;
        let mut b = vec![0u8; n];
        let mut f = self.f.borrow_mut();
        if f.seek(SeekFrom::Start(pos)).is_err() {
            return vec![];
        }
        let mut got = 0;
        while got < n {
            match f.read(&mut b[got..]) {
                Ok(0) | Err(_) => break,
                Ok(k) => got += k,
            }
        }
        b.truncate(got);
        b
    }
}

fn with_file<T>(p: &Path, f: impl FnOnce(&RomFile) -> Option<T>) -> Option<T> {
    let file = RomFile::open(p)?;
    f(&file)
}

fn sub(b: &[u8], a: usize, e: usize) -> &[u8] {
    let e = e.min(b.len());
    let a = a.min(e);
    &b[a..e]
}
fn le16(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}
fn le32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn be32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}
fn le64(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// Texte lisible d'un champ d'en-tête (ASCII, arrêté au premier octet nul).
pub(crate) fn ascii(buf: &[u8]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    let s: String = buf[..end].iter().map(|&c| if (0x20..=0x7e).contains(&c) || c >= 0xa0 { c as char } else { ' ' }).collect();
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn code4(buf: &[u8]) -> Option<String> {
    (buf.len() == 4 && buf.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())).then(|| latin1(buf))
}
fn utf16(buf: &[u8]) -> String {
    let mut end = buf.len() - buf.len() % 2;
    let mut i = 0;
    while i + 1 < buf.len() {
        if buf[i] == 0 && buf[i + 1] == 0 {
            end = i;
            break;
        }
        i += 2;
    }
    let units: Vec<u16> = buf[..end].as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
    String::from_utf16_lossy(&units)
}
/// `.replace(/\s+/g, ' ').trim()`
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------- cartouches ----------
/// Remet une ROM N64 dans l'ordre des octets « .z64 » (big-endian).
pub fn n64_to_big_endian(buf: &[u8]) -> Vec<u8> {
    let Some(head) = be32(buf, 0) else { return buf.to_vec() };
    let mut out = buf.to_vec();
    match head {
        0x37804012 => {
            let mut i = 0;
            while i + 1 < out.len() {
                out.swap(i, i + 1);
                i += 2;
            }
        }
        0x40123780 => {
            let mut i = 0;
            while i + 3 < out.len() {
                out[i..i + 4].reverse();
                i += 4;
            }
        }
        _ => {}
    }
    out
}

/// CRC du fichier entier (et sans en-tête de copieur / remis en .z64), titre et code lus dans l'en-tête.
fn cartridge_info(f: &RomFile, system: &str) -> Option<RomInfo> {
    let mut out = RomInfo::default();
    let head = f.read(0, 0x200);
    match system {
        "n64" => {
            let h = n64_to_big_endian(sub(&head, 0, 0x40));
            out.serial = if h.len() >= 0x3f { code4(sub(&h, 0x3b, 0x3f)) } else { None };
            out.hints = vec![ascii(sub(&h, 0x20, 0x34))];
        }
        "gba" => {
            out.serial = code4(sub(&head, 0xac, 0xb0));
            out.hints = vec![ascii(sub(&head, 0xa0, 0xac))];
        }
        "gb" | "gbc" => out.hints = vec![ascii(sub(&head, 0x134, 0x143))],
        "megadrive" => {
            let h = f.read(0x100, 0x100);
            if sub(&h, 0, 4) == b"SEGA" || sub(&h, 1, 5) == b"SEGA" {
                out.hints = vec![ascii(sub(&h, 0x50, 0x80)), ascii(sub(&h, 0x20, 0x50))];
            }
        }
        "snes" => {
            let skip = if f.size % 1024 == 512 { 512 } else { 0 };
            for at in [0x7fc0i64, 0xffc0, 0x40ffc0] {
                let h = f.read(skip + at, 0x20);
                if h.len() < 0x20 {
                    continue;
                }
                if (le16(&h, 0x1c)? as u32 + le16(&h, 0x1e)? as u32) & 0xffff == 0xffff {
                    out.hints = vec![ascii(sub(&h, 0, 21))];
                    break;
                }
            }
        }
        _ => {}
    }
    if f.size > MAX_CRC_BYTES || f.size == 0 {
        return Some(out);
    }
    // NES : No-Intro donne le CRC avec l'en-tête iNES (.nes) et sans (.unh) ; SNES : sans l'en-tête de copieur
    let skip: usize = if system == "nes" && sub(&head, 0, 4) == b"NES\x1a" {
        16
    } else if system == "snes" && f.size % 1024 == 512 {
        512
    } else {
        0
    };
    if system == "n64" && head.len() >= 4 && be32(&head, 0)? != 0x80371240 {
        let whole = f.read(0, f.size);
        out.crc = Some(hex8(crc32(&whole, 0)));
        out.crc_alt = Some(hex8(crc32(&n64_to_big_endian(&whole), 0)));
        return Some(out);
    }
    let mut all = 0u32;
    let mut tail = 0u32;
    let mut pos = 0u64;
    while pos < f.size {
        let b = f.read(pos as i64, CHUNK);
        if b.is_empty() {
            break;
        }
        all = crc32(&b, all);
        if skip > 0 {
            tail = crc32(if pos == 0 { sub(&b, skip, b.len()) } else { &b }, tail);
        }
        pos += CHUNK;
    }
    out.crc = Some(hex8(all));
    if skip > 0 {
        out.crc_alt = Some(hex8(tail));
    }
    Some(out)
}

// ---------- archives ----------
/// Une entrée d'archive (nom, taille, CRC32 en hexadécimal majuscule).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ArchiveEntry {
    pub name: String,
    pub size: u64,
    pub crc: String,
}

/// Entrées d'un .zip (sommaire en fin de fichier), sans rien décompresser.
pub fn zip_entries(f: &RomFile) -> Vec<ArchiveEntry> {
    let tail_len = f.size.min(65536 + 22);
    let tail = f.read(f.size as i64 - tail_len as i64, tail_len);
    let Some(at) = tail.windows(4).rposition(|w| w == [0x50, 0x4b, 0x05, 0x06]) else { return vec![] };
    let (Some(count), Some(cd_size), Some(cd_off)) = (le16(&tail, at + 10), le32(&tail, at + 12), le32(&tail, at + 16)) else {
        return vec![];
    };
    let cd = f.read(cd_off as i64, cd_size as u64);
    let mut out = vec![];
    let mut p = 0usize;
    for _ in 0..count {
        if p + 46 > cd.len() || le32(&cd, p) != Some(0x02014b50) {
            break;
        }
        let (Some(flags), Some(crc), Some(size), Some(name_len), Some(extra_len), Some(comment_len)) =
            (le16(&cd, p + 8), le32(&cd, p + 16), le32(&cd, p + 24), le16(&cd, p + 28), le16(&cd, p + 30), le16(&cd, p + 32))
        else {
            break;
        };
        let raw = sub(&cd, p + 46, p + 46 + name_len as usize);
        let name = if flags & 0x800 != 0 { String::from_utf8_lossy(raw).into_owned() } else { latin1(raw) };
        out.push(ArchiveEntry { name, crc: hex8(crc), size: size as u64 });
        p += 46 + name_len as usize + extra_len as usize + comment_len as usize;
    }
    out
}

/// Entrées d'un .zip par la crate `zip` (zip64…), quand la lecture directe n'a rien donné.
fn zip_entries_crate(p: &Path) -> Vec<ArchiveEntry> {
    let Ok(file) = File::open(p) else { return vec![] };
    let Ok(mut z) = zip::ZipArchive::new(file) else { return vec![] };
    let mut out = vec![];
    for i in 0..z.len() {
        if let Ok(e) = z.by_index_raw(i) {
            out.push(ArchiveEntry { name: e.name().to_string(), size: e.size(), crc: hex8(e.crc32()) });
        }
    }
    out
}

/// Entrées d'un .7z (le sommaire est compressé : lu par sevenz-rust2), dossiers et fichiers sans CRC exclus.
pub fn seven_zip_entries(p: &Path) -> Vec<ArchiveEntry> {
    let Ok(archive) = sevenz_rust2::Archive::open(p) else { return vec![] };
    archive
        .files
        .iter()
        .filter(|e| !e.is_directory && e.has_crc && !e.name.is_empty())
        .map(|e| ArchiveEntry { name: e.name.clone(), size: e.size, crc: format!("{:08X}", e.crc as u32) })
        .collect()
}

/// Le fichier de jeu d'une archive : le plus gros qui n'est pas un texte ou une image.
pub fn main_entry(entries: &[ArchiveEntry]) -> Option<&ArchiveEntry> {
    let mut list: Vec<&ArchiveEntry> = entries
        .iter()
        .filter(|e| !NOT_ROMS.contains(&extname(&e.name).to_lowercase().as_str()) && !e.name.ends_with('/'))
        .collect();
    list.sort_by_key(|e| std::cmp::Reverse(e.size));
    list.first().copied()
}

// ---------- disques : secteurs ISO 9660 ----------
/// Lecteur de secteurs de 2048 octets d'une image de disque : .iso, .bin brut (2352 octets / secteur),
/// .cso (PSP / PS2, blocs compressés).
pub enum SectorReader<'a> {
    Plain(&'a RomFile),
    Raw { f: &'a RomFile, skip: i64 },
    Cso { f: &'a RomFile, block: u32, align: u8, blocks: u64, cache: RefCell<HashMap<u64, Option<Vec<u8>>>> },
}

impl<'a> SectorReader<'a> {
    pub fn new(f: &'a RomFile) -> Option<Self> {
        let head = f.read(0, 0x20);
        if head.len() < 0x18 {
            return None;
        }
        // CSO : « CISO », taille d'en-tête 0x18
        if sub(&head, 0, 4) == b"CISO" && le32(&head, 4)? <= 0x18 {
            let total = le64(&head, 8)?;
            let block = le32(&head, 16)?;
            let align = *head.get(21)?;
            if block == 0 || block > 1 << 20 {
                return None;
            }
            let blocks = total.div_ceil(block as u64);
            return Some(Self::Cso { f, block, align, blocks, cache: RefCell::new(HashMap::new()) });
        }
        // Image brute d'un CD : motif de synchro, puis mode 1 (données à +16) ou mode 2 (à +24)
        const SYNC: [u8; 12] = [0, 255, 255, 255, 255, 255, 255, 255, 255, 255, 255, 0];
        if sub(&head, 0, 12) == SYNC {
            let skip = if head[15] == 2 { 24 } else { 16 };
            return Some(Self::Raw { f, skip });
        }
        Some(Self::Plain(f))
    }

    fn cso_block(f: &RomFile, b: u64, block: u32, align: u8) -> Option<Vec<u8>> {
        let idx = f.read(0x18 + b as i64 * 4, 8);
        if idx.len() < 8 {
            return None;
        }
        let a = le32(&idx, 0)?;
        let n = le32(&idx, 4)?;
        let scale = 2u64.pow(align as u32);
        let pos = (a & 0x7fffffff) as u64 * scale;
        let len = ((n & 0x7fffffff) as u64 * scale).saturating_sub(pos);
        let raw_block = a & 0x80000000 != 0;
        let data = f.read(pos as i64, if raw_block { block as u64 } else { len });
        if raw_block {
            return Some(data);
        }
        let mut out = Vec::new();
        flate2::read::DeflateDecoder::new(&data[..]).read_to_end(&mut out).ok()?;
        Some(out)
    }

    /// Secteur `lba` (2048 octets, moins en fin d'image) ; None si illisible.
    pub fn read(&self, lba: u64) -> Option<Vec<u8>> {
        match self {
            Self::Plain(f) => Some(f.read(lba as i64 * 2048, 2048)),
            Self::Raw { f, skip } => Some(f.read(lba as i64 * 2352 + skip, 2048)),
            Self::Cso { f, block, align, blocks, cache } => {
                let off = lba * 2048;
                let b = off / *block as u64;
                if b >= *blocks {
                    return None;
                }
                let data = cache.borrow_mut().entry(b).or_insert_with(|| Self::cso_block(f, b, *block, *align)).clone()?;
                let at = (off % *block as u64) as usize;
                Some(sub(&data, at, at + 2048).to_vec())
            }
        }
    }
}

/// Fichier d'un disque ISO 9660 (chemin en majuscules, « / » entre dossiers), ou None.
pub fn iso_file(read: &SectorReader, wanted: &str, max: usize) -> Option<Vec<u8>> {
    let pvd = read.read(16)?;
    if pvd.len() < 190 || sub(&pvd, 1, 6) != b"CD001" {
        return None;
    }
    let mut extent = le32(&pvd, 156 + 2)? as u64;
    let mut size = le32(&pvd, 156 + 10)? as u64;
    let parts: Vec<String> = wanted.to_uppercase().split('/').map(str::to_string).collect();
    for (i, part) in parts.iter().enumerate() {
        let mut found: Option<(u64, u64, bool)> = None;
        let mut s = 0u64;
        while s * 2048 < size.min(64 * 2048) && found.is_none() {
            let sec = read.read(extent + s)?;
            let mut p = 0usize;
            while p < sec.len() {
                let len = sec[p] as usize;
                if len == 0 {
                    break;
                }
                let name_len = *sec.get(p + 32)? as usize;
                let raw = latin1(sub(&sec, p + 33, p + 33 + name_len));
                let name = strip_version(&raw).to_uppercase();
                if name == *part {
                    found = Some((le32(&sec, p + 2)? as u64, le32(&sec, p + 10)? as u64, sec.get(p + 25)? & 2 != 0));
                    break;
                }
                p += len;
            }
            s += 1;
        }
        let (fext, fsize, dir) = found?;
        if i < parts.len() - 1 {
            if !dir {
                return None;
            }
            extent = fext;
            size = fsize;
            continue;
        }
        let limit = (fsize as usize).min(max);
        let mut out = Vec::new();
        let mut s = 0u64;
        while (s as usize) * 2048 < limit {
            let Some(sec) = read.read(fext + s) else { break };
            out.extend_from_slice(&sec);
            s += 1;
        }
        out.truncate(limit);
        return Some(out);
    }
    None
}

static ISO_VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r";\d+$").unwrap());
fn strip_version(name: &str) -> String {
    let n = ISO_VERSION.replace(name, "");
    n.strip_suffix('.').unwrap_or(&n).to_string()
}

static CNF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^\s*(BOOT2?)\s*=\s*[^\r\n]*?([A-Z]{4})[_-](\d{3})\.?(\d{2})").unwrap());

/// Numéro de série de SYSTEM.CNF (« BOOT2 = cdrom0:\SLUS_203.12;1 » -> SLUS-20312, ps2).
fn system_cnf(buf: &[u8]) -> Option<RomInfo> {
    let text = latin1(buf);
    let m = CNF.captures(&text)?;
    Some(RomInfo {
        serial: Some(format!("{}-{}{}", m[2].to_uppercase(), &m[3], &m[4])),
        system: Some(if m[1].eq_ignore_ascii_case("BOOT2") { "ps2" } else { "ps1" }.into()),
        ..Default::default()
    })
}

/// Champs d'un PARAM.SFO (PSP, EBOOT.PBP) : { DISC_ID, TITLE… } (les nombres en texte décimal).
pub fn param_sfo(buf: &[u8]) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if buf.len() < 20 || be32(buf, 0) != Some(0x00505346) {
        return out;
    }
    let (Some(keys), Some(data), Some(count)) = (le32(buf, 8), le32(buf, 12), le32(buf, 16)) else { return out };
    let (keys, data) = (keys as usize, data as usize);
    let mut i = 0usize;
    while i < count as usize && 20 + i * 16 + 16 <= buf.len() {
        let e = 20 + i * 16;
        let (Some(k_off), Some(fmt), Some(len), Some(d_off)) = (le16(buf, e), le16(buf, e + 2), le32(buf, e + 4), le32(buf, e + 12)) else {
            break;
        };
        let key = ascii(sub(buf, keys + k_off as usize, keys + k_off as usize + 64));
        let v = sub(buf, data + d_off as usize, data + d_off as usize + len as usize);
        let value = if fmt == 0x0404 {
            le32(v, 0).unwrap_or(0).to_string()
        } else {
            let s = String::from_utf8_lossy(v);
            s.split('\0').next().unwrap_or("").trim().to_string()
        };
        out.insert(key, value);
        i += 1;
    }
    out
}

static SERIAL9: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z]{4}\d{5}$").unwrap());
fn dash_serial(id: &str) -> Option<String> {
    if SERIAL9.is_match(id) {
        Some(format!("{}-{}", &id[..4], &id[4..]))
    } else if id.is_empty() {
        None
    } else {
        Some(id.to_string())
    }
}

/// PS1 / PS2 / PSP depuis une image ISO 9660 (iso, bin, cso).
fn disc_info(f: &RomFile) -> Option<RomInfo> {
    let read = SectorReader::new(f)?;
    let sfo = iso_file(&read, "PSP_GAME/PARAM.SFO", 65536).map(|b| param_sfo(&b)).unwrap_or_default();
    if let Some(id) = sfo.get("DISC_ID").filter(|s| !s.is_empty()) {
        return Some(RomInfo {
            system: Some("psp".into()),
            serial: dash_serial(id),
            hints: sfo.get("TITLE").filter(|t| !t.is_empty()).cloned().into_iter().collect(),
            ..Default::default()
        });
    }
    if let Some(umd) = iso_file(&read, "UMD_DATA.BIN", 64) {
        let id = latin1(&umd).split('|').next().unwrap_or("").trim().replacen('-', "", 1);
        if SERIAL9.is_match(&id) {
            return Some(RomInfo { system: Some("psp".into()), serial: dash_serial(&id), ..Default::default() });
        }
    }
    iso_file(&read, "SYSTEM.CNF", 4096).and_then(|c| system_cnf(&c))
}

/// EBOOT.PBP (jeu PS1 converti pour PSP, ou jeu PSP) : PARAM.SFO en tête de fichier.
fn pbp_info(f: &RomFile) -> Option<RomInfo> {
    let h = f.read(0, 0x28);
    if h.len() < 0x28 || be32(&h, 0)? != 0x00504250 {
        return None;
    }
    let (a, b) = (le32(&h, 8)?, le32(&h, 12)?);
    let sfo = param_sfo(&f.read(a as i64, b.saturating_sub(a) as u64));
    let id = sfo.get("DISC_ID").filter(|s| !s.is_empty())?;
    Some(RomInfo {
        serial: dash_serial(id),
        hints: sfo.get("TITLE").filter(|t| !t.is_empty()).cloned().into_iter().collect(),
        system: Some(if sfo.get("CATEGORY").map(String::as_str) == Some("ME") { "ps1" } else { "psp" }.into()),
        ..Default::default()
    })
}

/// En-tête d'un .chd : empreinte SHA-1 des données du disque (= celle de l'.iso pour un DVD).
fn chd_info(f: &RomFile) -> Option<RomInfo> {
    let h = f.read(0, 124);
    if sub(&h, 0, 8) != b"MComprHD" {
        return None;
    }
    let at = match be32(&h, 12)? {
        5 => 64,
        4 => 88,
        _ => return None,
    };
    let sha: String = sub(&h, at, at + 20).iter().map(|b| format!("{b:02X}")).collect();
    Some(RomInfo { sha1: Some(sha), ..Default::default() })
}

// ---------- GameCube / Wii ----------
/// En-tête du disque selon le format (.iso, .wbfs, .rvz, .ciso, .gcz).
fn gc_header(f: &RomFile) -> Option<Vec<u8>> {
    let magic = f.read(0, 4);
    if magic == b"WBFS" {
        return Some(f.read(0x200, 0x60));
    }
    if magic == b"RVZ\x01" || magic == b"WIA\x01" {
        return Some(f.read(0x58, 0x60));
    }
    if magic == b"CISO" {
        return Some(f.read(0x8000, 0x60));
    }
    if magic.len() == 4 && le32(&magic, 0)? == 0xb10bc001 {
        // .gcz : premier bloc, compressé (zlib) sauf si le bit de poids fort est mis
        let h = f.read(0, 32);
        let blocks = le32(&h, 28)? as u64;
        let ptrs = f.read(32, 16);
        let p0 = le64(&ptrs, 0)?;
        let raw = p0 & (1 << 63) != 0;
        let start = p0 & !(1u64 << 63);
        let next = if blocks > 1 { le64(&ptrs, 8)? & !(1u64 << 63) } else { le64(&h, 8)? };
        let base = 32 + blocks * 12;
        let data = f.read((base + start) as i64, next.saturating_sub(start));
        if raw {
            return Some(sub(&data, 0, 0x60).to_vec());
        }
        let mut out = Vec::new();
        flate2::read::ZlibDecoder::new(&data[..]).read_to_end(&mut out).ok()?;
        out.truncate(0x60);
        return Some(out);
    }
    Some(f.read(0, 0x60))
}

/// { system, id6, serial (4 caractères), hint } d'après l'en-tête d'un disque GameCube / Wii.
fn gc_info(f: &RomFile) -> Option<RomInfo> {
    let h = gc_header(f)?;
    if h.len() < 0x60 {
        return None;
    }
    let wii = be32(&h, 0x18)? == 0x5d1c9ea3;
    let gc = be32(&h, 0x1c)? == 0xc2339f3d;
    if !wii && !gc {
        return None;
    }
    let id = &h[..6];
    if !id.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()) {
        return None;
    }
    let id = latin1(id);
    Some(RomInfo {
        system: Some(if wii { "wii" } else { "gamecube" }.into()),
        serial: Some(id[..4].to_string()),
        id6: Some(id),
        hints: vec![ascii(sub(&h, 0x20, 0x60))],
        ..Default::default()
    })
}

// ---------- 3DS ----------
static CTR_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z]{3}-[A-Z]-[A-Z0-9]{4}$").unwrap());
fn ncch_code(f: &RomFile, at: u64) -> Option<String> {
    let h = f.read(at as i64 + 0x100, 0x60);
    if sub(&h, 0, 4) != b"NCCH" {
        return None;
    }
    let code = ascii(sub(&h, 0x50, 0x60));
    CTR_CODE.is_match(&code).then_some(code)
}
fn align64(n: u32) -> u64 {
    (n as u64).div_ceil(64) * 64
}
fn n3ds_info(f: &RomFile, ext: &str) -> Option<RomInfo> {
    match ext {
        ".3dsx" => {
            let h = f.read(0, 0x28);
            if sub(&h, 0, 4) != b"3DSX" || le16(&h, 4)? <= 0x20 {
                return None;
            }
            let smdh = f.read(le32(&h, 0x20)? as i64, 0x2000);
            if sub(&smdh, 0, 4) != b"SMDH" {
                return None;
            }
            let title = |lang: usize| squash(&utf16(sub(&smdh, 8 + lang * 0x200 + 0x80, 8 + lang * 0x200 + 0x180)));
            // français, anglais
            Some(RomInfo { hints: [title(2), title(1)].into_iter().filter(|t| !t.is_empty()).collect(), ..Default::default() })
        }
        ".cxi" => Some(RomInfo { serial: ncch_code(f, 0), ..Default::default() }),
        ".cia" => {
            let h = f.read(0, 0x20);
            let at = align64(le32(&h, 0)?) + align64(le32(&h, 8)?) + align64(le32(&h, 12)?) + align64(le32(&h, 16)?);
            Some(RomInfo { serial: ncch_code(f, at), ..Default::default() })
        }
        _ => {
            let h = f.read(0x100, 0x28);
            if sub(&h, 0, 4) != b"NCSD" {
                return None;
            }
            Some(RomInfo { serial: ncch_code(f, le32(&h, 0x20)? as u64 * 0x200), ..Default::default() })
        }
    }
}

// ---------- DS ----------
fn nds_info(f: &RomFile) -> Option<RomInfo> {
    let h = f.read(0, 0x70);
    if h.len() < 0x70 {
        return None;
    }
    let mut out = RomInfo { serial: code4(sub(&h, 0x0c, 0x10)), ..Default::default() };
    let banner = le32(&h, 0x68)?;
    if banner != 0 {
        // Titres de la bannière (UTF-16) : français puis anglais ; dernière ligne = éditeur
        let b = f.read(banner as i64, 0x540);
        for at in [0x440usize, 0x340] {
            if b.len() < at + 0x100 {
                continue;
            }
            let mut lines: Vec<String> = utf16(&b[at..at + 0x100]).split('\n').map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect();
            if lines.len() > 1 {
                lines.pop();
            }
            if !lines.is_empty() {
                out.hints.push(lines.join(" "));
            }
        }
    }
    out.hints.push(ascii(sub(&h, 0, 12)));
    Some(out)
}

// ---------- Dreamcast ----------
fn ip_bin(buf: &[u8]) -> Option<RomInfo> {
    if sub(buf, 0, 15) != b"SEGA SEGAKATANA" {
        return None;
    }
    Some(RomInfo {
        serial: Some(ascii(sub(buf, 0x40, 0x4a)).replace(char::is_whitespace, "")),
        hints: vec![ascii(sub(buf, 0x80, 0x100))],
        ..Default::default()
    })
}
static GDI_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^3\s+\d+\s+\d+\s+(\d+)\s+(?:"([^"]+)"|(\S+))"#).unwrap());
fn gdi_info(file: &Path) -> Option<RomInfo> {
    let text = std::fs::read_to_string(file).ok()?;
    for line in text.lines().skip(1) {
        let Some(m) = GDI_LINE.captures(line.trim()) else { continue };
        let name = m.get(2).or(m.get(3))?.as_str();
        let track = resolve(file, name);
        let sector: u32 = m[1].parse().unwrap_or(0);
        return with_file(&track, |f| ip_bin(&f.read(if sector == 2352 { 16 } else { 0 }, 0x100)));
    }
    None
}

// ---------- Switch ----------
static SWITCH_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(0100[0-9a-f]{9})[0-9a-f]{3}\b").unwrap());
static TIK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(0100[0-9a-f]{12})[0-9a-f]{16}\.tik$").unwrap());

/// Id de titre Switch de base dans un nom (« Jeu [0100ABCD12345000][v0] ») ; mises à jour / DLC -> jeu de base.
pub fn switch_title_id(name: &str) -> Option<String> {
    SWITCH_ID.captures(name).map(|m| format!("{}000", &m[1]).to_uppercase())
}
/// Id de titre d'un .nsp / .nsz : nom du ticket (<id de titre><génération de clé>.tik) dans la liste des fichiers.
fn nsp_title_id(f: &RomFile) -> Option<String> {
    let h = f.read(0, 16);
    if sub(&h, 0, 4) != b"PFS0" {
        return None;
    }
    let count = le32(&h, 4)? as u64;
    let str_size = le32(&h, 8)? as u64;
    if count > 2000 {
        return None;
    }
    let names = latin1(&f.read(16 + count as i64 * 24, str_size));
    names.split('\0').find_map(|n| TIK.captures(n).and_then(|m| switch_title_id(&m[1])))
}

// ---------- point d'entrée ----------
fn resolve(file: &Path, rel: &str) -> PathBuf {
    file.parent().unwrap_or(Path::new(".")).join(rel)
}

static CUE_FILE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)^FILE\s+(?:"([^"]+)"|(\S+))"#).unwrap());

/// Premier fichier d'un .cue (FILE "…") ou d'un .m3u.
pub fn first_referenced(file: &Path, ext: &str) -> Option<PathBuf> {
    let text = std::fs::read_to_string(file).ok()?;
    for line in text.lines() {
        let t = line.trim();
        let r = if ext == ".cue" {
            CUE_FILE.captures(t).and_then(|m| m.get(1).or(m.get(2)).map(|x| x.as_str().to_string()))
        } else if !t.is_empty() && !t.starts_with('#') {
            Some(t.to_string())
        } else {
            None
        };
        if let Some(r) = r {
            return Some(resolve(file, &r));
        }
    }
    None
}

static WIIU_CODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<product_code[^>]*>\s*WUP-[A-Z]-([A-Z0-9]{4})\s*<").unwrap());
static LONGNAME_FR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<longname_fr[^>]*>([^<]+)</longname_fr>").unwrap());
static LONGNAME_EN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<longname_en[^>]*>([^<]+)</longname_en>").unwrap());

/// Titres d'un meta.xml de Wii U (français puis anglais).
pub(crate) fn wiiu_longnames(xml: &str) -> Vec<Option<String>> {
    [&*LONGNAME_FR, &*LONGNAME_EN].iter().map(|re| re.captures(xml).map(|m| squash(&m[1]))).collect()
}

/// Ce que le contenu de la ROM dit d'elle (voir l'en-tête du module). Ne lève jamais d'erreur :
/// un fichier illisible donne un RomInfo vide.
pub fn read_rom_info(file: &Path, system: &str) -> RomInfo {
    read_rom_info_at(file, system, 0).map(RomInfo::cleaned).unwrap_or_default()
}

fn read_rom_info_at(file: &Path, system: &str, depth: u32) -> Option<RomInfo> {
    let fs = file.to_string_lossy();
    let ext = extname(&fs).to_lowercase();
    let base = stem(&fs).to_string();
    let ext = ext.as_str();
    if system == "arcade" {
        return Some(RomInfo { short_name: Some(base.to_lowercase()), ..Default::default() });
    }
    if system == "switch" {
        if let Some(id) = switch_title_id(&base) {
            return Some(RomInfo { title_id: Some(id), ..Default::default() });
        }
        let id = if ext == ".nsp" || ext == ".nsz" { with_file(file, nsp_title_id) } else { None };
        return Some(RomInfo { title_id: id, ..Default::default() });
    }
    if system == "wiiu" {
        if ext != ".rpx" {
            return None;
        }
        let xml = std::fs::read_to_string(file.parent()?.join("..").join("meta").join("meta.xml")).ok()?;
        let code = WIIU_CODE.captures(&xml).map(|m| m[1].to_string());
        return Some(RomInfo { serial: code, hints: wiiu_longnames(&xml).into_iter().flatten().collect(), ..Default::default() });
    }
    if depth < 2 && (ext == ".m3u" || ext == ".cue") {
        let r = first_referenced(file, ext)?;
        if !r.exists() {
            return None;
        }
        return read_rom_info_at(&r, system, depth + 1);
    }
    if system == "dreamcast" {
        return if ext == ".gdi" { gdi_info(file) } else { None };
    }
    if ext == ".zip" || ext == ".7z" {
        if !CARTRIDGE.contains(&system) && system != "nds" {
            return None;
        }
        let entries = if ext == ".zip" {
            let mut e = with_file(file, |f| Some(zip_entries(f))).unwrap_or_default();
            if e.is_empty() {
                e = zip_entries_crate(file);
            }
            e
        } else {
            seven_zip_entries(file)
        };
        let e = main_entry(&entries)?;
        return Some(RomInfo { crc: Some(e.crc.clone()), inner: Some(stem(basename(&e.name)).to_string()), ..Default::default() });
    }
    if ext == ".chd" {
        return with_file(file, chd_info);
    }
    if CARTRIDGE.contains(&system) {
        return with_file(file, |f| cartridge_info(f, system));
    }
    match system {
        "nds" => with_file(file, nds_info),
        "3ds" => with_file(file, |f| n3ds_info(f, ext)),
        "gamecube" | "wii" => with_file(file, gc_info),
        _ if ext == ".pbp" => with_file(file, pbp_info),
        "ps1" | "ps2" | "psp" => with_file(file, disc_info),
        _ => None,
    }
}

const SNIFFABLE: &[&str] = &[".iso", ".bin", ".img", ".cso", ".ciso", ".rvz", ".gcz", ".wbfs"];

/// Console d'une image de disque d'après son contenu (formats partagés rangés hors d'un dossier de console).
pub fn sniff_system(file: &Path) -> Option<String> {
    let fs = file.to_string_lossy();
    let ext = extname(&fs).to_lowercase();
    if ext == ".cue" || ext == ".m3u" {
        let r = first_referenced(file, &ext)?;
        let rext = extname(&r.to_string_lossy()).to_lowercase();
        return if r.exists() && rext != ext { sniff_system(&r) } else { None };
    }
    if ext == ".pbp" {
        return with_file(file, pbp_info).and_then(|i| i.system);
    }
    if !SNIFFABLE.contains(&ext.as_str()) {
        return None;
    }
    with_file(file, |f| gc_info(f).and_then(|i| i.system).or_else(|| disc_info(f).and_then(|i| i.system)))
}
