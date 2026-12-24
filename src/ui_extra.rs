//! "Tidy printer" and "Spools" windows.

use crate::cp_store::{CpStore, first_str};
use crate::inventory::{self, Inventory, Spool};
use crate::printer::PrinterSnapshot;
use crate::printer_tidy::{self, Plan, mb};
use eframe::egui::{self, Color32, Sense, vec2};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};


// ---------------------------------------------------------------- Tidy printer

pub struct TidyRequest {
    pub plan: Plan,
    pub files: bool,
    pub logs: bool,
}

pub struct Tidy {
    days: u32,
    all: bool,
    files: bool,
    logs: bool,
    plan: Option<Plan>,
    plan_rx: Option<Receiver<anyhow::Result<Plan>>>,
    error: Option<String>,
    pub working: bool,
}

impl Tidy {
    pub fn new(host: &str) -> Self {
        let mut t = Tidy { days: 30, all: false, files: true, logs: true, plan: None, plan_rx: None, error: None, working: false };
        t.check(host);
        t
    }

    fn check(&mut self, host: &str) {
        let (tx, rx) = channel();
        let host = host.to_string();
        let days = if self.all { None } else { Some(self.days) };
        std::thread::spawn(move || {
            let _ = tx.send(printer_tidy::plan(&host, days));
        });
        self.plan = None;
        self.plan_rx = Some(rx);
    }

    pub fn show(&mut self, ctx: &egui::Context, host: &str, open: &mut bool, printing: bool) -> Option<TidyRequest> {
        if let Some(rx) = &self.plan_rx {
            if let Ok(r) = rx.try_recv() {
                self.plan_rx = None;
                match r {
                    Ok(p) => {
                        self.plan = Some(p);
                        self.error = None;
                    }
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
            }
        }
        if self.plan_rx.is_some() || self.working {
            ctx.request_repaint_after(std::time::Duration::from_millis(150));
        }
        let mut req = None;
        egui::Window::new("Tidy printer").open(open).collapsible(false).default_width(520.0).show(ctx, |ui| {
            let mut recheck = false;
            ui.horizontal(|ui| {
                ui.label("Print files older than");
                recheck |= ui.add_enabled(!self.all, crate::ui_util::dv(&mut self.days).range(1..=3650).suffix(" days")).changed();
                recheck |= ui.checkbox(&mut self.all, "or all of them").changed();
            });
            if recheck && self.plan_rx.is_none() {
                self.check(host);
            }
            if self.plan_rx.is_some() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("checking the printer…");
                });
            }
            if let Some(e) = &self.error {
                ui.colored_label(crate::theme::red(ui), e);
            }
            let Some(p) = &self.plan else { return };
            ui.separator();
            ui.checkbox(
                &mut self.files,
                format!("Delete {} print files and {} Creality Print projects ({})", p.files.len(), p.projects.len(), mb(p.files_bytes())),
            );
            ui.weak(format!("Keeps {} newer file(s) and the file of the current or last print.", p.kept));
            egui::CollapsingHeader::new("show files").id_salt("tidy-files").show(ui, |ui| {
                egui::ScrollArea::vertical().max_height(160.0).show(ui, |ui| {
                    for (f, s) in p.files.iter().chain(&p.projects) {
                        ui.small(format!("{}  {}", mb(*s), f.rsplit('/').next().unwrap_or(f)));
                    }
                });
            });
            ui.checkbox(
                &mut self.logs,
                format!("Delete {} old logs and empty {} large current logs ({})", p.old_logs.len(), p.big_logs.len(), mb(p.logs_bytes())),
            );
            ui.separator();
            let nothing = (!self.files || p.files.is_empty() && p.projects.is_empty()) && (!self.logs || p.old_logs.is_empty() && p.big_logs.is_empty());
            ui.horizontal(|ui| {
                let blocked = [(self.working, "Tidying…"), (printing, crate::ui_util::PRINTING), (nothing, "Nothing selected to delete.")];
                if crate::ui_util::gated(ui, &blocked, egui::Button::new("Tidy now")).clicked() {
                    req = Some(TidyRequest { plan: p.clone(), files: self.files, logs: self.logs });
                }
                if self.working {
                    ui.spinner();
                }
                ui.weak("Deleted files can't be restored; re-send them from Creality Print.");
            });
        });
        req
    }
}

// ---------------------------------------------------------------- Spools

pub struct Spools {
    inv: Inventory,
    db: Option<Arc<crate::spoolman::Db>>,
    db_rx: Option<Receiver<anyhow::Result<crate::spoolman::Db>>>,
    error: Option<String>,
    show_empty: bool,
    weigh: HashMap<u32, f64>,
    confirm_delete: Option<u32>,
    // add form
    adding: bool,
    a: Spool,
    a_count: u32,
    a_price_on: bool,
    /// Set when the user picks "To slot"; the app writes the slot and then calls `loaded_into`.
    pub load_request: Option<(u32, crate::printer::Slot)>,
    pub loading_slot: bool,
}

/// Where the spool on the external holder is.
const HOLDER: &str = "Spool holder";

/// "CFS A" for slot 0 of the CFS, "Spool holder" for the external one.
pub fn slot_location(slot: &crate::printer::Slot) -> String {
    if slot.external {
        return HOLDER.into();
    }
    format!("CFS {}", (b'A' + slot.slot as u8) as char)
}

fn blank() -> Spool {
    Spool {
        id: 0,
        preset: String::new(),
        vendor: String::new(),
        material: String::new(),
        color: "#808080".into(),
        net_g: 1000.0,
        empty_g: 200.0,
        remaining_g: 1000.0,
        price: None,
        purchased: chrono::Local::now().format("%Y-%m-%d").to_string(),
        location: "Shelf".into(),
        empty: false,
        last_weighed: None,
        notes: String::new(),
    }
}

impl Spools {
    pub fn new() -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(crate::spoolman::load(false));
        });
        let (inv, error) = match Inventory::load() {
            Ok(i) => (i, None),
            Err(e) => (Inventory::default(), Some(format!("couldn't read spools.json: {e:#}"))),
        };
        Spools {
            inv,
            db: None,
            db_rx: Some(rx),
            error,
            show_empty: false,
            weigh: HashMap::new(),
            confirm_delete: None,
            adding: false,
            a: blank(),
            a_count: 1,
            a_price_on: false,
            load_request: None,
            loading_slot: false,
        }
    }

    /// After the slot was written: this spool is now in `loc`; whatever was there goes to the shelf.
    pub fn loaded_into(&mut self, id: u32, loc: &str) {
        for s in self.inv.spools.iter_mut() {
            if s.location == loc && s.id != id {
                s.location = "Shelf".into();
            }
        }
        if let Some(s) = self.inv.get_mut(id) {
            s.location = loc.to_string();
        }
        self.loading_slot = false;
        self.save();
    }

    fn save(&mut self) {
        if let Err(e) = self.inv.save() {
            self.error = Some(format!("Not saved: {e:#}"));
            if self.inv.changed_elsewhere() || e.to_string().contains("another computer") {
                self.reload();
            }
        }
    }

    /// Read the spool list again (it changed on another computer, or the folder changed).
    pub fn reload(&mut self) {
        match Inventory::load() {
            Ok(i) => self.inv = i,
            Err(e) => self.error = Some(format!("couldn't read spools.json: {e:#}")),
        }
    }

    /// Fill vendor, material, colour and empty-spool weight from the chosen preset.
    fn fill_from_preset(&mut self, store: &CpStore) {
        let Some(p) = store.find(&self.a.preset) else { return };
        let eff = store.resolve(p);
        self.a.vendor = first_str(eff.get("filament_vendor")).unwrap_or_default();
        self.a.material = first_str(eff.get("filament_type")).unwrap_or_default();
        if let Some(c) = first_str(eff.get("default_filament_colour")).filter(|c| c.len() == 7) {
            self.a.color = c.to_ascii_lowercase();
        }
        if let Some(c) = first_str(eff.get("filament_cost")).and_then(|c| c.parse::<f64>().ok()).filter(|c| *c > 0.0) {
            self.a.price = Some(c);
            self.a_price_on = true;
        }
        if let Some(db) = &self.db {
            if let Some(w) = inventory::empty_spool_weight(&db.items, &self.a.vendor, &self.a.material) {
                self.a.empty_g = w;
            }
        }
    }

    /// Draws the window's contents; the caller puts it in its own OS window.
    pub fn ui(&mut self, ui: &mut egui::Ui, store: &CpStore, printer: Option<&PrinterSnapshot>) {
        if self.inv.changed_elsewhere() {
            self.reload();
        }
        if let Some(p) = crate::shared::problem() {
            ui.colored_label(crate::theme::amber(ui), p);
        }
        if let Some(rx) = &self.db_rx {
            if let Ok(r) = rx.try_recv() {
                self.db_rx = None;
                self.db = r.ok().map(Arc::new);
            }
        }
        {
            ui.horizontal(|ui| {
                if ui.add(if self.adding { egui::Button::new("Cancel adding") } else { crate::theme::primary(ui, "＋ Add spool") }).clicked() {
                    self.adding = !self.adding;
                    self.a = blank();
                    self.a_count = 1;
                    self.a_price_on = false;
                }
                ui.checkbox(&mut self.show_empty, "show used-up spools");
                let active: Vec<&Spool> = self.inv.spools.iter().filter(|s| !s.empty).collect();
                ui.weak(format!(
                    "{} spools · {:.1} kg on hand",
                    active.len(),
                    active.iter().map(|s| s.remaining_g).sum::<f64>() / 1000.0
                ));
            });
            if let Some(e) = &self.error {
                ui.colored_label(crate::theme::red(ui), e);
            }
            if self.adding {
                self.add_form(ui, store, printer);
                ui.separator();
            }
            if self.loading_slot {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("setting the CFS slot…");
                });
            }
            self.table(ui, printer);
        }
    }

    fn add_form(&mut self, ui: &mut egui::Ui, store: &CpStore, printer: Option<&PrinterSnapshot>) {
        let mut preset_changed = false;
        egui::Grid::new("add-spool").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label("Filament preset");
            egui::ComboBox::from_id_salt("spool-preset")
                .selected_text(if self.a.preset.is_empty() { "choose…" } else { &self.a.preset })
                .width(360.0)
                .show_ui(ui, |ui| {
                    for p in &store.user {
                        if ui.selectable_value(&mut self.a.preset, p.name.clone(), &p.name).clicked() {
                            preset_changed = true;
                        }
                    }
                });
            ui.end_row();
            ui.label("Vendor / material");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.a.vendor).desired_width(140.0));
                ui.add(egui::TextEdit::singleline(&mut self.a.material).desired_width(80.0));
            });
            ui.end_row();
            ui.label("Colour");
            ui.horizontal(|ui| {
                let mut rgb = parse_hex(&self.a.color).unwrap_or([128, 128, 128]);
                if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed() {
                    self.a.color = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
                }
                ui.add(egui::TextEdit::singleline(&mut self.a.color).desired_width(80.0));
            });
            ui.end_row();
            ui.label("Filament / empty spool");
            ui.horizontal(|ui| {
                ui.add(crate::ui_util::dv(&mut self.a.net_g).range(50.0..=10000.0).suffix(" g"));
                ui.label("on a");
                ui.add(crate::ui_util::dv(&mut self.a.empty_g).range(0.0..=2000.0).suffix(" g"));
                ui.label("spool");
                if self.db_rx.is_some() {
                    ui.spinner();
                }
            });
            ui.end_row();
            ui.label("Price per spool");
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.a_price_on, "");
                if self.a_price_on {
                    let p = self.a.price.get_or_insert(0.0);
                    ui.add(crate::ui_util::dv(p).range(0.0..=100000.0));
                } else {
                    self.a.price = None;
                }
            });
            ui.end_row();
            ui.label("Bought");
            ui.add(egui::TextEdit::singleline(&mut self.a.purchased).desired_width(100.0));
            ui.end_row();
            ui.label("Where");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.a.location).desired_width(120.0));
                for loc in locations(printer) {
                    if ui.small_button(&loc).clicked() {
                        self.a.location = loc;
                    }
                }
            });
            ui.end_row();
            ui.label("How many");
            ui.add(crate::ui_util::dv(&mut self.a_count).range(1..=50));
            ui.end_row();
        });
        if preset_changed {
            self.fill_from_preset(store);
        }
        let blocked = [(self.a.preset.is_empty(), "Pick the filament preset first."), (parse_hex(&self.a.color).is_none(), "The colour must be #rrggbb.")];
        if crate::ui_util::gated(ui, &blocked, egui::Button::new(format!("Add {} spool(s)", self.a_count))).clicked() {
            for _ in 0..self.a_count {
                let mut s = self.a.clone();
                s.remaining_g = s.net_g;
                self.inv.add(s);
            }
            self.save();
            self.adding = false;
        }
    }

    fn table(&mut self, ui: &mut egui::Ui, printer: Option<&PrinterSnapshot>) {
        ui.style_mut().interaction.selectable_labels = false;
        let ids: Vec<u32> = self.inv.spools.iter().filter(|s| self.show_empty || !s.empty).map(|s| s.id).collect();
        if ids.is_empty() {
            ui.weak("No spools yet. Add the ones you have with \"＋ Add spool\".");
            return;
        }
        let mut changed = false;
        let mut remove = None;
        let places = locations(printer);
        let taken: Vec<(String, u32)> = self.inv.spools.iter().filter(|s| !s.empty).map(|s| (s.location.clone(), s.id)).collect();
        use egui_extras::{Column, TableBuilder};
        TableBuilder::new(ui)
            .id_salt("spool-table")
            .striped(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(26.0)) // colour
            .column(Column::exact(28.0)) // #
            .column(Column::remainder().at_least(230.0).clip(true)) // filament
            .column(Column::exact(150.0)) // where
            .column(Column::exact(130.0)) // left
            .column(Column::exact(100.0)) // bar
            .column(Column::exact(200.0)) // weigh
            .column(Column::exact(270.0)) // actions
            .header(22.0, |mut h| {
                for t in ["", "#", "Filament", "Where", "Left", "", "Weigh on scale", ""] {
                    h.col(|ui| {
                        ui.strong(t);
                    });
                }
            })
            .body(|body| {
                body.rows(50.0, ids.len(), |mut row| {
                    let id = ids[row.index()];
                    let in_slot = printer.and_then(|p| {
                        let s = self.inv.spools.iter().find(|s| s.id == id)?;
                        p.slots.iter().find(|sl| sl.loaded && sl.name == s.label()).map(|sl| sl.label())
                    });
                    let Some(s) = self.inv.get_mut(id) else { return };
                    row.col(|ui| dot(ui, &s.color));
                    row.col(|ui| {
                        ui.weak(format!("{}", s.id));
                    });
                    row.col(|ui| {
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new(s.label()).strong());
                            ui.small(format!(
                                "{} {} · {} g on {} g spool{}{}",
                                s.vendor,
                                s.material,
                                s.net_g,
                                s.empty_g,
                                s.price.map(|p| format!(" · {p}")).unwrap_or_default(),
                                if s.purchased.is_empty() { String::new() } else { format!(" · bought {}", s.purchased) }
                            ));
                        });
                    });
                    row.col(|ui| {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 4.0;
                                if ui.add(egui::TextEdit::singleline(&mut s.location).desired_width(96.0)).lost_focus() {
                                    changed = true;
                                }
                                ui.menu_button("▾", |ui| {
                                    for p in &places {
                                        let others: Vec<String> =
                                            taken.iter().filter(|(l, i)| l == p && *i != id && (p.starts_with("CFS ") || p == HOLDER)).map(|(_, i)| format!("#{i}")).collect();
                                        let text = if others.is_empty() { p.clone() } else { format!("{p}  (spool {})", others.join(", ")) };
                                        if ui.selectable_label(s.location == *p, text).clicked() {
                                            s.location = p.clone();
                                            changed = true;
                                            ui.close();
                                        }
                                    }
                                })
                                .response
                                .on_hover_text("Where the spool is. Only noted here; nothing is sent to the printer.");
                            });
                            if let Some(l) = &in_slot {
                                ui.small(format!("same name as slot {l}"));
                            }
                        });
                    });
                    row.col(|ui| {
                        ui.vertical(|ui| {
                            ui.label(format!("{:.0} g", s.remaining_g));
                            ui.small(s.last_weighed.as_ref().map(|d| format!("weighed {d}")).unwrap_or_else(|| "not weighed".into()));
                        });
                    });
                    row.col(|ui| {
                        let pct = s.percent() as f32 / 100.0;
                        ui.vertical(|ui| {
                            ui.add_space(8.0);
                            ui.label(format!("{:.0} %", pct * 100.0));
                            crate::theme::level(ui, pct);
                        });
                    });
                    row.col(|ui| {
                        let w = self.weigh.entry(id).or_insert(0.0);
                        let spool = format!("Weight on the scale, spool included. The empty spool ({:.0} g) is taken off.", s.empty_g);
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                ui.add(crate::ui_util::dv(w).range(0.0..=20000.0).suffix(" g")).on_hover_text(&spool);
                                if crate::ui_util::gated(ui, &[(*w <= 0.0, "Type the weight on the scale first.")], egui::Button::new("Set").small()).on_hover_text(&spool).clicked() {
                                    s.weigh(*w);
                                    *w = 0.0;
                                    changed = true;
                                }
                            });
                            if *w > 0.0 {
                                ui.small(format!("= {:.0} g filament ({:.0} g spool off)", (*w - s.empty_g).max(0.0), s.empty_g));
                            } else {
                                ui.small(format!("scale weight, incl. {:.0} g spool", s.empty_g));
                            }
                        });
                    });
                    row.col(|ui| {
                        let slots: &[crate::printer::Slot] = printer.map(|p| p.slots.as_slice()).unwrap_or_default();
                        let printing = crate::printer::is_busy(printer.and_then(|p| p.print_state.as_deref()));
                        let r = ui.add_enabled_ui(!self.loading_slot && !s.empty && !printing, |ui| {
                            egui::ComboBox::from_id_salt(("to-slot", id)).selected_text("To slot").width(70.0).show_ui(ui, |ui| {
                                if slots.is_empty() {
                                    ui.weak(if printer.is_some() { "no CFS connected" } else { "printer not loaded" });
                                }
                                for sl in slots {
                                    if !sl.loaded {
                                        ui.add_enabled(false, egui::Button::selectable(false, format!("{}  (empty: insert the spool first)", slot_location(sl))));
                                        continue;
                                    }
                                    let now = if sl.name.is_empty() { "unknown".to_string() } else { sl.name.clone() };
                                    if ui.selectable_label(false, format!("{}  (now: {now})", slot_location(sl))).clicked() {
                                        self.load_request = Some((id, sl.clone()));
                                        self.loading_slot = true;
                                    }
                                }
                            })
                            .response
                            .on_hover_text("Put this spool's preset and colour on a CFS slot. The spool must already be loaded in that slot.");
                        });
                        if printing {
                            r.response.on_hover_text("The printer is printing; load the spool into a slot after the print.");
                        } else if s.empty {
                            r.response.on_hover_text("This spool is marked used up.");
                        }
                        if ui.small_button(if s.empty { "Not used up" } else { "Used up" }).clicked() {
                            s.empty = !s.empty;
                            if s.empty {
                                s.remaining_g = 0.0;
                            }
                            changed = true;
                        }
                        if self.confirm_delete == Some(id) {
                            if ui.small_button("Really delete").clicked() {
                                remove = Some(id);
                            }
                            if ui.small_button("Keep").clicked() {
                                self.confirm_delete = None;
                            }
                        } else if ui.small_button("Delete").clicked() {
                            self.confirm_delete = Some(id);
                        }
                    });
                });
            });
        if let Some(id) = remove {
            self.inv.remove(id);
            self.confirm_delete = None;
            changed = true;
        }
        if changed {
            self.save();
        }
    }
}

fn locations(printer: Option<&PrinterSnapshot>) -> Vec<String> {
    let mut v: Vec<String> = printer
        .map(|p| p.slots.iter().map(|s| format!("CFS {}", (b'A' + s.slot as u8) as char)).collect())
        .unwrap_or_default();
    v.extend([HOLDER.to_string(), "Shelf".to_string(), "Dry box".to_string()]);
    v
}

fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([b(0)?, b(2)?, b(4)?])
}

/// Round filament-colour dot (a square looked like an unticked checkbox for dark colours).
fn dot(ui: &mut egui::Ui, hex: &str) {
    let (rect, resp) = ui.allocate_exact_size(vec2(18.0, 18.0), Sense::hover());
    let c = rect.center();
    let ring = if ui.visuals().dark_mode { Color32::from_gray(150) } else { Color32::from_gray(90) };
    if let Some(rgb) = parse_hex(hex) {
        ui.painter().circle_filled(c, 8.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
    }
    ui.painter().circle_stroke(c, 8.0, egui::Stroke::new(1.5, ring));
    resp.on_hover_text(hex.to_string());
}
