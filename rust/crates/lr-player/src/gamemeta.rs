//! Personnalisation d'un jeu : nom affiché et image, rangés dans config.overrides[chemin de la ROM]
//! (port de lib/gamemeta.js). Le fichier de la ROM n'est jamais touché ; l'image choisie est copiée dans le
//! dossier de données du launcher.
//!
//! Clés de config.json : `overrides`, `favorites`, `gameState` (chemin -> { status, rating, notes }),
//! `collections` (nom -> [chemins]), `versionChoice` (groupe de versions -> chemin toujours lancé).

use anyhow::{anyhow, bail, Result};
use lr_base::store::Data;
use lr_base::Store;
use serde_json::{Map, Value};
use sha1::{Digest, Sha1};
use std::fs;
use std::path::{Path, PathBuf};

use crate::util;

pub const STATUSES: [&str; 4] = ["todo", "playing", "done", "dropped"];
const IMAGE_EXT: [&str; 4] = [".png", ".jpg", ".jpeg", ".webp"];

/// Objet `data[key]`, créé s'il manque ou s'il n'est pas un objet.
fn obj<'a>(d: &'a mut Data, key: &str) -> &'a mut Map<String, Value> {
    let v = d.entry(key.to_string()).or_insert_with(|| Value::Object(Map::new()));
    if !v.is_object() {
        *v = Value::Object(Map::new());
    }
    v.as_object_mut().unwrap()
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(_) => true,
    }
}

/// Fiche de jeu vide (ni statut, ni note, ni notes) : supprimée.
fn prune_state(states: &mut Map<String, Value>, game_path: &str) {
    if let Some(o) = states.get(game_path).and_then(|v| v.as_object()) {
        if !truthy(o.get("status")) && !truthy(o.get("rating")) && !truthy(o.get("notes")) {
            states.remove(game_path);
        }
    }
}

fn entry<'a>(m: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let v = m.entry(key.to_string()).or_insert_with(|| Value::Object(Map::new()));
    if !v.is_object() {
        *v = Value::Object(Map::new());
    }
    v.as_object_mut().unwrap()
}

fn clean_name(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(40).collect()
}

/// `pathToFileURL(p).href`.
pub fn file_url(p: &Path) -> String {
    let abs = util::resolve(p);
    url::Url::from_file_path(&abs).map(|u| u.to_string()).unwrap_or_else(|_| format!("file:///{}", util::fwd(&util::lossy(&abs))))
}

/// Nom, image, favoris, statut, note, notes, collections et choix de version des jeux.
pub struct GameMeta {
    store: Store,
    covers_dir: PathBuf,
}

impl GameMeta {
    /// Comme en JS, les clés manquantes sont créées vides (l'interface les lit dans la config).
    pub fn new(store: Store, covers_dir: impl Into<PathBuf>) -> Self {
        const KEYS: [&str; 5] = ["overrides", "favorites", "gameState", "collections", "versionChoice"];
        if store.with(|d| KEYS.iter().any(|k| !d.get(*k).is_some_and(|v| v.is_object()))) {
            store.with_mut_deferred(|d| {
                for k in KEYS {
                    obj(d, k);
                }
            });
        }
        Self { store, covers_dir: covers_dir.into() }
    }

    fn with_state(&self, game_path: &str, f: impl FnOnce(&mut Map<String, Value>)) {
        self.store.with_mut(|d| {
            let states = obj(d, "gameState");
            f(entry(states, game_path));
            prune_state(states, game_path);
        });
    }

    /// Statut d'un jeu (STATUSES) ; "" pour l'effacer.
    pub fn set_status(&self, game_path: &str, status: &str) -> Result<()> {
        if !status.is_empty() && !STATUSES.contains(&status) {
            bail!("Statut inconnu : {status}");
        }
        self.with_state(game_path, |o| {
            if status.is_empty() {
                o.remove("status");
            } else {
                o.insert("status".into(), Value::from(status));
            }
        });
        Ok(())
    }

    /// Notes libres sur un jeu (texte vide : effacées).
    pub fn set_notes(&self, game_path: &str, text: &str) {
        let t: String = text.chars().take(20000).collect();
        self.with_state(game_path, |o| {
            if t.trim().is_empty() {
                o.remove("notes");
            } else {
                o.insert("notes".into(), Value::from(t));
            }
        });
    }

    /// Version à lancer sans demander (chemin vide : redemander à chaque lancement).
    pub fn set_version_choice(&self, group: &str, game_path: &str) -> Result<()> {
        if group.is_empty() {
            bail!("Jeu inconnu.");
        }
        self.store.with_mut(|d| {
            let m = obj(d, "versionChoice");
            if game_path.is_empty() {
                m.remove(group);
            } else {
                m.insert(group.into(), Value::from(game_path));
            }
        });
        Ok(())
    }

    /// Note de 1 à 5 ; 0 pour l'effacer.
    pub fn set_rating(&self, game_path: &str, rating: f64) -> Result<()> {
        let n = if rating.is_finite() { (rating + 0.5).floor() } else { 0.0 };
        if !(0.0..=5.0).contains(&n) {
            bail!("La note va de 1 à 5.");
        }
        let n = n as i64;
        self.with_state(game_path, |o| {
            if n == 0 {
                o.remove("rating");
            } else {
                o.insert("rating".into(), Value::from(n));
            }
        });
        Ok(())
    }

    fn name_taken(&self, name: &str, except: Option<&str>) -> bool {
        let low = name.to_lowercase();
        self.store.with(|d| {
            d.get("collections")
                .and_then(|v| v.as_object())
                .is_some_and(|m| m.keys().any(|n| Some(n.as_str()) != except && n.to_lowercase() == low))
        })
    }

    fn has_collection(&self, name: &str) -> bool {
        self.store.with(|d| d.get("collections").and_then(|v| v.as_object()).is_some_and(|m| m.contains_key(name)))
    }

    /// Crée une collection vide ; renvoie son nom.
    pub fn create_collection(&self, name: &str) -> Result<String> {
        let n = clean_name(name);
        if n.is_empty() {
            bail!("Donne un nom à la collection.");
        }
        if self.name_taken(&n, None) {
            bail!("La collection « {n} » existe déjà.");
        }
        self.store.with_mut(|d| {
            obj(d, "collections").insert(n.clone(), Value::Array(vec![]));
        });
        Ok(n)
    }

    pub fn rename_collection(&self, old_name: &str, name: &str) -> Result<String> {
        let n = clean_name(name);
        if !self.has_collection(old_name) {
            bail!("Collection introuvable.");
        }
        if n.is_empty() {
            bail!("Donne un nom à la collection.");
        }
        if self.name_taken(&n, Some(old_name)) {
            bail!("La collection « {n} » existe déjà.");
        }
        self.store.with_mut(|d| {
            if n != old_name {
                // garde l'ordre des collections
                let old = std::mem::take(obj(d, "collections"));
                let renamed: Map<String, Value> =
                    old.into_iter().map(|(k, v)| (if k == old_name { n.clone() } else { k }, v)).collect();
                d.insert("collections".into(), Value::Object(renamed));
            }
        });
        Ok(n)
    }

    pub fn delete_collection(&self, name: &str) {
        self.store.with_mut(|d| {
            obj(d, "collections").remove(name);
        });
    }

    /// Ajoute (ou retire) un jeu d'une collection.
    pub fn set_in_collection(&self, game_path: &str, name: &str, value: bool) -> Result<()> {
        self.store.with_mut(|d| {
            let list = obj(d, "collections").get_mut(name).and_then(|v| v.as_array_mut()).ok_or_else(|| anyhow!("Collection introuvable."))?;
            let at = list.iter().position(|v| v.as_str() == Some(game_path));
            match (value, at) {
                (true, None) => list.push(Value::from(game_path)),
                (false, Some(i)) => {
                    list.remove(i);
                }
                _ => {}
            }
            Ok(())
        })
    }

    /// Ajoute ou retire des favoris (None : inverse l'état) ; renvoie le nouvel état.
    pub fn toggle_favorite(&self, game_path: &str, value: Option<bool>) -> bool {
        self.store.with_mut(|d| {
            let fav = obj(d, "favorites");
            let value = value.unwrap_or_else(|| !truthy(fav.get(game_path)));
            if value {
                fav.insert(game_path.into(), Value::Bool(true));
            } else {
                fav.remove(game_path);
            }
            value
        })
    }

    fn with_override<R>(&self, game_path: &str, f: impl FnOnce(&mut Map<String, Value>) -> R) -> R {
        self.store.with_mut(|d| {
            let all = obj(d, "overrides");
            let r = f(entry(all, game_path));
            let o = &all[game_path];
            if !truthy(o.get("name")) && !truthy(o.get("cover")) {
                all.remove(game_path);
            }
            r
        })
    }

    /// Nom vide : on revient au nom d'origine.
    pub fn set_name(&self, game_path: &str, name: &str) {
        let n = name.trim().to_string();
        self.with_override(game_path, |o| {
            if n.is_empty() {
                o.remove("name");
            } else {
                o.insert("name".into(), Value::from(n));
            }
        });
    }

    /// Copie l'image choisie dans le dossier du launcher et l'associe au jeu.
    pub fn set_cover(&self, game_path: &str, image_file: &str) -> Result<()> {
        let img = Path::new(image_file);
        let ext = util::ext_lower(img);
        if !IMAGE_EXT.contains(&ext.as_str()) {
            bail!("Image non reconnue (png, jpg ou webp).");
        }
        if !img.exists() {
            bail!("Image introuvable : {image_file}");
        }
        fs::create_dir_all(&self.covers_dir)?;
        let id = hex::encode(Sha1::digest(game_path.to_lowercase().as_bytes()));
        let dest = self.covers_dir.join(format!("{}-{}{}", &id[..16], util::now_ms(), ext));
        fs::copy(img, &dest)?;
        let dest_s = util::lossy(&dest);
        let url = file_url(&dest);
        self.store.with_mut(|d| {
            let o = entry(obj(d, "overrides"), game_path);
            drop_cover_file(o);
            o.insert("cover".into(), Value::from(url));
            o.insert("coverFile".into(), Value::from(dest_s));
        });
        Ok(())
    }

    pub fn clear_cover(&self, game_path: &str) {
        let present = self.store.with(|d| d.get("overrides").and_then(|v| v.get(game_path)).is_some());
        if !present {
            return;
        }
        self.with_override(game_path, |o| {
            drop_cover_file(o);
            o.remove("cover");
            o.remove("coverFile");
        });
    }
}

fn drop_cover_file(o: &Map<String, Value>) {
    if let Some(f) = o.get("coverFile").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
        let _ = fs::remove_file(f);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lr_base::store::MemoryAdapter;
    use std::sync::Arc;

    fn mem() -> (Arc<MemoryAdapter>, Store) {
        let a = Arc::new(MemoryAdapter::default());
        let s = Store::new(a.clone(), Data::new());
        (a, s)
    }

    // Port de test/gamemeta.js
    #[test]
    fn statut_note_collections() {
        let (adapter, store) = mem();
        let meta = GameMeta::new(store, "covers-inutile");
        let a = "C:\\roms\\a.sfc";
        let b = "C:\\roms\\b.sfc";
        let saved = || Value::Object(adapter.saved());

        meta.set_status(a, "playing").unwrap();
        meta.set_rating(a, 4.0).unwrap();
        assert_eq!(saved()["gameState"][a], serde_json::json!({"status": "playing", "rating": 4}));
        assert!(meta.set_status(a, "nimporte").unwrap_err().to_string().contains("Statut inconnu"));
        assert!(meta.set_rating(a, 9.0).unwrap_err().to_string().contains("1 à 5"));
        meta.set_status(a, "").unwrap();
        meta.set_rating(a, 0.0).unwrap();
        assert!(saved()["gameState"].get(a).is_none(), "une fiche vide est supprimée");

        assert_eq!(meta.create_collection("  Coop  ").unwrap(), "Coop");
        assert!(meta.create_collection("coop").unwrap_err().to_string().contains("existe déjà"));
        assert!(meta.create_collection("   ").unwrap_err().to_string().contains("Donne un nom"));
        meta.set_in_collection(a, "Coop", true).unwrap();
        meta.set_in_collection(a, "Coop", true).unwrap();
        meta.set_in_collection(b, "Coop", true).unwrap();
        assert_eq!(saved()["collections"]["Coop"], serde_json::json!([a, b]));
        meta.set_in_collection(a, "Coop", false).unwrap();
        assert_eq!(saved()["collections"]["Coop"], serde_json::json!([b]));
        assert!(meta.set_in_collection(a, "Absente", true).unwrap_err().to_string().contains("introuvable"));

        meta.create_collection("À finir").unwrap();
        assert_eq!(meta.rename_collection("Coop", "Multi").unwrap(), "Multi");
        let keys: Vec<String> = saved()["collections"].as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["Multi", "À finir"], "l'ordre est gardé");
        assert_eq!(saved()["collections"]["Multi"], serde_json::json!([b]));
        assert!(meta.rename_collection("Multi", "à finir").unwrap_err().to_string().contains("existe déjà"));
        meta.delete_collection("Multi");
        let keys: Vec<String> = saved()["collections"].as_object().unwrap().keys().cloned().collect();
        assert_eq!(keys, ["À finir"]);

        meta.set_notes(a, "boss : feu");
        assert_eq!(saved()["gameState"][a], serde_json::json!({"notes": "boss : feu"}));
        meta.set_status(a, "done").unwrap();
        meta.set_notes(a, "   ");
        assert_eq!(saved()["gameState"][a], serde_json::json!({"status": "done"}), "notes vides retirées, le reste gardé");
        meta.set_status(a, "").unwrap();
        assert!(saved()["gameState"].get(a).is_none());
        meta.set_version_choice("snes|sonic", b).unwrap();
        assert_eq!(saved()["versionChoice"]["snes|sonic"], b);
        meta.set_version_choice("snes|sonic", "").unwrap();
        assert_eq!(saved()["versionChoice"], serde_json::json!({}));
        assert!(meta.set_version_choice("", b).unwrap_err().to_string().contains("inconnu"));
    }

    // Port de test/smoke.js : nom et image personnalisés
    #[test]
    fn nom_et_image() {
        let tmp = tempfile::tempdir().unwrap();
        let covers = tmp.path().join("mes-covers");
        let (_a, store) = mem();
        let meta = GameMeta::new(store.clone(), &covers);
        let rom = "C:\\ROMs\\Zelda.sfc";
        let img1 = tmp.path().join("a.png");
        fs::write(&img1, "png1").unwrap();
        let img2 = tmp.path().join("b.jpg");
        fs::write(&img2, "jpg2").unwrap();
        let ov = || store.raw("overrides").unwrap_or(Value::Null);

        meta.set_name(rom, "  Zelda : A Link to the Past  ");
        assert_eq!(ov()[rom]["name"], "Zelda : A Link to the Past", "nom nettoyé");
        meta.set_cover(rom, &util::lossy(&img1)).unwrap();
        let first = ov()[rom]["coverFile"].as_str().unwrap().to_string();
        assert!(first.starts_with(&util::lossy(&covers)) && fs::read_to_string(&first).unwrap() == "png1");
        assert!(ov()[rom]["cover"].as_str().unwrap().starts_with("file:"));
        meta.set_cover(rom, &util::lossy(&img2)).unwrap();
        assert!(!Path::new(&first).exists(), "l'ancienne image est supprimée");
        let bad = meta.set_cover(rom, &util::lossy(&tmp.path().join("x.txt"))).unwrap_err();
        assert!(bad.to_string().contains("Image non reconnue"));

        meta.clear_cover(rom);
        assert!(ov()[rom].get("cover").is_none());
        assert_eq!(util::ls(&covers).len(), 0, "plus aucun fichier image");
        meta.set_name(rom, "");
        assert!(ov().get(rom).is_none(), "plus aucune personnalisation : entrée supprimée");
        assert!(img1.exists(), "l'image d'origine de l'utilisateur n'est jamais touchée");
    }

    // Port de test/smoke.js : favoris
    #[test]
    fn favoris() {
        let (_a, store) = mem();
        let meta = GameMeta::new(store.clone(), "covers-fav");
        let rom = "C:\\ROMs\\Mario.sfc";
        assert!(meta.toggle_favorite(rom, None));
        assert_eq!(store.raw("favorites").unwrap()[rom], true, "ajouté aux favoris");
        assert!(!meta.toggle_favorite(rom, None));
        assert!(store.raw("favorites").unwrap().get(rom).is_none(), "retiré des favoris");
        assert!(meta.toggle_favorite(rom, Some(true)));
        assert!(meta.toggle_favorite(rom, Some(true)), "idempotent");
    }

    #[test]
    fn url_de_fichier() {
        assert_eq!(file_url(Path::new("C:\\Données\\a b.png")), "file:///C:/Donn%C3%A9es/a%20b.png");
    }
}
