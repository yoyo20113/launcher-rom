//! Stockage de la configuration : un seul écrivain physique pour config.json (port de lib/store.js).
//!
//! La config reste un objet JSON libre (comme en JS) pour rester compatible avec le config.json existant :
//! chaque module lit/écrit ses propres clés (`romFolders`, `emulators`, `favorites`, `raLogin`…).
//!
//!   store.get::<T>("cle")            lecture typée (None si absente ou illisible)
//!   store.set("cle", valeur)         écrit tout de suite
//!   store.update(patch)              fusionne un objet et écrit tout de suite
//!   store.update_deferred(patch)     fusionne et écrit après `delay` (saisie au clavier)
//!   store.with(|data| ...)           accès en lecture à l'objet complet
//!   store.with_mut(|data| ...)       modification libre puis écriture immédiate
//!   store.flush()                    écrit ce qui est en attente

use serde::{de::DeserializeOwned, Serialize};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub type Data = Map<String, Value>;

/// Où la config est lue et écrite (fichier en production, mémoire dans les tests).
pub trait Adapter: Send + Sync {
    fn load(&self) -> Data;
    fn save(&self, data: &Data);
}

pub struct FileAdapter(pub PathBuf);

impl Adapter for FileAdapter {
    fn load(&self) -> Data {
        std::fs::read_to_string(&self.0)
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(s.trim_start_matches('\u{feff}')).ok())
            .and_then(|v| v.as_object().cloned())
            .unwrap_or_default()
    }
    fn save(&self, data: &Data) {
        if let Some(dir) = self.0.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        // Écriture atomique : fichier temporaire puis renommage
        let tmp = self.0.with_extension("json.tmp");
        if let Ok(text) = serde_json::to_string_pretty(data) {
            if std::fs::write(&tmp, text).is_ok() {
                let _ = std::fs::rename(&tmp, &self.0);
            }
        }
    }
}

#[derive(Default)]
pub struct MemoryAdapter {
    pub saved: Mutex<Data>,
}

impl MemoryAdapter {
    pub fn new(initial: Data) -> Self {
        Self { saved: Mutex::new(initial) }
    }
    pub fn saved(&self) -> Data {
        self.saved.lock().unwrap().clone()
    }
}

impl Adapter for MemoryAdapter {
    fn load(&self) -> Data {
        self.saved.lock().unwrap().clone()
    }
    fn save(&self, data: &Data) {
        *self.saved.lock().unwrap() = data.clone();
    }
}

impl<A: Adapter + ?Sized> Adapter for Arc<A> {
    fn load(&self) -> Data {
        (**self).load()
    }
    fn save(&self, data: &Data) {
        (**self).save(data)
    }
}

struct Inner {
    data: Mutex<Data>,
    adapter: Box<dyn Adapter>,
    generation: AtomicU64,
    delay: Duration,
}

/// Configuration partagée ; se clone à bas coût (Arc).
#[derive(Clone)]
pub struct Store(Arc<Inner>);

impl Store {
    pub fn new(adapter: impl Adapter + 'static, defaults: Data) -> Self {
        Self::with_delay(adapter, defaults, Duration::from_millis(300))
    }

    pub fn with_delay(adapter: impl Adapter + 'static, defaults: Data, delay: Duration) -> Self {
        let mut data = defaults;
        for (k, v) in adapter.load() {
            data.insert(k, v);
        }
        Store(Arc::new(Inner { data: Mutex::new(data), adapter: Box::new(adapter), generation: AtomicU64::new(0), delay }))
    }

    /// Store en mémoire (tests).
    pub fn memory(initial: Value) -> Self {
        Self::new(MemoryAdapter::new(initial.as_object().cloned().unwrap_or_default()), Data::new())
    }

    pub fn file(path: impl AsRef<Path>, defaults: Data) -> Self {
        Self::new(FileAdapter(path.as_ref().to_path_buf()), defaults)
    }

    /// Valeur brute d'une clé (clonée).
    pub fn raw(&self, key: &str) -> Option<Value> {
        self.0.data.lock().unwrap().get(key).cloned()
    }

    /// Lecture typée ; None si la clé manque ou n'a pas la bonne forme.
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Option<T> {
        self.raw(key).and_then(|v| serde_json::from_value(v).ok())
    }

    /// Lecture typée avec valeur par défaut.
    pub fn get_or_default<T: DeserializeOwned + Default>(&self, key: &str) -> T {
        self.get(key).unwrap_or_default()
    }

    pub fn set<T: Serialize>(&self, key: &str, value: T) {
        let v = serde_json::to_value(value).unwrap_or(Value::Null);
        self.0.data.lock().unwrap().insert(key.to_string(), v);
        self.flush();
    }

    pub fn set_deferred<T: Serialize>(&self, key: &str, value: T) {
        let v = serde_json::to_value(value).unwrap_or(Value::Null);
        self.0.data.lock().unwrap().insert(key.to_string(), v);
        self.schedule();
    }

    pub fn remove(&self, key: &str) {
        self.0.data.lock().unwrap().remove(key);
        self.flush();
    }

    fn merge(&self, patch: Value) {
        if let Value::Object(m) = patch {
            let mut d = self.0.data.lock().unwrap();
            for (k, v) in m {
                d.insert(k, v);
            }
        }
    }

    /// Fusionne `patch` (un objet JSON) et écrit tout de suite.
    pub fn update(&self, patch: Value) {
        self.merge(patch);
        self.flush();
    }

    /// Fusionne `patch` et écrit après le délai (les écritures rapprochées n'en font qu'une).
    pub fn update_deferred(&self, patch: Value) {
        self.merge(patch);
        self.schedule();
    }

    /// Lecture de l'objet complet.
    pub fn with<R>(&self, f: impl FnOnce(&Data) -> R) -> R {
        f(&self.0.data.lock().unwrap())
    }

    /// Modification libre, puis écriture immédiate.
    pub fn with_mut<R>(&self, f: impl FnOnce(&mut Data) -> R) -> R {
        let r = f(&mut self.0.data.lock().unwrap());
        self.flush();
        r
    }

    /// Modification libre, écriture différée.
    pub fn with_mut_deferred<R>(&self, f: impl FnOnce(&mut Data) -> R) -> R {
        let r = f(&mut self.0.data.lock().unwrap());
        self.schedule();
        r
    }

    /// Copie complète (à envoyer à l'interface).
    pub fn snapshot(&self) -> Data {
        self.0.data.lock().unwrap().clone()
    }

    fn schedule(&self) {
        let gen = self.0.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let me = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(me.0.delay);
            if me.0.generation.load(Ordering::SeqCst) == gen {
                me.flush();
            }
        });
    }

    /// Écrit maintenant (annule une écriture différée en attente).
    pub fn flush(&self) {
        self.0.generation.fetch_add(1, Ordering::SeqCst);
        let d = self.0.data.lock().unwrap().clone();
        self.0.adapter.save(&d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn update_and_defer() {
        let mem = Arc::new(MemoryAdapter::new(json!({"a": 1}).as_object().unwrap().clone()));
        let s = Store::with_delay(mem.clone(), json!({"a": 0, "b": []}).as_object().unwrap().clone(), Duration::from_millis(20));
        assert_eq!(s.get::<i64>("a"), Some(1));
        s.update(json!({"c": "x"}));
        assert_eq!(mem.saved()["c"], "x");
        s.update_deferred(json!({"c": "y"}));
        assert_eq!(mem.saved()["c"], "x");
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(mem.saved()["c"], "y");
    }
}
