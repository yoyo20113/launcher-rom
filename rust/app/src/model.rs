//! Modèles de données côté interface (port de l'état de renderer/app.js).
//!
//! La configuration arrive du backend sous forme d'objet JSON (le même que config.json) ; on n'en lit que
//! ce que l'interface affiche, clé par clé, pour qu'une clé mal formée n'empêche pas de lire les autres.
//! Les jeux arrivent dans la forme de `library:scan` (main.js) : { path, file, base, name, system, cover?,
//! ident?, group?, groupTitle?, versionLabel? }.

use chrono::{Datelike, Local, TimeZone};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{Map, Value};
use std::collections::HashMap;

pub use lr_base::Emulator;

/// Lit une clé de l'objet JSON ; valeur par défaut si absente ou mal formée.
pub fn field<T: DeserializeOwned + Default>(m: &Map<String, Value>, key: &str) -> T {
    m.get(key).and_then(|v| serde_json::from_value(v.clone()).ok()).unwrap_or_default()
}

/// Texte d'une valeur JSON (chaîne, nombre…) ; vide sinon.
pub fn text_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

pub fn s(v: &Value, key: &str) -> String {
    text_of(v.get(key))
}
pub fn b(v: &Value, key: &str) -> bool {
    match v.get(key) {
        Some(Value::Bool(x)) => *x,
        Some(Value::Null) | None => false,
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0) != 0.0,
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}
pub fn f(v: &Value, key: &str) -> Option<f64> {
    v.get(key).and_then(|x| x.as_f64())
}
pub fn arr<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(|x| x.as_array()).map(|a| a.as_slice()).unwrap_or(&[])
}

#[derive(Debug, Clone, Default, Deserialize, serde::Serialize, PartialEq)]
#[serde(default)]
pub struct RomFolder {
    pub path: String,
    pub system: String,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(default)]
pub struct Stat {
    pub plays: f64,
    pub last: f64,
    pub time: f64,
}

#[derive(Debug, Clone, Default)]
pub struct Installed {
    pub version: String,
    pub dir: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Override {
    pub name: String,
    pub cover: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct GameState {
    pub status: String,
    pub rating: f64,
    pub notes: String,
}

/// Ce que l'interface lit de config.json.
#[derive(Debug, Clone, Default)]
pub struct Config {
    pub rom_folders: Vec<RomFolder>,
    pub emulators: Vec<Emulator>,
    pub defaults: HashMap<String, String>,
    pub stats: HashMap<String, Stat>,
    /// id du catalogue -> installation (ordre de config.json)
    pub installed: Vec<(String, Installed)>,
    pub install_root: String,
    pub overrides: HashMap<String, Override>,
    pub favorites: HashMap<String, bool>,
    pub game_state: HashMap<String, GameState>,
    /// nom -> chemins, dans l'ordre de config.json
    pub collections: Vec<(String, Vec<String>)>,
    pub version_choice: HashMap<String, String>,
    pub shop_url: String,
}

impl Config {
    pub fn from_value(v: &Value) -> Self {
        let empty = Map::new();
        let m = v.as_object().unwrap_or(&empty);
        let emulators: Vec<Emulator> = m
            .get("emulators")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|e| serde_json::from_value(e.clone()).ok()).collect())
            .unwrap_or_default();
        let stats = m
            .get("stats")
            .and_then(|x| x.as_object())
            .map(|o| o.iter().filter_map(|(k, v)| serde_json::from_value(v.clone()).ok().map(|s| (k.clone(), s))).collect())
            .unwrap_or_default();
        let installed = m
            .get("installed")
            .and_then(|x| x.as_object())
            .map(|o| {
                o.iter()
                    .map(|(k, v)| (k.clone(), Installed { version: s(v, "version"), dir: s(v, "dir") }))
                    .collect()
            })
            .unwrap_or_default();
        let overrides = m
            .get("overrides")
            .and_then(|x| x.as_object())
            .map(|o| o.iter().filter_map(|(k, v)| serde_json::from_value(v.clone()).ok().map(|s| (k.clone(), s))).collect())
            .unwrap_or_default();
        let favorites = m
            .get("favorites")
            .and_then(|x| x.as_object())
            .map(|o| o.iter().filter(|(_, v)| !v.is_null() && v != &&Value::Bool(false)).map(|(k, _)| (k.clone(), true)).collect())
            .unwrap_or_default();
        let game_state = m
            .get("gameState")
            .and_then(|x| x.as_object())
            .map(|o| o.iter().filter_map(|(k, v)| serde_json::from_value(v.clone()).ok().map(|s| (k.clone(), s))).collect())
            .unwrap_or_default();
        let collections = m
            .get("collections")
            .and_then(|x| x.as_object())
            .map(|o| {
                o.iter()
                    .map(|(k, v)| {
                        let paths = v.as_array().map(|a| a.iter().filter_map(|p| p.as_str().map(String::from)).collect()).unwrap_or_default();
                        (k.clone(), paths)
                    })
                    .collect()
            })
            .unwrap_or_default();
        Config {
            rom_folders: field(m, "romFolders"),
            emulators,
            defaults: field(m, "defaults"),
            stats,
            installed,
            install_root: text_of(m.get("installRoot")),
            overrides,
            favorites,
            game_state,
            collections,
            version_choice: field(m, "versionChoice"),
            shop_url: text_of(m.get("shopUrl")),
        }
    }

    pub fn installed(&self, id: &str) -> Option<&Installed> {
        self.installed.iter().find(|(k, _)| k == id).map(|(_, v)| v)
    }
    pub fn collection(&self, name: &str) -> Option<&Vec<String>> {
        self.collections.iter().find(|(k, _)| k == name).map(|(_, v)| v)
    }
}

/// Identification d'un jeu (nom officiel) : `by` = crc | serial | id | name | manual | guess | "" (non reconnu).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Ident {
    pub by: Option<String>,
    pub title: Option<String>,
}

/// Un jeu tel que l'interface le manipule.
#[derive(Debug, Clone, Default)]
pub struct Game {
    pub path: String,
    pub file: String,
    pub name: String,
    pub system: String,
    pub cover: Option<String>,
    pub ident: Option<Ident>,
    pub group: Option<String>,
    pub group_title: Option<String>,
    pub version_label: Option<String>,
    pub orig_name: String,
    pub orig_cover: Option<String>,
    /// Chemins de toutes les versions du groupe (vide si le jeu n'a qu'une version).
    pub versions: Vec<String>,
}

impl Game {
    pub fn from_value(v: &Value) -> Option<Self> {
        let path = s(v, "path");
        if path.is_empty() {
            return None;
        }
        let opt = |k: &str| Some(s(v, k)).filter(|x| !x.is_empty());
        let name = s(v, "name");
        let cover = opt("cover");
        Some(Game {
            file: s(v, "file"),
            system: s(v, "system"),
            ident: v.get("ident").filter(|x| x.is_object()).and_then(|x| serde_json::from_value(x.clone()).ok()),
            group: opt("group"),
            group_title: opt("groupTitle"),
            version_label: opt("versionLabel"),
            orig_name: name.clone(),
            orig_cover: cover.clone(),
            name,
            cover,
            path,
            versions: vec![],
        })
    }

    /// Forme courte envoyée au backend (`{ path, file, name, system }`).
    pub fn to_ref(&self) -> GameRef {
        GameRef { path: self.path.clone(), file: self.file.clone(), name: self.name.clone(), system: self.system.clone() }
    }

    pub fn ident_kind(&self) -> Option<String> {
        self.ident.as_ref().map(|i| i.by.clone().filter(|b| !b.is_empty()).unwrap_or_else(|| "none".into()))
    }

    pub fn ext(&self) -> String {
        match self.file.rfind('.') {
            Some(i) => self.file[i + 1..].to_uppercase(),
            None => String::new(),
        }
    }

    pub fn folder(&self) -> String {
        let p = &self.path;
        let cut = p.len().saturating_sub(self.file.len());
        p[..cut].trim_end_matches(['\\', '/']).to_string()
    }
}

/// Le jeu tel que le backend le reçoit.
#[derive(Debug, Clone, Default, serde::Serialize, Deserialize)]
pub struct GameRef {
    pub path: String,
    pub file: String,
    pub name: String,
    pub system: String,
}

// ---------- Bibliothèque : versions, favoris, statut, collections ----------

pub struct Library {
    /// Tous les jeux trouvés (versions comprises).
    pub raw: Vec<Game>,
    /// Une carte par jeu (la première version d'un groupe), triée par nom.
    pub games: Vec<Game>,
}

impl Library {
    pub fn empty() -> Self {
        Library { raw: vec![], games: vec![] }
    }

    /// Applique les noms et images personnalisés puis regroupe les versions (decorateGames en JS).
    pub fn decorate(&mut self, cfg: &Config) {
        for g in &mut self.raw {
            let ov = cfg.overrides.get(&g.path);
            g.name = ov.map(|o| o.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| g.orig_name.clone());
            g.cover = ov.map(|o| o.cover.clone()).filter(|c| !c.is_empty()).or_else(|| g.orig_cover.clone());
            g.versions.clear();
        }
        let mut groups: Vec<(String, Vec<usize>)> = vec![];
        let mut index: HashMap<String, usize> = HashMap::new();
        for (i, g) in self.raw.iter().enumerate() {
            if let Some(k) = &g.group {
                let gi = *index.entry(k.clone()).or_insert_with(|| {
                    groups.push((k.clone(), vec![]));
                    groups.len() - 1
                });
                groups[gi].1.push(i);
            }
        }
        let mut hidden = vec![false; self.raw.len()];
        for (_, list) in &mut groups {
            list.sort_by(|a, b| js_cmp(&self.raw[*a].path, &self.raw[*b].path));
            let paths: Vec<String> = list.iter().map(|i| self.raw[*i].path.clone()).collect();
            for i in list.iter() {
                self.raw[*i].versions = paths.clone();
            }
            let rep = list[0];
            let custom_name = cfg.overrides.get(&self.raw[rep].path).map(|o| !o.name.is_empty()).unwrap_or(false);
            if !custom_name {
                if let Some(t) = self.raw[rep].group_title.clone() {
                    self.raw[rep].name = t;
                }
            }
            if self.raw[rep].cover.is_none() {
                self.raw[rep].cover = list.iter().find_map(|i| self.raw[*i].cover.clone());
            }
            for i in &list[1..] {
                hidden[*i] = true;
            }
        }
        self.games = self.raw.iter().enumerate().filter(|(i, _)| !hidden[*i]).map(|(_, g)| g.clone()).collect();
        self.games.sort_by(|a, b| fr_cmp(&a.name, &b.name));
    }

    pub fn by_path(&self, p: &str) -> Option<&Game> {
        self.games.iter().find(|g| g.path == p).or_else(|| self.raw.iter().find(|g| g.path == p))
    }

    pub fn raw_by_path(&self, p: &str) -> Option<&Game> {
        self.raw.iter().find(|g| g.path == p)
    }
}

/// Chemins de toutes les versions du jeu (lui seul s'il n'en a qu'une).
pub fn versions_of(g: &Game) -> Vec<&str> {
    if g.versions.is_empty() {
        vec![g.path.as_str()]
    } else {
        g.versions.iter().map(|s| s.as_str()).collect()
    }
}

pub fn is_fav(cfg: &Config, g: &Game) -> bool {
    versions_of(g).iter().any(|p| cfg.favorites.contains_key(*p))
}

pub fn game_state(cfg: &Config, g: &Game) -> GameState {
    for p in versions_of(g) {
        if let Some(s) = cfg.game_state.get(p) {
            return s.clone();
        }
    }
    GameState::default()
}

pub fn in_collection(cfg: &Config, g: &Game, name: &str) -> bool {
    cfg.collection(name).map(|list| versions_of(g).iter().any(|p| list.iter().any(|x| x == p))).unwrap_or(false)
}

/// Parties du jeu, toutes versions confondues.
pub fn stats(cfg: &Config, g: &Game) -> Stat {
    let all: Vec<Stat> = versions_of(g).iter().filter_map(|p| cfg.stats.get(*p).copied()).collect();
    match all.len() {
        0 => Stat::default(),
        1 => all[0],
        _ => Stat {
            plays: all.iter().map(|s| s.plays).sum(),
            last: all.iter().map(|s| s.last).fold(0.0, f64::max),
            time: all.iter().map(|s| s.time).sum(),
        },
    }
}

/// Version lancée sans demander (choix mémorisé).
pub fn chosen_version(cfg: &Config, g: &Game) -> Option<String> {
    let group = g.group.as_ref()?;
    let p = cfg.version_choice.get(group)?;
    versions_of(g).iter().find(|v| *v == p).map(|s| s.to_string())
}

pub const STATUS: [(&str, &str, &str); 4] =
    [("todo", "📌", "À jouer"), ("playing", "▶", "En cours"), ("done", "✅", "Terminé"), ("dropped", "🚫", "Abandonné")];

pub fn status_info(k: &str) -> Option<(&'static str, &'static str)> {
    STATUS.iter().find(|(id, _, _)| *id == k).map(|(_, i, l)| (*i, *l))
}

// ---------- Tri « à la française » ----------

/// Clé de comparaison : sans accents ni casse (localeCompare 'fr', sensitivity: 'base').
pub fn fold_key(s: &str) -> String {
    lr_base::titlematch::deaccent(s).to_lowercase()
}

pub fn fr_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    fold_key(a).cmp(&fold_key(b)).then_with(|| a.cmp(b))
}

fn js_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    a.to_lowercase().cmp(&b.to_lowercase()).then_with(|| a.cmp(b))
}

/// Recherche sans accents, insensible à la casse.
pub fn norm(s: &str) -> String {
    fold_key(s)
}

// ---------- Formats ----------


fn fr_number(x: f64, decimals: usize) -> String {
    let t = format!("{x:.decimals$}");
    let t = if t.contains('.') { t.trim_end_matches('0').trim_end_matches('.').to_string() } else { t };
    t.replace('.', ",")
}

/// Nombre avec séparateur de milliers français (1 234 567).
pub fn fr_int(n: f64) -> String {
    let n = n.round() as i64;
    let s = n.abs().to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(c);
    }
    if n < 0 {
        format!("-{out}")
    } else {
        out
    }
}

/// Durée façon Steam : « 42 minutes », « 3,5 heures ».
pub fn fmt_duration(ms: f64) -> String {
    let min = (ms / 60000.0).round();
    if min < 1.0 {
        return "moins d’une minute".into();
    }
    if min < 60.0 {
        return format!("{} minute{}", min, if min > 1.0 { "s" } else { "" });
    }
    let h = min / 60.0;
    format!("{} heure{}", fr_number(h, if h < 10.0 { 1 } else { 0 }), if h >= 2.0 { "s" } else { "" })
}

const MONTHS: [&str; 12] =
    ["janvier", "février", "mars", "avril", "mai", "juin", "juillet", "août", "septembre", "octobre", "novembre", "décembre"];

pub fn fmt_day(ts: f64) -> String {
    if ts <= 0.0 {
        return "jamais".into();
    }
    let Some(then) = Local.timestamp_millis_opt(ts as i64).single() else { return "jamais".into() };
    let today = Local::now().date_naive();
    let diff = (today - then.date_naive()).num_days();
    match diff {
        0 => "aujourd’hui".into(),
        1 => "hier".into(),
        d if (2..7).contains(&d) => format!("il y a {d} jours"),
        d => {
            let m = MONTHS[then.month0() as usize];
            if d > 300 {
                format!("{} {} {}", then.day(), m, then.year())
            } else {
                format!("{} {}", then.day(), m)
            }
        }
    }
}

/// Taille lisible (o, Ko, Mo, Go), comme fmtSize du Shop.
pub fn fmt_size(n: f64) -> String {
    if !n.is_finite() {
        return String::new();
    }
    let units = ["o", "Ko", "Mo", "Go"];
    let mut n = n;
    let mut i = 0;
    while n >= 1024.0 && i < units.len() - 1 {
        n /= 1024.0;
        i += 1;
    }
    if n >= 10.0 || i == 0 {
        format!("{} {}", n.round(), units[i])
    } else {
        format!("{} {}", fr_number(n, 1), units[i])
    }
}

pub fn fmt_mo(bytes: f64) -> String {
    format!("{} Mo", format!("{:.1}", bytes / 1048576.0).replace('.', ","))
}

pub fn fmt_go(bytes: f64) -> String {
    if bytes >= 1073741824.0 {
        format!("{} Go", format!("{:.2}", bytes / 1073741824.0).replace('.', ","))
    } else {
        fmt_mo(bytes)
    }
}

/// Même nettoyage que le scan : sans (USA), [!], article remis devant.
pub fn clean_title(t: &str) -> String {
    use std::sync::OnceLock;
    static TAGS: OnceLock<regex::Regex> = OnceLock::new();
    static ART: OnceLock<regex::Regex> = OnceLock::new();
    let tags = TAGS.get_or_init(|| regex::Regex::new(r"\s*[\(\[][^\)\]]*[\)\]]").unwrap());
    let art = ART.get_or_init(|| regex::Regex::new(r"(?i)^(.+?),\s*(The|A|An|Le|La|Les)(\s+-\s+.+)?$").unwrap());
    let a = tags.replace_all(t, "").to_string();
    let a = art.replace(&a, "$2 $1$3").to_string();
    a.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// « 9201A570+0000D1F8+… » -> une paire par ligne (Action Replay DS / GBA), sinon un code par ligne.
pub fn fmt_cheat(code: &str) -> String {
    let parts: Vec<&str> = code.split('+').map(|s| s.trim()).filter(|s| !s.is_empty()).collect();
    let hex8 = |p: &str| p.len() == 8 && p.chars().all(|c| c.is_ascii_hexdigit());
    if parts.len() >= 2 && parts.len().is_multiple_of(2) && parts.iter().all(|p| hex8(p)) {
        return parts.chunks(2).map(|c| format!("{} {}", c[0], c[1])).collect::<Vec<_>>().join("\n");
    }
    parts.join("\n")
}

/// Comme lib/cheatinstall.js : clé d'un code (majuscules, sans séparateurs).
pub fn norm_code(code: &str) -> String {
    code.to_uppercase().chars().filter(|c| c.is_ascii_alphanumeric()).collect()
}

pub fn capital(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

pub fn plural(n: usize) -> &'static str {
    if n > 1 {
        "s"
    } else {
        ""
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats() {
        assert_eq!(fmt_duration(20_000.0), "moins d’une minute");
        assert_eq!(fmt_duration(42.0 * 60000.0), "42 minutes");
        assert_eq!(fmt_duration(210.0 * 60000.0), "3,5 heures");
        assert_eq!(fmt_size(512.0), "512 o");
        assert_eq!(fmt_size(1536.0), "1,5 Ko");
        assert_eq!(fmt_cheat("9201A570+0000D1F8"), "9201A570 0000D1F8");
        assert_eq!(clean_title("Legend of Zelda, The - A Link to the Past (USA)"), "The Legend of Zelda - A Link to the Past");
        assert_eq!(norm_code("abc-12 3"), "ABC123");
    }

    #[test]
    fn groupes_de_versions() {
        let cfg = Config::from_value(&json!({ "favorites": { "b": true }, "overrides": {} }));
        let mk = |p: &str, n: &str| Game::from_value(&json!({ "path": p, "file": p, "name": n, "system": "snes", "group": "snes|x", "groupTitle": "X" })).unwrap();
        let mut lib = Library { raw: vec![mk("b", "X (Europe)"), mk("a", "X (USA)")], games: vec![] };
        lib.decorate(&cfg);
        assert_eq!(lib.games.len(), 1);
        assert_eq!(lib.games[0].path, "a");
        assert_eq!(lib.games[0].name, "X");
        assert!(is_fav(&cfg, &lib.games[0]));
    }
}
