//! Construit la base de jaquettes `jaquettes/` : les jeux les plus courants de chaque console (5000 max).
//! Port de scripts/fetch-covers.js, sans Electron : les images sont réduites et réencodées en JPEG par la crate `image`.
//!
//!   build_cover_db(dossier, rappel)          ce que fait `covers:build` (dans un thread de l'app)
//!   run_cli(args)                            mode `--build-covers` : --only nes,snes  --max 2000  --width 320  --out <dossier>  --dry
//!
//! Reprend là où il s'est arrêté : les images déjà présentes ne sont pas retéléchargées.
//!
//! Sources :
//!   - libretro-thumbnails (github.com/libretro-thumbnails) : jaquettes nommées comme les ROMs No-Intro / Redump.
//!   - Switch : titledb (github.com/blawar/titledb), icône eShop de chaque jeu, indexée par id de titre.
//!   - Arcade : base FBNeo de libretro-database pour retrouver le titre d'un zip (sf2ce.zip -> Street Fighter II'…).
//!
//! « Les plus courants » : il n'existe pas de compteur de popularité, on classe chaque jeu par
//! sa diffusion : nombre de régions où il est sorti, sortie occidentale, nombre de versions/clones.

use crate::coverdb::systems_built;
use crate::http::{default_http, SharedHttp};
use crate::util::{encode_uri_component, iso_now, locale_cmp, now_ms, DAY};
use anyhow::{anyhow, bail, Result};
use lr_base::titlematch::title_key;
use lr_base::{OnProgress, Progress};
use regex::Regex;
use serde::de::{MapAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

/// Consoles de libretro-thumbnails (id du launcher -> nom du dépôt).
pub const LIBRETRO: &[(&str, &str)] = &[
    ("nes", "Nintendo - Nintendo Entertainment System"),
    ("snes", "Nintendo - Super Nintendo Entertainment System"),
    ("n64", "Nintendo - Nintendo 64"),
    ("gb", "Nintendo - Game Boy"),
    ("gbc", "Nintendo - Game Boy Color"),
    ("gba", "Nintendo - Game Boy Advance"),
    ("nds", "Nintendo - Nintendo DS"),
    ("3ds", "Nintendo - Nintendo 3DS"),
    ("gamecube", "Nintendo - GameCube"),
    ("wii", "Nintendo - Wii"),
    ("wiiu", "Nintendo - Wii U"),
    ("ps1", "Sony - PlayStation"),
    ("ps2", "Sony - PlayStation 2"),
    ("psp", "Sony - PlayStation Portable"),
    ("megadrive", "Sega - Mega Drive - Genesis"),
    ("mastersystem", "Sega - Master System - Mark III"),
    ("gamegear", "Sega - Game Gear"),
    ("dreamcast", "Sega - Dreamcast"),
    ("arcade", "FBNeo - Arcade Games"),
];
/// Nombre de consoles traitées (19 de libretro-thumbnails + Switch) : `covers:info.total`.
pub const COVER_SYSTEMS: usize = 20;

const FBNEO_DAT: &str = "https://raw.githubusercontent.com/libretro/libretro-database/master/metadat/fbneo-split/FBNeo%20-%20Arcade%20Games.dat";
const SWITCH_REGIONS: &[&str] = &["US.en", "GB.en"];
const CONCURRENCY: usize = 16;
const UA: (&str, &str) = ("User-Agent", "launcher-rom-covers");

// Éditions Switch 2 (pas émulées) et packs « jeu + abonnement / DLC »
static SWITCH_SKIP: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)Switch 2 Edition|\s\+\s.*\b(membership|online|pass|bundle|dlc|expansion|season)\b|\bbundle\b").unwrap());

fn libretro_source(system: &str) -> Option<&'static str> {
    LIBRETRO.iter().find(|(s, _)| *s == system).map(|(_, n)| *n)
}

/// Réglages d'une construction.
#[derive(Clone)]
pub struct CoverBuildOptions {
    pub out: PathBuf,
    /// Consoles à traiter (vide = toutes, Switch comprise).
    pub only: Vec<String>,
    pub max: usize,
    pub width: u32,
    /// Classe sans rien télécharger.
    pub dry: bool,
    /// Listes téléchargées gardées 7 jours (dossier temporaire).
    pub cache: PathBuf,
    /// Mis à true pour arrêter (fermeture de l'app) : la construction reprendra au prochain lancement.
    pub cancel: Option<Arc<AtomicBool>>,
}

impl CoverBuildOptions {
    pub fn new(out: impl Into<PathBuf>) -> Self {
        Self { out: out.into(), only: vec![], max: 5000, width: 320, dry: false, cache: std::env::temp_dir().join("launcher-rom-covers"), cancel: None }
    }
    fn systems(&self) -> Vec<String> {
        if self.only.is_empty() {
            LIBRETRO.iter().map(|(s, _)| s.to_string()).chain(["switch".to_string()]).collect()
        } else {
            self.only.clone()
        }
    }
    fn cancelled(&self) -> bool {
        self.cancel.as_ref().is_some_and(|c| c.load(Ordering::SeqCst))
    }
}

/// Journal d'une construction : (console, message) — « [snes] 250/5000 », « [snes] 4980 jaquettes », « [snes] ERREUR … ».
pub type LogFn<'a> = &'a (dyn Fn(&str, &str) + Send + Sync);

struct Builder<'a> {
    o: &'a CoverBuildOptions,
    http: SharedHttp,
    log: LogFn<'a>,
}

// ---------- réseau ----------
impl Builder<'_> {
    fn get(&self, url: &str, headers: &[(&str, &str)]) -> Result<Option<Vec<u8>>> {
        let mut last = String::new();
        let mut hs = vec![UA];
        hs.extend_from_slice(headers);
        for attempt in 0..4u64 {
            if self.o.cancelled() {
                bail!("Téléchargement interrompu");
            }
            match self.http.get(url, &hs) {
                Ok(r) if r.status == 404 => return Ok(None),
                Ok(r) if r.ok() => match r.bytes() {
                    Ok(b) => return Ok(Some(b)),
                    Err(e) => last = e.to_string(),
                },
                Ok(r) => last = format!("HTTP {}", r.status),
                Err(e) => last = e.to_string(),
            }
            std::thread::sleep(Duration::from_millis(1000 * (attempt + 1)));
        }
        Err(anyhow!("{url} : {last}"))
    }

    /// Téléchargement gardé en cache (gros fichiers de listes).
    fn cached(&self, name: &str, url: &str, headers: &[(&str, &str)]) -> Result<Vec<u8>> {
        std::fs::create_dir_all(&self.o.cache)?;
        let f = self.o.cache.join(name);
        if let Ok(m) = std::fs::metadata(&f) {
            if crate::util::mtime_ms(&m).is_some_and(|t| now_ms() - t < 7 * DAY) {
                return Ok(std::fs::read(&f)?);
            }
        }
        let data = self.get(url, headers)?.ok_or_else(|| anyhow!("Introuvable : {url}"))?;
        std::fs::write(&f, &data)?;
        Ok(data)
    }

    /// `CONCURRENCY` fils qui se partagent la liste.
    fn pool<T: Sync>(&self, items: &[T], f: impl Fn(&T) + Sync) {
        let next = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for _ in 0..CONCURRENCY.min(items.len().max(1)) {
                s.spawn(|| loop {
                    if self.o.cancelled() {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    let Some(it) = items.get(i) else { break };
                    f(it);
                });
            }
        });
    }

    /// Télécharge une image, la réduit à `width` de large et l'enregistre en JPEG.
    fn save_image(&self, urls: &[String], dest: &Path) -> bool {
        if dest.exists() {
            return true;
        }
        for url in urls {
            let Ok(Some(buf)) = self.get(url, &[]) else { continue };
            if let Some(jpg) = to_jpeg(&buf, self.o.width) {
                if std::fs::write(dest, jpg).is_ok() {
                    return true;
                }
            }
        }
        false
    }
}

/// Image (PNG, JPEG…) -> JPEG qualité 85, réduite à `width` pixels de large si elle est plus grande.
pub fn to_jpeg(buf: &[u8], width: u32) -> Option<Vec<u8>> {
    let mut img = image::load_from_memory(buf).ok()?;
    if img.width() == 0 || img.height() == 0 {
        return None;
    }
    if img.width() > width {
        let h = ((img.height() as f64) * width as f64 / img.width() as f64).round().max(1.0) as u32;
        img = img.resize_exact(width, h, image::imageops::FilterType::Lanczos3);
    }
    // Transparence posée sur du noir, comme l'encodeur JPEG de Chromium (alpha prémultiplié)
    let rgba = img.to_rgba8();
    let mut rgb = image::RgbImage::new(rgba.width(), rgba.height());
    for (x, y, p) in rgba.enumerate_pixels() {
        let a = p[3] as u32;
        rgb.put_pixel(x, y, image::Rgb([(p[0] as u32 * a / 255) as u8, (p[1] as u32 * a / 255) as u8, (p[2] as u32 * a / 255) as u8]));
    }
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&rgb).ok()?;
    Some(out)
}

static TRADEMARKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[™®©]").unwrap());
static BAD_CHARS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"[<>:"/\\|?*\x00-\x1f]"#).unwrap());
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

/// Nom de fichier d'une jaquette (150 caractères au plus).
pub fn safe_file(s: &str) -> String {
    let s = TRADEMARKS.replace_all(s, "");
    let s = BAD_CHARS.replace_all(&s, "_");
    let s = SPACES.replace_all(&s, " ");
    s.trim().chars().take(150).collect()
}

// ---------- classement des jeux libretro ----------
// Versions à écarter : hacks, protos, démos, bornes de démonstration…
static JUNK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\((?:[^)]*\b(?:beta|proto|prototype|demo|sample|kiosk|pirate|hack|hacked|bootleg|aftermarket|homebrew|program|test|debug|preview|promo|trial|unl|unlicensed)\b[^)]*)\)|\[(?:h|b|t|f|o|p|a|cr|tr)\d*\b[^\]]*\]").unwrap()
});
const REGIONS: &[&str] = &["France", "Europe", "World", "USA", "Canada", "UK", "Australia", "Germany", "Spain", "Italy", "Netherlands", "Sweden", "Brazil", "Korea", "Asia", "China", "Taiwan", "Japan"];
const WESTERN: &[&str] = &["France", "Europe", "World", "USA", "UK", "Canada", "Australia", "Germany", "Spain", "Italy"];
static PAREN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\(([^)]*)\)").unwrap());
static REGION_RES: LazyLock<Vec<Regex>> = LazyLock::new(|| REGIONS.iter().map(|r| Regex::new(&format!(r"\b{r}\b")).unwrap()).collect());

fn regions_of(name: &str) -> Vec<&'static str> {
    let tags: Vec<&str> = PAREN.captures_iter(name).map(|m| m.get(1).unwrap().as_str()).collect();
    let tags = tags.join(",");
    REGIONS.iter().zip(REGION_RES.iter()).filter(|(_, re)| re.is_match(&tags)).map(|(r, _)| *r).collect()
}
fn region_rank(name: &str) -> usize {
    let rs = regions_of(name);
    rs.iter().filter_map(|r| REGIONS.iter().position(|x| x == r)).min().unwrap_or(REGIONS.len() - 1)
}

/// Une image du dépôt libretro-thumbnails (link = lien symbolique vers une autre image).
#[derive(Debug, Clone, PartialEq)]
pub struct Thumb {
    pub name: String,
    pub link: bool,
}

/// Un jeu classé : sa clé de titre, ses versions dans l'ordre de préférence, son score de diffusion.
#[derive(Debug, Clone)]
pub struct Ranked {
    pub key: String,
    pub score: f64,
    pub order: Vec<Thumb>,
}

/// Classe les images d'une console par diffusion et en garde `max`.
pub fn rank_libretro(entries: &[Thumb], system: &str, max: usize) -> Vec<Ranked> {
    let mut keys: Vec<String> = vec![];
    let mut groups: HashMap<String, Vec<Thumb>> = HashMap::new();
    for e in entries {
        if JUNK.is_match(&e.name) {
            continue;
        }
        let key = title_key(&e.name);
        if key.is_empty() {
            continue;
        }
        groups
            .entry(key.clone())
            .or_insert_with(|| {
                keys.push(key.clone());
                vec![]
            })
            .push(e.clone());
    }
    let arcade = system == "arcade";
    let mut out: Vec<Ranked> = keys
        .into_iter()
        .map(|key| {
            let variants = groups.remove(&key).unwrap_or_default();
            let regions: HashSet<&str> = variants.iter().flat_map(|v| regions_of(&v.name)).collect();
            let western = regions.iter().filter(|r| WESTERN.contains(r)).count() as f64;
            let score = regions.len() as f64
                + western * 2.0
                + if regions.contains("USA") { 2.0 } else { 0.0 }
                + if regions.contains("Europe") || regions.contains("France") { 2.0 } else { 0.0 }
                + (variants.len().min(if arcade { 12 } else { 4 }) as f64) * if arcade { 1.0 } else { 0.25 };
            // Jaquette retenue : région la plus proche (France > Europe > Monde > USA…), vrai fichier plutôt que lien
            let mut order = variants;
            order.sort_by_key(|v| (v.link as u8, region_rank(&v.name), crate::util::js_len(&v.name)));
            Ranked { key, score, order }
        })
        .collect();
    out.sort_by(|a, b| b.score.partial_cmp(&a.score).unwrap_or(std::cmp::Ordering::Equal).then_with(|| locale_cmp(&a.key, &b.key)));
    out.truncate(max);
    out
}

static FBNEO_GAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"game \(\s*name "((?:[^"\\]|\\.)*)"(?s:.)*?rom \( name (\S+)\.zip"#).unwrap());

/// Arcade : nom court du zip (sf2ce) -> jaquette du titre, d'après le .dat FBNeo.
pub fn arcade_ids(dat: &str, keys: &Map<String, Value>) -> Map<String, Value> {
    let mut ids = Map::new();
    for m in FBNEO_GAME.captures_iter(dat) {
        if let Some(f) = keys.get(&title_key(&m[1].replace(':', "_"))) {
            ids.insert(m[2].to_lowercase(), f.clone());
        }
    }
    ids
}

fn write_index(out: &Path, system: &str, keys: &Map<String, Value>, ids: &Map<String, Value>, source: &str) -> Result<()> {
    let idx = json!({ "system": system, "source": source, "built": iso_now(), "keys": keys, "ids": ids });
    std::fs::write(out.join(system).join("index.json"), idx.to_string())?;
    Ok(())
}

impl Builder<'_> {
    fn build_libretro(&self, system: &str) -> Result<()> {
        let source = libretro_source(system).ok_or_else(|| anyhow!("console inconnue"))?;
        let repo = source.replace(' ', "_");
        let token = std::env::var("GITHUB_TOKEN").ok().map(|t| format!("Bearer {t}"));
        let headers: Vec<(&str, &str)> = token.as_deref().map(|t| vec![("Authorization", t)]).unwrap_or_default();
        let tree_url = format!("https://api.github.com/repos/libretro-thumbnails/{repo}/git/trees/HEAD?recursive=1");
        let tree: Value = serde_json::from_slice(&self.cached(&format!("{repo}.tree.json"), &tree_url, &headers)?)?;
        let entries: Vec<Thumb> = tree
            .get("tree")
            .and_then(Value::as_array)
            .map(|t| {
                t.iter()
                    .filter(|x| x.get("type").and_then(Value::as_str) == Some("blob"))
                    .filter_map(|x| {
                        let p = x.get("path")?.as_str()?;
                        let name = p.strip_prefix("Named_Boxarts/")?.strip_suffix(".png")?;
                        Some(Thumb { name: name.to_string(), link: x.get("mode").and_then(Value::as_str) == Some("120000") })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let top = rank_libretro(&entries, system, self.o.max);
        if self.o.dry {
            let ex: Vec<&str> = top.iter().take(8).filter_map(|g| g.order.first().map(|v| v.name.as_str())).collect();
            (self.log)(system, &format!("{} images, {} retenues. Ex : {}", entries.len(), top.len(), ex.join(" | ")));
            return Ok(());
        }

        let dir = self.o.out.join(system);
        std::fs::create_dir_all(&dir)?;
        let keys: Mutex<HashMap<String, String>> = Mutex::new(HashMap::new());
        let missed: Mutex<Vec<String>> = Mutex::new(vec![]);
        let done = AtomicUsize::new(0);
        let raw = |name: &str| format!("https://raw.githubusercontent.com/libretro-thumbnails/{repo}/master/Named_Boxarts/{}.png", encode_uri_component(name));
        self.pool(&top, |g| {
            // Image absente ou illisible : on essaie les autres versions régionales du jeu
            let mut saved = None;
            for v in g.order.iter().take(4) {
                let file = format!("{}.jpg", safe_file(&v.name));
                let mut target = v.name.clone();
                // Lien symbolique du dépôt : son contenu est le nom de l'image visée
                if v.link && !dir.join(&file).exists() {
                    if let Ok(Some(r)) = self.get(&raw(&v.name), &[]) {
                        if r.len() < 400 {
                            let t = String::from_utf8_lossy(&r).trim().to_string();
                            let to = t.rsplit('/').next().unwrap_or("").to_string();
                            if let Some(s) = to.strip_suffix(".png") {
                                target = s.to_string();
                            }
                        }
                    }
                }
                let enc = encode_uri_component(&target);
                let urls = [
                    format!("https://thumbnails.libretro.com/{}/Named_Boxarts/{enc}.png", encode_uri_component(source)),
                    format!("https://raw.githubusercontent.com/libretro-thumbnails/{repo}/master/Named_Boxarts/{enc}.png"),
                ];
                if self.save_image(&urls, &dir.join(&file)) {
                    saved = Some(file);
                    break;
                }
            }
            match saved {
                Some(f) => {
                    keys.lock().unwrap().insert(g.key.clone(), f);
                }
                None => missed.lock().unwrap().push(g.order.first().map(|v| v.name.clone()).unwrap_or_default()),
            }
            let d = done.fetch_add(1, Ordering::SeqCst) + 1;
            if d.is_multiple_of(250) {
                (self.log)(system, &format!("{d}/{}", top.len()));
            }
        });
        if self.o.cancelled() {
            bail!("Téléchargement interrompu");
        }
        let keys = keys.into_inner().unwrap();
        // Clés rangées dans l'ordre du classement (la recherche approchée départage par cet ordre)
        let mut ranked = Map::new();
        for g in &top {
            if let Some(f) = keys.get(&g.key) {
                ranked.insert(g.key.clone(), json!(f));
            }
        }
        let mut ids = Map::new();
        if system == "arcade" {
            let dat = String::from_utf8_lossy(&self.cached("fbneo.dat", FBNEO_DAT, &[])?).into_owned();
            ids = arcade_ids(&dat, &ranked);
        }
        write_index(&self.o.out, system, &ranked, &ids, source)?;
        let missed = missed.into_inner().unwrap();
        if !missed.is_empty() {
            let more = if missed.len() > 5 { "…" } else { "" };
            (self.log)(system, &format!("sans image : {}{more}", missed.iter().take(5).cloned().collect::<Vec<_>>().join(" | ")));
        }
        let failed = missed.len();
        let mut msg = format!("{} jaquettes", ranked.len());
        if failed > 0 {
            msg.push_str(&format!(", {failed} échecs"));
        }
        if system == "arcade" {
            msg.push_str(&format!(", {} zips reconnus", ids.len()));
        }
        (self.log)(system, &msg);
        Ok(())
    }
}

// ---------- Switch ----------
/// Entrée de titledb (seulement les champs utiles : le fichier complet fait près de 100 Mo).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TitleDbEntry {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub is_demo: Option<bool>,
    #[serde(default)]
    pub icon_url: Option<String>,
    #[serde(default)]
    pub banner_url: Option<String>,
    #[serde(default)]
    pub languages: Option<Vec<Value>>,
    #[serde(default)]
    pub size: Option<f64>,
    #[serde(default)]
    pub publisher: Option<String>,
}

/// Objet JSON lu dans l'ordre du fichier (`Object.values`), valeurs illisibles ignorées.
struct Ordered(Vec<TitleDbEntry>);
impl<'de> Deserialize<'de> for Ordered {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Ordered;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("un objet titledb")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> std::result::Result<Ordered, A::Error> {
                let mut v = vec![];
                while let Some((_, e)) = m.next_entry::<serde::de::IgnoredAny, Option<TitleDbEntry>>()? {
                    if let Some(e) = e {
                        v.push(e);
                    }
                }
                Ok(Ordered(v))
            }
        }
        d.deserialize_map(V)
    }
}

/// Un jeu Switch retenu.
#[derive(Debug, Clone, Serialize)]
pub struct SwitchTitle {
    pub id: String,
    pub name: String,
    pub names: Vec<String>,
    pub regions: usize,
    pub icon_url: Option<String>,
    pub banner_url: Option<String>,
    languages: usize,
    size: f64,
    publisher: Option<String>,
}

static SWITCH_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^0100[0-9A-F]{9}000$").unwrap());
static RETAIL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^retail only\s*[:_-]?\s*").unwrap());

/// Fusionne les bases titledb de plusieurs régions et classe les jeux par diffusion.
pub fn rank_switch(regions: &[Vec<TitleDbEntry>], max: usize) -> Vec<SwitchTitle> {
    let mut order: Vec<String> = vec![];
    let mut titles: HashMap<String, SwitchTitle> = HashMap::new();
    for db in regions {
        for t in db {
            let (Some(id), Some(name)) = (t.id.as_deref(), t.name.as_deref()) else { continue };
            if !SWITCH_ID.is_match(id) || name.is_empty() || t.is_demo == Some(true) || (t.icon_url.is_none() && t.banner_url.is_none()) {
                continue;
            }
            if SWITCH_SKIP.is_match(name) {
                continue;
            }
            let id = id.to_uppercase();
            let name = RETAIL.replace(name, "").trim().to_string();
            match titles.get_mut(&id) {
                // Premier nom gardé pour l'image (base US d'abord), tous les noms servent à la recherche
                Some(prev) => {
                    if !prev.names.contains(&name) {
                        prev.names.push(name);
                    }
                    prev.regions += 1;
                }
                None => {
                    order.push(id.clone());
                    titles.insert(
                        id.clone(),
                        SwitchTitle {
                            id,
                            names: vec![name.clone()],
                            name,
                            regions: 1,
                            icon_url: t.icon_url.clone().filter(|s| !s.is_empty()),
                            banner_url: t.banner_url.clone().filter(|s| !s.is_empty()),
                            languages: t.languages.as_ref().map_or(0, Vec::len),
                            size: t.size.unwrap_or(0.0),
                            publisher: t.publisher.clone(),
                        },
                    );
                }
            }
        }
    }
    // Diffusion : sorti dans plusieurs régions, nombre de langues, taille (les gros jeux sont les jeux en boîte)
    let score = |t: &SwitchTitle| {
        t.regions as f64 * 4.0 + t.languages as f64 + (1.0 + t.size / 1e8).log2() * 2.0 + if t.publisher.as_deref() == Some("Nintendo") { 6.0 } else { 0.0 }
    };
    let mut top: Vec<SwitchTitle> = order.into_iter().filter_map(|id| titles.remove(&id)).collect();
    top.sort_by(|a, b| score(b).partial_cmp(&score(a)).unwrap_or(std::cmp::Ordering::Equal));
    top.truncate(max);
    top
}

impl Builder<'_> {
    fn build_switch(&self) -> Result<()> {
        let mut dbs = vec![];
        for region in SWITCH_REGIONS {
            let url = format!("https://raw.githubusercontent.com/blawar/titledb/master/{region}.json");
            let data = self.cached(&format!("titledb-{region}.json"), &url, &[])?;
            let db: Ordered = serde_json::from_slice(&data)?;
            dbs.push(db.0);
        }
        let total: usize = dbs.iter().map(Vec::len).sum();
        let top = rank_switch(&dbs, self.o.max);
        drop(dbs);
        if self.o.dry {
            let ex: Vec<&str> = top.iter().take(8).map(|t| t.name.as_str()).collect();
            let last = top.last().map(|t| t.name.as_str()).unwrap_or("");
            (self.log)("switch", &format!("{total} jeux, {} retenus. Ex : {} … dernier : {last}", top.len(), ex.join(" | ")));
            return Ok(());
        }
        let dir = self.o.out.join("switch");
        std::fs::create_dir_all(&dir)?;
        let ids: Mutex<HashMap<String, String>> = Mutex::new(HashMap::new());
        let failed = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        self.pool(&top, |t| {
            let file = format!("{} [{}].jpg", safe_file(&t.name), t.id);
            let urls: Vec<String> = [t.icon_url.clone(), t.banner_url.clone()].into_iter().flatten().collect();
            if self.save_image(&urls, &dir.join(&file)) {
                ids.lock().unwrap().insert(t.id.clone(), file);
            } else {
                failed.fetch_add(1, Ordering::SeqCst);
            }
            let d = done.fetch_add(1, Ordering::SeqCst) + 1;
            if d.is_multiple_of(250) {
                (self.log)("switch", &format!("{d}/{}", top.len()));
            }
        });
        if self.o.cancelled() {
            bail!("Téléchargement interrompu");
        }
        let ids = ids.into_inner().unwrap();
        // Titre -> jaquette, du plus diffusé au moins diffusé (à titre égal, le plus diffusé garde la clé)
        let mut keys = Map::new();
        let mut id_map = Map::new();
        for t in &top {
            let Some(f) = ids.get(&t.id) else { continue };
            id_map.insert(t.id.clone(), json!(f));
            for name in &t.names {
                let k = title_key(name);
                if !k.is_empty() && !keys.contains_key(&k) {
                    keys.insert(k, json!(f));
                }
            }
        }
        write_index(&self.o.out, "switch", &keys, &id_map, "titledb (icônes eShop)")?;
        let failed = failed.load(Ordering::SeqCst);
        let mut msg = format!("{} jaquettes", id_map.len());
        if failed > 0 {
            msg.push_str(&format!(", {failed} échecs"));
        }
        (self.log)("switch", &msg);
        Ok(())
    }
}

/// Construit les consoles demandées. Renvoie le nombre de consoles en erreur (le journal dit lesquelles).
pub fn build(o: &CoverBuildOptions, http: SharedHttp, log: LogFn) -> usize {
    let b = Builder { o, http, log };
    let mut failed = 0;
    for system in o.systems() {
        if o.cancelled() {
            failed += 1;
            break;
        }
        let r = if system == "switch" {
            b.build_switch()
        } else if libretro_source(&system).is_some() {
            b.build_libretro(&system)
        } else {
            log(&system, "console inconnue");
            continue;
        };
        if let Err(e) = r {
            failed += 1;
            log(&system, &format!("ERREUR {e}"));
        }
    }
    failed
}

static DONE_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+ jaquettes").unwrap());

/// Résultat de `covers:build`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverBuildResult {
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub built: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `covers:info` : { dir, built, total, running } (running est tenu par l'app).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoversInfo {
    pub dir: String,
    pub built: usize,
    pub total: usize,
    pub running: bool,
}

pub fn covers_info(dir: &Path, running: bool) -> CoversInfo {
    CoversInfo { dir: dir.to_string_lossy().into_owned(), built: systems_built(dir).len(), total: COVER_SYSTEMS, running }
}

/// `covers:build` : construit toute la base dans `out` (bloquant : à lancer dans un thread).
/// Progression : `Progress { id: console, stage: "covers", ratio: fait/20, message: "3/20 consoles · snes : 250/5000" }`.
pub fn build_cover_db(out: &Path, cancel: Option<Arc<AtomicBool>>, on_progress: OnProgress) -> CoverBuildResult {
    let mut o = CoverBuildOptions::new(out);
    o.cancel = cancel;
    build_cover_db_with(&o, default_http(), on_progress)
}

pub fn build_cover_db_with(o: &CoverBuildOptions, http: SharedHttp, on_progress: OnProgress) -> CoverBuildResult {
    let done = AtomicUsize::new(0);
    let failed_lines = AtomicUsize::new(0);
    let total = o.systems().len().max(1);
    let total = if o.only.is_empty() { COVER_SYSTEMS } else { total };
    let log = |system: &str, text: &str| {
        if DONE_LINE.is_match(text) {
            done.fetch_add(1, Ordering::SeqCst);
        } else if text.starts_with("ERREUR") {
            done.fetch_add(1, Ordering::SeqCst);
            failed_lines.fetch_add(1, Ordering::SeqCst);
        }
        let d = done.load(Ordering::SeqCst);
        on_progress(Progress {
            id: system.to_string(),
            stage: "covers".into(),
            ratio: Some(d as f64 / total as f64),
            message: format!("{d}/{total} consoles · {system} : {text}"),
        });
    };
    let failed = build(o, http, &log);
    let built = systems_built(&o.out).len();
    if failed == 0 && !o.cancelled() {
        return CoverBuildResult { ok: true, built: Some(built), error: None };
    }
    let f = failed_lines.load(Ordering::SeqCst);
    let why = if f > 0 { format!("{f} console{} en erreur", if f > 1 { "s" } else { "" }) } else { "Téléchargement interrompu".into() };
    CoverBuildResult { ok: false, built: Some(built), error: Some(format!("{why} : relance pour réessayer, il reprend où il s'est arrêté.")) }
}

/// Mode ligne de commande (`launcher.exe --build-covers --out <dossier> [--only nes,snes] [--max 2000] [--width 320] [--dry]`).
/// Écrit « [console] message » sur la sortie standard ; renvoie le code de sortie (0 = tout est bon).
pub fn run_cli(args: &[String]) -> i32 {
    let opt = |name: &str| -> Option<String> {
        let i = args.iter().position(|a| a == &format!("--{name}"))?;
        args.get(i + 1).filter(|v| !v.is_empty()).cloned()
    };
    let mut o = CoverBuildOptions::new(opt("out").map(PathBuf::from).unwrap_or_else(lr_base::paths::cover_db_dir));
    if let Some(m) = opt("max").and_then(|m| m.parse().ok()) {
        o.max = m;
    }
    if let Some(w) = opt("width").and_then(|w| w.parse().ok()) {
        o.width = w;
    }
    if let Some(only) = opt("only") {
        o.only = only.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    }
    o.dry = args.iter().any(|a| a == "--dry");
    let log = |system: &str, msg: &str| println!("[{system}] {msg}");
    if build(&o, default_http(), &log) > 0 {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{fn_http, HttpResponse};

    #[test]
    fn ranking_and_index() {
        let t = |n: &str| Thumb { name: n.into(), link: false };
        let entries = vec![
            t("Super Mario World (USA)"),
            t("Super Mario World (Europe) (Rev 1)"),
            t("Super Mario World (Japan)"),
            t("Obscure Game (Japan)"),
            t("Super Mario World (USA) (Beta)"),
            Thumb { name: "Zelda (France)".into(), link: true },
            t("Zelda (USA)"),
        ];
        let top = rank_libretro(&entries, "snes", 10);
        assert_eq!(top[0].key, "super mario world");
        assert_eq!(top[0].order[0].name, "Super Mario World (Europe) (Rev 1)", "Europe avant USA");
        assert_eq!(top.last().unwrap().key, "obscure game");
        let zelda = top.iter().find(|g| g.key == "zelda").unwrap();
        assert!(!zelda.order[0].link, "vrai fichier plutôt que lien");
        assert_eq!(rank_libretro(&entries, "snes", 1).len(), 1);
        assert_eq!(safe_file("Pokémon™: Let's Go?"), "Pokémon_ Let's Go_");

        let mut keys = Map::new();
        keys.insert(title_key("Street Fighter II'_ Champion Edition (World 920513)"), json!("sf2.jpg"));
        let dat = "game (\n\tname \"Street Fighter II': Champion Edition (World 920513)\"\n\trom ( name sf2ce.zip size 1 crc 01234567 )\n)\n";
        assert_eq!(arcade_ids(dat, &keys).get("sf2ce"), Some(&json!("sf2.jpg")));

        let mk = |id: &str, name: &str, publisher: &str| TitleDbEntry {
            id: Some(id.into()),
            name: Some(name.into()),
            icon_url: Some("http://x/i.jpg".into()),
            publisher: Some(publisher.into()),
            ..Default::default()
        };
        let us = vec![mk("0100000000010000", "Super Mario Odyssey", "Nintendo"), mk("0100AAAA00000000", "Petit jeu", "Indé"), mk("0100BBBB00000000", "Jeu + Expansion Pass Bundle", "X")];
        let gb = vec![mk("0100000000010000", "Super Mario Odyssey (UK)", "Nintendo")];
        let top = rank_switch(&[us, gb], 10);
        assert_eq!(top.len(), 2, "packs écartés");
        assert_eq!(top[0].name, "Super Mario Odyssey");
        assert_eq!(top[0].regions, 2);
        assert_eq!(top[0].names.len(), 2);
    }

    #[test]
    fn jpeg_resize() {
        let img = image::RgbaImage::from_pixel(640, 480, image::Rgba([200, 10, 10, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let jpg = to_jpeg(&png, 320).unwrap();
        let back = image::load_from_memory(&jpg).unwrap();
        assert_eq!((back.width(), back.height()), (320, 240));
        assert!(to_jpeg(b"pas une image", 320).is_none());
    }

    // Construction complète sur un faux serveur (aucun réseau)
    #[test]
    fn build_with_fake_server() {
        let tmp = tempfile::tempdir().unwrap();
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(8, 8, image::Rgba([1, 2, 3, 255])))
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let tree = json!({ "tree": [
            { "type": "blob", "path": "Named_Boxarts/Super Mario World (USA).png", "mode": "100644" },
            { "type": "blob", "path": "Named_Boxarts/Absent (Europe).png", "mode": "100644" },
            { "type": "blob", "path": "Named_Snaps/Super Mario World (USA).png", "mode": "100644" },
        ]});
        let http = fn_http(move |u: &str| {
            if u.contains("git/trees") {
                return Ok(HttpResponse::json_value(200, &tree));
            }
            if u.contains("Super%20Mario%20World") {
                return Ok(HttpResponse::new(200, png.clone()));
            }
            Ok(HttpResponse::new(404, ""))
        });
        let mut o = CoverBuildOptions::new(tmp.path().join("jaquettes"));
        o.only = vec!["snes".into()];
        o.cache = tmp.path().join("cache");
        let lines = Mutex::new(vec![]);
        let r = build_cover_db_with(&o, http, &|p: Progress| lines.lock().unwrap().push(p.message));
        assert!(r.ok, "{r:?}");
        assert_eq!(r.built, Some(1));
        let idx: Value = serde_json::from_str(&std::fs::read_to_string(tmp.path().join("jaquettes/snes/index.json")).unwrap()).unwrap();
        assert_eq!(idx["keys"]["super mario world"], "Super Mario World (USA).jpg");
        assert!(idx["keys"].get("absent").is_none());
        assert!(tmp.path().join("jaquettes/snes/Super Mario World (USA).jpg").exists());
        assert!(lines.lock().unwrap().iter().any(|l| l.starts_with("1/1 consoles · snes : 1 jaquettes")), "{:?}", lines.lock().unwrap());
        assert_eq!(covers_info(&tmp.path().join("jaquettes"), false).built, 1);
    }
}
