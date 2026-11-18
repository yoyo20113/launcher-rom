//! « Contenu pour ce jeu » dans sa page : manuel numérisé et codes de triche (port de lib/gamecontent.js).
//!
//!  - Manuel : d'abord un PDF choisi par l'utilisateur, ou posé à côté de la ROM (« Jeu.pdf », ou dans un
//!    sous-dossier « manuels » / « manuals ») ; sinon le manuel numérisé de la collection « manuals »
//!    d'archive.org (recherche par titre, gardée 30 jours). Le PDF est téléchargé au premier clic puis gardé.
//!  - Triches : base libretro-database (celle de RetroArch), un fichier .cht par jeu, nommé comme No-Intro.
//!    La liste des fichiers d'une console est gardée 7 jours ; un fichier lu est gardé 30 jours.
//!  - DS / GBA : le code du jeu dans l'en-tête de la ROM (IRBF = Pokémon Version Noire, France) donne le nom
//!    No-Intro exact, et celui de la version anglaise pour chercher le manuel (liste gardée 30 jours).

use crate::http::{host_of, SharedHttp};
use crate::util::{basename, dirname, encode_uri_component, join, mtime_ms, path_to_file_url, read_json, stem, system_clock, write_atomic, Clock, DAY};
use anyhow::{bail, Result};
use lr_base::titlematch::{candidate_keys, deaccent, title_key};
use lr_base::{Game, Store};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const UA: (&str, &str) = ("User-Agent", "launcher-rom");
const CHT_REPO: &str = "https://api.github.com/repos/libretro/libretro-database";
const CHT_RAW: &str = "https://raw.githubusercontent.com/libretro/libretro-database/master/cht";
const IA: &str = "https://archive.org";
const DAT_RAW: &str = "https://raw.githubusercontent.com/libretro/libretro-database/master/metadat/no-intro";

fn serial_at(system: &str) -> Option<u64> {
    match system {
        "nds" => Some(0x0c),
        "gba" => Some(0xac),
        _ => None,
    }
}
fn dat_system(system: &str) -> Option<&'static str> {
    match system {
        "nds" => Some("Nintendo - Nintendo DS"),
        "gba" => Some("Nintendo - Game Boy Advance"),
        _ => None,
    }
}

/// id de console du launcher -> dossier de cht/ dans libretro-database (absent = pas de triches).
pub fn cht_system(system: &str) -> Option<&'static str> {
    Some(match system {
        "nes" => "Nintendo - Nintendo Entertainment System",
        "snes" => "Nintendo - Super Nintendo Entertainment System",
        "n64" => "Nintendo - Nintendo 64",
        "gb" => "Nintendo - Game Boy",
        "gbc" => "Nintendo - Game Boy Color",
        "gba" => "Nintendo - Game Boy Advance",
        "nds" => "Nintendo - Nintendo DS",
        "ps1" => "Sony - PlayStation",
        "psp" => "Sony - PlayStation Portable",
        "megadrive" => "Sega - Mega Drive - Genesis",
        "mastersystem" => "Sega - Master System - Mark III",
        "gamegear" => "Sega - Game Gear",
        "dreamcast" => "Sega - Dreamcast",
        "arcade" => "FBNeo - Arcade Games",
        _ => return None,
    })
}

/// Mots qui désignent une console dans le titre / l'identifiant / les collections d'un manuel d'archive.org.
/// (Les « (?!…) » du JS sont vérifiés à la main : la crate regex n'a pas d'assertions avant.)
struct Hint {
    system: &'static str,
    re: Regex,
    not_after: Option<Regex>,
    plain: Option<Regex>,
}
impl Hint {
    fn test(&self, hay: &str) -> bool {
        if let Some(p) = &self.plain {
            if p.is_match(hay) {
                return true;
            }
        }
        match &self.not_after {
            None => self.re.is_match(hay),
            Some(na) => self.re.find_iter(hay).any(|m| !na.is_match(&hay[m.end()..])),
        }
    }
}
static MANUAL_HINTS: LazyLock<Vec<Hint>> = LazyLock::new(|| {
    let h = |system, re: &str| Hint { system, re: Regex::new(re).unwrap(), not_after: None, plain: None };
    let la = |system, re: &str, not_after: &str, plain: Option<&str>| Hint {
        system,
        re: Regex::new(re).unwrap(),
        not_after: Some(Regex::new(not_after).unwrap()),
        plain: plain.map(|p| Regex::new(p).unwrap()),
    };
    vec![
        h("nes", r"\bnes\b|nintendo entertainment|famicom"),
        h("snes", r"\bsnes\b|super nintendo|super famicom|manuals_snes"),
        h("n64", r"\bn64\b|nintendo ?64"),
        la("gb", r"\bgame ?boy\b", r"^ ?(colou?r|advance)", Some(r"\bgb\b|\bdmg\b")),
        h("gbc", r"game ?boy colou?r|\bgbc\b"),
        h("gba", r"game ?boy ?advance|\bgba\b"),
        h("nds", r"\bnds\b|\bds\b|nintendo ds"),
        h("3ds", r"\b3ds\b|nintendo 3ds"),
        h("gamecube", r"gamecube|\bngc\b|\bgcn\b"),
        la("wii", r"\bwii\b", r"^ ?u\b", None),
        h("wiiu", r"\bwii ?u\b"),
        h("switch", r"\bswitch\b"),
        la("ps1", r"playstation", r"^( ?[2-5]| ?portable)", Some(r"\bpsx\b|\bps1\b|playstationmanuals")),
        h("ps2", r"playstation ?2|\bps2\b"),
        h("psp", r"\bpsp\b|playstation portable"),
        h("megadrive", r"genesis|mega ?drive"),
        h("mastersystem", r"master ?system"),
        h("gamegear", r"game ?gear"),
        h("dreamcast", r"dreamcast"),
        h("arcade", r"arcade|neo ?geo"),
    ]
});
// Mots trop vagues pour une recherche de titre (articles français / anglais, « version », « édition »…)
const WEAK: &[&str] = &["version", "edition", "le", "la", "les", "de", "des", "du", "et", "or", "of", "to", "in", "on"];

// Lettre de région du code de jeu DS / GBA -> régions No-Intro
fn region_codes(c: char) -> &'static [&'static str] {
    match c {
        'E' => &["usa"],
        'P' | 'X' | 'Y' => &["europe"],
        'F' => &["france"],
        'D' => &["germany"],
        'I' => &["italy"],
        'S' => &["spain"],
        'J' => &["japan"],
        'K' => &["korea"],
        'U' => &["australia"],
        'O' => &["usa", "europe"],
        _ => &[],
    }
}
const DEFAULT_REGIONS: &[&str] = &["usa", "europe", "world", "france"];

/// Clés de titre d'un nom ; une clé d'un seul mot n'est gardée que si c'est le titre complet.
fn keys_of(name: &str) -> Vec<String> {
    candidate_keys(name).into_iter().enumerate().filter(|(i, k)| *i == 0 || k.contains(' ')).map(|(_, k)| k).collect()
}
fn flat(k: &str) -> String {
    k.replace(' ', "")
}

static PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([^)]*)\)").unwrap());
static COMMA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*,\s*").unwrap());
static HACK_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" - |^v\d|beta|hack").unwrap());
static NESTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\)\s*\(.*\(").unwrap());

fn tags(name: &str) -> Vec<String> {
    PAREN.captures_iter(name).map(|m| m[1].to_lowercase()).collect()
}
/// Groupe entre parenthèses qui désigne un hack (« (Pokemon - Blaze Black (v3.2)) ») et non une région / révision.
fn is_hack(name: &str) -> bool {
    tags(name).iter().any(|t| HACK_TAG.is_match(t)) || NESTED.is_match(name)
}

static NDS_GBA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\.(nds|gba)$").unwrap());

/// Code de jeu lu dans l'en-tête d'une ROM DS / GBA (« IRBF »), ou None.
pub fn rom_serial(file: &str, system: &str) -> Option<String> {
    let at = serial_at(system)?;
    if !NDS_GBA.is_match(file) {
        return None;
    }
    let mut f = std::fs::File::open(file).ok()?;
    f.seek(SeekFrom::Start(at)).ok()?;
    let mut b = [0u8; 4];
    f.read_exact(&mut b).ok()?;
    b.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit()).then(|| b.iter().map(|&c| c as char).collect())
}

static DAT_NAME_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^\s*name "(.*)"\s*$"#).unwrap());
static DAT_SERIAL_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^\s*serial "([A-Z0-9]{4})"\s*$"#).unwrap());

/// Index « code de jeu -> noms No-Intro » d'un fichier .dat de libretro.
pub fn parse_dat_serials(text: &str) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut name: Option<String> = None;
    for line in text.lines() {
        if let Some(m) = DAT_NAME_LINE.captures(line) {
            name = Some(m[1].to_string());
            continue;
        }
        if let (Some(m), Some(n)) = (DAT_SERIAL_LINE.captures(line), &name) {
            out.entry(m[1].to_string()).or_default().push(n.clone());
        }
        if line.starts_with(')') {
            name = None;
        }
    }
    out
}

/// Régions voulues pour une ROM : étiquettes du nom, sinon code de jeu dans l'en-tête (DS, GBA).
pub fn rom_regions(file: &str, system: &str) -> Vec<String> {
    const KNOWN: &[&str] = &["usa", "europe", "france", "world", "japan", "germany", "italy", "spain", "korea", "australia"];
    let known: Vec<String> = tags(basename(file))
        .iter()
        .flat_map(|t| COMMA.split(t).map(str::to_string).collect::<Vec<_>>())
        .map(|t| match t.as_str() {
            "u" => "usa".into(),
            "e" => "europe".into(),
            "f" => "france".into(),
            "j" => "japan".into(),
            "g" => "germany".into(),
            _ => t,
        })
        .filter(|t| KNOWN.contains(&t.as_str()))
        .collect();
    if !known.is_empty() {
        return known;
    }
    rom_serial(file, system).and_then(|c| c.chars().nth(3)).map(|c| region_codes(c).iter().map(|s| s.to_string()).collect()).unwrap_or_default()
}

/// Meilleur nom de la liste pour une ROM : clé de titre exacte, sinon tous les mots de la ROM dans le titre
/// (au plus 3 mots en plus). À clé égale : pas un hack, la bonne région, le plus court.
pub fn best_name<S: AsRef<str>>(names: &[S], base: &str, regions: &[String]) -> Option<String> {
    let mut order: Vec<String> = vec![];
    let mut by_key: HashMap<String, Vec<String>> = HashMap::new();
    for n in names {
        let k = title_key(n.as_ref());
        by_key
            .entry(k.clone())
            .or_insert_with(|| {
                order.push(k.clone());
                vec![]
            })
            .push(n.as_ref().to_string());
    }
    let want: Vec<&str> = regions.iter().map(String::as_str).chain(DEFAULT_REGIONS.iter().copied()).collect();
    let rank = |n: &str| {
        let r: Vec<String> = tags(n).iter().flat_map(|t| COMMA.split(t).map(str::to_string).collect::<Vec<_>>()).collect();
        let i = want.iter().position(|w| r.iter().any(|x| x == w)).unwrap_or(want.len());
        (is_hack(n) as u8, i, crate::util::js_len(n))
    };
    let pick = |list: &[String]| -> Option<String> {
        let mut v: Vec<&String> = list.iter().collect();
        v.sort_by_key(|n| rank(n));
        v.first().map(|s| s.to_string())
    };
    let mut by_flat: HashMap<String, Vec<String>> = HashMap::new();
    for k in &order {
        by_flat.entry(flat(k)).or_default().extend(by_key[k].iter().cloned());
    }
    let keys = keys_of(base);
    for key in &keys {
        if let Some(l) = by_key.get(key) {
            return pick(l);
        }
        if let Some(l) = by_flat.get(&flat(key)) {
            return pick(l); // « leafgreen » = « leaf green »
        }
    }
    for key in &keys {
        let words: Vec<&str> = key.split(' ').collect();
        if words.len() < 2 {
            continue;
        }
        let mut best: Option<Vec<String>> = None;
        let mut extra = usize::MAX;
        for k in &order {
            let set: HashSet<&str> = k.split(' ').collect();
            let more = set.len() as isize - words.len() as isize;
            if !(1..=3).contains(&more) || more as usize > extra || !words.iter().all(|w| set.contains(w)) {
                continue;
            }
            let list = &by_key[k];
            let cand = if (more as usize) < extra {
                list.clone()
            } else {
                let mut c = best.clone().unwrap_or_default();
                c.extend(list.iter().cloned());
                c
            };
            best = Some(cand);
            extra = more as usize;
        }
        if let Some(b) = best {
            return pick(&b);
        }
    }
    None
}

/// Un code de triche.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cheat {
    pub desc: String,
    pub code: String,
    /// Autres réglages du code (adresse, type…) : recopiés tels quels dans RetroArch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<Map<String, Value>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheatGroup {
    pub title: String,
    pub cheats: Vec<Cheat>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedCht {
    pub count: usize,
    pub groups: Vec<CheatGroup>,
}

static CHT_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^\s*([A-Za-z0-9_]+)\s*=\s*"?(.*?)"?\s*$"#).unwrap());
static CHT_KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^cheat(\d+)_([A-Za-z0-9_]+)$").unwrap());

/// Lit un fichier .cht de RetroArch : groupes (lignes sans code = titres de rubrique) de { desc, code }.
pub fn parse_cht(text: &str) -> ParsedCht {
    let mut kv: HashMap<String, String> = HashMap::new();
    let mut extra: HashMap<usize, Map<String, Value>> = HashMap::new();
    for line in text.lines() {
        let Some(m) = CHT_LINE.captures(line) else { continue };
        kv.insert(m[1].to_string(), m[2].to_string());
        if let Some(c) = CHT_KEY.captures(&m[1]) {
            if !["desc", "code", "enable"].contains(&&c[2]) {
                if let Ok(i) = c[1].parse::<usize>() {
                    extra.entry(i).or_default().insert(c[2].to_string(), json!(m[2].to_string()));
                }
            }
        }
    }
    let n: usize = kv.get("cheats").and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    let mut groups: Vec<CheatGroup> = vec![];
    let mut count = 0;
    for i in 0..n {
        let desc = kv.get(&format!("cheat{i}_desc")).map(|s| s.trim().to_string()).unwrap_or_default();
        let code = kv.get(&format!("cheat{i}_code")).map(|s| s.trim().to_string()).unwrap_or_default();
        if code.is_empty() {
            if !desc.is_empty() {
                groups.push(CheatGroup { title: desc, cheats: vec![] });
            }
            continue;
        }
        if groups.is_empty() {
            groups.push(CheatGroup { title: String::new(), cheats: vec![] });
        }
        let desc = if desc.is_empty() { format!("Code {}", count + 1) } else { desc };
        groups.last_mut().unwrap().cheats.push(Cheat { desc, code, extra: extra.remove(&i) });
        count += 1;
    }
    groups.retain(|g| !g.cheats.is_empty());
    ParsedCht { count, groups }
}

static MANUAL_WORDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"manual|notice|instruction|booklet|handbook").unwrap());
static NOT_MANUAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"guide|strateg|walkthrough|poster|\bmap\b|catalog|magazine|ad\b").unwrap());
static COMMON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"manual|version|usa|europe|nintendo|ds|case|and|game|the").unwrap());
static LANG_GOOD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(usa|english|eng|uk|europe|france|french|fra)\b").unwrap());
static LANG_BAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(jpn|japan|pt|de|es|it|nl|sv|ger|spa|ita|kor)\b").unwrap());
static NON_ALNUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
static DASHES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[-_]+").unwrap());

fn value_text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) => a.iter().map(|x| value_text(Some(x))).collect::<Vec<_>>().join(","),
        Some(Value::Null) | None => String::new(),
        Some(x) => x.to_string(),
    }
}

/// Score d'un manuel d'archive.org (doc = { identifier, title, collection }) ; None = ne correspond pas.
pub fn score_manual(doc: &Value, words: &[String], system: &str) -> Option<f64> {
    let title = deaccent(&value_text(doc.get("title"))).to_lowercase();
    let flat = NON_ALNUM.replace_all(&title, "").into_owned();
    let starts_word = |w: &str| Regex::new(&format!(r"\b{}", regex::escape(w))).map(|re| re.is_match(&title)).unwrap_or(false);
    if !words.iter().all(|w| starts_word(w) || flat.contains(w.as_str())) {
        return None;
    }
    let collections = match doc.get("collection") {
        Some(Value::Array(a)) => a.iter().map(|x| value_text(Some(x))).collect::<Vec<_>>().join(" "),
        other => value_text(other),
    };
    let ident = match doc.get("identifier") {
        Some(Value::String(s)) => s.clone(),
        None => "undefined".into(),
        other => value_text(other),
    };
    let hay = format!("{title} {} {}", DASHES.replace_all(&ident.to_lowercase(), " "), collections.to_lowercase());
    let own = MANUAL_HINTS.iter().find(|h| h.system == system);
    let mine = own.is_some_and(|h| h.test(&hay));
    let other = MANUAL_HINTS.iter().any(|h| h.system != system && h.test(&hay) && !mine);
    if other {
        return None;
    }
    let mut score = if mine { 3.0 } else { 0.0 };
    if MANUAL_WORDS.is_match(&title) {
        score += 2.0;
    }
    if NOT_MANUAL.is_match(&title) {
        score -= 3.0;
    }
    // Mots du titre en plus : moins c'est mieux
    let extra = NON_ALNUM.split(&title).filter(|w| !w.is_empty() && !words.iter().any(|x| x == w) && !COMMON.is_match(w)).count();
    score -= extra as f64 * 0.1;
    // Langue : anglais ou français d'abord
    if LANG_GOOD.is_match(&title) {
        score += 0.5;
    } else if LANG_BAD.is_match(&title) {
        score -= 0.5;
    }
    (mine || score >= 2.0).then_some(score)
}

/// Résultat de `cheats` : status = ok | none | unsupported | error.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheatsResult {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub groups: Option<Vec<CheatGroup>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}
impl CheatsResult {
    fn status(s: &str) -> Self {
        Self { status: s.into(), ..Default::default() }
    }
}

/// Résultat de `manual` : status = ok (source local | archive) | none | error.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualResult {
    pub status: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Vignette locale (adresse file:///), ou None.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumb: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Fichier du manuel à ouvrir (PDF local) ou, sans PDF dans l'archive, l'adresse de la liseuse en ligne.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManualFile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Doc {
    id: String,
    title: String,
}

#[derive(Default)]
struct OfficialNames {
    own: Vec<String>,
    english: Vec<String>,
}

static JUNK_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(demo|kiosk|beta|proto|pirate)\b").unwrap());
static BAD_FILE_CHARS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[<>:"/\\|?*]"#).unwrap());

pub struct GameContent {
    store: Store,
    cache_dir: PathBuf,
    http: SharedHttp,
    now: Clock,
}

fn rom_base(game: &Game) -> String {
    let f = if game.file.is_empty() { &game.path } else { &game.file };
    stem(basename(f)).to_string()
}
/// Titre officiel du jeu s'il est identifié avec certitude (pas une simple ressemblance de nom).
pub(crate) fn official_title(game: &Game) -> Option<String> {
    let id = game.extra.get("ident")?;
    let by = id.get("by")?.as_str()?;
    if by == "guess" {
        return None;
    }
    id.get("title")?.as_str().filter(|t| !t.is_empty()).map(str::to_string)
}

impl GameContent {
    pub fn new(store: Store, cache_dir: impl Into<PathBuf>, http: SharedHttp) -> Self {
        Self::with_clock(store, cache_dir, http, system_clock())
    }
    pub fn with_clock(store: Store, cache_dir: impl Into<PathBuf>, http: SharedHttp, now: Clock) -> Self {
        Self { store, cache_dir: cache_dir.into(), http, now }
    }

    fn write_json(&self, file: &Path, data: &Value) {
        let _ = write_atomic(file, data.to_string().as_bytes());
    }
    fn get_json(&self, url: &str) -> Result<Value> {
        let r = self.http.get(url, &[UA])?;
        if !r.ok() {
            bail!("{} sur {}", r.status, host_of(url));
        }
        r.json()
    }
    fn download(&self, url: &str, file: &Path) -> Result<PathBuf> {
        let r = self.http.get(url, &[UA])?;
        if !r.ok() {
            bail!("Téléchargement impossible ({})", r.status);
        }
        let buf = r.bytes()?;
        write_atomic(file, &buf)?;
        Ok(file.to_path_buf())
    }

    // ---------- Code de jeu DS / GBA -> noms No-Intro ----------
    fn serial_index(&self, system: &str) -> BTreeMap<String, Vec<String>> {
        let file = self.cache_dir.join("serials").join(format!("{system}.json"));
        let cached: Option<Value> = read_json(&file);
        let cached_serials = || -> BTreeMap<String, Vec<String>> {
            cached.as_ref().and_then(|c| c.get("serials")).and_then(|s| serde_json::from_value(s.clone()).ok()).unwrap_or_default()
        };
        if let Some(at) = cached.as_ref().and_then(|c| c.get("at")).and_then(Value::as_i64) {
            if (self.now)() - at < 30 * DAY {
                return cached_serials();
            }
        }
        let fetched = (|| -> Result<BTreeMap<String, Vec<String>>> {
            let url = format!("{DAT_RAW}/{}.dat", encode_uri_component(dat_system(system).unwrap_or("")));
            let r = self.http.get(&url, &[UA])?;
            if !r.ok() {
                bail!("{} sur GitHub", r.status);
            }
            let serials = parse_dat_serials(&r.text()?);
            self.write_json(&file, &json!({ "at": (self.now)(), "serials": serials }));
            Ok(serials)
        })();
        fetched.unwrap_or_else(|_| cached_serials())
    }

    /// Noms officiels d'une ROM DS / GBA : own = noms de cette version, english = noms de la version USA / Europe.
    fn official_names(&self, game: &Game) -> OfficialNames {
        let Some(code) = dat_system(&game.system).and_then(|_| rom_serial(&game.path, &game.system)) else { return OfficialNames::default() };
        let idx = self.serial_index(&game.system);
        let pick = |list: Option<&Vec<String>>| -> Vec<String> {
            list.map(|l| l.iter().filter(|n| !is_hack(n) && !JUNK_NAME.is_match(n)).cloned().collect()).unwrap_or_default()
        };
        let english = ['E', 'O', 'P', 'X', 'Y'].iter().map(|r| pick(idx.get(&format!("{}{r}", &code[..3])))).find(|l| !l.is_empty()).unwrap_or_default();
        OfficialNames { own: pick(idx.get(&code)), english }
    }

    // ---------- Triches ----------
    fn cht_names(&self, system: &str) -> Result<Vec<String>> {
        let file = self.cache_dir.join("cheats").join(format!("{system}.json"));
        let cached: Option<Value> = read_json(&file);
        let names_of = |c: &Value| -> Vec<String> { c.get("names").and_then(|n| serde_json::from_value(n.clone()).ok()).unwrap_or_default() };
        if let Some(c) = &cached {
            if c.get("at").and_then(Value::as_i64).is_some_and(|at| (self.now)() - at < 7 * DAY) {
                return Ok(names_of(c));
            }
        }
        let fetched = (|| -> Result<Vec<String>> {
            let root = self.get_json(&format!("{CHT_REPO}/contents/cht"))?;
            let want = cht_system(system).unwrap_or("");
            let Some(dir) = root.as_array().and_then(|a| a.iter().find(|d| d.get("name").and_then(Value::as_str) == Some(want))) else {
                return Ok(vec![]);
            };
            let sha = dir.get("sha").and_then(Value::as_str).unwrap_or("");
            let tree = self.get_json(&format!("{CHT_REPO}/git/trees/{sha}"))?;
            let names: Vec<String> = tree
                .get("tree")
                .and_then(Value::as_array)
                .map(|t| {
                    t.iter()
                        .filter(|x| x.get("type").and_then(Value::as_str) == Some("blob"))
                        .filter_map(|x| x.get("path").and_then(Value::as_str))
                        .filter_map(|p| p.strip_suffix(".cht"))
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            self.write_json(&file, &json!({ "at": (self.now)(), "names": names }));
            Ok(names)
        })();
        match fetched {
            Ok(n) => Ok(n),
            // hors ligne : la vieille liste suffit
            Err(e) => cached.as_ref().map(names_of).ok_or(e),
        }
    }

    fn cheats_inner(&self, game: &Game) -> Result<CheatsResult> {
        let names = self.cht_names(&game.system)?;
        let regions = rom_regions(&game.path, &game.system);
        let official = self.official_names(game);
        // Les fichiers .cht portent le nom No-Intro : le titre officiel du jeu identifié y est tel quel
        let canon = official_title(game);
        let has = |n: &str| names.iter().any(|x| x == n);
        let name = canon
            .clone()
            .filter(|c| has(c))
            .or_else(|| official.own.iter().find(|n| has(n)).cloned())
            .or_else(|| canon.as_ref().and_then(|c| best_name(&names, c, &regions)))
            .or_else(|| official.own.iter().find_map(|n| best_name(&names, n, &regions)))
            .or_else(|| best_name(&names, &rom_base(game), &regions));
        let Some(name) = name else { return Ok(CheatsResult::status("none")) };
        let system_dir = cht_system(&game.system).unwrap_or("");
        let file = self.cache_dir.join("cheats").join(&game.system).join(format!("{}.cht", BAD_FILE_CHARS.replace_all(&name, "_")));
        let fresh = std::fs::metadata(&file).ok().and_then(|m| mtime_ms(&m)).is_some_and(|t| (self.now)() - t < 30 * DAY);
        let mut text = if fresh { std::fs::read_to_string(&file).ok() } else { None };
        if text.is_none() {
            let got = (|| -> Result<String> {
                let url = format!("{CHT_RAW}/{}/{}", encode_uri_component(system_dir), encode_uri_component(&format!("{name}.cht")));
                let r = self.http.get(&url, &[UA])?;
                if !r.ok() {
                    bail!("{} sur GitHub", r.status);
                }
                let t = r.text()?;
                if let Some(d) = file.parent() {
                    std::fs::create_dir_all(d)?;
                }
                std::fs::write(&file, &t)?;
                Ok(t)
            })();
            text = Some(match got {
                Ok(t) => t,
                Err(e) => std::fs::read_to_string(&file).map_err(|_| e)?,
            });
        }
        let parsed = parse_cht(text.as_deref().unwrap_or(""));
        if parsed.count == 0 {
            return Ok(CheatsResult::status("none"));
        }
        Ok(CheatsResult { status: "ok".into(), name: Some(name), count: Some(parsed.count), groups: Some(parsed.groups), error: None })
    }

    /// Codes de triche du jeu (bloquant : réseau au premier appel).
    pub fn cheats(&self, game: &Game) -> CheatsResult {
        if cht_system(&game.system).is_none() {
            return CheatsResult::status("unsupported");
        }
        self.cheats_inner(game).unwrap_or_else(|e| CheatsResult { status: "error".into(), error: Some(e.to_string()), ..Default::default() })
    }

    // ---------- Manuel ----------
    fn manuals(&self) -> Map<String, Value> {
        self.store.get::<Map<String, Value>>("manuals").unwrap_or_default()
    }

    fn local_manual(&self, game: &Game) -> Option<String> {
        if let Some(c) = self.manuals().get(&game.path).and_then(Value::as_str) {
            if !c.is_empty() && Path::new(c).exists() {
                return Some(c.to_string());
            }
        }
        let dir = dirname(&game.path);
        let base = rom_base(game);
        let pdf = format!("{base}.pdf");
        [join(&dir, &pdf), join(&join(&dir, "manuels"), &pdf), join(&join(&dir, "manuals"), &pdf)].into_iter().find(|f| Path::new(f).exists())
    }

    /// Manuel d'archive.org : d'après le nom anglais officiel (DS / GBA) puis le nom de la ROM.
    fn search_manual(&self, game: &Game) -> Result<Option<Doc>> {
        let english = self.official_names(game).english;
        let mut tried = HashSet::new();
        let bases: Vec<String> = [english.first().cloned(), official_title(game), Some(rom_base(game))].into_iter().flatten().filter(|s| !s.is_empty()).collect();
        for base in bases {
            // Du nom complet au plus nettoyé (« Pokémon Or HeartGold - ROM Hélio » -> « pokemon or heartgold »)
            for k in keys_of(&base) {
                let mut seen = HashSet::new();
                let words: Vec<String> = k
                    .split(' ')
                    .filter(|w| seen.insert(*w))
                    .filter(|w| !WEAK.contains(w) && (w.chars().count() > 1 || w.chars().any(|c| c.is_ascii_digit())))
                    .map(str::to_string)
                    .collect();
                if words.is_empty() || !tried.insert(words.join(" ")) {
                    continue;
                }
                if let Some(doc) = self.search_manual_for(&game.system, &words)? {
                    return Ok(Some(doc));
                }
            }
        }
        Ok(None)
    }

    fn search_manual_for(&self, system: &str, words: &[String]) -> Result<Option<Doc>> {
        let cache_file = self.cache_dir.join("manuals.json");
        let mut cache: Map<String, Value> = read_json(&cache_file).unwrap_or_default();
        let key = format!("{system}|{}", words.join(" "));
        if let Some(hit) = cache.get(&key) {
            let doc: Option<Doc> = hit.get("doc").and_then(|d| serde_json::from_value(d.clone()).ok());
            let days = if doc.is_some() { 30 } else { 7 };
            if hit.get("at").and_then(Value::as_i64).is_some_and(|at| (self.now)() - at < days * DAY) {
                return Ok(doc);
            }
        }
        let scope = "collection:(manuals) AND mediatype:(texts)";
        let q = format!("{scope} AND {}", words.iter().map(|w| format!("title:({w}*)")).collect::<Vec<_>>().join(" AND "));
        let url = format!("{IA}/advancedsearch.php?q={}&fl[]=identifier&fl[]=title&fl[]=collection&rows=60&output=json", encode_uri_component(&q));
        let res = self.get_json(&url)?;
        let docs = res.get("response").and_then(|r| r.get("docs")).and_then(Value::as_array).cloned().unwrap_or_default();
        let mut best: Option<&Value> = None;
        let mut top = f64::NEG_INFINITY;
        for d in &docs {
            if let Some(s) = score_manual(d, words, system) {
                if s > top {
                    top = s;
                    best = Some(d);
                }
            }
        }
        let doc = best.map(|b| Doc { id: value_text(b.get("identifier")), title: value_text(b.get("title")) });
        cache.insert(key, json!({ "at": (self.now)(), "doc": doc }));
        self.write_json(&cache_file, &Value::Object(cache));
        Ok(doc)
    }

    /// Vignette (première page) d'un manuel d'archive.org, gardée sur disque.
    fn thumb(&self, id: &str) -> Option<PathBuf> {
        let file = self.cache_dir.join("manuals").join(format!("{id}.jpg"));
        if file.exists() {
            return Some(file);
        }
        self.download(&format!("{IA}/services/img/{}", encode_uri_component(id)), &file).ok()
    }

    /// Manuel du jeu : PDF local, sinon recherche sur archive.org (bloquant).
    pub fn manual(&self, game: &Game) -> ManualResult {
        if let Some(local) = self.local_manual(game) {
            let custom = self.manuals().get(&game.path).and_then(Value::as_str).is_some_and(|s| !s.is_empty());
            return ManualResult {
                status: "ok".into(),
                source: Some("local".into()),
                title: Some(basename(&local).to_string()),
                file: Some(local),
                custom: Some(custom),
                ..Default::default()
            };
        }
        match self.search_manual(game) {
            Ok(None) => ManualResult { status: "none".into(), ..Default::default() },
            Ok(Some(doc)) => ManualResult {
                status: "ok".into(),
                source: Some("archive".into()),
                url: Some(format!("{IA}/details/{}", doc.id)),
                thumb: self.thumb(&doc.id).map(|f| path_to_file_url(&f.to_string_lossy())),
                id: Some(doc.id),
                title: Some(doc.title),
                ..Default::default()
            },
            Err(e) => ManualResult { status: "error".into(), error: Some(e.to_string()), ..Default::default() },
        }
    }

    /// Fichier à ouvrir pour lire le manuel : le PDF local, ou celui d'archive.org (téléchargé une fois).
    /// Sans PDF dans l'archive : { url } de la liseuse en ligne d'archive.org.
    pub fn manual_file(&self, game: &Game, id: &str) -> Result<ManualFile> {
        if let Some(local) = self.local_manual(game) {
            return Ok(ManualFile { file: Some(local), url: None });
        }
        let file = self.cache_dir.join("manuals").join(format!("{id}.pdf"));
        if file.exists() {
            return Ok(ManualFile { file: Some(file.to_string_lossy().into_owned()), url: None });
        }
        let meta = self.get_json(&format!("{IA}/metadata/{}", encode_uri_component(id)))?;
        let mut pdfs: Vec<&Value> = meta
            .get("files")
            .and_then(Value::as_array)
            .map(|f| f.iter().filter(|x| x.get("name").and_then(Value::as_str).is_some_and(|n| n.to_lowercase().ends_with(".pdf"))).collect())
            .unwrap_or_default();
        pdfs.sort_by_key(|x| (x.get("source").and_then(Value::as_str) != Some("original")) as u8);
        let Some(pdf) = pdfs.first() else {
            return Ok(ManualFile { file: None, url: Some(format!("{IA}/embed/{}", encode_uri_component(id))) });
        };
        let name = pdf.get("name").and_then(Value::as_str).unwrap_or("");
        let enc: Vec<String> = name.split('/').map(encode_uri_component).collect();
        let got = self.download(&format!("{IA}/download/{}/{}", encode_uri_component(id), enc.join("/")), &file)?;
        Ok(ManualFile { file: Some(got.to_string_lossy().into_owned()), url: None })
    }

    /// PDF choisi à la main pour un jeu (None = retirer le choix).
    pub fn set_manual(&self, game_path: &str, file: Option<&str>) {
        let mut manuals = self.manuals();
        match file.filter(|f| !f.is_empty()) {
            Some(f) => {
                manuals.insert(game_path.to_string(), json!(f));
            }
            None => {
                manuals.remove(game_path);
            }
        }
        self.store.update(json!({ "manuals": manuals }));
    }
}
