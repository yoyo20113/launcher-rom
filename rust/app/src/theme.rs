//! Thème sombre et petits widgets réutilisés (port de renderer/styles.css).
//! Couleurs : celles des variables CSS (--bg #101218, --accent #5b8cff…) et des consoles (lib/systems.js).

use eframe::egui::{
    self, epaint, pos2, vec2, Align, Align2, Color32, CornerRadius, FontFamily, FontId, Frame, Layout, Margin, Rect, Response,
    RichText, Sense, Shadow, Stroke, StrokeKind, TextureHandle, Ui, Vec2,
};
use std::sync::Arc;

pub const BG: Color32 = Color32::from_rgb(0x10, 0x12, 0x18);
pub const BG2: Color32 = Color32::from_rgb(0x16, 0x19, 0x22);
pub const BG3: Color32 = Color32::from_rgb(0x1e, 0x22, 0x30);
pub const LINE: Color32 = Color32::from_rgb(0x2a, 0x2f, 0x40);
pub const TEXT: Color32 = Color32::from_rgb(0xe8, 0xea, 0xf0);
pub const MUTED: Color32 = Color32::from_rgb(0x8b, 0x91, 0xa5);
pub const ACCENT: Color32 = Color32::from_rgb(0x5b, 0x8c, 0xff);
pub const ACCENT2: Color32 = Color32::from_rgb(0x7a, 0xa2, 0xff);
pub const DANGER: Color32 = Color32::from_rgb(0xff, 0x5b, 0x6e);
pub const OK: Color32 = Color32::from_rgb(0x3e, 0xcf, 0x8e);
pub const WARN: Color32 = Color32::from_rgb(0xf0, 0xb4, 0x5b);
pub const GOLD: Color32 = Color32::from_rgb(0xff, 0xd1, 0x66);
pub const HEAD: Color32 = Color32::from_rgb(0xb8, 0xbf, 0xd1);
pub const PLAY: Color32 = Color32::from_rgb(0x5b, 0xa3, 0x2b);
pub const PLAY2: Color32 = Color32::from_rgb(0x75, 0xc1, 0x3a);
pub const DARK_END: Color32 = Color32::from_rgb(0x12, 0x14, 0x1c);
pub const RADIUS: u8 = 10;

/// Couleur CSS « #rrggbb » -> Color32.
pub fn hex(s: &str) -> Color32 {
    let h = s.trim_start_matches('#');
    if h.len() == 6 {
        if let Ok(v) = u32::from_str_radix(h, 16) {
            return Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8);
        }
    }
    Color32::from_rgb(0x44, 0x44, 0x44)
}

pub fn system_color(id: &str) -> Color32 {
    lr_base::systems::by_id(id).map(|s| hex(s.color)).unwrap_or(Color32::from_rgb(0x44, 0x44, 0x44))
}
pub fn system_name(id: &str) -> String {
    lr_base::systems::by_id(id).map(|s| s.name.to_string()).unwrap_or_else(|| id.to_string())
}

pub fn alpha(c: Color32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), (a * 255.0) as u8)
}

pub fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t) as u8;
    Color32::from_rgb(l(a.r(), b.r()), l(a.g(), b.g()), l(a.b(), b.b()))
}

// ---------- Polices ----------

pub const BOLD: &str = "bold";
pub const SEMI: &str = "semibold";

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(BOLD.into()))
}
pub fn semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name(SEMI.into()))
}
pub fn reg(size: f32) -> FontId {
    FontId::proportional(size)
}

/// Segoe UI comme l'original (police système de Windows) ; emojis et symboles en secours.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let dir = std::env::var_os("WINDIR").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts");
    let mut load = |name: &str, file: &str| -> bool {
        match std::fs::read(dir.join(file)) {
            Ok(bytes) => {
                fonts.font_data.insert(name.into(), Arc::new(egui::FontData::from_owned(bytes)));
                true
            }
            Err(_) => false,
        }
    };
    let has_ui = load("segoe", "segoeui.ttf");
    let has_bold = load("segoe-bold", "segoeuib.ttf");
    let has_semi = load("segoe-semi", "seguisb.ttf");
    let has_sym = load("segoe-sym", "seguisym.ttf");
    let has_emoji = load("segoe-emoji", "seguiemj.ttf");
    let has_mono = load("consolas", "consola.ttf");

    let defaults = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut fallback: Vec<String> = vec![];
    if has_sym {
        fallback.push("segoe-sym".into());
    }
    fallback.extend(defaults.iter().cloned());
    if has_emoji {
        fallback.push("segoe-emoji".into());
    }
    let chain = |first: Option<&str>| {
        let mut v: Vec<String> = first.map(|f| vec![f.to_string()]).unwrap_or_default();
        v.extend(fallback.iter().cloned());
        v
    };
    let ui_font = has_ui.then_some("segoe");
    fonts.families.insert(FontFamily::Proportional, chain(ui_font));
    fonts.families.insert(FontFamily::Name(BOLD.into()), chain(if has_bold { Some("segoe-bold") } else { ui_font }));
    fonts.families.insert(FontFamily::Name(SEMI.into()), chain(if has_semi { Some("segoe-semi") } else { ui_font }));
    if has_mono {
        let mut mono = vec!["consolas".to_string()];
        mono.extend(fonts.families.get(&FontFamily::Monospace).cloned().unwrap_or_default());
        mono.extend(fallback.iter().cloned());
        fonts.families.insert(FontFamily::Monospace, mono);
    }
    ctx.set_fonts(fonts);
}

pub fn install_style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        use egui::TextStyle::*;
        style.text_styles = [
            (Heading, reg(20.0)),
            (Body, reg(14.0)),
            (Button, reg(14.0)),
            (Small, reg(12.0)),
            (Monospace, FontId::monospace(12.0)),
        ]
        .into();
        let v = &mut style.visuals;
        v.dark_mode = true;
        v.override_text_color = None;
        v.panel_fill = BG;
        v.window_fill = BG2;
        v.window_stroke = Stroke::new(1.0, LINE);
        v.window_corner_radius = CornerRadius::same(12);
        v.menu_corner_radius = CornerRadius::same(10);
        v.window_shadow = Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(115) };
        v.popup_shadow = Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(115) };
        v.extreme_bg_color = BG3;
        v.text_edit_bg_color = Some(BG3);
        v.faint_bg_color = BG2;
        v.code_bg_color = BG3;
        v.hyperlink_color = ACCENT2;
        v.error_fg_color = DANGER;
        v.warn_fg_color = WARN;
        v.selection.bg_fill = alpha(ACCENT, 0.45);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        let r = CornerRadius::same(8);
        let w = &mut v.widgets;
        w.noninteractive.bg_fill = BG2;
        w.noninteractive.weak_bg_fill = BG2;
        w.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        w.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
        w.noninteractive.corner_radius = r;
        for (st, border) in [(&mut w.inactive, LINE), (&mut w.hovered, ACCENT), (&mut w.active, ACCENT), (&mut w.open, ACCENT)] {
            st.bg_fill = BG3;
            st.weak_bg_fill = BG3;
            st.bg_stroke = Stroke::new(1.0, border);
            st.fg_stroke = Stroke::new(1.0, TEXT);
            st.corner_radius = r;
            st.expansion = 0.0;
        }
        w.hovered.weak_bg_fill = Color32::from_rgb(0x24, 0x29, 0x3a);
        w.active.weak_bg_fill = Color32::from_rgb(0x26, 0x2b, 0x3d);
        style.spacing.item_spacing = vec2(10.0, 8.0);
        style.spacing.button_padding = vec2(14.0, 7.0);
        style.spacing.interact_size = vec2(24.0, 32.0);
        style.spacing.combo_height = 400.0;
        style.spacing.scroll.bar_width = 8.0;
        style.spacing.scroll.floating = true;
        style.visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);
    });
}

// ---------- Widgets ----------

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Normal,
    Primary,
    Danger,
}

/// Bouton « .btn » (normal, primary, danger), éventuellement petit (« .small »).
pub fn btn(ui: &mut Ui, text: impl Into<String>, kind: Kind, small: bool, enabled: bool) -> Response {
    let text = text.into();
    let size = if small { 13.0 } else { 14.0 };
    let (fill, color) = match kind {
        Kind::Primary => (ACCENT, Color32::WHITE),
        _ => (BG3, TEXT),
    };
    let pad = if small { vec2(10.0, 4.0) } else { vec2(14.0, 7.0) };
    let rich = RichText::new(text).font(reg(size)).color(color);
    let mut b = egui::Button::new(rich).fill(fill).corner_radius(8).min_size(vec2(0.0, if small { 26.0 } else { 34.0 }));
    if kind == Kind::Primary {
        b = b.stroke(Stroke::new(1.0, ACCENT));
    }
    let r = ui.scope(|ui| {
        ui.spacing_mut().button_padding = pad;
        if kind == Kind::Primary {
            ui.visuals_mut().widgets.hovered.weak_bg_fill = ACCENT2;
            ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT2);
            ui.visuals_mut().widgets.active.weak_bg_fill = ACCENT2;
        }
        if kind == Kind::Danger {
            ui.visuals_mut().widgets.hovered.bg_stroke = Stroke::new(1.0, DANGER);
            ui.visuals_mut().widgets.hovered.fg_stroke = Stroke::new(1.0, DANGER);
        }
        ui.add_enabled(enabled, b)
    });
    r.inner
}

pub fn button(ui: &mut Ui, text: impl Into<String>) -> Response {
    btn(ui, text, Kind::Normal, false, true)
}
pub fn primary(ui: &mut Ui, text: impl Into<String>) -> Response {
    btn(ui, text, Kind::Primary, false, true)
}
pub fn small(ui: &mut Ui, text: impl Into<String>) -> Response {
    btn(ui, text, Kind::Normal, true, true)
}

/// Lien en bleu clair (« .link-btn »).
pub fn link(ui: &mut Ui, text: impl Into<String>, size: f32) -> Response {
    let r = ui.add(egui::Label::new(RichText::new(text.into()).color(ACCENT2).font(reg(size))).sense(Sense::click()));
    let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
    if r.hovered() {
        let rect = r.rect;
        ui.painter().line_segment([pos2(rect.left(), rect.bottom()), pos2(rect.right(), rect.bottom())], Stroke::new(1.0, ACCENT2));
    }
    r
}

/// Pastille « .chip » (sélectionnée = fond coloré).
pub fn chip(ui: &mut Ui, text: impl Into<String>, on: bool, on_color: Color32) -> Response {
    let rich = RichText::new(text.into()).font(reg(13.0)).color(if on { Color32::WHITE } else { TEXT });
    let b = egui::Button::new(rich)
        .fill(if on { on_color } else { BG3 })
        .stroke(Stroke::new(1.0, if on { on_color } else { LINE }))
        .corner_radius(255)
        .min_size(vec2(0.0, 28.0));
    ui.scope(|ui| {
        ui.spacing_mut().button_padding = vec2(12.0, 4.0);
        ui.add(b)
    })
    .inner
}

#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    Neutral,
    Ok,
    Ko,
    Warn,
}

/// Petite étiquette d'état (« .status ok / ko / warn »).
pub fn status(ui: &mut Ui, text: impl Into<String>, tone: Tone) -> Response {
    let (fg, bg) = match tone {
        Tone::Ok => (OK, alpha(OK, 0.12)),
        Tone::Ko => (DANGER, alpha(DANGER, 0.12)),
        Tone::Warn => (WARN, alpha(WARN, 0.12)),
        Tone::Neutral => (MUTED, BG3),
    };
    Frame::new()
        .fill(bg)
        .corner_radius(255)
        .inner_margin(Margin::symmetric(8, 2))
        .show(ui, |ui| {
            ui.add(egui::Label::new(RichText::new(text.into()).font(reg(12.0)).color(fg)).truncate());
        })
        .response
}

/// Cadre « .panel » des réglages et des outils.
pub fn panel<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(BG2)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(RADIUS)
        .inner_margin(Margin::symmetric(20, 18))
        .outer_margin(Margin { left: 24, right: 24, top: 18, bottom: 0 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Cadre « .gp-box » de la page d'un jeu.
pub fn gp_box<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    Frame::new()
        .fill(Color32::from_rgba_unmultiplied(0x1c, 0x20, 0x2d, 235))
        .corner_radius(4)
        .inner_margin(Margin::symmetric(16, 14))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Titre de section « .gp-h » (majuscules espacées).
pub fn gp_h(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(spaced_upper(text)).font(semi(12.0)).color(HEAD));
    ui.add_space(2.0);
}

/// Imitation de `text-transform: uppercase; letter-spacing`.
pub fn spaced_upper(s: &str) -> String {
    s.to_uppercase()
}

pub fn hint(ui: &mut Ui, text: impl Into<String>) {
    ui.add(egui::Label::new(RichText::new(text.into()).font(reg(13.0)).color(MUTED)).wrap().selectable(true));
}

pub fn muted(ui: &mut Ui, text: impl Into<String>, size: f32) -> Response {
    ui.add(egui::Label::new(RichText::new(text.into()).font(reg(size)).color(MUTED)).wrap())
}

pub fn h2(ui: &mut Ui, text: impl Into<String>) {
    ui.label(RichText::new(text.into()).font(semi(16.0)).color(TEXT));
}

/// Champ texte au style des `input` (fond --bg-3, bord --line, focus --accent).
pub fn text_input(ui: &mut Ui, value: &mut String, hint_text: &str, width: f32) -> Response {
    let edit = egui::TextEdit::singleline(value)
        .hint_text(RichText::new(hint_text).color(MUTED))
        .desired_width(width)
        .margin(Margin::symmetric(10, 7))
        .font(reg(14.0));
    ui.add(edit)
}

pub fn password_input(ui: &mut Ui, value: &mut String, hint_text: &str, width: f32) -> Response {
    let edit = egui::TextEdit::singleline(value)
        .hint_text(RichText::new(hint_text).color(MUTED))
        .desired_width(width)
        .password(true)
        .margin(Margin::symmetric(10, 7))
        .font(reg(14.0));
    ui.add(edit)
}

/// Barre de progression « .progress » (ratio None = indéterminée, animée).
pub fn progress_bar(ui: &mut Ui, ratio: Option<f32>, height: f32) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 4, BG3);
    match ratio {
        Some(r) => {
            let mut fill = rect;
            fill.set_width(rect.width() * r.clamp(0.0, 1.0));
            p.rect_filled(fill, 4, ACCENT);
        }
        None => {
            let t = ui.input(|i| i.time) as f32;
            let phase = (t / 1.1).fract();
            let w = rect.width() * 0.3;
            let x = rect.left() - w + phase * (rect.width() + w);
            let fill = Rect::from_min_max(pos2(x.max(rect.left()), rect.top()), pos2((x + w).min(rect.right()), rect.bottom()));
            p.rect_filled(fill, 4, ACCENT);
            ui.ctx().request_repaint();
        }
    }
}


/// Dégradé à 160° « linear-gradient(160deg, couleur, #12141c) » dans un rectangle arrondi.
pub fn paint_gradient(ui: &Ui, rect: Rect, tex: &TextureHandle, radius: impl Into<CornerRadius>) {
    let shape = epaint::RectShape::filled(rect, radius, Color32::WHITE)
        .with_texture(tex.id(), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)));
    ui.painter().add(shape);
}

/// Image d'un dégradé diagonal (pour les jaquettes manquantes), mise en cache par couleur.
pub fn gradient_image(from: Color32, to: Color32) -> egui::ColorImage {
    let n = 32usize;
    let mut px = Vec::with_capacity(n * n);
    for y in 0..n {
        for x in 0..n {
            // 160° : surtout vertical, un peu vers la droite
            let t = ((y as f32 / (n - 1) as f32) * 0.94 + (x as f32 / (n - 1) as f32) * 0.34) / 1.28;
            px.push(mix(from, to, t.clamp(0.0, 1.0)));
        }
    }
    egui::ColorImage::new([n, n], px)
}

/// Rectangle avec un dégradé vertical (haut -> bas), sans arrondi.
pub fn vertical_gradient(ui: &Ui, rect: Rect, stops: &[(f32, Color32)]) {
    let mut mesh = egui::Mesh::default();
    for w in stops.windows(2) {
        let (t0, c0) = w[0];
        let (t1, c1) = w[1];
        let y0 = rect.top() + rect.height() * t0;
        let y1 = rect.top() + rect.height() * t1;
        let base = mesh.vertices.len() as u32;
        mesh.colored_vertex(pos2(rect.left(), y0), c0);
        mesh.colored_vertex(pos2(rect.right(), y0), c0);
        mesh.colored_vertex(pos2(rect.left(), y1), c1);
        mesh.colored_vertex(pos2(rect.right(), y1), c1);
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base + 1, base + 3, base + 2);
    }
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// Rectangle avec un dégradé horizontal (gauche -> droite).
pub fn horizontal_gradient(ui: &Ui, rect: Rect, from: Color32, to: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), from);
    mesh.colored_vertex(rect.right_top(), to);
    mesh.colored_vertex(rect.left_bottom(), from);
    mesh.colored_vertex(rect.right_bottom(), to);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    ui.painter().add(egui::Shape::mesh(mesh));
}

/// Texte coupé avec « … » pour tenir dans `width`.
pub fn paint_text_clipped(ui: &Ui, pos: egui::Pos2, text: &str, font: FontId, color: Color32, width: f32) -> Rect {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let galley = ui.painter().layout_job(job);
    let r = Rect::from_min_size(pos, galley.size());
    ui.painter().galley(pos, galley, color);
    r
}

/// Texte sur plusieurs lignes (au plus `max_rows`), coupé avec « … ».
pub fn paint_text_wrapped(ui: &Ui, pos: egui::Pos2, text: &str, font: FontId, color: Color32, width: f32, max_rows: usize) -> Rect {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), font, color, width);
    job.wrap.max_rows = max_rows;
    job.wrap.break_anywhere = false;
    let galley = ui.painter().layout_job(job);
    let r = Rect::from_min_size(pos, galley.size());
    ui.painter().galley(pos, galley, color);
    r
}

/// Bord de sélection / survol (« border: 2px solid accent »).
pub fn outline(ui: &Ui, rect: Rect, radius: u8, color: Color32, width: f32) {
    ui.painter().rect_stroke(rect, radius, Stroke::new(width, color), StrokeKind::Inside);
}

/// Bouton rond (play, outils de la page d'un jeu).
pub fn round_button(ui: &mut Ui, size: f32, icon: &str, fill: Color32, hover_fill: Color32, fg: Color32, tip: &str) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let fill = if resp.hovered() { hover_fill } else { fill };
    ui.painter().circle_filled(rect.center(), size / 2.0, fill);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, icon, reg(size * 0.44), fg);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    if tip.is_empty() {
        resp
    } else {
        resp.on_hover_text(tip)
    }
}

/// Ligne de boutons alignée à droite.
pub fn right_to_left<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.with_layout(Layout::right_to_left(Align::Center), add).inner
}

/// Touche de clavier (« kbd »).
pub fn kbd(ui: &mut Ui, text: &str) {
    Frame::new()
        .fill(BG3)
        .stroke(Stroke::new(1.0, LINE))
        .corner_radius(5)
        .inner_margin(Margin::symmetric(7, 1))
        .show(ui, |ui| {
            ui.label(RichText::new(text).font(reg(12.0)).color(TEXT));
        });
}
