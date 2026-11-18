//! Réglages : fenêtre avec un onglet « Général » (dossiers de ROMs, RetroAchievements, sauvegardes,
//! base de jaquettes, émulateurs fournis, détection) et un onglet par émulateur (exécutable, arguments,
//! consoles, émulateur par défaut, fichiers requis manquants, import des réglages d'un autre émulateur).

use crate::app::{App, ImportUi, ToastKind};
use crate::dialogs::{win_frame, ConfirmDlg, ConfirmFor};
use crate::model::*;
use crate::theme::{self, *};
use eframe::egui::{self, pos2, vec2, Color32, Id, Margin, Rect, RichText, Sense, Stroke, Ui};
use serde_json::{json, Value};
use std::collections::HashMap;

/// Un onglet par émulateur : les entrées qui partagent le même exécutable (cœurs RetroArch) sont regroupées.
pub fn emu_groups(cfg: &Config) -> Vec<Vec<Emulator>> {
    let mut keys: Vec<String> = vec![];
    let mut map: HashMap<String, Vec<Emulator>> = HashMap::new();
    for e in &cfg.emulators {
        let k = if e.exe.is_empty() { e.id.clone() } else { e.exe.to_lowercase() };
        if !map.contains_key(&k) {
            keys.push(k.clone());
        }
        map.entry(k).or_default().push(e.clone());
    }
    keys.into_iter().filter_map(|k| map.remove(&k)).collect()
}

pub fn group_label(g: &[Emulator]) -> String {
    let n = if g.len() > 1 {
        let name = &g[0].name;
        match name.rfind(" (") {
            Some(i) if name.ends_with(')') => name[..i].to_string(),
            _ => name.clone(),
        }
    } else {
        g[0].name.clone()
    };
    if n.is_empty() {
        "Sans nom".into()
    } else {
        n
    }
}

/// Installation du catalogue qui contient cet émulateur (son exécutable est dans le dossier installé).
pub fn installed_entry_for(cfg: &Config, emu: &Emulator) -> Option<(String, Installed)> {
    let exe = emu.exe.to_lowercase();
    cfg.installed.iter().find(|(_, i)| !i.dir.is_empty() && exe.starts_with(&i.dir.to_lowercase())).cloned()
}

fn progress_label(p: &Value) -> String {
    match f(p, "total") {
        Some(t) if t > 0.0 => format!("{} — {} / {}", s(p, "phase"), fmt_mo(f(p, "done").unwrap_or(0.0)), fmt_mo(t)),
        _ => s(p, "phase"),
    }
}

fn status_line(ui: &mut Ui, msg: &Option<(String, Tone)>) {
    if let Some((t, tone)) = msg {
        theme::status(ui, t, *tone);
    }
}

fn system_combo(ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, value: &mut String) -> bool {
    let cur = if value == "auto" || value.is_empty() { "Console : automatique".to_string() } else { system_name(value) };
    let before = value.clone();
    egui::ComboBox::from_id_salt(id).selected_text(cur).width(190.0).show_ui(ui, |ui| {
        ui.selectable_value(value, "auto".to_string(), "Console : automatique");
        for s in lr_base::systems::SYSTEMS {
            ui.selectable_value(value, s.id.to_string(), s.name);
        }
    });
    *value != before
}

impl App {
    pub fn refresh_settings(&mut self) {
        self.refresh_covers_info();
        self.refresh_retro();
        self.refresh_folders();
        self.check_updates(false);
        self.settings.emu_meta_dirty = true;
    }

    fn refresh_covers_info(&mut self) {
        self.call(
            |be| be.covers_info(),
            |app, r| {
                if let Ok(v) = r {
                    if !b(&v, "running") && !app.settings.covers_busy {
                        let (built, total) = (f(&v, "built").unwrap_or(0.0), f(&v, "total").unwrap_or(20.0));
                        app.settings.covers_msg = Some(if built > 0.0 {
                            (format!("{built}/{total} consoles téléchargées."), if built >= total { Tone::Ok } else { Tone::Neutral })
                        } else {
                            ("Pas encore téléchargée.".into(), Tone::Neutral)
                        });
                    }
                    app.settings.covers_busy = b(&v, "running") || app.settings.covers_busy;
                    app.settings.covers = v;
                }
            },
        );
    }

    fn refresh_retro(&mut self) {
        self.call(
            |be| be.ra_status(),
            |app, r| {
                if let Ok(v) = r {
                    app.settings.ra_user = s(&v, "user");
                    app.settings.ra_key.clear();
                    app.settings.ra_has_key = b(&v, "hasKey");
                }
                app.call(
                    |be| be.ra_connect_status(),
                    |app, r| match r {
                        Ok(v) => app.set_ra_connect(v),
                        Err(e) => app.settings.ra_c_msg = Some((e.to_string(), Tone::Ko)),
                    },
                );
            },
        );
    }

    fn set_ra_connect(&mut self, v: Value) {
        if !b(&v, "connected") && self.settings.ra_c_user.is_empty() {
            let u = s(&v, "user");
            self.settings.ra_c_user = if u.is_empty() { self.settings.ra_user.clone() } else { u };
        }
        self.settings.ra_connect = v;
    }

    pub fn refresh_folders(&mut self) {
        let paths: Vec<String> = self.cfg.rom_folders.iter().map(|f| f.path.clone()).collect();
        self.call(
            move |be| be.exists(paths),
            |app, r| {
                if let Ok(Value::Array(a)) = r {
                    app.settings.folder_exists = a.iter().map(|x| x.as_bool().unwrap_or(false)).collect();
                }
            },
        );
    }

    fn refresh_emu_meta(&mut self) {
        self.settings.emu_meta_dirty = false;
        let groups = emu_groups(&self.cfg);
        let ids: Vec<String> = groups.iter().map(|g| g[0].id.clone()).collect();
        let exes: Vec<String> = groups.iter().map(|g| g[0].exe.clone()).collect();
        let (ids2, ids3) = (ids.clone(), ids.clone());
        self.call(
            move |be| be.exists(exes),
            move |app, r| {
                if let Ok(Value::Array(a)) = r {
                    app.settings.emu_exists = ids.iter().cloned().zip(a.iter().map(|x| x.as_bool().unwrap_or(false))).collect();
                }
            },
        );
        self.call(
            move |be| be.missing_deps(ids2),
            |app, r| {
                if let Ok(Value::Object(m)) = r {
                    app.settings.emu_deps = m.into_iter().map(|(k, v)| (k, v.as_array().cloned().unwrap_or_default())).collect();
                }
            },
        );
        self.call(
            move |be| be.can_import(ids3),
            |app, r| {
                if let Ok(Value::Object(m)) = r {
                    app.settings.emu_can_import = m.into_iter().map(|(k, v)| (k, v.as_bool().unwrap_or(!v.is_null()))).collect();
                }
            },
        );
    }

    pub fn check_updates(&mut self, force: bool) {
        let ids: Vec<String> = self.cfg.installed.iter().map(|(k, _)| k.clone()).collect();
        if force {
            for id in &ids {
                self.installs.updates.remove(id);
            }
        }
        if ids.is_empty() {
            return;
        }
        self.call(
            move |be| be.check_updates(force),
            |app, r| {
                if let Ok(Value::Object(u)) = r {
                    app.installs.updates.extend(u);
                }
            },
        );
    }

    /// Émulateurs à installer ou à mettre à jour (« Tout installer »).
    fn pending_installs(&self) -> Vec<String> {
        self.catalog
            .iter()
            .map(|c| s(c, "id"))
            .filter(|id| {
                self.cfg.installed(id).is_none()
                    || self.installs.updates.get(id).is_some_and(|u| u.get("latest").is_some_and(|l| !l.is_null()) && !b(u, "upToDate"))
            })
            .collect()
    }

    pub fn install_one(&mut self, id: String) {
        if self.installs.busy.contains(&id) {
            return;
        }
        let name = self.catalog.iter().find(|c| s(c, "id") == id).map(|c| s(c, "name")).unwrap_or_else(|| id.clone());
        self.installs.busy.insert(id.clone());
        self.installs.progress.remove(&id);
        let id2 = id.clone();
        self.call(
            move |be| be.install(&id2),
            move |app, r| {
                app.installs.busy.remove(&id);
                match r {
                    Ok(v) if b(&v, "ok") => {
                        let version = s(&v, "version");
                        app.installs.updates.insert(id.clone(), json!({ "latest": { "version": version }, "upToDate": true }));
                        let added: Vec<String> = arr(&v, "added").iter().map(|e| s(e, "name")).collect();
                        let what = if added.is_empty() { " (mis à jour)".to_string() } else { format!(" : {}", added.join(", ")) };
                        app.toast_for(format!("{name} {version} installé{what}"), ToastKind::Ok, 6.0);
                        app.ra_toast(v.get("ra"));
                        app.settings.emu_meta_dirty = true;
                    }
                    Ok(v) => app.toast(format!("{name} : {}", s(&v, "error")), ToastKind::Error),
                    Err(e) => app.toast(format!("{name} : {e}"), ToastKind::Error),
                }
            },
        );
    }

    /// « Tout installer » : un émulateur à la fois.
    pub fn tick_installs(&mut self) {
        if self.installs.busy.is_empty() && !self.installs.queue.is_empty() {
            let id = self.installs.queue.remove(0);
            self.install_one(id);
        }
    }

    pub fn remove_emulator_group(&mut self, ids: Vec<String>, installed_id: Option<String>, label: String, delete_files: bool) {
        self.call(
            move |be| be.remove_emulator_all(ids, installed_id, delete_files),
            move |app, r| match r {
                Ok(v) => {
                    app.settings.tab = "general".into();
                    app.settings.emu_meta_dirty = true;
                    let fe = s(&v, "filesError");
                    if fe.is_empty() {
                        app.toast(format!("{label} supprimé"), ToastKind::Ok);
                    } else {
                        app.toast(format!("{label} retiré, mais fichiers non supprimés : {fe}"), ToastKind::Error);
                    }
                }
                Err(e) => app.toast(e.to_string(), ToastKind::Error),
            },
        );
    }

    // ---------- Import des réglages d'un autre émulateur ----------

    fn start_import(&mut self, target_id: String, source_dir: String) {
        let (t, sd) = (target_id.clone(), source_dir.clone());
        self.call(
            move |be| be.plan_import(&t, &sd),
            move |app, r| {
                let plan = match r {
                    Ok(v) => v,
                    Err(e) => return app.toast(e.to_string(), ToastKind::Error),
                };
                if !b(&plan, "ok") {
                    app.settings.import_ui = None;
                    return app.toast_for(s(&plan, "error"), ToastKind::Error, 9.0);
                }
                app.settings.tab = target_id.clone();
                let use_ = arr(&plan, "items")
                    .iter()
                    .map(|i| {
                        let files = i.get("files").cloned().unwrap_or(Value::Null);
                        (s(i, "id"), f(&files, "new").unwrap_or(0.0) + f(&files, "diff").unwrap_or(0.0) > 0.0)
                    })
                    .collect();
                app.settings.import_ui = Some(ImportUi { target_id, source_dir, plan, use_, replace: HashMap::new() });
            },
        );
    }

    fn run_import(&mut self) {
        let Some(ui) = &self.settings.import_ui else { return };
        let ids: Vec<String> = arr(&ui.plan, "items").iter().map(|i| s(i, "id")).filter(|id| ui.use_.get(id).copied().unwrap_or(false)).collect();
        let replace: Vec<String> = ids.iter().filter(|id| ui.replace.get(*id).copied().unwrap_or(false)).cloned().collect();
        let (t, sd) = (ui.target_id.clone(), ui.source_dir.clone());
        self.call(
            move |be| be.apply_import(&t, &sd, ids, replace),
            |app, r| {
                let r = match r {
                    Ok(v) => v,
                    Err(e) => return app.toast(e.to_string(), ToastKind::Error),
                };
                if !b(&r, "ok") {
                    return app.toast_for(s(&r, "error"), ToastKind::Error, 9.0);
                }
                app.settings.import_ui = None;
                let n = |k: &str| f(&r, k).unwrap_or(0.0);
                let mut msg = format!("{} fichier(s) importé(s)", n("copied"));
                if n("replaced") > 0.0 {
                    msg += &format!(", {} remplacé(s) (anciens gardés en .bak-launcher)", n("replaced"));
                }
                if n("skipped") > 0.0 {
                    msg += &format!(", {} ignoré(s)", n("skipped"));
                }
                let failed: Vec<String> = arr(&r, "failed").iter().map(|x| s(x, "file")).collect();
                if failed.is_empty() {
                    app.toast_for(msg, ToastKind::Ok, 9.0);
                } else {
                    app.toast_for(format!("{msg} · échecs : {}", failed.join(", ")), ToastKind::Error, 9.0);
                }
            },
        );
    }

    /// Émulateur déjà installé par le launcher : pas de doublon, ses réglages vont dans l'installé.
    fn import_if_installed(&mut self, id: String, refresh: bool) {
        self.call(
            move |be| be.import_if_installed(&id),
            move |app, r| {
                let v = match r {
                    Ok(v) => v,
                    Err(e) => return app.toast(e.to_string(), ToastKind::Error),
                };
                let res = v.get("result").cloned().unwrap_or(Value::Null);
                if res.is_null() {
                    if refresh {
                        app.settings.emu_meta_dirty = true;
                    }
                    return;
                }
                let into = res.get("into").cloned().unwrap_or(Value::Null);
                app.settings.tab = s(&into, "id");
                app.toast_for(
                    format!("{} est déjà installé par le launcher : tes réglages y ont été importés (pas de doublon). Aperçu de l'import de ses réglages et sauvegardes ci-dessous.", s(&into, "name")),
                    ToastKind::Ok,
                    9.0,
                );
                app.settings.emu_meta_dirty = true;
                let from = s(&res, "fromDir");
                if !from.is_empty() {
                    app.start_import(s(&into, "id"), from);
                }
            },
        );
    }

    // ---------- Fenêtre ----------

    pub fn settings_window(&mut self, ctx: &egui::Context) {
        if self.settings.emu_meta_dirty {
            self.refresh_emu_meta();
        }
        let screen = ctx.content_rect();
        let size = vec2((screen.width() * 0.94).min(980.0), (screen.height() * 0.92).min(780.0));
        egui::Modal::new(Id::unique("settings")).frame(win_frame()).backdrop_color(Color32::from_black_alpha(140)).show(ctx, |ui| {
            ui.set_width(size.x);
            ui.set_max_width(size.x);
            ui.set_height(size.y);
            ui.spacing_mut().item_spacing.y = 0.0;
            // En-tête
            egui::Frame::new().fill(BG2).corner_radius(egui::CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 }).inner_margin(Margin::symmetric(20, 14)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Réglages").font(bold(18.0)).color(TEXT));
                    theme::right_to_left(ui, |ui| {
                        if theme::button(ui, "✕ Fermer").clicked() {
                            self.later.push(Box::new(|a| a.end_settings()));
                        }
                    });
                });
            });
            self.tabs(ui);
            egui::ScrollArea::vertical().id_salt(("settings-body", self.settings.tab.clone())).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                if self.settings.tab == "general" {
                    self.general_pane(ui);
                } else {
                    self.emu_pane(ui);
                }
                ui.add_space(20.0);
            });
        });
    }

    fn tabs(&mut self, ui: &mut Ui) {
        let groups = emu_groups(&self.cfg);
        if self.settings.tab != "general" && !groups.iter().any(|g| g.iter().any(|e| e.id == self.settings.tab)) {
            self.settings.tab = "general".into();
        }
        egui::Frame::new().fill(BG2).inner_margin(Margin { left: 14, right: 14, top: 8, bottom: 0 }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            egui::ScrollArea::horizontal().id_salt("settings-tabs").auto_shrink([false, true]).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if tab(ui, "⚙ Général", None, self.settings.tab == "general").clicked() {
                        self.settings.tab = "general".into();
                    }
                    for g in &groups {
                        let id = &g[0].id;
                        let found = self.settings.emu_exists.get(id).copied().unwrap_or(true);
                        let deps = self.settings.emu_deps.get(id).map(|d| !d.is_empty()).unwrap_or(false);
                        let dot = if !found { DANGER } else if deps { WARN } else { OK };
                        let active = g.iter().any(|e| e.id == self.settings.tab);
                        let r = tab(ui, &group_label(g), Some(dot), active);
                        let r = if deps { r.on_hover_text("Fichiers requis manquants") } else { r };
                        if r.clicked() {
                            self.settings.tab = id.clone();
                        }
                    }
                });
            });
        });
        let r = ui.min_rect();
        ui.painter().line_segment([pos2(r.left(), r.bottom()), pos2(r.right(), r.bottom())], Stroke::new(1.0, LINE));
    }

    fn general_pane(&mut self, ui: &mut Ui) {
        self.folders_panel(ui);
        self.retro_panel(ui);
        self.saves_panel(ui);
        self.covers_panel(ui);
        self.catalog_panel(ui);
        theme::panel(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.add(egui::Label::new(RichText::new("Ajouter des émulateurs / copier les paramètres d'un émulateur déjà existant").font(semi(16.0)).color(TEXT)).wrap());
            });
            ui.horizontal(|ui| {
                if theme::primary(ui, "🔍 Détecter dans un dossier…").clicked() {
                    self.later.push(Box::new(|a| a.detect()));
                }
                if theme::button(ui, "+ Ajouter manuellement").clicked() {
                    self.later.push(Box::new(|a| {
                        a.call(
                            |be| be.new_emulator(),
                            |app, r| match r {
                                Ok(v) => {
                                    app.settings.tab = v.get("emulator").map(|e| s(e, "id")).unwrap_or_default();
                                    app.settings.emu_meta_dirty = true;
                                }
                                Err(e) => app.toast(e.to_string(), ToastKind::Error),
                            },
                        )
                    }));
                }
            });
            theme::hint(ui, "Choisis le dossier qui contient tous tes émulateurs : RetroArch (avec ses cœurs), Dolphin, PCSX2, DuckStation, PPSSPP, Cemu, Ryujinx, Azahar, melonDS, mGBA… sont reconnus automatiquement. Chaque émulateur obtient son propre onglet.");
        });
        ui.add_space(14.0);
        ui.horizontal(|ui| {
            ui.add_space(24.0);
            ui.add(egui::Label::new(RichText::new(format!("Configuration enregistrée dans : {}", self.config_path)).font(reg(12.0)).color(MUTED)).selectable(true));
        });
    }

    fn detect(&mut self) {
        self.call(
            |be| {
                let p = be.pick_folder("Choisir le dossier qui contient tes émulateurs")?;
                match p.as_str() {
                    Some(p) => be.detect_emulators(p),
                    None => Ok(Value::Null),
                }
            },
            |app, r| {
                let v = match r {
                    Ok(Value::Null) => return,
                    Ok(v) => v,
                    Err(e) => return app.toast(e.to_string(), ToastKind::Error),
                };
                app.ra_toast(v.get("ra"));
                let added = arr(&v, "added");
                let merged = arr(&v, "merged");
                if let Some(a) = added.first() {
                    app.settings.tab = s(a, "id");
                } else if let Some(m) = merged.first() {
                    app.settings.tab = s(m, "intoId");
                }
                let mut parts = vec![];
                if !added.is_empty() {
                    let names: Vec<String> = added.iter().map(|e| s(e, "name")).collect();
                    parts.push(format!("{} émulateur(s) ajouté(s) : {}", added.len(), names.join(", ")));
                }
                if !merged.is_empty() {
                    let names: Vec<String> = merged.iter().map(|m| s(m, "into")).collect();
                    parts.push(format!("déjà installé par le launcher (réglages importés, pas de doublon) : {}", names.join(", ")));
                }
                if parts.is_empty() {
                    app.toast_for("Aucun nouvel émulateur reconnu dans ce dossier.", ToastKind::Info, 7.0);
                } else {
                    app.toast_for(parts.join(" · "), ToastKind::Ok, 7.0);
                }
                app.settings.emu_meta_dirty = true;
                if let Some(m) = merged.iter().find(|m| !s(m, "fromDir").is_empty()) {
                    app.start_import(s(m, "intoId"), s(m, "fromDir"));
                }
            },
        );
    }

    fn folders_panel(&mut self, ui: &mut Ui) {
        theme::panel(ui, |ui| {
            ui.horizontal(|ui| {
                theme::h2(ui, "Dossiers de ROMs");
                theme::right_to_left(ui, |ui| {
                    if theme::primary(ui, "+ Ajouter un dossier").clicked() {
                        self.later.push(Box::new(|a| {
                            a.call(
                                |be| be.pick_folder("Choisir un dossier de ROMs"),
                                |app, r| {
                                    let Ok(Value::String(p)) = r else { return };
                                    let mut folders = app.cfg.rom_folders.clone();
                                    if folders.iter().any(|f| f.path.to_lowercase() == p.to_lowercase()) {
                                        return app.toast("Ce dossier est déjà dans la liste.", ToastKind::Info);
                                    }
                                    folders.push(RomFolder { path: p, system: "auto".into() });
                                    app.save_folders(folders);
                                },
                            )
                        }));
                    }
                });
            });
            theme::hint(ui, "La console est reconnue grâce à l'extension (.sfc, .gba, .nds…) ou au nom du dossier (ex : ROMs\\PS2\\). Pour les formats partagés comme .iso ou .zip, range-les dans un dossier nommé d'après la console ou force la console du dossier ci-dessous.");
            let folders = self.cfg.rom_folders.clone();
            if folders.is_empty() {
                ui.label(RichText::new("Aucun dossier pour le moment.").italics().color(MUTED));
            }
            for (i, fo) in folders.iter().enumerate() {
                let r = ui.available_rect_before_wrap();
                ui.painter().line_segment([r.left_top(), r.right_top()], Stroke::new(1.0, LINE));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    let exists = self.settings.folder_exists.get(i).copied().unwrap_or(true);
                    let mut sys = if fo.system.is_empty() { "auto".to_string() } else { fo.system.clone() };
                    let right_w = 300.0;
                    let text = format!("{}{}", if exists { "📁 " } else { "⚠ " }, fo.path);
                    ui.add_sized(
                        vec2((ui.available_width() - right_w).max(80.0), 30.0),
                        egui::Label::new(RichText::new(text).color(if exists { TEXT } else { DANGER })).truncate().halign(egui::Align::Min),
                    )
                    .on_hover_text(&fo.path);
                    theme::right_to_left(ui, |ui| {
                        if theme::btn(ui, "Retirer", Kind::Danger, true, true).clicked() {
                            let mut list = folders.clone();
                            list.remove(i);
                            self.later.push(Box::new(move |a| a.save_folders(list)));
                        }
                        if system_combo(ui, ("folder-sys", i), &mut sys) {
                            let mut list = folders.clone();
                            list[i].system = sys;
                            self.later.push(Box::new(move |a| a.save_folders(list)));
                        }
                    });
                });
            }
        });
    }

    fn save_folders(&mut self, folders: Vec<RomFolder>) {
        let v = json!({ "romFolders": folders });
        self.call(
            move |be| be.save_config(v),
            |app, r| {
                if let Err(e) = r {
                    app.toast(e.to_string(), ToastKind::Error);
                }
                app.reload_config();
                app.refresh_folders();
            },
        );
    }

    fn retro_panel(&mut self, ui: &mut Ui) {
        theme::panel(ui, |ui| {
            theme::h2(ui, "RetroAchievements");
            theme::hint(ui, "Affiche les succès d'un jeu dans sa page. Les succès se débloquent dans l'émulateur (connecte-les plus bas). Compte gratuit sur retroachievements.org ; ta clé API est dans Réglages → Clés sur le site. Elle reste sur ton ordinateur.");
            ui.horizontal_wrapped(|ui| {
                theme::text_input(ui, &mut self.settings.ra_user, "Pseudo", 190.0);
                let ph = if self.settings.ra_has_key { "•••••• (enregistrée, laisse vide pour la garder)" } else { "Clé API" };
                theme::password_input(ui, &mut self.settings.ra_key, ph, 300.0);
                if theme::primary(ui, "Enregistrer").clicked() {
                    self.settings.ra_msg = Some(("Vérification…".into(), Tone::Neutral));
                    let (u, k) = (self.settings.ra_user.clone(), self.settings.ra_key.clone());
                    self.later.push(Box::new(move |a| {
                        a.call(
                            move |be| be.ra_save(&u, &k),
                            |app, r| {
                                app.refresh_retro();
                                app.ra_cache.clear();
                                app.settings.ra_msg = Some(match r {
                                    Ok(v) if b(&v, "cleared") => ("Compte retiré.".into(), Tone::Ok),
                                    Ok(v) if b(&v, "ok") => (format!("✓ Connecté : {}", s(&v, "user")), Tone::Ok),
                                    Ok(v) => (format!("✗ {}", s(&v, "error")), Tone::Ko),
                                    Err(e) => (format!("✗ {e}"), Tone::Ko),
                                });
                            },
                        )
                    }));
                }
                status_line(ui, &self.settings.ra_msg);
            });
            ui.add_space(10.0);
            ui.label(RichText::new("Connecter les émulateurs").font(semi(14.0)).color(TEXT));
            theme::hint(ui, "Connecte ton compte une fois ici : il est connecté dans tous tes émulateurs compatibles (RetroArch, DuckStation, PCSX2, Dolphin, PPSSPP, Flycast), et dans ceux que tu ajoutes ensuite. Ton mot de passe sert seulement à obtenir un jeton de connexion auprès de RetroAchievements : il n'est jamais enregistré.");
            let connected = b(&self.settings.ra_connect, "connected");
            if connected {
                ui.horizontal(|ui| {
                    ui.label(format!("Connecté en tant que {}", s(&self.settings.ra_connect, "user")));
                    if theme::button(ui, "Déconnecter").clicked() {
                        self.later.push(Box::new(|a| {
                            a.call(
                                |be| be.ra_disconnect(),
                                |app, _| {
                                    app.call(|be| be.ra_connect_status(), |app, r| {
                                        if let Ok(v) = r {
                                            app.set_ra_connect(v);
                                        }
                                    });
                                    app.toast_for("Compte retiré du launcher. Les émulateurs restent connectés : déconnecte-les dans leurs réglages si besoin.", ToastKind::Info, 8.0);
                                },
                            )
                        }));
                    }
                });
                ui.horizontal_wrapped(|ui| {
                    for e in arr(&self.settings.ra_connect, "emulators") {
                        let (tone, label) = match s(e, "status").as_str() {
                            "connected" | "already" => (Tone::Ok, "✓ connecté".to_string()),
                            "noconfig" => (Tone::Neutral, "sera connecté après sa 1re ouverture".to_string()),
                            "running" => (Tone::Warn, "ouvert : sera connecté une fois fermé".to_string()),
                            "error" => (Tone::Ko, "✗ erreur".to_string()),
                            other => (Tone::Neutral, other.to_string()),
                        };
                        let r = egui::Frame::new().fill(BG3).corner_radius(8).inner_margin(Margin::symmetric(10, 6)).show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new(s(e, "name")).font(semi(13.0)).color(TEXT));
                                theme::status(ui, label, tone);
                            });
                        });
                        let err = s(e, "error");
                        if !err.is_empty() {
                            r.response.on_hover_text(err);
                        }
                    }
                });
            } else {
                ui.horizontal_wrapped(|ui| {
                    theme::text_input(ui, &mut self.settings.ra_c_user, "Pseudo", 190.0);
                    let r = theme::password_input(ui, &mut self.settings.ra_c_pass, "Mot de passe", 190.0);
                    let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if theme::primary(ui, "Connecter").clicked() || enter {
                        self.settings.ra_c_msg = Some(("Connexion…".into(), Tone::Neutral));
                        let u = self.settings.ra_c_user.clone();
                        // le mot de passe ne reste pas dans la page
                        let p = std::mem::take(&mut self.settings.ra_c_pass);
                        self.later.push(Box::new(move |a| {
                            a.call(
                                move |be| be.ra_connect(&u, &p),
                                |app, r| {
                                    let v = match r {
                                        Ok(v) => v,
                                        Err(e) => return app.settings.ra_c_msg = Some((format!("✗ {e}"), Tone::Ko)),
                                    };
                                    if !b(&v, "ok") {
                                        app.settings.ra_c_msg = Some((format!("✗ {}", s(&v, "error")), Tone::Ko));
                                        return;
                                    }
                                    app.settings.ra_c_msg = None;
                                    let user = s(&v, "user");
                                    let emus = v.get("emulators").cloned().unwrap_or(json!([]));
                                    let n = emus
                                        .as_array()
                                        .map(|a| a.iter().filter(|e| matches!(s(e, "status").as_str(), "connected" | "already")).count())
                                        .unwrap_or(0);
                                    app.set_ra_connect(json!({ "connected": true, "user": user, "emulators": emus }));
                                    app.toast_for(format!("RetroAchievements : {user} connecté dans {n} émulateur{}.", plural(n)), ToastKind::Ok, 6.0);
                                },
                            )
                        }));
                    }
                    status_line(ui, &self.settings.ra_c_msg);
                });
            }
        });
    }

    fn saves_panel(&mut self, ui: &mut Ui) {
        theme::panel(ui, |ui| {
            ui.horizontal(|ui| {
                theme::h2(ui, "Sauvegardes");
                theme::right_to_left(ui, |ui| {
                    let busy = self.settings.saves_busy;
                    if theme::btn(ui, "⬇ Importer", Kind::Normal, false, !busy).clicked() {
                        self.later.push(Box::new(|a| a.run_saves(false)));
                    }
                    if theme::btn(ui, "⬆ Exporter", Kind::Primary, false, !busy).clicked() {
                        self.later.push(Box::new(|a| a.run_saves(true)));
                    }
                });
            });
            theme::hint(ui, "Exporter crée un zip des sauvegardes de tous tes jeux, rangées en Saves\\console\\jeu\\sauvegarde ; le launcher te demande où l'enregistrer. Importer remet les sauvegardes d'un export dans le bon jeu, ou range seule une sauvegarde (ex : Zelda.srm) dans le jeu du même nom. Une sauvegarde déjà présente et différente est gardée à côté en « .bak-launcher ». Pour les jeux Wii, PSP, 3DS et Wii U, la ROM doit être lisible (Wii U : jeu décompressé). Les cartes mémoire partagées (PS1, PS2, GameCube, Dreamcast) vont dans « (Cartes mémoire) ».");
            status_line(ui, &self.settings.saves_msg);
        });
    }

    fn run_saves(&mut self, export: bool) {
        self.settings.saves_busy = true;
        self.settings.saves_msg = Some(("En cours…".into(), Tone::Neutral));
        self.call(
            move |be| if export { be.export_saves() } else { be.import_saves() },
            move |app, r| {
                app.settings.saves_busy = false;
                let r = match r {
                    Ok(v) => v,
                    Err(e) => return app.settings.saves_msg = Some((format!("✗ {e}"), Tone::Ko)),
                };
                if b(&r, "canceled") {
                    app.settings.saves_msg = None;
                    return;
                }
                if !b(&r, "ok") {
                    app.settings.saves_msg = Some((format!("✗ {}", s(&r, "error")), Tone::Ko));
                    return;
                }
                let n = |k: &str| f(&r, k).unwrap_or(0.0) as usize;
                let text = if export {
                    let (files, games) = (n("files"), n("games"));
                    format!(
                        "✓ {files} fichier{} exporté{} ({games} jeu{}) dans {}",
                        plural(files),
                        plural(files),
                        if games > 1 { "x" } else { "" },
                        s(&r, "file")
                    )
                } else {
                    let (placed, replaced, same) = (n("placed"), n("replaced"), n("same"));
                    let skipped = arr(&r, "skipped");
                    let mut parts = vec![format!("{} importé{}", placed + replaced, plural(placed + replaced))];
                    if replaced > 0 {
                        parts.push(format!("{replaced} remplacé{} (ancien gardé en .bak-launcher)", plural(replaced)));
                    }
                    if same > 0 {
                        parts.push(format!("{same} déjà identique{}", plural(same)));
                    }
                    if !skipped.is_empty() {
                        let first: Vec<String> = skipped.iter().take(3).map(|x| format!("{} ({})", s(x, "name"), s(x, "reason"))).collect();
                        parts.push(format!(
                            "{} ignoré{} : {}{}",
                            skipped.len(),
                            plural(skipped.len()),
                            first.join(" ; "),
                            if skipped.len() > 3 { "…" } else { "" }
                        ));
                    }
                    let bad = !skipped.is_empty() && placed == 0 && replaced == 0;
                    format!("{}{}", if bad { "✗ " } else { "✓ " }, parts.join(" · "))
                };
                let tone = if text.starts_with('✗') { Tone::Ko } else { Tone::Ok };
                app.settings.saves_msg = Some((text, tone));
            },
        );
    }

    fn covers_panel(&mut self, ui: &mut Ui) {
        theme::panel(ui, |ui| {
            ui.horizontal(|ui| {
                theme::h2(ui, "Base de jaquettes");
                theme::right_to_left(ui, |ui| {
                    let built = f(&self.settings.covers, "built").unwrap_or(0.0) > 0.0;
                    let label = if built { "⟳ Mettre à jour" } else { "⬇ Télécharger" };
                    if theme::btn(ui, label, Kind::Primary, false, !self.settings.covers_busy).clicked() {
                        self.later.push(Box::new(|a| a.build_covers()));
                    }
                });
            });
            theme::hint(ui, "Les jaquettes des ~40 000 jeux les plus courants (environ 1,7 Go), utilisées quand un jeu n'a pas de jaquette à lui. Le téléchargement reprend où il s'était arrêté ; le relancer plus tard met la base à jour.");
            status_line(ui, &self.settings.covers_msg);
        });
    }

    fn build_covers(&mut self) {
        self.settings.covers_busy = true;
        self.settings.covers_msg = Some(("Démarrage…".into(), Tone::Neutral));
        self.call(
            |be| be.build_covers(),
            |app, r| {
                app.settings.covers_busy = false;
                app.settings.covers_msg = Some(match &r {
                    Ok(v) if b(v, "ok") => (format!("✓ Base de jaquettes prête ({} consoles).", s(v, "built")), Tone::Ok),
                    Ok(v) => (format!("✗ {}", s(v, "error")), Tone::Ko),
                    Err(e) => (format!("✗ {e}"), Tone::Ko),
                });
                if let Ok(v) = &r {
                    if let Some(bu) = v.get("built") {
                        if let Some(o) = app.settings.covers.as_object_mut() {
                            o.insert("built".into(), bu.clone());
                        }
                    }
                }
                app.rescan(true);
            },
        );
    }

    fn catalog_panel(&mut self, ui: &mut Ui) {
        let pending = self.pending_installs();
        let missing = pending.iter().filter(|id| self.cfg.installed(id).is_none()).count();
        theme::panel(ui, |ui| {
            ui.horizontal(|ui| {
                theme::h2(ui, "Émulateurs fournis");
                theme::right_to_left(ui, |ui| {
                    if !pending.is_empty() && self.installs.busy.is_empty() && self.installs.queue.is_empty() {
                        let label = if missing > 0 { "⬇ Tout installer".to_string() } else { format!("⬇ Tout mettre à jour ({})", pending.len()) };
                        if theme::primary(ui, label).clicked() {
                            let todo = pending.clone();
                            self.later.push(Box::new(move |a| {
                                a.toast(format!("Installation / mise à jour de {} émulateur(s), un par un…", todo.len()), ToastKind::Info);
                                a.installs.queue = todo;
                            }));
                        }
                    }
                });
            });
            theme::hint(ui, "Clique sur « Installer » : le launcher télécharge la dernière version depuis le site officiel, l'installe en mode portable et la configure toute seule. Une mise à jour garde tes réglages et tes sauvegardes. Tout installer occupe environ 1,3 Go.\n⚠ Les BIOS, les clés et les jeux ne sont pas fournis : ils doivent venir de tes propres consoles.");
            ui.horizontal(|ui| {
                ui.label(RichText::new("Dossier d'installation :").font(reg(13.0)).color(MUTED));
                egui::Frame::new().fill(BG3).corner_radius(4).inner_margin(Margin::symmetric(5, 1)).show(ui, |ui| {
                    ui.add(egui::Label::new(RichText::new(&self.cfg.install_root).font(reg(12.0)).color(TEXT)).selectable(true).truncate());
                });
                if theme::small(ui, "Changer…").clicked() {
                    self.later.push(Box::new(|a| {
                        a.call(
                            |be| match be.pick_folder("Où installer les émulateurs ?")? {
                                Value::String(p) => be.save_config(json!({ "installRoot": p })),
                                _ => Ok(Value::Null),
                            },
                            |app, r| {
                                if let Err(e) = r {
                                    app.toast(e.to_string(), ToastKind::Error);
                                }
                            },
                        )
                    }));
                }
            });
            ui.add_space(8.0);
            if self.catalog.is_empty() {
                muted(ui, "Catalogue indisponible pour l'instant.", 13.0);
            }
            let w = ui.available_width();
            let cols = (((w + 10.0) / 300.0).floor() as usize).max(1);
            let cw = (w - 10.0 * (cols as f32 - 1.0)) / cols as f32;
            let catalog = self.catalog.clone();
            for row in catalog.chunks(cols) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for c in row {
                        ui.vertical(|ui| {
                            ui.set_width(cw);
                            self.catalog_card(ui, c);
                        });
                    }
                });
                ui.add_space(2.0);
            }
        });
    }

    fn catalog_card(&mut self, ui: &mut Ui, c: &Value) {
        let id = s(c, "id");
        let inst = self.cfg.installed(&id).cloned();
        let busy = self.installs.busy.contains(&id) || self.installs.queue.contains(&id);
        let p = self.installs.progress.get(&id).cloned();
        let u = self.installs.updates.get(&id).cloned();
        egui::Frame::new().fill(BG).stroke(Stroke::new(1.0, LINE)).corner_radius(8).inner_margin(Margin::symmetric(14, 12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 8.0;
            let mut action: Option<(&str, Kind, bool)> = None;
            ui.horizontal(|ui| {
                ui.label(RichText::new(s(c, "name")).font(semi(15.0)).color(TEXT));
                theme::right_to_left(ui, |ui| {
                    if busy {
                        return;
                    }
                    match (&inst, &u) {
                        (None, _) => action = Some(("Installer", Kind::Primary, true)),
                        (Some(i), None) => {
                            theme::status(ui, format!("{} · vérification…", i.version), Tone::Neutral).on_hover_text(&i.dir);
                        }
                        (Some(i), Some(u)) if !s(u, "error").is_empty() => {
                            theme::status(ui, format!("{} · vérification impossible", i.version), Tone::Ko).on_hover_text(s(u, "error"));
                            action = Some(("Réessayer", Kind::Normal, false));
                        }
                        (Some(i), Some(u)) if b(u, "upToDate") => {
                            theme::status(ui, format!("✓ À jour · {}", i.version), Tone::Ok).on_hover_text(&i.dir);
                        }
                        (Some(i), Some(u)) => {
                            let latest = u.get("latest").map(|l| s(l, "version")).unwrap_or_default();
                            theme::status(ui, format!("{} → {latest}", i.version), Tone::Warn).on_hover_text(&i.dir);
                            action = Some(("Mettre à jour", Kind::Primary, true));
                        }
                    }
                });
            });
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                for sid in arr(c, "systems") {
                    let sid = sid.as_str().unwrap_or("");
                    egui::Frame::new().fill(system_color(sid)).corner_radius(10).inner_margin(Margin::symmetric(7, 1)).show(ui, |ui| {
                        ui.label(RichText::new(system_name(sid)).font(reg(11.0)).color(Color32::WHITE));
                    });
                }
            });
            let note = s(c, "note");
            if !note.is_empty() {
                ui.add(egui::Label::new(RichText::new(note).font(reg(12.0)).color(MUTED)).wrap());
            }
            let bios = s(c, "bios");
            if !bios.is_empty() {
                ui.add(egui::Label::new(RichText::new(format!("⚠ {bios}")).font(reg(12.0)).color(WARN)).wrap());
            }
            ui.horizontal(|ui| {
                if busy {
                    let label = p.as_ref().map(progress_label).filter(|l| !l.is_empty()).unwrap_or_else(|| "Préparation…".into());
                    let ratio = p.as_ref().and_then(|p| f(p, "pct")).map(|x| (x / 100.0) as f32);
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 100.0).max(60.0));
                        ui.spacing_mut().item_spacing.y = 3.0;
                        theme::progress_bar(ui, ratio, 6.0);
                        ui.add(egui::Label::new(RichText::new(label).font(reg(11.0)).color(MUTED)).truncate());
                    });
                    theme::right_to_left(ui, |ui| {
                        theme::btn(ui, "En cours…", Kind::Normal, true, false);
                    });
                } else if let Some((label, kind, install)) = action {
                    theme::right_to_left(ui, |ui| {
                        if theme::btn(ui, label, kind, true, true).clicked() {
                            let id = id.clone();
                            if install {
                                self.later.push(Box::new(move |a| a.install_one(id)));
                            } else {
                                self.later.push(Box::new(|a| a.check_updates(true)));
                            }
                        }
                    });
                }
            });
        });
    }

    // ---------- Onglet d'un émulateur ----------

    fn emu_pane(&mut self, ui: &mut Ui) {
        let groups = emu_groups(&self.cfg);
        let Some(group) = groups.iter().find(|g| g.iter().any(|e| e.id == self.settings.tab)).cloned() else { return };
        let first = group[0].clone();
        let label = group_label(&group);
        let found = self.settings.emu_exists.get(&first.id).copied().unwrap_or(false);
        let missing = self.settings.emu_deps.get(&first.id).cloned().unwrap_or_default();
        let cat = installed_entry_for(&self.cfg, &first);
        let can_import_here = self.settings.emu_can_import.get(&first.id).copied().unwrap_or(false) && cat.is_some();
        let cat_entry = cat.as_ref().and_then(|(id, _)| self.catalog.iter().find(|c| s(c, "id") == *id).cloned());
        theme::panel(ui, |ui| {
            ui.horizontal(|ui| {
                theme::h2(ui, &label);
                theme::status(ui, if found { "✓ trouvé" } else { "✗ exécutable introuvable" }, if found { Tone::Ok } else { Tone::Ko });
                theme::right_to_left(ui, |ui| {
                    if theme::btn(ui, "🗑 Supprimer l'émulateur", Kind::Danger, true, true).clicked() {
                        let ids: Vec<String> = group.iter().map(|e| e.id.clone()).collect();
                        let (installed_id, dir) = match &cat {
                            Some((id, i)) => (Some(id.clone()), Some(i.dir.clone())),
                            None => (None, None),
                        };
                        let mut c = ConfirmDlg::new(
                            "Supprimer l'émulateur",
                            &format!("Retirer « {label} » du launcher ?\nSes réglages dans le launcher (arguments, consoles) seront perdus."),
                            ConfirmFor::RemoveEmuGroup { ids, installed_id, label: label.clone(), dir },
                        );
                        c.ok = "Retirer".into();
                        self.confirm = Some(c);
                    }
                });
            });
            if let Some((cid, inst)) = &cat {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Installé par le launcher — version {}", inst.version)).font(reg(13.0)).color(MUTED)).on_hover_text(&inst.dir);
                    if cat_entry.is_some() {
                        let busy = self.installs.busy.contains(cid);
                        if theme::btn(ui, if busy { "En cours…" } else { "Mettre à jour" }, Kind::Normal, true, !busy).clicked() {
                            let id = cid.clone();
                            self.later.push(Box::new(move |a| a.install_one(id)));
                        }
                    }
                });
            }
            for m in &missing {
                egui::Frame::new().fill(alpha(WARN, 0.08)).stroke(Stroke::new(1.0, WARN)).corner_radius(8).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let mut job = egui::text::LayoutJob::default();
                    job.append(&format!("⚠ {} manquant", s(m, "label")), 0.0, egui::TextFormat::simple(semi(13.0), WARN));
                    job.append(&format!(" — {}.", s(m, "why")), 0.0, egui::TextFormat::simple(reg(13.0), WARN));
                    ui.add(egui::Label::new(job).wrap());
                    let how = s(m, "how");
                    let dest = if how.is_empty() { format!("À placer dans : {}", s(m, "dest")) } else { how };
                    ui.add(egui::Label::new(RichText::new(dest).font(reg(12.0)).color(MUTED)).wrap().selectable(true));
                    if theme::small(ui, "📦 Ajouter depuis un dossier…").clicked() {
                        self.later.push(Box::new(|a| a.show_view(crate::app::View::Extras)));
                    }
                });
            }
            if can_import_here {
                if self.settings.import_ui.as_ref().is_some_and(|u| u.target_id == first.id) {
                    self.import_panel(ui);
                } else if theme::button(ui, "📥 Importer les réglages d'un autre émulateur…").clicked() {
                    let (id, title) = (first.id.clone(), format!("Dossier de l'autre {label} (celui de son exécutable)"));
                    self.later.push(Box::new(move |a| {
                        a.call(
                            move |be| be.pick_folder(&title),
                            move |app, r| {
                                if let Ok(Value::String(p)) = r {
                                    app.start_import(id, p);
                                }
                            },
                        )
                    }));
                }
            }
            if theme::btn(ui, "▶ Ouvrir l'émulateur (ses propres réglages)", Kind::Primary, false, found).clicked() {
                let id = first.id.clone();
                self.later.push(Box::new(move |a| {
                    a.call(
                        move |be| be.open_emulator(&id),
                        |app, r| match r {
                            Ok(v) if !b(&v, "ok") => app.toast(s(&v, "error"), ToastKind::Error),
                            Err(e) => app.toast(e.to_string(), ToastKind::Error),
                            _ => {}
                        },
                    )
                }));
            }
            theme::hint(ui, "Arguments : {rom} chemin de la ROM · {romdir} son dossier · {romname} nom sans extension · {emudir} dossier de l'émulateur.");
            for emu in &group {
                self.emu_card(ui, emu);
            }
            // Émulateur par défaut, pour les consoles de cet onglet gérées par plusieurs émulateurs
            let mut sys_ids: Vec<String> = vec![];
            for e in &group {
                for sy in &e.systems {
                    if !sys_ids.contains(sy) {
                        sys_ids.push(sy.clone());
                    }
                }
            }
            let rows: Vec<(&lr_base::systems::System, Vec<Emulator>)> = lr_base::systems::SYSTEMS
                .iter()
                .filter(|s| sys_ids.iter().any(|x| x == s.id))
                .map(|s| (s, self.cfg.emulators.iter().filter(|e| e.systems.iter().any(|x| x == s.id)).cloned().collect::<Vec<_>>()))
                .filter(|(_, l)| l.len() > 1)
                .collect();
            if !rows.is_empty() {
                ui.add_space(8.0);
                ui.label(RichText::new("Émulateur par défaut").font(reg(14.0)).color(MUTED));
                for (sy, list) in rows {
                    ui.horizontal(|ui| {
                        ui.add_sized(vec2(180.0, 30.0), egui::Label::new(sy.name).halign(egui::Align::Min));
                        let cur = self.cfg.defaults.get(sy.id).cloned().unwrap_or_default();
                        let cur_name = list.iter().find(|e| e.id == cur).map(|e| e.name.clone()).unwrap_or_else(|| "Demander à chaque fois".into());
                        let mut sel = cur.clone();
                        egui::ComboBox::from_id_salt(("default", sy.id)).selected_text(cur_name).width(260.0).show_ui(ui, |ui| {
                            ui.selectable_value(&mut sel, String::new(), "Demander à chaque fois");
                            for e in &list {
                                ui.selectable_value(&mut sel, e.id.clone(), &e.name);
                            }
                        });
                        if sel != cur {
                            let sid = sy.id.to_string();
                            self.later.push(Box::new(move |a| a.call_quiet(move |be| be.set_default(&sid, &sel))));
                        }
                    });
                }
            }
        });
    }

    fn emu_card(&mut self, ui: &mut Ui, emu: &Emulator) {
        let id = emu.id.clone();
        let ids = (Id::unique(("emu-name", &id)), Id::unique(("emu-exe", &id)), Id::unique(("emu-args", &id)));
        let focused = |i: Id| ui.ctx().memory(|m| m.has_focus(i));
        let entry = self.settings.edits.entry(id.clone()).or_insert_with(|| (emu.name.clone(), emu.exe.clone(), emu.args.clone()));
        // Valeurs modifiées ailleurs (Parcourir…, import) : on reprend celles de la config hors saisie
        if !focused(ids.0) {
            entry.0 = emu.name.clone();
        }
        if !focused(ids.1) {
            entry.1 = emu.exe.clone();
        }
        if !focused(ids.2) {
            entry.2 = emu.args.clone();
        }
        let mut patch: Option<Value> = None;
        let mut exe_done = false;
        egui::Frame::new().fill(BG).stroke(Stroke::new(1.0, LINE)).corner_radius(8).inner_margin(Margin::symmetric(14, 12)).outer_margin(Margin { top: 10, ..Default::default() }).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut entry.0).id(ids.0).font(semi(14.0)).desired_width((ui.available_width() - 110.0).max(100.0)).margin(Margin::symmetric(10, 7)));
                if r.changed() {
                    patch = Some(json!({ "name": entry.0 }));
                }
                theme::right_to_left(ui, |ui| {
                    if theme::btn(ui, "Supprimer", Kind::Danger, true, true).clicked() {
                        let id = id.clone();
                        self.later.push(Box::new(move |a| {
                            a.call(move |be| be.remove_emulator(&id), |app, r| {
                                if let Err(e) = r {
                                    app.toast(e.to_string(), ToastKind::Error);
                                }
                                app.settings.emu_meta_dirty = true;
                            })
                        }));
                    }
                });
            });
            ui.add_space(6.0);
            egui::Grid::new(("emu-grid", &id)).num_columns(3).spacing(vec2(10.0, 8.0)).min_col_width(80.0).show(ui, |ui| {
                let wide = (ui.available_width() - 200.0).max(160.0);
                ui.label(RichText::new("Exécutable").font(reg(13.0)).color(MUTED));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut entry.1)
                        .id(ids.1)
                        .hint_text(RichText::new("C:\\Emulateurs\\…\\emulateur.exe").color(MUTED))
                        .desired_width(wide)
                        .margin(Margin::symmetric(10, 7)),
                );
                if r.changed() {
                    patch = Some(json!({ "exe": entry.1 }));
                }
                if r.lost_focus() {
                    exe_done = true;
                }
                if theme::small(ui, "Parcourir…").clicked() {
                    let id = id.clone();
                    self.later.push(Box::new(move |a| {
                        a.call(
                            move |be| match be.pick_exe()? {
                                Value::String(p) => {
                                    be.update_emulator(&id, json!({ "exe": p }))?;
                                    Ok(Value::String(id))
                                }
                                _ => Ok(Value::Null),
                            },
                            |app, r| match r {
                                Ok(Value::String(id)) => app.import_if_installed(id, true),
                                Err(e) => app.toast(e.to_string(), ToastKind::Error),
                                _ => {}
                            },
                        )
                    }));
                }
                ui.end_row();
                ui.label(RichText::new("Arguments").font(reg(13.0)).color(MUTED));
                let r = ui.add(egui::TextEdit::singleline(&mut entry.2).id(ids.2).desired_width(wide).margin(Margin::symmetric(10, 7)));
                if r.changed() {
                    patch = Some(json!({ "args": entry.2 }));
                }
                ui.label("");
                ui.end_row();
            });
            ui.horizontal_top(|ui| {
                ui.add_sized(vec2(80.0, 26.0), egui::Label::new(RichText::new("Consoles").font(reg(13.0)).color(MUTED)).halign(egui::Align::Min));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    for sy in lr_base::systems::SYSTEMS {
                        let on = emu.systems.iter().any(|x| x == sy.id);
                        if theme::chip(ui, sy.name, on, hex(sy.color)).clicked() {
                            let mut list = emu.systems.clone();
                            if on {
                                list.retain(|x| x != sy.id);
                            } else {
                                list.push(sy.id.to_string());
                            }
                            patch = Some(json!({ "systems": list }));
                        }
                    }
                });
            });
        });
        if let Some(p) = patch {
            let id = id.clone();
            let systems = p.get("systems").is_some();
            self.later.push(Box::new(move |a| {
                a.call(move |be| be.update_emulator(&id, p), move |app, r| {
                    if let Err(e) = r {
                        app.toast(e.to_string(), ToastKind::Error);
                    }
                    if systems {
                        app.settings.emu_meta_dirty = true;
                    }
                })
            }));
        }
        if exe_done {
            let id = id.clone();
            self.later.push(Box::new(move |a| a.import_if_installed(id, true)));
        }
    }

    fn import_panel(&mut self, ui: &mut Ui) {
        let Some(imp) = &mut self.settings.import_ui else { return };
        let mut run = false;
        let mut cancel = false;
        egui::Frame::new().stroke(Stroke::new(1.0, LINE)).corner_radius(8).inner_margin(Margin::symmetric(12, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new("Importer les réglages et sauvegardes").font(reg(14.0)).color(MUTED));
            theme::hint(
                ui,
                format!(
                    "Depuis : {} → vers : {}. Ferme les deux émulateurs avant d’importer. Rien n’est écrasé sans que tu le coches ; un fichier remplacé est gardé en « .bak-launcher ».",
                    s(&imp.plan, "srcRoot"),
                    s(&imp.plan, "destRoot")
                ),
            );
            let items = arr(&imp.plan, "items").to_vec();
            for i in &items {
                let id = s(i, "id");
                let fl = i.get("files").cloned().unwrap_or(Value::Null);
                let n = |k: &str| f(&fl, k).unwrap_or(0.0);
                let mut parts = vec![];
                if n("new") > 0.0 {
                    parts.push(format!("{} nouveau(x)", n("new")));
                }
                if n("diff") > 0.0 {
                    parts.push(format!("{} différent(s)", n("diff")));
                }
                if n("same") > 0.0 {
                    parts.push(format!("{} identique(s)", n("same")));
                }
                let mut desc = if parts.is_empty() { "rien à importer".to_string() } else { parts.join(" · ") };
                if n("bytes") > 0.0 {
                    desc += &format!(" · {}", fmt_size(n("bytes")));
                }
                ui.horizontal(|ui| {
                    let w = ui.available_width();
                    let mut on = imp.use_.get(&id).copied().unwrap_or(false);
                    ui.scope(|ui| {
                        ui.set_width(w * 0.3);
                        if ui.checkbox(&mut on, RichText::new(s(i, "label")).font(semi(13.0))).changed() {
                            imp.use_.insert(id.clone(), on);
                        }
                    });
                    ui.add_sized(vec2(w * 0.4, 24.0), egui::Label::new(RichText::new(desc).font(reg(13.0)).color(MUTED)).truncate());
                    if n("diff") > 0.0 {
                        let mut rep = imp.replace.get(&id).copied().unwrap_or(false);
                        if ui.checkbox(&mut rep, RichText::new("Remplacer les différents").font(reg(13.0)).color(MUTED)).changed() {
                            imp.replace.insert(id.clone(), rep);
                        }
                    }
                });
            }
            let anything = items.iter().any(|i| imp.use_.get(&s(i, "id")).copied().unwrap_or(false));
            ui.horizontal(|ui| {
                if theme::btn(ui, "Importer la sélection", Kind::Primary, false, anything).clicked() {
                    run = true;
                }
                if theme::button(ui, "Annuler").clicked() {
                    cancel = true;
                }
            });
        });
        if run {
            self.later.push(Box::new(|a| a.run_import()));
        }
        if cancel {
            self.settings.import_ui = None;
        }
    }
}

/// Onglet de la fenêtre de réglages (« .tab »), avec la pastille d'état de l'émulateur.
fn tab(ui: &mut Ui, label: &str, dot: Option<Color32>, active: bool) -> egui::Response {
    let font = if active { semi(14.0) } else { reg(14.0) };
    let galley = ui.painter().layout_no_wrap(label.to_string(), font, if active { TEXT } else { MUTED });
    let extra = if dot.is_some() { 15.0 } else { 0.0 };
    let size = vec2(galley.size().x + 28.0 + extra, 36.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let r = egui::CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 };
    if active {
        ui.painter().rect_filled(rect, r, BG);
        let p = ui.painter();
        p.line_segment([rect.left_bottom(), rect.left_top() + vec2(0.0, 8.0)], Stroke::new(1.0, LINE));
        p.line_segment([rect.right_bottom(), rect.right_top() + vec2(0.0, 8.0)], Stroke::new(1.0, LINE));
        p.line_segment([rect.left_top() + vec2(8.0, 0.0), rect.right_top() - vec2(8.0, 0.0)], Stroke::new(1.0, LINE));
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, r, BG3);
    }
    let mut x = rect.left() + 14.0;
    if let Some(c) = dot {
        ui.painter().circle_filled(pos2(x + 4.0, rect.center().y), 4.0, c);
        x += 15.0;
    }
    let color = if active || resp.hovered() { TEXT } else { MUTED };
    ui.painter().galley_with_override_text_color(pos2(x, rect.center().y - galley.size().y / 2.0), galley, color);
    let _ = Rect::NOTHING;
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}
