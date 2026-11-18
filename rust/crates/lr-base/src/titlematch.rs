//! Comparaison de titres de jeux, partagée par tout le launcher (port de lib/titlematch.js).
//!
//!   title_key("Legend of Zelda, The - A Link to the Past (USA)") -> « legend of zelda link to past »
//!   candidate_keys(nom de ROM) : clés à essayer, de la plus fidèle à la plus nettoyée
//!   TitleIndex::new(entrées) : recherche d'un nom dans une liste de titres, exacte puis approchée

use regex::Regex;
use std::collections::{HashMap, HashSet};
use std::sync::{LazyLock, OnceLock};
use unicode_normalization::UnicodeNormalization;

fn roman(w: &str) -> Option<&'static str> {
    Some(match w {
        "ii" => "2",
        "iii" => "3",
        "iv" => "4",
        "v" => "5",
        "vi" => "6",
        "vii" => "7",
        "viii" => "8",
        "ix" => "9",
        "xi" => "11",
        "xii" => "12",
        "xiii" => "13",
        "xiv" => "14",
        "xv" => "15",
        _ => return None,
    })
}
const STOP: &[&str] = &["the", "and", "a", "an"];

static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[\(\[][^\)\]]*[\)\]]").unwrap());
static NON_ALNUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
static NOISE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?i)\bv\d+(?:\.\d+)+\b|\bv\d{3,}\b",
        r"(?i)\bincl\.?\s.*?\b(?:dlcs?|updates?|upd)\b",
        r"(?i)\b(?:eur|usa|jpn|pal|ntsc|multi\d*)\b",
        r"(?i)\b(?:super)?(?:xci|nsp|nsz|xcz)\b",
        r"(?i)\b(?:rom|update|dlcs?)\b",
    ]
    .iter()
    .map(|s| Regex::new(s).unwrap())
    .collect()
});
static SIGNATURE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(.*\S)\s+-\s+([^-]+)$").unwrap());

/// Retire les étiquettes « (USA) », « [!] ».
pub fn strip_tags(s: &str) -> String {
    TAGS.replace_all(s, " ").into_owned()
}

/// Retire les accents (NFD puis suppression des diacritiques U+0300–U+036F).
pub fn deaccent(s: &str) -> String {
    s.nfd().filter(|c| !('\u{0300}'..='\u{036f}').contains(c)).collect()
}

/// Clé de comparaison d'un titre : sans étiquettes (USA) [!], accents, ponctuation, articles ; chiffres romains en chiffres.
pub fn title_key(name: &str) -> String {
    let s = deaccent(&strip_tags(name)).to_lowercase();
    let s: String = s.chars().filter(|c| !matches!(c, '\'' | '’' | '`' | '´')).collect();
    let s = NON_ALNUM.replace_all(&s, " ");
    s.split(' ')
        .filter(|w| !w.is_empty() && !STOP.contains(w))
        .map(|w| roman(w).unwrap_or(w))
        .collect::<Vec<_>>()
        .join(" ")
}

fn denoise(s: &str) -> String {
    NOISE.iter().fold(s.to_string(), |acc, re| re.replace_all(&acc, " ").into_owned())
}

/// Clés à essayer pour une ROM, de la plus fidèle à la plus nettoyée :
/// nom complet, sans le bruit, puis sans la signature finale (« Jeu - ROM Hélio ») quand elle fait au plus 2 mots.
pub fn candidate_keys(base: &str) -> Vec<String> {
    let tagless = strip_tags(base);
    let mut out = vec![title_key(base), title_key(&denoise(&tagless))];
    if let Some(m) = SIGNATURE.captures(&tagless) {
        if m[2].split_whitespace().count() <= 2 {
            out.push(title_key(&denoise(&m[1])));
        }
    }
    let mut seen = HashSet::new();
    out.into_iter().filter(|k| !k.is_empty() && seen.insert(k.clone())).collect()
}

static EXT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.\w{2,4}$").unwrap());
static PARTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+-\s+|[_:–]\s*").unwrap());

/// Sigles d'un titre : « The Legend of Zelda_ Breath of the Wild » -> tloz, lozbotw, botw…
pub fn acronyms_of(title: &str) -> HashSet<String> {
    let t = strip_tags(&EXT.replace(title, ""));
    let mut parts = vec![t.clone()];
    parts.extend(PARTS.split(&t).map(str::to_string));
    let ini = |ws: &[&str]| -> String {
        ws.iter()
            .map(|w| if w.chars().all(|c| c.is_ascii_digit()) { w.to_string() } else { w.chars().next().unwrap().to_string() })
            .collect()
    };
    let mut set = HashSet::new();
    for p in parts {
        let lower: String = deaccent(&p).to_lowercase().chars().filter(|c| !matches!(c, '\'' | '’' | '.')).collect();
        let words: Vec<&str> = NON_ALNUM.split(&lower).filter(|w| !w.is_empty()).collect();
        if words.len() >= 2 {
            set.insert(ini(&words));
        }
        let no_article: Vec<&str> = words.iter().copied().filter(|w| !STOP.contains(w)).collect();
        if no_article.len() >= 2 {
            set.insert(ini(&no_article));
        }
    }
    set
}

struct Bigrams {
    map: HashMap<(char, char), usize>,
    size: usize,
}
fn bigrams(s: &str) -> Bigrams {
    let t: Vec<char> = s.chars().filter(|c| *c != ' ').collect();
    let mut map = HashMap::new();
    for w in t.windows(2) {
        *map.entry((w[0], w[1])).or_insert(0) += 1;
    }
    Bigrams { map, size: t.len().saturating_sub(1) }
}
fn dice(a: &Bigrams, b: &Bigrams) -> f64 {
    if a.size == 0 || b.size == 0 {
        return 0.0;
    }
    let common: usize = a.map.iter().map(|(g, n)| (*n).min(*b.map.get(g).unwrap_or(&0))).sum();
    2.0 * common as f64 / (a.size + b.size) as f64
}
const FUZZY_MIN: f64 = 0.86;
/// Numéros d'un titre : « Donkey Kong Country 2 » n'est jamais « Donkey Kong Country ».
fn numbers(key: &str) -> String {
    let mut v: Vec<&str> = key.split(' ').filter(|w| w.chars().any(|c| c.is_ascii_digit())).collect();
    v.sort();
    v.join(" ")
}

/// Une entrée de l'index : `key` = title_key du titre ; `label` = titre lisible (sert aux sigles) ; `value` = ce qu'on renvoie.
pub struct TitleEntry<V> {
    pub key: String,
    pub label: Option<String>,
    pub value: V,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum How {
    Exact,
    Fuzzy,
    Partial,
    Prefix,
    Acronym,
}

#[derive(Debug, Clone)]
pub struct Hit<'a, V> {
    pub key: &'a str,
    pub value: &'a V,
    pub how: How,
}

/// Index de recherche sur une liste de titres, rangées par priorité (à égalité, la première gagne).
/// Une clé déjà vue garde sa première valeur.
pub struct TitleIndex<V> {
    keys: Vec<String>,
    by_key: HashMap<String, (V, String)>,
    grams: OnceLock<Vec<(Bigrams, String)>>,
    words: OnceLock<Vec<HashSet<String>>>,
    flat: OnceLock<HashMap<String, usize>>,
    acronyms: OnceLock<Vec<HashSet<String>>>,
}

static ACRO_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9]{3,6}$").unwrap());

impl<V> TitleIndex<V> {
    pub fn new(entries: impl IntoIterator<Item = TitleEntry<V>>) -> Self {
        let mut keys = Vec::new();
        let mut by_key = HashMap::new();
        for e in entries {
            if e.key.is_empty() || by_key.contains_key(&e.key) {
                continue;
            }
            keys.push(e.key.clone());
            let label = e.label.unwrap_or_else(|| e.key.clone());
            by_key.insert(e.key, (e.value, label));
        }
        Self { keys, by_key, grams: OnceLock::new(), words: OnceLock::new(), flat: OnceLock::new(), acronyms: OnceLock::new() }
    }

    pub fn len(&self) -> usize {
        self.keys.len()
    }
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
    pub fn has(&self, key: &str) -> bool {
        self.by_key.contains_key(key)
    }
    pub fn get(&self, key: &str) -> Option<&V> {
        self.by_key.get(key).map(|(v, _)| v)
    }

    fn hit(&self, i: usize, how: How) -> Hit<'_, V> {
        let k = &self.keys[i];
        Hit { key: k, value: &self.by_key[k].0, how }
    }
    fn idx(&self, k: &str) -> usize {
        self.keys.iter().position(|x| x == k).unwrap()
    }

    // Très ressemblant (faute de frappe, mot collé)
    fn fuzzy(&self, key: &str) -> Option<usize> {
        let grams = self.grams.get_or_init(|| self.keys.iter().map(|k| (bigrams(k), numbers(k))).collect());
        let g = bigrams(key);
        let num = numbers(key);
        let mut best = None;
        let mut score = 0.0;
        for (i, (kg, kn)) in grams.iter().enumerate() {
            if *kn != num {
                continue;
            }
            let (a, b) = (kg.size as f64, g.size as f64);
            if (a - b).abs() > a.max(b) * 0.3 {
                continue;
            }
            let s = dice(&g, kg);
            if s > score {
                score = s;
                best = Some(i);
            }
        }
        if score >= FUZZY_MIN { best } else { None }
    }

    // Nom abrégé : tous les mots de la ROM figurent dans le titre, avec 1 à 3 mots en plus ; ex æquo = trop ambigu.
    fn partial(&self, key: &str) -> Option<usize> {
        let ws: Vec<&str> = key.split(' ').collect();
        if ws.len() < 2 {
            return None;
        }
        let words = self.words.get_or_init(|| self.keys.iter().map(|k| k.split(' ').map(str::to_string).collect()).collect());
        let mut best = None;
        let mut extra = usize::MAX;
        let mut tie = false;
        for (i, set) in words.iter().enumerate() {
            let more = set.len() as isize - ws.len() as isize;
            if !(1..=3).contains(&more) || more as usize > extra || !ws.iter().all(|w| set.contains(*w)) {
                continue;
            }
            if more as usize == extra {
                tie = true;
            } else {
                best = Some(i);
                extra = more as usize;
                tie = false;
            }
        }
        if tie { None } else { best }
    }

    // Début de titre. Le premier de la liste l'emporte.
    fn prefix(&self, key: &str) -> Option<usize> {
        if key.split(' ').count() < 2 {
            return None;
        }
        let p = format!("{key} ");
        self.keys.iter().position(|k| k.starts_with(&p))
    }

    // Mots collés : « leafgreen » = « leaf green » (la première clé gagne)
    fn glued(&self, key: &str) -> Option<usize> {
        let flat = self.flat.get_or_init(|| {
            let mut m = HashMap::new();
            for (i, k) in self.keys.iter().enumerate() {
                m.entry(k.replace(' ', "")).or_insert(i);
            }
            m
        });
        flat.get(&key.replace(' ', "")).copied()
    }

    // Sigle : « ssbu » -> Super Smash Bros. Ultimate
    fn acronym(&self, key: &str) -> Option<usize> {
        if !ACRO_RE.is_match(key) || !key.chars().any(|c| c.is_ascii_lowercase()) {
            return None;
        }
        let acr = self.acronyms.get_or_init(|| self.keys.iter().map(|k| acronyms_of(&self.by_key[k].1)).collect());
        acr.iter().position(|s| s.contains(key))
    }

    /// Clé exacte (ou mots collés) d'un des noms donnés.
    pub fn exact<S: AsRef<str>>(&self, names: &[S]) -> Option<Hit<'_, V>> {
        for n in names {
            for k in candidate_keys(n.as_ref()) {
                if self.has(&k) {
                    return Some(self.hit(self.idx(&k), How::Exact));
                }
                if let Some(g) = self.glued(&k) {
                    return Some(self.hit(g, How::Exact));
                }
            }
        }
        None
    }

    /// Meilleur titre pour un nom de ROM : exact, sinon approché. `names` essayés dans l'ordre.
    pub fn find<S: AsRef<str>>(&self, names: &[S]) -> Option<Hit<'_, V>> {
        let list: Vec<&str> = names.iter().map(|s| s.as_ref()).filter(|s| !s.is_empty()).collect();
        if let Some(h) = self.exact(&list) {
            return Some(h);
        }
        for n in &list {
            let ks = candidate_keys(n);
            for k in &ks {
                if let Some(i) = self.fuzzy(k) {
                    return Some(self.hit(i, How::Fuzzy));
                }
                if let Some(i) = self.partial(k) {
                    return Some(self.hit(i, How::Partial));
                }
                if let Some(i) = self.prefix(k) {
                    return Some(self.hit(i, How::Prefix));
                }
            }
            for k in &ks {
                if let Some(i) = self.acronym(k) {
                    return Some(self.hit(i, How::Acronym));
                }
            }
        }
        None
    }

    /// Recherche libre (fenêtre « Ce n'est pas le bon jeu ? ») : titres qui contiennent tous les mots, les plus proches d'abord.
    pub fn search(&self, query: &str, limit: usize) -> Vec<(&str, &V)> {
        let q = title_key(query);
        if q.is_empty() {
            return vec![];
        }
        let ws: Vec<&str> = q.split(' ').collect();
        let mut out: Vec<(f64, usize)> = Vec::new();
        for (i, k) in self.keys.iter().enumerate() {
            let kw: Vec<&str> = k.split(' ').collect();
            if !ws.iter().all(|w| kw.iter().any(|x| x.starts_with(w))) {
                continue;
            }
            let base = if *k == q { 0.0 } else if k.starts_with(&q) { 1.0 } else { 2.0 };
            out.push((base + (kw.len() as f64 - ws.len() as f64) * 0.01, i));
        }
        if out.is_empty() {
            if let Some(f) = self.fuzzy(&q) {
                out.push((3.0, f));
            }
        }
        out.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        out.into_iter().take(limit).map(|(_, i)| (self.keys[i].as_str(), &self.by_key[&self.keys[i]].0)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idx(titles: &[&str]) -> TitleIndex<String> {
        TitleIndex::new(titles.iter().map(|t| TitleEntry { key: title_key(t), label: Some(t.to_string()), value: t.to_string() }))
    }

    #[test]
    fn keys() {
        assert_eq!(title_key("Legend of Zelda, The - A Link to the Past (USA)"), "legend of zelda link to past");
        assert_eq!(title_key("Final Fantasy VII (Disc 1)"), "final fantasy 7");
        assert_eq!(title_key("Pokémon Émeraude"), "pokemon emeraude");
        assert_eq!(title_key("Mega Man X"), "mega man x");
    }

    #[test]
    fn candidates() {
        let k = candidate_keys("Mario Kart 8 Deluxe v1.7.1 incl. 2 DLCs [NSP]");
        assert_eq!(k.last().unwrap(), "mario kart 8 deluxe");
    }

    #[test]
    fn matching() {
        let i = idx(&["Pokemon - Red Version (USA)", "Super Smash Bros. Ultimate", "Donkey Kong Country", "Pokemon LeafGreen"]);
        assert_eq!(i.find(&["Pokemon Red"]).unwrap().how, How::Partial);
        assert_eq!(*i.find(&["ssbu"]).unwrap().value, "Super Smash Bros. Ultimate");
        assert!(i.find(&["Donkey Kong Country 2"]).is_none());
        assert_eq!(i.find(&["Pokemon Leaf Green"]).unwrap().how, How::Exact);
        assert_eq!(i.search("smash", 10).len(), 1);
    }
}
