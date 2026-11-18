//! Registre d'émulateurs (port de lib/registry.js) : possède `emulators`, `defaults` et `stats` de la config.
//! Il décide (quel émulateur pour ce jeu, doublons, défauts) ; il ne lance rien.
//!
//! Les données restent dans le `Store` (mêmes clés et même forme que config.json écrit par la version JS) :
//!   emulators : [{ id, name, exe, args, systems }]
//!   defaults  : { console: idEmulateur }
//!   stats     : { cheminDuJeu: { plays, last, time } }

use crate::emulators::{dirname, new_id};
use lr_base::profiles::{profile_for_exe, Profile};
use lr_base::store::Data;
use lr_base::{systems, Emulator, Store};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::path::{Path, MAIN_SEPARATOR};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

fn key_of(e: &Emulator) -> String {
    format!("{}|{}", e.exe.to_lowercase(), e.args)
}

fn profile_of(e: &Emulator) -> Option<&'static Profile> {
    profile_for_exe(&e.exe)
}

fn same_profile(a: &Profile, b: &Profile) -> bool {
    std::ptr::eq(a, b)
}

/// `file` est-il dans le dossier `dir` (sans tenir compte de la casse) ?
fn under(file: &str, dir: &str) -> bool {
    if file.is_empty() || dir.is_empty() {
        return false;
    }
    let base = dir.trim_end_matches(['\\', '/']);
    file.to_lowercase().starts_with(&format!("{base}{MAIN_SEPARATOR}").to_lowercase())
}

fn blank() -> Emulator {
    Emulator { id: new_id(), name: "Nouvel émulateur".into(), exe: String::new(), args: r#""{rom}""#.into(), systems: vec![], ..Default::default() }
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

fn num(v: Option<&Value>) -> u64 {
    v.and_then(|v| v.as_u64().or_else(|| v.as_f64().map(|f| f.max(0.0).round() as u64))).unwrap_or(0)
}

/// Émulateur ajouté en double, dont les réglages ont été importés dans l'entrée installée.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Merged {
    pub from: String,
    pub into: String,
    pub into_id: String,
    pub from_dir: String,
}

/// Résultat de `add_detected` : `{ added, merged }`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Detected {
    pub added: Vec<Emulator>,
    pub merged: Vec<Merged>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IdName {
    pub id: String,
    pub name: String,
}

/// Résultat de `import_if_installed` : `{ into: { id, name }, fromDir }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Imported {
    pub into: IdName,
    pub from_dir: Option<String>,
}

/// Modification d'un émulateur (`registry:update`) : seuls les champs présents sont changés.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EmulatorPatch {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exe: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub systems: Option<Vec<String>>,
}

/// Quel émulateur pour cette console ? `{ emulator }` | `{ choose, systemName }` | `{ error }`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Resolved {
    Emulator {
        emulator: Emulator,
    },
    Choose {
        choose: Vec<IdName>,
        #[serde(rename = "systemName")]
        system_name: String,
    },
    Error {
        error: String,
    },
}

/// Statistiques d'un jeu (`stats[chemin]`).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stat {
    #[serde(default)]
    pub plays: u64,
    /// Dernier lancement (ms depuis 1970).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last: Option<u64>,
    /// Temps de jeu cumulé (ms).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<u64>,
}

/// Ce que le registre possède dans la config, lu d'un coup.
struct State {
    emulators: Vec<Emulator>,
    defaults: Map<String, Value>,
    stats: Map<String, Value>,
}

impl State {
    fn load(d: &Data) -> Self {
        let emulators = d
            .get("emulators")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|v| serde_json::from_value(v.clone()).ok()).collect())
            .unwrap_or_default();
        let obj = |k: &str| d.get(k).and_then(Value::as_object).cloned().unwrap_or_default();
        State { emulators, defaults: obj("defaults"), stats: obj("stats") }
    }

    fn patch(&self) -> Value {
        json!({ "emulators": self.emulators, "defaults": self.defaults, "stats": self.stats })
    }

    /// Dossiers des installations du catalogue (`config.installed[*].dir`).
    fn installed_dirs(d: &Data) -> Vec<String> {
        d.get("installed")
            .and_then(Value::as_object)
            .map(|m| m.values().filter_map(|i| i.get("dir").and_then(Value::as_str)).filter(|s| !s.is_empty()).map(String::from).collect())
            .unwrap_or_default()
    }

    /// Entrée « jumelle » installée par le launcher : même profil d'émulateur, et son exécutable est
    /// dans le dossier d'une installation du catalogue (config.installed). RetroArch : même cœur (mêmes arguments).
    fn installed_twin(&self, emu: &Emulator, dirs: &[String]) -> Option<usize> {
        let profile = profile_of(emu)?;
        self.emulators.iter().position(|e| {
            e.id != emu.id
                && dirs.iter().any(|d| under(&e.exe, d))
                && profile_of(e).is_some_and(|p| same_profile(p, profile))
                && (!profile.is_retroarch() || e.args == emu.args)
        })
    }

    /// Importe les réglages de `src` dans `target` (arguments personnalisés, consoles, défauts), puis retire `src`.
    fn merge_into(&mut self, target: usize, src: &Emulator) {
        let profile = profile_of(src);
        let default_args = match profile {
            Some(p) if !p.is_retroarch() => p.args,
            _ => r#""{rom}""#,
        };
        let target_id = {
            let t = &mut self.emulators[target];
            if !src.args.is_empty() && src.args != default_args && !profile.is_some_and(|p| p.is_retroarch()) {
                t.args = src.args.clone();
            }
            for s in &src.systems {
                if !t.systems.contains(s) {
                    t.systems.push(s.clone());
                }
            }
            t.id.clone()
        };
        for v in self.defaults.values_mut() {
            if v.as_str() == Some(src.id.as_str()) {
                *v = Value::String(target_id.clone());
            }
        }
        self.emulators.retain(|e| e.id != src.id);
    }
}

/// Registre d'émulateurs autour du `Store` partagé.
pub struct Registry {
    store: Store,
    lock: Mutex<()>,
}

impl Registry {
    pub fn new(store: Store) -> Self {
        Registry { store, lock: Mutex::new(()) }
    }

    pub fn store(&self) -> &Store {
        &self.store
    }

    /// Lit l'état, applique `f`, et écrit les trois clés si `f` renvoie `changed = true`.
    fn edit<R>(&self, defer: bool, f: impl FnOnce(&mut State, &[String]) -> (R, bool)) -> R {
        let _g = self.lock.lock().unwrap_or_else(|e| e.into_inner());
        let (mut st, dirs) = self.store.with(|d| (State::load(d), State::installed_dirs(d)));
        let (r, changed) = f(&mut st, &dirs);
        if changed {
            if defer {
                self.store.update_deferred(st.patch());
            } else {
                self.store.update(st.patch());
            }
        }
        r
    }

    /// Émulateurs de la config.
    pub fn emulators(&self) -> Vec<Emulator> {
        self.store.with(|d| State::load(d).emulators)
    }

    pub fn get(&self, id: &str) -> Option<Emulator> {
        self.emulators().into_iter().find(|e| e.id == id)
    }

    /// Émulateur par défaut d'une console (id), s'il y en a un.
    pub fn default_for(&self, system: &str) -> Option<String> {
        self.store.with(|d| State::load(d).defaults.get(system).and_then(Value::as_str).map(String::from))
    }

    /// Statistiques d'un jeu.
    pub fn stat(&self, game_path: &str) -> Option<Stat> {
        self.store.with(|d| {
            let s = State::load(d).stats.get(game_path)?.clone();
            Some(Stat {
                plays: num(s.get("plays")),
                last: s.get("last").map(|v| num(Some(v))),
                time: s.get("time").map(|v| num(Some(v))),
            })
        })
    }

    /// Statistiques brutes d'un jeu (ce qui part dans « game:exited » : `{ path, stats }`).
    pub fn stat_value(&self, game_path: &str) -> Option<Value> {
        self.store.with(|d| State::load(d).stats.get(game_path).cloned())
    }

    /// Ajoute les émulateurs qui ne sont pas déjà connus (même exécutable et mêmes arguments).
    /// Un émulateur déjà installé par le launcher n'est pas ajouté en double : ses réglages sont importés
    /// dans l'entrée installée.
    pub fn add_detected(&self, list: Vec<Emulator>) -> Detected {
        self.edit(false, |st, dirs| {
            let mut known: std::collections::HashSet<String> = st.emulators.iter().map(key_of).collect();
            let mut out = Detected::default();
            for e in list {
                if !known.insert(key_of(&e)) {
                    continue;
                }
                st.emulators.push(e.clone());
                match st.installed_twin(&e, dirs) {
                    Some(t) => {
                        let (into, into_id) = (st.emulators[t].name.clone(), st.emulators[t].id.clone());
                        st.merge_into(t, &e);
                        out.merged.push(Merged { from: e.name.clone(), into, into_id, from_dir: dirname(&e.exe) });
                    }
                    None => out.added.push(e),
                }
            }
            let changed = !out.added.is_empty() || !out.merged.is_empty();
            (out, changed)
        })
    }

    /// Après le choix de l'exécutable d'une entrée ajoutée à la main : si c'est un émulateur déjà installé
    /// par le launcher, importe ses réglages dans l'installé et supprime l'entrée manuelle.
    pub fn import_if_installed(&self, id: &str) -> Option<Imported> {
        self.edit(false, |st, dirs| {
            let Some(emu) = st.emulators.iter().find(|e| e.id == id).cloned() else { return (None, false) };
            let Some(t) = st.installed_twin(&emu, dirs) else { return (None, false) };
            let from_dir = (!emu.exe.is_empty()).then(|| dirname(&emu.exe));
            let into = IdName { id: st.emulators[t].id.clone(), name: st.emulators[t].name.clone() };
            st.merge_into(t, &emu);
            (Some(Imported { into, from_dir }), true)
        })
    }

    /// Ajoute un émulateur vide à remplir à la main.
    pub fn add_blank(&self) -> Emulator {
        self.edit(false, |st, _| {
            let emu = blank();
            st.emulators.push(emu.clone());
            (emu, true)
        })
    }

    /// Modifie un émulateur. `defer` : écriture différée (saisie au clavier).
    pub fn update(&self, id: &str, patch: &EmulatorPatch, defer: bool) -> bool {
        self.edit(defer, |st, _| {
            let Some(emu) = st.emulators.iter_mut().find(|e| e.id == id) else { return (false, false) };
            if let Some(v) = &patch.name {
                emu.name = v.clone();
            }
            if let Some(v) = &patch.exe {
                emu.exe = v.clone();
            }
            if let Some(v) = &patch.args {
                emu.args = v.clone();
            }
            if let Some(v) = &patch.systems {
                emu.systems = v.clone();
            }
            (true, true)
        })
    }

    pub fn remove(&self, id: &str) {
        self.edit(false, |st, _| {
            st.emulators.retain(|e| e.id != id);
            st.defaults.retain(|_, v| v.as_str() != Some(id));
            ((), true)
        })
    }

    /// `emulator_id` vide ou None : « demander à chaque fois ».
    pub fn set_default(&self, system: &str, emulator_id: Option<&str>) {
        self.edit(false, |st, _| {
            match emulator_id.filter(|s| !s.is_empty()) {
                Some(id) => {
                    st.defaults.insert(system.to_string(), Value::String(id.to_string()));
                }
                None => {
                    st.defaults.remove(system);
                }
            }
            ((), true)
        })
    }

    /// Quel émulateur pour cette console ? `remember` : mémorise le choix comme défaut.
    pub fn resolve_for_launch(&self, system: &str, emulator_id: Option<&str>, remember: bool) -> Resolved {
        let system_name = systems::by_id(system).map(|s| s.name.to_string()).unwrap_or_else(|| system.to_string());
        self.edit(false, |st, _| {
            let candidates: Vec<&Emulator> = st.emulators.iter().filter(|e| e.systems.iter().any(|s| s == system)).collect();
            if candidates.is_empty() {
                return (Resolved::Error { error: format!("Aucun émulateur configuré pour {system_name}. Ajoute-en un dans les réglages.") }, false);
            }
            let def = st.defaults.get(system).and_then(Value::as_str);
            let mut emulator = candidates
                .iter()
                .find(|e| emulator_id.is_some_and(|id| e.id == id))
                .or_else(|| candidates.iter().find(|e| def.is_some_and(|d| e.id == d)))
                .map(|e| (*e).clone());
            if emulator.is_none() && candidates.len() == 1 {
                emulator = Some(candidates[0].clone());
            }
            let Some(emulator) = emulator else {
                let choose = candidates.iter().map(|e| IdName { id: e.id.clone(), name: e.name.clone() }).collect();
                return (Resolved::Choose { choose, system_name: system_name.clone() }, false);
            };
            if remember {
                st.defaults.insert(system.to_string(), Value::String(emulator.id.clone()));
            }
            (Resolved::Emulator { emulator }, remember)
        })
    }

    /// Compte un lancement (et sa date).
    pub fn record_play(&self, game_path: &str) {
        self.edit(false, |st, _| {
            let mut s = st.stats.get(game_path).and_then(Value::as_object).cloned().unwrap_or_default();
            let plays = num(s.get("plays")) + 1;
            s.insert("plays".into(), json!(plays));
            s.insert("last".into(), json!(now_ms()));
            st.stats.insert(game_path.to_string(), Value::Object(s));
            ((), true)
        })
    }

    /// Ajoute la durée d'une session au temps de jeu (ms). Ignoré si le jeu n'a pas de stats.
    pub fn add_playtime(&self, game_path: &str, ms: u64) {
        self.edit(false, |st, _| {
            let Some(s) = st.stats.get_mut(game_path).and_then(Value::as_object_mut) else { return ((), false) };
            if ms == 0 {
                return ((), false);
            }
            let time = num(s.get("time")) + ms;
            s.insert("time".into(), json!(time));
            ((), true)
        })
    }

    /// `emulators:removeAll` : retire toutes les entrées `ids` ; si `installed_id` vient du catalogue,
    /// oublie son installation et, si `delete_files`, efface son dossier (uniquement s'il est dans
    /// `installRoot`). Renvoie `filesError` (None si tout va bien).
    pub fn remove_all(&self, ids: &[String], installed_id: Option<&str>, delete_files: bool) -> Option<String> {
        for id in ids {
            self.remove(id);
        }
        let installed_id = installed_id.filter(|s| !s.is_empty())?;
        let (inst, root) = self.store.with(|d| {
            let inst = d.get("installed").and_then(|m| m.get(installed_id)).cloned();
            let root = d.get("installRoot").and_then(Value::as_str).map(String::from).unwrap_or_default();
            (inst, root)
        });
        let inst = inst?;
        let mut files_error = None;
        if delete_files {
            if let Some(dir) = inst.get("dir").and_then(Value::as_str).filter(|s| !s.is_empty()) {
                let root = std::path::absolute(&root).unwrap_or_else(|_| Path::new(&root).to_path_buf());
                let dir_abs = std::path::absolute(dir).unwrap_or_else(|_| Path::new(dir).to_path_buf());
                let r = root.to_string_lossy().trim_end_matches(['\\', '/']).to_string();
                if dir_abs.to_string_lossy().to_lowercase().starts_with(&format!("{r}{MAIN_SEPARATOR}").to_lowercase()) {
                    if let Err(e) = std::fs::remove_dir_all(&dir_abs) {
                        if e.kind() != std::io::ErrorKind::NotFound {
                            files_error = Some(e.to_string());
                        }
                    }
                } else {
                    files_error = Some("Dossier hors du dossier d'installation : non supprimé.".into());
                }
            }
        }
        self.store.with_mut(|d| {
            if let Some(m) = d.get_mut("installed").and_then(Value::as_object_mut) {
                m.remove(installed_id);
            }
        });
        files_error
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lr_base::store::MemoryAdapter;
    use std::sync::Arc;

    fn emu(id: &str, name: &str, exe: &str, args: &str, systems: &[&str]) -> Emulator {
        Emulator { id: id.into(), name: name.into(), exe: exe.into(), args: args.into(), systems: systems.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }

    fn saved(m: &MemoryAdapter, k: &str) -> Value {
        m.saved().get(k).cloned().unwrap_or(Value::Null)
    }

    #[test]
    fn registre_en_memoire() {
        let mem = Arc::new(MemoryAdapter::default());
        let defaults = json!({ "emulators": [], "defaults": {}, "stats": {}, "romFolders": ["x"] }).as_object().unwrap().clone();
        let store = Store::new(mem.clone(), defaults);
        let reg = Registry::new(store);
        let found = vec![
            emu("1", "RetroArch (snes9x)", r"C:\E\RetroArch\retroarch.exe", r#"-L "{emudir}\cores\snes9x_libretro.dll" -f "{rom}""#, &["snes"]),
            emu("2", "RetroArch (genesis_plus_gx)", r"C:\E\RetroArch\retroarch.exe", r#"-L "{emudir}\cores\genesis_plus_gx_libretro.dll" -f "{rom}""#, &["megadrive"]),
            emu("3", "Dolphin", r"C:\E\Dolphin-x64\Dolphin.exe", r#"-b -e "{rom}""#, &["gamecube", "wii"]),
            emu("4", "PCSX2", r"C:\E\pcsx2\pcsx2-qt.exe", r#"-batch -fullscreen "{rom}""#, &["ps2"]),
            emu("5", "PPSSPP", r"C:\E\ppsspp\PPSSPPWindows64.exe", r#"--fullscreen "{rom}""#, &["psp"]),
        ];
        assert_eq!(reg.add_detected(found.clone()).added.len(), 5);
        assert_eq!(reg.add_detected(found).added.len(), 0, "pas de doublon");
        assert_eq!(saved(&mem, "emulators").as_array().unwrap().len(), 5, "persisté");
        assert_eq!(saved(&mem, "romFolders"), json!(["x"]), "les autres clés sont conservées");

        match reg.resolve_for_launch("n64", None, false) {
            Resolved::Error { error } => assert!(error.contains("Aucun émulateur") && error.contains("Nintendo 64")),
            r => panic!("{r:?}"),
        }
        let name = |r: Resolved| match r {
            Resolved::Emulator { emulator } => emulator,
            r => panic!("{r:?}"),
        };
        assert_eq!(name(reg.resolve_for_launch("ps2", None, false)).name, "PCSX2", "candidat unique");

        let extra = reg.add_blank();
        reg.update(&extra.id, &EmulatorPatch { name: Some("PCSX2 bis".into()), systems: Some(vec!["ps2".into()]), ..Default::default() }, false);
        match reg.resolve_for_launch("ps2", None, false) {
            Resolved::Choose { choose, system_name } => {
                let mut n: Vec<_> = choose.iter().map(|c| c.name.as_str()).collect();
                n.sort();
                assert_eq!(n, vec!["PCSX2", "PCSX2 bis"], "plusieurs candidats : demander");
                assert_eq!(system_name, "PlayStation 2");
                // forme JSON identique au JS
                let v = serde_json::to_value(Resolved::Choose { choose, system_name }).unwrap();
                assert!(v.get("systemName").is_some() && v.get("choose").is_some());
            }
            r => panic!("{r:?}"),
        }
        assert_eq!(name(reg.resolve_for_launch("ps2", Some(&extra.id), true)).id, extra.id);
        assert_eq!(name(reg.resolve_for_launch("ps2", None, false)).id, extra.id, "défaut mémorisé");
        reg.remove(&extra.id);
        assert_eq!(name(reg.resolve_for_launch("ps2", None, false)).name, "PCSX2", "défaut supprimé avec son émulateur");

        reg.record_play("a.iso");
        reg.record_play("a.iso");
        assert_eq!(saved(&mem, "stats")["a.iso"]["plays"], 2);
        reg.add_playtime("a.iso", 90000);
        reg.add_playtime("a.iso", 30000);
        reg.add_playtime("jamais-lance.iso", 5000);
        reg.record_play("a.iso");
        assert_eq!(saved(&mem, "stats")["a.iso"]["time"], 120000, "temps de jeu cumulé et gardé au lancement suivant");
        assert_eq!(saved(&mem, "stats")["a.iso"]["plays"], 3);
        assert!(saved(&mem, "stats").get("jamais-lance.iso").is_none());
        assert_eq!(reg.stat("a.iso").unwrap().time, Some(120000));
    }

    #[test]
    fn emulateur_deja_installe() {
        let root = std::env::temp_dir().join("lr-emus-inst");
        let root_s = root.to_string_lossy().to_string();
        let installed_dolphin = emu("a", "Dolphin", &root.join("dolphin").join("Dolphin.exe").to_string_lossy(), r#"-b -e "{rom}""#, &["gamecube", "wii"]);
        let store = Store::memory(json!({
            "emulators": [installed_dolphin], "defaults": {}, "stats": {},
            "installed": { "dolphin": { "dir": root.join("dolphin").to_string_lossy() } },
            "installRoot": root_s,
        }));
        let reg = Registry::new(store.clone());

        // 1) entrée manuelle ailleurs sur le disque, avec des réglages perso
        let manual = reg.add_blank();
        reg.update(
            &manual.id,
            &EmulatorPatch {
                name: Some("Mon Dolphin".into()),
                exe: Some(r"D:\Jeux\Dolphin\Dolphin.exe".into()),
                args: Some(r#"-e "{rom}" --config Dolphin.Display.Fullscreen=True"#.into()),
                systems: Some(vec!["gamecube".into(), "wii".into(), "ps2".into()]),
            },
            false,
        );
        reg.set_default("wii", Some(&manual.id));
        let r = reg.import_if_installed(&manual.id).unwrap();
        assert_eq!(r.into.id, "a");
        assert_eq!(r.from_dir.as_deref(), Some(r"D:\Jeux\Dolphin"));
        let emus = reg.emulators();
        assert_eq!(emus.len(), 1, "pas de doublon");
        assert_eq!(emus[0].name, "Dolphin", "le nom installé est gardé");
        assert_eq!(emus[0].args, r#"-e "{rom}" --config Dolphin.Display.Fullscreen=True"#, "arguments importés");
        assert_eq!(emus[0].systems, vec!["gamecube", "wii", "ps2"], "consoles fusionnées");
        assert_eq!(reg.default_for("wii").as_deref(), Some("a"), "défaut repointé vers l'installé");

        // 2) un émulateur qui n'est pas installé par le launcher reste une entrée à part
        let other = reg.add_blank();
        reg.update(&other.id, &EmulatorPatch { exe: Some(r"D:\Jeux\PCSX2\pcsx2-qt.exe".into()), ..Default::default() }, false);
        assert_eq!(reg.import_if_installed(&other.id), None);
        assert_eq!(reg.emulators().len(), 2);

        // 3) « Détecter dans un dossier » : même fusion, sans doublon
        let det = reg.add_detected(vec![emu("z", "Dolphin", r"E:\Emus\Dolphin.exe", r#"-b -e "{rom}""#, &["gamecube", "wii"])]);
        assert_eq!(det.added.len(), 0);
        assert_eq!(det.merged[0].into, "Dolphin");
        assert_eq!(det.merged[0].from_dir, r"E:\Emus");
        assert_eq!(reg.emulators().len(), 2);

        // emulators:removeAll : dossier hors de installRoot jamais effacé
        store.update(json!({ "installed": { "dolphin": { "dir": r"C:\Windows" } } }));
        let err = reg.remove_all(&["a".into()], Some("dolphin"), true);
        assert_eq!(err.as_deref(), Some("Dossier hors du dossier d'installation : non supprimé."));
        assert!(store.raw("installed").unwrap().get("dolphin").is_none(), "installation oubliée");
        assert!(reg.get("a").is_none());
    }

    #[test]
    fn under_dir() {
        assert!(under(r"C:\Emus\Dolphin\Dolphin.exe", r"c:\emus\dolphin\"));
        assert!(!under(r"C:\Emus\Dolphin2\Dolphin.exe", r"C:\Emus\Dolphin"));
        assert!(!under("", r"C:\x"));
    }
}
