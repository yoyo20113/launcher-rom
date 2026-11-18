//! Page d'un jeu (inspirée de la bibliothèque Steam) : bandeau avec l'affiche, barre « JOUER »,
//! ma fiche (statut, note, collections), versions, notes, activité, succès RetroAchievements,
//! informations, émulateur, contenu pour ce jeu (manuel, triches) et autres jeux de la console.

use crate::app::{App, Filter, ToastKind};
use crate::covers::Variant;
use crate::dialogs::{CheatsDlg, CtxMenu, IdentDlg};
use crate::library::{cover_uv, paint_poster};
use crate::model::*;
use crate::theme::{self, *};
use eframe::egui::{self, epaint, pos2, vec2, Align2, Color32, Margin, Rect, RichText, Sense, Stroke, Ui};
use serde_json::Value;

const RA_SORTS: [(&str, &str); 5] = [
    ("site", "Ordre du jeu"),
    ("most", "Les plus obtenus"),
    ("least", "Les moins obtenus"),
    ("low", "Le moins de points"),
    ("high", "Le plus de points"),
];

/// Pastille d'identification : (icône, libellé, explication).
fn ident_info(g: &Game) -> Option<(&'static str, &'static str, &'static str, String)> {
    let kind = g.ident_kind()?;
    let title = g.ident.as_ref().and_then(|i| i.title.clone());
    let (ico, label, help) = if kind == "manual" && title.is_none() {
        ("✎", "Nom du fichier gardé", "Tu as indiqué que ce fichier n’est dans aucune liste officielle.")
    } else {
        match kind.as_str() {
            "crc" => ("✓", "Reconnu par son empreinte", "Le contenu du fichier correspond exactement à ce jeu dans les listes officielles (No-Intro / Redump)."),
            "serial" => ("✓", "Reconnu par son code de jeu", "Le code lu dans l'en-tête de la ROM correspond à ce jeu dans les listes officielles."),
            "id" => ("✓", "Reconnu par son identifiant", "L'identifiant du jeu (id de titre, nom court d'arcade) correspond à ce jeu."),
            "name" => ("✓", "Nom officiel", "Le nom du fichier correspond exactement à un titre officiel."),
            "manual" => ("✓", "Choisi par toi", "Tu as choisi ce jeu à la main."),
            "guess" => ("≈", "À vérifier", "Seul le nom du fichier ressemble à un titre officiel : vérifie que c’est le bon jeu."),
            _ => ("?", "Non reconnu", "Ce fichier ne correspond à aucun jeu des listes officielles (hack, traduction, homebrew…)."),
        }
    };
    Some((ico, label, help, kind))
}

impl App {
    /// Charge ce que la page affiche (taille, succès, manuel, triches) ; les réponses sont gardées.
    pub fn load_game_page(&mut self, path: String) {
        let Some(g) = self.lib.by_path(&path).cloned() else { return };
        let p = path.clone();
        self.call(
            move |be| be.game_info(&p),
            move |app, r| {
                if let Ok(v) = r {
                    app.game_info.insert(path, v);
                }
            },
        );
        // Succès : avec le nom d'origine du jeu
        let ra = GameRef { path: g.path.clone(), file: g.file.clone(), name: g.orig_name.clone(), system: g.system.clone() };
        let key = g.path.clone();
        self.ra_cache.entry(key.clone()).or_insert(None);
        self.call(
            move |be| be.ra_game(ra),
            move |app, r| {
                let v = r.unwrap_or_else(|e| serde_json::json!({ "status": "error", "error": e.to_string() }));
                app.ra_cache.insert(key, Some(v));
            },
        );
        self.load_content("manual", &g);
        self.load_content("cheats", &g);
        let notes = game_state(&self.cfg, &g).notes;
        if self.notes.as_ref().map(|n| n.path != g.path).unwrap_or(true) {
            self.flush_notes();
            self.notes = Some(crate::app::NotesEdit { path: g.path.clone(), text: notes, dirty_at: None });
        }
    }

    /// Manuel / triches : réponse gardée pendant la session (une erreur est réessayée à la prochaine ouverture).
    pub fn load_content(&mut self, kind: &'static str, g: &Game) {
        let key = format!("{kind}|{}", g.path);
        if self.content.contains_key(&key) {
            return;
        }
        self.content.insert(key.clone(), None);
        let gref = g.to_ref();
        self.call(
            move |be| if kind == "manual" { be.game_manual(gref) } else { be.game_cheats(gref) },
            move |app, r| {
                let v = r.unwrap_or_else(|e| serde_json::json!({ "status": "error", "error": e.to_string() }));
                if s(&v, "status") == "error" {
                    app.content.remove(&key);
                    app.content.insert(format!("{key}#err"), Some(v));
                } else {
                    app.content.insert(key, Some(v));
                }
            },
        );
    }

    fn content_of(&self, kind: &str, path: &str) -> Option<Value> {
        let key = format!("{kind}|{path}");
        match self.content.get(&key) {
            Some(v) => v.clone(),
            None => self.content.get(&format!("{key}#err")).cloned().flatten(),
        }
    }

    pub fn tick_notes(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        if let Some(n) = &self.notes {
            if let Some(t) = n.dirty_at {
                if now - t > 0.6 {
                    self.flush_notes();
                } else {
                    ctx.request_repaint_after(std::time::Duration::from_millis(150));
                }
            }
        }
    }

    /// Notes libres : enregistrées pendant la frappe (600 ms après la dernière touche) et en quittant le champ.
    pub fn flush_notes(&mut self) {
        let Some(n) = &mut self.notes else { return };
        if n.dirty_at.take().is_none() {
            return;
        }
        let (p, t) = (n.path.clone(), n.text.clone());
        self.call(
            move |be| be.set_game_notes(&p, &t),
            |app, r| match r {
                Ok(v) if !b(&v, "ok") => app.toast(s(&v, "error"), ToastKind::Error),
                Err(e) => app.toast(e.to_string(), ToastKind::Error),
                _ => {}
            },
        );
    }

    pub fn flush_notes_sync(&mut self) {
        if let Some(n) = &mut self.notes {
            if n.dirty_at.take().is_some() {
                let _ = self.be.set_game_notes(&n.path, &n.text);
            }
        }
    }

    pub fn game_view(&mut self, ui: &mut Ui) {
        let Some(g) = self.game().cloned() else {
            self.later.push(Box::new(|a| a.close_game()));
            return;
        };
        let mut area = egui::ScrollArea::vertical().id_salt("game-page").auto_shrink([false, false]);
        if self.game_scroll_top {
            self.game_scroll_top = false;
            area = area.vertical_scroll_offset(0.0);
        }
        let scrolled = area
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                self.hero(ui, &g);
                self.play_bar(ui, &g);
                self.body(ui, &g);
            })
            .state
            .clamped_offset()
            .y;
        let _ = scrolled;
    }

    fn hero(&mut self, ui: &mut Ui, g: &Game) {
        let vh = ui.ctx().content_rect().height();
        let h = (vh * 0.42).clamp(260.0, 440.0);
        let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
        let painter = ui.painter_at(rect);
        let sys_color = system_color(&g.system);
        // Fond : la jaquette floutée et assombrie, sinon le dégradé de la console
        let mut drew = false;
        if let Some(src) = g.cover.as_deref() {
            if let Some(tex) = self.covers.get(src, Variant::Blur) {
                let bg = rect.expand(40.0);
                let mut uv = cover_uv(tex.size_vec2(), bg.size());
                // background-position: center 30%
                let hh = uv.height();
                uv.min.y = (1.0 - hh) * 0.3;
                uv.max.y = uv.min.y + hh;
                painter.add(epaint::RectShape::filled(bg, 0, Color32::from_gray(158)).with_texture(tex.id(), uv));
                drew = true;
            }
        }
        if !drew {
            painter.rect_filled(rect, 0, BG3);
            let tex = self.covers.gradient(ui.ctx(), sys_color, DARK_END);
            painter.add(epaint::RectShape::filled(rect, 0, Color32::WHITE).with_texture(tex.id(), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.3, 1.3))));
        }
        theme::vertical_gradient(
            ui,
            rect,
            &[(0.0, alpha(BG, 0.15)), (0.35, alpha(BG, 0.0)), (0.82, alpha(BG, 0.75)), (1.0, BG)],
        );
        if resp.secondary_clicked() {
            if let Some(pos) = resp.interact_pointer_pos() {
                self.ctx_menu = Some(CtxMenu::new(g.path.clone(), pos));
            }
        }
        // Retour
        let back = Rect::from_min_size(rect.left_top() + vec2(18.0, 14.0), vec2(130.0, 30.0));
        let bresp = ui.interact(back, ui.scope_id().with("gp-back"), Sense::click());
        ui.painter().rect_filled(back, 6, Color32::from_black_alpha(if bresp.hovered() { 180 } else { 115 }));
        ui.painter().text(back.center(), Align2::CENTER_CENTER, "← Bibliothèque", reg(13.0), TEXT);
        if bresp.on_hover_text("Retour (Échap)").on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.later.push(Box::new(|a| a.close_game()));
        }
        // Console
        let tag = system_name(&g.system).to_uppercase();
        let galley = ui.painter().layout_no_wrap(tag, bold(11.0), Color32::from_rgb(0xdf, 0xe3, 0xee));
        let tr = Rect::from_min_size(pos2(rect.right() - 18.0 - galley.size().x - 30.0, rect.top() + 16.0), vec2(galley.size().x + 30.0, 22.0));
        ui.painter().rect_filled(tr, 3, Color32::from_black_alpha(128));
        ui.painter().rect_filled(Rect::from_center_size(pos2(tr.left() + 12.0, tr.center().y), vec2(8.0, 8.0)), 2, sys_color);
        ui.painter().galley(pos2(tr.left() + 22.0, tr.center().y - galley.size().y / 2.0), galley, Color32::WHITE);
        // Affiche + titre
        let inner = Rect::from_min_max(rect.left_top() + vec2(32.0, 58.0), rect.right_bottom() - vec2(32.0, 26.0));
        let ph = inner.height().min(260.0);
        let poster = Rect::from_min_size(pos2(inner.left(), inner.bottom() - ph), vec2(ph * 0.75, ph));
        let sh = egui::Shadow { offset: [0, 18], blur: 40, spread: 0, color: Color32::from_black_alpha(166) };
        ui.painter().add(sh.as_shape(poster, 8));
        ui.painter().rect_filled(poster, 8, BG3);
        paint_poster(ui, &mut self.covers, g, Variant::Large, poster, 8, 16.0);
        ui.painter().rect_stroke(poster, 8, Stroke::new(1.0, alpha(Color32::WHITE, 0.08)), egui::StrokeKind::Outside);

        let tx = poster.right() + 26.0;
        let tw = (inner.right() - tx).max(80.0);
        let vw = ui.ctx().content_rect().width();
        let size = (vw * 0.046).clamp(30.0, 58.0);
        let mut job = egui::text::LayoutJob::simple(g.name.clone(), bold(size), TEXT, tw);
        job.wrap.max_rows = 3;
        let galley = ui.painter().layout_job(job);
        let badge_h = if g.ident.is_some() { 34.0 } else { 0.0 };
        let ty = inner.bottom() - badge_h - galley.size().y;
        for (o, a) in [(vec2(0.0, 3.0), 150u8), (vec2(0.0, 1.0), 200)] {
            ui.painter().galley_with_override_text_color(pos2(tx, ty) + o, galley.clone(), Color32::from_black_alpha(a));
        }
        ui.painter().galley(pos2(tx, ty), galley, TEXT);
        // Pastille d'identification (un clic ouvre la correction)
        if let Some((ico, label, help, kind)) = ident_info(g) {
            let sure = !matches!(kind.as_str(), "guess" | "none");
            let guess = if kind == "guess" {
                g.ident.as_ref().and_then(|i| i.title.as_deref()).map(|t| format!(" : {} ?", clean_title(t))).unwrap_or_default()
            } else {
                String::new()
            };
            let color = match kind.as_str() {
                "guess" => Color32::from_rgb(0xff, 0xd4, 0x79),
                "none" => MUTED,
                _ => Color32::from_rgb(0xdf, 0xe3, 0xee),
            };
            let ico_color = if sure { OK } else { color };
            let mut job = egui::text::LayoutJob::default();
            job.append(&format!("{ico} "), 0.0, egui::TextFormat::simple(bold(12.0), ico_color));
            job.append(label, 0.0, egui::TextFormat::simple(semi(12.0), color));
            if !guess.is_empty() {
                job.append(&guess, 0.0, egui::TextFormat::simple(reg(12.0), Color32::from_rgb(0xdf, 0xe3, 0xee)));
            }
            job.wrap = egui::text::TextWrapping::truncate_at_width(tw - 20.0);
            let galley = ui.painter().layout_job(job);
            let br = Rect::from_min_size(pos2(tx, inner.bottom() - 26.0), vec2(galley.size().x + 20.0, 26.0));
            let r = ui.interact(br, ui.scope_id().with("gp-ident"), Sense::click());
            ui.painter().rect_filled(br, 4, Color32::from_black_alpha(if r.hovered() { 190 } else { 128 }));
            ui.painter().galley(pos2(br.left() + 10.0, br.center().y - galley.size().y / 2.0), galley, color);
            let official = g.ident.as_ref().and_then(|i| i.title.clone()).map(|t| format!("\nTitre officiel : {t}")).unwrap_or_default();
            if r.on_hover_text(format!("{help}{official}\nClique pour corriger.")).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                let p = g.path.clone();
                self.later.push(Box::new(move |a| a.fix_identity(&p)));
            }
        }
    }

    fn play_bar(&mut self, ui: &mut Ui, g: &Game) {
        let st = stats(&self.cfg, g);
        let (_, emu_label, emu_sub, _) = self.emulator_for(g);
        egui::Frame::new().outer_margin(Margin::symmetric(32, 0)).show(ui, |ui| {
            let start = ui.cursor().min;
            let w = ui.available_width();
            // Fond dégradé de la barre (peint sous le contenu)
            let bg_idx = ui.painter().add(egui::Shape::Noop);
            let inner = egui::Frame::new().inner_margin(Margin::symmetric(18, 14)).show(ui, |ui| {
                ui.set_width(w - 36.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 30.0;
                    // JOUER
                    let (r, resp) = ui.allocate_exact_size(vec2(170.0, 46.0), Sense::click());
                    let busy = self.launching;
                    let bright = if resp.hovered() && !busy { 1.12 } else { 1.0 };
                    let sc = |c: Color32| {
                        let m = |x: u8| ((x as f32) * bright).min(255.0) as u8;
                        if busy {
                            Color32::from_gray(((c.r() as u32 + c.g() as u32 + c.b() as u32) / 3) as u8)
                        } else {
                            Color32::from_rgb(m(c.r()), m(c.g()), m(c.b()))
                        }
                    };
                    let sh = egui::Shadow { offset: [0, 2], blur: 10, spread: 0, color: alpha(PLAY, 0.35) };
                    ui.painter().add(sh.as_shape(r, 3));
                    theme::horizontal_gradient(ui, r, sc(PLAY2), sc(PLAY));
                    ui.painter().text(pos2(r.left() + 26.0, r.center().y), Align2::LEFT_CENTER, "▶", reg(15.0), Color32::WHITE);
                    ui.painter().text(pos2(r.left() + 48.0, r.center().y), Align2::LEFT_CENTER, "JOUER", semi(19.0), Color32::WHITE);
                    if resp.on_hover_cursor(if busy { egui::CursorIcon::Wait } else { egui::CursorIcon::PointingHand }).clicked() && !busy {
                        let p = g.path.clone();
                        self.later.push(Box::new(move |a| a.launch_game(&p, None, false, None)));
                    }
                    let time = if st.time > 0.0 {
                        fmt_duration(st.time)
                    } else if st.plays > 0.0 {
                        "non mesuré".into()
                    } else {
                        "—".into()
                    };
                    let time_tip =
                        if st.plays > 0.0 && st.time <= 0.0 { "Le temps de jeu est mesuré à partir des prochaines parties" } else { "" };
                    stat(ui, "🕒", "Dernière session", &fmt_day(st.last), "");
                    stat(ui, "⏱", "Temps de jeu", &time, time_tip);
                    stat(ui, "🎮", "Émulateur", &emu_label, &emu_sub);
                    theme::right_to_left(ui, |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let gray = Color32::from_rgb(0xc9, 0xcf, 0xdd);
                        let (f, hf) = (alpha(Color32::WHITE, 0.08), alpha(Color32::WHITE, 0.18));
                        let more = theme::round_button(ui, 34.0, "⋯", f, hf, gray, "Plus d’options");
                        if more.clicked() {
                            self.ctx_menu = Some(CtxMenu::new(g.path.clone(), more.rect.right_bottom() + vec2(-280.0, 6.0)));
                        }
                        if theme::round_button(ui, 34.0, "📂", f, hf, gray, "Afficher dans l'explorateur").clicked() {
                            let p = g.path.clone();
                            self.later.push(Box::new(move |a| a.call_quiet(move |be| be.reveal_game(&p))));
                        }
                        if theme::round_button(ui, 34.0, "⚙", f, hf, gray, "Modifier les paramètres dans l'émulateur").clicked() {
                            let p = g.path.clone();
                            self.later.push(Box::new(move |a| a.open_game_emulator(&p, None, false)));
                        }
                    });
                });
            });
            let r = Rect::from_min_size(start, vec2(w, inner.response.rect.height()));
            let mut mesh = egui::Mesh::default();
            let (c0, c1) = (Color32::from_rgba_unmultiplied(30, 34, 48, 242), Color32::from_rgba_unmultiplied(22, 25, 34, 230));
            mesh.colored_vertex(r.left_top(), c0);
            mesh.colored_vertex(r.right_top(), c1);
            mesh.colored_vertex(r.left_bottom(), c0);
            mesh.colored_vertex(r.right_bottom(), c1);
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(1, 3, 2);
            ui.painter().set(bg_idx, egui::Shape::mesh(mesh));
        });
    }

    fn body(&mut self, ui: &mut Ui, g: &Game) {
        let two = ui.ctx().content_rect().width() >= 1000.0;
        egui::Frame::new().inner_margin(Margin { left: 32, right: 32, top: 22, bottom: 48 }).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            if two {
                let w = ui.available_width();
                let aside_w = 340.0;
                let main_w = w - aside_w - 28.0;
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 28.0;
                    ui.vertical(|ui| {
                        ui.set_width(main_w);
                        self.main_col(ui, g);
                    });
                    ui.vertical(|ui| {
                        ui.set_width(aside_w);
                        self.aside_col(ui, g);
                    });
                });
            } else {
                self.main_col(ui, g);
                self.aside_col(ui, g);
            }
        });
    }

    fn section(ui: &mut Ui, first: &mut bool, title: &str) {
        if !*first {
            ui.add_space(18.0);
        }
        *first = false;
        theme::gp_h(ui, title);
    }

    fn main_col(&mut self, ui: &mut Ui, g: &Game) {
        let mut first = true;
        Self::section(ui, &mut first, "Ma fiche");
        self.mine_box(ui, g);
        if !g.versions.is_empty() {
            Self::section(ui, &mut first, &format!("Versions ({})", g.versions.len()));
            self.versions_box(ui, g);
        }
        Self::section(ui, &mut first, "Notes");
        self.notes_box(ui, g);
        Self::section(ui, &mut first, "Activité");
        self.activity_box(ui, g);
        Self::section(ui, &mut first, "🏆 Succès");
        self.ra_box(ui, g);
        Self::section(ui, &mut first, "Informations");
        self.info_box(ui, g);
    }

    fn aside_col(&mut self, ui: &mut Ui, g: &Game) {
        let mut first = true;
        Self::section(ui, &mut first, "Émulateur");
        let (emu, label, sub, list) = self.emulator_for(g);
        gp_box(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(&label).font(semi(14.0)).color(TEXT));
                theme::right_to_left(ui, |ui| {
                    if theme::small(ui, if list.is_empty() { "Ajouter" } else { "Réglages" }).clicked() {
                        let tab = emu.as_ref().or(list.first()).map(|e| e.id.clone()).unwrap_or_else(|| "general".into());
                        self.later.push(Box::new(move |a| {
                            a.settings.tab = tab;
                            a.open_settings();
                        }));
                    }
                });
            });
            ui.label(RichText::new(&sub).font(reg(12.0)).color(MUTED));
        });
        Self::section(ui, &mut first, "Contenu pour ce jeu");
        self.content_box(ui, g);
        let cfg = &self.cfg;
        let mut others: Vec<&Game> = self.lib.games.iter().filter(|x| x.system == g.system && x.path != g.path).collect();
        if !others.is_empty() {
            others.sort_by(|a, b| stats(cfg, b).last.total_cmp(&stats(cfg, a).last).then_with(|| fr_cmp(&a.name, &b.name)));
            let total = others.len() + 1;
            let others: Vec<Game> = others.into_iter().take(12).cloned().collect();
            Self::section(ui, &mut first, &format!("Autres jeux {}", system_name(&g.system)));
            gp_box(ui, |ui| {
                let w = ui.available_width();
                let cw = (w - 3.0 * 8.0) / 4.0;
                let chh = cw * 4.0 / 3.0;
                let rows = others.len().div_ceil(4);
                let (area, _) = ui.allocate_exact_size(vec2(w, rows as f32 * (chh + 8.0) - 8.0), Sense::hover());
                for (i, o) in others.iter().enumerate() {
                    let r = Rect::from_min_size(area.left_top() + vec2((i % 4) as f32 * (cw + 8.0), (i / 4) as f32 * (chh + 8.0)), vec2(cw, chh));
                    let resp = ui.interact(r, ui.scope_id().with(("other", &o.path)), Sense::click());
                    let r2 = if resp.hovered() { r.translate(vec2(0.0, -2.0)) } else { r };
                    ui.painter().rect_filled(r2, 4, BG3);
                    paint_poster(ui, &mut self.covers, o, Variant::Thumb, r2, 4, 10.0);
                    if resp.hovered() {
                        theme::outline(ui, r2, 4, ACCENT, 2.0);
                    }
                    if resp.on_hover_text(&o.name).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        let p = o.path.clone();
                        self.later.push(Box::new(move |a| a.open_game(&p)));
                    }
                }
                ui.add_space(10.0);
                theme::right_to_left(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    if theme::link(ui, "Tout voir", 12.0).clicked() {
                        let sys = g.system.clone();
                        self.later.push(Box::new(move |a| a.set_filter(Filter::System(sys))));
                    }
                    ui.label(RichText::new(format!("{total} jeux sur cette console · ")).font(reg(12.0)).color(MUTED));
                });
            });
        }
    }

    /// Statut, note et collections du jeu, modifiables depuis sa page.
    fn mine_box(&mut self, ui: &mut Ui, g: &Game) {
        let gs = game_state(&self.cfg, g);
        let names: Vec<String> = self.cfg.collections.iter().map(|(n, _)| n.clone()).collect();
        gp_box(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                lbl(ui, "Statut");
                for (k, ico, label) in STATUS {
                    let on = gs.status == k;
                    if theme::chip(ui, format!("{ico} {label}"), on, ACCENT).clicked() {
                        let (p, st) = (g.path.clone(), if on { String::new() } else { k.to_string() });
                        self.later.push(Box::new(move |a| a.call_meta(move |be| be.set_game_status(&p, &st), |_, _| {})));
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                lbl(ui, "Ma note");
                let cur = gs.rating.round() as u8;
                for n in 1..=5u8 {
                    let on = n <= cur;
                    let r = ui.add(egui::Label::new(RichText::new("★").font(reg(22.0)).color(if on { GOLD } else { Color32::from_rgb(0x4a, 0x50, 0x68) })).sense(Sense::click()));
                    if r.on_hover_text(format!("{n} / 5")).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        let p = g.path.clone();
                        let v = if cur == n { 0 } else { n };
                        self.later.push(Box::new(move |a| a.call_meta(move |be| be.set_game_rating(&p, v), |_, _| {})));
                    }
                }
                if cur > 0 {
                    ui.add_space(6.0);
                    let r = ui.add(egui::Label::new(RichText::new("effacer").font(reg(12.0)).color(MUTED)).sense(Sense::click()));
                    if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        let p = g.path.clone();
                        self.later.push(Box::new(move |a| a.call_meta(move |be| be.set_game_rating(&p, 0), |_, _| {})));
                    }
                }
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                lbl(ui, "Collections");
                for n in &names {
                    let on = in_collection(&self.cfg, g, n);
                    if theme::chip(ui, n, on, ACCENT).clicked() {
                        let (p, n) = (g.path.clone(), n.clone());
                        self.later.push(Box::new(move |a| a.toggle_collection(&p, &n, !on)));
                    }
                }
                if theme::chip(ui, "+ Nouvelle", false, ACCENT).clicked() {
                    let p = g.path.clone();
                    self.later.push(Box::new(move |a| a.new_collection(Some(p))));
                }
            });
        });
    }

    /// Choix de la version lancée, depuis la page du jeu.
    fn versions_box(&mut self, ui: &mut Ui, g: &Game) {
        let cur = chosen_version(&self.cfg, g);
        let group = g.group.clone().unwrap_or_default();
        egui::Frame::new().fill(Color32::from_rgb(0x0c, 0x0e, 0x14)).stroke(Stroke::new(1.0, LINE)).corner_radius(6).inner_margin(8).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            if version_option(ui, "Demander à chaque lancement", "", cur.is_none(), "").clicked() {
                let gr = group.clone();
                self.later.push(Box::new(move |a| a.call_meta(move |be| be.set_version_choice(&gr, ""), |_, _| {})));
            }
            for vp in &g.versions {
                let v = self.lib.raw_by_path(vp);
                let label = v.and_then(|v| v.version_label.clone()).unwrap_or_else(|| v.map(|v| v.file.clone()).unwrap_or_default());
                let file = v.map(|v| v.file.clone()).unwrap_or_default();
                if version_option(ui, &label, &file, cur.as_deref() == Some(vp), vp).clicked() {
                    let (gr, p) = (group.clone(), vp.clone());
                    self.later.push(Box::new(move |a| a.call_meta(move |be| be.set_version_choice(&gr, &p), |_, _| {})));
                }
            }
        });
    }

    fn notes_box(&mut self, ui: &mut Ui, g: &Game) {
        if self.notes.as_ref().map(|n| n.path != g.path).unwrap_or(true) {
            self.notes = Some(crate::app::NotesEdit { path: g.path.clone(), text: game_state(&self.cfg, g).notes, dirty_at: None });
        }
        let now = ui.input(|i| i.time);
        let Some(n) = &mut self.notes else { return };
        gp_box(ui, |ui| {
            let edit = egui::TextEdit::multiline(&mut n.text)
                .hint_text(RichText::new("Où tu en es, codes, astuces…").color(MUTED))
                .desired_rows(5)
                .desired_width(f32::INFINITY)
                .char_limit(20000)
                .margin(Margin::symmetric(12, 10));
            let r = ui.add(edit);
            if r.changed() {
                n.dirty_at = Some(now);
            }
            if r.lost_focus() && n.dirty_at.is_some() {
                n.dirty_at = Some(now - 10.0);
            }
        });
    }

    fn activity_box(&mut self, ui: &mut Ui, g: &Game) {
        let st = stats(&self.cfg, g);
        let sys_time: f64 = self.lib.games.iter().filter(|x| x.system == g.system).map(|x| stats(&self.cfg, x).time).sum();
        gp_box(ui, |ui| {
            if st.plays > 0.0 {
                activity(ui, &format!("{}", st.plays), &format!("Lancé {} fois", st.plays), &format!("Dernière session : {}", fmt_day(st.last)));
                if st.time > 0.0 {
                    ui.add_space(4.0);
                    let r = ui.available_rect_before_wrap();
                    ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, alpha(Color32::WHITE, 0.05)));
                    ui.add_space(8.0);
                    let share = st.time / if sys_time > 0.0 { sys_time } else { st.time };
                    ui.label(RichText::new(format!("{} de jeu", fmt_duration(st.time))).font(semi(14.0)).color(TEXT));
                    ui.label(
                        RichText::new(format!("{} % de ton temps de jeu sur {}", (share * 100.0).round(), system_name(&g.system)))
                            .font(reg(13.0))
                            .color(MUTED),
                    );
                    ra_progress(ui, share as f32);
                }
            } else {
                activity(ui, "0", "Pas encore joué", "Clique sur « Jouer » pour lancer ta première partie.");
            }
        });
    }

    fn ra_box(&mut self, ui: &mut Ui, g: &Game) {
        let r = self.ra_cache.get(&g.path).cloned().flatten();
        gp_box(ui, |ui| {
            let Some(r) = r else {
                ui.label(RichText::new("Chargement…").font(reg(13.0)).color(MUTED));
                return;
            };
            let status = s(&r, "status");
            if status != "ok" {
                let text = match status.as_str() {
                    "nocreds" => "Connecte ton compte RetroAchievements pour voir les succès de ce jeu.".to_string(),
                    "unsupported" => "RetroAchievements ne gère pas cette console.".to_string(),
                    "nogame" => "Ce jeu n'a pas de succès sur RetroAchievements (ou sa version n'est pas reconnue).".to_string(),
                    _ => format!("Succès indisponibles : {}", s(&r, "error")),
                };
                ui.add(egui::Label::new(RichText::new(text).font(reg(13.0)).color(MUTED)).wrap());
                if status == "nocreds" && theme::small(ui, "Ouvrir les réglages").clicked() {
                    self.later.push(Box::new(|a| a.open_settings()));
                }
                return;
            }
            let (earned, total) = (f(&r, "earned").unwrap_or(0.0), f(&r, "total").unwrap_or(0.0));
            let pct = if total > 0.0 { earned / total } else { 0.0 };
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.set_width((ui.available_width() - 170.0).max(100.0));
                    ui.label(
                        RichText::new(format!("{earned} / {total} succès · {} / {} points", s(&r, "earnedPoints"), s(&r, "points")))
                            .font(semi(14.0))
                            .color(TEXT),
                    );
                    ra_progress(ui, pct as f32);
                });
                theme::right_to_left(ui, |ui| {
                    let url = s(&r, "url");
                    if ui.add(egui::Label::new(RichText::new("Voir sur RetroAchievements").font(reg(12.0)).color(MUTED)).sense(Sense::click()))
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(url));
                    }
                });
            });
            if s(&r, "by") == "title" {
                muted(ui, "Jeu retrouvé d'après son nom : si ta ROM est une autre version, certains succès peuvent ne pas s'appliquer.", 13.0);
            }
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Trier par").font(reg(12.0)).color(MUTED));
                let cur = RA_SORTS.iter().find(|(k, _)| *k == self.ra_sort).map(|(_, l)| *l).unwrap_or("Ordre du jeu");
                egui::ComboBox::from_id_salt("ra-sort").selected_text(cur).show_ui(ui, |ui| {
                    for (k, l) in RA_SORTS {
                        ui.selectable_value(&mut self.ra_sort, k.to_string(), l);
                    }
                });
            });
            let mut list: Vec<Value> = arr(&r, "achievements").to_vec();
            let num = |a: &Value, k: &str| f(a, k).unwrap_or(0.0);
            match self.ra_sort.as_str() {
                "most" => list.sort_by(|a, b| num(b, "awarded").total_cmp(&num(a, "awarded"))),
                "least" => list.sort_by(|a, b| num(a, "awarded").total_cmp(&num(b, "awarded"))),
                "low" => list.sort_by(|a, b| num(a, "points").total_cmp(&num(b, "points"))),
                "high" => list.sort_by(|a, b| num(b, "points").total_cmp(&num(a, "points"))),
                _ => {}
            }
            ui.add_space(6.0);
            egui::ScrollArea::vertical().id_salt("ra-list").max_height(420.0).auto_shrink([false, true]).show(ui, |ui| {
                for a in &list {
                    let earned = b(a, "earned");
                    let fill = if earned { Color32::from_rgba_unmultiplied(240, 180, 41, 20) } else { alpha(Color32::WHITE, 0.03) };
                    let resp = egui::Frame::new().fill(fill).corner_radius(8).inner_margin(Margin::symmetric(8, 6)).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_opacity(if earned { 1.0 } else { 0.6 });
                        ui.horizontal(|ui| {
                            let (br, _) = ui.allocate_exact_size(vec2(44.0, 44.0), Sense::hover());
                            ui.painter().rect_filled(br, 6, BG3);
                            crate::library::paint_cover(ui, &mut self.covers, Some(&s(a, "badge")), Variant::Thumb, br, 6, Color32::WHITE);
                            ui.vertical(|ui| {
                                ui.set_width((ui.available_width() - 90.0).max(60.0));
                                ui.spacing_mut().item_spacing.y = 1.0;
                                ui.label(RichText::new(s(a, "title")).font(semi(13.0)).color(TEXT));
                                ui.add(egui::Label::new(RichText::new(s(a, "description")).font(reg(12.0)).color(MUTED)).wrap());
                            });
                            theme::right_to_left(ui, |ui| {
                                ui.vertical(|ui| {
                                    ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
                                        ui.spacing_mut().item_spacing.y = 0.0;
                                        ui.label(RichText::new(format!("{} pts", s(a, "points"))).font(reg(12.0)).color(MUTED));
                                        let aw = num(a, "awarded");
                                        if aw > 0.0 {
                                            ui.label(RichText::new(format!("{} joueurs", fr_int(aw))).font(reg(11.0)).color(alpha(MUTED, 0.7)));
                                        }
                                    });
                                });
                            });
                        });
                    });
                    let tip = if earned { format!("Débloqué le {}", s(a, "earned")) } else { "Pas encore débloqué".into() };
                    resp.response.on_hover_text(tip);
                    ui.add_space(2.0);
                }
            });
        });
    }

    fn info_box(&mut self, ui: &mut Ui, g: &Game) {
        let info = self.game_info.get(&g.path).cloned();
        let (size, missing) = match &info {
            None => ("…".to_string(), false),
            Some(i) if !b(i, "exists") => ("Fichier introuvable".to_string(), true),
            Some(i) => match f(i, "size") {
                None => ("—".to_string(), false),
                Some(n) if n >= 1073741824.0 => (fmt_go(n), false),
                Some(n) => (fmt_size(n), false),
            },
        };
        let ext = g.ext();
        let mut rows: Vec<(&str, String, bool)> = vec![
            ("Console", system_name(&g.system), false),
            ("Fichier", g.file.clone(), false),
            ("Format", if ext.is_empty() { "—".into() } else { ext }, false),
            ("Taille sur le disque", size, missing),
            ("Dossier", g.folder(), false),
        ];
        if g.name != g.orig_name {
            rows.push(("Nom d'origine", g.orig_name.clone(), false));
        }
        gp_box(ui, |ui| {
            egui::Grid::new("gp-info").num_columns(2).min_col_width(150.0).spacing(vec2(14.0, 9.0)).show(ui, |ui| {
                for (k, v, bad) in rows {
                    ui.label(RichText::new(k).font(reg(13.0)).color(MUTED));
                    ui.add(egui::Label::new(RichText::new(v).font(reg(13.0)).color(if bad { DANGER } else { TEXT })).wrap().selectable(true));
                    ui.end_row();
                }
            });
        });
    }

    fn content_box(&mut self, ui: &mut Ui, g: &Game) {
        let manual = self.content_of("manual", &g.path);
        let cheats = self.content_of("cheats", &g.path);
        gp_box(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            // Manuel
            match &manual {
                None => {
                    muted(ui, "Recherche du manuel…", 13.0);
                }
                Some(r) if s(r, "status") != "ok" => {
                    let why = if s(r, "status") == "none" {
                        "Aucun manuel numérisé trouvé pour ce jeu".to_string()
                    } else {
                        format!("Recherche impossible : {}", s(r, "error"))
                    };
                    doc_tile(ui, &mut self.covers, None, "📖", "Manuel du jeu", &why, false, "");
                }
                Some(r) => {
                    let local = s(r, "source") == "local";
                    let sub = if self.manual_busy {
                        if local { "Ouverture…".to_string() } else { "Téléchargement du manuel…".to_string() }
                    } else if local {
                        format!("{} · sur ton ordinateur", s(r, "title"))
                    } else {
                        format!("{} · archive.org", s(r, "title"))
                    };
                    let thumb = Some(s(r, "thumb")).filter(|t| !t.is_empty());
                    if doc_tile(ui, &mut self.covers, thumb.as_deref(), "📖", "Manuel du jeu", &sub, true, "Ouvrir le manuel").clicked()
                        && !self.manual_busy
                    {
                        self.manual_busy = true;
                        let (gref, id, title) = (g.to_ref(), s(r, "id"), s(r, "title"));
                        self.later.push(Box::new(move |a| {
                            a.call(
                                move |be| be.open_manual(gref, &id, &title),
                                |app, res| {
                                    app.manual_busy = false;
                                    match res {
                                        Ok(v) if !b(&v, "ok") => app.toast(format!("Impossible d'ouvrir le manuel : {}", s(&v, "error")), ToastKind::Error),
                                        Err(e) => app.toast(format!("Impossible d'ouvrir le manuel : {e}"), ToastKind::Error),
                                        _ => {}
                                    }
                                },
                            )
                        }));
                    }
                }
            }
            if let Some(r) = &manual {
                ui.horizontal(|ui| {
                    ui.add_space(66.0);
                    ui.spacing_mut().item_spacing.x = 14.0;
                    let ok = s(r, "status") == "ok";
                    if theme::link(ui, if ok { "Utiliser un autre PDF…" } else { "Choisir un PDF…" }, 12.0).clicked() {
                        let p = g.path.clone();
                        let gg = g.clone();
                        self.later.push(Box::new(move |a| {
                            a.call(
                                move |be| be.pick_manual(&p),
                                move |app, res| {
                                    if res.as_ref().map(|v| b(v, "ok")).unwrap_or(false) {
                                        app.reload_manual(&gg);
                                    } else if let Err(e) = res {
                                        app.toast(e.to_string(), ToastKind::Error);
                                    }
                                },
                            )
                        }));
                    }
                    if b(r, "custom") && theme::link(ui, "Revenir au manuel trouvé", 12.0).clicked() {
                        let p = g.path.clone();
                        let gg = g.clone();
                        self.later.push(Box::new(move |a| {
                            a.call(move |be| be.clear_manual(&p), move |app, _| app.reload_manual(&gg));
                        }));
                    }
                });
            }
            ui.add_space(6.0);
            // Codes de triche
            match &cheats {
                None => {
                    muted(ui, "Recherche des codes de triche…", 13.0);
                }
                Some(r) if s(r, "status") != "ok" => {
                    let why = match s(r, "status").as_str() {
                        "unsupported" => format!("Pas de base de codes de triche pour {}", system_name(&g.system)),
                        "none" => "Aucun code de triche trouvé pour ce jeu".to_string(),
                        _ => format!("Recherche impossible : {}", s(r, "error")),
                    };
                    doc_tile(ui, &mut self.covers, None, "🎯", "Codes de triche", &why, false, "");
                }
                Some(r) => {
                    let n = f(r, "count").unwrap_or(0.0);
                    let sub = format!("{} code{} avec leurs effets", fr_int(n), if n > 1.0 { "s" } else { "" });
                    if doc_tile(ui, &mut self.covers, None, "🎯", "Codes de triche", &sub, true, &s(r, "name")).clicked() {
                        let (p, r) = (g.path.clone(), r.clone());
                        self.later.push(Box::new(move |a| a.open_cheats(&p, r)));
                    }
                }
            }
        });
    }

    fn reload_manual(&mut self, g: &Game) {
        self.content.remove(&format!("manual|{}", g.path));
        self.content.remove(&format!("manual|{}#err", g.path));
        self.load_content("manual", g);
    }

    /// Fenêtre des codes de triche : demande d'abord l'émulateur qui les recevra et les codes déjà actifs.
    pub fn open_cheats(&mut self, path: &str, r: Value) {
        let Some(g) = self.lib.by_path(path).cloned() else { return };
        let emulator_id = self.emulator_for(&g).0.map(|e| e.id);
        let gref = g.to_ref();
        let eid = emulator_id.clone();
        self.call(
            move |be| be.cheat_state(gref, eid),
            move |app, st| {
                let st = st.unwrap_or_else(|_| serde_json::json!({ "emulator": null, "supported": false, "active": [] }));
                app.cheats = Some(CheatsDlg::new(&g, r, st, emulator_id));
            },
        );
    }

    /// « Ce n'est pas le bon jeu ? »
    pub fn fix_identity(&mut self, path: &str) {
        let Some(g) = self.lib.by_path(path).cloned() else { return };
        self.ident = Some(IdentDlg::new(&g));
        self.ident_search();
    }
}

fn lbl(ui: &mut Ui, text: &str) {
    ui.add_sized(vec2(100.0, 28.0), egui::Label::new(RichText::new(text).font(reg(13.0)).color(MUTED)).halign(egui::Align::Min));
}

fn stat(ui: &mut Ui, ico: &str, k: &str, v: &str, tip: &str) {
    let r = ui
        .horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 10.0;
            ui.label(RichText::new(ico).font(reg(20.0)).color(alpha(TEXT, 0.55)));
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new(k.to_uppercase()).font(semi(11.0)).color(HEAD));
                ui.add(egui::Label::new(RichText::new(v).font(reg(13.0)).color(MUTED)).truncate());
            });
        })
        .response;
    if !tip.is_empty() {
        r.on_hover_text(tip);
    }
}

fn activity(ui: &mut Ui, big: &str, strong: &str, txt: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 14.0;
        ui.add_sized(vec2(68.0, 40.0), egui::Label::new(RichText::new(big).font(bold(26.0)).color(ACCENT2)));
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            ui.label(RichText::new(strong).font(semi(14.0)).color(TEXT));
            ui.label(RichText::new(txt).font(reg(13.0)).color(MUTED));
        });
    });
}

fn ra_progress(ui: &mut Ui, pct: f32) {
    ui.add_space(4.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 6.0), Sense::hover());
    ui.painter().rect_filled(r, 3, Color32::from_black_alpha(90));
    let mut fill = r;
    fill.set_width(r.width() * pct.clamp(0.0, 1.0));
    if fill.width() > 0.5 {
        let p = ui.painter_at(fill);
        let _ = p;
        theme::horizontal_gradient(ui, fill, Color32::from_rgb(0x1a, 0x9f, 0xff), ACCENT2);
    }
}

/// Option de version (« .vopt ») : rond de sélection, libellé, nom du fichier.
pub fn version_option(ui: &mut Ui, label: &str, sub: &str, on: bool, tip: &str) -> egui::Response {
    let h = if sub.is_empty() { 44.0 } else { 56.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::click());
    ui.painter().rect_filled(rect, 4, if resp.hovered() { Color32::from_rgb(0x26, 0x2b, 0x3d) } else { BG3 });
    let c = pos2(rect.left() + 14.0 + 7.0, rect.center().y);
    if on {
        ui.painter().circle_filled(c, 7.0, ACCENT);
        ui.painter().circle_filled(c, 3.0, Color32::WHITE);
    } else {
        ui.painter().circle_stroke(c, 6.0, Stroke::new(2.0, MUTED));
    }
    let x = rect.left() + 40.0;
    let w = rect.right() - x - 12.0;
    if sub.is_empty() {
        paint_text_clipped(ui, pos2(x, rect.center().y - 10.0), label, reg(14.0), TEXT, w);
    } else {
        paint_text_clipped(ui, pos2(x, rect.top() + 9.0), label, reg(14.0), TEXT, w);
        paint_text_clipped(ui, pos2(x, rect.top() + 30.0), sub, reg(12.0), MUTED, w);
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tip)
    }
}

/// Tuile du manuel / des codes de triche (« .gp-doc »).
#[allow(clippy::too_many_arguments)]
fn doc_tile(
    ui: &mut Ui,
    covers: &mut crate::covers::Covers,
    thumb: Option<&str>,
    ico: &str,
    title: &str,
    sub: &str,
    active: bool,
    tip: &str,
) -> egui::Response {
    let h = if thumb.is_some() { 78.0 } else { 62.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(ui.available_width(), h), if active { Sense::click() } else { Sense::hover() });
    let hov = active && resp.hovered();
    let fill = if hov { alpha(ACCENT, 0.08) } else { alpha(Color32::WHITE, 0.03) };
    ui.painter().rect(rect, 6, fill, Stroke::new(1.0, if hov { ACCENT } else { Color32::TRANSPARENT }), egui::StrokeKind::Inside);
    let op = if active { 1.0 } else { 0.75 };
    let mut x = rect.left() + 8.0;
    let mut drew = false;
    if let Some(t) = thumb {
        let tr = Rect::from_min_size(pos2(x, rect.center().y - 31.0), vec2(46.0, 62.0));
        ui.painter().rect_filled(tr, 3, BG3);
        drew = crate::library::paint_cover(ui, covers, Some(t), Variant::Thumb, tr, 3, Color32::WHITE);
    }
    if !drew {
        let ir = Rect::from_min_size(pos2(x, rect.center().y - 23.0), vec2(46.0, 46.0));
        ui.painter().rect_filled(ir, 6, BG3);
        ui.painter().text(ir.center(), Align2::CENTER_CENTER, ico, reg(22.0), alpha(TEXT, op));
    }
    x += 46.0 + 12.0;
    let w = rect.right() - x - 8.0;
    ui.painter().text(pos2(x, rect.center().y - 18.0), Align2::LEFT_TOP, title, semi(14.0), alpha(TEXT, op));
    paint_text_wrapped(ui, pos2(x, rect.center().y + 2.0), sub, reg(12.0), alpha(MUTED, op), w, 2);
    let resp = if active { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tip)
    }
}
