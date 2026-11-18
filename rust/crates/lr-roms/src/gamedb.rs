//! Base des jeux connus, par console (port de lib/gamedb.js) : les listes officielles No-Intro (cartouches) et
//! Redump (disques), celles qu'utilise RetroArch (libretro-database). Elles donnent, pour chaque jeu, son nom
//! officiel (« Legend of Zelda, The - A Link to the Past (France) »), son CRC32 et son numéro de série.
//!
//! Téléchargées au premier besoin puis gardées 30 jours dans le cache (hors ligne : la vieille liste sert).
//! Switch : pas de liste publique exploitable, on se sert des id de titre de la base de jaquettes.
//!
//!   gamedb.ensure(console)        télécharge la liste si besoin (bloquant)
//!   gamedb.get(console)           liste déjà en cache, ou None (pour le scan)
//!   db.by_crc / by_serial / by_sha1 / by_id   -> nom officiel
//!   db.match_name(noms, régions)  -> { title, how } : clé exacte (how exact) ou approchée
//!   db.search(texte)              -> noms officiels (fenêtre « Ce n'est pas le bon jeu ? »)

use crate::coverdb::CoverDb;
use crate::http::SharedHttp;
use crate::util::{encode_uri_component, js_len, read_json, system_clock, write_atomic, Clock, DAY};
use anyhow::{bail, Result};
use lr_base::titlematch::{title_key, How, TitleEntry, TitleIndex};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex, OnceLock, RwLock};

const RAW: &str = "https://raw.githubusercontent.com/libretro/libretro-database/master";
const TTL: i64 = 30 * DAY;
const RETRY: i64 = 3600 * 1000; // échec de téléchargement : on réessaie au bout d'une heure
const VERSION: u32 = 2;
const UA: (&str, &str) = ("User-Agent", "launcher-rom");

/// Fichiers .dat de libretro-database par console.
pub fn sources(system: &str) -> Option<Vec<String>> {
    let ni = |n: &str| format!("metadat/no-intro/{n}.dat");
    let rd = |n: &str| format!("metadat/redump/{n}.dat");
    Some(match system {
        "nes" => vec![ni("Nintendo - Nintendo Entertainment System")],
        "snes" => vec![ni("Nintendo - Super Nintendo Entertainment System")],
        "n64" => vec![ni("Nintendo - Nintendo 64")],
        "gb" => vec![ni("Nintendo - Game Boy")],
        "gbc" => vec![ni("Nintendo - Game Boy Color")],
        "gba" => vec![ni("Nintendo - Game Boy Advance")],
        "nds" => vec![ni("Nintendo - Nintendo DS")],
        "3ds" => vec![ni("Nintendo - Nintendo 3DS")],
        "megadrive" => vec![ni("Sega - Mega Drive - Genesis")],
        "mastersystem" => vec![ni("Sega - Master System - Mark III")],
        "gamegear" => vec![ni("Sega - Game Gear")],
        "gamecube" => vec![rd("Nintendo - GameCube")],
        "wii" => vec![rd("Nintendo - Wii")],
        "wiiu" => vec!["dat/Nintendo - Wii U.dat".into()],
        "ps1" => vec![rd("Sony - PlayStation")],
        "ps2" => vec![rd("Sony - PlayStation 2")],
        "psp" => vec![rd("Sony - PlayStation Portable"), ni("Sony - PlayStation Portable")],
        "dreamcast" => vec![rd("Sega - Dreamcast")],
        "arcade" => vec!["metadat/fbneo-split/FBNeo - Arcade Games.dat".into()],
        _ => return None,
    })
}

// Empreinte SHA-1 gardée seulement là où un .chd la donne directement (DVD)
const WITH_SHA1: &[&str] = &["ps2", "psp"];

// Versions à ne pas proposer par le nom (elles restent reconnues par leur empreinte)
static JUNK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\((?:[^)]*\b(?:beta|proto|prototype|demo|sample|kiosk|pirate|hack|debug|preview|promo|trial|program|test|conversion|aftermarket|homebrew|translation|alt)\b[^)]*)\)").unwrap()
});
// Régions préférées quand plusieurs versions portent le même titre
const DEFAULT_REGIONS: &[&str] = &["france", "europe", "world", "usa", "canada", "uk", "australia", "japan"];
const OTHER_REGIONS: &[&str] = &["germany", "spain", "italy", "korea", "brazil", "asia"];

// Dernière lettre d'un code de jeu Nintendo (GALE, IRBF, NSME…) -> région
fn code_region(c: char) -> Option<&'static str> {
    Some(match c {
        'E' => "usa",
        'P' | 'X' | 'Y' | 'Z' => "europe",
        'F' => "france",
        'D' => "germany",
        'S' => "spain",
        'I' => "italy",
        'J' => "japan",
        'K' => "korea",
        'U' => "australia",
        'A' | 'W' => "world",
        _ => return None,
    })
}
fn short_region(s: &str) -> &str {
    match s {
        "fr" | "f" => "france",
        "eu" | "eur" | "pal" | "e" => "europe",
        "us" | "usa" | "u" => "usa",
        "jp" | "jpn" | "j" => "japan",
        _ => s,
    }
}

static CODE4: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z0-9]{4}$").unwrap());
static CODE6: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Z0-9]{6}$").unwrap());
static CTR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^CTR-[A-Z]-[A-Z0-9]{4}$").unwrap());

/// Numéro de série tel qu'il est indexé (et tel que romid le lit).
pub fn norm_serial(system: &str, s: &str) -> Option<String> {
    let v = s.trim().to_uppercase();
    if v.is_empty() {
        return None;
    }
    if matches!(system, "gamecube" | "wii" | "wiiu") {
        if CODE4.is_match(&v) {
            return Some(v);
        }
        if CODE6.is_match(&v) {
            return Some(v[..4].to_string()); // ALZP01 (dat/)
        }
        return v.split('-').find(|p| CODE4.is_match(p)).map(str::to_string); // DL-DOL-GALE-USA, RVL-RMCP-EUR
    }
    if system == "dreamcast" {
        let d: String = v.chars().filter(|c| c.is_ascii_uppercase() || c.is_ascii_digit()).collect();
        return (!d.is_empty()).then_some(d);
    }
    Some(v)
}

/// Une entrée d'un .dat.
#[derive(Debug, Clone, PartialEq)]
pub struct DatEntry {
    pub name: String,
    pub serials: Vec<String>,
    pub crcs: Vec<String>,
    pub sha1s: Vec<String>,
    pub short: Option<String>,
}

static GAME_SPLIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^game \(").unwrap());
static DAT_NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^\s*name "((?:[^"\\]|\\.)*)""#).unwrap());
static DAT_SERIAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\bserial "([^"]+)""#).unwrap());
static DAT_CRC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bcrc ([0-9A-Fa-f]{8})\b").unwrap());
static DAT_SHA1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bsha1 ([0-9A-Fa-f]{40})\b").unwrap());
static DAT_SHORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\brom \( name "?([^"\s]+?)\.zip"?\s"#).unwrap());
static COMMA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*,\s*").unwrap());

fn uniq(v: Vec<String>) -> Vec<String> {
    let mut seen = HashSet::new();
    v.into_iter().filter(|x| seen.insert(x.clone())).collect()
}

/// Lit un fichier .dat (format clrmamepro).
pub fn parse_dat(text: &str) -> Vec<DatEntry> {
    let mut out = vec![];
    for block in GAME_SPLIT.split(text).skip(1) {
        let Some(name) = DAT_NAME.captures(block).map(|m| m[1].replace("\\\"", "\"")) else { continue };
        if name.trim().is_empty() || name.trim_start().starts_with('(') {
            continue;
        }
        let serials = DAT_SERIAL.captures_iter(block).flat_map(|m| COMMA.split(&m[1]).map(str::to_string).collect::<Vec<_>>()).filter(|s| !s.is_empty()).collect();
        let crcs = DAT_CRC.captures_iter(block).map(|m| m[1].to_uppercase()).collect();
        let sha1s = DAT_SHA1.captures_iter(block).map(|m| m[1].to_uppercase()).collect();
        let short = DAT_SHORT.captures(block).map(|m| m[1].to_lowercase());
        out.push(DatEntry { name: name.trim().to_string(), serials: uniq(serials), crcs: uniq(crcs), sha1s: uniq(sha1s), short });
    }
    out
}

/// Index compact d'une console (forme du fichier cache/gamedb/<console>.json).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RawIndex {
    pub v: u32,
    pub system: String,
    pub titles: Vec<String>,
    #[serde(default)]
    pub crc: HashMap<String, usize>,
    #[serde(default)]
    pub serial: HashMap<String, Vec<usize>>,
    #[serde(default)]
    pub sha1: HashMap<String, usize>,
    #[serde(default)]
    pub short: HashMap<String, usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ids: Option<HashMap<String, usize>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<i64>,
}

/// Index compact d'une console à partir des entrées de ses listes.
pub fn build_index(system: &str, entries: &[DatEntry]) -> RawIndex {
    let mut r = RawIndex { v: VERSION, system: system.to_string(), ..Default::default() };
    let mut at: HashMap<&str, usize> = HashMap::new();
    for e in entries {
        let i = *at.entry(&e.name).or_insert_with(|| {
            r.titles.push(e.name.clone());
            r.titles.len() - 1
        });
        if system != "arcade" {
            for c in &e.crcs {
                r.crc.entry(c.clone()).or_insert(i);
            }
        }
        // Un même code peut désigner plusieurs versions (GALE : USA et Corée, révisions) : on les garde toutes
        for s in &e.serials {
            let Some(k) = norm_serial(system, s) else { continue };
            let list = r.serial.entry(k).or_default();
            if !list.contains(&i) {
                list.push(i);
            }
        }
        if WITH_SHA1.contains(&system) {
            for h in &e.sha1s {
                r.sha1.entry(h.clone()).or_insert(i);
            }
        }
        if system == "arcade" {
            if let Some(s) = &e.short {
                r.short.entry(s.clone()).or_insert(i);
            }
        }
    }
    r
}

static PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([^)]*)\)").unwrap());
static REV: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\((?:rev|v\d)").unwrap());

/// Régions d'un nom : « (France) », « (USA, Europe) », « (Fr) »…
pub fn regions_of(name: &str) -> Vec<String> {
    let mut out = vec![];
    for m in PAREN.captures_iter(name) {
        let inner = m[1].to_lowercase();
        for part in COMMA.split(&inner) {
            let r = short_region(part);
            if DEFAULT_REGIONS.contains(&r) || OTHER_REGIONS.contains(&r) {
                out.push(r.to_string());
            }
        }
    }
    out
}

/// Version à garder parmi celles qui portent le même titre : la région voulue, pas une démo, la plus courte.
fn pick(list: &[String], wanted: &[String]) -> Option<String> {
    let want: Vec<&str> = wanted.iter().map(String::as_str).chain(DEFAULT_REGIONS.iter().copied()).collect();
    let rank = |n: &str| {
        let r = regions_of(n);
        let i = want.iter().position(|w| r.iter().any(|x| x == w)).unwrap_or(want.len());
        (JUNK.is_match(n) as u8, i, REV.is_match(n) as u8, js_len(n))
    };
    let mut v: Vec<&String> = list.iter().collect();
    v.sort_by_key(|n| rank(n));
    v.first().map(|s| s.to_string())
}

struct Names {
    by_key: HashMap<String, Vec<String>>,
    index: TitleIndex<String>,
    junk_index: TitleIndex<String>,
}

/// Résultat de `match_name`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NameMatch {
    pub title: String,
    pub how: How,
}

/// Liste d'une console, avec ses fonctions de recherche.
pub struct Db {
    pub raw: RawIndex,
    names: OnceLock<Names>,
}

impl Db {
    pub fn new(raw: RawIndex) -> Self {
        Self { raw, names: OnceLock::new() }
    }
    pub fn system(&self) -> &str {
        &self.raw.system
    }
    pub fn size(&self) -> usize {
        self.raw.titles.len()
    }
    pub fn at(&self) -> i64 {
        self.raw.at.unwrap_or(0)
    }
    fn title_at(&self, i: Option<usize>) -> Option<String> {
        i.and_then(|i| self.raw.titles.get(i)).cloned()
    }

    fn names(&self) -> &Names {
        self.names.get_or_init(|| {
            let titles = &self.raw.titles;
            // Les versions « propres » d'abord : un titre de démo ne sert que s'il n'y a rien d'autre
            let mut order: Vec<usize> = (0..titles.len()).collect();
            order.sort_by_key(|&i| JUNK.is_match(&titles[i]) as u8);
            let mut keys: Vec<String> = vec![];
            let mut by_key: HashMap<String, Vec<String>> = HashMap::new();
            for i in order {
                let k = title_key(&titles[i]);
                if k.is_empty() {
                    continue;
                }
                by_key
                    .entry(k.clone())
                    .or_insert_with(|| {
                        keys.push(k.clone());
                        vec![]
                    })
                    .push(titles[i].clone());
            }
            // Recherche approchée : seulement parmi les titres qui ont une version « propre »
            let entry = |k: &String| TitleEntry { key: k.clone(), label: Some(by_key[k][0].clone()), value: k.clone() };
            let index = TitleIndex::new(keys.iter().filter(|k| !JUNK.is_match(&by_key[*k][0])).map(entry));
            let junk_index = TitleIndex::new(keys.iter().filter(|k| JUNK.is_match(&by_key[*k][0])).map(entry));
            Names { by_key, index, junk_index }
        })
    }

    pub fn by_crc(&self, c: Option<&str>) -> Option<String> {
        self.title_at(self.raw.crc.get(&c?.to_uppercase()).copied())
    }

    pub fn by_serial(&self, s: Option<&str>) -> Option<String> {
        let k = norm_serial(&self.raw.system, s?)?;
        let list = self.raw.serial.get(&k)?;
        if list.len() < 2 {
            return self.title_at(list.first().copied());
        }
        let region = if CODE4.is_match(&k) {
            k.chars().nth(3).and_then(code_region)
        } else if CTR.is_match(&k) {
            k.chars().last().and_then(code_region)
        } else {
            None
        };
        let titles: Vec<String> = list.iter().filter_map(|&i| self.title_at(Some(i))).collect();
        pick(&titles, &region.map(|r| vec![r.to_string()]).unwrap_or_default())
    }

    pub fn by_sha1(&self, h: Option<&str>) -> Option<String> {
        self.title_at(self.raw.sha1.get(&h?.to_uppercase()).copied())
    }
    pub fn by_short(&self, s: Option<&str>) -> Option<String> {
        self.title_at(self.raw.short.get(&s?.to_lowercase()).copied())
    }
    pub fn by_id(&self, id: Option<&str>) -> Option<String> {
        self.title_at(self.raw.ids.as_ref()?.get(id?).copied())
    }
    pub fn has(&self, title: &str) -> bool {
        self.raw.titles.iter().any(|t| t == title)
    }

    /// Titre officiel d'après des noms (nom de fichier, titre lu dans la ROM…). approx = false : clé exacte seulement.
    pub fn match_name<S: AsRef<str>>(&self, list: &[S], regions: &[String], approx: bool) -> Option<NameMatch> {
        let n = self.names();
        let names: Vec<&str> = list.iter().map(|s| s.as_ref()).filter(|s| !s.is_empty()).collect();
        // Clé exacte : tous les titres (même une démo) ; approchée : seulement les vrais jeux
        let hit = n.index.exact(&names).or_else(|| n.junk_index.exact(&names)).or_else(|| if approx { n.index.find(&names) } else { None })?;
        let mut wanted: Vec<String> = regions.to_vec();
        wanted.extend(names.iter().flat_map(|x| regions_of(x)));
        Some(NameMatch { title: pick(&n.by_key[hit.key], &wanted)?, how: hit.how })
    }

    /// Autres versions d'un titre (même titre, autre région).
    pub fn variants(&self, title: &str) -> Vec<String> {
        self.names().by_key.get(&title_key(title)).cloned().unwrap_or_default()
    }

    /// Titres officiels qui correspondent à une recherche (une version par titre).
    pub fn search(&self, query: &str, limit: usize) -> Vec<String> {
        let n = self.names();
        let mut found: Vec<String> = n.index.search(query, limit).into_iter().map(|(k, _)| k.to_string()).collect();
        if found.len() < limit {
            found.extend(n.junk_index.search(query, limit - found.len()).into_iter().map(|(k, _)| k.to_string()));
        }
        found.iter().filter_map(|k| pick(&n.by_key[k], &[])).collect()
    }
}

/// Listes officielles de toutes les consoles (cache disque + mémoire).
pub struct GameDb {
    dir: PathBuf,
    cover_db: Option<Arc<CoverDb>>,
    http: SharedHttp,
    now: Clock,
    mem: RwLock<HashMap<String, Arc<Db>>>,
    failed: Mutex<HashMap<String, i64>>,
    downloading: Mutex<()>,
}

impl GameDb {
    pub fn new(cache_dir: impl Into<PathBuf>, cover_db: Option<Arc<CoverDb>>, http: SharedHttp) -> Self {
        Self::with_clock(cache_dir, cover_db, http, system_clock())
    }

    pub fn with_clock(cache_dir: impl Into<PathBuf>, cover_db: Option<Arc<CoverDb>>, http: SharedHttp, now: Clock) -> Self {
        Self {
            dir: cache_dir.into().join("gamedb"),
            cover_db,
            http,
            now,
            mem: RwLock::new(HashMap::new()),
            failed: Mutex::new(HashMap::new()),
            downloading: Mutex::new(()),
        }
    }

    fn file_of(&self, system: &str) -> PathBuf {
        self.dir.join(format!("{system}.json"))
    }

    pub fn supports(system: &str) -> bool {
        sources(system).is_some() || system == "switch"
    }

    // Switch : id de titre -> nom, d'après la base de jaquettes (« Nom [0100…].jpg »)
    fn switch_db(&self) -> Option<Db> {
        let ids = self.cover_db.as_ref()?.id_titles_ordered("switch");
        if ids.is_empty() {
            return None;
        }
        let mut raw = RawIndex { v: VERSION, system: "switch".into(), ..Default::default() };
        let mut map = HashMap::new();
        for (id, name) in ids {
            map.insert(id, raw.titles.len());
            raw.titles.push(name);
        }
        raw.ids = Some(map);
        Some(Db::new(raw))
    }

    /// Liste déjà en cache (mémoire ou disque), sans téléchargement.
    pub fn get(&self, system: &str) -> Option<Arc<Db>> {
        if let Some(db) = self.mem.read().unwrap().get(system) {
            return Some(db.clone());
        }
        let db = if system == "switch" {
            self.switch_db()?
        } else {
            sources(system)?;
            let raw: RawIndex = read_json(&self.file_of(system))?;
            if raw.v != VERSION {
                return None;
            }
            Db::new(raw)
        };
        let db = Arc::new(db);
        self.mem.write().unwrap().insert(system.to_string(), db.clone());
        Some(db)
    }

    fn download(&self, system: &str) -> Result<Arc<Db>> {
        let mut entries = vec![];
        for src in sources(system).unwrap_or_default() {
            let enc: Vec<String> = src.split('/').map(encode_uri_component).collect();
            let r = self.http.get(&format!("{RAW}/{}", enc.join("/")), &[UA])?;
            if !r.ok() {
                bail!("{} sur GitHub", r.status);
            }
            entries.extend(parse_dat(&r.text()?));
        }
        if entries.is_empty() {
            bail!("Liste vide");
        }
        let mut raw = build_index(system, &entries);
        raw.at = Some((self.now)());
        write_atomic(&self.file_of(system), &serde_json::to_vec(&raw)?)?;
        let db = Arc::new(Db::new(raw));
        self.mem.write().unwrap().insert(system.to_string(), db.clone());
        Ok(db)
    }

    /// Liste à télécharger ou trop vieille ? (un échec récent n'est pas retenté tout de suite)
    pub fn stale(&self, system: &str) -> bool {
        if sources(system).is_none() {
            return false;
        }
        let now = (self.now)();
        if now - self.failed.lock().unwrap().get(system).copied().unwrap_or(0) < RETRY {
            return false;
        }
        match self.get(system) {
            None => true,
            Some(db) => now - db.at() > TTL,
        }
    }

    /// Télécharge la liste d'une console si elle manque ou date de plus de 30 jours. Hors ligne : la vieille sert.
    pub fn ensure(&self, system: &str) -> Option<Arc<Db>> {
        if !self.stale(system) {
            return self.get(system);
        }
        // Un seul téléchargement à la fois : un second appel attend puis trouve la liste à jour
        let _g = self.downloading.lock().unwrap();
        if !self.stale(system) {
            return self.get(system);
        }
        match self.download(system) {
            Ok(db) => Some(db),
            Err(_) => {
                self.failed.lock().unwrap().insert(system.to_string(), (self.now)());
                self.get(system)
            }
        }
    }
}
