//! Application egui (port de renderer/app.js) : état, appels au backend, barre latérale, clavier, manette,
//! notifications. Les vues sont dans library.rs, game_page.rs, settings.rs, tools.rs ; les fenêtres
//! (choix d'émulateur, versions, triches, mods, menu du jeu…) dans dialogs.rs.
//!
//! Appels au backend : `call(f, then)` exécute `f` dans un thread (le backend peut bloquer : disque,
//! réseau, boîte de dialogue) puis `then` sur le thread de l'interface avec le résultat. Après chaque
//! réponse, la configuration est relue (comme `applyConfig(config)` en JS).

use crate::backend::Backend;
use crate::covers::Covers;
use crate::dialogs::*;
use crate::model::*;
use crate::theme::{self, *};
use anyhow::Result;
use eframe::egui::{self, vec2, Color32, Key, Margin, RichText, Sense, Stroke};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

pub type Later = Box<dyn FnOnce(&mut App)>;
type Then = Box<dyn FnOnce(&mut App, Result<Value>)>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum View {
    Library,
    Game,
    Shop,
    Extras,
    Decrypt,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Filter {
    All,
    Favorites,
    Recent,
    System(String),
    Collection(String),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Name,
    Recent,
    Plays,
}

#[derive(Clone, Copy, PartialEq)]
pub enum ToastKind {
    Info,
    Ok,
    Error,
}

pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub until: f64,
}

/// Émulateurs fournis : installations en cours, progression, nouvelles versions.
#[derive(Default)]
pub struct Installs {
    pub busy: HashSet<String>,
    pub progress: HashMap<String, Value>,
    /// id -> { latest, upToDate } | { error }
    pub updates: HashMap<String, Value>,
    /// File de « Tout installer ».
    pub queue: Vec<String>,
}

#[derive(Default)]
pub struct ShopState {
    pub url: String,
    pub roms: Vec<Value>,
    pub status: HashMap<String, Value>,
    pub chosen: HashMap<String, String>,
    pub search: String,
    pub system: String,
    pub loading: bool,
}

#[derive(Default)]
pub struct ExtrasState {
    pub folder: Option<String>,
    pub items: Vec<Value>,
    pub busy: bool,
}

#[derive(Default)]
pub struct DecryptState {
    pub input: Option<String>,
    pub busy: bool,
    pub keys: Option<String>,
    pub folders: Vec<String>,
    pub folder: String,
    pub progress: Option<Value>,
}

/// Réglages : messages et formulaires de l'onglet Général, données des onglets d'émulateurs.
#[derive(Default)]
pub struct SettingsState {
    pub tab: String,
    pub folder_exists: Vec<bool>,
    pub ra_user: String,
    pub ra_key: String,
    pub ra_has_key: bool,
    pub ra_msg: Option<(String, Tone)>,
    pub ra_c_user: String,
    pub ra_c_pass: String,
    pub ra_c_msg: Option<(String, Tone)>,
    pub ra_connect: Value,
    pub saves_msg: Option<(String, Tone)>,
    pub saves_busy: bool,
    pub covers: Value,
    pub covers_msg: Option<(String, Tone)>,
    pub covers_busy: bool,
    /// Par groupe d'émulateurs (id du premier) : exécutable trouvé, fichiers manquants, import possible.
    pub emu_exists: HashMap<String, bool>,
    pub emu_deps: HashMap<String, Vec<Value>>,
    pub emu_can_import: HashMap<String, bool>,
    pub emu_meta_dirty: bool,
    pub import_ui: Option<ImportUi>,
    /// Saisie en cours des champs d'un émulateur (id -> nom, exe, arguments).
    pub edits: HashMap<String, (String, String, String)>,
}

pub struct ImportUi {
    pub target_id: String,
    pub source_dir: String,
    pub plan: Value,
    pub use_: HashMap<String, bool>,
    pub replace: HashMap<String, bool>,
}

#[derive(Default)]
pub struct Pad {
    pub prev: HashSet<gilrs::Button>,
    pub held: bool,
    pub next_repeat: f64,
}

pub struct App {
    pub be: Arc<Backend>,
    pending: HashMap<u64, Then>,
    next_call: u64,
    tx: Sender<(u64, Result<Value>)>,
    rx: Receiver<(u64, Result<Value>)>,
    events: Receiver<(String, Value)>,
    pub later: Vec<Later>,
    pub ctx: egui::Context,

    pub cfg: Config,
    pub lib: Library,
    pub covers: Covers,
    pub toasts: Vec<Toast>,
    pub config_path: String,
    pub catalog: Vec<Value>,
    pub ready: bool,

    pub view: View,
    pub settings_open: bool,
    pub filter: Filter,
    pub search: String,
    pub sort: Sort,
    pub status_filter: String,
    pub visible: Vec<usize>,
    pub selected: usize,
    pub scroll_to_selected: bool,
    pub grid_cols: usize,
    pub grid_scroll: f32,
    pub restore_grid_scroll: Option<f32>,
    pub focus_search: bool,
    pub scan_parts: Vec<String>,
    pub identify_progress: Option<Value>,
    pub game_path: Option<String>,
    pub game_scroll_top: bool,
    pub launching: bool,
    pub launch_pulse: Option<(String, f64)>,
    pub random_last: Option<String>,

    // Page d'un jeu : réponses gardées pendant la session
    pub game_info: HashMap<String, Value>,
    pub ra_cache: HashMap<String, Option<Value>>,
    pub ra_sort: String,
    pub content: HashMap<String, Option<Value>>,
    pub notes: Option<NotesEdit>,
    pub manual_busy: bool,

    // Fenêtres
    pub ctx_menu: Option<CtxMenu>,
    pub rename: Option<RenameDlg>,
    pub choose_emu: Option<ChooseEmu>,
    pub version_pick: Option<VersionPick>,
    pub help_open: bool,
    pub ident: Option<IdentDlg>,
    pub cheats: Option<CheatsDlg>,
    pub mods: Option<ModsDlg>,
    pub confirm: Option<ConfirmDlg>,

    pub settings: SettingsState,
    pub installs: Installs,
    pub shop: ShopState,
    pub extras: ExtrasState,
    pub dec: DecryptState,

    gilrs: Option<gilrs::Gilrs>,
    pad: Pad,
}

pub struct NotesEdit {
    pub path: String,
    pub text: String,
    pub dirty_at: Option<f64>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let ctx = cc.egui_ctx.clone();
        theme::install_fonts(&ctx);
        theme::install_style(&ctx);
        egui_extras::install_image_loaders(&ctx);
        let (etx, erx) = channel::<(String, Value)>();
        let rctx = ctx.clone();
        let emit: crate::backend::Emit = Arc::new(move |ch: &str, v: Value| {
            let _ = etx.send((ch.to_string(), v));
            rctx.request_repaint();
        });
        let be = Backend::new(emit);
        let (tx, rx) = channel();
        let mut app = App {
            be,
            pending: HashMap::new(),
            next_call: 1,
            tx,
            rx,
            events: erx,
            later: vec![],
            covers: Covers::new(&ctx),
            ctx,
            cfg: Config::default(),
            lib: Library::empty(),
            toasts: vec![],
            config_path: String::new(),
            catalog: vec![],
            ready: false,
            view: View::Library,
            settings_open: false,
            filter: Filter::All,
            search: String::new(),
            sort: Sort::Name,
            status_filter: String::new(),
            visible: vec![],
            selected: 0,
            scroll_to_selected: false,
            grid_cols: 1,
            grid_scroll: 0.0,
            restore_grid_scroll: None,
            focus_search: false,
            scan_parts: vec![],
            identify_progress: None,
            game_path: None,
            game_scroll_top: false,
            launching: false,
            launch_pulse: None,
            random_last: None,
            game_info: HashMap::new(),
            ra_cache: HashMap::new(),
            ra_sort: "site".into(),
            content: HashMap::new(),
            notes: None,
            manual_busy: false,
            ctx_menu: None,
            rename: None,
            choose_emu: None,
            version_pick: None,
            help_open: false,
            ident: None,
            cheats: None,
            mods: None,
            confirm: None,
            settings: SettingsState { tab: "general".into(), ra_connect: Value::Null, covers: Value::Null, ..Default::default() },
            installs: Installs::default(),
            shop: ShopState { system: "all".into(), ..Default::default() },
            extras: ExtrasState::default(),
            dec: DecryptState::default(),
            gilrs: gilrs::Gilrs::new().ok(),
            pad: Pad::default(),
        };
        app.start();
        app
    }

    // ---------- Appels au backend ----------

    /// Exécute `f` hors du thread de l'interface, puis `then` avec le résultat (sur le thread de l'interface).
    pub fn call<F, T>(&mut self, f: F, then: T)
    where
        F: FnOnce(&Arc<Backend>) -> Result<Value> + Send + 'static,
        T: FnOnce(&mut App, Result<Value>) + 'static,
    {
        let id = self.next_call;
        self.next_call += 1;
        self.pending.insert(id, Box::new(then));
        let be = self.be.clone();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(&be)))
                .unwrap_or_else(|_| Err(anyhow::anyhow!("Erreur interne du launcher.")));
            let _ = tx.send((id, r));
            ctx.request_repaint();
        });
    }

    /// Appel dont seule l'erreur intéresse (la configuration est relue après).
    pub fn call_quiet<F>(&mut self, f: F)
    where
        F: FnOnce(&Arc<Backend>) -> Result<Value> + Send + 'static,
    {
        self.call(f, |app, r| {
            if let Err(e) = r {
                app.toast(e.to_string(), ToastKind::Error);
            }
        });
    }

    /// Appel de statut / note / collection : { ok, error, config } (saveMeta en JS).
    pub fn call_meta<F>(&mut self, f: F, then: impl FnOnce(&mut App, &Value) + 'static)
    where
        F: FnOnce(&Arc<Backend>) -> Result<Value> + Send + 'static,
    {
        self.call(f, move |app, r| match r {
            Ok(v) => {
                if !b(&v, "ok") {
                    app.toast(s(&v, "error"), ToastKind::Error);
                }
                then(app, &v);
            }
            Err(e) => app.toast(e.to_string(), ToastKind::Error),
        });
    }


    fn pump(&mut self) {
        let mut got = false;
        while let Ok((id, r)) = self.rx.try_recv() {
            got = true;
            if let Some(then) = self.pending.remove(&id) {
                then(self, r);
            }
        }
        while let Ok((ch, v)) = self.events.try_recv() {
            got = true;
            self.on_event(&ch, v);
        }
        if got {
            self.reload_config();
        }
    }

    /// Relit la configuration et réapplique noms, images et regroupement des versions.
    pub fn reload_config(&mut self) {
        self.cfg = Config::from_value(&self.be.config());
        self.lib.decorate(&self.cfg);
        self.compute_visible();
    }

    fn on_event(&mut self, ch: &str, v: Value) {
        match ch {
            "library:identifyProgress" => self.identify_progress = if v.is_null() { None } else { Some(v) },
            // De nouveaux jeux ont été reconnus : on rescanne sans bruit (le cache rend ça instantané)
            "library:identified" => self.rescan(true),
            "install:progress" => {
                let id = s(&v, "id");
                self.installs.progress.insert(id, v);
            }
            "decrypt:progress" => self.dec.progress = Some(v),
            "covers:progress" => {
                let text = if s(&v, "label").is_empty() {
                    format!("{}/{} consoles · {} : {}", s(&v, "done"), s(&v, "total"), s(&v, "system"), s(&v, "text"))
                } else {
                    s(&v, "label")
                };
                self.settings.covers_msg = Some((text, Tone::Neutral));
            }
            "shop:progress" => {
                let id = s(&v, "id");
                let cur = self.shop.status.get(&id).map(|c| s(c, "phase"));
                if !matches!(cur.as_deref(), Some("done") | Some("error")) {
                    self.shop.status.insert(id, v);
                }
            }
            "game:exited" => {} // la config (temps de jeu) est relue après chaque événement
            _ => {}
        }
    }

    // ---------- Démarrage ----------

    fn start(&mut self) {
        self.call(
            |be| be.init(),
            |app, r| {
                match r {
                    Ok(init) => {
                        app.config_path = s(&init, "configPath");
                        app.cfg = Config::from_value(init.get("config").unwrap_or(&Value::Null));
                        app.shop.url = app.cfg.shop_url.clone();
                    }
                    Err(e) => app.toast(e.to_string(), ToastKind::Error),
                }
                app.ready = true;
                app.call(
                    |be| be.catalog(),
                    |app, r| {
                        if let Ok(Value::Array(c)) = r {
                            app.catalog = c;
                        }
                        // Nouvelles versions des émulateurs : vérifié en arrière-plan, sans bloquer le démarrage
                        app.call(
                            |be| be.check_updates(false),
                            |app, r| {
                                if let Ok(Value::Object(u)) = r {
                                    app.installs.updates.extend(u);
                                    let names = app.update_names();
                                    if !names.is_empty() {
                                        app.toast_for(
                                            format!("Mise à jour disponible : {} (Réglages → Émulateurs fournis)", names.join(", ")),
                                            ToastKind::Info,
                                            8.0,
                                        );
                                    }
                                }
                            },
                        );
                    },
                );
                app.rescan_then(true, |app| {
                    if app.cfg.rom_folders.is_empty() || app.cfg.emulators.is_empty() {
                        app.open_settings();
                    }
                });
            },
        );
    }

    // ---------- Notifications ----------

    pub fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        self.toast_for(text, kind, 4.0);
    }

    pub fn toast_for(&mut self, text: impl Into<String>, kind: ToastKind, secs: f64) {
        let text = text.into();
        if text.is_empty() {
            return;
        }
        let now = self.ctx.input(|i| i.time);
        let secs = if kind == ToastKind::Error { secs * 2.0 } else { secs };
        self.toasts.push(Toast { text, kind, until: now + secs });
    }

    fn show_toasts(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.toasts.retain(|t| t.until > now);
        if self.toasts.is_empty() {
            return;
        }
        let next = self.toasts.iter().map(|t| t.until).fold(f64::MAX, f64::min);
        ctx.request_repaint_after(std::time::Duration::from_secs_f64((next - now).max(0.05)));
        let mut close: Option<usize> = None;
        egui::Area::new(egui::Id::unique("toasts"))
            .anchor(egui::Align2::RIGHT_BOTTOM, vec2(-20.0, -20.0))
            .order(egui::Order::Tooltip)
            .interactable(true)
            .show(ctx, |ui| {
                ui.set_max_width(420.0);
                for (i, t) in self.toasts.iter().enumerate() {
                    let edge = match t.kind {
                        ToastKind::Info => ACCENT,
                        ToastKind::Ok => OK,
                        ToastKind::Error => DANGER,
                    };
                    let r = egui::Frame::new()
                        .fill(BG3)
                        .stroke(Stroke::new(1.0, LINE))
                        .corner_radius(8)
                        .inner_margin(Margin { left: 18, right: 14, top: 10, bottom: 10 })
                        .shadow(egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(100) })
                        .show(ui, |ui| {
                            ui.set_max_width(388.0);
                            ui.add(egui::Label::new(RichText::new(&t.text).color(TEXT)).wrap().selectable(true));
                        });
                    let rect = r.response.rect;
                    ui.painter().rect_filled(
                        egui::Rect::from_min_size(rect.min, vec2(4.0, rect.height())),
                        egui::CornerRadius { nw: 8, sw: 8, ne: 0, se: 0 },
                        edge,
                    );
                    if r.response.interact(Sense::click()).clicked() {
                        close = Some(i);
                    }
                    ui.add_space(8.0);
                }
            });
        if let Some(i) = close {
            self.toasts.remove(i);
        }
    }

    // ---------- Bibliothèque ----------

    pub fn rescan(&mut self, silent: bool) {
        self.rescan_then(silent, |_| {});
    }

    pub fn rescan_then(&mut self, silent: bool, after: impl FnOnce(&mut App) + 'static) {
        self.call(
            |be| be.scan(),
            move |app, r| {
                match r {
                    Ok(v) => {
                        app.lib.raw = arr(&v, "games").iter().filter_map(Game::from_value).collect();
                        let n = app.lib.raw.len();
                        let mut parts = vec![format!("{n} jeu{}", if n > 1 { "x" } else { "" })];
                        let missing: Vec<String> = arr(&v, "missingFolders").iter().filter_map(|x| x.as_str().map(String::from)).collect();
                        if !missing.is_empty() {
                            parts.push(format!("dossier(s) introuvable(s) : {}", missing.join(", ")));
                        }
                        if !silent {
                            app.toast(format!("Scan terminé : {}", parts.join(" · ")), ToastKind::Ok);
                        }
                        app.scan_parts = parts;
                    }
                    Err(e) => {
                        if !silent {
                            app.toast(e.to_string(), ToastKind::Error);
                        }
                        app.scan_parts = vec![format!("Scan impossible : {e}")];
                    }
                }
                app.reload_config();
                after(app);
            },
        );
    }

    pub fn compute_visible(&mut self) {
        let q = self.search.trim().to_lowercase();
        let cfg = &self.cfg;
        let mut list: Vec<usize> = (0..self.lib.games.len())
            .filter(|&i| {
                let g = &self.lib.games[i];
                let keep = match &self.filter {
                    Filter::All => true,
                    Filter::Recent => stats(cfg, g).last > 0.0,
                    Filter::Favorites => is_fav(cfg, g),
                    Filter::Collection(n) => in_collection(cfg, g, n),
                    Filter::System(sid) => &g.system == sid,
                };
                if !keep {
                    return false;
                }
                let st = game_state(cfg, g);
                let status_ok = match self.status_filter.as_str() {
                    "" => true,
                    "unplayed" => stats(cfg, g).plays <= 0.0,
                    "none" => st.status.is_empty(),
                    s => st.status == s,
                };
                status_ok && (q.is_empty() || g.name.to_lowercase().contains(&q) || g.file.to_lowercase().contains(&q))
            })
            .collect();
        let sort = if self.filter == Filter::Recent && self.sort == Sort::Name { Sort::Recent } else { self.sort };
        let games = &self.lib.games;
        match sort {
            Sort::Recent => list.sort_by(|a, b| stats(cfg, &games[*b]).last.total_cmp(&stats(cfg, &games[*a]).last)),
            Sort::Plays => list.sort_by(|a, b| {
                stats(cfg, &games[*b]).plays.total_cmp(&stats(cfg, &games[*a]).plays).then_with(|| games[*a].name.cmp(&games[*b].name))
            }),
            Sort::Name => {}
        }
        self.visible = list;
        if self.selected >= self.visible.len() {
            self.selected = self.visible.len().saturating_sub(1);
        }
    }

    pub fn set_filter(&mut self, f: Filter) {
        self.filter = f;
        self.selected = 0;
        self.restore_grid_scroll = Some(0.0);
        self.show_view(View::Library);
        self.compute_visible();
    }

    pub fn show_view(&mut self, v: View) {
        self.settings_open = false;
        self.view = v;
        match v {
            View::Decrypt => self.refresh_decrypt(),
            View::Extras => {
                if let Some(f) = self.extras.folder.clone() {
                    self.scan_extras(f);
                }
            }
            _ => {}
        }
    }

    pub fn game(&self) -> Option<&Game> {
        self.game_path.as_ref().and_then(|p| self.lib.by_path(p))
    }

    pub fn open_game(&mut self, path: &str) {
        if self.view == View::Library {
            self.restore_grid_scroll = None;
        }
        self.game_path = Some(path.to_string());
        self.game_scroll_top = true;
        self.ctx_menu = None;
        self.show_view(View::Game);
        self.load_game_page(path.to_string());
    }

    pub fn close_game(&mut self) {
        self.flush_notes();
        self.show_view(View::Library);
        self.restore_grid_scroll = Some(self.grid_scroll);
        if let Some(p) = &self.game_path {
            if let Some(i) = self.visible.iter().position(|&i| &self.lib.games[i].path == p) {
                self.selected = i;
            }
        }
    }

    pub fn select(&mut self, i: usize, scroll: bool) {
        if self.visible.is_empty() {
            return;
        }
        self.selected = i.min(self.visible.len() - 1);
        if scroll {
            self.scroll_to_selected = true;
        }
    }

    pub fn selected_game(&self) -> Option<&Game> {
        self.visible.get(self.selected).map(|&i| &self.lib.games[i])
    }

    /// Ouvre la page d'un jeu tiré au hasard dans la liste affichée.
    pub fn random_game(&mut self) {
        if self.visible.is_empty() {
            return self.toast("Aucun jeu dans cette liste.", ToastKind::Info);
        }
        let n = self.visible.len();
        let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let mut k = (seed as usize).wrapping_mul(2654435761) % n;
        let path = self.lib.games[self.visible[k]].path.clone();
        if n > 1 && Some(&path) == self.random_last.as_ref() {
            k = (k + 1) % n; // pas deux fois de suite le même
        }
        let path = self.lib.games[self.visible[k]].path.clone();
        self.random_last = Some(path.clone());
        self.select(k, false);
        self.open_game(&path);
    }

    pub fn cycle_system(&mut self, dir: i32) {
        let mut ids = vec![Filter::All, Filter::Favorites, Filter::Recent];
        for s in lr_base::systems::SYSTEMS {
            if self.lib.games.iter().any(|g| g.system == s.id) {
                ids.push(Filter::System(s.id.to_string()));
            }
        }
        let i = ids.iter().position(|f| *f == self.filter).map(|i| i as i32).unwrap_or(-1);
        let n = ids.len() as i32;
        let next = ((i + dir) % n + n) % n;
        self.set_filter(ids[next as usize].clone());
    }

    // ---------- Actions sur un jeu ----------

    pub fn toggle_favorite(&mut self, path: &str) {
        let Some(g) = self.lib.by_path(path) else { return };
        let on = !is_fav(&self.cfg, g);
        let paths: Vec<String> = if on { vec![g.path.clone()] } else { versions_of(g).iter().map(|s| s.to_string()).collect() };
        // retire aussi ceux d'une autre version
        self.call(
            move |be| {
                let mut last = Value::Null;
                for p in paths {
                    last = be.set_favorite(&p, on)?;
                }
                Ok(last)
            },
            |app, r| {
                if let Err(e) = r {
                    app.toast(e.to_string(), ToastKind::Error);
                }
            },
        );
    }

    pub fn rename_game(&mut self, path: &str) {
        let Some(g) = self.lib.by_path(path) else { return };
        self.rename = Some(RenameDlg::new("Modifier le nom", &g.name, RenameFor::Game(path.to_string())));
    }

    pub fn pick_cover(&mut self, path: &str) {
        let Some(g) = self.lib.by_path(path) else { return };
        let name = g.name.clone();
        let p = path.to_string();
        self.call(
            move |be| be.pick_game_cover(&p),
            move |app, r| match r {
                Ok(v) if b(&v, "canceled") => {}
                Ok(v) if !b(&v, "ok") => app.toast(s(&v, "error"), ToastKind::Error),
                Ok(_) => app.toast(format!("Image de « {name} » modifiée"), ToastKind::Ok),
                Err(e) => app.toast(e.to_string(), ToastKind::Error),
            },
        );
    }

    pub fn new_collection(&mut self, game: Option<String>) {
        self.rename = Some(RenameDlg::new("Nouvelle collection", "", RenameFor::NewCollection(game)));
    }

    pub fn toggle_collection(&mut self, path: &str, name: &str, value: bool) {
        let (p, n) = (path.to_string(), name.to_string());
        self.call_meta(move |be| be.toggle_in_collection(&p, &n, value), |_, _| {});
    }

    /// Émulateur qui lancera ce jeu, d'après les réglages : (émulateur, libellé, explication, candidats).
    pub fn emulator_for(&self, g: &Game) -> (Option<Emulator>, String, String, Vec<Emulator>) {
        let list: Vec<Emulator> = self.cfg.emulators.iter().filter(|e| e.systems.contains(&g.system)).cloned().collect();
        let def = self.cfg.defaults.get(&g.system).and_then(|id| list.iter().find(|e| &e.id == id)).cloned();
        if let Some(d) = def {
            let sub = if list.len() > 1 { "Émulateur par défaut pour cette console" } else { "Seul émulateur pour cette console" };
            return (Some(d.clone()), d.name.clone(), sub.into(), list);
        }
        if list.len() == 1 {
            return (Some(list[0].clone()), list[0].name.clone(), "Seul émulateur pour cette console".into(), list);
        }
        if !list.is_empty() {
            let names: Vec<&str> = list.iter().map(|e| e.name.as_str()).collect();
            let sub = format!("{} émulateurs possibles : {}", list.len(), names.join(", "));
            return (None, "Choisi au lancement".into(), sub, list);
        }
        (None, "Aucun".into(), "Aucun émulateur configuré pour cette console".into(), list)
    }

    /// Lance un jeu : demande la version s'il y en a plusieurs, puis l'émulateur si besoin.
    pub fn launch_game(&mut self, path: &str, emulator_id: Option<String>, remember: bool, version: Option<String>) {
        if self.launching || self.version_pick.is_some() {
            return;
        }
        let Some(g) = self.lib.by_path(path).cloned() else { return };
        let mut version = version;
        if version.is_none() && !g.versions.is_empty() {
            version = chosen_version(&self.cfg, &g);
            if version.is_none() {
                // Fenêtre « Sélectionnez une version à lancer » : la plus récemment jouée d'abord
                let sel = g
                    .versions
                    .iter()
                    .enumerate()
                    .max_by(|a, b| {
                        let la = self.cfg.stats.get(a.1).map(|s| s.last).unwrap_or(0.0);
                        let lb = self.cfg.stats.get(b.1).map(|s| s.last).unwrap_or(0.0);
                        la.total_cmp(&lb).then(b.0.cmp(&a.0))
                    })
                    .map(|(i, _)| i)
                    .unwrap_or(0);
                self.version_pick = Some(VersionPick { game_path: g.path.clone(), sel, remember: false });
                return;
            }
        }
        let target = version.as_ref().and_then(|v| self.lib.raw_by_path(v)).cloned().unwrap_or_else(|| g.clone());
        self.launching = true;
        let gref = target.to_ref();
        let name = g.name.clone();
        let gpath = g.path.clone();
        let eid = emulator_id.clone();
        self.call(
            move |be| be.launch(gref, eid, remember),
            move |app, r| {
                app.launching = false;
                match r {
                    Ok(v) if v.get("choose").is_some() => {
                        app.choose_emu = Some(ChooseEmu::new(&v, EmuThen::Launch { game_path: gpath, version }));
                    }
                    Ok(v) if !b(&v, "ok") => app.toast(s(&v, "error"), ToastKind::Error),
                    Ok(v) => {
                        app.toast(format!("▶ {name} — lancé avec {}", s(&v, "emulator")), ToastKind::Ok);
                        let now = app.ctx.input(|i| i.time);
                        app.launch_pulse = Some((gpath, now));
                    }
                    Err(e) => app.toast(e.to_string(), ToastKind::Error),
                }
            },
        );
    }

    /// Ajoute le jeu à la liste de son émulateur puis ouvre celui-ci (graphic_packs : packs graphiques de Cemu).
    pub fn open_game_emulator(&mut self, path: &str, emulator_id: Option<String>, graphic_packs: bool) {
        let Some(g) = self.lib.by_path(path).cloned() else { return };
        let name = format!("« {} »", g.name);
        if emulator_id.is_none() {
            let what = if graphic_packs { "des packs graphiques" } else { "des réglages" };
            self.toast(format!("Ouverture {what} de {name} dans l'émulateur…"), ToastKind::Info);
        }
        let gref = g.to_ref();
        let gpath = g.path.clone();
        self.call(
            move |be| be.open_game_emulator(gref, emulator_id, graphic_packs),
            move |app, r| {
                let r = match r {
                    Ok(v) => v,
                    Err(e) => return app.toast(e.to_string(), ToastKind::Error),
                };
                if r.get("choose").is_some() {
                    app.choose_emu = Some(ChooseEmu::new(&r, EmuThen::OpenEmulator { game_path: gpath, graphic_packs }));
                    return;
                }
                if !b(&r, "ok") {
                    return app.toast_for(s(&r, "error"), ToastKind::Error, 8.0);
                }
                let list = r.get("list").cloned().unwrap_or(Value::Null);
                let status = s(&list, "status");
                let emu = s(&r, "emulator");
                let where_ = if graphic_packs { "clic droit sur le jeu → Edit graphic packs".to_string() } else { s(&list, "hint") };
                let installed = r.get("graphicPacks").map(|g| b(g, "installed")).unwrap_or(false);
                let no_packs = if graphic_packs && !installed {
                    " Aucun pack installé pour l'instant : bouton « Download latest community graphic packs » dans cette fenêtre."
                } else {
                    ""
                };
                if let Some(auto) = r.get("auto").filter(|a| !a.is_null()) {
                    if b(auto, "ok") {
                        let what = if graphic_packs { "Packs graphiques" } else { "Réglages" };
                        let secs = if no_packs.is_empty() { 6.0 } else { 10.0 };
                        return app.toast_for(format!("{what} de {name} ouverts dans {emu}.{no_packs}"), ToastKind::Ok, secs);
                    }
                    let why = if s(auto, "error").is_empty() { s(auto, "step") } else { s(auto, "error") };
                    return app.toast_for(
                        format!("{emu} ouvert, mais la fenêtre de {name} n'a pas pu s'ouvrir toute seule ({why}). {}.", capital(&where_)),
                        ToastKind::Error,
                        12.0,
                    );
                }
                match status.as_str() {
                    "added" | "present" => {
                        let verb = if status == "added" { "a été ajouté à" } else { "est dans" };
                        app.toast_for(format!("{emu} ouvert : {name} {verb} sa liste. {}.{no_packs}", capital(&where_)), ToastKind::Ok, 10.0)
                    }
                    "noconfig" => app.toast_for(
                        format!("{emu} n'a encore jamais été configuré : termine sa configuration, ferme-le, puis refais cette action pour y ajouter {name}."),
                        ToastKind::Info,
                        10.0,
                    ),
                    "error" => app.toast_for(
                        format!("{emu} ouvert, mais {name} n'a pas pu être ajouté à sa liste : {}", s(&list, "error")),
                        ToastKind::Error,
                        10.0,
                    ),
                    _ => app.toast_for(
                        format!("{emu} ouvert (il n'a pas de liste de jeux : ses réglages s'appliquent à tous les jeux)."),
                        ToastKind::Ok,
                        8.0,
                    ),
                }
            },
        );
    }

    /// Ouvre le dossier où l'émulateur du jeu range sa sauvegarde (ou l'endroit le plus proche).
    pub fn open_save_folder(&mut self, path: &str, emulator_id: Option<String>) {
        let Some(g) = self.lib.by_path(path).cloned() else { return };
        let name = format!("« {} »", g.name);
        let gref = g.to_ref();
        let gpath = g.path.clone();
        self.call(
            move |be| be.open_save_folder(gref, emulator_id),
            move |app, r| {
                let r = match r {
                    Ok(v) => v,
                    Err(e) => return app.toast(e.to_string(), ToastKind::Error),
                };
                if r.get("choose").is_some() {
                    app.choose_emu = Some(ChooseEmu::new(&r, EmuThen::SaveFolder { game_path: gpath }));
                    return;
                }
                if !b(&r, "ok") {
                    return app.toast_for(s(&r, "error"), ToastKind::Error, 8.0);
                }
                let emu = s(&r, "emulator");
                if b(&r, "exact") {
                    return app.toast(format!("Sauvegarde de {name} ({emu}) ouverte."), ToastKind::Ok);
                }
                let why = match s(&r, "reason").as_str() {
                    "nosave" => format!("{name} n'a pas encore de sauvegarde dans {emu} : voici le dossier où elle sera créée."),
                    "shared" => format!("{emu} range les sauvegardes de tous les jeux sur une même carte mémoire : la voici."),
                    "unknown" => format!("Jeu non identifié par {emu} : voici le dossier de toutes ses sauvegardes."),
                    _ => format!("Dossier de sauvegarde de {emu} ouvert."),
                };
                app.toast_for(why, ToastKind::Info, 8.0);
            },
        );
    }

    /// Après l'ajout ou l'installation d'émulateurs : dit lesquels viennent d'être connectés au compte.
    pub fn ra_toast(&mut self, list: Option<&Value>) {
        let done: Vec<String> = list
            .and_then(|l| l.as_array())
            .map(|a| a.iter().filter(|e| s(e, "status") == "connected").map(|e| s(e, "name")).collect())
            .unwrap_or_default();
        if !done.is_empty() {
            self.toast_for(format!("Compte RetroAchievements connecté dans : {}", done.join(", ")), ToastKind::Ok, 6.0);
        }
    }

    /// Noms des émulateurs installés qui ont une nouvelle version (pastille sur « Réglages »).
    pub fn update_names(&self) -> Vec<String> {
        self.cfg
            .installed
            .iter()
            .filter(|(id, _)| {
                self.installs.updates.get(id).is_some_and(|u| u.get("latest").is_some_and(|l| !l.is_null()) && u.get("upToDate") == Some(&json!(false)))
            })
            .map(|(id, _)| self.catalog.iter().find(|c| s(c, "id") == *id).map(|c| s(c, "name")).unwrap_or_else(|| id.clone()))
            .collect()
    }

    // ---------- Barre latérale ----------

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let frame = egui::Frame::new().fill(BG2).inner_margin(Margin::symmetric(10, 16)).stroke(Stroke::NONE);
        egui::Panel::left("sidebar").exact_size(230.0).resizable(false).show_separator_line(false).frame(frame).show(ui, |ui| {
            let r = ui.max_rect();
            ui.painter().line_segment([r.right_top() + vec2(10.0, -16.0), r.right_bottom() + vec2(10.0, 16.0)], Stroke::new(1.0, LINE));
            // Marque
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                let (dot, _) = ui.allocate_exact_size(vec2(12.0, 12.0), Sense::hover());
                ui.painter().circle_filled(dot.center(), 6.0, theme::mix(ACCENT, Color32::from_rgb(0xb0, 0x5b, 0xff), 0.5));
                ui.label(RichText::new("Launcher ROM").font(bold(17.0)).color(TEXT));
            });
            ui.add_space(14.0);

            let tools_h = 5.0 * 40.0 + 20.0;
            let nav_h = (ui.available_height() - tools_h).max(80.0);
            egui::ScrollArea::vertical().id_salt("nav").max_height(nav_h).auto_shrink([false, true]).show(ui, |ui| {
                self.nav(ui);
            });
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                let badge = self.update_names();
                let settings_active = self.settings_open;
                let r = nav_item(ui, "⚙ Réglages", None, None, settings_active, (!badge.is_empty()).then(|| badge.len().to_string()));
                let r = if badge.is_empty() { r } else { r.on_hover_text(format!("Mise à jour disponible : {}", badge.join(", "))) };
                if r.clicked() {
                    self.later.push(Box::new(|a| a.open_settings()));
                }
                sep(ui);
                if nav_item(ui, "⌨ Raccourcis", None, None, false, None).on_hover_text("Raccourcis clavier et manette ( ? )").clicked() {
                    self.help_open = true;
                }
                if nav_item(ui, "🔓 Déchiffreur Azahar", None, None, self.view == View::Decrypt && !self.settings_open, None).clicked() {
                    self.later.push(Box::new(|a| a.show_view(View::Decrypt)));
                }
                sep(ui);
                if nav_item(ui, "📦 BIOS & clés", None, None, self.view == View::Extras && !self.settings_open, None).clicked() {
                    self.later.push(Box::new(|a| a.show_view(View::Extras)));
                }
                sep(ui);
                if nav_item(ui, "🛒 Shop", None, None, self.view == View::Shop && !self.settings_open, None).clicked() {
                    self.later.push(Box::new(|a| a.show_view(View::Shop)));
                }
                sep(ui);
            });
        });
    }

    fn nav(&mut self, ui: &mut egui::Ui) {
        let in_lib = matches!(self.view, View::Library | View::Game);
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for g in &self.lib.games {
            *counts.entry(g.system.as_str()).or_default() += 1;
        }
        let cfg = &self.cfg;
        let fav = self.lib.games.iter().filter(|g| is_fav(cfg, g)).count();
        let recent = self.lib.games.iter().filter(|g| stats(cfg, g).last > 0.0).count();
        let mut clicked: Option<Filter> = None;
        let mut item = |ui: &mut egui::Ui, f: Filter, label: &str, count: usize, color: Option<Color32>| {
            let active = in_lib && !self.settings_open && self.filter == f;
            if nav_item(ui, label, Some(count), color, active, None).clicked() {
                clicked = Some(f);
            }
        };
        item(ui, Filter::All, "🎮 Tous les jeux", self.lib.games.len(), None);
        item(ui, Filter::Favorites, "⭐ Favoris", fav, None);
        item(ui, Filter::Recent, "🕒 Récents", recent, None);
        sep(ui);
        for s in lr_base::systems::SYSTEMS {
            if let Some(n) = counts.get(s.id) {
                item(ui, Filter::System(s.id.into()), s.name, *n, Some(hex(s.color)));
            }
        }
        sep(ui);
        let mut new_col = false;
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.label(RichText::new("COLLECTIONS").font(reg(11.0)).color(MUTED));
            theme::right_to_left(ui, |ui| {
                ui.add_space(6.0);
                let r = ui.add(egui::Label::new(RichText::new("+").font(reg(16.0)).color(MUTED)).sense(Sense::click()));
                if r.on_hover_text("Nouvelle collection").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    new_col = true;
                }
            });
        });
        for (name, paths) in &self.cfg.collections {
            let n = self.lib.games.iter().filter(|g| paths.contains(&g.path)).count();
            item(ui, Filter::Collection(name.clone()), &format!("📚 {name}"), n, None);
        }
        if new_col {
            self.later.push(Box::new(|a| a.new_collection(None)));
        }
        if let Some(f) = clicked {
            self.later.push(Box::new(move |a| a.set_filter(f)));
        }
    }

    pub fn open_settings(&mut self) {
        self.settings_open = true;
        self.ctx_menu = None;
        self.refresh_settings();
    }

    pub fn end_settings(&mut self) {
        self.settings_open = false;
        self.settings.import_ui = None;
        self.rescan(true);
    }

    pub fn any_modal(&self) -> bool {
        self.rename.is_some()
            || self.choose_emu.is_some()
            || self.version_pick.is_some()
            || self.help_open
            || self.ident.is_some()
            || self.cheats.is_some()
            || self.mods.is_some()
            || self.confirm.is_some()
    }

    // ---------- Clavier ----------

    fn keyboard(&mut self, ctx: &egui::Context) {
        let typing = ctx.egui_wants_keyboard_input();
        let search_id = egui::Id::unique("lib-search");
        let search_focused = ctx.memory(|m| m.has_focus(search_id));
        let pressed = |k: Key| ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, k));

        if ctx.input(|i| i.key_pressed(Key::F11)) {
            let full = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(!full));
        }

        if pressed(Key::Escape) {
            if self.ctx_menu.is_some() {
                self.ctx_menu = None;
            } else if self.help_open {
                self.help_open = false;
            } else if self.cheats.is_some() {
                self.cheats = None;
            } else if self.mods.is_some() {
                self.mods = None;
            } else if let Some(c) = self.confirm.take() {
                self.confirm_done(c.target, false);
            } else if self.ident.is_some() {
                self.ident = None;
            } else if self.rename.is_some() {
                self.rename = None;
            } else if self.version_pick.is_some() {
                self.version_pick = None;
            } else if self.choose_emu.is_some() {
                self.choose_emu = None;
            } else if self.settings_open {
                self.end_settings();
            } else if typing {
                ctx.memory_mut(|m| m.stop_text_input());
            } else if self.view == View::Game {
                self.close_game();
            }
            return;
        }
        if self.cheats.is_some() || self.mods.is_some() || self.confirm.is_some() {
            return;
        }
        let text_typed = |c: &str| ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Text(t) if t == c)));
        let eat_text = |c: &str| ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(t) if t == c)));
        let no_mod = ctx.input(|i| !i.modifiers.ctrl && !i.modifiers.alt && !i.modifiers.command);
        if self.help_open {
            if !typing && text_typed("?") {
                eat_text("?");
                self.help_open = false;
            }
            return;
        }
        if !typing && no_mod && text_typed("?") && self.choose_emu.is_none() && self.rename.is_none() && self.ident.is_none() {
            eat_text("?");
            self.help_open = true;
            return;
        }
        if self.ident.is_some() || self.rename.is_some() || self.choose_emu.is_some() {
            return;
        }
        if let Some(vp) = &mut self.version_pick {
            let n = self.lib.by_path(&vp.game_path).map(|g| g.versions.len()).unwrap_or(1).max(1);
            if pressed(Key::ArrowDown) {
                vp.sel = (vp.sel + 1) % n;
            }
            if pressed(Key::ArrowUp) {
                vp.sel = (vp.sel + n - 1) % n;
            }
            if pressed(Key::Enter) {
                self.later.push(Box::new(|a| a.version_ok()));
            }
            return;
        }
        if self.settings_open {
            return;
        }
        if self.view == View::Game {
            if typing {
                return;
            }
            if pressed(Key::Backspace) {
                self.close_game();
            } else if pressed(Key::Enter) {
                if let Some(p) = self.game_path.clone() {
                    self.launch_game(&p, None, false, None);
                }
            }
            return;
        }
        if self.view != View::Library {
            return;
        }
        if !typing && text_typed("/") {
            eat_text("/");
            self.focus_search = true;
            return;
        }
        if typing && !search_focused {
            return;
        }
        if !typing && no_mod && (text_typed("r") || text_typed("R")) {
            eat_text("r");
            eat_text("R");
            self.random_game();
            return;
        }
        if !typing && no_mod && (text_typed("f") || text_typed("F")) {
            eat_text("f");
            eat_text("F");
            if let Some(p) = self.selected_game().map(|g| g.path.clone()) {
                self.toggle_favorite(&p);
            }
            return;
        }
        let horiz_ok = !typing;
        let cols = self.grid_cols.max(1) as i64;
        let mut delta: Option<i64> = None;
        if horiz_ok && pressed(Key::ArrowLeft) {
            delta = Some(-1);
        } else if horiz_ok && pressed(Key::ArrowRight) {
            delta = Some(1);
        } else if pressed(Key::ArrowUp) {
            delta = Some(-cols);
        } else if pressed(Key::ArrowDown) {
            delta = Some(cols);
        }
        if let Some(d) = delta {
            if typing {
                ctx.memory_mut(|m| m.surrender_focus(search_id));
            }
            self.move_sel(d);
        } else if pressed(Key::Enter) {
            if let Some(p) = self.selected_game().map(|g| g.path.clone()) {
                self.launch_game(&p, None, false, None);
            }
        } else if pressed(Key::PageDown) {
            self.cycle_system(1);
        } else if pressed(Key::PageUp) {
            self.cycle_system(-1);
        }
    }

    fn move_sel(&mut self, d: i64) {
        if self.settings_open || self.view != View::Library || self.choose_emu.is_some() || self.visible.is_empty() {
            return;
        }
        let i = (self.selected as i64 + d).clamp(0, self.visible.len() as i64 - 1);
        self.select(i as usize, true);
    }

    // ---------- Manette (A = lancer, croix/stick = naviguer, LB/RB = console) ----------

    fn gamepad(&mut self, ctx: &egui::Context) {
        use gilrs::{Axis, Button, EventType};
        let Some(gilrs) = &mut self.gilrs else { return };
        let mut fresh: Vec<Button> = vec![];
        while let Some(ev) = gilrs.next_event() {
            match ev.event {
                EventType::ButtonPressed(btn, _) => {
                    if !self.pad.prev.contains(&btn) {
                        fresh.push(btn);
                    }
                    self.pad.prev.insert(btn);
                }
                EventType::ButtonReleased(btn, _) => {
                    self.pad.prev.remove(&btn);
                }
                _ => {}
            }
        }
        let Some((_, gp)) = gilrs.gamepads().next() else { return };
        // Tant qu'une manette est branchée, on la lit régulièrement
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
        if !ctx.input(|i| i.focused) {
            return;
        }
        let ax = gp.value(Axis::LeftStickX);
        let ay = gp.value(Axis::LeftStickY);
        let held = |b: Button| gp.is_pressed(b);
        let pressed = |b: Button| fresh.contains(&b);
        if self.help_open {
            if pressed(Button::East) || pressed(Button::South) {
                self.help_open = false;
            }
            return;
        }
        if let Some(vp) = &mut self.version_pick {
            let n = self.lib.by_path(&vp.game_path).map(|g| g.versions.len()).unwrap_or(1).max(1);
            if pressed(Button::DPadUp) {
                vp.sel = (vp.sel + n - 1) % n;
            }
            if pressed(Button::DPadDown) {
                vp.sel = (vp.sel + 1) % n;
            }
            if pressed(Button::South) {
                self.later.push(Box::new(|a| a.version_ok()));
            } else if pressed(Button::East) {
                self.version_pick = None;
            }
            return;
        }
        let dx = (held(Button::DPadRight) || ax > 0.6) as i64 - (held(Button::DPadLeft) || ax < -0.6) as i64;
        // gilrs : stick vers le haut = valeur positive
        let dy = (held(Button::DPadDown) || ay < -0.6) as i64 - (held(Button::DPadUp) || ay > 0.6) as i64;
        let t = ctx.input(|i| i.time) * 1000.0;
        if dx != 0 || dy != 0 {
            if t >= self.pad.next_repeat {
                let cols = self.grid_cols.max(1) as i64;
                self.move_sel(if dx != 0 { dx } else { dy * cols });
                self.pad.next_repeat = t + if self.pad.held { 110.0 } else { 350.0 };
                self.pad.held = true;
            }
        } else {
            self.pad.held = false;
            self.pad.next_repeat = 0.0;
        }
        if pressed(Button::South) {
            if self.cheats.is_some() || self.mods.is_some() {
                // rien : A ne lance pas le jeu derrière la fenêtre des triches / des mods
            } else if let Some(ce) = &self.choose_emu {
                if let Some(first) = ce.choices.first().cloned() {
                    self.later.push(Box::new(move |a| a.choose_emu_ok(first.0)));
                }
            } else if !self.settings_open && self.view == View::Library {
                if let Some(p) = self.selected_game().map(|g| g.path.clone()) {
                    self.launch_game(&p, None, false, None);
                }
            } else if !self.settings_open && self.view == View::Game {
                if let Some(p) = self.game_path.clone() {
                    self.launch_game(&p, None, false, None);
                }
            }
        }
        if pressed(Button::East) {
            if self.cheats.is_some() {
                self.cheats = None;
            } else if self.mods.is_some() {
                self.mods = None;
            } else if self.choose_emu.is_some() {
                self.choose_emu = None;
            } else if !self.settings_open && self.view == View::Game {
                self.close_game();
            }
        }
        if pressed(Button::LeftTrigger) {
            self.cycle_system(-1);
        }
        if pressed(Button::RightTrigger) {
            self.cycle_system(1);
        }
    }

    // ---------- Glisser-déposer de fichiers ----------

    fn dropped_files(&mut self, ctx: &egui::Context) {
        let files: Vec<String> =
            ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_string_lossy().to_string()).collect());
        if files.is_empty() {
            return;
        }
        if self.mods.is_some() {
            let path = self.mods.as_ref().map(|m| m.game_path.clone()).unwrap_or_default();
            self.add_mods(&path, files, None);
        } else if self.view == View::Decrypt && !self.settings_open && !self.any_modal() {
            self.dec.input = files.into_iter().next();
        }
    }
}

/// Ligne de la barre latérale (« .nav-item »).
fn nav_item(ui: &mut egui::Ui, label: &str, count: Option<usize>, color: Option<Color32>, active: bool, badge: Option<String>) -> egui::Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 34.0), Sense::click());
    let hovered = resp.hovered();
    if active || hovered {
        ui.painter().rect_filled(rect, 8, BG3);
    }
    let fg = if active || hovered { TEXT } else { MUTED };
    let font = if active { semi(14.0) } else { reg(14.0) };
    let mut x = rect.left() + 10.0;
    if let Some(c) = color {
        let sw = egui::Rect::from_center_size(egui::pos2(x + 4.0, rect.center().y), vec2(8.0, 8.0));
        ui.painter().rect_filled(sw, 2, c);
        x += 18.0;
    }
    let right_w = if count.is_some() || badge.is_some() { 40.0 } else { 0.0 };
    paint_text_clipped(ui, egui::pos2(x, rect.center().y - 10.0), label, font, fg, rect.right() - x - right_w - 6.0);
    if let Some(n) = count {
        ui.painter().text(egui::pos2(rect.right() - 10.0, rect.center().y), egui::Align2::RIGHT_CENTER, n.to_string(), reg(12.0), alpha(fg, 0.7));
    }
    if let Some(bdg) = badge {
        let r = egui::Rect::from_center_size(egui::pos2(rect.right() - 20.0, rect.center().y), vec2(22.0, 18.0));
        ui.painter().rect_filled(r, 9, ACCENT);
        ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, bdg, bold(11.0), Color32::WHITE);
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

fn sep(ui: &mut egui::Ui) {
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover());
    ui.painter().line_segment([r.left_center() + vec2(6.0, 0.0), r.right_center() - vec2(6.0, 0.0)], Stroke::new(1.0, LINE));
    ui.add_space(4.0);
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.covers.begin_frame(ctx);
        self.pump();
        self.keyboard(ctx);
        self.gamepad(ctx);
        self.dropped_files(ctx);
        self.tick_notes(ctx);
        self.tick_installs();
        // Bouton « précédent » de la souris : retour à la bibliothèque
        if ctx.input(|i| i.pointer.button_clicked(egui::PointerButton::Extra1))
            && self.view == View::Game
            && !self.settings_open
            && self.cheats.is_none()
            && self.mods.is_none()
        {
            self.close_game();
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.sidebar(ui);
        egui::CentralPanel::no_frame().frame(egui::Frame::new().fill(BG)).show(ui, |ui| match self.view {
            View::Library => self.library_view(ui),
            View::Game => self.game_view(ui),
            View::Shop => self.shop_view(ui),
            View::Extras => self.extras_view(ui),
            View::Decrypt => self.decrypt_view(ui),
        });
        if self.settings_open {
            self.settings_window(&ctx);
        }
        self.dialogs(&ctx);
        self.show_toasts(&ctx);
        let later = std::mem::take(&mut self.later);
        for f in later {
            f(self);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.flush_notes_sync();
        self.be.shutdown();
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        BG.to_normalized_gamma_f32()
    }
}
