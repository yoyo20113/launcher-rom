//! Pages outils : Shop (ROMs d'un serveur), BIOS & clés, Déchiffreur Azahar (ROMs 3DS).

use crate::app::{App, ToastKind};
use crate::model::*;
use crate::theme::{self, *};
use eframe::egui::{self, pos2, vec2, Color32, Margin, Rect, RichText, Sense, Stroke, Ui};
use serde_json::Value;
use std::collections::HashSet;

const SHOP_LIMIT: usize = 400;

/// En-tête « .toolbar » d'une page outil.
fn tool_header(ui: &mut Ui, id: &str, title: &str) {
    let frame = egui::Frame::new().fill(Color32::from_rgba_unmultiplied(16, 18, 24, 235)).inner_margin(Margin::symmetric(24, 16));
    egui::Panel::top(id.to_string()).frame(frame).show_separator_line(false).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).font(bold(20.0)).color(TEXT));
        let r = ui.max_rect();
        ui.painter().line_segment([pos2(r.left() - 24.0, r.bottom() + 16.0), pos2(r.right() + 24.0, r.bottom() + 16.0)], Stroke::new(1.0, LINE));
    });
}

impl App {
    // ---------- Shop ----------

    fn shop_owned(&self) -> HashSet<String> {
        self.lib.raw.iter().map(|g| g.file.to_lowercase()).collect()
    }

    fn shop_load(&mut self) {
        let url = self.shop.url.trim().to_string();
        if url.is_empty() || self.shop.loading {
            return;
        }
        self.shop.loading = true;
        self.call(
            move |be| be.shop_list(&url),
            |app, r| {
                app.shop.loading = false;
                let v = match r {
                    Ok(v) => v,
                    Err(e) => return app.toast(e.to_string(), ToastKind::Error),
                };
                if !b(&v, "ok") {
                    return app.toast(s(&v, "error"), ToastKind::Error);
                }
                app.shop.roms = arr(&v, "roms").to_vec();
                app.shop.status.clear();
                app.shop.chosen.clear();
                app.shop.system = "all".into();
                if app.shop.roms.is_empty() {
                    app.toast("Aucune ROM trouvée à cette adresse.", ToastKind::Error);
                } else if b(&v, "truncated") {
                    app.toast_for("Serveur très gros : seule une partie des dossiers a été parcourue.", ToastKind::Info, 7.0);
                }
            },
        );
    }

    fn shop_install(&mut self, rom: Value) {
        let id = s(&rom, "id");
        let system = self.shop.chosen.get(&id).cloned().unwrap_or_else(|| s(&rom, "system"));
        let name = s(&rom, "name");
        self.shop.status.insert(id.clone(), serde_json::json!({ "phase": "queued" }));
        self.call(
            move |be| be.shop_install(rom, &system),
            move |app, r| {
                match r {
                    Ok(v) if b(&v, "ok") => {
                        app.shop.status.insert(id, serde_json::json!({ "phase": "done" }));
                        let msg = if b(&v, "skipped") { format!("{name} était déjà dans ce dossier.") } else { format!("{name} est installé dans tes jeux.") };
                        app.toast(msg, ToastKind::Ok);
                        app.rescan(true);
                    }
                    Ok(v) => {
                        let err = s(&v, "error");
                        app.shop.status.insert(id, serde_json::json!({ "phase": "error", "error": err }));
                        app.toast(format!("{name} : {err}"), ToastKind::Error);
                    }
                    Err(e) => {
                        app.shop.status.insert(id, serde_json::json!({ "phase": "error", "error": e.to_string() }));
                        app.toast(format!("{name} : {e}"), ToastKind::Error);
                    }
                }
            },
        );
    }

    pub fn shop_view(&mut self, ui: &mut Ui) {
        tool_header(ui, "shop-head", "Shop");
        egui::ScrollArea::vertical().id_salt("shop").auto_shrink([false, false]).show(ui, |ui| {
            theme::panel(ui, |ui| {
                ui.label(RichText::new("Lien de ton serveur de ROMs").font(semi(14.0)).color(TEXT));
                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 190.0).max(220.0);
                    let r = theme::text_input(ui, &mut self.shop.url, "http://192.168.1.20:8080/roms/", w);
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    let label = if self.shop.loading { "Lecture du serveur…" } else { "Afficher les ROMs" };
                    if theme::btn(ui, label, Kind::Primary, false, !self.shop.loading).clicked() || enter {
                        self.later.push(Box::new(|a| a.shop_load()));
                    }
                });
                theme::hint(ui, "Un dossier partagé en HTTP (nginx, Apache, Caddy, python -m http.server…) ou une liste JSON. Les sous-dossiers sont parcourus ; s'il faut un mot de passe : http://utilisateur:motdepasse@adresse/");
            });
            if self.shop.roms.is_empty() {
                ui.add_space(56.0);
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("🛒").font(reg(48.0)));
                    ui.label(RichText::new("Colle le lien de ton serveur").font(bold(22.0)).color(TEXT));
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Toutes ses ROMs s'afficheront ici : clique sur « Installer » et le jeu arrive tout seul dans ta bibliothèque.")
                            .font(reg(13.0))
                            .color(MUTED),
                    );
                });
                return;
            }
            // Recherche et console
            let mut counts: Vec<(String, usize)> = vec![];
            for r in &self.shop.roms {
                let k = Some(s(r, "system")).filter(|x| !x.is_empty()).unwrap_or_else(|| "?".into());
                match counts.iter_mut().find(|(c, _)| *c == k) {
                    Some(e) => e.1 += 1,
                    None => counts.push((k, 1)),
                }
            }
            let q = self.shop.search.to_lowercase();
            let rows: Vec<Value> = self
                .shop
                .roms
                .iter()
                .filter(|r| {
                    let sys = Some(s(r, "system")).filter(|x| !x.is_empty()).unwrap_or_else(|| "?".into());
                    (self.shop.system == "all" || sys == self.shop.system)
                        && (q.is_empty() || s(r, "name").to_lowercase().contains(&q) || s(r, "file").to_lowercase().contains(&q))
                })
                .cloned()
                .collect();
            egui::Frame::new().outer_margin(Margin { left: 24, right: 24, top: 14, bottom: 0 }).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 330.0).max(200.0);
                    theme::text_input(ui, &mut self.shop.search, "Rechercher une ROM…", w);
                    let label_of = |k: &str| -> String {
                        if k == "all" {
                            return format!("Toutes les consoles ({})", self.shop.roms.len());
                        }
                        let n = counts.iter().find(|(c, _)| c == k).map(|(_, n)| *n).unwrap_or(0);
                        if k == "?" {
                            format!("Console inconnue ({n})")
                        } else {
                            format!("{} ({n})", system_name(k))
                        }
                    };
                    let mut sel = self.shop.system.clone();
                    egui::ComboBox::from_id_salt("shop-system").selected_text(label_of(&sel)).width(220.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut sel, "all".to_string(), label_of("all"));
                        for sy in lr_base::systems::SYSTEMS {
                            if counts.iter().any(|(c, _)| c == sy.id) {
                                ui.selectable_value(&mut sel, sy.id.to_string(), label_of(sy.id));
                            }
                        }
                        if counts.iter().any(|(c, _)| c == "?") {
                            ui.selectable_value(&mut sel, "?".to_string(), label_of("?"));
                        }
                    });
                    self.shop.system = sel;
                    ui.label(RichText::new(format!("{} ROM{}", rows.len(), plural(rows.len()))).font(reg(13.0)).color(MUTED));
                });
            });
            let owned = self.shop_owned();
            egui::Frame::new().outer_margin(Margin { left: 24, right: 24, top: 12, bottom: 24 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                if rows.is_empty() {
                    ui.vertical_centered(|ui| muted(ui, "Aucune ROM ne correspond.", 13.0));
                }
                for rom in rows.iter().take(SHOP_LIMIT) {
                    self.shop_row(ui, rom, &owned);
                }
                if rows.len() > SHOP_LIMIT {
                    ui.vertical_centered(|ui| muted(ui, format!("… et {} autres : affine la recherche.", rows.len() - SHOP_LIMIT), 13.0));
                }
            });
        });
    }

    fn shop_row(&mut self, ui: &mut Ui, rom: &Value, owned: &HashSet<String>) {
        let id = s(rom, "id");
        let st = self.shop.status.get(&id).cloned();
        let phase = st.as_ref().map(|x| s(x, "phase")).unwrap_or_default();
        let server_sys = s(rom, "system");
        let system = self.shop.chosen.get(&id).cloned().unwrap_or_else(|| server_sys.clone());
        let file = s(rom, "file");
        let have = owned.contains(&file.to_lowercase()) || phase == "done";
        let resp = egui::Frame::new().fill(BG2).stroke(Stroke::new(1.0, LINE)).corner_radius(RADIUS).inner_margin(Margin::symmetric(14, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let w = ui.available_width();
                let narrow = w < 560.0;
                let name_w = (w - if narrow { 180.0 } else { 12.0 * 3.0 + 70.0 + 150.0 + 140.0 }).max(120.0);
                ui.vertical(|ui| {
                    ui.set_width(name_w);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add(egui::Label::new(RichText::new(s(rom, "name")).font(semi(14.0)).color(TEXT)).truncate());
                    let dir = s(rom, "dir");
                    let sub = if dir.is_empty() { file.clone() } else { format!("{dir}/{file}") };
                    ui.add(egui::Label::new(RichText::new(sub).font(reg(12.0)).color(MUTED)).truncate().selectable(true));
                });
                theme::right_to_left(ui, |ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    // Action
                    ui.allocate_ui_with_layout(vec2(150.0, 28.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if have {
                            ui.label(RichText::new("✓ Dans tes jeux").font(reg(13.0)).color(OK));
                        } else if phase == "queued" {
                            ui.label(RichText::new("En attente…").font(reg(13.0)).color(MUTED));
                        } else if phase == "download" {
                            let st = st.clone().unwrap_or(Value::Null);
                            let pct = f(&st, "pct");
                            let (r, resp) = ui.allocate_exact_size(vec2(150.0, 22.0), Sense::hover());
                            ui.painter().rect_filled(r, 6, BG3);
                            let mut fill = r;
                            fill.set_width(r.width() * (pct.unwrap_or(0.0) / 100.0).clamp(0.0, 1.0) as f32);
                            ui.painter().rect_filled(fill, 6, ACCENT);
                            let t = match pct {
                                Some(p) => format!("{} %", p.round()),
                                None => fmt_size(f(&st, "done").unwrap_or(0.0)),
                            };
                            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, t, reg(12.0), TEXT);
                            if let Some(t) = f(&st, "total") {
                                resp.on_hover_text(format!("{} / {}", fmt_size(f(&st, "done").unwrap_or(0.0)), fmt_size(t)));
                            }
                        } else {
                            let err = phase == "error";
                            let kind = if err { Kind::Danger } else { Kind::Primary };
                            let r = theme::btn(ui, if err { "Réessayer" } else { "Installer" }, kind, true, !system.is_empty());
                            let tip = if system.is_empty() {
                                "Choisis d'abord la console".to_string()
                            } else {
                                st.as_ref().map(|x| s(x, "error")).unwrap_or_default()
                            };
                            let r = if tip.is_empty() { r } else { r.on_hover_text(tip) };
                            if r.clicked() {
                                let rom = rom.clone();
                                self.later.push(Box::new(move |a| a.shop_install(rom)));
                            }
                        }
                    });
                    if !narrow {
                        ui.allocate_ui_with_layout(vec2(70.0, 28.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(RichText::new(f(rom, "size").map(fmt_size).unwrap_or_default()).font(reg(12.0)).color(MUTED));
                        });
                    }
                    // Console
                    if !server_sys.is_empty() {
                        let c = system_color(&server_sys);
                        egui::Frame::new().stroke(Stroke::new(1.0, c)).corner_radius(9).inner_margin(Margin::symmetric(8, 2)).show(ui, |ui| {
                            ui.label(RichText::new(system_name(&server_sys)).font(reg(12.0)).color(TEXT));
                        });
                    } else {
                        // Le serveur ne dit pas la console (.zip à la racine...) : on la demande
                        let ext = file.rfind('.').map(|i| file[i..].to_lowercase()).unwrap_or_default();
                        let mut sel = system.clone();
                        let cur = if sel.is_empty() { "Console ?".to_string() } else { system_name(&sel) };
                        egui::ComboBox::from_id_salt(("shop-pick", &id)).selected_text(cur).width(130.0).show_ui(ui, |ui| {
                            ui.selectable_value(&mut sel, String::new(), "Console ?");
                            for sy in lr_base::systems::SYSTEMS {
                                if sy.ext.contains(&ext.as_str()) || sy.shared.contains(&ext.as_str()) {
                                    ui.selectable_value(&mut sel, sy.id.to_string(), sy.name);
                                }
                            }
                        })
                        .response
                        .on_hover_text("Console de ce jeu");
                        if sel != system {
                            self.shop.chosen.insert(id.clone(), sel);
                        }
                    }
                });
            });
        });
        if resp.response.hovered() {
            ui.painter().rect_stroke(resp.response.rect, RADIUS, Stroke::new(1.0, ACCENT), egui::StrokeKind::Inside);
        }
    }

    // ---------- BIOS & clés ----------

    pub fn scan_extras(&mut self, folder: String) {
        let f2 = folder.clone();
        self.call(
            move |be| be.scan_extras(&f2),
            move |app, r| match r {
                Ok(v) if b(&v, "ok") => {
                    app.extras.folder = Some(folder);
                    app.extras.items = arr(&v, "items").to_vec();
                }
                Ok(v) => app.toast(s(&v, "error"), ToastKind::Error),
                Err(e) => app.toast(e.to_string(), ToastKind::Error),
            },
        );
    }

    pub fn extras_view(&mut self, ui: &mut Ui) {
        tool_header(ui, "extras-head", "BIOS & clés");
        egui::ScrollArea::vertical().id_salt("extras").auto_shrink([false, false]).show(ui, |ui| {
            theme::panel(ui, |ui| {
                theme::h2(ui, "Ajouter les fichiers complémentaires");
                theme::hint(ui, "Choisis un dossier qui contient tes BIOS, clés et fichiers système (BIOS PS1 / PS2 / Dreamcast, keys.txt Wii U, aes_keys.txt 3DS, prod.keys Switch, BIOS DS…) et ton firmware Switch (un .zip « Firmware … » ou un dossier de fichiers .nca). Chaque fichier reconnu est copié dans le bon émulateur. Tu vois la liste avant la copie ; un fichier déjà présent n'est jamais écrasé.\nCes fichiers doivent venir de tes propres consoles : ils ne sont pas fournis.");
                ui.horizontal(|ui| {
                    if theme::primary(ui, "📁 Choisir un dossier…").clicked() {
                        self.later.push(Box::new(|a| {
                            a.call(
                                |be| be.pick_folder("Dossier contenant tes BIOS et clés"),
                                |app, r| {
                                    if let Ok(Value::String(p)) = r {
                                        app.scan_extras(p);
                                    }
                                },
                            )
                        }));
                    }
                    if let Some(fo) = &self.extras.folder {
                        theme::status(ui, fo, Tone::Neutral);
                    }
                });
                if self.extras.folder.is_some() {
                    let todo: Vec<&Value> = self.extras.items.iter().filter(|i| s(i, "status") != "same").collect();
                    if self.extras.items.is_empty() {
                        ui.label(RichText::new("Aucun BIOS ni clé reconnu dans ce dossier.").italics().color(MUTED));
                    } else if todo.is_empty() {
                        ui.label(
                            RichText::new(format!("✓ Tout est déjà en place ({} fichier(s) déjà ajouté(s)).", self.extras.items.len())).italics().color(MUTED),
                        );
                    } else {
                        for it in todo {
                            ui.horizontal(|ui| {
                                let w = ui.available_width();
                                ui.add_sized(vec2(w * 0.32, 24.0), egui::Label::new(format!("{} · {}", s(it, "name"), s(it, "label"))).truncate())
                                    .on_hover_text(s(it, "src"));
                                let st = s(it, "status");
                                let dest = if st == "manual" {
                                    format!("→ {} : {}", s(it, "emulator"), s(it, "how"))
                                } else if !s(it, "emulator").is_empty() {
                                    format!("→ {} : {}", s(it, "emulator"), s(it, "dest"))
                                } else {
                                    format!("→ ajoute d'abord {} dans les réglages", s(it, "wanted"))
                                };
                                ui.add_sized(vec2(w * 0.44, 24.0), egui::Label::new(RichText::new(dest).color(MUTED)).truncate()).on_hover_text(s(it, "dest"));
                                let (tone, label) = match st.as_str() {
                                    "new" => (Tone::Ok, "✓ sera ajouté"),
                                    "same" => (Tone::Neutral, "déjà présent"),
                                    "exists" => (Tone::Warn, "⚠ existe déjà (différent, non écrasé)"),
                                    "no-emulator" => (Tone::Ko, "✗ émulateur absent"),
                                    "manual" => (Tone::Warn, "à installer depuis l'émulateur"),
                                    _ => (Tone::Neutral, ""),
                                };
                                theme::status(ui, label, tone);
                            });
                            let r = ui.available_rect_before_wrap();
                            ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, Color32::from_rgb(0x2a, 0x2e, 0x3a)));
                        }
                    }
                    if self.extras.items.iter().any(|i| s(i, "status") == "new") {
                        let label = if self.extras.busy { "Copie en cours… (un firmware peut prendre une minute)" } else { "Ajouter" };
                        if theme::btn(ui, label, Kind::Primary, false, !self.extras.busy).clicked() {
                            self.later.push(Box::new(|a| a.apply_extras()));
                        }
                    }
                }
            });
        });
    }

    fn apply_extras(&mut self) {
        let Some(folder) = self.extras.folder.clone() else { return };
        self.extras.busy = true;
        let f2 = folder.clone();
        self.call(
            move |be| be.apply_extras(&f2),
            move |app, r| {
                app.extras.busy = false;
                match r {
                    Ok(v) if b(&v, "ok") => {
                        let copied = arr(&v, "copied").len();
                        if copied > 0 {
                            app.toast_for(format!("{copied} fichier(s) ajouté(s)"), ToastKind::Ok, 6.0);
                        }
                        let failed: Vec<String> = arr(&v, "failed").iter().map(|x| format!("{} ({})", s(x, "name"), s(x, "error"))).collect();
                        if !failed.is_empty() {
                            app.toast(format!("Échec : {}", failed.join(", ")), ToastKind::Error);
                        }
                        app.settings.emu_meta_dirty = true;
                        app.scan_extras(folder);
                    }
                    Ok(v) => app.toast(s(&v, "error"), ToastKind::Error),
                    Err(e) => app.toast(e.to_string(), ToastKind::Error),
                }
            },
        );
    }

    // ---------- Déchiffreur Azahar ----------

    pub fn refresh_decrypt(&mut self) {
        self.call(
            |be| be.decrypt_info(),
            |app, r| match r {
                Ok(v) => {
                    app.dec.keys = Some(s(&v, "keys")).filter(|k| !k.is_empty());
                    app.dec.folders = arr(&v, "folders").iter().map(|f| s(f, "path")).filter(|p| !p.is_empty()).collect();
                    if !app.dec.folders.contains(&app.dec.folder) {
                        app.dec.folder = app.dec.folders.first().cloned().unwrap_or_default();
                    }
                }
                Err(e) => {
                    app.dec.folders = app.cfg.rom_folders.iter().map(|f| f.path.clone()).collect();
                    if !app.dec.folders.contains(&app.dec.folder) {
                        app.dec.folder = app.dec.folders.first().cloned().unwrap_or_default();
                    }
                    app.toast(e.to_string(), ToastKind::Error);
                }
            },
        );
    }

    fn run_decrypt(&mut self) {
        let (Some(input), folder) = (self.dec.input.clone(), self.dec.folder.clone()) else { return };
        if self.dec.busy {
            return;
        }
        self.dec.busy = true;
        self.dec.progress = None;
        self.call(
            move |be| be.decrypt(&input, &folder),
            |app, r| {
                app.dec.busy = false;
                app.dec.progress = None;
                match r {
                    Ok(v) if b(&v, "ok") => {
                        let out = s(&v, "output");
                        let msg = if b(&v, "alreadyClear") {
                            format!("Cette ROM n'était pas chiffrée : copiée telle quelle dans {out}")
                        } else {
                            format!("✓ ROM déchiffrée et ajoutée : {out}")
                        };
                        app.toast_for(msg, ToastKind::Ok, 8.0);
                        app.dec.input = None;
                        app.rescan(true);
                    }
                    Ok(v) => app.toast(s(&v, "error"), ToastKind::Error),
                    Err(e) => app.toast(e.to_string(), ToastKind::Error),
                }
            },
        );
    }

    pub fn decrypt_view(&mut self, ui: &mut Ui) {
        tool_header(ui, "decrypt-head", "Déchiffreur Azahar");
        let hovering = ui.input(|i| !i.raw.hovered_files.is_empty());
        egui::ScrollArea::vertical().id_salt("decrypt").auto_shrink([false, false]).show(ui, |ui| {
            theme::panel(ui, |ui| {
                theme::h2(ui, "Déchiffrer une ROM 3DS");
                theme::hint(ui, "Azahar lit les ROMs 3DS déchiffrées. Choisis une ROM chiffrée (.3ds, .cci ou .cxi) : elle est déchiffrée et la copie est rangée directement dans ton dossier de ROMs. Ta ROM d'origine n'est pas modifiée.\nLes clés ne sont pas fournies : il faut ton aes_keys.txt (celui d'Azahar, dans son dossier sysdata).");
                egui::Grid::new("dec-grid").num_columns(2).min_col_width(170.0).spacing(vec2(14.0, 12.0)).show(ui, |ui| {
                    ui.label(RichText::new("ROM à déchiffrer").font(reg(13.0)).color(MUTED));
                    // Zone de dépôt : glisser une ROM ou cliquer pour la choisir
                    let w = ui.available_width().max(200.0);
                    let filled = self.dec.input.is_some();
                    let text = self.dec.input.clone().unwrap_or_else(|| "Glisse une ROM ici ou clique pour la choisir…".into());
                    let galley = ui.painter().layout(text, reg(14.0), TEXT, w - 32.0);
                    let (rect, resp) = ui.allocate_exact_size(vec2(w, galley.size().y + 30.0), Sense::click());
                    let hot = resp.hovered() || hovering;
                    ui.painter().rect_filled(rect, 8, BG);
                    let stroke = Stroke::new(2.0, if hot { ACCENT } else { LINE });
                    if filled {
                        ui.painter().rect_stroke(rect, 8, stroke, egui::StrokeKind::Inside);
                    } else {
                        dashed_rect(ui, rect, stroke);
                    }
                    ui.painter().galley_with_override_text_color(
                        rect.left_top() + vec2(16.0, 15.0),
                        galley,
                        if filled || hot { TEXT } else { MUTED },
                    );
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.later.push(Box::new(|a| {
                            a.call(
                                |be| be.pick_rom3ds(),
                                |app, r| {
                                    if let Ok(Value::String(p)) = r {
                                        app.dec.input = Some(p);
                                    }
                                },
                            )
                        }));
                    }
                    ui.end_row();
                    ui.label(RichText::new("Dossier de destination").font(reg(13.0)).color(MUTED));
                    let cur = if self.dec.folders.is_empty() {
                        "Aucun dossier de ROMs : ajoutes-en un dans les réglages".to_string()
                    } else {
                        self.dec.folder.clone()
                    };
                    egui::ComboBox::from_id_salt("dec-folder").selected_text(cur).width(w - 8.0).show_ui(ui, |ui| {
                        for fo in &self.dec.folders {
                            ui.selectable_value(&mut self.dec.folder, fo.clone(), fo);
                        }
                    });
                    ui.end_row();
                    ui.label(RichText::new("Clés (aes_keys.txt)").font(reg(13.0)).color(MUTED));
                    ui.horizontal(|ui| {
                        match &self.dec.keys {
                            Some(k) => theme::status(ui, format!("✓ {k}"), Tone::Ok).on_hover_text(k),
                            None => theme::status(ui, "✗ aes_keys.txt introuvable", Tone::Ko),
                        };
                        if theme::small(ui, "Choisir…").clicked() {
                            self.later.push(Box::new(|a| {
                                a.call(
                                    |be| be.pick_keys(),
                                    |app, r| {
                                        if let Ok(Value::String(_)) = r {
                                            app.refresh_decrypt();
                                        }
                                    },
                                )
                            }));
                        }
                    });
                    ui.end_row();
                });
                if self.dec.busy {
                    ui.add_space(4.0);
                    let p = self.dec.progress.clone();
                    let ratio = p.as_ref().and_then(|p| f(p, "pct")).map(|x| (x / 100.0) as f32);
                    theme::progress_bar(ui, ratio.or(Some(0.0)), 6.0);
                    let label = match &p {
                        Some(p) if !s(p, "label").is_empty() => s(p, "label"),
                        Some(p) => format!(
                            "Déchiffrement — {} / {} ({} %)",
                            fmt_go(f(p, "done").unwrap_or(0.0)),
                            fmt_go(f(p, "total").unwrap_or(0.0)),
                            f(p, "pct").unwrap_or(0.0).floor()
                        ),
                        None => "Analyse de la ROM…".into(),
                    };
                    ui.label(RichText::new(label).font(reg(11.0)).color(MUTED));
                    ui.add_space(8.0);
                }
                let ready = !self.dec.busy && self.dec.input.is_some() && !self.dec.folder.is_empty() && self.dec.keys.is_some();
                if theme::btn(ui, "🔓 Déchiffrer et ajouter à mes ROMs", Kind::Primary, false, ready).clicked() {
                    self.later.push(Box::new(|a| a.run_decrypt()));
                }
            });
        });
    }
}

/// Bord en pointillés (« border: 2px dashed »).
fn dashed_rect(ui: &Ui, rect: Rect, stroke: Stroke) {
    let r = rect.shrink(1.0);
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom(), r.left_top()];
    for w in pts.windows(2) {
        let shapes = egui::Shape::dashed_line(&[w[0], w[1]], stroke, 6.0, 4.0);
        ui.painter().extend(shapes);
    }
}
