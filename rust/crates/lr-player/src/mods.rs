//! Mods d'un jeu (port de lib/mods.js). Deux sortes :
//!  - patch (IPS, BPS, UPS) : appliqué à une COPIE de la ROM au lancement. La ROM d'origine n'est jamais
//!    modifiée ; sans mod activé, le jeu se lance comme avant.
//!  - dossier (romfs / exefs / cheats ; Switch, 3DS) : copié chez l'émulateur quand on l'active (modfolders).
//!
//!  - Les patchs sont copiés dans le dossier du launcher (on peut supprimer le fichier téléchargé).
//!  - Une ROM moddée = un fichier du même nom que l'original, dans un dossier à part, propre à chaque jeu.
//!    Il est refait seulement si la ROM ou la liste des mods activés change.
//!  - Plusieurs mods s'appliquent l'un après l'autre, dans l'ordre de la liste.
//!
//! config.json : `mods` = { chemin de la ROM -> [{ id, name, file, kind, enabled, home?, installed? }] }.

use anyhow::{anyhow, bail, Result};
use lr_base::Store;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha1::{Digest, Sha1};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use crate::modfolders::{find_root, Installed};
use crate::util;

const MAX_ROM: u64 = 512 * 1024 * 1024; // la ROM est lue en mémoire pour être patchée
static NO_PATCH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(zip|7z|rar|cue|gdi|m3u)$").unwrap());
const MISMATCH: &str = "Ce patch n'est pas fait pour cette ROM (autre version ou autre région ?).";

pub fn crc32(buf: &[u8]) -> u32 {
    crc32fast::hash(buf)
}

/// Format d'un patch d'après son en-tête : "ips" | "bps" | "ups".
pub fn patch_kind(buf: &[u8]) -> Option<&'static str> {
    if buf.starts_with(b"PATCH") {
        Some("ips")
    } else if buf.starts_with(b"BPS1") {
        Some("bps")
    } else if buf.starts_with(b"UPS1") {
        Some("ups")
    } else {
        None
    }
}

/// Nombre à longueur variable de BPS / UPS ; `p` avance.
fn varint(buf: &[u8], p: &mut usize) -> Result<u64> {
    let mut data: u64 = 0;
    let mut shift: u64 = 1;
    loop {
        let x = *buf.get(*p).ok_or_else(|| anyhow!("Patch tronqué."))? as u64;
        *p += 1;
        data = data.checked_add((x & 0x7f).checked_mul(shift).ok_or_else(|| anyhow!("Patch invalide."))?).ok_or_else(|| anyhow!("Patch invalide."))?;
        if x & 0x80 != 0 {
            return Ok(data);
        }
        shift = shift.checked_mul(128).ok_or_else(|| anyhow!("Patch invalide."))?;
        data = data.checked_add(shift).ok_or_else(|| anyhow!("Patch invalide."))?;
    }
}

fn u32le(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(b[at..at + 4].try_into().unwrap())
}

pub fn apply_ips(rom: &[u8], patch: &[u8]) -> Result<Vec<u8>> {
    let mut out = rom.to_vec();
    let grow = |out: &mut Vec<u8>, n: usize| {
        if n > out.len() {
            out.resize(n, 0);
        }
    };
    let truncated = || anyhow!("Patch IPS tronqué.");
    let mut i = 5usize;
    loop {
        if i + 3 > patch.len() {
            return Err(truncated());
        }
        if &patch[i..i + 3] == b"EOF" {
            i += 3;
            break;
        }
        if i + 5 > patch.len() {
            return Err(truncated());
        }
        let at = ((patch[i] as usize) << 16) | ((patch[i + 1] as usize) << 8) | patch[i + 2] as usize;
        let size = ((patch[i + 3] as usize) << 8) | patch[i + 4] as usize;
        i += 5;
        if size == 0 {
            // octet répété
            if i + 3 > patch.len() {
                return Err(truncated());
            }
            let n = ((patch[i] as usize) << 8) | patch[i + 1] as usize;
            grow(&mut out, at + n);
            out[at..at + n].fill(patch[i + 2]);
            i += 3;
        } else {
            if i + size > patch.len() {
                return Err(truncated());
            }
            grow(&mut out, at + size);
            out[at..at + size].copy_from_slice(&patch[i..i + size]);
            i += size;
        }
    }
    if i + 3 <= patch.len() {
        // taille finale (rare)
        let n = ((patch[i] as usize) << 16) | ((patch[i + 1] as usize) << 8) | patch[i + 2] as usize;
        if n < out.len() {
            out.truncate(n);
        }
    }
    Ok(out)
}

pub fn apply_ups(rom: &[u8], patch: &[u8]) -> Result<Vec<u8>> {
    if patch.len() < 18 {
        bail!("Patch UPS invalide.");
    }
    if crc32(&patch[..patch.len() - 4]) != u32le(patch, patch.len() - 4) {
        bail!("Patch UPS abîmé.");
    }
    let end = patch.len() - 12;
    let mut p = 4usize;
    let in_size = varint(patch, &mut p)?;
    let out_size = varint(patch, &mut p)?;
    if rom.len() as u64 != in_size || crc32(rom) != u32le(patch, end) {
        bail!(MISMATCH);
    }
    if out_size > MAX_ROM * 2 {
        bail!("Patch UPS invalide.");
    }
    let out_size = out_size as usize;
    let mut out = vec![0u8; out_size];
    let n = rom.len().min(out_size);
    out[..n].copy_from_slice(&rom[..n]);
    let mut at: u64 = 0;
    while p < end {
        at = at.saturating_add(varint(patch, &mut p)?);
        loop {
            if p >= end {
                bail!("Patch UPS tronqué.");
            }
            let x = patch[p];
            p += 1;
            if at < out_size as u64 {
                out[at as usize] ^= x;
            }
            at += 1;
            if x == 0 {
                break;
            }
        }
    }
    if crc32(&out) != u32le(patch, end + 4) {
        bail!("Le patch UPS a donné un résultat inattendu.");
    }
    Ok(out)
}

pub fn apply_bps(rom: &[u8], patch: &[u8]) -> Result<Vec<u8>> {
    let invalid = || anyhow!("Patch BPS invalide.");
    if patch.len() < 19 {
        return Err(invalid());
    }
    if crc32(&patch[..patch.len() - 4]) != u32le(patch, patch.len() - 4) {
        bail!("Patch BPS abîmé.");
    }
    let end = patch.len() - 12;
    let mut p = 4usize;
    let src_size = varint(patch, &mut p)?;
    let tgt_size = varint(patch, &mut p)?;
    let meta = varint(patch, &mut p)?; // métadonnées : ignorées
    p = p.saturating_add(meta as usize);
    if rom.len() as u64 != src_size || crc32(rom) != u32le(patch, end) {
        bail!(MISMATCH);
    }
    if tgt_size > MAX_ROM * 2 {
        return Err(invalid());
    }
    let tgt_size = tgt_size as usize;
    let mut out = vec![0u8; tgt_size];
    let mut o = 0usize;
    let mut src_rel: i64 = 0;
    let mut tgt_rel: i64 = 0;
    while p < end {
        let d = varint(patch, &mut p)?;
        let cmd = d % 4;
        let len = (d / 4 + 1) as usize;
        if o + len > tgt_size {
            return Err(invalid());
        }
        match cmd {
            0 => {
                // SourceRead
                if o + len > rom.len() {
                    return Err(invalid());
                }
                out[o..o + len].copy_from_slice(&rom[o..o + len]);
                o += len;
            }
            1 => {
                // TargetRead
                if p + len > end {
                    bail!("Patch BPS tronqué.");
                }
                out[o..o + len].copy_from_slice(&patch[p..p + len]);
                p += len;
                o += len;
            }
            _ => {
                let v = varint(patch, &mut p)?;
                let delta = (if v % 2 == 1 { -1 } else { 1 }) * (v / 2) as i64;
                if cmd == 2 {
                    // SourceCopy
                    src_rel += delta;
                    if src_rel < 0 || src_rel as usize + len > rom.len() {
                        return Err(invalid());
                    }
                    let s = src_rel as usize;
                    out[o..o + len].copy_from_slice(&rom[s..s + len]);
                    src_rel += len as i64;
                    o += len;
                } else {
                    // TargetCopy : peut recopier ce qu'il vient d'écrire, octet par octet
                    tgt_rel += delta;
                    if tgt_rel < 0 {
                        return Err(invalid());
                    }
                    for _ in 0..len {
                        let t = tgt_rel as usize;
                        out[o] = *out.get(t).ok_or_else(invalid)?;
                        o += 1;
                        tgt_rel += 1;
                    }
                }
            }
        }
    }
    if crc32(&out) != u32le(patch, end + 4) {
        bail!("Le patch BPS a donné un résultat inattendu.");
    }
    Ok(out)
}

/// Applique un patch (IPS, BPS ou UPS) à une ROM ; renvoie la ROM modifiée, la ROM donnée reste intacte.
pub fn apply_patch(rom: &[u8], patch: &[u8]) -> Result<Vec<u8>> {
    match patch_kind(patch) {
        Some("ips") => apply_ips(rom, patch),
        Some("bps") => apply_bps(rom, patch),
        Some("ups") => apply_ups(rom, patch),
        _ => bail!("Format de patch non pris en charge (IPS, BPS ou UPS)."),
    }
}

fn sha1_hex(s: &str) -> String {
    hex::encode(Sha1::digest(s.as_bytes()))
}

/// Un mod tel que gardé dans config.mods.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ModEntry {
    pub id: String,
    pub name: String,
    /// Patch copié, ou dossier racine du mod (celui qui contient romfs / exefs…).
    pub file: String,
    /// "ips" | "bps" | "ups" | "folder".
    pub kind: String,
    #[serde(default)]
    pub enabled: bool,
    /// Mod en dossier : sa copie chez le launcher.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<String>,
    /// Mod en dossier activé : ce qu'il a copié chez l'émulateur.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<Installed>,
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

/// Ce que l'interface affiche d'un mod.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct ModView {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub enabled: bool,
    pub missing: bool,
    pub emulator: Option<String>,
}

fn view(m: &ModEntry) -> ModView {
    ModView {
        id: m.id.clone(),
        name: m.name.clone(),
        kind: m.kind.clone(),
        enabled: m.enabled,
        missing: !Path::new(&m.file).exists(),
        emulator: m.installed.as_ref().map(|i| i.emulator.clone()),
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..12].to_string()
}

fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::create_dir_all(to)?;
    for e in fs::read_dir(from)? {
        let e = e?;
        let dest = to.join(e.file_name());
        if e.file_type()?.is_dir() {
            copy_dir(&e.path(), &dest)?;
        } else {
            fs::copy(e.path(), dest)?;
        }
    }
    Ok(())
}

/// Extraction d'une archive (.zip / .7z / .rar) vers un dossier : fournie par l'appli (lr-emus).
pub type Extract<'a> = &'a dyn Fn(&Path, &Path) -> Result<()>;

/// Mods de chaque jeu. `dir` : dossier du launcher pour les patchs copiés (`patches/`), les mods en dossier
/// (`folders/`) et les ROMs moddées (`roms/`).
pub struct Mods {
    store: Store,
    dir: PathBuf,
}

impl Mods {
    pub fn new(store: Store, dir: impl Into<PathBuf>) -> Self {
        Self { store, dir: dir.into() }
    }

    fn of(&self, game_path: &str) -> Vec<ModEntry> {
        self.store
            .with(|d| d.get("mods").and_then(|m| m.get(game_path)).cloned())
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default()
    }

    fn save(&self, game_path: &str, list: Vec<ModEntry>) {
        self.store.with_mut(|d| {
            let mods = d.entry("mods").or_insert_with(|| Value::Object(Map::new()));
            if !mods.is_object() {
                *mods = Value::Object(Map::new());
            }
            let m = mods.as_object_mut().unwrap();
            if list.is_empty() {
                m.remove(game_path);
            } else {
                m.insert(game_path.to_string(), serde_json::to_value(list).unwrap_or(Value::Null));
            }
        });
    }

    pub fn list(&self, game_path: &str) -> Vec<ModView> {
        self.of(game_path).iter().map(view).collect()
    }

    pub fn get(&self, game_path: &str, id: &str) -> Option<ModEntry> {
        self.of(game_path).into_iter().find(|m| m.id == id)
    }

    /// Ajoute un mod en dossier (ou une archive .zip / .7z / .rar qui en contient un) : copié chez le launcher,
    /// pas encore installé chez l'émulateur. Une archive qui ne contient qu'un patch IPS / BPS / UPS l'ajoute
    /// comme patch. Renvoie "folder" ou "patch".
    pub fn add_folder(&self, game_path: &str, src: &str, extract: Extract) -> Result<&'static str> {
        static ARCHIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(zip|7z|rar)$").unwrap());
        static PATCH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(ips|bps|ups)$").unwrap());
        let id = new_id();
        let home = self.dir.join("folders").join(&id);
        let src_p = Path::new(src);
        let name = ARCHIVE.replace(&util::base_name(src_p), "").into_owned();
        let r: Result<&'static str> = (|| {
            if fs::metadata(src_p)?.is_dir() {
                copy_dir(src_p, &home)?;
            } else {
                extract(src_p, &home)?;
            }
            let Some(root) = find_root(&home, 4) else {
                fn walk(d: &Path, depth: u32, found: &mut Vec<PathBuf>) -> std::io::Result<()> {
                    for e in fs::read_dir(d)? {
                        let e = e?;
                        if e.file_type()?.is_dir() {
                            if depth > 0 {
                                walk(&e.path(), depth - 1, found)?;
                            }
                        } else if PATCH.is_match(&e.file_name().to_string_lossy()) {
                            found.push(e.path());
                        }
                    }
                    Ok(())
                }
                let mut found = Vec::new();
                walk(&home, 3, &mut found)?;
                if found.is_empty() {
                    bail!("« {name} » ne ressemble pas à un mod : il lui faut un dossier « romfs », « exefs » ou « cheats », ou un patch IPS / BPS / UPS.");
                }
                for f in &found {
                    self.add(game_path, &util::lossy(f))?;
                }
                let _ = fs::remove_dir_all(&home);
                return Ok("patch");
            };
            let mut list = self.of(game_path);
            list.push(ModEntry {
                id: id.clone(),
                name: name.clone(),
                file: util::lossy(&root),
                kind: "folder".into(),
                enabled: false,
                home: Some(util::lossy(&home)),
                ..Default::default()
            });
            self.save(game_path, list);
            Ok("folder")
        })();
        if r.is_err() {
            let _ = fs::remove_dir_all(&home);
        }
        r
    }

    /// Note (ou oublie, avec None) ce que le mod en dossier a copié chez l'émulateur, et l'active en conséquence.
    pub fn set_installed(&self, game_path: &str, id: &str, installed: Option<Installed>) -> Vec<ModView> {
        let list = self
            .of(game_path)
            .into_iter()
            .map(|mut m| {
                if m.id == id {
                    m.enabled = installed.is_some();
                    m.installed = installed.clone();
                }
                m
            })
            .collect();
        self.save(game_path, list);
        self.list(game_path)
    }

    /// Ajoute un patch à un jeu (activé tout de suite).
    pub fn add(&self, game_path: &str, file: &str) -> Result<Vec<ModView>> {
        let buf = fs::read(file)?;
        let fname = util::base_name(Path::new(file));
        let Some(kind) = patch_kind(&buf) else { bail!("« {fname} » n'est pas un patch IPS, BPS ou UPS.") };
        let id = new_id();
        let copy = self.dir.join("patches").join(format!("{id}.{kind}"));
        fs::create_dir_all(copy.parent().unwrap())?;
        fs::write(&copy, &buf)?;
        let name = match fname.rfind('.') {
            Some(i) if i + 1 < fname.len() => fname[..i].to_string(),
            _ => fname.clone(),
        };
        let mut list = self.of(game_path);
        list.push(ModEntry { id, name, file: util::lossy(&copy), kind: kind.into(), enabled: true, ..Default::default() });
        self.save(game_path, list);
        Ok(self.list(game_path))
    }

    pub fn set_enabled(&self, game_path: &str, id: &str, enabled: bool) -> Vec<ModView> {
        let list = self
            .of(game_path)
            .into_iter()
            .map(|mut m| {
                if m.id == id {
                    m.enabled = enabled;
                }
                m
            })
            .collect();
        self.save(game_path, list);
        self.list(game_path)
    }

    pub fn remove(&self, game_path: &str, id: &str) -> Vec<ModView> {
        let list = self.of(game_path);
        if let Some(gone) = list.iter().find(|m| m.id == id) {
            match &gone.home {
                Some(h) => {
                    let _ = fs::remove_dir_all(h);
                }
                None => {
                    let _ = fs::remove_file(&gone.file);
                }
            }
        }
        self.save(game_path, list.into_iter().filter(|m| m.id != id).collect());
        self.list(game_path)
    }

    /// Fichier à donner à l'émulateur : la ROM elle-même sans mod activé, sinon sa copie moddée
    /// (refaite seulement si la ROM ou les mods ont changé). Erreur claire si un patch ne va pas.
    pub fn resolve(&self, game_path: &str) -> Result<String> {
        let active: Vec<ModEntry> = self.of(game_path).into_iter().filter(|m| m.kind != "folder" && m.enabled).collect();
        if active.is_empty() {
            return Ok(game_path.to_string());
        }
        for m in &active {
            if !Path::new(&m.file).exists() {
                bail!("Le mod « {} » a disparu : retire-le de la liste.", m.name);
            }
        }
        if NO_PATCH.is_match(game_path) {
            bail!("Les mods ne marchent pas sur une ROM compressée (.zip, .7z) ni sur un jeu en plusieurs fichiers (.cue, .gdi, .m3u) : désactive-les ou décompresse la ROM.");
        }
        let st = fs::metadata(game_path)?;
        if st.len() > MAX_ROM {
            bail!("Cette ROM est trop grosse pour être patchée (plus de 512 Mo).");
        }
        let key = sha1_hex(game_path)[..12].to_string();
        let out = self.dir.join("roms").join(&key).join(util::base_name(Path::new(game_path)));
        let mtime = st.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs_f64() * 1000.0).unwrap_or(0.0);
        let sizes: Vec<Value> = active.iter().map(|m| serde_json::json!([m.id, fs::metadata(&m.file).map(|x| x.len()).unwrap_or(0)])).collect();
        let stamp = sha1_hex(&serde_json::json!([game_path, st.len(), mtime, sizes]).to_string());
        let stamp_file = self.dir.join("roms").join(format!("{key}.stamp"));
        if fs::read_to_string(&stamp_file).ok().as_deref() == Some(stamp.as_str()) && out.exists() {
            return Ok(util::lossy(&out));
        }

        let mut rom = fs::read(game_path)?;
        for m in &active {
            rom = fs::read(&m.file).map_err(anyhow::Error::from).and_then(|p| apply_patch(&rom, &p)).map_err(|e| anyhow!("Mod « {} » : {e}", m.name))?;
        }
        fs::create_dir_all(out.parent().unwrap())?;
        let mut part = out.clone().into_os_string();
        part.push(".part");
        fs::write(&part, &rom)?;
        fs::rename(&part, &out)?;
        fs::write(&stamp_file, stamp)?;
        Ok(util::lossy(&out))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::modfolders;
    use lr_base::Emulator;

    fn be(n: u32, len: usize) -> Vec<u8> {
        n.to_be_bytes()[4 - len..].to_vec()
    }
    fn vint(mut n: u64) -> Vec<u8> {
        let mut out = vec![];
        loop {
            let x = (n & 0x7f) as u8;
            n >>= 7;
            if n == 0 {
                out.push(0x80 | x);
                break;
            }
            out.push(x);
            n -= 1;
        }
        out
    }
    fn u32b(n: u32) -> Vec<u8> {
        n.to_le_bytes().to_vec()
    }
    fn cat(parts: &[&[u8]]) -> Vec<u8> {
        parts.concat()
    }

    const ROM: &[u8] = b"ABCDEFGHIJKLMNOP";
    const TARGET: &[u8] = b"ABxyEFGHIJKLzzzzQR"; // 2 octets changés, 4 répétés, 2 ajoutés

    fn ips() -> Vec<u8> {
        cat(&[b"PATCH", &be(2, 3), &be(2, 2), b"xy", &be(12, 3), &be(0, 2), &be(4, 2), b"z", &be(16, 3), &be(2, 2), b"QR", b"EOF"])
    }

    // Port de test/mods.js : patchs construits à la main
    #[test]
    fn patchs() {
        let ips = ips();
        assert_eq!(patch_kind(&ips), Some("ips"));
        assert_eq!(apply_patch(ROM, &ips).unwrap(), TARGET);

        // UPS : XOR des octets qui changent
        let mut padded = ROM.to_vec();
        padded.resize(TARGET.len(), 0);
        let mut hunks: Vec<u8> = vec![];
        let mut last = 0usize;
        let mut i = 0usize;
        while i < TARGET.len() {
            if padded[i] == TARGET[i] {
                i += 1;
                continue;
            }
            let mut j = i;
            let mut run = vec![];
            while j < TARGET.len() && padded[j] != TARGET[j] {
                run.push(padded[j] ^ TARGET[j]);
                j += 1;
            }
            hunks.extend(vint((i - last) as u64));
            hunks.extend(run);
            hunks.push(0);
            last = j + 1;
            i = j;
        }
        let body = cat(&[b"UPS1", &vint(ROM.len() as u64), &vint(TARGET.len() as u64), &hunks, &u32b(crc32(ROM)), &u32b(crc32(TARGET))]);
        let ups = cat(&[&body, &u32b(crc32(&body))]);
        assert_eq!(patch_kind(&ups), Some("ups"));
        assert_eq!(apply_patch(ROM, &ups).unwrap(), TARGET);

        // BPS : tout en TargetRead
        let act = |cmd: u64, len: u64| vint((len - 1) * 4 + cmd);
        let simple = cat(&[b"BPS1", &vint(ROM.len() as u64), &vint(TARGET.len() as u64), &vint(0), &act(1, TARGET.len() as u64), TARGET]);
        let bps = cat(&[&simple, &u32b(crc32(ROM)), &u32b(crc32(TARGET))]);
        let bps_full = cat(&[&bps, &u32b(crc32(&bps))]);
        assert_eq!(patch_kind(&bps_full), Some("bps"));
        assert_eq!(apply_patch(ROM, &bps_full).unwrap(), TARGET);

        // SourceRead + TargetRead + TargetCopy
        let t2 = b"ABxyzxyz";
        let body2 = cat(&[
            b"BPS1",
            &vint(ROM.len() as u64),
            &vint(t2.len() as u64),
            &vint(0),
            &act(0, 2),
            &act(1, 3),
            b"xyz",
            &act(3, 3),
            &vint(2 << 1),
            &u32b(crc32(ROM)),
            &u32b(crc32(t2)),
        ]);
        let bps2 = cat(&[&body2, &u32b(crc32(&body2))]);
        assert_eq!(apply_patch(ROM, &bps2).unwrap(), t2);

        // Mauvaise ROM : message clair
        assert!(apply_patch(b"AAAAAAAAAAAAAAAA", &bps_full).unwrap_err().to_string().contains("pas fait pour cette ROM"));
        assert!(apply_patch(ROM, b"n importe quoi").unwrap_err().to_string().contains("non pris en charge"));
        let mut broken = ups.clone();
        broken[8] ^= 1;
        assert!(apply_patch(ROM, &broken).unwrap_err().to_string().contains("abîmé"));
    }

    // Port de test/mods.js : gestion par jeu (ROM d'origine intacte) et mods en dossier
    #[test]
    fn gestion_par_jeu() {
        let tmp = tempfile::tempdir().unwrap();
        let _env = util::testenv::isolate(&tmp.path().join("home"));
        let t = tmp.path();
        let store = Store::memory(serde_json::json!({}));
        let mods = Mods::new(store, t.join("mods"));
        let game = util::lossy(&t.join("Jeu (Europe).gba"));
        fs::write(&game, ROM).unwrap();
        let ips_file = t.join("Super Hack v1.ips");
        fs::write(&ips_file, ips()).unwrap();

        assert_eq!(mods.resolve(&game).unwrap(), game, "sans mod : la ROM telle quelle");
        assert!(mods.add(&game, &game).unwrap_err().to_string().contains("n'est pas un patch"));

        let list = mods.add(&game, &util::lossy(&ips_file)).unwrap();
        let sum: Vec<(String, String, bool)> = list.iter().map(|m| (m.name.clone(), m.kind.clone(), m.enabled)).collect();
        assert_eq!(sum, [("Super Hack v1".to_string(), "ips".to_string(), true)]);
        fs::remove_file(&ips_file).unwrap(); // le patch a été copié : le fichier d'origine peut disparaître

        let modded = mods.resolve(&game).unwrap();
        assert_ne!(modded, game);
        assert_eq!(util::base_name(Path::new(&modded)), "Jeu (Europe).gba", "même nom que la ROM : les sauvegardes suivent");
        assert_eq!(fs::read(&modded).unwrap(), TARGET);
        assert_eq!(fs::read(&game).unwrap(), ROM, "la ROM d'origine est intacte");
        assert_eq!(mods.resolve(&game).unwrap(), modded, "copie réutilisée tant que rien ne change");

        let list = mods.set_enabled(&game, &list[0].id, false);
        assert_eq!(mods.resolve(&game).unwrap(), game);
        let list = mods.set_enabled(&game, &list[0].id, true);
        assert_eq!(mods.resolve(&game).unwrap(), modded);

        // ROM compressée : refus clair
        let zip = util::lossy(&t.join("Autre.zip"));
        fs::write(&zip, "zip").unwrap();
        fs::write(t.join("p.ips"), ips()).unwrap();
        mods.add(&zip, &util::lossy(&t.join("p.ips"))).unwrap();
        assert!(mods.resolve(&zip).unwrap_err().to_string().contains("compressée"));

        // Suppression : plus de mod, et le patch copié disparaît
        let copied = util::ls(&t.join("mods").join("patches")).len();
        let list = mods.remove(&game, &list[0].id);
        assert!(list.is_empty());
        assert_eq!(util::ls(&t.join("mods").join("patches")).len(), copied - 1);
        assert_eq!(mods.resolve(&game).unwrap(), game);

        // Mod en dossier : ajouté (désactivé), installé, puis retiré avec ses fichiers
        let mod_src = t.join("Mod Texture");
        for (rel, c) in [("Pack v2/romfs/img/a.bin", "A"), ("Pack v2/exefs/code.ips", "B")] {
            let f = util::join_rel(&mod_src, rel);
            fs::create_dir_all(f.parent().unwrap()).unwrap();
            fs::write(f, c).unwrap();
        }
        let mut ncsd = vec![0u8; 0x200];
        ncsd[0x100..0x104].copy_from_slice(b"NCSD");
        ncsd[0x108..0x110].copy_from_slice(&0x0004_0000_0012_3400u64.to_le_bytes());
        let g3 = util::lossy(&t.join("Zelda 3D.3ds"));
        fs::write(&g3, ncsd).unwrap();
        let aza = t.join("azahar");
        fs::create_dir_all(aza.join("user")).unwrap();
        fs::write(aza.join("azahar.exe"), "x").unwrap();
        let no_extract = |_: &Path, _: &Path| -> Result<()> { bail!("pas d'archive ici") };
        assert_eq!(mods.add_folder(&g3, &util::lossy(&mod_src), &no_extract).unwrap(), "folder");
        let l = mods.list(&g3);
        assert_eq!((l[0].name.as_str(), l[0].kind.as_str(), l[0].enabled), ("Mod Texture", "folder", false));
        let m = mods.get(&g3, &l[0].id).unwrap();
        let emu = Emulator { name: "Azahar / Citra".into(), exe: util::lossy(&aza.join("azahar.exe")), ..Default::default() };
        let inst = modfolders::install(&emu, &g3, &m.name, &m.file).unwrap();
        let l = mods.set_installed(&g3, &m.id, Some(inst));
        assert_eq!((l[0].enabled, l[0].emulator.as_deref()), (true, Some("Azahar / Citra")));
        assert_eq!(mods.resolve(&g3).unwrap(), g3, "un mod en dossier ne touche pas à la ROM");
        modfolders::uninstall(mods.get(&g3, &m.id).unwrap().installed.as_ref());
        mods.remove(&g3, &m.id);
        assert!(mods.list(&g3).is_empty());
        assert!(!Path::new(&m.file).exists());
        let vide = t.join("Vide");
        fs::create_dir_all(&vide).unwrap();
        fs::write(vide.join("notes.txt"), "x").unwrap();
        assert!(mods.add_folder(&g3, &util::lossy(&vide), &no_extract).unwrap_err().to_string().contains("ne ressemble pas à un mod"));

        // Archive qui ne contient qu'un patch : ajouté comme patch
        let fake_zip = t.join("Hack.zip");
        fs::write(&fake_zip, "zip").unwrap();
        let extract = |_: &Path, to: &Path| -> Result<()> {
            fs::create_dir_all(to.join("sous"))?;
            fs::write(to.join("sous").join("hack.ips"), ips())?;
            Ok(())
        };
        assert_eq!(mods.add_folder(&game, &util::lossy(&fake_zip), &extract).unwrap(), "patch");
        assert_eq!(mods.list(&game).iter().map(|m| m.kind.as_str()).collect::<Vec<_>>(), ["ips"]);
        assert!(util::ls(&t.join("mods").join("folders")).is_empty(), "dossier temporaire retiré");
    }
}
