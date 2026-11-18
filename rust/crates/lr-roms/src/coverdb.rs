//! Base de jaquettes fournie avec le launcher (dossier `jaquettes/`, construit par coverbuild.rs) — port de lib/coverdb.js.
//!
//!   jaquettes/<console>/index.json   { keys: { <clé de titre>: <fichier> }, ids: { <id>: <fichier> } }
//!   jaquettes/<console>/<fichier>.jpg
//!
//! La jaquette d'une ROM est retrouvée à partir de son nom de fichier :
//!   1. identifiant exact : id de titre Switch [0100…000] dans le nom, nom court d'un zip arcade (sf2ce)
//!   2. clé de titre : nom sans tags (USA) [!], sans accents, ponctuation, « the », « & »/« and »…
//!   3. clé approchée : titre le plus ressemblant de la console, s'il ressemble assez (lr_base::titlematch).

use crate::util::read_json;
use lr_base::titlematch::{title_key, TitleEntry, TitleIndex};
use regex::Regex;
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

pub use crate::romid::switch_title_id;

struct SystemDb {
    /// Clés rangées du plus diffusé au moins diffusé (ordre du fichier).
    keys: Map<String, Value>,
    ids: Map<String, Value>,
    index: TitleIndex<String>,
}

/// Base de jaquettes d'un dossier (index chargés une fois par console, gardés entre deux scans).
pub struct CoverDb {
    pub dir: PathBuf,
    systems: Mutex<HashMap<String, Arc<SystemDb>>>,
    memo: Mutex<HashMap<String, Option<PathBuf>>>,
}

fn str_of(v: &Value) -> Option<&str> {
    v.as_str()
}

static ID_SUFFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\[[^\]]*\]\.\w+$|\.\w+$").unwrap());

impl CoverDb {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into(), systems: Mutex::new(HashMap::new()), memo: Mutex::new(HashMap::new()) }
    }

    /// Base installée par défaut (dossier `jaquettes` des données de l'app).
    pub fn default_dir() -> PathBuf {
        lr_base::paths::cover_db_dir()
    }

    // Une console sans base est re-tentée au scan suivant (base construite pendant que l'app tourne)
    fn load(&self, system: &str) -> Option<Arc<SystemDb>> {
        if let Some(db) = self.systems.lock().unwrap().get(system) {
            return Some(db.clone());
        }
        let idx: Value = read_json(&self.dir.join(system).join("index.json"))?;
        let keys = idx.get("keys").and_then(Value::as_object).cloned().unwrap_or_default();
        let ids = idx.get("ids").and_then(Value::as_object).cloned().unwrap_or_default();
        // L'index est rangé du plus diffusé au moins diffusé : à égalité, le plus diffusé l'emporte
        let index = TitleIndex::new(keys.iter().filter_map(|(k, f)| {
            let f = str_of(f)?.to_string();
            Some(TitleEntry { key: k.clone(), label: Some(f.clone()), value: f })
        }));
        let db = Arc::new(SystemDb { keys, ids, index });
        self.systems.lock().unwrap().insert(system.to_string(), db.clone());
        Some(db)
    }

    fn file(&self, system: &str, f: &str) -> Option<PathBuf> {
        let full = self.dir.join(system).join(f);
        full.exists().then_some(full)
    }

    fn lookup(&self, db: &SystemDb, system: &str, base: &str) -> Option<PathBuf> {
        let id = match system {
            "switch" => switch_title_id(base),
            "arcade" => Some(base.to_lowercase()),
            _ => None,
        };
        if let Some(f) = id.as_ref().and_then(|id| db.ids.get(id)).and_then(str_of) {
            return self.file(system, f);
        }
        let found = db.index.find(&[base])?;
        self.file(system, found.value)
    }

    /// Chemin de la jaquette d'une ROM (nom de fichier sans extension, ou titre officiel), ou None.
    pub fn find(&self, system: &str, base: &str) -> Option<PathBuf> {
        let db = self.load(system)?;
        let k = format!("{system}|{base}");
        if let Some(hit) = self.memo.lock().unwrap().get(&k) {
            return hit.clone();
        }
        let hit = self.lookup(&db, system, base);
        self.memo.lock().unwrap().insert(k, hit.clone());
        hit
    }

    /// Jaquette d'un titre officiel (nom No-Intro / Redump) : clé exacte seulement, jamais approchée.
    pub fn exact(&self, system: &str, title: &str) -> Option<PathBuf> {
        let db = self.load(system)?;
        let k = title_key(title);
        if k.is_empty() {
            return None;
        }
        let f = db.keys.get(&k).and_then(str_of)?;
        self.file(system, f)
    }

    /// Jaquette d'après un identifiant (id de titre Switch, nom court arcade).
    pub fn by_id(&self, system: &str, id: Option<&str>) -> Option<PathBuf> {
        let db = self.load(system)?;
        let f = db.ids.get(id?).and_then(str_of)?;
        self.file(system, f)
    }

    /// Titres Switch connus de la base : id -> nom (tiré du nom de l'image « Nom [id].jpg »).
    pub fn id_titles(&self, system: &str) -> BTreeMap<String, String> {
        let Some(db) = self.load(system) else { return BTreeMap::new() };
        db.ids
            .iter()
            .filter_map(|(id, f)| Some((id.clone(), ID_SUFFIX.replace(str_of(f)?, "").replace("_ ", ": "))))
            .collect()
    }

    /// Titres d'après les ids, dans l'ordre du fichier (pour la base Switch de gamedb).
    pub(crate) fn id_titles_ordered(&self, system: &str) -> Vec<(String, String)> {
        let Some(db) = self.load(system) else { return vec![] };
        db.ids
            .iter()
            .filter_map(|(id, f)| Some((id.clone(), ID_SUFFIX.replace(str_of(f)?, "").replace("_ ", ": "))))
            .collect()
    }

    /// Consoles qui ont une base de jaquettes.
    pub fn available(&self) -> Vec<String> {
        systems_built(&self.dir)
    }
}

/// Consoles d'un dossier de jaquettes qui ont un index.json.
pub fn systems_built(dir: &Path) -> Vec<String> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut v: Vec<String> = rd
        .flatten()
        .filter(|e| e.path().join("index.json").exists())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    v.sort();
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scanner::{scan_library, RomFolder, ScanOptions};
    use crate::util::file_url_to_path;
    use serde_json::json;
    use std::fs;

    fn write(db: &Path, system: &str, files: &[&str], ids: &[(&str, &str)]) {
        fs::create_dir_all(db.join(system)).unwrap();
        let mut keys = Map::new();
        for f in files {
            fs::write(db.join(system).join(f), "jpg").unwrap();
            keys.insert(title_key(f.trim_end_matches(".jpg")), json!(f));
        }
        let mut idm = Map::new();
        for (id, f) in ids {
            fs::write(db.join(system).join(f), "jpg").unwrap();
            idm.insert(id.to_string(), json!(f));
        }
        fs::write(db.join(system).join("index.json"), json!({ "keys": keys, "ids": idm }).to_string()).unwrap();
    }

    #[test]
    fn coverdb() {
        let tmp = tempfile::tempdir().unwrap();
        let db = tmp.path().join("jaquettes");
        assert_eq!(title_key("Legend of Zelda, The - A Link to the Past (USA) (Rev 1)"), "legend of zelda link to past");
        assert_eq!(title_key("The Legend of Zelda: A Link to the Past"), "legend of zelda link to past");
        assert_eq!(title_key("Ratchet & Clank [!]"), title_key("Ratchet _ Clank (Europe)"));
        assert_eq!(title_key("Final Fantasy VII (France) (Disc 1)"), "final fantasy 7");
        assert_eq!(title_key("Mega Man X"), "mega man x");
        assert_eq!(title_key("Pokémon™ Épée"), "pokemon epee");
        assert_eq!(switch_title_id("Super Mario Odyssey [0100000000010000][v0].nsp").as_deref(), Some("0100000000010000"));
        assert_eq!(switch_title_id("Super Mario Odyssey [0100000000010800][v65536]").as_deref(), Some("0100000000010000"));
        assert_eq!(switch_title_id("Super Mario Odyssey"), None);

        write(&db, "snes", &["Legend of Zelda, The - A Link to the Past (Europe).jpg", "Super Mario World (Europe).jpg", "Super Mario Kart (Europe).jpg", "Final Fantasy III (USA).jpg"], &[]);
        write(&db, "gb", &["Pokemon - Red Version (USA, Europe).jpg", "Pokemon - Blue Version (USA, Europe).jpg"], &[]);
        write(&db, "arcade", &["Street Fighter II'_ Champion Edition (World 920313).jpg"], &[("sf2ce", "Street Fighter II'_ Champion Edition (World 920313).jpg")]);
        write(&db, "gba", &["Pokemon - Version Emeraude (France).jpg", "Pokemon - Version Rouge Feu (France).jpg"], &[]);
        write(&db, "wiiu", &["Legend of Zelda, The - Breath of the Wild (Europe).jpg"], &[]);
        write(&db, "ps1", &["Castlevania - Symphony of the Night (USA).jpg"], &[]);
        fs::create_dir_all(db.join("switch")).unwrap();
        let mut keys = Map::new();
        // rangées du plus diffusé au moins diffusé
        keys.insert(title_key("Super Smash Bros. Ultimate"), json!("Super Smash Bros. Ultimate [01006A800016E000].jpg"));
        keys.insert(
            title_key("Cadence of Hyrule: Crypt of the NecroDancer Featuring The Legend of Zelda"),
            json!("Cadence of Hyrule_ Crypt of the NecroDancer Featuring The Legend of Zelda [01000B900D8B0000].jpg"),
        );
        keys.insert(title_key("Super Mario Odyssey"), json!("Super Mario Odyssey [0100000000010000].jpg"));
        keys.insert(title_key("Super Sports Blast Unlimited"), json!("Super Sports Blast Unlimited [0100AAAA00000000].jpg"));
        fs::write(
            db.join("switch").join("index.json"),
            json!({ "keys": keys, "ids": { "0100000000010000": "Super Mario Odyssey [0100000000010000].jpg", "01007EF00011E000": "zelda.jpg" } }).to_string(),
        )
        .unwrap();
        for f in [
            "Super Smash Bros. Ultimate [01006A800016E000].jpg",
            "Cadence of Hyrule_ Crypt of the NecroDancer Featuring The Legend of Zelda [01000B900D8B0000].jpg",
            "Super Sports Blast Unlimited [0100AAAA00000000].jpg",
            "Super Mario Odyssey [0100000000010000].jpg",
            "zelda.jpg",
        ] {
            fs::write(db.join("switch").join(f), "jpg").unwrap();
        }

        let covers = CoverDb::new(&db);
        let hit = |system: &str, base: &str| {
            covers.find(system, base).map(|p| p.file_name().unwrap().to_string_lossy().into_owned()).unwrap_or_else(|| "(rien)".into())
        };
        assert_eq!(hit("snes", "Super Mario World (USA)"), "Super Mario World (Europe).jpg", "autre région");
        assert_eq!(hit("snes", "super_mario_world"), "Super Mario World (Europe).jpg", "souligné");
        assert_eq!(hit("snes", "The Legend of Zelda - A Link to the Past"), "Legend of Zelda, The - A Link to the Past (Europe).jpg");
        assert_eq!(hit("snes", "Legend of Zelda - A Link to the Past, The (Fr)"), "Legend of Zelda, The - A Link to the Past (Europe).jpg");
        assert_eq!(hit("snes", "Final Fantasy 3"), "Final Fantasy III (USA).jpg", "chiffres romains");
        assert_eq!(hit("snes", "Super Mario Wrld"), "Super Mario World (Europe).jpg", "faute de frappe");
        assert_eq!(hit("snes", "zelda a link to the past"), "Legend of Zelda, The - A Link to the Past (Europe).jpg", "nom abrégé");
        assert_eq!(hit("gb", "Pokemon Red"), "Pokemon - Red Version (USA, Europe).jpg", "nom abrégé");
        assert_eq!(hit("gb", "Pokemon"), "(rien)", "un seul mot : trop ambigu");
        assert_eq!(hit("snes", "Donkey Kong Country"), "(rien)", "jeu absent de la base");
        assert_eq!(hit("switch", "Mario [0100000000010000][v0]"), "Super Mario Odyssey [0100000000010000].jpg", "id de titre");
        assert_eq!(hit("switch", "BOTW [01007EF00011E800][v786432]"), "zelda.jpg", "id de mise à jour");
        assert_eq!(hit("switch", "Super Mario Odyssey"), "Super Mario Odyssey [0100000000010000].jpg", "nom sans id");
        assert_eq!(hit("arcade", "sf2ce"), "Street Fighter II'_ Champion Edition (World 920313).jpg", "nom court arcade");
        assert_eq!(hit("n64", "Super Mario 64"), "(rien)", "console sans base");
        assert_eq!(hit("gba", "Pokemon Émeraude - ROM Hélio"), "Pokemon - Version Emeraude (France).jpg", "signature + ordre des mots");
        assert_eq!(hit("gba", "Pokémon Rouge Feu - ROM Hélio"), "Pokemon - Version Rouge Feu (France).jpg");
        assert_eq!(hit("switch", "SSBU v13.0.2 Incl all Dlcs Eur - Nufan"), "Super Smash Bros. Ultimate [01006A800016E000].jpg", "sigle");
        assert_eq!(
            hit("switch", "Cadence of Hyrule V1.5.0 Incl. 4 Dlcs Eur SuperXCi - CLC"),
            "Cadence of Hyrule_ Crypt of the NecroDancer Featuring The Legend of Zelda [01000B900D8B0000].jpg",
            "début de titre"
        );
        assert_eq!(hit("switch", "Truc Machin v1.0.0 Eur - CLC"), "(rien)", "jeu inconnu malgré le nettoyage");
        assert_eq!(hit("ps1", "Castlevania - Symphony of the Night (USA)"), "Castlevania - Symphony of the Night (USA).jpg");
        assert_eq!(covers.id_titles("switch").get("0100000000010000").map(String::as_str), Some("Super Mario Odyssey"));
        assert!(covers.available().contains(&"snes".to_string()));

        // Scanner : jaquette locale d'abord, base ensuite
        let roms = tmp.path().join("roms");
        fs::create_dir_all(roms.join("covers")).unwrap();
        fs::write(roms.join("Super Mario World (USA).sfc"), "").unwrap();
        fs::write(roms.join("Super Mario Kart (USA).sfc"), "").unwrap();
        fs::write(roms.join("covers").join("Super Mario Kart (USA).png"), "").unwrap();
        let folders = [RomFolder::auto(roms.to_string_lossy())];
        let games = scan_library(&folders, &ScanOptions { cover_db: Some(&covers), identify: None }).games;
        let cover = |name: &str| {
            let g = games.iter().find(|g| g.name == name).unwrap();
            file_url_to_path(g.extra.get("cover").and_then(Value::as_str).unwrap_or("")).unwrap_or_default().replace('\\', "/")
        };
        assert!(cover("Super Mario World").ends_with("/jaquettes/snes/Super Mario World (Europe).jpg"), "jaquette de la base");
        assert!(cover("Super Mario Kart").ends_with("/covers/Super Mario Kart (USA).png"), "la jaquette locale passe avant");
        // Jeu Wii U décompressé : titre et jaquette d'après meta/meta.xml, pas « U-King »
        let wiiu = tmp.path().join("wiiu-roms").join("wiiu").join("BOTW_EUR");
        fs::create_dir_all(wiiu.join("code")).unwrap();
        fs::create_dir_all(wiiu.join("meta")).unwrap();
        fs::write(wiiu.join("code").join("U-King.rpx"), "").unwrap();
        fs::write(wiiu.join("meta").join("meta.xml"), "<menu><longname_en type=\"string\">The Legend of Zelda\nBreath of the Wild</longname_en></menu>").unwrap();
        let wf = [RomFolder::auto(tmp.path().join("wiiu-roms").to_string_lossy())];
        let botw = scan_library(&wf, &ScanOptions { cover_db: Some(&covers), identify: None }).games.remove(0);
        assert_eq!(botw.name, "The Legend of Zelda Breath of the Wild");
        let c = file_url_to_path(botw.extra["cover"].as_str().unwrap()).unwrap().replace('\\', "/");
        assert!(c.ends_with("/Legend of Zelda, The - Breath of the Wild (Europe).jpg"), "jaquette Wii U");

        let none = scan_library(&folders, &ScanOptions::default()).games;
        assert!(none.iter().find(|g| g.name == "Super Mario World").unwrap().extra.get("cover").is_none(), "sans base");
    }
}
