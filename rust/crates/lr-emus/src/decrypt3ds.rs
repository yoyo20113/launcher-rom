//! Déchiffrement de ROMs 3DS (NCSD .3ds/.cci et NCCH .cxi), pour Azahar (port de lib/decrypt3ds.js).
//!
//! Les clés ne sont PAS fournies : elles viennent du fichier `aes_keys.txt` de l'utilisateur
//! (celui qu'Azahar lit dans son dossier `sysdata`, généré depuis sa propre console).
//! Format attendu : une ligne `nom=valeur hexadécimale` par clé, avec au minimum
//! `generator` et `slot0x2CKeyX` (+ `slot0x25KeyX`, `slot0x18KeyX`, `slot0x1BKeyX` pour les jeux récents).

use aes::cipher::{KeyIvInit, StreamCipher};
use anyhow::{anyhow, bail, Result};
use lr_base::{OnProgress, Progress, Store};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::LazyLock;

type Aes128Ctr = ctr::Ctr128BE<aes::Aes128>;

/// Taille des blocs lus (multiple de 16).
const CHUNK: u64 = 4 * 1024 * 1024;

/// Clés lues dans aes_keys.txt.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Keys {
    pub generator: Option<[u8; 16]>,
    /// KeyX par slot (0x2C, 0x25, 0x18, 0x1B…).
    pub slots: HashMap<u8, [u8; 16]>,
}

/// Méthode de chiffrement (flags[3] du NCCH) -> slot du KeyX utilisé pour ExeFS (hors icône/bannière) et RomFS.
fn slot_by_method(method: u8) -> Option<u8> {
    match method {
        0x00 => Some(0x2c),
        0x01 => Some(0x25),
        0x0a => Some(0x18),
        0x0b => Some(0x1b),
        _ => None,
    }
}

static KEY_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^([\w.]+)\s*=\s*([0-9a-f]{32})$").unwrap());
static SLOT_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^slot0x([0-9a-f]{1,2})keyx$").unwrap());

fn hex16(s: &str) -> Option<[u8; 16]> {
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(s.get(i * 2..i * 2 + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Lit un aes_keys.txt.
pub fn parse_keys(text: &str) -> Keys {
    let mut out = Keys::default();
    for raw in text.split('\n') {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
            continue;
        }
        let Some(m) = KEY_LINE.captures(line) else { continue };
        let Some(val) = hex16(&m[2]) else { continue };
        if m[1].eq_ignore_ascii_case("generator") {
            out.generator = Some(val);
        }
        if let Some(s) = SLOT_NAME.captures(&m[1]) {
            if let Ok(n) = u8::from_str_radix(&s[1], 16) {
                out.slots.insert(n, val);
            }
        }
    }
    out
}

pub fn load_keys(keys_path: &Path) -> Result<Keys> {
    let bytes = fs::read(keys_path).map_err(|_| anyhow!("Fichier de clés illisible : {}", keys_path.display()))?;
    let keys = parse_keys(&String::from_utf8_lossy(&bytes));
    if keys.generator.is_none() || !keys.slots.contains_key(&0x2c) {
        bail!("Le fichier de clés doit contenir au minimum « generator » et « slot0x2CKeyX » (aes_keys.txt de ta console).");
    }
    Ok(keys)
}

fn be(b: &[u8]) -> u128 {
    let mut a = [0u8; 16];
    a.copy_from_slice(&b[..16]);
    u128::from_be_bytes(a)
}

/// Clé normale AES = ((KeyX <<< 2) ^ KeyY) + generator, puis <<< 87.
pub fn normal_key(keys: &Keys, slot: u8, key_y: &[u8]) -> Result<[u8; 16]> {
    let x = keys
        .slots
        .get(&slot)
        .ok_or_else(|| anyhow!("Clé manquante dans aes_keys.txt : slot0x{slot:X}KeyX (nécessaire pour ce jeu)."))?;
    let g = keys.generator.ok_or_else(|| anyhow!("Clé manquante dans aes_keys.txt : generator."))?;
    let v = (be(x).rotate_left(2) ^ be(key_y)).wrapping_add(be(&g)).rotate_left(87);
    Ok(v.to_be_bytes())
}

/// IV de départ d'une région NCCH : ID de partition (big-endian) + type (1 exheader, 2 exefs, 3 romfs).
pub fn base_iv(partition_id_le: &[u8], kind: u8) -> [u8; 16] {
    let mut iv = [0u8; 16];
    for (i, b) in partition_id_le.iter().take(8).rev().enumerate() {
        iv[i] = *b;
    }
    iv[8] = kind;
    iv
}

/// IV au décalage `byte_offset` d'une région.
pub fn iv_at(base: &[u8; 16], byte_offset: u64) -> [u8; 16] {
    u128::from_be_bytes(*base).wrapping_add((byte_offset / 16) as u128).to_be_bytes()
}

/// AES-128-CTR (chiffrer = déchiffrer).
pub fn ctr(key: &[u8; 16], iv: &[u8; 16], data: &mut [u8]) {
    let mut c = Aes128Ctr::new(key.into(), iv.into());
    c.apply_keystream(data);
}

fn read_at(f: &mut File, pos: u64, len: usize) -> Result<Vec<u8>> {
    f.seek(SeekFrom::Start(pos))?;
    let mut buf = vec![0u8; len];
    let mut n = 0;
    while n < len {
        let r = f.read(&mut buf[n..])?;
        if r == 0 {
            break;
        }
        n += r;
    }
    buf.truncate(n);
    Ok(buf)
}

fn u32le(b: &[u8], off: usize) -> u64 {
    u32::from_le_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]]) as u64
}

#[derive(Debug, Clone)]
struct Range {
    start: u64,
    end: u64,
    key: [u8; 16],
    iv: [u8; 16],
}

enum Plan {
    Skip,
    AlreadyClear,
    Encrypted { base: u64, ranges: Vec<Range> },
}

/// Analyse un NCCH situé à `base` dans le fichier : ses régions à déchiffrer (plages absolues avec clé + IV).
fn plan_ncch(f: &mut File, base: u64, keys: &Keys) -> Result<Plan> {
    let hdr = read_at(f, base, 0x200)?;
    if hdr.len() < 0x200 || &hdr[0x100..0x104] != b"NCCH" {
        return Ok(Plan::Skip);
    }
    let flags = &hdr[0x188..0x190];
    let method = flags[3];
    let bits = flags[7];
    let unit = 0x200u64 << flags[6];
    if bits & 0x04 != 0 {
        return Ok(Plan::AlreadyClear);
    }
    if bits & 0x01 != 0 {
        bail!("Ce jeu utilise une clé fixe (titre système ou de développement) : non pris en charge.");
    }
    if bits & 0x20 != 0 {
        bail!("Ce jeu utilise le chiffrement avec seed (titre récent, eShop) : la seed n'est pas disponible, non pris en charge.");
    }
    let Some(slot) = slot_by_method(method) else { bail!("Méthode de chiffrement NCCH inconnue : 0x{method:x}") };

    let key_y = &hdr[0..16];
    let pid = &hdr[0x108..0x110];
    let key0 = normal_key(keys, 0x2c, key_y)?;
    let key1 = if method == 0 { key0 } else { normal_key(keys, slot, key_y)? };

    let mut ranges = Vec::new();
    let add = |ranges: &mut Vec<Range>, start: u64, end: u64, key: [u8; 16], iv: &[u8; 16], from: u64| {
        if end > start {
            ranges.push(Range { start, end, key, iv: iv_at(iv, start - from) });
        }
    };

    // ExHeader : 0x800 octets juste après l'en-tête
    if u32le(&hdr, 0x180) != 0 {
        add(&mut ranges, base + 0x200, base + 0x200 + 0x800, key0, &base_iv(pid, 1), base + 0x200);
    }

    // ExeFS : en-tête + icône + bannière avec la clé 0x2C, le reste avec la clé secondaire
    let exe_off = u32le(&hdr, 0x1a0) * unit;
    let exe_len = u32le(&hdr, 0x1a4) * unit;
    if exe_len != 0 {
        let start = base + exe_off;
        let iv = base_iv(pid, 2);
        let mut exe_hdr = read_at(f, start, 0x200)?;
        ctr(&key0, &iv_at(&iv, 0), &mut exe_hdr);
        exe_hdr.resize(0x200, 0);
        struct ExeFile {
            name: Vec<u8>,
            off: u64,
            end: u64,
        }
        let mut files = Vec::new();
        for i in 0..10 {
            let name: Vec<u8> = exe_hdr[i * 16..i * 16 + 8].iter().take_while(|b| **b != 0).copied().collect();
            let off = u32le(&exe_hdr, i * 16 + 8);
            let size = u32le(&exe_hdr, i * 16 + 12);
            if !name.is_empty() && size != 0 {
                files.push(ExeFile { name, off: 0x200 + off, end: 0x200 + off + size.div_ceil(0x200) * 0x200 });
            }
        }
        files.sort_by_key(|f| f.off);
        let mut pos = 0u64;
        let seg = |ranges: &mut Vec<Range>, pos: &mut u64, to: u64, key: [u8; 16]| {
            if to > *pos {
                add(ranges, start + *pos, start + to, key, &iv, start);
            }
            *pos = (*pos).max(to);
        };
        seg(&mut ranges, &mut pos, 0x200, key0);
        for fl in &files {
            if fl.off < pos || fl.end > exe_len {
                bail!("ExeFS invalide (fichier corrompu ou clés incorrectes).");
            }
            seg(&mut ranges, &mut pos, fl.off, key0);
            let k = if method == 0 || fl.name == b"icon" || fl.name == b"banner" { key0 } else { key1 };
            seg(&mut ranges, &mut pos, fl.end, k);
        }
        seg(&mut ranges, &mut pos, exe_len, key0);
        // Contrôle : un ExeFS bien déchiffré contient forcément un « .code » ou un nom lisible
        if files.is_empty() || files.iter().any(|f| !f.name.iter().all(|b| (0x20..=0x7e).contains(b))) {
            bail!("Les clés ne correspondent pas à ce jeu (ExeFS illisible après déchiffrement). Vérifie ton aes_keys.txt.");
        }
    }

    // RomFS : clé secondaire
    let rom_off = u32le(&hdr, 0x1b0) * unit;
    let rom_len = u32le(&hdr, 0x1b4) * unit;
    if rom_len != 0 {
        add(&mut ranges, base + rom_off, base + rom_off + rom_len, key1, &base_iv(pid, 3), base + rom_off);
    }

    Ok(Plan::Encrypted { base, ranges })
}

/// Liste des NCCH du fichier (NCSD : jusqu'à 8 partitions).
fn list_ncch(f: &mut File, size: u64) -> Result<Vec<u64>> {
    let head = read_at(f, 0, 0x200)?;
    let magic = head.get(0x100..0x104);
    if magic == Some(b"NCCH") {
        return Ok(vec![0]);
    }
    if magic == Some(b"NCSD") {
        let unit = 0x200u64 << head[0x18e];
        let mut bases = Vec::new();
        for i in 0..8 {
            let off = u32le(&head, 0x120 + i * 8) * unit;
            let len = u32le(&head, 0x124 + i * 8) * unit;
            if len != 0 && off + 0x200 <= size {
                bases.push(off);
            }
        }
        return Ok(bases);
    }
    if head.len() >= 4 && u32le(&head, 0) == 0x2020 {
        bail!("Les fichiers .cia ne sont pas pris en charge : utilise une ROM .3ds / .cci / .cxi.");
    }
    bail!("Fichier non reconnu : ce n'est pas une ROM 3DS (.3ds, .cci ou .cxi).")
}

/// Résultat de `decrypt_rom` : `{ alreadyClear, size }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Decrypted {
    pub already_clear: bool,
    pub size: u64,
}

fn fmt_go(bytes: u64) -> String {
    if bytes >= 1_073_741_824 {
        format!("{:.2} Go", bytes as f64 / 1_073_741_824.0)
    } else {
        format!("{:.1} Mo", bytes as f64 / 1_048_576.0)
    }
}

/// Progression : `stage` « Déchiffrement », `ratio` 0..1, `message` comme l'interface JS
/// (« Déchiffrement — 1.2 Go / 3.5 Go (34 %) »), `id` = chemin de la ROM.
fn progress(id: &str, done: u64, total: u64) -> Progress {
    let ratio = if total > 0 { done as f64 / total as f64 } else { 1.0 };
    Progress {
        id: id.into(),
        stage: "Déchiffrement".into(),
        ratio: Some(ratio),
        message: format!("Déchiffrement — {} / {} ({} %)", fmt_go(done), fmt_go(total), (ratio * 100.0).floor() as u64),
    }
}

/// Déchiffre `input` vers `output`. Si la ROM est déjà en clair, le fichier est simplement copié.
/// En cas d'erreur, `output` est supprimé.
pub fn decrypt_rom(input: &Path, output: &Path, keys_path: &Path, on_progress: OnProgress) -> Result<Decrypted> {
    let keys = load_keys(keys_path)?;
    let mut src = File::open(input).map_err(|e| anyhow!("ROM illisible : {} ({e})", input.display()))?;
    let id = input.to_string_lossy().into_owned();
    let r = (|| -> Result<Decrypted> {
        let size = src.metadata()?.len();
        let bases = list_ncch(&mut src, size)?;
        if bases.is_empty() {
            bail!("Aucune partition NCCH trouvée dans ce fichier.");
        }
        let mut plans = Vec::new();
        for b in bases {
            plans.push(plan_ncch(&mut src, b, &keys)?);
        }
        let real: Vec<&Plan> = plans.iter().filter(|p| !matches!(p, Plan::Skip)).collect();
        if real.is_empty() {
            bail!("Aucune partition NCCH valide dans ce fichier.");
        }
        let already_clear = real.iter().all(|p| matches!(p, Plan::AlreadyClear));
        let mut ranges: Vec<Range> = real
            .iter()
            .flat_map(|p| match p {
                Plan::Encrypted { ranges, .. } => ranges.clone(),
                _ => vec![],
            })
            .collect();
        ranges.sort_by_key(|r| r.start);

        let mut dst = File::create(output)?;
        let mut done = 0u64;
        let mut tick = |n: u64| {
            done += n;
            on_progress(progress(&id, done, size));
        };
        let copy = |src: &mut File, dst: &mut File, from: u64, to: u64, tick: &mut dyn FnMut(u64)| -> Result<()> {
            let mut pos = from;
            while pos < to {
                let buf = read_at(src, pos, CHUNK.min(to - pos) as usize)?;
                if buf.is_empty() {
                    break;
                }
                dst.seek(SeekFrom::Start(pos))?;
                dst.write_all(&buf)?;
                tick(buf.len() as u64);
                pos += CHUNK;
            }
            Ok(())
        };

        let mut pos = 0u64;
        for r in &ranges {
            copy(&mut src, &mut dst, pos, r.start, &mut tick)?;
            let mut p = r.start;
            while p < r.end {
                let mut buf = read_at(&mut src, p, CHUNK.min(r.end - p) as usize)?;
                if buf.is_empty() {
                    break;
                }
                ctr(&r.key, &iv_at(&r.iv, p - r.start), &mut buf);
                dst.seek(SeekFrom::Start(p))?;
                dst.write_all(&buf)?;
                tick(buf.len() as u64);
                p += CHUNK;
            }
            pos = r.end;
        }
        copy(&mut src, &mut dst, pos, size, &mut tick)?;

        // Marque les partitions comme « non chiffrées » (NoCrypto) pour l'émulateur
        for p in &real {
            let Plan::Encrypted { base, .. } = p else { continue };
            let mut flags = read_at(&mut src, base + 0x188, 8)?;
            flags[3] = 0;
            flags[7] = (flags[7] & !(0x01 | 0x20)) | 0x04;
            dst.seek(SeekFrom::Start(base + 0x188))?;
            dst.write_all(&flags)?;
        }
        dst.flush()?;
        Ok(Decrypted { already_clear, size })
    })();
    if r.is_err() {
        let _ = fs::remove_file(output);
    }
    r
}

/// Cherche un aes_keys.txt dans les dossiers donnés (Azahar : <dossier>/user/sysdata/aes_keys.txt),
/// puis à l'emplacement standard d'Azahar installé « à la main » (%APPDATA%\Azahar\sysdata).
pub fn find_keys_file<P: AsRef<Path>>(dirs: &[P]) -> Option<PathBuf> {
    const SKIP: &[&str] = &["roms", "games", "nand", "sdmc", "shaders", "cache"];
    fn walk(dir: &Path, depth: usize) -> Option<PathBuf> {
        let entries: Vec<_> = fs::read_dir(dir).ok()?.flatten().collect();
        for e in &entries {
            if e.file_type().is_ok_and(|t| t.is_file()) && e.file_name().to_string_lossy().to_lowercase() == "aes_keys.txt" {
                return Some(e.path());
            }
        }
        if depth >= 4 {
            return None;
        }
        for e in &entries {
            if e.file_type().is_ok_and(|t| t.is_dir()) && !SKIP.contains(&e.file_name().to_string_lossy().to_lowercase().as_str()) {
                if let Some(r) = walk(&e.path(), depth + 1) {
                    return Some(r);
                }
            }
        }
        None
    }
    for d in dirs {
        let d = d.as_ref();
        if d.as_os_str().is_empty() {
            continue;
        }
        if let Some(r) = walk(d, 0) {
            return Some(r);
        }
    }
    let roaming = std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("Azahar").join("sysdata").join("aes_keys.txt"))?;
    roaming.exists().then_some(roaming)
}

static DECRYPTED_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\s*\(déchiffré\)$").unwrap());

/// Chemin de sortie libre : « Nom (déchiffré).3ds », puis « (déchiffré 2) », « (déchiffré 3) »…
pub fn free_output_path(dir: &Path, input_path: &Path) -> PathBuf {
    let file = input_path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    // `path.extname` : « .ext » après le dernier point, sauf en tête du nom
    let (stem, ext) = match file.rfind('.') {
        Some(i) if i > 0 => (&file[..i], &file[i..]),
        _ => (file.as_str(), ""),
    };
    let base = DECRYPTED_SUFFIX.replace(stem, "").into_owned();
    let mut p = dir.join(format!("{base} (déchiffré){ext}"));
    let mut i = 2;
    while p.exists() {
        p = dir.join(format!("{base} (déchiffré {i}){ext}"));
        i += 1;
    }
    p
}

/// Fichier de clés d'Azahar à utiliser : `config.azaharKeys` s'il existe, sinon recherche dans le dossier
/// d'Azahar installé par le launcher (`config.installed.azahar.dir`), puis %APPDATA%\Azahar.
pub fn azahar_keys_path(store: &Store) -> Option<PathBuf> {
    if let Some(k) = store.get::<String>("azaharKeys").filter(|k| !k.is_empty() && Path::new(k).exists()) {
        return Some(PathBuf::from(k));
    }
    let dir = store.raw("installed").and_then(|i| i.get("azahar")?.get("dir")?.as_str().map(String::from)).unwrap_or_default();
    find_keys_file(&[dir])
}

/// Résultat de `decrypt:run` réussi : `{ output, alreadyClear }`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DecryptRun {
    pub output: String,
    pub already_clear: bool,
}

static DECRYPTING: AtomicBool = AtomicBool::new(false);

/// `decrypt:run` : déchiffre `input` dans le dossier de ROMs `folder` (« Nom (déchiffré).3ds »), via un
/// fichier `.part` renommé à la fin. Un seul déchiffrement à la fois.
pub fn run(input: &Path, folder: &Path, keys_path: Option<&Path>, on_progress: OnProgress) -> Result<DecryptRun> {
    if DECRYPTING.swap(true, Ordering::SeqCst) {
        bail!("Un déchiffrement est déjà en cours.");
    }
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            DECRYPTING.store(false, Ordering::SeqCst);
        }
    }
    let _release = Release;
    if input.as_os_str().is_empty() || !input.exists() {
        bail!("ROM introuvable : {}", input.display());
    }
    if folder.as_os_str().is_empty() || !folder.exists() {
        bail!("Dossier de ROMs introuvable. Ajoute-en un dans les réglages.");
    }
    let Some(keys_path) = keys_path else {
        bail!("Fichier de clés introuvable : choisis ton aes_keys.txt (celui d'Azahar, dans son dossier sysdata).");
    };
    let output = free_output_path(folder, input);
    let abs = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()).to_string_lossy().to_lowercase();
    if abs(&output) == abs(input) {
        bail!("Le fichier de sortie serait identique à la ROM source.");
    }
    let part = PathBuf::from(format!("{}.part", output.display()));
    let r = decrypt_rom(input, &part, keys_path, on_progress).and_then(|d| {
        fs::rename(&part, &output)?;
        Ok(DecryptRun { output: output.to_string_lossy().into_owned(), already_clear: d.already_clear })
    });
    if r.is_err() {
        let _ = fs::remove_file(&part);
    }
    r
}

/// Valeur JSON `decrypt:info` : `{ keys, folders }`.
pub fn info(store: &Store) -> Value {
    serde_json::json!({
        "keys": azahar_keys_path(store).map(|p| p.to_string_lossy().into_owned()),
        "folders": store.raw("romFolders").unwrap_or(Value::Array(vec![])),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    thread_local!(static SEED: Cell<u64> = Cell::new(
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64 | 1
    ));

    /// Octets pseudo-aléatoires (xorshift : pas besoin d'une crate pour un test).
    fn rnd(n: usize) -> Vec<u8> {
        SEED.with(|s| {
            let mut x = s.get();
            let v = (0..n)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 7;
                    x ^= x << 17;
                    (x >> 24) as u8
                })
                .collect();
            s.set(x);
            v
        })
    }
    fn r16() -> [u8; 16] {
        rnd(16).try_into().unwrap()
    }
    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }
    fn w32(b: &mut [u8], off: usize, v: u32) {
        b[off..off + 4].copy_from_slice(&v.to_le_bytes());
    }
    fn enc(key: &[u8; 16], iv: &[u8; 16], data: &[u8]) -> Vec<u8> {
        let mut d = data.to_vec();
        ctr(key, iv, &mut d);
        d
    }

    fn fake_ncch(keys: &Keys, method: u8) -> (Vec<u8>, Vec<u8>) {
        let mut hdr = vec![0u8; 0x200];
        hdr[..0x100].copy_from_slice(&rnd(0x100)); // « signature » = KeyY
        hdr[0x100..0x104].copy_from_slice(b"NCCH");
        hdr[0x108..0x110].copy_from_slice(&rnd(8)); // ID de partition
        w32(&mut hdr, 0x180, 0x800); // taille ExHeader
        hdr[0x188 + 3] = method;
        hdr[0x188 + 7] = 0; // chiffré
        hdr[0x188 + 6] = 0; // unité 0x200
        let exh = rnd(0x800);
        let code = rnd(0x400);
        let icon = rnd(0x200);
        let mut exefs = vec![0u8; 0x200 + 0x400 + 0x200];
        exefs[0..5].copy_from_slice(b".code");
        w32(&mut exefs, 8, 0);
        w32(&mut exefs, 12, 0x400);
        exefs[16..20].copy_from_slice(b"icon");
        w32(&mut exefs, 24, 0x400);
        w32(&mut exefs, 28, 0x200);
        exefs[0x200..0x600].copy_from_slice(&code);
        exefs[0x600..0x800].copy_from_slice(&icon);
        let romfs = rnd(0x1000);
        let exe_off = (0x200 + 0x800) / 0x200; // en unités
        w32(&mut hdr, 0x1a0, exe_off);
        w32(&mut hdr, 0x1a4, (exefs.len() / 0x200) as u32);
        let rom_off = exe_off + (exefs.len() / 0x200) as u32;
        w32(&mut hdr, 0x1b0, rom_off);
        w32(&mut hdr, 0x1b4, (romfs.len() / 0x200) as u32);
        let plain = [hdr.clone(), exh.clone(), exefs.clone(), romfs.clone()].concat();

        // chiffrement (indépendant du code testé pour la découpe des régions)
        let pid = &hdr[0x108..0x110];
        let y = &hdr[0..16];
        let k0 = normal_key(keys, 0x2c, y).unwrap();
        let k1 = if method == 0 { k0 } else { normal_key(keys, 0x25, y).unwrap() };
        let mut out = plain.clone();
        out[0x200..0xa00].copy_from_slice(&enc(&k0, &base_iv(pid, 1), &exh));
        let e = exe_off as usize * 0x200;
        out[e..e + 0x200].copy_from_slice(&enc(&k0, &iv_at(&base_iv(pid, 2), 0), &exefs[..0x200]));
        out[e + 0x200..e + 0x600].copy_from_slice(&enc(&k1, &iv_at(&base_iv(pid, 2), 0x200), &code));
        out[e + 0x600..e + 0x800].copy_from_slice(&enc(&k0, &iv_at(&base_iv(pid, 2), 0x600), &icon));
        let r = rom_off as usize * 0x200;
        out[r..r + 0x1000].copy_from_slice(&enc(&k1, &base_iv(pid, 3), &romfs));
        (plain, out)
    }

    #[test]
    fn dechiffreur_3ds() {
        let tmp = tempfile::tempdir().unwrap();
        let t = tmp.path();
        let keys = Keys { generator: Some(r16()), slots: [(0x2c, r16()), (0x25, r16())].into_iter().collect() };
        let keys_path = t.join("aes_keys.txt");
        fs::write(
            &keys_path,
            format!(
                "# commentaire\r\ngenerator={}\r\nslot0x2CKeyX={}\nslot0x25KeyX={}\n",
                hex(&keys.generator.unwrap()),
                hex(&keys.slots[&0x2c]).to_uppercase(),
                hex(&keys.slots[&0x25])
            ),
        )
        .unwrap();
        assert_eq!(load_keys(&keys_path).unwrap(), keys, "parseKeys");
        let no = |_p: Progress| {};

        for method in [0u8, 1] {
            let (plain, encd) = fake_ncch(&keys, method);
            // conteneur NCSD : en-tête 0x200 + une partition NCCH
            let mut ncsd = vec![0u8; 0x200];
            ncsd[0x100..0x104].copy_from_slice(b"NCSD");
            w32(&mut ncsd, 0x120, 1);
            w32(&mut ncsd, 0x124, (encd.len() / 0x200) as u32);
            let input = t.join(format!("jeu{method}.3ds"));
            fs::write(&input, [ncsd.clone(), encd].concat()).unwrap();
            let output = t.join(format!("jeu{method}.out.3ds"));
            let last = std::sync::Mutex::new(None);
            let res = decrypt_rom(&input, &output, &keys_path, &|p| *last.lock().unwrap() = Some(p)).unwrap();
            assert!(!res.already_clear);
            let last = last.into_inner().unwrap().unwrap();
            assert_eq!(last.ratio, Some(1.0));
            assert!(last.message.ends_with("(100 %)"), "{}", last.message);
            let got = fs::read(&output).unwrap();
            let mut want = [ncsd, plain].concat();
            want[0x200 + 0x188 + 3] = 0;
            want[0x200 + 0x188 + 7] = 0x04; // NoCrypto
            assert!(got == want, "méthode {method} : déchiffrement incorrect");

            // déjà en clair -> simple copie
            let again = t.join(format!("jeu{method}.again.3ds"));
            assert!(decrypt_rom(&output, &again, &keys_path, &no).unwrap().already_clear);
            assert_eq!(fs::read(&again).unwrap(), got);
        }

        // mauvaises clés -> erreur claire, pas de fichier laissé
        let bad = t.join("mauvaises.txt");
        fs::write(&bad, format!("generator={}\nslot0x2CKeyX={}\nslot0x25KeyX={}\n", hex(&rnd(16)), hex(&rnd(16)), hex(&rnd(16)))).unwrap();
        let o = t.join("bad.out");
        let e = decrypt_rom(&t.join("jeu1.3ds"), &o, &bad, &no).unwrap_err().to_string();
        assert!(e.to_lowercase().contains("clés"), "{e}");
        assert!(!o.exists());
        let e = decrypt_rom(&keys_path, &o, &keys_path, &no).unwrap_err().to_string();
        assert!(e.contains("non reconnu"), "{e}");
        let e = load_keys(&t.join("absent.txt")).unwrap_err().to_string();
        assert!(e.starts_with("Fichier de clés illisible"));
        fs::write(t.join("vide.txt"), "generator=00").unwrap();
        assert!(load_keys(&t.join("vide.txt")).unwrap_err().to_string().contains("slot0x2CKeyX"));

        // nom de sortie libre
        let p1 = free_output_path(t, &t.join("Zelda.3ds"));
        assert_eq!(p1.file_name().unwrap(), "Zelda (déchiffré).3ds");
        fs::write(&p1, "").unwrap();
        assert_eq!(free_output_path(t, &t.join("Zelda.3ds")).file_name().unwrap(), "Zelda (déchiffré 2).3ds");
        assert_eq!(free_output_path(t, &p1).file_name().unwrap(), "Zelda (déchiffré 2).3ds", "pas de « (déchiffré) (déchiffré) »");

        // decrypt:run : sortie dans le dossier de ROMs, via .part
        let roms = t.join("roms");
        fs::create_dir_all(&roms).unwrap();
        let r = run(&t.join("jeu0.3ds"), &roms, Some(&keys_path), &no).unwrap();
        assert!(!r.already_clear);
        assert!(r.output.ends_with("jeu0 (déchiffré).3ds"));
        assert!(Path::new(&r.output).exists());
        assert!(fs::read_dir(&roms).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().ends_with(".part")));
        let e = run(&t.join("jeu0.3ds"), &roms, None, &no).unwrap_err().to_string();
        assert!(e.starts_with("Fichier de clés introuvable"));
    }

    #[test]
    fn recherche_des_cles() {
        let tmp = tempfile::tempdir().unwrap();
        let az = tmp.path().join("azahar");
        fs::create_dir_all(az.join("user").join("sysdata")).unwrap();
        fs::create_dir_all(az.join("roms")).unwrap();
        fs::write(az.join("roms").join("aes_keys.txt"), "").unwrap(); // dossier ignoré… mais sans effet ici
        let k = az.join("user").join("sysdata").join("AES_KEYS.txt");
        fs::write(&k, "").unwrap();
        assert_eq!(find_keys_file(&[PathBuf::new(), az.clone()]).unwrap(), k);
        let store = Store::memory(serde_json::json!({ "installed": { "azahar": { "dir": az.to_string_lossy() } }, "romFolders": [] }));
        assert_eq!(azahar_keys_path(&store).unwrap(), k);
        store.set("azaharKeys", az.join("roms").join("aes_keys.txt").to_string_lossy());
        assert_eq!(azahar_keys_path(&store).unwrap(), az.join("roms").join("aes_keys.txt"), "choix manuel d'abord");
        assert_eq!(info(&store)["folders"], serde_json::json!([]));
    }

    #[test]
    fn cle_normale_connue() {
        // Vérifie l'arithmétique 128 bits (rotations, addition modulo 2^128) contre un calcul fait à la main.
        let keys = Keys { generator: Some([0xff; 16]), slots: [(0x2c, [0u8; 16])].into_iter().collect() };
        // ((0 <<< 2) ^ 1) + (2^128 - 1) = 0 (mod 2^128), puis <<< 87 = 0
        let mut y = [0u8; 16];
        y[15] = 1;
        assert_eq!(normal_key(&keys, 0x2c, &y).unwrap(), [0u8; 16]);
        assert!(normal_key(&keys, 0x25, &y).unwrap_err().to_string().contains("slot0x25KeyX"));
        let iv = base_iv(&[1, 2, 3, 4, 5, 6, 7, 8], 3);
        assert_eq!(iv, [8, 7, 6, 5, 4, 3, 2, 1, 3, 0, 0, 0, 0, 0, 0, 0]);
        let mut ff = [0xffu8; 16];
        ff[0] = 0;
        assert_eq!(iv_at(&ff, 32), {
            let mut x = [0u8; 16];
            x[0] = 1;
            x[15] = 1;
            x
        });
    }
}
