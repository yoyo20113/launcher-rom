//! Backend du launcher (port de main.js) : une méthode par commande de `window.api` (preload.js).
//!
//! Chaque méthode renvoie le même objet JSON que le handler `ipcMain.handle` correspondant, pour que
//! l'interface garde la logique de renderer/app.js. Les méthodes sont appelées hors du thread de
//! l'interface (voir `app::App::call`) : elles peuvent bloquer (réseau, disque, boîtes de dialogue rfd).
//! Les tâches longues (identification, installation, déchiffrement, shop, jaquettes) envoient leur
//! progression par `emit(canal, valeur)` : mêmes noms de canaux que `webContents.send` en JS
//! (`library:identifyProgress`, `install:progress`, `decrypt:progress`, `shop:progress`, `covers:progress`,
//! `game:exited`, `library:identified`).
//!
//! Les commandes s'appuient sur lr-emus (registre, installation, BIOS, déchiffreur), lr-roms (scan, identification,
//! jaquettes, RetroAchievements, contenu, shop) et lr-player (fiche du jeu, mods, triches, sauvegardes, compte RA).

use crate::model::GameRef;
use anyhow::{anyhow, Result};
use lr_base::{paths, Store};
use serde_json::{json, Map, Value};
use lr_emus::registry::{EmulatorPatch, Resolved};
use lr_emus::{installer, Registry};
use lr_roms::{coverbuild, romshop, GameContent, Library, RetroAchievements, SharedHttp};
use lr_player::{cheatinstall, gamelists, modfolders, savefolder, saves, userdata, GameMeta, Mods, RaConnect};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// Envoi d'un événement à l'interface (canal, valeur).
pub type Emit = Arc<dyn Fn(&str, Value) + Send + Sync>;

pub struct Backend {
    pub store: Store,
    emit: Emit,
    registry: Arc<Registry>,
    catalog: installer::Catalog,
    meta: GameMeta,
    lib: Library,
    retro: RetroAchievements,
    content: GameContent,
    http: SharedHttp,
    /// Identification en tâche de fond : en cours, et un nouveau tour demandé pendant ce temps.
    identifying: AtomicBool,
    identify_again: AtomicBool,
    covers_cancel: Arc<AtomicBool>,
    covers_result: Mutex<Option<Value>>,
    mods: Mods,
    ra_connect: RaConnect,
    covers_running: AtomicBool,
    /// Une ROM du Shop à la fois : les suivantes attendent leur tour.
    shop_queue: Mutex<()>,
}

/// `Progress` des crates -> forme attendue par l'interface ({ id, phase, pct } ; `phase` = libellé affiché).
fn progress_json(p: &lr_base::Progress) -> Value {
    let phase = if p.message.is_empty() { &p.stage } else { &p.message };
    json!({ "id": p.id, "phase": phase, "stage": p.stage, "pct": p.ratio.map(|r| r * 100.0) })
}

fn err_json(e: anyhow::Error) -> Value {
    json!({ "ok": false, "error": e.to_string() })
}

fn default_config() -> Map<String, Value> {
    let v = json!({
        "romFolders": [],
        "emulators": [],
        "defaults": {},
        "stats": {},
        "installed": {},
        "installRoot": paths::default_install_root().to_string_lossy(),
    });
    v.as_object().cloned().unwrap_or_default()
}

impl Backend {
    pub fn new(emit: Emit) -> Arc<Self> {
        let store = Store::file(paths::config_file(), default_config());
        let http = lr_roms::default_http();
        let cache = paths::cache_dir();
        let be = Arc::new(Backend {
            lib: Library::new(store.clone(), &cache, paths::cover_db_dir(), http.clone()),
            retro: RetroAchievements::new(store.clone(), &cache, http.clone()),
            content: GameContent::new(store.clone(), &cache, http.clone()),
            http,
            identifying: AtomicBool::new(false),
            identify_again: AtomicBool::new(false),
            covers_cancel: Arc::new(AtomicBool::new(false)),
            covers_result: Mutex::new(None),
            registry: Arc::new(Registry::new(store.clone())),
            catalog: installer::Catalog::new(),
            meta: GameMeta::new(store.clone(), paths::covers_dir()),
            mods: Mods::new(store.clone(), paths::mods_dir()),
            ra_connect: RaConnect::new(store.clone(), Arc::new(lr_player::DpapiProtect)),
            store,
            emit,
            covers_running: AtomicBool::new(false),
            shop_queue: Mutex::new(()),
        });
        // Nettoie les téléchargements interrompus d'une session précédente
        installer::clean_downloads(&be.install_root());
        // Émulateurs ouverts une première fois depuis la dernière fois : on les connecte au compte RetroAchievements
        let b2 = be.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(2));
            b2.ra_sync_all(None);
        });
        be
    }

    fn send(&self, channel: &str, payload: Value) {
        (self.emit)(channel, payload)
    }

    /// Copie complète de la configuration (l'objet `config` que main.js renvoie à l'interface).
    pub fn config(&self) -> Value {
        Value::Object(self.store.snapshot())
    }

    fn install_root(&self) -> PathBuf {
        self.store.get::<String>("installRoot").filter(|s| !s.is_empty()).map(PathBuf::from).unwrap_or_else(paths::default_install_root)
    }

    fn emu_by_id(&self, id: &str) -> Option<lr_base::Emulator> {
        self.registry.get(id)
    }

    /// Compte RetroAchievements dans un émulateur (raConnect.sync de main.js).
    fn ra_sync(&self, emu: Option<&lr_base::Emulator>) {
        if let Some(e) = emu {
            self.ra_connect.sync(e);
        }
    }

    /// Compte RetroAchievements dans plusieurs émulateurs (raConnect.syncAll) : [{ id, name, status, error? }].
    fn ra_sync_all(&self, list: Option<&[lr_base::Emulator]>) -> Value {
        serde_json::to_value(self.ra_connect.sync_all(list)).unwrap_or(Value::Array(vec![]))
    }

    /// `metaCall` de main.js : { ok, value, config } ou { ok: false, error, config }.
    fn meta_reply<T: serde::Serialize>(&self, r: Result<T>) -> Result<Value> {
        Ok(match r {
            Ok(v) => json!({ "ok": true, "value": v, "config": self.config() }),
            Err(e) => json!({ "ok": false, "error": e.to_string(), "config": self.config() }),
        })
    }

    /// Émulateur qui lancera ce jeu, ou la réponse à renvoyer (erreur / choix à faire).
    fn resolve(&self, system: &str, emulator_id: Option<&str>) -> std::result::Result<lr_base::Emulator, Value> {
        match self.registry.resolve_for_launch(system, emulator_id, false) {
            Resolved::Error { error } => Err(json!({ "ok": false, "error": error })),
            Resolved::Choose { choose, system_name } => Err(json!({ "ok": false, "choose": choose, "systemName": system_name })),
            Resolved::Emulator { emulator } => Ok(emulator),
        }
    }

    /// À la fermeture : écrit ce qui est en attente, arrête la construction des jaquettes.
    pub fn shutdown(&self) {
        self.store.flush();
        self.lib.identifier.flush();
        // la base de jaquettes reprendra au prochain téléchargement
        self.covers_cancel.store(true, Ordering::SeqCst);
    }

    // ---------- app:init, config:save ----------

    /// `app:init`
    pub fn init(&self) -> Result<Value> {
        let systems: Vec<Value> = lr_base::systems::SYSTEMS
            .iter()
            .map(|s| json!({ "id": s.id, "name": s.name, "color": s.color, "ext": s.ext, "shared": s.shared }))
            .collect();
        let presets: Vec<Value> =
            lr_base::profiles::presets().map(|p| json!({ "name": p.name, "systems": p.systems, "args": p.args })).collect();
        Ok(json!({
            "config": self.config(),
            "systems": systems,
            "presets": presets,
            "configPath": paths::config_file().to_string_lossy(),
        }))
    }

    /// `config:save` : seulement les réglages simples (dossiers de ROMs, dossier d'installation).
    pub fn save_config(&self, partial: Value) -> Result<Value> {
        let mut patch = Map::new();
        if let Some(f) = partial.get("romFolders").filter(|v| v.is_array()) {
            patch.insert("romFolders".into(), f.clone());
        }
        if let Some(r) = partial.get("installRoot").filter(|v| v.as_str().is_some_and(|s| !s.is_empty())) {
            patch.insert("installRoot".into(), r.clone());
        }
        self.store.update(Value::Object(patch));
        Ok(self.config())
    }

    // ---------- Registre des émulateurs (lr-emus) ----------

    /// `registry:update`
    pub fn update_emulator(&self, id: &str, patch: Value) -> Result<Value> {
        let p: EmulatorPatch = serde_json::from_value(patch)?;
        let exe = p.exe.is_some();
        self.registry.update(id, &p, true);
        if exe {
            self.ra_sync(self.registry.get(id).as_ref()); // exécutable choisi à la main
        }
        Ok(self.config())
    }
    /// `registry:importIfInstalled` -> { result, config }
    pub fn import_if_installed(&self, id: &str) -> Result<Value> {
        let r = self.registry.import_if_installed(id);
        Ok(json!({ "result": r, "config": self.config() }))
    }
    /// `registry:remove`
    pub fn remove_emulator(&self, id: &str) -> Result<Value> {
        self.registry.remove(id);
        Ok(self.config())
    }
    /// `emulators:removeAll` -> { config, filesError }
    pub fn remove_emulator_all(&self, ids: Vec<String>, installed_id: Option<String>, delete_files: bool) -> Result<Value> {
        let files_error = self.registry.remove_all(&ids, installed_id.as_deref(), delete_files);
        Ok(json!({ "config": self.config(), "filesError": files_error }))
    }
    /// `registry:setDefault`
    pub fn set_default(&self, system: &str, id: &str) -> Result<Value> {
        self.registry.set_default(system, Some(id).filter(|s| !s.is_empty()));
        Ok(self.config())
    }
    /// `emulators:new` -> { emulator, config }
    pub fn new_emulator(&self) -> Result<Value> {
        let emu = self.registry.add_blank();
        Ok(json!({ "emulator": emu, "config": self.config() }))
    }
    /// `emulators:detect` -> { added, merged, ra, config }
    pub fn detect_emulators(&self, folder: &str) -> Result<Value> {
        let d = self.registry.add_detected(lr_emus::detect_emulators(Path::new(folder)));
        let ra = self.ra_sync_all(Some(&d.added));
        Ok(json!({ "added": d.added, "merged": d.merged, "ra": ra, "config": self.config() }))
    }
    /// `emulators:open` -> { ok, emulator } | { ok: false, error }
    pub fn open_emulator(&self, id: &str) -> Result<Value> {
        let emu = self.registry.get(id);
        self.ra_sync(emu.as_ref());
        Ok(match lr_emus::emulators::open_alone(emu.as_ref()) {
            Ok(name) => json!({ "ok": true, "emulator": name }),
            Err(e) => err_json(e),
        })
    }

    // ---------- Import des réglages d'un autre émulateur (lr-player : userdata) ----------

    /// `userdata:can` -> { id: bool }
    pub fn can_import(&self, ids: Vec<String>) -> Result<Value> {
        let mut out = Map::new();
        for id in ids {
            let ok = self.emu_by_id(&id).map(|e| userdata::can_import(&e)).unwrap_or(false);
            out.insert(id, Value::Bool(ok));
        }
        Ok(Value::Object(out))
    }
    /// `userdata:plan`
    pub fn plan_import(&self, target_id: &str, source_dir: &str) -> Result<Value> {
        match self.emu_by_id(target_id) {
            Some(t) => Ok(serde_json::to_value(userdata::plan_import(&t, source_dir))?),
            None => Ok(json!({ "ok": false, "error": "Émulateur introuvable." })),
        }
    }
    /// `userdata:apply`
    pub fn apply_import(&self, target_id: &str, source_dir: &str, ids: Vec<String>, replace_ids: Vec<String>) -> Result<Value> {
        match self.emu_by_id(target_id) {
            Some(t) => Ok(serde_json::to_value(userdata::apply_import(&t, source_dir, &ids, &replace_ids))?),
            None => Ok(json!({ "ok": false, "error": "Émulateur introuvable." })),
        }
    }

    // ---------- BIOS & clés (lr-emus : extras) ----------

    /// `extras:missing` -> { id: [ { label, why, dest, how? } ] }
    pub fn missing_deps(&self, ids: Vec<String>) -> Result<Value> {
        let mut out = Map::new();
        for id in ids {
            let m = lr_emus::extras::missing_dependencies(self.registry.get(&id).as_ref());
            out.insert(id, serde_json::to_value(m)?);
        }
        Ok(Value::Object(out))
    }
    /// `extras:scan` -> { ok, items } | { ok: false, error }
    pub fn scan_extras(&self, folder: &str) -> Result<Value> {
        if folder.is_empty() || !Path::new(folder).exists() {
            return Ok(json!({ "ok": false, "error": "Dossier introuvable." }));
        }
        let items = lr_emus::extras::plan_extras(Path::new(folder), &self.registry.emulators());
        Ok(json!({ "ok": true, "items": items }))
    }
    /// `extras:apply` -> { ok, copied, failed }
    pub fn apply_extras(&self, folder: &str) -> Result<Value> {
        if folder.is_empty() || !Path::new(folder).exists() {
            return Ok(json!({ "ok": false, "error": "Dossier introuvable." }));
        }
        let plan = lr_emus::extras::plan_extras(Path::new(folder), &self.registry.emulators());
        let r = lr_emus::extras::apply_extras(plan);
        Ok(json!({ "ok": true, "copied": r.copied, "failed": r.failed }))
    }

    // ---------- Personnalisation d'un jeu (lr-player : gamemeta) ----------

    /// `game:setName`
    pub fn set_game_name(&self, game_path: &str, name: &str) -> Result<Value> {
        self.meta.set_name(game_path, name);
        Ok(self.config())
    }
    /// `game:pickCover` -> { ok, config } | { ok: false, canceled } | { ok: false, error }
    pub fn pick_game_cover(&self, game_path: &str) -> Result<Value> {
        let r = rfd::FileDialog::new()
            .set_title("Choisir une image pour ce jeu")
            .add_filter("Images", &["png", "jpg", "jpeg", "webp"])
            .pick_file();
        let Some(file) = r else { return Ok(json!({ "ok": false, "canceled": true, "config": self.config() })) };
        Ok(match self.meta.set_cover(game_path, &file.to_string_lossy()) {
            Ok(()) => json!({ "ok": true, "config": self.config() }),
            Err(e) => json!({ "ok": false, "error": e.to_string(), "config": self.config() }),
        })
    }
    /// `game:clearCover`
    pub fn clear_game_cover(&self, game_path: &str) -> Result<Value> {
        self.meta.clear_cover(game_path);
        Ok(self.config())
    }
    /// `game:setFavorite`
    pub fn set_favorite(&self, game_path: &str, value: bool) -> Result<Value> {
        self.meta.toggle_favorite(game_path, Some(value));
        Ok(self.config())
    }
    /// `game:setStatus` -> { ok, value, config } | { ok: false, error, config }
    pub fn set_game_status(&self, game_path: &str, status: &str) -> Result<Value> {
        self.meta_reply(self.meta.set_status(game_path, status))
    }
    /// `game:setNotes`
    pub fn set_game_notes(&self, game_path: &str, text: &str) -> Result<Value> {
        self.meta.set_notes(game_path, text);
        self.meta_reply(Ok(()))
    }
    /// `game:setVersionChoice`
    pub fn set_version_choice(&self, group: &str, game_path: &str) -> Result<Value> {
        self.meta_reply(self.meta.set_version_choice(group, game_path))
    }
    /// `game:setRating`
    pub fn set_game_rating(&self, game_path: &str, rating: u8) -> Result<Value> {
        self.meta_reply(self.meta.set_rating(game_path, rating as f64))
    }
    /// `collection:create` -> { ok, value: nom }
    pub fn create_collection(&self, name: &str, game_path: Option<&str>) -> Result<Value> {
        let r = self.meta.create_collection(name).and_then(|n| {
            if let Some(p) = game_path.filter(|p| !p.is_empty()) {
                self.meta.set_in_collection(p, &n, true)?;
            }
            Ok(n)
        });
        self.meta_reply(r)
    }
    /// `collection:rename` -> { ok, value: nouveau nom }
    pub fn rename_collection(&self, name: &str, to: &str) -> Result<Value> {
        self.meta_reply(self.meta.rename_collection(name, to))
    }
    /// `collection:delete`
    pub fn delete_collection(&self, name: &str) -> Result<Value> {
        self.meta.delete_collection(name);
        self.meta_reply(Ok(()))
    }
    /// `collection:toggle`
    pub fn toggle_in_collection(&self, game_path: &str, name: &str, value: bool) -> Result<Value> {
        self.meta_reply(self.meta.set_in_collection(game_path, name, value))
    }

    // ---------- RetroAchievements (lr-roms : retroachievements ; lr-player : raconnect) ----------

    /// `ra:status` -> { user, hasKey }
    pub fn ra_status(&self) -> Result<Value> {
        Ok(serde_json::to_value(self.retro.status())?)
    }
    /// `ra:save` -> { ok, user } | { ok, cleared } | { ok: false, error }
    pub fn ra_save(&self, user: &str, key: &str) -> Result<Value> {
        Ok(serde_json::to_value(self.retro.save(user, key))?)
    }
    /// `ra:game` -> { status: ok | nocreds | unsupported | nogame | error, … }
    pub fn ra_game(&self, game: GameRef) -> Result<Value> {
        Ok(serde_json::to_value(self.retro.for_game(&base_game(&game)))?)
    }
    /// `ra:connectStatus` -> { connected, user, emulators }
    pub fn ra_connect_status(&self) -> Result<Value> {
        let st = self.ra_connect.status();
        Ok(json!({ "user": st.user, "connected": st.connected, "emulators": self.ra_sync_all(None) }))
    }
    /// `ra:connect` -> { ok, user, emulators } | { ok: false, error }
    pub fn ra_connect(&self, user: &str, password: &str) -> Result<Value> {
        Ok(serde_json::to_value(self.ra_connect.login(user, password))?)
    }
    /// `ra:disconnect`
    pub fn ra_disconnect(&self) -> Result<Value> {
        self.ra_connect.logout();
        Ok(json!({ "ok": true }))
    }

    // ---------- Sauvegardes (lr-player : saves) ----------

    /// Contexte des sauvegardes : la bibliothèque (scan), les émulateurs, les défauts.
    fn saves_ctx(&self) -> Result<saves::SavesCtx> {
        Ok(saves::SavesCtx {
            games: self.library_games()?,
            emulators: self.registry.emulators(),
            defaults: self.store.get_or_default("defaults"),
        })
    }

    /// `saves:export`
    pub fn export_saves(&self) -> Result<Value> {
        let r = (|| -> Result<Value> {
            let found = saves::collect_saves(&self.saves_ctx()?);
            if found.items.is_empty() {
                return Ok(json!({ "ok": false, "error": "Aucune sauvegarde trouvée pour les jeux de ta bibliothèque." }));
            }
            let day = chrono::Local::now().format("%Y-%m-%d");
            let docs = dirs_documents();
            let dest = rfd::FileDialog::new()
                .set_title("Où enregistrer les sauvegardes ?")
                .set_directory(&docs)
                .set_file_name(format!("Sauvegardes-{day}.zip"))
                .add_filter("Archive zip", &["zip"])
                .save_file();
            let Some(dest) = dest else { return Ok(json!({ "ok": false, "canceled": true })) };
            saves::write_export(&found.items, &dest)?;
            Ok(json!({ "ok": true, "file": dest.to_string_lossy(), "files": found.items.len(), "games": found.games, "consoles": found.consoles }))
        })();
        Ok(r.unwrap_or_else(err_json))
    }
    /// `saves:import`
    pub fn import_saves(&self) -> Result<Value> {
        let files = rfd::FileDialog::new()
            .set_title("Choisir un export de sauvegardes (.zip) ou des sauvegardes seules")
            .add_filter(
                "Sauvegardes",
                &["zip", "srm", "sav", "dsv", "eep", "fla", "mpk", "sra", "rtc", "mcr", "nv", "state", "state1", "state2", "state3", "auto"],
            )
            .add_filter("Tous", &["*"])
            .pick_files();
        let Some(files) = files else { return Ok(json!({ "ok": false, "canceled": true })) };
        let files: Vec<String> = files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
        let r = (|| -> Result<Value> {
            let rep = saves::import_saves(&files, &self.saves_ctx()?)?;
            let mut v = serde_json::to_value(rep)?;
            v["ok"] = json!(true);
            Ok(v)
        })();
        Ok(r.unwrap_or_else(err_json))
    }

    // ---------- Page d'un jeu ----------

    /// `game:info` : taille sur le disque (un .cue/.gdi/.m3u compte aussi les fichiers qu'il référence).
    pub fn game_info(&self, game_path: &str) -> Result<Value> {
        Ok(serde_json::to_value(lr_roms::game_info(game_path))?)
    }

    /// `game:reveal` : affiche le fichier dans l'explorateur.
    pub fn reveal_game(&self, game_path: &str) -> Result<Value> {
        show_item_in_folder(game_path);
        Ok(Value::Null)
    }

    /// `content:cheats` -> { status, count, name, groups }
    pub fn game_cheats(&self, game: GameRef) -> Result<Value> {
        Ok(serde_json::to_value(self.content.cheats(&base_game(&game)))?)
    }
    /// `content:manual`
    pub fn game_manual(&self, game: GameRef) -> Result<Value> {
        Ok(serde_json::to_value(self.content.manual(&base_game(&game)))?)
    }
    /// `content:openManual` : le manuel s'ouvre dans le lecteur PDF de Windows (ou le navigateur pour une
    /// liseuse en ligne) au lieu d'une fenêtre Electron.
    pub fn open_manual(&self, game: GameRef, id: &str, _title: &str) -> Result<Value> {
        let r = self.content.manual_file(&base_game(&game), id).and_then(|m| {
            let target = m.file.or(m.url).ok_or_else(|| anyhow!("Manuel introuvable."))?;
            open_path(&target)
        });
        Ok(match r {
            Ok(()) => json!({ "ok": true }),
            Err(e) => err_json(e),
        })
    }
    /// `content:pickManual`
    pub fn pick_manual(&self, game_path: &str) -> Result<Value> {
        let r = rfd::FileDialog::new().set_title("Choisir le manuel (PDF)").add_filter("PDF", &["pdf"]).pick_file();
        let Some(f) = r else { return Ok(json!({ "ok": false })) };
        self.content.set_manual(game_path, Some(&f.to_string_lossy()));
        Ok(json!({ "ok": true }))
    }
    /// `content:clearManual`
    pub fn clear_manual(&self, game_path: &str) -> Result<Value> {
        self.content.set_manual(game_path, None);
        Ok(json!({ "ok": true }))
    }
    /// Émulateur qui reçoit les codes de triche : celui choisi pour la console, sinon (plusieurs émulateurs
    /// sans défaut) le premier qui sait les recevoir.
    fn cheat_emulator(&self, system: &str, emulator_id: Option<&str>) -> Option<lr_base::Emulator> {
        if let Some(e) = emulator_id.and_then(|id| self.emu_by_id(id)) {
            return Some(e);
        }
        if let Some(e) = self.registry.default_for(system).and_then(|id| self.emu_by_id(&id)) {
            return Some(e);
        }
        let list: Vec<lr_base::Emulator> = self.registry.emulators().into_iter().filter(|e| e.systems.iter().any(|s| s == system)).collect();
        list.iter().find(|e| cheatinstall::supports(e)).cloned().or_else(|| list.first().cloned())
    }
    /// `cheats:state` -> { emulator, supported, active }
    pub fn cheat_state(&self, game: GameRef, emulator_id: Option<String>) -> Result<Value> {
        let Some(emu) = self.cheat_emulator(&game.system, emulator_id.as_deref()) else {
            return Ok(json!({ "emulator": null, "supported": false, "active": [] }));
        };
        Ok(json!({ "emulator": emu.name, "supported": cheatinstall::supports(&emu), "active": cheatinstall::active_cheats(&emu, &game.path) }))
    }
    /// `cheats:use`
    pub fn use_cheat(&self, game: GameRef, emulator_id: Option<String>, cheat: Value, on: bool) -> Result<Value> {
        let Some(emu) = self.cheat_emulator(&game.system, emulator_id.as_deref()) else {
            return Ok(json!({ "ok": false, "error": "Aucun émulateur configuré pour cette console." }));
        };
        let cheat: cheatinstall::Cheat = serde_json::from_value(cheat).unwrap_or_default();
        Ok(match cheatinstall::use_cheat(&emu, &game.path, &cheat, on) {
            Ok(u) => json!({ "ok": true, "emulator": emu.name, "active": u.active, "file": u.file, "single": u.single }),
            Err(e) => json!({ "ok": false, "emulator": emu.name, "error": e.to_string() }),
        })
    }

    // ---------- Mods (lr-player : mods, modfolders) ----------

    /// Émulateur qui reçoit les mods en dossier (Switch, 3DS).
    fn mod_emulator(&self, system: &str) -> Result<lr_base::Emulator> {
        if let Some(e) = self.registry.default_for(system).and_then(|id| self.emu_by_id(&id)).filter(modfolders::supports) {
            return Ok(e);
        }
        self.registry.emulators().into_iter().find(|e| e.systems.iter().any(|s| s == system) && modfolders::supports(e)).ok_or_else(|| {
            anyhow!("Les mods en dossier ne marchent pas encore avec les émulateurs de cette console (Switch : Ryujinx, Yuzu et forks ; 3DS : Azahar / Citra).")
        })
    }

    fn mods_reply(&self, game_path: &str, error: &str, extra: Value) -> Value {
        let mut v = json!({ "ok": error.is_empty(), "error": error, "mods": self.mods.list(game_path) });
        if let (Some(o), Value::Object(x)) = (v.as_object_mut(), extra) {
            o.extend(x);
        }
        v
    }

    /// Active (installe chez l'émulateur) ou désactive un mod en dossier.
    fn set_folder_mod(&self, game_path: &str, system: &str, m: &lr_player::mods::ModEntry, enabled: bool) -> Result<()> {
        if !enabled {
            modfolders::uninstall(m.installed.as_ref());
            self.mods.set_installed(game_path, &m.id, None);
            return Ok(());
        }
        if m.installed.is_some() {
            return Ok(());
        }
        let inst = modfolders::install(&self.mod_emulator(system)?, game_path, &m.name, &m.file)?;
        self.mods.set_installed(game_path, &m.id, Some(inst));
        Ok(())
    }

    /// `mods:list` -> { ok, error, mods }
    pub fn list_mods(&self, game_path: &str) -> Result<Value> {
        Ok(self.mods_reply(game_path, "", json!({})))
    }
    /// `mods:add` (files vide : boîte de dialogue ; pick = "folder" pour un dossier)
    pub fn add_mods(&self, game: GameRef, files: Vec<String>, pick: Option<String>) -> Result<Value> {
        let gp = game.path.as_str();
        let mut picked = files;
        if picked.is_empty() {
            let r = if pick.as_deref() == Some("folder") {
                rfd::FileDialog::new().set_title("Choisir le dossier du mod").pick_folder().map(|p| vec![p])
            } else {
                rfd::FileDialog::new()
                    .set_title("Choisir un mod")
                    .add_filter("Patchs et archives (IPS, BPS, UPS, ZIP, 7Z, RAR)", &["ips", "bps", "ups", "zip", "7z", "rar"])
                    .add_filter("Tous les fichiers", &["*"])
                    .pick_files()
            };
            let Some(r) = r else { return Ok(self.mods_reply(gp, "", json!({ "added": 0 }))) };
            picked = r.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        }
        let extract = |a: &Path, d: &Path| lr_emus::extract(a, d);
        let archive = regex::Regex::new(r"(?i)\.(zip|7z|rar)$").unwrap();
        let mut errors: Vec<String> = vec![];
        let mut added = 0;
        for f in &picked {
            let r = (|| -> Result<()> {
                let is_folder = std::fs::metadata(f)?.is_dir();
                if is_folder || archive.is_match(f) {
                    let before: std::collections::HashSet<String> = self.mods.list(gp).into_iter().map(|m| m.id).collect();
                    if self.mods.add_folder(gp, f, &extract)? == "folder" {
                        if let Some(m) = self.mods.list(gp).into_iter().find(|x| !before.contains(&x.id)) {
                            if let Some(entry) = self.mods.get(gp, &m.id) {
                                if let Err(e) = self.set_folder_mod(gp, &game.system, &entry, true) {
                                    errors.push(format!("« {} » ajouté mais pas activé : {e}", m.name));
                                }
                            }
                        }
                    }
                } else {
                    self.mods.add(gp, f)?;
                }
                Ok(())
            })();
            match r {
                Ok(()) => added += 1,
                Err(e) => errors.push(e.to_string()),
            }
        }
        Ok(self.mods_reply(gp, &errors.join("\n"), json!({ "added": added })))
    }
    /// `mods:toggle`
    pub fn toggle_mod(&self, game: GameRef, id: &str, enabled: bool) -> Result<Value> {
        let r = match self.mods.get(&game.path, id) {
            Some(m) if m.kind == "folder" => self.set_folder_mod(&game.path, &game.system, &m, enabled),
            _ => {
                self.mods.set_enabled(&game.path, id, enabled);
                Ok(())
            }
        };
        Ok(self.mods_reply(&game.path, &r.err().map(|e| e.to_string()).unwrap_or_default(), json!({})))
    }
    /// `mods:remove`
    pub fn remove_mod(&self, game: GameRef, id: &str) -> Result<Value> {
        if let Some(m) = self.mods.get(&game.path, id) {
            if m.installed.is_some() {
                modfolders::uninstall(m.installed.as_ref());
            }
        }
        self.mods.remove(&game.path, id);
        Ok(self.mods_reply(&game.path, "", json!({})))
    }

    // ---------- Dossier de sauvegarde, réglages dans l'émulateur (lr-player : savefolder, gamelists) ----------

    /// `game:openSaveFolder` : dossier de sauvegarde du jeu dans l'émulateur qui le lance (lecture seule).
    pub fn open_save_folder(&self, game: GameRef, emulator_id: Option<String>) -> Result<Value> {
        let emu = match self.resolve(&game.system, emulator_id.as_deref()) {
            Ok(e) => e,
            Err(v) => return Ok(v),
        };
        let loc = match savefolder::find_save(&emu, &game.path) {
            Ok(l) => l,
            Err(e) => return Ok(json!({ "ok": false, "error": e.to_string(), "emulator": emu.name })),
        };
        if loc.file {
            show_item_in_folder(&loc.path);
        } else if let Err(e) = open_path(&loc.path) {
            return Ok(json!({ "ok": false, "error": e.to_string(), "emulator": emu.name }));
        }
        let mut v = serde_json::to_value(&loc)?;
        v["ok"] = json!(true);
        v["emulator"] = json!(emu.name);
        Ok(v)
    }

    /// Ouvre l'émulateur seul (sans ROM), pour ses propres réglages.
    fn open_emulator_alone(&self, emu: &lr_base::Emulator) -> Value {
        self.ra_sync(Some(emu));
        match lr_emus::emulators::open_alone(Some(emu)) {
            Ok(name) => json!({ "ok": true, "emulator": name }),
            Err(e) => err_json(e),
        }
    }

    /// `game:openEmulator` : ajoute le jeu à la liste de l'émulateur qui le lancerait, puis l'ouvre ; si
    /// l'émulateur le permet, ouvre directement la fenêtre du jeu (réglages ou packs graphiques).
    pub fn open_game_emulator(&self, game: GameRef, emulator_id: Option<String>, graphic_packs: bool) -> Result<Value> {
        let emu = match self.resolve(&game.system, emulator_id.as_deref()) {
            Ok(e) => e,
            Err(v) => return Ok(v),
        };
        let list = gamelists::add_to_game_list(&emu, &game.path);
        if list.status == "running" {
            return Ok(json!({
                "ok": false,
                "error": format!("{} est déjà ouvert : ferme-le puis réessaie, pour que « {} » s'ajoute à sa liste.", emu.name, game.name),
            }));
        }
        // Déjà ouvert (et le jeu déjà dans sa liste) : on s'en sert au lieu d'en lancer un second
        let mut res = if gamelists::is_running(&emu.exe) { json!({ "ok": true, "emulator": emu.name }) } else { self.open_emulator_alone(&emu) };
        if !b_ok(&res) {
            return Ok(res);
        }
        let what = if graphic_packs { gamelists::Window::GraphicPacks } else { gamelists::Window::Settings };
        if graphic_packs {
            res["graphicPacks"] = serde_json::to_value(gamelists::cemu_graphic_packs(&emu))?;
        }
        if (list.status == "added" || list.status == "present") && gamelists::can_open_in_emulator(&emu, what) {
            res["auto"] = serde_json::to_value(gamelists::open_in_emulator(&emu, &game.path, what, 45))?;
        }
        res["list"] = serde_json::to_value(&list)?;
        Ok(res)
    }

    // ---------- Bibliothèque (lr-roms : scanner, identify) ----------

    /// Jeux de la bibliothèque, comme le scanner les trouve (pour les sauvegardes, sans jaquettes).
    fn library_games(&self) -> Result<Vec<lr_base::Game>> {
        Ok(lr_roms::scan_library(&self.lib.rom_folders(), &lr_roms::ScanOptions::default()).games)
    }

    /// Fichiers pas encore lus / listes officielles manquantes : en tâche de fond, puis l'interface rescanne.
    fn identify_in_background(self: &Arc<Self>, games: Vec<lr_base::Game>) {
        if self.identifying.load(Ordering::SeqCst) {
            self.identify_again.store(true, Ordering::SeqCst);
            return;
        }
        if !self.lib.identifier.needs_work(&games) {
            return;
        }
        self.identifying.store(true, Ordering::SeqCst);
        let me = self.clone();
        std::thread::spawn(move || {
            let on_progress = |p: lr_base::Progress| {
                let (done, total) = split_counts(&p.message);
                me.send("library:identifyProgress", json!({ "done": done, "total": total }));
            };
            let changed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| me.lib.identifier.prepare(&games, &on_progress))).unwrap_or(false);
            if changed {
                me.send("library:identified", Value::Null);
            }
            me.identifying.store(false, Ordering::SeqCst);
            me.send("library:identifyProgress", Value::Null);
            if me.identify_again.swap(false, Ordering::SeqCst) {
                let games = me.lib.scan(&me.lib.rom_folders()).games;
                me.identify_in_background(games);
            }
        });
    }

    /// `library:scan` -> { games, unknown, missingFolders, identifying }
    pub fn scan(self: &Arc<Self>) -> Result<Value> {
        let r = self.lib.scan(&self.lib.rom_folders());
        self.identify_in_background(r.games.clone());
        let mut v = serde_json::to_value(&r)?;
        v["identifying"] = json!(self.identifying.load(Ordering::SeqCst));
        Ok(v)
    }
    /// `identity:search` -> [titres]
    pub fn search_titles(&self, system: &str, query: &str) -> Result<Value> {
        Ok(serde_json::to_value(self.lib.identifier.search(system, query))?)
    }
    /// `identity:choose` (title None : détection automatique ; "" : garder le nom du fichier)
    pub fn choose_title(&self, game_path: &str, title: Option<String>) -> Result<Value> {
        self.lib.identifier.choose(game_path, title.as_deref());
        Ok(self.config())
    }

    // ---------- Fichiers et boîtes de dialogue ----------

    /// `fs:exists`
    pub fn exists(&self, paths: Vec<String>) -> Result<Value> {
        Ok(Value::Array(paths.iter().map(|p| Value::Bool(!p.is_empty() && Path::new(p).exists())).collect()))
    }
    /// `dialog:folder`
    pub fn pick_folder(&self, title: &str) -> Result<Value> {
        let r = rfd::FileDialog::new().set_title(title).pick_folder();
        Ok(r.map(|p| Value::String(p.to_string_lossy().into())).unwrap_or(Value::Null))
    }
    /// `dialog:exe`
    pub fn pick_exe(&self) -> Result<Value> {
        let r = rfd::FileDialog::new()
            .set_title("Choisir l'exécutable de l'émulateur")
            .add_filter("Programmes", &["exe", "bat", "cmd"])
            .add_filter("Tous", &["*"])
            .pick_file();
        Ok(r.map(|p| Value::String(p.to_string_lossy().into())).unwrap_or(Value::Null))
    }
    /// `dialog:rom3ds`
    pub fn pick_rom3ds(&self) -> Result<Value> {
        let r = rfd::FileDialog::new()
            .set_title("Choisir la ROM 3DS à déchiffrer")
            .add_filter("ROM 3DS", &["3ds", "cci", "cxi"])
            .add_filter("Tous", &["*"])
            .pick_file();
        Ok(r.map(|p| Value::String(p.to_string_lossy().into())).unwrap_or(Value::Null))
    }
    /// `dialog:keys` : retient le fichier choisi dans `azaharKeys`.
    pub fn pick_keys(&self) -> Result<Value> {
        let r = rfd::FileDialog::new()
            .set_title("Choisir ton fichier aes_keys.txt")
            .add_filter("aes_keys.txt", &["txt"])
            .add_filter("Tous", &["*"])
            .pick_file();
        match r {
            None => Ok(Value::Null),
            Some(p) => {
                let s = p.to_string_lossy().to_string();
                self.store.set("azaharKeys", &s);
                Ok(Value::String(s))
            }
        }
    }

    // ---------- Émulateurs fournis (lr-emus : installer) ----------

    /// `catalog:list` -> [{ id, name, size, systems, note, bios }]
    pub fn catalog(&self) -> Result<Value> {
        Ok(serde_json::to_value(installer::catalog_for_ui())?)
    }
    /// `catalog:check` -> { id: { latest, upToDate } | { error } }
    pub fn check_updates(&self, force: bool) -> Result<Value> {
        Ok(Value::Object(self.catalog.check(&self.store, force)))
    }
    /// `catalog:install` -> { ok, version, added, ra, config } | { ok: false, error }
    pub fn install(&self, id: &str) -> Result<Value> {
        let on_progress = |p: lr_base::Progress| {
            let mut v = progress_json(&p);
            v["id"] = json!(id);
            self.send("install:progress", v);
        };
        Ok(match self.catalog.install(&self.registry, id, &on_progress) {
            Ok(inst) => {
                let ra = self.ra_sync_all(Some(&inst.added));
                json!({ "ok": true, "version": inst.version, "added": inst.added, "ra": ra, "config": self.config() })
            }
            Err(e) => err_json(e),
        })
    }

    // ---------- Déchiffreur Azahar (lr-emus : decrypt3ds) ----------

    /// `decrypt:info` -> { keys, folders }
    pub fn decrypt_info(&self) -> Result<Value> {
        Ok(lr_emus::decrypt3ds::info(&self.store))
    }
    /// `decrypt:run` -> { ok, output, alreadyClear } | { ok: false, error }
    pub fn decrypt(&self, input: &str, folder: &str) -> Result<Value> {
        let keys = lr_emus::decrypt3ds::azahar_keys_path(&self.store);
        let on_progress = |p: lr_base::Progress| {
            let pct = p.ratio.unwrap_or(0.0) * 100.0;
            self.send("decrypt:progress", json!({ "pct": pct, "label": p.message }));
        };
        Ok(match lr_emus::decrypt3ds::run(Path::new(input), Path::new(folder), keys.as_deref(), &on_progress) {
            Ok(r) => json!({ "ok": true, "output": r.output, "alreadyClear": r.already_clear }),
            Err(e) => err_json(e),
        })
    }

    // ---------- Lancement (lr-emus : registry, emulators ; lr-player : mods, raconnect) ----------

    /// `game:launch` -> { ok, emulator, config } | { ok: false, choose, systemName } | { ok: false, error }
    pub fn launch(self: &Arc<Self>, game: GameRef, emulator_id: Option<String>, remember: bool) -> Result<Value> {
        if !Path::new(&game.path).exists() {
            return Ok(json!({ "ok": false, "error": format!("ROM introuvable : {}", game.path) }));
        }
        let emu = match self.registry.resolve_for_launch(&game.system, emulator_id.as_deref(), remember) {
            Resolved::Error { error } => return Ok(json!({ "ok": false, "error": error })),
            Resolved::Choose { choose, system_name } => return Ok(json!({ "ok": false, "choose": choose, "systemName": system_name })),
            Resolved::Emulator { emulator } => emulator,
        };
        self.ra_sync(Some(&emu)); // compte RetroAchievements (émulateur ouvert pour la première fois depuis, etc.)
        let rom = match self.mods_resolve(&game.path) {
            Ok(r) => r,
            Err(e) => return Ok(err_json(e)),
        };
        let me = self.clone();
        let path = game.path.clone();
        let on_exit: lr_emus::emulators::OnExit = Box::new(move |ms| {
            me.registry.add_playtime(&path, ms);
            me.send("game:exited", json!({ "path": path, "stats": me.registry.stat_value(&path) }));
        });
        if let Err(e) = lr_emus::launch(&emu, &rom, Some(on_exit)) {
            return Ok(err_json(e));
        }
        self.registry.record_play(&game.path);
        Ok(json!({ "ok": true, "emulator": emu.name, "config": self.config() }))
    }

    /// ROM d'origine, ou sa copie moddée (mods.resolve de main.js).
    fn mods_resolve(&self, game_path: &str) -> Result<String> {
        self.mods.resolve(game_path)
    }

    // ---------- Shop (lr-roms : romshop) ----------

    /// `shop:list` -> { ok, roms, pages, truncated } | { ok: false, error }
    pub fn shop_list(&self, url: &str) -> Result<Value> {
        Ok(match romshop::list_server(url, &self.http) {
            Ok(l) => {
                self.store.update(json!({ "shopUrl": url.trim() }));
                json!({ "ok": true, "roms": l.roms, "pages": l.pages, "truncated": l.truncated })
            }
            Err(e) => err_json(e),
        })
    }
    /// `shop:install` -> { ok, path, skipped, config } | { ok: false, error } ; une ROM à la fois.
    pub fn shop_install(&self, rom: Value, system: &str) -> Result<Value> {
        let id = rom.get("id").cloned().unwrap_or(Value::Null);
        self.send("shop:progress", json!({ "id": id, "phase": "queued" }));
        let _turn = self.shop_queue.lock().unwrap_or_else(|e| e.into_inner());
        let sys = Some(system).filter(|s| !s.is_empty());
        let r = (|| -> Result<Value> {
            let rom: romshop::ShopRom = serde_json::from_value(rom)?;
            let dest = match romshop::destination_for(&self.lib.rom_folders(), sys) {
                Some(d) => d,
                None => {
                    let Some(dir) = rfd::FileDialog::new().set_title("Où ranger les jeux téléchargés ?").pick_folder() else {
                        return Ok(json!({ "ok": false, "error": "Aucun dossier de ROMs choisi." }));
                    };
                    let mut folders: Vec<Value> = self.store.get_or_default("romFolders");
                    folders.push(json!({ "path": dir.to_string_lossy(), "system": "auto" }));
                    self.store.update(json!({ "romFolders": folders }));
                    romshop::destination_for(&self.lib.rom_folders(), sys).ok_or_else(|| anyhow!("Aucun dossier de ROMs choisi."))?
                }
            };
            self.send("shop:progress", json!({ "id": id, "phase": "download", "pct": 0 }));
            let on_progress = |p: lr_base::Progress| {
                let (done, total) = split_counts(&p.message);
                self.send("shop:progress", json!({ "id": id, "phase": "download", "pct": p.ratio.map(|r| (r * 100.0).round()), "done": done, "total": total }));
            };
            let server: Option<String> = self.store.get("shopUrl");
            let d = romshop::download_rom(&rom, &dest, server.as_deref(), &on_progress, &self.http)?;
            Ok(json!({ "ok": true, "path": d.path, "skipped": d.skipped, "config": self.config() }))
        })();
        Ok(r.unwrap_or_else(err_json))
    }

    // ---------- Base de jaquettes (lr-roms : coverbuild) ----------

    /// `covers:info` -> { dir, built, total, running }
    pub fn covers_info(&self) -> Result<Value> {
        let running = self.covers_running.load(Ordering::SeqCst);
        Ok(serde_json::to_value(coverbuild::covers_info(&paths::cover_db_dir(), running))?)
    }

    /// `covers:build` : construit la base de jaquettes (dans ce thread, hors de l'interface).
    /// -> { ok, built } | { ok: false, error, built }
    pub fn build_covers(&self) -> Result<Value> {
        if self.covers_running.swap(true, Ordering::SeqCst) {
            // déjà en cours : on attend son résultat
            while self.covers_running.load(Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
            return Ok(self.covers_result.lock().unwrap().clone().unwrap_or(json!({ "ok": false, "error": "Téléchargement interrompu" })));
        }
        self.covers_cancel.store(false, Ordering::SeqCst);
        let on_progress = |p: lr_base::Progress| self.send("covers:progress", json!({ "label": p.message, "system": p.id }));
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            coverbuild::build_cover_db(&paths::cover_db_dir(), Some(self.covers_cancel.clone()), &on_progress)
        }));
        let v = match r {
            Ok(r) => serde_json::to_value(r)?,
            Err(_) => json!({ "ok": false, "error": "Erreur interne pendant le téléchargement des jaquettes." }),
        };
        *self.covers_result.lock().unwrap() = Some(v.clone());
        self.covers_running.store(false, Ordering::SeqCst);
        Ok(v)
    }
}

/// « 12/345 » -> (12, 345).
fn split_counts(s: &str) -> (Option<f64>, Option<f64>) {
    let mut it = s.trim().splitn(2, '/');
    let a = it.next().and_then(|x| x.trim().parse::<f64>().ok());
    let b = it.next().and_then(|x| x.split_whitespace().next().and_then(|y| y.parse::<f64>().ok()));
    (a, b)
}

/// Le jeu tel que les crates l'attendent.
fn base_game(g: &GameRef) -> lr_base::Game {
    lr_base::Game { path: g.path.clone(), name: g.name.clone(), system: g.system.clone(), file: g.file.clone(), ..Default::default() }
}

/// Lancement en ligne de commande `--build-covers [--out DIR] …` (scripts/fetch-covers.js).
pub fn build_covers_cli(args: &[String]) -> i32 {
    coverbuild::run_cli(args)
}

fn b_ok(v: &Value) -> bool {
    v.get("ok").and_then(|x| x.as_bool()).unwrap_or(false)
}

/// Dossier Documents de l'utilisateur (dialogue d'export des sauvegardes).
fn dirs_documents() -> PathBuf {
    std::env::var_os("USERPROFILE").map(|h| PathBuf::from(h).join("Documents")).unwrap_or_else(|| PathBuf::from("."))
}

/// `shell.showItemInFolder` : ouvre l'explorateur sur le fichier sélectionné.
pub fn show_item_in_folder(p: &str) {
    let _ = std::process::Command::new("explorer").arg(format!("/select,{p}")).spawn();
}

/// `shell.openPath` / `shell.openExternal` : ouvre un fichier, un dossier ou une adresse avec le programme par défaut.
pub fn open_path(p: &str) -> Result<()> {
    std::process::Command::new("rundll32").arg("url.dll,FileProtocolHandler").arg(p).spawn()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn comptes() {
        assert_eq!(super::split_counts("12/345"), (Some(12.0), Some(345.0)));
        assert_eq!(super::split_counts("x"), (None, None));
    }
}
