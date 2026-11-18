//! Identification des jeux : quel jeu est vraiment dans chaque fichier, et avec quelle certitude (port de lib/identify.js).
//!
//! Du plus sûr au moins sûr :
//!   1. choix de l'utilisateur (« Ce n'est pas le bon jeu ? »)               by: manual
//!   2. empreinte CRC32 / SHA-1 du contenu, dans les listes No-Intro / Redump by: crc
//!   3. code du jeu lu dans l'en-tête (GALE, SLUS-00708, id de titre Switch) by: serial | id
//!   4. nom de fichier (ou titre lu dans la ROM) identique à un titre officiel by: name
//!   5. nom ressemblant à un titre officiel : à vérifier                      by: guess
//!   6. rien                                                                  by: null
//!
//! Ce qu'on lit dans les fichiers (romid.rs) est gardé dans le cache (cache/romid.json), par fichier (taille + date) :
//! seuls les fichiers nouveaux ou modifiés sont relus. Le scan n'utilise que le cache ;
//! `prepare` lit les fichiers manquants (en parallèle) et télécharge les listes officielles, en tâche de fond.

use crate::gamedb::GameDb;
use crate::romid::{read_rom_info, RomInfo};
use crate::util::{mtime_ms, write_atomic};
use lr_base::titlematch::How;
use lr_base::{Game, OnProgress, Progress, Store};
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};

const VERSION: u32 = 1;

/// Méthode d'identification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum By {
    Manual,
    Crc,
    Serial,
    Id,
    Name,
    Guess,
}

/// Méthodes assez sûres pour remplacer le nom du fichier par le nom officiel.
pub const SURE: &[By] = &[By::Manual, By::Crc, By::Serial, By::Id, By::Name];

pub fn is_sure_by(by: Option<By>) -> bool {
    by.is_some_and(|b| SURE.contains(&b))
}

/// { title, by, how? } d'un jeu (`by` = None : rien trouvé).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Identity {
    pub title: Option<String>,
    pub by: Option<By>,
    #[serde(default, skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub how: Option<How>,
}

impl Identity {
    fn new(title: Option<String>, by: Option<By>) -> Self {
        Self { title, by, how: None }
    }
    /// Titre sûr (pas une simple ressemblance de nom).
    pub fn is_sure(&self) -> bool {
        is_sure_by(self.by) && self.title.as_deref().is_some_and(|t| !t.is_empty())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheEntry {
    size: u64,
    mtime: i64,
    system: String,
    #[serde(default)]
    info: RomInfo,
}

#[derive(Debug, Serialize, Deserialize)]
struct Cache {
    v: u32,
    files: HashMap<String, CacheEntry>,
}

/// Lecture du contenu d'une ROM (remplaçable dans les tests).
pub type ReadInfo = Arc<dyn Fn(&Path, &str) -> RomInfo + Send + Sync>;

pub struct Identifier {
    store: Store,
    file: PathBuf,
    cache_dir: PathBuf,
    gamedb: Arc<GameDb>,
    read_info: ReadInfo,
    cache: RwLock<Cache>,
    dirty: AtomicBool,
    save_lock: Mutex<()>,
}

fn stamp(p: &str) -> Option<(u64, i64)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), mtime_ms(&m)?))
}

impl Identifier {
    pub fn new(store: Store, cache_dir: impl Into<PathBuf>, gamedb: Arc<GameDb>) -> Self {
        Self::with_reader(store, cache_dir, gamedb, Arc::new(read_rom_info))
    }

    pub fn with_reader(store: Store, cache_dir: impl Into<PathBuf>, gamedb: Arc<GameDb>, read_info: ReadInfo) -> Self {
        let cache_dir = cache_dir.into();
        let file = cache_dir.join("romid.json");
        let cache = crate::util::read_json::<Cache>(&file).filter(|c| c.v == VERSION).unwrap_or(Cache { v: VERSION, files: HashMap::new() });
        Self { store, file, cache_dir, gamedb, read_info, cache: RwLock::new(cache), dirty: AtomicBool::new(false), save_lock: Mutex::new(()) }
    }

    fn save(&self) {
        let _g = self.save_lock.lock().unwrap();
        // Remis à zéro AVANT la copie : un ajout fait pendant l'écriture relèvera l'indicateur et sera écrit au prochain tour
        if !self.dirty.swap(false, Ordering::SeqCst) {
            return;
        }
        let text = {
            let c = self.cache.read().unwrap();
            serde_json::to_vec(&*c).unwrap_or_default()
        };
        let _ = std::fs::create_dir_all(&self.cache_dir);
        // disque plein, droits : on réessaiera au prochain enregistrement
        if write_atomic(&self.file, &text).is_err() {
            self.dirty.store(true, Ordering::SeqCst);
        }
    }

    /// Choix faits à la main (`config.identity` : chemin -> titre, '' = aucun).
    fn manual(&self) -> Map<String, Value> {
        self.store.get::<Map<String, Value>>("identity").unwrap_or_default()
    }

    /// Ce qu'on sait du contenu du fichier, s'il n'a pas changé depuis la dernière lecture.
    fn info_of(&self, game: &Game) -> Option<RomInfo> {
        let (size, mtime, info) = {
            let c = self.cache.read().unwrap();
            let e = c.files.get(&game.path)?;
            if e.system != game.system {
                return None;
            }
            (e.size, e.mtime, e.info.clone())
        };
        let (s, m) = stamp(&game.path)?;
        (s == size && m == mtime).then_some(info)
    }

    fn identity_with(&self, manual: &Map<String, Value>, game: &Game) -> Option<Identity> {
        if let Some(m) = manual.get(&game.path) {
            let t = m.as_str().filter(|t| !t.is_empty()).map(str::to_string);
            return Some(Identity::new(t, Some(By::Manual)));
        }
        let db = self.gamedb.get(&game.system)?;
        let info = self.info_of(game).unwrap_or_default();
        let found = |t: Option<String>, by: By| t.map(|t| Identity::new(Some(t), Some(by)));
        let by_content = found(
            db.by_crc(info.crc.as_deref()).or_else(|| db.by_crc(info.crc_alt.as_deref())).or_else(|| db.by_sha1(info.sha1.as_deref())),
            By::Crc,
        )
        .or_else(|| found(db.by_serial(info.serial.as_deref()), By::Serial))
        .or_else(|| found(db.by_id(info.title_id.as_deref()).or_else(|| db.by_short(info.short_name.as_deref())), By::Id));
        if by_content.is_some() {
            return by_content;
        }
        if game.system == "arcade" {
            return Some(Identity::new(None, None)); // nom court inconnu : pas de recherche par nom
        }
        // Nom : exact d'après le nom du fichier, celui dans l'archive ou un titre lu dans la ROM ; sinon ressemblant
        let file_names: Vec<String> = [game.lookup.clone(), info.inner.clone(), Some(game.base.clone())].into_iter().flatten().filter(|s| !s.is_empty()).collect();
        let mut all = file_names.clone();
        all.extend(info.hints.iter().cloned());
        if let Some(exact) = db.match_name(&all, &[], false) {
            return Some(Identity::new(Some(exact.title), Some(By::Name)));
        }
        Some(match db.match_name(&file_names, &[], true) {
            Some(g) => Identity { title: Some(g.title), by: Some(By::Guess), how: Some(g.how) },
            None => Identity::new(None, None),
        })
    }

    /// { title, by } du jeu (voir l'en-tête), ou None si la liste de sa console n'est pas encore là.
    pub fn identity_of(&self, game: &Game) -> Option<Identity> {
        self.identity_with(&self.manual(), game)
    }

    /// Fonction pour `ScanOptions::identify` : les choix manuels sont lus une seule fois pour tout le scan.
    pub fn for_scan(&self) -> impl Fn(&Game) -> Option<Identity> + Sync + '_ {
        let manual = self.manual();
        move |g| self.identity_with(&manual, g)
    }

    pub fn is_sure(id: Option<&Identity>) -> bool {
        id.is_some_and(Identity::is_sure)
    }

    fn missing<'a>(&self, games: &'a [Game]) -> Vec<&'a Game> {
        let manual = self.manual();
        games.par_iter().filter(|g| !manual.contains_key(&g.path) && self.info_of(g).is_none()).collect()
    }

    fn stale_systems(&self, games: &[Game]) -> Vec<String> {
        let mut seen = HashSet::new();
        games.iter().filter(|g| seen.insert(g.system.clone())).map(|g| g.system.clone()).filter(|s| self.gamedb.stale(s)).collect()
    }

    /// Reste-t-il des fichiers à lire ou des listes à télécharger ?
    pub fn needs_work(&self, games: &[Game]) -> bool {
        !self.stale_systems(games).is_empty() || !self.missing(games).is_empty()
    }

    /// Lit les fichiers pas encore vus et télécharge les listes manquantes (bloquant : à lancer dans un thread).
    /// Progression : `Progress { id: "identify", stage: "identification", ratio, message: "fait/total" }`.
    /// Renvoie true si de nouvelles informations sont arrivées.
    pub fn prepare(&self, games: &[Game], on_progress: OnProgress) -> bool {
        let systems = self.stale_systems(games);
        let todo = self.missing(games);
        let total = systems.len() + todo.len();
        let done = AtomicUsize::new(0);
        let changed = AtomicBool::new(false);
        let tick = || {
            let d = done.fetch_add(1, Ordering::SeqCst) + 1;
            on_progress(Progress {
                id: "identify".into(),
                stage: "identification".into(),
                ratio: Some(if total == 0 { 1.0 } else { d as f64 / total as f64 }),
                message: format!("{}/{total}", d.min(total)),
            });
            d
        };
        for s in &systems {
            let before = self.gamedb.get(s);
            let db = self.gamedb.ensure(s);
            let same = match (&before, &db) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            };
            if db.is_some() && !same {
                changed.store(true, Ordering::SeqCst);
            }
            tick();
        }
        todo.par_iter().for_each(|g| {
            if let Some((size, mtime)) = stamp(&g.path) {
                let info = (self.read_info)(Path::new(&g.path), &g.system);
                self.cache.write().unwrap().files.insert(g.path.clone(), CacheEntry { size, mtime, system: g.system.clone(), info });
                self.dirty.store(true, Ordering::SeqCst);
                changed.store(true, Ordering::SeqCst);
            }
            if tick().is_multiple_of(25) {
                self.save();
            }
        });
        // Fichiers supprimés ou déplacés : on oublie ce qu'on en savait
        let live: HashSet<&str> = games.iter().map(|g| g.path.as_str()).collect();
        {
            let mut c = self.cache.write().unwrap();
            let before = c.files.len();
            c.files.retain(|p, _| live.contains(p.as_str()) || Path::new(p).exists());
            if c.files.len() != before {
                self.dirty.store(true, Ordering::SeqCst);
            }
        }
        self.save();
        changed.load(Ordering::SeqCst)
    }

    /// Titre choisi à la main ; Some("") = « aucun de ceux-là » (le nom du fichier reste) ; None = détection automatique.
    pub fn choose(&self, game_path: &str, title: Option<&str>) {
        let mut identity = self.manual();
        match title {
            None => {
                identity.remove(game_path);
            }
            Some(t) => {
                identity.insert(game_path.to_string(), json!(t));
            }
        }
        self.store.update(json!({ "identity": identity }));
    }

    /// Titres officiels d'une console pour une recherche (vide si sa liste n'est pas téléchargée).
    pub fn search(&self, system: &str, query: &str) -> Vec<String> {
        self.gamedb.get(system).map(|db| db.search(query, 40)).unwrap_or_default()
    }

    /// Écrit le cache maintenant (à la fermeture).
    pub fn flush(&self) {
        self.save();
    }
}
