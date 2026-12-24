//! The Settings window: printer, slicer, sharing between computers, updates.
//!
//! The top bar keeps quick switches for the slicer, printer address and printer model; they edit
//! the same settings, so both places always agree.

use crate::cp_store::Slicer;
use crate::settings::Settings;
use eframe::egui;


#[derive(Default)]
pub struct SettingsWin {
    share_edit: String,
    share_msg: Option<Result<String, String>>,
}

/// What the app has to do after a change in the window.
#[derive(Default)]
pub struct Outcome {
    /// Slicer, printer or cloud setting changed: load everything again.
    pub refresh: bool,
    /// "Own brands on the printer" changed.
    pub brands: bool,
    /// The folder for spools and calibrations changed: read them again.
    pub data_moved: bool,
    pub open_access: bool,
    pub open_updates: bool,
}

/// What the window shows but doesn't own.
pub struct Ctx<'a> {
    /// Printer address as typed (the top bar edits the same string).
    pub host: &'a mut String,
    pub machines: &'a [String],
    /// The printer model in use (the saved one, or the slicer's selected one).
    pub machine: String,
    pub loading: bool,
    /// Creality Print's "Sync user presets" switch, if it was found.
    pub cloud_sync: Option<bool>,
}

fn section(ui: &mut egui::Ui, title: &str) {
    ui.add_space(8.0);
    ui.label(crate::theme::bold(title).size(15.0));
    ui.add_space(2.0);
}

/// The Settings window's id (screenshot mode crops to it).
pub fn window_id() -> egui::Id {
    egui::Id::unique("settings-window")
}

impl SettingsWin {
    pub fn show(&mut self, ctx: &egui::Context, open: &mut bool, s: &mut Settings, c: Ctx) -> Outcome {
        let mut out = Outcome::default();
        egui::Window::new("Settings").id(window_id()).open(open).collapsible(false).resizable(false).default_width(560.0).show(ctx, |ui| {
            egui::Grid::new("settings-grid").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label(crate::theme::bold("Printer").size(15.0));
                ui.end_row();

                ui.label("Address");
                ui.horizontal(|ui| {
                    let r = ui.add(egui::TextEdit::singleline(c.host).hint_text("name or IP, e.g. 192.168.1.50").desired_width(220.0));
                    if r.lost_focus() && c.host.trim() != s.host {
                        s.host = c.host.trim().to_string();
                        s.save();
                        out.refresh = true;
                    }
                });
                ui.end_row();

                ui.label("Model");
                let mut m = c.machine.clone();
                egui::ComboBox::from_id_salt("settings-machine").selected_text(&m).width(260.0).show_ui(ui, |ui| {
                    for name in c.machines.iter().filter(|n| n.contains("K2")).chain(c.machines.iter().filter(|n| !n.contains("K2"))) {
                        ui.selectable_value(&mut m, name.clone(), name);
                    }
                });
                if m != c.machine {
                    s.machine = m;
                    s.save();
                    out.refresh = true;
                }
                ui.end_row();

                ui.label("Access");
                ui.horizontal(|ui| {
                    if ui.button("Set up access…").on_hover_text("Install the app's SSH key on the printer and test it").clicked() {
                        out.open_access = true;
                    }
                    ui.weak("for the printer's filament list and Tidy");
                });
                ui.end_row();

                ui.label("");
                let mut own = !s.generic_brand_only;
                if ui
                    .checkbox(&mut own, "Own brands on the printer")
                    .on_hover_text(
                        "Filaments added to the printer's list keep their brand (e.g. Anycubic) on the touchscreen, \
                         and filaments of different brands are not used to refill each other. Off: they go in as \
                         Generic, like Creality Print does.",
                    )
                    .changed()
                {
                    s.generic_brand_only = !own;
                    s.save();
                    out.brands = true;
                }
                ui.end_row();

                ui.label(crate::theme::bold("Slicer").size(15.0));
                ui.end_row();

                ui.label("Presets from");
                ui.horizontal(|ui| {
                    let mut sl = s.slicer;
                    for x in [Slicer::CrealityPrint, Slicer::Orca] {
                        ui.add_enabled_ui(!c.loading, |ui| ui.radio_value(&mut sl, x, x.name()));
                    }
                    if sl != s.slicer {
                        s.slicer = sl;
                        s.save();
                        out.refresh = true;
                    }
                });
                ui.end_row();

                ui.label("");
                ui.add_enabled_ui(s.slicer == Slicer::CrealityPrint, |ui| {
                    if ui
                        .checkbox(&mut s.compare_cloud, "Also list my Creality cloud presets")
                        .on_hover_text("Uses Creality Print's login and Creality's unofficial cloud API. Creality Print only.")
                        .changed()
                    {
                        s.save();
                        out.refresh = true;
                    }
                });
                ui.end_row();

                if s.slicer == Slicer::CrealityPrint {
                    if let Some(on) = c.cloud_sync {
                        ui.label("Cloud sync");
                        ui.vertical(|ui| {
                            let shared = crate::shared::folder().is_some();
                            let hide = match (on, shared) {
                                (true, false) => {
                                    ui.label("\"Sync user presets\" is on in Creality Print: filaments go between computers through the Creality cloud.");
                                    None
                                }
                                (true, true) => {
                                    ui.colored_label(
                                        crate::theme::amber(ui),
                                        "\"Sync user presets\" is on in Creality Print, so filaments go through the Creality cloud as well as the shared \
                                         folder. Turn it off in Creality Print → Preferences so the two don't undo each other's changes.",
                                    );
                                    Some(&mut s.hide_both_sync_note)
                                }
                                (false, true) => {
                                    ui.label("\"Sync user presets\" is off in Creality Print: filaments go between computers through the shared folder.");
                                    None
                                }
                                (false, false) => {
                                    ui.colored_label(
                                        crate::theme::amber(ui),
                                        "\"Sync user presets\" is off in Creality Print and no shared folder is set: filaments stay on this computer.",
                                    );
                                    Some(&mut s.hide_sync_off_note)
                                }
                            };
                            if let Some(hide) = hide {
                                let mut show = !*hide;
                                if ui.checkbox(&mut show, "Say so in the main window").changed() {
                                    *hide = !show;
                                    s.save();
                                }
                            }
                        });
                        ui.end_row();
                    }
                }
            });

            ui.separator();
            section(ui, "Share between computers");
            self.share_ui(ui, s, &mut out);

            ui.separator();
            section(ui, "Appearance");
            ui.horizontal(|ui| {
                let before = s.look;
                for x in crate::theme::Look::ALL {
                    ui.radio_value(&mut s.look, x, x.name());
                }
                if s.look != before {
                    s.look.apply(ui.ctx());
                    s.save();
                }
            });

            ui.separator();
            section(ui, "Updates");
            ui.horizontal(|ui| {
                let mut check = !s.skip_update_check;
                if ui.checkbox(&mut check, "Check for updates at startup").changed() {
                    s.skip_update_check = !check;
                    s.save();
                }
                if ui.button("Check now…").clicked() {
                    out.open_updates = true;
                }
            });
            ui.add_space(4.0);
        });
        out
    }

    fn share_ui(&mut self, ui: &mut egui::Ui, s: &mut Settings, out: &mut Outcome) {
        ui.weak(
            "Point several computers at the same folder (a NAS share, Dropbox, OneDrive, Google Drive) and they \
             share the spool list, the calibration log and your filaments (the slicer's user presets, no cloud needed). \
             Settings, printer key and backups stay on each computer.",
        );
        match crate::shared::folder() {
            Some(f) => {
                ui.horizontal(|ui| {
                    ui.label(format!("Shared through {}", f.display()));
                    if ui.small_button("Open").clicked() {
                        crate::about::open_folder(&f);
                    }
                });
                if let Some(p) = crate::shared::problem() {
                    ui.colored_label(crate::theme::amber(ui), p);
                }
                if ui.button("Stop sharing").on_hover_text("Copy the shared files to this computer and use them from here").clicked() {
                    self.share_msg = Some(crate::shared::stop_sharing().map_err(|e| format!("{e:#}")));
                    s.data_folder.clear();
                    s.save();
                    crate::shared::set_folder("");
                    out.data_moved = true;
                }
            }
            None => {
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut self.share_edit)
                            .hint_text(if cfg!(windows) { r"\\NAS\share\filament-manager" } else { "/mnt/nas/filament-manager" })
                            .desired_width(300.0),
                    );
                    let empty = self.share_edit.trim().is_empty();
                    if crate::ui_util::gated(ui, &[(empty, "Type or paste the folder's path first.")], egui::Button::new("Share through this folder")).clicked() {
                        let path = self.share_edit.trim().to_string();
                        match crate::shared::start_sharing(std::path::Path::new(&path)) {
                            Ok(m) => {
                                s.data_folder = path.clone();
                                s.save();
                                crate::shared::set_folder(&path);
                                self.share_msg = Some(Ok(m));
                                self.share_edit.clear();
                                out.data_moved = true;
                            }
                            Err(e) => self.share_msg = Some(Err(format!("{e:#}"))),
                        }
                    }
                });
                ui.weak("Use the same folder on every computer. A new folder gets this computer's spools and log; a folder that already has them is used as it is.");
            }
        }
        match &self.share_msg {
            Some(Ok(m)) if !m.is_empty() => {
                ui.label(m);
            }
            Some(Err(e)) => {
                ui.colored_label(crate::theme::red(ui), e);
            }
            _ => {}
        }
    }
}
