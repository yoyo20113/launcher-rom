//! Scan des dossiers de ROMs -> liste de jeux { path, name, system, cover… } (port de lib/scanner.js).
//!
//!   scan_library(dossiers, options) -> ScanResult { games, unknown, missing_folders }
//!   system_from_path(segments)      console d'après les noms de dossiers
//!   clean_name(base)                « Legend of Zelda, The - A Link to the Past (USA) » -> « The Legend of Zelda - A Link to the Past »
//!
//! Les dossiers sont parcourus en parallèle (rayon) ; l'ordre du résultat est le même qu'un parcours
//! séquentiel (dossier, puis ses sous-dossiers dans l'ordre), avant le tri final par nom.

use crate::coverdb::CoverDb;
use crate::identify::{is_sure_by, Identity};
use crate::romid::{sniff_system, wiiu_longnames};
use crate::util::{extname, join, locale_cmp, path_to_file_url, stem};
use lr_base::systems::{by_id, SYSTEMS};
use lr_base::Game;
use rayon::prelude::*;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;

// Formats partagés dont le contenu dit la console (GameCube / Wii / PS1 / PS2 / PSP)
const SNIFF_EXT: &[&str] = &[".iso", ".bin", ".img", ".cso", ".ciso", ".rvz", ".gcz", ".wbfs", ".cue", ".m3u", ".pbp"];
const IMAGE_EXT: &[&str] = &[".png", ".jpg", ".jpeg", ".webp"];
const MAX_DEPTH: usize = 6;
// Fichiers "pistes" qui ne sont pas des jeux quand un index (.cue/.gdi/.m3u) est présent
const TRACK_EXT: &[&str] = &[".bin", ".img", ".raw"];
const INDEX_EXT: &[&str] = &[".cue", ".gdi", ".m3u", ".ccd"];
// Disques d'un jeu multi-CD quand une playlist .m3u est présente
const M3U_PARTS: &[&str] = &[".cue", ".chd", ".ccd"];
const NOT_UNKNOWN: &[&str] = &[".txt", ".nfo", ".dat", ".xml", ".sav", ".srm", ".state", ".ini", ".cfg"];

/// Entrée `config.romFolders[]` : `system` = "auto" (ou absent) ou id de console.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RomFolder {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
}

impl RomFolder {
    pub fn auto(path: impl Into<String>) -> Self {
        Self { path: path.into(), system: Some("auto".into()) }
    }
    pub fn forced(path: impl Into<String>, system: &str) -> Self {
        Self { path: path.into(), system: Some(system.into()) }
    }
    /// Console imposée (None = « auto »).
    pub fn forced_system(&self) -> Option<&str> {
        self.system.as_deref().filter(|s| !s.is_empty() && *s != "auto")
    }
}

/// Fonction d'identification : (jeu) -> { title, by } ou None (voir identify.rs).
pub type IdentifyFn<'a> = &'a (dyn Fn(&Game) -> Option<Identity> + Sync);

/// Options du scan : base de jaquettes (None = aucune), identification (None = noms de fichiers seulement).
#[derive(Default, Clone, Copy)]
pub struct ScanOptions<'a> {
    pub cover_db: Option<&'a CoverDb>,
    pub identify: Option<IdentifyFn<'a>>,
}

/// Résultat du scan (`{ games, unknown, missingFolders }` en JS).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanResult {
    pub games: Vec<Game>,
    pub unknown: Vec<String>,
    pub missing_folders: Vec<String>,
}

// extension -> systèmes qui la revendiquent sans ambiguïté
static UNIQUE_EXT: LazyLock<HashMap<&'static str, Vec<&'static str>>> = LazyLock::new(|| {
    let mut m: HashMap<&str, Vec<&str>> = HashMap::new();
    for s in SYSTEMS {
        for e in s.ext {
            m.entry(e).or_default().push(s.id);
        }
    }
    m
});

/// Consoles qui revendiquent une extension sans ambiguïté.
pub(crate) fn unique_ext(ext: &str) -> Option<&'static Vec<&'static str>> {
    UNIQUE_EXT.get(ext)
}

static SEPS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[_\-.]+").unwrap());
static SPACES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

fn normalize(s: &str) -> String {
    let s = s.to_lowercase();
    let s = SEPS.replace_all(&s, " ");
    SPACES.replace_all(&s, " ").trim().to_string()
}

/// Cherche une console d'après les noms de dossiers du chemin (du plus proche au plus lointain).
pub fn system_from_path<S: AsRef<str>>(segments: &[S]) -> Option<&'static str> {
    for seg in segments.iter().rev() {
        let seg = normalize(seg.as_ref());
        for s in SYSTEMS {
            if s.id == seg || s.aliases.contains(&seg.as_str()) {
                return Some(s.id);
            }
        }
    }
    None
}

/// La console accepte-t-elle cette extension (propre ou partagée) ?
pub fn accepts(system: &str, ext: &str) -> bool {
    by_id(system).is_some_and(|s| s.ext.contains(&ext) || s.shared.contains(&ext))
}

static TAGS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*[\(\[][^\)\]]*[\)\]]").unwrap());
static ARTICLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(.+?),\s*(The|A|An|Le|La|Les)(\s+-\s+.+)?$").unwrap());
static TAG_LIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\(\[][^\)\]]*[\)\]]").unwrap());

/// Retire les tags (USA), [!], (Rev 1)... pour un nom propre.
/// « Legend of Zelda, The - A Link to the Past (USA) » -> « The Legend of Zelda - A Link to the Past »
pub fn clean_name(base: &str) -> String {
    let s = TAGS.replace_all(base, "");
    let s = s.replace('_', " ");
    let s = ARTICLE.replace(&s, "${2} ${1}${3}");
    let s = SPACES.replace_all(&s, " ");
    let s = s.trim();
    if s.is_empty() {
        base.to_string()
    } else {
        s.to_string()
    }
}

// Jeu Wii U décompressé (<jeu>/code/U-King.rpx) : le vrai titre est dans <jeu>/meta/meta.xml
fn wiiu_title(code_dir: &str) -> Option<String> {
    let xml = std::fs::read_to_string(Path::new(code_dir).join("..").join("meta").join("meta.xml")).ok()?;
    wiiu_longnames(&xml).into_iter().flatten().find(|t| !t.is_empty())
}

struct Found {
    game: Game,
    ident: Option<Identity>,
}

/// Ce qu'un dossier (et ses sous-dossiers) contient, dans l'ordre du parcours.
#[derive(Default)]
struct DirScan {
    games: Vec<Game>,
    unknown: Vec<String>,
    images: Vec<(String, String)>,
}

fn walk(dir: &str, segments: &[String], depth: usize, root: &str, forced: Option<&str>) -> DirScan {
    let mut out = DirScan::default();
    let Ok(rd) = std::fs::read_dir(dir) else { return out };
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if ft.is_file() {
            files.push(name);
        } else if ft.is_dir() {
            dirs.push(name);
        }
    }
    let exts: HashSet<String> = files.iter().map(|f| extname(f).to_lowercase()).collect();
    let has_index = INDEX_EXT.iter().any(|e| exts.contains(*e));
    let has_m3u = exts.contains(".m3u");
    let from_path = if forced.is_none() { system_from_path(segments) } else { None };
    let dir_lower = dir.to_lowercase();

    for file in &files {
        let ext = extname(file).to_lowercase();
        let ext = ext.as_str();
        let base = stem(file).to_string();
        let full = join(dir, file);
        if IMAGE_EXT.contains(&ext) {
            out.images.push((format!("{dir_lower}|{}", base.to_lowercase()), full));
            continue;
        }
        // Pistes d'un jeu multi-fichiers : on ne garde que l'index
        if (has_index && TRACK_EXT.contains(&ext)) || (has_m3u && M3U_PARTS.contains(&ext)) {
            continue;
        }
        let system: Option<String> = if let Some(f) = forced {
            accepts(f, ext).then(|| f.to_string())
        } else if let Some(p) = from_path.filter(|p| accepts(p, ext)) {
            Some(p.to_string())
        } else if let Some(u) = UNIQUE_EXT.get(ext).filter(|u| u.len() == 1) {
            Some(u[0].to_string())
        } else if SNIFF_EXT.contains(&ext) {
            sniff_system(Path::new(&full)).filter(|s| accepts(s, ext))
        } else {
            None
        };
        let Some(system) = system else {
            if !ext.is_empty() && !NOT_UNKNOWN.contains(&ext) {
                out.unknown.push(full);
            }
            continue;
        };
        let title = if ext == ".rpx" { wiiu_title(dir) } else { None };
        out.games.push(Game {
            path: full,
            name: title.clone().unwrap_or_else(|| clean_name(&base)),
            system,
            file: file.clone(),
            base,
            root: root.to_string(),
            dir: dir.to_string(),
            lookup: title,
            extra: Default::default(),
        });
    }

    if depth >= MAX_DEPTH {
        return out;
    }
    let subs: Vec<DirScan> = dirs
        .par_iter()
        .map(|name| {
            let mut seg = segments.to_vec();
            seg.push(name.clone());
            walk(&join(dir, name), &seg, depth + 1, root, forced)
        })
        .collect();
    for s in subs {
        out.games.extend(s.games);
        out.unknown.extend(s.unknown);
        out.images.extend(s.images);
    }
    out
}

// Deux jeux de la même console qui ont le même nom (USA / Europe, Rev 1...) : on ajoute ce qui les distingue
// (étiquettes du nom officiel si le jeu est identifié et seul de sa version, sinon du nom de fichier :
// un original et son hack ont le même nom officiel, c'est le nom du fichier qui les distingue)
fn disambiguate(games: &mut [Found]) {
    let mut order: Vec<String> = Vec::new();
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, g) in games.iter().enumerate() {
        let key = format!("{}|{}", g.game.system, g.game.name.to_lowercase());
        groups.entry(key.clone()).or_insert_with(|| {
            order.push(key.clone());
            vec![]
        });
        groups.get_mut(&key).unwrap().push(i);
    }
    let official = |f: &Found| -> Option<String> {
        let id = f.ident.as_ref()?;
        (is_sure_by(id.by) && id.title.as_deref().is_some_and(|t| !t.is_empty())).then(|| id.title.clone().unwrap())
    };
    for key in order {
        let group = &groups[&key];
        if group.len() < 2 {
            continue;
        }
        let mut count: HashMap<String, usize> = HashMap::new();
        for &i in group {
            if let Some(o) = official(&games[i]) {
                *count.entry(o).or_default() += 1;
            }
        }
        for &i in group {
            let source = match official(&games[i]) {
                Some(o) if count[&o] == 1 => o,
                _ => games[i].game.base.clone(),
            };
            let tags: Vec<String> = TAG_LIST
                .find_iter(&source)
                .map(|m| {
                    let t = m.as_str();
                    t[1..t.len() - 1].to_string()
                })
                .filter(|t| t != "!")
                .collect();
            let g = &mut games[i].game;
            // Versions d'un même jeu : l'interface les regroupe et demande laquelle lancer
            let label = if tags.is_empty() { g.file.clone() } else { tags.join(", ") };
            g.extra.insert("group".into(), json!(key));
            g.extra.insert("groupTitle".into(), json!(g.name));
            g.extra.insert("versionLabel".into(), json!(label));
            if !tags.is_empty() {
                g.name = format!("{} ({})", g.name, tags.join(", "));
            }
        }
    }
}

fn finish(f: &mut Found, images: &HashMap<String, String>, opts: &ScanOptions) {
    let id = opts.identify.and_then(|ident| ident(&f.game));
    let g = &mut f.game;
    if let Some(id) = &id {
        g.extra.insert("ident".into(), json!({ "by": id.by, "title": id.title }));
    }
    let sure = id.as_ref().is_some_and(|i| i.title.as_deref().is_some_and(|t| !t.is_empty()) && is_sure_by(i.by));
    if sure && g.lookup.is_none() {
        g.name = clean_name(id.as_ref().unwrap().title.as_deref().unwrap());
    }
    // Jaquettes : <dossier>/<nom>.png, <dossier>/covers/<nom>.png, <racine>/covers/<nom>.png,
    // sinon la base de jaquettes : d'après le titre officiel si le jeu est identifié, sinon d'après le nom de la ROM
    let b = g.base.to_lowercase();
    let covers = join(&g.root, "covers");
    let candidates = [g.dir.clone(), join(&g.dir, "covers"), covers.clone(), join(&covers, &g.system)];
    let mut cover = candidates.iter().find_map(|d| images.get(&format!("{}|{b}", d.to_lowercase()))).map(|p| path_to_file_url(p));
    if cover.is_none() {
        if let Some(db) = opts.cover_db {
            // Switch / arcade : l'identifiant dans le nom (nom court) est le plus sûr
            let by_id = match g.system.as_str() {
                "arcade" => db.by_id("arcade", Some(&g.base.to_lowercase())),
                "switch" => db.by_id("switch", None),
                _ => None,
            };
            // Jeu identifié : seulement la jaquette de ce titre exact (jamais celle d'un jeu ressemblant)
            let title = id.as_ref().and_then(|i| i.title.as_deref()).filter(|t| !t.is_empty());
            let hit = by_id
                .or_else(|| title.and_then(|t| db.exact(&g.system, t)))
                .or_else(|| if sure { None } else { db.find(&g.system, g.lookup.as_deref().unwrap_or(&g.base)) });
            cover = hit.map(|p| path_to_file_url(&p.to_string_lossy()));
        }
    }
    if let Some(c) = cover {
        g.extra.insert("cover".into(), Value::String(c));
    }
    g.lookup = None;
    f.ident = id;
}

/// Parcourt les dossiers de ROMs. Chaque jeu : { path, file, base, name, system, root, dir, cover?, ident? } ;
/// ident = { by, title } si la liste de sa console est là ; group / groupTitle / versionLabel pour les doublons.
pub fn scan_library(rom_folders: &[RomFolder], opts: &ScanOptions) -> ScanResult {
    let mut found: Vec<Found> = Vec::new();
    let mut unknown = Vec::new();
    let mut missing_folders = Vec::new();
    let mut images: HashMap<String, String> = HashMap::new();
    let mut seen = HashSet::new();

    for folder in rom_folders {
        let root = folder.path.as_str();
        if !Path::new(root).exists() {
            missing_folders.push(root.to_string());
            continue;
        }
        let forced = folder.forced_system();
        let root_segments = vec![crate::util::basename(root).to_string()];
        let scan = walk(root, &root_segments, 0, root, forced);
        for (k, v) in scan.images {
            images.insert(k, v);
        }
        unknown.extend(scan.unknown);
        for g in scan.games {
            if seen.insert(g.path.to_lowercase()) {
                found.push(Found { game: g, ident: None });
            }
        }
    }

    found.par_iter_mut().for_each(|f| finish(f, &images, opts));
    disambiguate(&mut found);
    let mut games: Vec<Game> = found.into_iter().map(|f| f.game).collect();
    games.sort_by(|a, b| locale_cmp(&a.name, &b.name));
    ScanResult { games, unknown, missing_folders }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn touch(p: &Path) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, "").unwrap();
    }

    // Partie « ROMs » et « Noms propres » de test/smoke.js
    #[test]
    fn smoke_scan() {
        let tmp = tempfile::tempdir().unwrap();
        let roms = tmp.path().join("ROMs");
        touch(&roms.join("Super Mario World (USA).sfc"));
        touch(&roms.join("covers").join("Super Mario World (USA).png"));
        touch(&roms.join("GBA").join("Pokemon Emeraude (France).gba"));
        touch(&roms.join("PS2").join("Shadow of the Colossus.iso")); // .iso -> PS2 grâce au dossier
        touch(&roms.join("GameCube").join("Zelda Wind Waker.rvz"));
        touch(&roms.join("PS1").join("FF7").join("Final Fantasy VII.cue")); // .cue gardé, .bin ignoré
        touch(&roms.join("PS1").join("FF7").join("Final Fantasy VII (Track 1).bin"));
        touch(&roms.join("Divers").join("mystere.iso")); // ambigu -> non reconnu
        touch(&roms.join("Divers").join("readme.txt"));
        let forced = tmp.path().join("Mes jeux PSP");
        touch(&forced.join("Patapon.iso")); // forcé en PSP

        let s = |p: &Path| p.to_string_lossy().into_owned();
        let r = scan_library(
            &[RomFolder::auto(s(&roms)), RomFolder::forced(s(&forced), "psp"), RomFolder::auto(s(&tmp.path().join("nexistepas")))],
            &ScanOptions::default(),
        );
        let by_sys: HashMap<&str, &str> = r.games.iter().map(|g| (g.name.as_str(), g.system.as_str())).collect();
        assert_eq!(by_sys["Super Mario World"], "snes");
        assert_eq!(by_sys["Pokemon Emeraude"], "gba");
        assert_eq!(by_sys["Shadow of the Colossus"], "ps2");
        assert_eq!(by_sys["Zelda Wind Waker"], "gamecube");
        assert_eq!(by_sys["Final Fantasy VII"], "ps1");
        assert_eq!(by_sys["Patapon"], "psp");
        assert_eq!(r.games.len(), 6, "la piste .bin ne doit pas être comptée");
        let smw = r.games.iter().find(|g| g.name == "Super Mario World").unwrap();
        assert!(smw.extra["cover"].as_str().unwrap().starts_with("file:"), "jaquette trouvée");
        assert_eq!(r.unknown.iter().map(|u| crate::util::basename(u)).collect::<Vec<_>>(), vec!["mystere.iso"]);
        assert_eq!(r.missing_folders.len(), 1);
        if cfg!(windows) {
            assert!(!smw.path.contains('/'), "chemin écrit comme Node (séparateurs Windows)");
        }

        assert_eq!(clean_name("Super Mario World (USA) (Rev 1) [!]"), "Super Mario World");
        assert_eq!(clean_name("Legend of Zelda, The - A Link to the Past (USA)"), "The Legend of Zelda - A Link to the Past");
        assert_eq!(clean_name("Roi Lion, Le (France)"), "Le Roi Lion");
        assert_eq!(clean_name("Mario_Kart__64"), "Mario Kart 64");
        assert_eq!(clean_name("(USA)"), "(USA)", "jamais de nom vide");

        let dup = tmp.path().join("dups");
        touch(&dup.join("Sonic (USA).md"));
        touch(&dup.join("Sonic (Europe).md"));
        touch(&dup.join("Alex Kidd (USA).sms"));
        let games = scan_library(&[RomFolder::auto(s(&dup))], &ScanOptions::default()).games;
        let mut names: Vec<&str> = games.iter().map(|g| g.name.as_str()).collect();
        names.sort();
        assert_eq!(names, vec!["Alex Kidd", "Sonic (Europe)", "Sonic (USA)"], "doublons distingués, les autres inchangés");
        let sonics: Vec<&Game> = games.iter().filter(|g| g.extra.get("groupTitle").and_then(Value::as_str) == Some("Sonic")).collect();
        assert_eq!(sonics.len(), 2, "les deux versions partagent un groupe");
        assert_eq!(sonics[0].extra["group"], sonics[1].extra["group"]);
        let mut labels: Vec<&str> = sonics.iter().map(|g| g.extra["versionLabel"].as_str().unwrap()).collect();
        labels.sort();
        assert_eq!(labels, vec!["Europe", "USA"]);
        assert!(games.iter().find(|g| g.name == "Alex Kidd").unwrap().extra.get("group").is_none(), "jeu seul : pas de groupe");
        assert_eq!(system_from_path(&["Jeux", "Super_Nintendo"]), Some("snes"));
    }
}
