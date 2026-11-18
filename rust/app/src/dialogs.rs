//! Fenêtres par-dessus les pages : menu clic droit d'un jeu, nom / collection, choix de l'émulateur,
//! choix de la version, « Ce n'est pas le bon jeu ? », codes de triche, mods, raccourcis, confirmation.

use crate::app::{App, Filter, ToastKind};
use crate::game_page::version_option;
use crate::model::*;
use crate::theme::{self, *};
use eframe::egui::{self, pos2, vec2, Color32, Id, Margin, Pos2, RichText, Sense, Stroke, Ui};
use serde_json::{json, Value};
use std::collections::HashSet;

pub struct CtxMenu {
    pub game_path: String,
    pub pos: Pos2,
    pub fresh: bool,
}
impl CtxMenu {
    pub fn new(game_path: String, pos: Pos2) -> Self {
        CtxMenu { game_path, pos, fresh: true }
    }
}

pub enum RenameFor {
    Game(String),
    NewCollection(Option<String>),
    RenameCollection(String),
}

pub struct RenameDlg {
    pub title: String,
    pub value: String,
    pub target: RenameFor,
    pub focus: bool,
}
impl RenameDlg {
    pub fn new(title: &str, value: &str, target: RenameFor) -> Self {
        RenameDlg { title: title.into(), value: value.into(), target, focus: true }
    }
}

pub enum EmuThen {
    Launch { game_path: String, version: Option<String> },
    OpenEmulator { game_path: String, graphic_packs: bool },
    SaveFolder { game_path: String },
}

pub struct ChooseEmu {
    pub title: String,
    pub choices: Vec<(String, String)>,
    pub remember: bool,
    pub then: EmuThen,
}
impl ChooseEmu {
    /// D'après la réponse { choose: [{id, name}], systemName }.
    pub fn new(v: &Value, then: EmuThen) -> Self {
        ChooseEmu {
            title: format!("Quel émulateur pour {} ?", s(v, "systemName")),
            choices: arr(v, "choose").iter().map(|c| (s(c, "id"), s(c, "name"))).collect(),
            remember: true,
            then,
        }
    }
}

pub struct VersionPick {
    pub game_path: String,
    pub sel: usize,
    pub remember: bool,
}

pub struct IdentDlg {
    pub game_path: String,
    pub system: String,
    pub current: String,
    pub kind: String,
    pub own_title: Option<String>,
    pub query: String,
    pub results: Vec<String>,
    pub seq: u64,
    pub typed_at: Option<f64>,
    pub focus: bool,
    pub searched: bool,
}
impl IdentDlg {
    pub fn new(g: &Game) -> Self {
        let kind = g.ident_kind().unwrap_or_default();
        let title = g.ident.as_ref().and_then(|i| i.title.clone());
        let current = match &title {
            Some(t) => format!("{} : {t}", if kind == "guess" { "Proposition actuelle" } else { "Reconnu comme" }),
            None => "Ce jeu n’est pas reconnu pour l’instant.".into(),
        };
        IdentDlg {
            game_path: g.path.clone(),
            system: g.system.clone(),
            current,
            kind,
            own_title: title,
            query: String::new(),
            results: vec![],
            seq: 0,
            typed_at: None,
            focus: true,
            searched: false,
        }
    }
}

pub struct CheatsDlg {
    pub game: Game,
    pub r: Value,
    pub emulator: Option<String>,
    pub emulator_id: Option<String>,
    pub supported: bool,
    pub active: HashSet<String>,
    pub search: String,
    pub only_active: bool,
    pub busy: HashSet<String>,
    pub copied: Option<(String, f64)>,
    pub focus: bool,
}
impl CheatsDlg {
    pub fn new(g: &Game, r: Value, st: Value, emulator_id: Option<String>) -> Self {
        CheatsDlg {
            game: g.clone(),
            r,
            emulator: Some(s(&st, "emulator")).filter(|e| !e.is_empty()),
            emulator_id,
            supported: b(&st, "supported"),
            active: arr(&st, "active").iter().filter_map(|x| x.as_str().map(String::from)).collect(),
            search: String::new(),
            only_active: false,
            busy: HashSet::new(),
            copied: None,
            focus: true,
        }
    }
}

pub struct ModsDlg {
    pub game_path: String,
    pub name: String,
    pub mods: Vec<Value>,
}

pub enum ConfirmFor {
    DeleteCollection(String),
    RemoveEmuGroup { ids: Vec<String>, installed_id: Option<String>, label: String, dir: Option<String> },
    DeleteEmuFiles { ids: Vec<String>, installed_id: Option<String>, label: String },
}

pub struct ConfirmDlg {
    pub title: String,
    pub text: String,
    pub target: ConfirmFor,
    pub ok: String,
    pub cancel: String,
}
impl ConfirmDlg {
    pub fn new(title: &str, text: &str, target: ConfirmFor) -> Self {
        ConfirmDlg { title: title.into(), text: text.into(), target, ok: "OK".into(), cancel: "Annuler".into() }
    }
}

const CHEAT_HELP: [(&str, &str); 3] = [
    ("nds", "melonDS : System → Setup cheat codes, puis colle le code dans un nouveau code."),
    ("ps1", "DuckStation : propriétés du jeu → Triches."),
    ("psp", "PPSSPP : menu pause → Triches (codes CWCheat)."),
];

/// Raccourci : touches, ce qu'il fait.
type Shortcut = (&'static [&'static str], &'static str);

const HELP: [(&str, &[Shortcut]); 4] = [
    (
        "Bibliothèque",
        &[
            (&["←", "↑", "↓", "→"], "Naviguer dans la grille"),
            (&["Entrée"], "Lancer le jeu sélectionné"),
            (&["/"], "Rechercher un jeu"),
            (&["F"], "Ajouter ou retirer des favoris"),
            (&["R"], "Jeu au hasard dans la liste"),
            (&["Page ↑", "Page ↓"], "Console précédente / suivante"),
            (&["Clic droit"], "Menu du jeu (nom, image, collections…)"),
        ],
    ),
    ("Page d’un jeu", &[(&["Entrée"], "Jouer"), (&["Échap"], "Retour à la bibliothèque"), (&["Retour"], "Retour à la bibliothèque")]),
    ("Partout", &[(&["?"], "Afficher cette aide"), (&["Échap"], "Fermer une fenêtre"), (&["F11"], "Plein écran")]),
    (
        "Manette",
        &[(&["Croix", "Stick"], "Naviguer"), (&["A"], "Lancer / valider"), (&["B"], "Retour / annuler"), (&["LB", "RB"], "Console précédente / suivante")],
    ),
];

/// Cadre d'une petite fenêtre (« .modal-box »).
fn modal_frame() -> egui::Frame {
    egui::Frame::new().fill(BG2).stroke(Stroke::new(1.0, LINE)).corner_radius(12).inner_margin(22).shadow(egui::Shadow {
        offset: [0, 20],
        blur: 60,
        spread: 0,
        color: Color32::from_black_alpha(150),
    })
}

/// Cadre d'une grande fenêtre (réglages, triches, mods).
pub fn win_frame() -> egui::Frame {
    egui::Frame::new().fill(BG).stroke(Stroke::new(1.0, LINE)).corner_radius(12).inner_margin(0).shadow(egui::Shadow {
        offset: [0, 20],
        blur: 60,
        spread: 0,
        color: Color32::from_black_alpha(150),
    })
}

pub fn modal_title(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(text).font(semi(17.0)).color(TEXT));
    ui.add_space(10.0);
}

/// En-tête d'une grande fenêtre (« .win-head ») : titre, sous-titre et « ✕ Fermer ».
pub fn win_head(ui: &mut Ui, title: &str, sub: Option<&str>, size: f32) -> bool {
    let mut close = false;
    egui::Frame::new().fill(BG2).corner_radius(egui::CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 }).inner_margin(Margin::symmetric(20, 14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - 110.0).max(100.0));
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(egui::Label::new(RichText::new(title).font(bold(size)).color(TEXT)).truncate());
                if let Some(sb) = sub {
                    ui.label(RichText::new(sb).font(reg(12.0)).color(MUTED));
                }
            });
            theme::right_to_left(ui, |ui| {
                if theme::button(ui, "✕ Fermer").clicked() {
                    close = true;
                }
            });
        });
    });
    let r = ui.min_rect();
    ui.painter().line_segment([pos2(r.left(), r.bottom()), pos2(r.right(), r.bottom())], Stroke::new(1.0, LINE));
    close
}

fn menu_item(ui: &mut Ui, label: &str) -> bool {
    let w = ui.available_width().max(272.0);
    let (rect, resp) = ui.allocate_exact_size(vec2(w, 34.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, 6, alpha(Color32::WHITE, 0.08));
    }
    paint_text_clipped(ui, pos2(rect.left() + 12.0, rect.center().y - 10.0), label, reg(14.0), TEXT, w - 24.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked()
}

impl App {
    pub fn dialogs(&mut self, ctx: &egui::Context) {
        self.ctx_menu_ui(ctx);
        self.cheats_ui(ctx);
        self.mods_ui(ctx);
        self.ident_ui(ctx);
        self.version_ui(ctx);
        self.choose_emu_ui(ctx);
        self.rename_ui(ctx);
        self.help_ui(ctx);
        self.confirm_ui(ctx);
    }

    // ---------- Menu clic droit d'un jeu ----------

    fn ctx_menu_ui(&mut self, ctx: &egui::Context) {
        let Some(menu) = &mut self.ctx_menu else { return };
        let fresh = std::mem::replace(&mut menu.fresh, false);
        let path = menu.game_path.clone();
        let Some(g) = self.lib.by_path(&path).cloned() else {
            self.ctx_menu = None;
            return;
        };
        let screen = ctx.content_rect();
        let pos = pos2(menu.pos.x.clamp(8.0, (screen.right() - 290.0).max(8.0)), menu.pos.y.max(8.0));
        let ov = self.cfg.overrides.get(&g.path).cloned().unwrap_or_default();
        let fav = is_fav(&self.cfg, &g);
        let cols: Vec<(String, bool)> =
            self.cfg.collections.iter().take(8).map(|(n, _)| (n.clone(), in_collection(&self.cfg, &g, n))).collect();
        let mut chosen: Option<crate::app::Later> = None;
        let area = egui::Area::new(Id::unique("ctx-menu")).fixed_pos(pos).order(egui::Order::Foreground).constrain(true).show(ctx, |ui| {
            egui::Frame::new()
                .fill(BG2)
                .stroke(Stroke::new(1.0, LINE))
                .corner_radius(10)
                .inner_margin(4)
                .shadow(egui::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(115) })
                .show(ui, |ui| {
                    ui.set_min_width(280.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let p = g.path.clone();
                    let mut pick = |f: crate::app::Later| chosen = Some(f);
                    if menu_item(ui, if fav { "☆ Retirer des favoris" } else { "⭐ Ajouter aux favoris" }) {
                        let p = p.clone();
                        pick(Box::new(move |a| a.toggle_favorite(&p)));
                    }
                    if menu_item(ui, "✏ Modifier le nom") {
                        let p = p.clone();
                        pick(Box::new(move |a| a.rename_game(&p)));
                    }
                    if menu_item(ui, "🖼 Modifier l'image") {
                        let p = p.clone();
                        pick(Box::new(move |a| a.pick_cover(&p)));
                    }
                    if g.ident.is_some() && menu_item(ui, "🔎 Ce n'est pas le bon jeu ?") {
                        let p = p.clone();
                        pick(Box::new(move |a| a.fix_identity(&p)));
                    }
                    if menu_item(ui, "⚙ Modifier les paramètres dans l'émulateur") {
                        let p = p.clone();
                        pick(Box::new(move |a| a.open_game_emulator(&p, None, false)));
                    }
                    for (n, inside) in &cols {
                        let label = if *inside { format!("➖ Retirer de « {n} »") } else { format!("📚 Ajouter à « {n} »") };
                        if menu_item(ui, &label) {
                            let (p, n, v) = (p.clone(), n.clone(), !inside);
                            pick(Box::new(move |a| a.toggle_collection(&p, &n, v)));
                        }
                    }
                    if menu_item(ui, "📚 Nouvelle collection avec ce jeu…") {
                        let p = p.clone();
                        pick(Box::new(move |a| a.new_collection(Some(p))));
                    }
                    if menu_item(ui, "🧩 Mods…") {
                        let p = p.clone();
                        pick(Box::new(move |a| a.open_mods(&p)));
                    }
                    if menu_item(ui, "💾 Ouvrir le dossier de sauvegarde") {
                        let p = p.clone();
                        pick(Box::new(move |a| a.open_save_folder(&p, None)));
                    }
                    if g.system == "wiiu" && menu_item(ui, "🎨 Ouvrir les packs graphiques") {
                        let p = p.clone();
                        pick(Box::new(move |a| a.open_game_emulator(&p, None, true)));
                    }
                    if !ov.name.is_empty() || !ov.cover.is_empty() {
                        ui.add_space(4.0);
                        let r = ui.available_rect_before_wrap();
                        ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, LINE));
                        ui.add_space(4.0);
                    }
                    if !ov.name.is_empty() && menu_item(ui, "↺ Rétablir le nom d'origine") {
                        let p = p.clone();
                        pick(Box::new(move |a| a.call_quiet(move |be| be.set_game_name(&p, ""))));
                    }
                    if !ov.cover.is_empty() && menu_item(ui, "↺ Rétablir l'image d'origine") {
                        let p = p.clone();
                        pick(Box::new(move |a| a.call_quiet(move |be| be.clear_game_cover(&p))));
                    }
                });
        });
        if let Some(f) = chosen {
            self.ctx_menu = None;
            self.later.push(f);
            return;
        }
        let clicked_out = ctx.input(|i| {
            i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p))
        });
        let scrolled = ctx.input(|i| i.smooth_scroll_delta.y != 0.0);
        if !fresh && (clicked_out || scrolled || !ctx.input(|i| i.focused)) {
            self.ctx_menu = None;
        }
    }

    // ---------- Nom d'un jeu / d'une collection ----------

    fn rename_ui(&mut self, ctx: &egui::Context) {
        let Some(dlg) = &mut self.rename else { return };
        let mut done: Option<Option<String>> = None;
        egui::Modal::new(Id::unique("rename-modal")).frame(modal_frame()).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
            ui.set_width(336.0);
            modal_title(ui, &dlg.title);
            let r = ui.add(egui::TextEdit::singleline(&mut dlg.value).desired_width(f32::INFINITY).margin(Margin::symmetric(10, 7)));
            if dlg.focus {
                dlg.focus = false;
                r.request_focus();
                if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), r.id) {
                    let all = egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(dlg.value.chars().count()));
                    st.cursor.set_char_range(Some(all));
                    st.store(ui.ctx(), r.id);
                }
            }
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                done = Some(Some(dlg.value.clone()));
            }
            ui.add_space(14.0);
            theme::right_to_left(ui, |ui| {
                if theme::primary(ui, "Enregistrer").clicked() {
                    done = Some(Some(dlg.value.clone()));
                }
                if theme::button(ui, "Annuler").clicked() {
                    done = Some(None);
                }
            });
        });
        let Some(res) = done else { return };
        let dlg = self.rename.take().unwrap();
        let Some(name) = res else { return };
        match dlg.target {
            RenameFor::Game(p) => self.call_quiet(move |be| be.set_game_name(&p, &name)),
            RenameFor::NewCollection(game) => {
                let with_game = game.is_some();
                self.call_meta(
                    move |be| be.create_collection(&name, game.as_deref()),
                    move |app, v| {
                        if b(v, "ok") && !with_game {
                            app.toast(format!("Collection « {} » créée : ajoute-y des jeux par clic droit", s(v, "value")), ToastKind::Ok);
                        }
                    },
                );
            }
            RenameFor::RenameCollection(old) => self.call_meta(
                move |be| be.rename_collection(&old, &name),
                |app, v| {
                    if b(v, "ok") {
                        app.reload_config();
                        app.set_filter(Filter::Collection(s(v, "value")));
                    }
                },
            ),
        }
    }

    // ---------- Choix de l'émulateur ----------

    fn choose_emu_ui(&mut self, ctx: &egui::Context) {
        let Some(dlg) = &mut self.choose_emu else { return };
        let mut pick: Option<Option<String>> = None;
        egui::Modal::new(Id::unique("emu-modal")).frame(modal_frame()).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
            ui.set_width(336.0);
            modal_title(ui, &dlg.title);
            ui.spacing_mut().item_spacing.y = 8.0;
            for (i, (id, name)) in dlg.choices.iter().enumerate() {
                let kind = if i == 0 { Kind::Primary } else { Kind::Normal };
                let r = ui.scope(|ui| {
                    ui.set_width(336.0);
                    ui.with_layout(egui::Layout::top_down_justified(egui::Align::Min), |ui| theme::btn(ui, name, kind, false, true)).inner
                });
                if r.inner.clicked() {
                    pick = Some(Some(id.clone()));
                }
            }
            ui.add_space(6.0);
            ui.checkbox(&mut dlg.remember, RichText::new("Toujours utiliser cet émulateur pour cette console").font(reg(13.0)).color(MUTED));
            ui.add_space(6.0);
            theme::right_to_left(ui, |ui| {
                if theme::button(ui, "Annuler").clicked() {
                    pick = Some(None);
                }
            });
        });
        match pick {
            Some(Some(id)) => self.choose_emu_ok(id),
            Some(None) => self.choose_emu = None,
            None => {}
        }
    }

    pub fn choose_emu_ok(&mut self, id: String) {
        let Some(dlg) = self.choose_emu.take() else { return };
        match dlg.then {
            EmuThen::Launch { game_path, version } => self.launch_game(&game_path, Some(id), dlg.remember, version),
            EmuThen::OpenEmulator { game_path, graphic_packs } => self.open_game_emulator(&game_path, Some(id), graphic_packs),
            EmuThen::SaveFolder { game_path } => self.open_save_folder(&game_path, Some(id)),
        }
    }

    // ---------- Version à lancer ----------

    fn version_ui(&mut self, ctx: &egui::Context) {
        let Some(vp) = &mut self.version_pick else { return };
        let Some(g) = self.lib.by_path(&vp.game_path).cloned() else {
            self.version_pick = None;
            return;
        };
        let mut act: Option<bool> = None;
        egui::Modal::new(Id::unique("version-modal")).frame(modal_frame()).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
            ui.set_width(416.0);
            ui.label(RichText::new(&g.name).font(semi(17.0)).color(TEXT));
            ui.label(RichText::new(format!("SÉLECTIONNEZ UNE VERSION À LANCER ({})", g.versions.len())).font(bold(12.0)).color(MUTED));
            ui.add_space(8.0);
            egui::Frame::new().fill(Color32::from_rgb(0x0c, 0x0e, 0x14)).stroke(Stroke::new(1.0, LINE)).corner_radius(6).inner_margin(8).show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(280.0).auto_shrink([false, true]).show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    for (i, p) in g.versions.iter().enumerate() {
                        let v = self.lib.raw_by_path(p);
                        let label = v.and_then(|v| v.version_label.clone()).unwrap_or_else(|| v.map(|v| v.file.clone()).unwrap_or_default());
                        let file = v.map(|v| v.file.clone()).unwrap_or_default();
                        let r = version_option(ui, &label, &file, i == vp.sel, p);
                        if r.clicked() {
                            vp.sel = i;
                        }
                        if r.double_clicked() {
                            act = Some(true);
                        }
                    }
                });
            });
            ui.add_space(6.0);
            ui.checkbox(&mut vp.remember, RichText::new("Toujours utiliser cette option").font(reg(13.0)).color(MUTED));
            ui.add_space(4.0);
            ui.label(RichText::new("Clique sur « Versions » dans la page de ce jeu pour modifier ta sélection.").font(reg(13.0)).color(MUTED));
            ui.add_space(10.0);
            theme::right_to_left(ui, |ui| {
                if theme::button(ui, "Annuler").clicked() {
                    act = Some(false);
                }
                if theme::primary(ui, "Jouer").clicked() {
                    act = Some(true);
                }
            });
        });
        match act {
            Some(true) => self.version_ok(),
            Some(false) => self.version_pick = None,
            None => {}
        }
    }

    pub fn version_ok(&mut self) {
        let Some(vp) = self.version_pick.take() else { return };
        let Some(g) = self.lib.by_path(&vp.game_path).cloned() else { return };
        let Some(version) = g.versions.get(vp.sel).cloned() else { return };
        if vp.remember {
            let (group, v) = (g.group.clone().unwrap_or_default(), version.clone());
            self.call_meta(move |be| be.set_version_choice(&group, &v), |_, _| {});
        }
        self.launch_game(&g.path, None, false, Some(version));
    }

    // ---------- « Ce n'est pas le bon jeu ? » ----------

    pub fn ident_search(&mut self) {
        let Some(d) = &mut self.ident else { return };
        d.seq += 1;
        d.typed_at = None;
        let seq = d.seq;
        let q = d.query.trim().to_string();
        if q.is_empty() {
            d.results = d.own_title.clone().into_iter().collect();
            d.searched = true;
            return;
        }
        let sys = d.system.clone();
        self.call(
            move |be| be.search_titles(&sys, &q),
            move |app, r| {
                if let Some(d) = &mut app.ident {
                    if d.seq == seq {
                        d.searched = true;
                        match r {
                            Ok(Value::Array(a)) => d.results = a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
                            Ok(_) => d.results = vec![],
                            Err(e) => {
                                d.results = vec![];
                                app.toast(e.to_string(), ToastKind::Error);
                            }
                        }
                    }
                }
            },
        );
    }

    fn ident_choose(&mut self, title: Option<String>, msg: String) {
        let Some(d) = self.ident.take() else { return };
        let p = d.game_path.clone();
        self.call(
            move |be| be.choose_title(&p, title),
            move |app, r| match r {
                Ok(_) => app.rescan_then(true, move |app| app.toast(msg, ToastKind::Ok)),
                Err(e) => app.toast(e.to_string(), ToastKind::Error),
            },
        );
    }

    fn ident_ui(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if let Some(d) = &self.ident {
            if let Some(t) = d.typed_at {
                if now - t > 0.15 {
                    self.ident_search();
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(60));
                }
            }
        }
        let Some(d) = &mut self.ident else { return };
        let mut action: Option<(Option<String>, String)> = None;
        let mut close = false;
        egui::Modal::new(Id::unique("ident-modal")).frame(modal_frame()).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
            ui.set_width(476.0);
            modal_title(ui, "Ce n'est pas le bon jeu ?");
            ui.add(egui::Label::new(RichText::new(&d.current).font(reg(13.0)).color(MUTED)).wrap());
            ui.add_space(6.0);
            let r = ui.add(
                egui::TextEdit::singleline(&mut d.query)
                    .hint_text(RichText::new("Cherche le vrai jeu (ex. zelda minish)").color(MUTED))
                    .desired_width(f32::INFINITY)
                    .margin(Margin::symmetric(10, 7)),
            );
            if d.focus {
                d.focus = false;
                r.request_focus();
            }
            if r.changed() {
                d.typed_at = Some(now);
            }
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(320.0).auto_shrink([false, true]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                if d.results.is_empty() {
                    if d.searched {
                        let t = if d.query.trim().is_empty() { "Tape le nom du jeu." } else { "Aucun titre trouvé. Essaie avec moins de mots." };
                        ui.label(RichText::new(t).font(reg(13.0)).color(MUTED));
                    }
                } else {
                    for t in &d.results {
                        let clean = clean_title(t);
                        let h = if clean != *t { 46.0 } else { 32.0 };
                        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
                        if resp.hovered() {
                            ui.painter().rect_filled(rect, 6, alpha(Color32::WHITE, 0.08));
                        }
                        paint_text_clipped(ui, pos2(rect.left() + 10.0, rect.top() + 6.0), &clean, reg(14.0), TEXT, rect.width() - 20.0);
                        if clean != *t {
                            paint_text_clipped(ui, pos2(rect.left() + 10.0, rect.top() + 26.0), t, reg(11.0), MUTED, rect.width() - 20.0);
                        }
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            action = Some((Some(t.clone()), format!("« {clean} » retenu pour ce fichier")));
                        }
                    }
                }
            });
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if theme::button(ui, "Aucun de ceux-là")
                    .on_hover_text("Le jeu n'est dans aucune liste (hack, traduction…) : le nom du fichier reste")
                    .clicked()
                {
                    action = Some((Some(String::new()), "Ce fichier gardera son propre nom".into()));
                }
                if d.kind == "manual" && theme::button(ui, "Détection automatique").clicked() {
                    action = Some((None, "Détection automatique rétablie".into()));
                }
                theme::right_to_left(ui, |ui| {
                    if theme::button(ui, "Fermer").clicked() {
                        close = true;
                    }
                });
            });
        });
        if close {
            self.ident = None;
        } else if let Some((title, msg)) = action {
            self.ident_choose(title, msg);
        }
    }

    // ---------- Codes de triche ----------

    fn cheats_ui(&mut self, ctx: &egui::Context) {
        let Some(d) = &mut self.cheats else { return };
        let screen = ctx.content_rect();
        let size = vec2((screen.width() * 0.94).min(820.0), (screen.height() * 0.92).min(780.0));
        let now = ctx.input(|i| i.time);
        let mut close = false;
        let mut toggle: Option<(Value, bool)> = None;
        let emu = d.emulator.clone().unwrap_or_default();
        let resp = egui::Modal::new(Id::unique("cheats-modal")).frame(win_frame()).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
            ui.set_width(size.x);
            ui.set_max_width(size.x);
            ui.set_height(size.y);
            ui.spacing_mut().item_spacing.y = 0.0;
            let sub = format!("{} · base libretro (RetroArch)", s(&d.r, "name"));
            if win_head(ui, &format!("Codes de triche · {}", d.game.name), Some(&sub), 17.0) {
                close = true;
            }
            let total = f(&d.r, "count").unwrap_or(0.0) as usize;
            let words: Vec<String> = norm(&d.search).split_whitespace().map(String::from).collect();
            // Lignes à afficher
            let mut rows: Vec<(String, Vec<Value>)> = vec![];
            let mut shown = 0;
            for grp in arr(&d.r, "groups") {
                let title = s(grp, "title");
                let head = norm(&title);
                let list: Vec<Value> = arr(grp, "cheats")
                    .iter()
                    .filter(|c| {
                        let desc = norm(&s(c, "desc"));
                        (words.is_empty() || words.iter().all(|w| head.contains(w.as_str()) || desc.contains(w.as_str())))
                            && (!d.only_active || d.active.contains(&norm_code(&s(c, "code"))))
                    })
                    .cloned()
                    .collect();
                if list.is_empty() {
                    continue;
                }
                shown += list.len();
                rows.push((title, list));
            }
            egui::Frame::new().inner_margin(Margin { left: 20, right: 20, top: 14, bottom: 0 }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let count = if !words.is_empty() || d.only_active { format!("{shown} / {total} codes") } else { format!("{total} codes") };
                    let cw = 150.0 + if d.supported { 170.0 } else { 0.0 };
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut d.search)
                            .hint_text(RichText::new("Rechercher un effet (money, speed, items…)").color(MUTED))
                            .desired_width((ui.available_width() - cw).max(160.0))
                            .margin(Margin::symmetric(10, 7)),
                    );
                    if d.focus {
                        d.focus = false;
                        r.request_focus();
                    }
                    if d.supported {
                        let label = if d.active.is_empty() { "Actifs seulement".to_string() } else { format!("Actifs seulement ({})", d.active.len()) };
                        ui.checkbox(&mut d.only_active, RichText::new(label).font(reg(13.0)).color(MUTED));
                    }
                    ui.label(RichText::new(count).font(reg(13.0)).color(MUTED));
                });
                ui.add_space(10.0);
                let help = if d.supported {
                    format!("« Utiliser » ajoute le code dans {emu} et y active les triches : il s'applique au prochain lancement du jeu (relance-le s'il tourne déjà). « ✓ Activé » le retire.")
                } else {
                    let who = if emu.is_empty() {
                        "Aucun émulateur n'est configuré pour cette console".to_string()
                    } else {
                        format!("{emu} ne peut pas encore recevoir les codes tout seul")
                    };
                    let tip = CHEAT_HELP.iter().find(|(k, _)| *k == d.game.system).map(|(_, t)| *t).unwrap_or("RetroArch : Menu rapide → Triches.");
                    format!("{who} : copie un code et ajoute-le dans ses triches. {tip}")
                };
                theme::hint(ui, format!("{help} Évite d’activer beaucoup de codes à la fois : certains se contredisent ou demandent un code « maître »."));
                ui.add_space(8.0);
            });
            egui::ScrollArea::vertical().id_salt("cheat-list").auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::new().inner_margin(Margin { left: 20, right: 20, top: 0, bottom: 20 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if rows.is_empty() {
                        let t = if d.only_active && d.active.is_empty() { "Aucun code actif pour ce jeu." } else { "Aucun code ne correspond à ta recherche." };
                        muted(ui, t, 13.0);
                    }
                    for (title, list) in &rows {
                        if !title.is_empty() {
                            ui.add_space(12.0);
                            ui.label(RichText::new(title.to_uppercase()).font(semi(12.0)).color(HEAD));
                            ui.add_space(6.0);
                            let r = ui.available_rect_before_wrap();
                            ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, LINE));
                        }
                        for c in list {
                            let key = norm_code(&s(c, "code"));
                            let on = d.active.contains(&key);
                            let text = fmt_cheat(&s(c, "code"));
                            ui.add_space(10.0);
                            ui.horizontal(|ui| {
                                let desc = if on { format!("● {}", s(c, "desc")) } else { s(c, "desc") };
                                let mut job = egui::text::LayoutJob::default();
                                if on {
                                    job.append("● ", 0.0, egui::TextFormat::simple(semi(14.0), OK));
                                }
                                job.append(&s(c, "desc"), 0.0, egui::TextFormat::simple(semi(14.0), TEXT));
                                job.wrap.max_width = (ui.available_width() - 230.0).max(120.0);
                                let _ = desc;
                                ui.add(egui::Label::new(job).wrap().selectable(true));
                                theme::right_to_left(ui, |ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    let copied = d.copied.as_ref().is_some_and(|(k, t)| *k == text && now - t < 1.4);
                                    if theme::small(ui, if copied { "Copié ✓" } else { "Copier" }).clicked() {
                                        ui.ctx().copy_text(text.clone());
                                        d.copied = Some((text.clone(), now));
                                    }
                                    if copied {
                                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
                                    }
                                    if d.supported {
                                        let busy = d.busy.contains(&key);
                                        let (label, kind, tip) = if on {
                                            ("✓ Activé".to_string(), Kind::Normal, format!("Retirer ce code de {emu}"))
                                        } else {
                                            (format!("Utiliser dans {emu}"), Kind::Primary, format!("Ajoute le code dans {emu} et active les triches"))
                                        };
                                        let r = if on {
                                            ui.scope(|ui| {
                                                let v = ui.visuals_mut();
                                                v.widgets.inactive.weak_bg_fill = alpha(OK, 0.14);
                                                v.widgets.inactive.bg_stroke = Stroke::new(1.0, alpha(OK, 0.5));
                                                v.widgets.inactive.fg_stroke = Stroke::new(1.0, OK);
                                                v.widgets.hovered.weak_bg_fill = alpha(DANGER, 0.12);
                                                v.widgets.hovered.bg_stroke = Stroke::new(1.0, alpha(DANGER, 0.5));
                                                v.widgets.hovered.fg_stroke = Stroke::new(1.0, DANGER);
                                                let rich = RichText::new(&label).font(reg(13.0));
                                                ui.add_enabled(!busy, egui::Button::new(rich).corner_radius(8).min_size(vec2(0.0, 26.0)))
                                            })
                                            .inner
                                        } else {
                                            theme::btn(ui, &label, kind, true, !busy)
                                        };
                                        if r.on_hover_text(tip).clicked() {
                                            toggle = Some((c.clone(), !on));
                                        }
                                    }
                                });
                            });
                            ui.add_space(6.0);
                            egui::Frame::new().fill(BG2).corner_radius(6).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                egui::ScrollArea::vertical().id_salt(("code", &key, &text)).max_height(7.6 * 17.0).auto_shrink([false, true]).show(ui, |ui| {
                                    ui.add(
                                        egui::Label::new(RichText::new(&text).font(egui::FontId::monospace(12.0)).color(Color32::from_rgb(0xc9, 0xd3, 0xf0)))
                                            .selectable(true)
                                            .extend(),
                                    );
                                });
                            });
                            ui.add_space(10.0);
                            let r = ui.available_rect_before_wrap();
                            ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, alpha(LINE, 0.6)));
                        }
                    }
                });
            });
        });
        if close || resp.backdrop_response.clicked() {
            self.cheats = None;
            return;
        }
        if let Some((c, on)) = toggle {
            self.use_cheat(c, on);
        }
    }

    fn use_cheat(&mut self, c: Value, on: bool) {
        let Some(d) = &mut self.cheats else { return };
        let key = norm_code(&s(&c, "code"));
        d.busy.insert(key.clone());
        let gref = d.game.to_ref();
        let eid = d.emulator_id.clone();
        let had = !d.active.is_empty();
        let desc = s(&c, "desc");
        let cheat = json!({ "desc": c.get("desc"), "code": c.get("code"), "extra": c.get("extra") });
        self.call(
            move |be| be.use_cheat(gref, eid, cheat, on),
            move |app, r| {
                if let Some(d) = &mut app.cheats {
                    d.busy.remove(&key);
                }
                let r = match r {
                    Ok(v) => v,
                    Err(e) => return app.toast(e.to_string(), ToastKind::Error),
                };
                if !b(&r, "ok") {
                    return app.toast(s(&r, "error"), ToastKind::Error);
                }
                if let Some(d) = &mut app.cheats {
                    d.active = arr(&r, "active").iter().filter_map(|x| x.as_str().map(String::from)).collect();
                }
                let emu = s(&r, "emulator");
                if on && b(&r, "single") && had {
                    app.toast(format!("{emu} n'accepte qu'un code à la fois : l'ancien a été retiré."), ToastKind::Info);
                } else if on {
                    app.toast(format!("« {desc} » ajouté à {emu} : actif au prochain lancement du jeu."), ToastKind::Ok);
                }
            },
        );
    }

    // ---------- Mods ----------

    pub fn open_mods(&mut self, path: &str) {
        let Some(g) = self.lib.by_path(path) else { return };
        self.mods = Some(ModsDlg { game_path: g.path.clone(), name: g.name.clone(), mods: vec![] });
        let p = g.path.clone();
        self.call(move |be| be.list_mods(&p), |app, r| app.mods_reply(r));
    }

    fn mods_reply(&mut self, r: anyhow::Result<Value>) {
        match r {
            Ok(v) => {
                let err = s(&v, "error");
                if !err.is_empty() {
                    self.toast_for(err, ToastKind::Error, 8.0);
                }
                if let (Some(d), Some(list)) = (&mut self.mods, v.get("mods").and_then(|m| m.as_array())) {
                    d.mods = list.clone();
                }
            }
            Err(e) => self.toast_for(e.to_string(), ToastKind::Error, 8.0),
        }
    }

    pub fn add_mods(&mut self, path: &str, files: Vec<String>, pick: Option<String>) {
        let Some(g) = self.lib.by_path(path) else { return };
        let gref = g.to_ref();
        self.call(
            move |be| be.add_mods(gref, files, pick),
            |app, r| {
                if let Ok(v) = &r {
                    let n = f(v, "added").unwrap_or(0.0) as usize;
                    if n > 0 {
                        let p = plural(n);
                        app.toast(format!("{n} mod{p} ajouté{p} : actif{p} au prochain lancement."), ToastKind::Ok);
                    }
                }
                app.mods_reply(r);
            },
        );
    }

    fn mods_ui(&mut self, ctx: &egui::Context) {
        let Some(d) = &self.mods else { return };
        let screen = ctx.content_rect();
        let size = vec2((screen.width() * 0.94).min(620.0), (screen.height() * 0.92).min(620.0));
        let hovering_files = ctx.input(|i| !i.raw.hovered_files.is_empty());
        let mut close = false;
        let mut act: Option<crate::app::Later> = None;
        let path = d.game_path.clone();
        let resp = egui::Modal::new(Id::unique("mods-modal")).frame(win_frame()).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
            ui.set_width(size.x);
            ui.set_max_width(size.x);
            ui.set_height(size.y);
            ui.spacing_mut().item_spacing.y = 0.0;
            if win_head(ui, &format!("Mods · {}", d.name), Some("Patchs IPS / BPS / UPS · dossiers romfs / exefs / cheats (Switch, 3DS)"), 17.0) {
                close = true;
            }
            egui::ScrollArea::vertical().id_salt("mods-body").auto_shrink([false, false]).show(ui, |ui| {
                egui::Frame::new().inner_margin(Margin { left: 20, right: 20, top: 16, bottom: 20 }).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 12.0;
                    ui.horizontal(|ui| {
                        if theme::primary(ui, "+ Ajouter un mod…").clicked() {
                            let p = path.clone();
                            act = Some(Box::new(move |a| a.add_mods(&p, vec![], None)));
                        }
                        if theme::button(ui, "📁 Ajouter un dossier…").clicked() {
                            let p = path.clone();
                            act = Some(Box::new(move |a| a.add_mods(&p, vec![], Some("folder".into()))));
                        }
                    });
                    let over = hovering_files;
                    egui::Frame::new()
                        .fill(if over { alpha(ACCENT, 0.08) } else { Color32::TRANSPARENT })
                        .stroke(Stroke::new(2.0, if over { ACCENT } else { LINE }))
                        .corner_radius(RADIUS)
                        .inner_margin(18)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("Glisse ici un patch (.ips, .bps, .ups), une archive (.zip, .7z, .rar) ou un dossier de mod")
                                        .font(reg(13.0))
                                        .color(if over { TEXT } else { MUTED }),
                                );
                            });
                        });
                    theme::hint(ui, "Patchs (jeux sur cartouche, DS, GBA…) : appliqués à une copie de la ROM à chaque lancement, ta ROM d'origine n'est jamais modifiée. Le jeu modifié a ses propres sauvegardes, et le patch doit correspondre à la bonne version de la ROM. Dossiers de mod (Switch : Ryujinx, Yuzu et forks ; 3DS : Azahar / Citra) : cocher copie le mod dans le dossier de l'émulateur, décocher le retire. Relance l'émulateur s'il tourne déjà.");
                    ui.spacing_mut().item_spacing.y = 0.0;
                    if d.mods.is_empty() {
                        muted(ui, "Aucun mod pour ce jeu.", 13.0);
                    }
                    for m in &d.mods {
                        let enabled = b(m, "enabled");
                        let id = s(m, "id");
                        ui.add_space(10.0);
                        ui.horizontal(|ui| {
                            let mut on = enabled;
                            let name = RichText::new(s(m, "name")).font(if enabled { semi(14.0) } else { reg(14.0) }).color(if enabled { TEXT } else { MUTED });
                            if ui.checkbox(&mut on, name).changed() {
                                let (p, id) = (path.clone(), id.clone());
                                act = Some(Box::new(move |a| {
                                    let Some(g) = a.lib.by_path(&p).map(|g| g.to_ref()) else { return };
                                    a.call(move |be| be.toggle_mod(g, &id, on), |app, r| app.mods_reply(r));
                                }));
                            }
                            let kind = s(m, "kind");
                            let tag = if kind == "folder" { "DOSSIER".to_string() } else { kind.to_uppercase() };
                            let emu = s(m, "emulator");
                            let r = kind_tag(ui, &tag, false);
                            if !emu.is_empty() {
                                r.on_hover_text(format!("Installé dans {emu}"));
                            }
                            if b(m, "missing") {
                                kind_tag(ui, "fichier perdu", true);
                            }
                            theme::right_to_left(ui, |ui| {
                                if theme::small(ui, "Retirer").on_hover_text("Retirer ce mod").clicked() {
                                    let (p, id) = (path.clone(), id.clone());
                                    act = Some(Box::new(move |a| {
                                        let Some(g) = a.lib.by_path(&p).map(|g| g.to_ref()) else { return };
                                        a.call(move |be| be.remove_mod(g, &id), |app, r| app.mods_reply(r));
                                    }));
                                }
                            });
                        });
                        ui.add_space(10.0);
                        let r = ui.available_rect_before_wrap();
                        ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, alpha(LINE, 0.6)));
                    }
                });
            });
        });
        if close || resp.backdrop_response.clicked() {
            self.mods = None;
        }
        if let Some(a) = act {
            self.later.push(a);
        }
    }

    // ---------- Raccourcis ----------

    fn help_ui(&mut self, ctx: &egui::Context) {
        if !self.help_open {
            return;
        }
        let mut close = false;
        let resp = egui::Modal::new(Id::unique("help-modal")).frame(modal_frame()).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
            let w = (ctx.content_rect().width() * 0.94).min(620.0) - 44.0;
            ui.set_width(w);
            modal_title(ui, "Raccourcis");
            let two = w > 560.0;
            let col_w = if two { (w - 28.0) / 2.0 } else { w };
            let group = |ui: &mut Ui, (title, rows): &(&str, &[Shortcut])| {
                ui.vertical(|ui| {
                    ui.set_width(col_w);
                    ui.label(RichText::new(title.to_uppercase()).font(semi(12.0)).color(HEAD));
                    ui.add_space(4.0);
                    for (i, (keys, label)) in rows.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(*label).font(reg(13.0)).color(TEXT));
                            theme::right_to_left(ui, |ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                for k in keys.iter().rev() {
                                    theme::kbd(ui, k);
                                }
                            });
                        });
                        if i + 1 < rows.len() {
                            let r = ui.available_rect_before_wrap();
                            ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, LINE));
                        }
                    }
                });
            };
            egui::ScrollArea::vertical().max_height(ctx.content_rect().height() * 0.86 - 140.0).show(ui, |ui| {
                if two {
                    for pair in HELP.chunks(2) {
                        ui.horizontal_top(|ui| {
                            ui.spacing_mut().item_spacing.x = 28.0;
                            for g in pair {
                                group(ui, g);
                            }
                        });
                        ui.add_space(18.0);
                    }
                } else {
                    for g in &HELP {
                        group(ui, g);
                        ui.add_space(18.0);
                    }
                }
            });
            theme::right_to_left(ui, |ui| {
                if theme::button(ui, "Fermer").clicked() {
                    close = true;
                }
            });
        });
        if close || resp.backdrop_response.clicked() {
            self.help_open = false;
        }
    }

    // ---------- Confirmation ----------

    fn confirm_ui(&mut self, ctx: &egui::Context) {
        let Some(d) = &self.confirm else { return };
        let mut answer: Option<bool> = None;
        egui::Modal::new(Id::unique("confirm-modal")).frame(modal_frame()).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
            ui.set_width(416.0);
            modal_title(ui, &d.title);
            ui.add(egui::Label::new(RichText::new(&d.text).font(reg(14.0)).color(TEXT)).wrap().selectable(true));
            ui.add_space(16.0);
            theme::right_to_left(ui, |ui| {
                if theme::primary(ui, &d.ok).clicked() {
                    answer = Some(true);
                }
                if theme::button(ui, &d.cancel).clicked() {
                    answer = Some(false);
                }
            });
        });
        if let Some(yes) = answer {
            let d = self.confirm.take().unwrap();
            self.confirm_done(d.target, yes);
        }
    }

    /// Réponse à une confirmation (Échap = « Annuler »).
    pub fn confirm_done(&mut self, target: ConfirmFor, yes: bool) {
        match target {
            ConfirmFor::DeleteCollection(name) => {
                if yes {
                    self.call_meta(move |be| be.delete_collection(&name), |app, _| app.set_filter(Filter::All));
                }
            }
            ConfirmFor::RemoveEmuGroup { ids, installed_id, label, dir } => {
                if !yes {
                    return;
                }
                match dir {
                    Some(dir) => {
                        let mut c = ConfirmDlg::new(
                            "Supprimer aussi ses fichiers ?",
                            &format!("« {label} » a été installé par le launcher dans :\n{dir}\n\nSupprimer aussi ses fichiers (programme, réglages et sauvegardes de l'émulateur) ?"),
                            ConfirmFor::DeleteEmuFiles { ids, installed_id, label },
                        );
                        c.ok = "Tout supprimer".into();
                        c.cancel = "Garder les fichiers sur le disque".into();
                        self.confirm = Some(c);
                    }
                    None => self.remove_emulator_group(ids, installed_id, label, false),
                }
            }
            ConfirmFor::DeleteEmuFiles { ids, installed_id, label } => self.remove_emulator_group(ids, installed_id, label, yes),
        }
    }
}

fn kind_tag(ui: &mut Ui, text: &str, bad: bool) -> egui::Response {
    let color = if bad { DANGER } else { MUTED };
    egui::Frame::new()
        .stroke(Stroke::new(1.0, if bad { alpha(DANGER, 0.5) } else { LINE }))
        .corner_radius(4)
        .inner_margin(Margin::symmetric(5, 0))
        .show(ui, |ui| {
            ui.label(RichText::new(text).font(semi(11.0)).color(color));
        })
        .response
}
