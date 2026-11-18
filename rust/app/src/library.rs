//! Bibliothèque : barre d'outils (recherche, statut, tri, hasard, rescan), rangée « Continuer à jouer »
//! et grille de jaquettes (dessinée seulement pour les lignes visibles).

use crate::app::{App, Filter, Sort, View};
use crate::covers::{Covers, Variant};
use crate::dialogs::{ConfirmDlg, ConfirmFor, CtxMenu, RenameDlg, RenameFor};
use crate::model::*;
use crate::theme::{self, *};
use eframe::egui::{self, epaint, pos2, vec2, Align2, Color32, Margin, Rect, RichText, Sense, Stroke, Ui};

pub const CARD_MIN: f32 = 160.0;
pub const GAP: f32 = 18.0;
const PAD_X: f32 = 24.0;

/// Partie de l'image à afficher pour la recadrer comme `object-fit: cover`.
pub fn cover_uv(tex: egui::Vec2, target: egui::Vec2) -> Rect {
    let (tw, th) = (tex.x.max(1.0), tex.y.max(1.0));
    let ta = tw / th;
    let ra = target.x.max(1.0) / target.y.max(1.0);
    if ta > ra {
        let w = ra / ta;
        Rect::from_min_max(pos2((1.0 - w) / 2.0, 0.0), pos2((1.0 + w) / 2.0, 1.0))
    } else {
        let h = ta / ra;
        Rect::from_min_max(pos2(0.0, (1.0 - h) / 2.0), pos2(1.0, (1.0 + h) / 2.0))
    }
}

/// Image recadrée dans un rectangle arrondi ; renvoie false si l'image n'est pas (encore) prête.
pub fn paint_cover(ui: &Ui, covers: &mut Covers, src: Option<&str>, variant: Variant, rect: Rect, radius: u8, tint: Color32) -> bool {
    let Some(src) = src else { return false };
    let Some(tex) = covers.get(src, variant) else { return false };
    let uv = cover_uv(tex.size_vec2(), rect.size());
    let shape = epaint::RectShape::filled(rect, radius, tint).with_texture(tex.id(), uv);
    ui.painter().add(shape);
    true
}

/// Jaquette, ou à défaut le dégradé de la console avec son nom et celui du jeu (« .placeholder »).
pub fn paint_poster(ui: &Ui, covers: &mut Covers, g: &Game, variant: Variant, rect: Rect, radius: u8, name_size: f32) {
    if paint_cover(ui, covers, g.cover.as_deref(), variant, rect, radius, Color32::WHITE) {
        return;
    }
    let tex = covers.gradient(ui.ctx(), system_color(&g.system), DARK_END);
    theme::paint_gradient(ui, rect, &tex, radius);
    let pad = (rect.width() * 0.075).clamp(4.0, 12.0);
    let inner = rect.shrink(pad);
    let sys = system_name(&g.system).to_uppercase();
    let small = (name_size * 0.7).max(8.0);
    paint_text_clipped(ui, inner.left_top(), &sys, bold(small), alpha(Color32::WHITE, 0.85), inner.width());
    let job = {
        let mut j = egui::text::LayoutJob::simple(g.name.clone(), bold(name_size), Color32::WHITE, inner.width());
        j.wrap.max_rows = ((inner.height() - small * 2.0) / (name_size * 1.25)).max(1.0) as usize;
        j
    };
    let galley = ui.painter().layout_job(job);
    let pos = pos2(inner.left(), inner.bottom() - galley.size().y);
    ui.painter().galley(pos, galley, Color32::WHITE);
}

pub struct CardResp {
    pub open: bool,
    pub menu: Option<egui::Pos2>,
    pub play: bool,
    pub hovered: bool,
}

/// Une carte de la grille (« .card »).
#[allow(clippy::too_many_arguments)]
fn card(ui: &Ui, covers: &mut Covers, cfg: &Config, g: &Game, rect: Rect, cover_h: f32, selected: bool, pulse: f32) -> CardResp {
    let id = ui.scope_id().with(("card", &g.path));
    let resp = ui.interact(rect, id, Sense::click());
    let hovered = resp.hovered();
    let lift = ui.ctx().animate_bool_with_time(id.with("lift"), hovered || selected, 0.12);
    let mut cover = Rect::from_min_size(rect.min, vec2(rect.width(), cover_h)).translate(vec2(0.0, -3.0 * lift));
    if pulse > 0.0 {
        let k = 1.0 + 0.04 * (pulse * std::f32::consts::PI * 2.0).sin().abs();
        cover = Rect::from_center_size(cover.center(), cover.size() * k);
    }
    if lift > 0.0 {
        let sh = egui::Shadow { offset: [0, 10], blur: 24, spread: 0, color: Color32::from_black_alpha((115.0 * lift) as u8) };
        ui.painter().add(sh.as_shape(cover, RADIUS));
    }
    ui.painter().rect_filled(cover, RADIUS, BG3);
    paint_poster(ui, covers, g, Variant::Thumb, cover, RADIUS, 16.0);
    if lift > 0.0 {
        theme::outline(ui, cover, RADIUS, alpha(ACCENT, lift), 2.0);
    }
    // Pastilles : favori, statut, note
    let p = ui.painter();
    if is_fav(cfg, g) {
        p.text(cover.right_top() + vec2(-8.0, 6.0), Align2::RIGHT_TOP, "⭐", reg(16.0), Color32::WHITE);
    }
    let gs = game_state(cfg, g);
    if let Some((ico, _)) = status_info(&gs.status) {
        let r = Rect::from_min_size(cover.left_top() + vec2(6.0, 6.0), vec2(26.0, 22.0));
        p.rect_filled(r, 6, Color32::from_rgba_unmultiplied(16, 18, 24, 200));
        p.text(r.center(), Align2::CENTER_CENTER, ico, reg(14.0), Color32::WHITE);
    }
    if gs.rating > 0.0 {
        let t = format!("★ {}", gs.rating);
        let galley = p.layout_no_wrap(t, reg(11.0), GOLD);
        let r = Rect::from_min_size(pos2(cover.left() + 6.0, cover.bottom() - 6.0 - 18.0), vec2(galley.size().x + 12.0, 18.0));
        p.rect_filled(r, 6, Color32::from_rgba_unmultiplied(16, 18, 24, 200));
        p.galley(pos2(r.left() + 6.0, r.center().y - galley.size().y / 2.0), galley, GOLD);
    }
    // Bouton ▶ (au survol / sélection)
    let mut play = false;
    if lift > 0.01 {
        let c = pos2(cover.right() - 30.0, cover.bottom() - 30.0);
        let pr = Rect::from_center_size(c, vec2(40.0, 40.0));
        let presp = ui.interact(pr, id.with("play"), Sense::click());
        let scale = 0.8 + 0.2 * lift;
        let sh = egui::Shadow { offset: [0, 4], blur: 14, spread: 0, color: Color32::from_black_alpha((100.0 * lift) as u8) };
        ui.painter().add(sh.as_shape(Rect::from_center_size(c, vec2(40.0, 40.0) * scale), 20));
        ui.painter().circle_filled(c, 20.0 * scale, alpha(if presp.hovered() { ACCENT2 } else { ACCENT }, lift));
        ui.painter().text(c + vec2(1.0, 0.0), Align2::CENTER_CENTER, "▶", reg(16.0 * scale), alpha(Color32::WHITE, lift));
        play = presp.clicked();
        if presp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }
    // Titre et console
    let ty = rect.top() + cover_h + 8.0;
    paint_text_clipped(ui, pos2(rect.left(), ty), &g.name, semi(13.0), TEXT, rect.width());
    let my = ty + 20.0;
    let sw = Rect::from_min_size(pos2(rect.left(), my + 5.0), vec2(7.0, 7.0));
    ui.painter().rect_filled(sw, 2, system_color(&g.system));
    paint_text_clipped(ui, pos2(rect.left() + 13.0, my), &system_name(&g.system), reg(12.0), MUTED, rect.width() - 13.0);

    let menu = if resp.secondary_clicked() { resp.interact_pointer_pos() } else { None };
    let open = resp.clicked() && !play;
    let resp = resp.on_hover_text_at_pointer(&g.file);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    CardResp { open, menu, play, hovered }
}

impl App {
    fn lib_title(&self) -> String {
        match &self.filter {
            Filter::All => "Tous les jeux".into(),
            Filter::Recent => "Récents".into(),
            Filter::Favorites => "Favoris".into(),
            Filter::Collection(c) => format!("📚 {c}"),
            Filter::System(s) => lr_base::systems::by_id(s).map(|x| x.name.to_string()).unwrap_or_else(|| "Jeux".into()),
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let frame = egui::Frame::new().fill(Color32::from_rgba_unmultiplied(16, 18, 24, 235)).inner_margin(Margin::symmetric(24, 14));
        egui::Panel::top("lib-toolbar").frame(frame).show_separator_line(false).show(ui, |ui| {
            let full = ui.max_rect();
            ui.painter().line_segment(
                [pos2(full.left() - 24.0, full.bottom() + 14.0), pos2(full.right() + 24.0, full.bottom() + 14.0)],
                Stroke::new(1.0, LINE),
            );
            ui.horizontal(|ui| {
                let title = self.lib_title();
                let is_col = matches!(self.filter, Filter::Collection(_));
                // La barre se range à droite ; le titre prend la place qui reste
                let right = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::button(ui, "⟳ Rescanner").on_hover_text("Rescanner les dossiers de ROMs").clicked() {
                        self.later.push(Box::new(|a| a.rescan(false)));
                    }
                    if theme::button(ui, "🎲 Au hasard").on_hover_text("Choisir un jeu au hasard dans cette liste ( R )").clicked() {
                        self.later.push(Box::new(|a| a.random_game()));
                    }
                    let sorts = [(Sort::Name, "Nom"), (Sort::Recent, "Joués récemment"), (Sort::Plays, "Les plus joués")];
                    let cur = sorts.iter().find(|(s, _)| *s == self.sort).map(|(_, l)| *l).unwrap_or("Nom");
                    let mut sort = self.sort;
                    egui::ComboBox::from_id_salt("sort").selected_text(cur).width(150.0).show_ui(ui, |ui| {
                        for (s, l) in sorts {
                            ui.selectable_value(&mut sort, s, l);
                        }
                    });
                    if sort != self.sort {
                        self.sort = sort;
                        self.later.push(Box::new(|a| a.compute_visible()));
                    }
                    let statuses = [
                        ("", "Tous les statuts"),
                        ("todo", "📌 À jouer"),
                        ("playing", "▶ En cours"),
                        ("done", "✅ Terminés"),
                        ("dropped", "🚫 Abandonnés"),
                        ("none", "Sans statut"),
                        ("unplayed", "🆕 Jamais lancés"),
                    ];
                    let cur = statuses.iter().find(|(s, _)| *s == self.status_filter).map(|(_, l)| *l).unwrap_or("Tous les statuts");
                    let mut st = self.status_filter.clone();
                    egui::ComboBox::from_id_salt("status-filter").selected_text(cur).width(150.0).show_ui(ui, |ui| {
                        for (s, l) in statuses {
                            ui.selectable_value(&mut st, s.to_string(), l);
                        }
                    })
                    .response
                    .on_hover_text("Filtrer par statut");
                    if st != self.status_filter {
                        self.status_filter = st;
                        self.selected = 0;
                        self.later.push(Box::new(|a| a.compute_visible()));
                    }
                    if is_col {
                        if theme::btn(ui, "🗑", Kind::Danger, true, true).on_hover_text("Supprimer la collection").clicked() {
                            if let Filter::Collection(n) = &self.filter {
                                let n = n.clone();
                                self.confirm = Some(ConfirmDlg::new(
                                    "Supprimer la collection",
                                    &format!("Supprimer la collection « {n} » ? Les jeux ne sont pas supprimés."),
                                    ConfirmFor::DeleteCollection(n),
                                ));
                            }
                        }
                        if theme::small(ui, "✏").on_hover_text("Renommer la collection").clicked() {
                            if let Filter::Collection(n) = &self.filter {
                                self.rename = Some(RenameDlg::new("Renommer la collection", n, RenameFor::RenameCollection(n.clone())));
                            }
                        }
                    }
                    let search_w = 280.0f32.min((ui.available_width() - 120.0).max(140.0));
                    let edit = egui::TextEdit::singleline(&mut self.search)
                        .id(egui::Id::unique("lib-search"))
                        .hint_text(RichText::new("Rechercher un jeu…  ( / )").color(MUTED))
                        .desired_width(search_w)
                        .margin(Margin::symmetric(10, 7));
                    let r = ui.add(edit);
                    if self.focus_search {
                        self.focus_search = false;
                        r.request_focus();
                    }
                    if r.changed() {
                        self.selected = 0;
                        self.later.push(Box::new(|a| a.compute_visible()));
                    }
                    ui.min_rect()
                });
                let title_w = (right.inner.left() - ui.min_rect().left() - 10.0).max(40.0);
                ui.scope_builder(egui::UiBuilder::new().max_rect(Rect::from_min_size(full.left_top(), vec2(title_w, full.height()))), |ui| {
                    ui.add_sized(
                        vec2(title_w, 34.0),
                        egui::Label::new(RichText::new(title).font(bold(20.0)).color(TEXT)).truncate().halign(egui::Align::Min),
                    );
                });
            });
        });
    }

    pub fn library_view(&mut self, ui: &mut Ui) {
        self.toolbar(ui);
        let mut area = egui::ScrollArea::vertical().id_salt("grid").auto_shrink([false, false]);
        if let Some(off) = self.restore_grid_scroll.take() {
            area = area.vertical_scroll_offset(off);
        }
        let out = area.show(ui, |ui| {
            // Ligne d'information sous la barre
            let mut parts = self.scan_parts.clone();
            if let Some(p) = &self.identify_progress {
                let (done, total) = (f(p, "done").unwrap_or(0.0), f(p, "total").unwrap_or(0.0));
                if total > 0.0 {
                    parts.push(format!("identification des jeux… {}/{}", done.min(total), total));
                }
            }
            ui.add_space(8.0);
            if !self.cfg.rom_folders.is_empty() && !parts.is_empty() {
                ui.horizontal(|ui| {
                    ui.add_space(PAD_X);
                    ui.label(RichText::new(parts.join(" · ")).font(reg(12.0)).color(MUTED));
                });
            }
            self.continue_row(ui);
            self.grid(ui);
        });
        self.grid_scroll = out.state.clamped_offset().y;
    }

    /// Rangée « Continuer à jouer » : les derniers jeux lancés, en haut de « Tous les jeux ».
    fn continue_row(&mut self, ui: &mut Ui) {
        if self.filter != Filter::All || !self.search.trim().is_empty() || !self.status_filter.is_empty() {
            return;
        }
        let cfg = &self.cfg;
        let mut recent: Vec<&Game> = self.lib.games.iter().filter(|g| stats(cfg, g).last > 0.0).collect();
        if recent.is_empty() {
            return;
        }
        recent.sort_by(|a, b| stats(cfg, b).last.total_cmp(&stats(cfg, a).last));
        recent.truncate(8);
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add_space(PAD_X);
            ui.label(RichText::new("CONTINUER À JOUER").font(semi(13.0)).color(MUTED));
        });
        ui.add_space(4.0);
        let mut actions: Vec<(String, u8, Option<egui::Pos2>)> = vec![];
        egui::ScrollArea::horizontal().id_salt("continue").auto_shrink([false, true]).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.add_space(PAD_X);
                for g in &recent {
                    let st = stats(cfg, g);
                    let (rect, resp) = ui.allocate_exact_size(vec2(280.0, 88.0), Sense::click());
                    let hovered = resp.hovered();
                    ui.painter().rect(rect, RADIUS, BG2, Stroke::new(1.0, if hovered { ACCENT } else { LINE }), egui::StrokeKind::Inside);
                    let thumb = Rect::from_min_size(rect.left_top() + vec2(8.0, 8.0), vec2(54.0, 72.0));
                    paint_poster(ui, &mut self.covers, g, Variant::Thumb, thumb, 6, 8.0);
                    let tx = thumb.right() + 12.0;
                    let tw = rect.right() - 50.0 - tx;
                    paint_text_clipped(ui, pos2(tx, rect.top() + 16.0), &g.name, semi(14.0), TEXT, tw);
                    let sub = format!("{} · {}", system_name(&g.system), fmt_day(st.last));
                    paint_text_clipped(ui, pos2(tx, rect.top() + 38.0), &sub, reg(12.0), MUTED, tw);
                    if st.time > 0.0 {
                        paint_text_clipped(ui, pos2(tx, rect.top() + 56.0), &fmt_duration(st.time), reg(12.0), MUTED, tw);
                    }
                    let go = Rect::from_center_size(pos2(rect.right() - 25.0, rect.center().y), vec2(34.0, 34.0));
                    let gresp = ui.interact(go, ui.scope_id().with(("go", &g.path)), Sense::click());
                    ui.painter().circle_filled(go.center(), 17.0, if gresp.hovered() { ACCENT2 } else { ACCENT });
                    ui.painter().text(go.center() + vec2(1.0, 0.0), Align2::CENTER_CENTER, "▶", reg(13.0), Color32::WHITE);
                    let gresp = gresp.on_hover_text("Jouer");
                    if gresp.clicked() {
                        actions.push((g.path.clone(), 2, None));
                    } else if resp.clicked() {
                        actions.push((g.path.clone(), 1, None));
                    } else if resp.secondary_clicked() {
                        actions.push((g.path.clone(), 3, resp.interact_pointer_pos()));
                    }
                    if hovered {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let _ = resp.on_hover_text_at_pointer(&g.file);
                }
                ui.add_space(PAD_X);
            });
        });
        for (p, what, pos) in actions {
            match what {
                1 => self.later.push(Box::new(move |a| a.open_game(&p))),
                2 => self.later.push(Box::new(move |a| a.launch_game(&p, None, false, None))),
                _ => {
                    if let Some(pos) = pos {
                        self.ctx_menu = Some(CtxMenu::new(p, pos));
                    }
                }
            }
        }
    }

    fn grid(&mut self, ui: &mut Ui) {
        let width = ui.available_width() - 2.0 * PAD_X;
        if self.visible.is_empty() {
            let show_empty = self.search.is_empty() && self.status_filter.is_empty() && !matches!(self.filter, Filter::Collection(_));
            if show_empty && self.ready {
                ui.add_space(80.0);
                ui.vertical_centered(|ui| {
                    ui.set_max_width(420.0);
                    ui.label(RichText::new("Aucun jeu trouvé").font(bold(22.0)).color(TEXT));
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new("Ajoute tes dossiers de ROMs et tes émulateurs dans les réglages, puis lance un scan.").color(MUTED),
                    );
                    ui.add_space(10.0);
                    if theme::primary(ui, "Ouvrir les réglages").clicked() {
                        self.later.push(Box::new(|a| a.open_settings()));
                    }
                });
            }
            return;
        }
        let cols = (((width + GAP) / (CARD_MIN + GAP)).floor() as usize).max(1);
        self.grid_cols = cols;
        let cw = (width - GAP * (cols as f32 - 1.0)) / cols as f32;
        let cover_h = cw * 4.0 / 3.0;
        let ch = cover_h + 46.0;
        let rows = self.visible.len().div_ceil(cols);
        ui.add_space(18.0);
        let total_h = rows as f32 * ch + (rows.saturating_sub(1)) as f32 * GAP + 40.0;
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), total_h), Sense::hover());
        let origin = area.left_top() + vec2(PAD_X, 0.0);
        let rect_of = |i: usize| {
            let (r, c) = (i / cols, i % cols);
            Rect::from_min_size(origin + vec2(c as f32 * (cw + GAP), r as f32 * (ch + GAP)), vec2(cw, ch))
        };
        if self.scroll_to_selected {
            self.scroll_to_selected = false;
            ui.scroll_to_rect(rect_of(self.selected).expand(8.0), None);
        }
        let clip = ui.clip_rect();
        let first_row = (((clip.top() - origin.y) / (ch + GAP)).floor().max(0.0)) as usize;
        let last_row = ((((clip.bottom() - origin.y) / (ch + GAP)).ceil()).max(0.0) as usize).min(rows);
        let now = ui.input(|i| i.time);
        let mut actions: Vec<(usize, CardResp)> = vec![];
        for row in first_row..last_row {
            for c in 0..cols {
                let i = row * cols + c;
                let Some(&gi) = self.visible.get(i) else { break };
                let g = &self.lib.games[gi];
                let pulse = match &self.launch_pulse {
                    Some((p, t)) if p == &g.path && now - t < 1.6 => {
                        ui.ctx().request_repaint();
                        ((now - t) / 0.8) as f32
                    }
                    _ => 0.0,
                };
                let r = card(ui, &mut self.covers, &self.cfg, g, rect_of(i), cover_h, i == self.selected, pulse);
                if r.open || r.play || r.menu.is_some() || r.hovered {
                    actions.push((i, r));
                }
            }
        }
        for (i, r) in actions {
            let path = self.lib.games[self.visible[i]].path.clone();
            if r.play {
                self.selected = i;
                self.later.push(Box::new(move |a| a.launch_game(&path, None, false, None)));
            } else if r.open {
                self.selected = i;
                self.later.push(Box::new(move |a| a.open_game(&path)));
            } else if let Some(pos) = r.menu {
                self.selected = i;
                self.ctx_menu = Some(CtxMenu::new(path, pos));
            }
        }
        if self.view != View::Library {
            self.restore_grid_scroll = None;
        }
    }
}
