//! Shop : lit la liste des ROMs d'un serveur (page d'index HTTP ou JSON) et les télécharge dans un dossier de ROMs
//! (port de lib/romshop.js). Formats de serveur reconnus :
//!  - listing HTML de dossiers (nginx autoindex, Apache, Caddy browse, `python -m http.server`, IIS...) :
//!    on suit les liens vers les sous-dossiers (sans jamais sortir du dossier de départ)
//!  - JSON : nginx `autoindex_format json` ([{ name, type, size }]), ou une liste
//!    [{ name|file, url|href|path, size?, system? }] / ["chemin/vers/rom.sfc", ...] / { roms|files|games: [...] }

use crate::http::SharedHttp;
use crate::scanner::{accepts, clean_name, system_from_path, unique_ext, RomFolder};
use crate::util::{decode_uri_component, encode_uri_component, join, locale_cmp, stem};
use anyhow::{anyhow, bail, Result};
use base64::Engine;
use lr_base::systems::{by_id, SYSTEMS};
use lr_base::{OnProgress, Progress};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Instant;
use url::Url;

const MAX_DEPTH: usize = 5;
const MAX_PAGES: usize = 400;
// Pistes d'un jeu sur CD : téléchargées avec leur .cue / .gdi, pas affichées seules
const TRACK_EXT: &[&str] = &[".bin", ".img", ".raw", ".wav"];
const INDEX_EXT: &[&str] = &[".cue", ".gdi"];

fn all_ext(ext: &str) -> bool {
    SYSTEMS.iter().any(|s| s.ext.contains(&ext) || s.shared.contains(&ext))
}

/// posix.extname (les chemins du serveur utilisent « / »).
fn ext_of(name: &str) -> String {
    let base = name.rsplit('/').next().unwrap_or(name);
    match base.rfind('.') {
        Some(i) if i > 0 => base[i..].to_lowercase(),
        _ => String::new(),
    }
}
fn posix_basename(p: &str) -> &str {
    p.trim_end_matches('/').rsplit('/').next().unwrap_or(p)
}
fn posix_dirname(p: &str) -> String {
    match p.trim_end_matches('/').rfind('/') {
        Some(0) => "/".into(),
        Some(i) => p[..i].to_string(),
        None => ".".into(),
    }
}

static SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z][a-z0-9+.-]*://").unwrap());

/// http(s)://user:mdp@hote/... -> adresse sans identifiants + en-têtes (User-Agent, Authorization).
pub fn parse_server_url(raw: &str) -> Result<(Url, Vec<(String, String)>)> {
    let mut text = raw.trim().to_string();
    if text.is_empty() {
        bail!("Colle le lien de ton serveur.");
    }
    if !SCHEME.is_match(&text) {
        text = format!("http://{text}");
    }
    let mut u = Url::parse(&text).map_err(|_| anyhow!("Ce lien n'est pas une adresse valide."))?;
    if u.scheme() != "http" && u.scheme() != "https" {
        bail!("Seuls les liens http:// et https:// sont acceptés.");
    }
    let mut headers = vec![("User-Agent".to_string(), "launcher-rom".to_string())];
    if !u.username().is_empty() || u.password().is_some() {
        let dec = |s: &str| decode_uri_component(s).unwrap_or_else(|| s.to_string());
        let cred = format!("{}:{}", dec(u.username()), dec(u.password().unwrap_or("")));
        headers.push(("Authorization".into(), format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(cred))));
        let _ = u.set_username("");
        let _ = u.set_password(None);
    }
    Ok((u, headers))
}

fn decode(s: &str) -> String {
    decode_uri_component(s).unwrap_or_else(|| s.to_string())
}

static ENT_DEC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&#(\d+);").unwrap());
static ENT_HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)&#x([0-9a-f]+);").unwrap());
static ENT_APOS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&#0*39;|&apos;").unwrap());

fn html_decode(s: &str) -> String {
    let s = s.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"");
    let s = ENT_APOS.replace_all(&s, "'");
    let s = ENT_DEC.replace_all(&s, |c: &regex::Captures| c[1].parse::<u32>().ok().and_then(char::from_u32).map(String::from).unwrap_or_default());
    ENT_HEX
        .replace_all(&s, |c: &regex::Captures| u32::from_str_radix(&c[1], 16).ok().and_then(char::from_u32).map(String::from).unwrap_or_default())
        .into_owned()
}

/// Un lien trouvé dans une page d'index.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Link {
    pub href: String,
    pub dir: bool,
    pub size: Option<f64>,
    pub system: Option<String>,
}

static A_HREF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)<a\b[^>]*?\bhref\s*=\s*("([^"]*)"|'([^']*)'|([^\s>]+))[^>]*>"#).unwrap());
static PSEUDO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(mailto|javascript):").unwrap());
static ABS_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z]+://").unwrap());

/// Liens d'une page d'index HTML.
pub fn links_from_html(html: &str) -> Vec<Link> {
    A_HREF
        .captures_iter(html)
        .filter_map(|m| {
            let raw = m.get(2).or(m.get(3)).or(m.get(4)).map(|x| x.as_str()).unwrap_or("");
            let href = html_decode(raw);
            (!href.is_empty() && !href.starts_with('?') && !href.starts_with('#') && !PSEUDO.is_match(&href)).then_some(Link { href, ..Default::default() })
        })
        .collect()
}

fn enc_path(s: &str) -> String {
    s.split('/').map(encode_uri_component).collect::<Vec<_>>().join("/")
}

/// Réponse JSON -> liens.
pub fn links_from_json(data: &Value) -> Vec<Link> {
    let list = if data.is_array() {
        Some(data)
    } else {
        ["roms", "files", "games", "items"].iter().find_map(|k| data.get(*k).filter(|v| !v.is_null() && v.as_bool() != Some(false)))
    };
    let Some(list) = list.and_then(Value::as_array) else { return vec![] };
    let mut out = vec![];
    for it in list {
        if let Some(s) = it.as_str() {
            out.push(Link { href: enc_path(s), ..Default::default() });
            continue;
        }
        let Some(o) = it.as_object() else { continue };
        let t = o.get("type").and_then(Value::as_str);
        let dir = t == Some("directory") || t == Some("dir") || o.get("is_dir") == Some(&Value::Bool(true)) || o.get("isDir") == Some(&Value::Bool(true));
        let r = ["url", "href", "path", "name", "file"].iter().find_map(|k| o.get(*k).and_then(Value::as_str).filter(|s| !s.is_empty()));
        let Some(r) = r else { continue };
        let href = if ABS_URL.is_match(r) || r.starts_with('/') { r.to_string() } else { enc_path(r) };
        // Number.isFinite(+size) && size !== ''
        let size = match o.get("size") {
            Some(Value::Number(n)) => n.as_f64(),
            Some(Value::String(s)) if !s.is_empty() => {
                let t = s.trim();
                if t.is_empty() {
                    Some(0.0)
                } else {
                    t.parse::<f64>().ok().filter(|x| x.is_finite())
                }
            }
            Some(Value::Null) => Some(0.0),
            Some(Value::Bool(b)) => Some(*b as u8 as f64),
            _ => None,
        };
        out.push(Link {
            href: if dir && !href.ends_with('/') { format!("{href}/") } else { href },
            dir,
            size,
            system: o.get("system").and_then(Value::as_str).map(str::to_lowercase),
        });
    }
    out
}

fn guess_system<S: AsRef<str>>(segments: &[S], ext: &str, hint: Option<&str>) -> Option<String> {
    if let Some(h) = hint.filter(|h| by_id(h).is_some()) {
        return Some(h.to_string());
    }
    let unique = unique_ext(ext);
    if let Some(u) = unique.filter(|u| u.len() == 1) {
        return Some(u[0].to_string());
    }
    if let Some(p) = system_from_path(segments).filter(|p| accepts(p, ext)) {
        return Some(p.to_string());
    }
    unique.and_then(|u| u.first()).map(|s| s.to_string())
}

/// Un fichier d'une ROM (le jeu, ou une piste de CD).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RomPart {
    pub url: String,
    pub file: String,
}

/// Une ROM du serveur.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopRom {
    pub id: String,
    pub url: String,
    pub file: String,
    pub name: String,
    pub system: Option<String>,
    pub dir: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub size: Option<f64>,
    pub parts: Vec<RomPart>,
}

/// Résultat de `list_server` (`shop:list` y ajoute ok: true).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ShopList {
    pub roms: Vec<ShopRom>,
    pub pages: usize,
    pub truncated: bool,
}

#[derive(Debug, Clone)]
struct ServerFile {
    url: String,
    rel: String,
    size: Option<f64>,
    system: Option<String>,
}

static FILE_EXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.[a-z0-9]{2,5}$").unwrap());
static PAGE_EXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(json|html?|php)$").unwrap());
static JSON_START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*[\[{]").unwrap());

fn origin(u: &Url) -> String {
    u.origin().ascii_serialization()
}

/// Parcourt le serveur et renvoie les ROMs trouvées (bloquant).
pub fn list_server(raw_url: &str, http: &SharedHttp) -> Result<ShopList> {
    let (start, headers) = parse_server_url(raw_url)?;
    let hdrs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    // Dossier de départ : on ne remonte jamais au-dessus
    let is_file_page = !start.path().ends_with('/') && FILE_EXT.is_match(start.path()) && !PAGE_EXT.is_match(start.path());
    if is_file_page {
        bail!("Ce lien pointe vers un fichier : colle le lien du dossier qui contient les ROMs.");
    }
    let mut base = start.clone();
    base.set_query(None);
    base.set_fragment(None);
    // http://h/roms (sans « / ») est un dossier ; http://h/roms/index.json est une page dans le dossier roms/
    let bp = base.path().to_string();
    let base_path = if bp.ends_with('/') {
        bp
    } else if FILE_EXT.is_match(&bp) {
        bp[..bp.rfind('/').map(|i| i + 1).unwrap_or(0)].to_string()
    } else {
        format!("{bp}/")
    };
    let base_origin = origin(&base);

    let mut files: Vec<ServerFile> = vec![];
    let mut visited = HashSet::new();
    let mut pages = 0;
    let mut truncated = false;
    let mut queue = VecDeque::from([(start, 0usize)]);

    while let Some((url, depth)) = queue.pop_front() {
        let key = format!("{}{}", origin(&url), url.path());
        if !visited.insert(key) {
            continue;
        }
        if pages >= MAX_PAGES {
            truncated = true;
            break;
        }
        pages += 1;
        let res = match http.get(url.as_str(), &hdrs) {
            Ok(r) => r,
            Err(e) => {
                if pages == 1 {
                    bail!("Serveur injoignable ({e}).");
                }
                continue;
            }
        };
        if !res.ok() {
            if pages == 1 {
                if res.status == 401 || res.status == 403 {
                    bail!(
                        "Accès refusé par le serveur (HTTP {}). S'il demande un mot de passe : http://utilisateur:motdepasse@adresse/",
                        res.status
                    );
                }
                bail!("Le serveur répond HTTP {}.", res.status);
            }
            continue;
        }
        let page_url = Url::parse(&res.url).unwrap_or_else(|_| url.clone());
        let ctype = res.header("content-type").unwrap_or("").to_lowercase();
        let Ok(body) = res.text() else { continue };
        let links = if ctype.contains("json") || JSON_START.is_match(&body) {
            serde_json::from_str::<Value>(&body).map(|v| links_from_json(&v)).unwrap_or_else(|_| links_from_html(&body))
        } else {
            links_from_html(&body)
        };
        // Un lien relatif d'un dossier sans « / » final (http://h/roms) se résout depuis le parent : on corrige
        let mut dir_url = page_url.clone();
        if !dir_url.path().ends_with('/') && !FILE_EXT.is_match(dir_url.path()) {
            let p = format!("{}/", dir_url.path());
            dir_url.set_path(&p);
        }
        for link in links {
            let Ok(mut target) = dir_url.join(&link.href) else { continue };
            if origin(&target) != base_origin || !target.path().starts_with(&base_path) {
                continue; // lien parent / hors du dossier
            }
            target.set_fragment(None);
            let rel = decode(&target.path()[base_path.len()..]);
            if rel.is_empty() {
                continue;
            }
            if link.dir || target.path().ends_with('/') {
                target.set_query(None);
                if depth < MAX_DEPTH {
                    queue.push_back((target, depth + 1));
                } else {
                    truncated = true;
                }
                continue;
            }
            let ext = ext_of(&rel);
            if !all_ext(&ext) && !TRACK_EXT.contains(&ext.as_str()) && !INDEX_EXT.contains(&ext.as_str()) {
                continue;
            }
            files.push(ServerFile { url: target.to_string(), rel, size: link.size, system: link.system });
        }
    }
    Ok(ShopList { roms: group_roms(files), pages, truncated })
}

/// Rassemble les .cue/.gdi avec leurs pistes, retire les doublons, devine la console.
fn group_roms(files: Vec<ServerFile>) -> Vec<ShopRom> {
    let mut seen = HashSet::new();
    let uniq: Vec<ServerFile> = files.into_iter().filter(|f| seen.insert(f.url.clone())).collect();
    let mut order: Vec<String> = vec![];
    let mut by_dir: std::collections::HashMap<String, Vec<usize>> = Default::default();
    for (i, f) in uniq.iter().enumerate() {
        let d = posix_dirname(&f.rel);
        by_dir
            .entry(d.clone())
            .or_insert_with(|| {
                order.push(d.clone());
                vec![]
            })
            .push(i);
    }
    let mut roms = vec![];
    for dir in order {
        let list = &by_dir[&dir];
        let segments: Vec<&str> = if dir == "." { vec![] } else { dir.split('/').collect() };
        let indexes: Vec<usize> = list.iter().copied().filter(|&i| INDEX_EXT.contains(&ext_of(&uniq[i].rel).as_str())).collect();
        let mut used = HashSet::new();
        for &idx in &indexes {
            let ext = ext_of(&uniq[idx].rel);
            let name = posix_basename(&uniq[idx].rel);
            let st = name[..name.len() - ext.len()].to_lowercase();
            let tracks: Vec<usize> = list
                .iter()
                .copied()
                .filter(|&f| {
                    f != idx
                        && TRACK_EXT.contains(&ext_of(&uniq[f].rel).as_str())
                        && (ext == ".gdi" || indexes.len() == 1 || posix_basename(&uniq[f].rel).to_lowercase().starts_with(&st))
                })
                .collect();
            used.extend(tracks.iter().copied());
            used.insert(idx);
            let mut parts = vec![idx];
            parts.extend(tracks);
            roms.push(make_rom(&uniq, idx, &segments, &parts));
        }
        for &f in list {
            if used.contains(&f) || !all_ext(&ext_of(&uniq[f].rel)) {
                continue; // piste seule (.wav, .raw...) sans index
            }
            roms.push(make_rom(&uniq, f, &segments, &[f]));
        }
    }
    roms.sort_by(|a, b| locale_cmp(&a.name, &b.name));
    roms
}

fn make_rom(files: &[ServerFile], main: usize, segments: &[&str], parts: &[usize]) -> ShopRom {
    let m = &files[main];
    let file = posix_basename(&m.rel).to_string();
    let ext = ext_of(&file);
    let sizes: Vec<Option<f64>> = parts.iter().map(|&p| files[p].size).collect();
    ShopRom {
        id: m.url.clone(),
        url: m.url.clone(),
        name: clean_name(&file[..file.len() - ext.len()]),
        system: guess_system(segments, &ext, m.system.as_deref()),
        dir: segments.join("/"),
        size: sizes.iter().all(Option::is_some).then(|| sizes.iter().flatten().sum()),
        parts: parts.iter().map(|&p| RomPart { url: files[p].url.clone(), file: posix_basename(&files[p].rel).to_string() }).collect(),
        file,
    }
}

static BAD_CHARS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).unwrap());
static TRAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[. ]+$").unwrap());
static RESERVED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(con|prn|aux|nul|com\d|lpt\d)(\.|$)").unwrap());

/// Nom de fichier sûr pour Windows (le nom vient du serveur).
pub fn safe_file_name(name: &str) -> String {
    let c = BAD_CHARS.replace_all(name, "_");
    let c = TRAIL.replace(&c, "");
    let c = c.trim();
    if c.is_empty() || RESERVED.is_match(c) {
        return format!("_{}", if c.is_empty() { "rom" } else { c });
    }
    c.to_string()
}

/// Résultat d'un téléchargement : chemin du fichier principal ; skipped = déjà là.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Downloaded {
    pub path: String,
    pub skipped: bool,
}

fn progress(id: &str, done: u64, total: u64, pct: Option<u64>) -> Progress {
    Progress { id: id.into(), stage: "download".into(), ratio: pct.map(|p| p as f64 / 100.0), message: format!("{done}/{total}") }
}

/// Télécharge une ROM (et ses pistes) dans `dest_dir` (bloquant). Écrit dans des .part puis renomme : un
/// téléchargement coupé ne laisse jamais un jeu à moitié dans la bibliothèque.
/// Progression : `Progress { id: rom.id, stage: "download", ratio: pct/100, message: "octets reçus/total" }`.
pub fn download_rom(rom: &ShopRom, dest_dir: &str, server_url: Option<&str>, on_progress: OnProgress, http: &SharedHttp) -> Result<Downloaded> {
    let (base, headers) = parse_server_url(server_url.filter(|s| !s.trim().is_empty()).unwrap_or(&rom.url))?;
    let hdrs: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    // Plusieurs fichiers (CD) : rangés ensemble dans un sous-dossier au nom du jeu
    let dir = if rom.parts.len() > 1 { join(dest_dir, &safe_file_name(stem(&rom.file))) } else { dest_dir.to_string() };
    let main_path = join(&dir, &safe_file_name(&rom.file));
    if Path::new(&main_path).exists() {
        return Ok(Downloaded { path: main_path, skipped: true });
    }
    std::fs::create_dir_all(&dir)?;

    let known = rom.size.unwrap_or(0.0).max(0.0) as u64;
    let mut total = known;
    let mut done = 0u64;
    let mut written: Vec<PathBuf> = vec![];
    let res = (|| -> Result<()> {
        for part in &rom.parts {
            let u = Url::parse(&part.url).map_err(|_| anyhow!("Lien de téléchargement hors du serveur."))?;
            if origin(&u) != origin(&base) {
                bail!("Lien de téléchargement hors du serveur.");
            }
            let target = PathBuf::from(join(&dir, &safe_file_name(&part.file)));
            if target.exists() {
                continue;
            }
            let mut r = http.get(u.as_str(), &hdrs)?;
            if !r.ok() {
                bail!("{} : HTTP {}", part.file, r.status);
            }
            let len: u64 = r.header("content-length").and_then(|v| v.trim().parse().ok()).unwrap_or(0);
            if known == 0 {
                total += len;
            }
            let mut tmp = target.clone().into_os_string();
            tmp.push(".part");
            let tmp = PathBuf::from(tmp);
            written.push(tmp.clone());
            let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
            let mut buf = vec![0u8; 256 * 1024];
            let mut last = Instant::now() - std::time::Duration::from_secs(1);
            loop {
                let n = r.body.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                out.write_all(&buf[..n])?;
                done += n as u64;
                if last.elapsed().as_millis() > 200 {
                    last = Instant::now();
                    let pct = (total > 0).then(|| ((done as f64 / total as f64) * 100.0).round().min(100.0) as u64);
                    on_progress(progress(&rom.id, done, total, pct));
                }
            }
            out.flush()?;
            drop(out);
            std::fs::rename(&tmp, &target)?;
            written.pop();
            written.push(target);
        }
        Ok(())
    })();
    if let Err(e) = res {
        for f in &written {
            let _ = std::fs::remove_file(f);
        }
        if rom.parts.len() > 1 {
            let _ = std::fs::remove_dir(&dir); // pas vide ou déjà parti : on le laisse
        }
        return Err(e);
    }
    on_progress(progress(&rom.id, done, if total > 0 { total } else { done }, Some(100)));
    Ok(Downloaded { path: main_path, skipped: false })
}

/// Dossier où ranger une ROM : un dossier de ROMs réglé sur cette console, sinon <premier dossier « auto »>/<console>.
/// None s'il n'y a aucun dossier de ROMs utilisable.
pub fn destination_for(rom_folders: &[RomFolder], system: Option<&str>) -> Option<String> {
    if let Some(f) = rom_folders.iter().find(|f| f.system.as_deref() == system) {
        return Some(f.path.clone());
    }
    let auto = rom_folders.iter().find(|f| f.forced_system().is_none())?;
    Some(match system.filter(|s| !s.is_empty()) {
        Some(s) => join(&auto.path, s),
        None => auto.path.clone(),
    })
}
