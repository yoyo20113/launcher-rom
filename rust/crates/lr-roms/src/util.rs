//! Petites fonctions partagées par les modules de la crate, qui reproduisent ce que le JS obtenait de Node :
//! `path.join` / `path.normalize` (les chemins des jeux servent de clés dans config.json : ils doivent être
//! écrits exactement comme la version JS les écrivait), `encodeURIComponent`, `pathToFileURL`,
//! `localeCompare(…, 'fr', { sensitivity: 'base' })`, `Date.now()`.

use std::cmp::Ordering;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

/// Horloge (ms depuis 1970) : remplaçable dans les tests.
pub type Clock = Arc<dyn Fn() -> i64 + Send + Sync>;

pub fn now_ms() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

pub fn system_clock() -> Clock {
    Arc::new(now_ms)
}

pub const DAY: i64 = 24 * 3600 * 1000;

/// Date de modification d'un fichier en ms (arrondie comme `Math.round(stat.mtimeMs)`).
pub fn mtime_ms(meta: &std::fs::Metadata) -> Option<i64> {
    let t = meta.modified().ok()?;
    let d = t.duration_since(UNIX_EPOCH).ok()?;
    Some((d.as_nanos() as f64 / 1e6).round() as i64)
}

fn is_sep(c: char) -> bool {
    if cfg!(windows) {
        c == '\\' || c == '/'
    } else {
        c == '/'
    }
}

const SEP: &str = if cfg!(windows) { "\\" } else { "/" };

/// `path.normalize` de Node (win32 sous Windows) : séparateurs unifiés, `.` et `..` résolus, doublons retirés.
pub fn normalize(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let chars: Vec<char> = p.chars().collect();
    let mut prefix = String::new();
    let mut rest_start = 0;
    let mut absolute = false;
    if cfg!(windows) {
        if chars.len() >= 2 && is_sep(chars[0]) && is_sep(chars[1]) {
            // UNC : \\serveur\partage
            let body: String = chars[2..].iter().collect();
            let parts: Vec<&str> = body.split(is_sep).collect();
            if parts.len() >= 2 && !parts[0].is_empty() && !parts[1].is_empty() {
                prefix = format!("\\\\{}\\{}", parts[0], parts[1]);
                rest_start = 2 + parts[0].chars().count() + 1 + parts[1].chars().count();
                absolute = true;
            }
        } else if chars.len() >= 2 && chars[1] == ':' && chars[0].is_ascii_alphabetic() {
            prefix = chars[..2].iter().collect();
            rest_start = 2;
        }
    }
    let rest: String = chars[rest_start..].iter().collect();
    if rest.starts_with(is_sep) {
        absolute = true;
    }
    let trailing = rest.len() > 1 && rest.ends_with(is_sep);
    let mut out: Vec<&str> = Vec::new();
    for seg in rest.split(is_sep) {
        match seg {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if !absolute {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let mut s = prefix;
    if absolute {
        s.push_str(SEP);
    }
    s.push_str(&out.join(SEP));
    if s.is_empty() {
        return ".".into();
    }
    if trailing && !out.is_empty() {
        s.push_str(SEP);
    }
    s
}

/// `path.join(a, b)` de Node.
pub fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        return normalize(b);
    }
    if b.is_empty() {
        return normalize(a);
    }
    normalize(&format!("{a}{SEP}{b}"))
}

/// `path.extname` : extension avec le point (« .sfc »), vide pour « .bashrc » ou « fichier ».
pub fn extname(name: &str) -> &str {
    let base = basename(name);
    match base.rfind('.') {
        Some(i) if i > 0 => &base[i..],
        _ => "",
    }
}

/// `path.basename` (dernier segment).
pub fn basename(p: &str) -> &str {
    let t = p.trim_end_matches(is_sep);
    match t.rfind(is_sep) {
        Some(i) => &t[i + 1..],
        None => t,
    }
}

/// Nom sans extension (`path.basename(f, path.extname(f))`).
pub fn stem(p: &str) -> &str {
    let b = basename(p);
    &b[..b.len() - extname(b).len()]
}

/// `path.dirname`.
pub fn dirname(p: &str) -> String {
    let t = p.trim_end_matches(is_sep);
    match t.rfind(is_sep) {
        Some(0) => SEP.to_string(),
        Some(i) => {
            let d = &t[..i];
            if cfg!(windows) && d.len() == 2 && d.ends_with(':') {
                format!("{d}{SEP}")
            } else {
                d.to_string()
            }
        }
        None => ".".into(),
    }
}

/// Chemin en texte (comme les chaînes de Node).
pub fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `encodeURIComponent`.
pub fn encode_uri_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `decodeURIComponent` ; None si la séquence est invalide (le JS lèverait une erreur).
pub fn decode_uri_component(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = b.get(i + 1..i + 3)?;
            let v = u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()?;
            out.push(v);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// `url.pathToFileURL(chemin).href` (Windows : file:///C:/dossier/a%20b.png).
pub fn path_to_file_url(p: &str) -> String {
    let abs = if Path::new(p).is_absolute() {
        p.to_string()
    } else {
        std::env::current_dir().map(|d| join(&path_str(&d), p)).unwrap_or_else(|_| p.to_string())
    };
    let mut s = abs.replace('\\', "/");
    let mut host = String::new();
    if let Some(unc) = s.strip_prefix("//") {
        let (h, rest) = unc.split_once('/').unwrap_or((unc, ""));
        host = h.to_string();
        s = format!("/{rest}");
    } else if !s.starts_with('/') {
        s = format!("/{s}");
    }
    let mut out = format!("file://{host}");
    for b in s.bytes() {
        let keep = b.is_ascii_alphanumeric() || b"/-_.~!$&'()*+,;=:@[]|^".contains(&b);
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Inverse de `path_to_file_url` (pour lire une jaquette `file:///…`) ; None si ce n'est pas une adresse file:.
pub fn file_url_to_path(u: &str) -> Option<String> {
    let rest = u.strip_prefix("file://")?;
    let (host, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    let path = decode_uri_component(path)?;
    if cfg!(windows) {
        if !host.is_empty() {
            return Some(format!("\\\\{host}{}", path.replace('/', "\\")));
        }
        let p = path.strip_prefix('/').unwrap_or(&path);
        Some(p.replace('/', "\\"))
    } else {
        Some(path)
    }
}

/// Texte latin1 d'octets (`buf.toString('latin1')`).
pub fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}

/// Longueur d'une chaîne comme en JS (unités UTF-16).
pub fn js_len(s: &str) -> usize {
    s.encode_utf16().count()
}

fn collate_key(s: &str) -> Vec<(u8, char)> {
    lr_base::titlematch::deaccent(s)
        .to_lowercase()
        .chars()
        .map(|c| {
            let class = if c.is_alphabetic() {
                2
            } else if c.is_numeric() {
                1
            } else {
                0
            };
            (class, c)
        })
        .collect()
}

/// Approximation de `a.localeCompare(b, 'fr', { sensitivity: 'base' })` : sans casse ni accents,
/// ponctuation avant chiffres avant lettres. Égalité = ordre d'origine gardé (tri stable).
pub fn locale_cmp(a: &str, b: &str) -> Ordering {
    collate_key(a).cmp(&collate_key(b))
}

/// Date ISO 8601 (UTC) comme `new Date().toISOString()`.
pub fn iso_now() -> String {
    let ms = now_ms();
    let secs = ms.div_euclid(1000);
    let days = secs.div_euclid(86400);
    let sod = secs.rem_euclid(86400);
    // Jours depuis 1970 -> date civile (algorithme de H. Hinnant)
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        sod / 3600,
        (sod % 3600) / 60,
        sod % 60,
        ms.rem_euclid(1000)
    )
}

/// Écrit un fichier via un `.part` puis renomme (jamais de fichier à moitié écrit).
pub fn write_atomic(file: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    let mut tmp = file.as_os_str().to_owned();
    tmp.push(".part");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, file)
}

/// Lit un JSON ; None si absent ou illisible.
pub fn read_json<T: serde::de::DeserializeOwned>(file: &Path) -> Option<T> {
    let text = std::fs::read_to_string(file).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_paths() {
        if cfg!(windows) {
            assert_eq!(join("C:/ROMs/", "x.sfc"), "C:\\ROMs\\x.sfc");
            assert_eq!(join("C:\\ROMs\\a", "..\\b"), "C:\\ROMs\\b");
            assert_eq!(join("\\\\nas\\jeux", "snes"), "\\\\nas\\jeux\\snes");
            assert_eq!(dirname("C:\\a.sfc"), "C:\\");
            assert_eq!(path_to_file_url("C:\\Mes jeux\\é#.png"), "file:///C:/Mes%20jeux/%C3%A9%23.png");
            assert_eq!(file_url_to_path("file:///C:/Mes%20jeux/%C3%A9%23.png").unwrap(), "C:\\Mes jeux\\é#.png");
        }
        assert_eq!(extname("a.b.SFC"), ".SFC");
        assert_eq!(extname(".bashrc"), "");
        assert_eq!(stem("Jeu (USA).zip"), "Jeu (USA)");
        assert_eq!(encode_uri_component("a b/(c)'é"), "a%20b%2F(c)'%C3%A9");
        assert_eq!(decode_uri_component("a%20b%C3%A9").unwrap(), "a bé");
        assert!(decode_uri_component("%E0%A4%A").is_none());
        assert_eq!(locale_cmp("émile", "Emile"), Ordering::Equal);
        assert_eq!(locale_cmp("Zelda", "alex"), Ordering::Greater);
        assert_eq!(iso_now().len(), 24);
    }
}
