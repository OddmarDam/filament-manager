//! What can be done with a filament: one list for the detail panel's buttons and the list's
//! right-click menu, so both offer the same things with the same reasons when they can't.

use super::{App, Job, Loaded, Severity, sev_color};
use crate::cp_store::Slicer;
use crate::model::Row;
use crate::ui_util::{BUSY, PRINTING, gated};
use eframe::egui::{self, RichText};

const NO_HOST: &str = "Enter the printer's address (Printer, in the top bar) first.";
const NO_PRINTER: &str = "The printer didn't answer at the last refresh; see the error below the top bar, then ⟳ Refresh.";

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Section {
    /// This preset on the printer's filament list.
    Printer,
    /// The slicer preset itself.
    Preset,
    /// A cloud preset with no local file.
    Cloud,
    /// Printer entries without a preset, or several copies.
    PrinterList,
}

impl Section {
    /// The label in front of the panel's buttons.
    pub fn short(self) -> &'static str {
        match self {
            Section::Printer => "Printer",
            Section::Preset => "Preset",
            Section::Cloud => "Cloud",
            Section::PrinterList => "Printer entries",
        }
    }
    pub fn hover(self, slicer: Slicer) -> String {
        match self {
            Section::Printer => "The printer's filament list (touchscreen and CFS). Each change restarts the touchscreen (~30 s).".into(),
            Section::Preset => format!("This filament's preset in {}", slicer.name()),
            Section::Cloud => "The copy in your Creality cloud account".into(),
            Section::PrinterList => "The entries on the printer's filament list".into(),
        }
    }
    /// The heading in the right-click menu.
    fn heading(self, slicer: Slicer) -> String {
        match self {
            Section::Preset => format!("{} preset", slicer.name()),
            Section::Printer => "Printer's filament list".into(),
            s => s.short().into(),
        }
    }
}

pub enum Do {
    Job(Job),
    /// Open the confirmation with this id in the detail panel.
    Ask(egui::Id),
}

pub struct Act {
    pub section: Section,
    pub label: String,
    pub hover: String,
    /// Reasons it can't be done now (the first true one is shown).
    pub blocked: Vec<(bool, &'static str)>,
    pub run: Do,
}

pub fn ask_id(what: &str, key: &str) -> egui::Id {
    egui::Id::NULL.with((what, key))
}

fn is_open(ctx: &egui::Context, id: egui::Id) -> bool {
    ctx.data(|m| m.get_temp::<bool>(id)).unwrap_or(false)
}

fn open(ctx: &egui::Context, id: egui::Id) {
    // A fresh rename starts from the current name.
    ctx.data_mut(|m| {
        m.remove::<String>(id.with("text"));
        m.insert_temp(id, true);
    });
}

/// Clicked a button whose action is a job: take it out of the list.
pub fn take_job(acts: &mut Vec<Act>, i: usize) -> Option<Job> {
    match acts.swap_remove(i).run {
        Do::Job(j) => Some(j),
        Do::Ask(_) => None,
    }
}

/// One click on `a`: opens its confirmation, or returns that the job should run.
fn clicked(ctx: &egui::Context, a: &Act) -> bool {
    match &a.run {
        Do::Ask(id) => {
            open(ctx, *id);
            false
        }
        Do::Job(_) => true,
    }
}

/// The buttons of one section. Returns the index of a clicked job; confirmations open by
/// themselves, and their buttons hide while open.
pub fn act_buttons(ui: &mut egui::Ui, acts: &[Act], sec: Section) -> Option<usize> {
    let mut pick = None;
    for (i, a) in acts.iter().enumerate().filter(|(_, a)| a.section == sec) {
        if let Do::Ask(id) = a.run {
            if is_open(ui.ctx(), id) {
                continue;
            }
        }
        if gated(ui, &a.blocked, egui::Button::new(&a.label)).on_hover_text(&a.hover).clicked() && clicked(ui.ctx(), a) {
            pick = Some(i);
        }
    }
    pick
}

/// The right-click menu: every action, under its section's heading.
pub fn act_menu(ui: &mut egui::Ui, acts: &[Act], slicer: Slicer) -> Option<usize> {
    let mut pick = None;
    let mut first = true;
    for sec in [Section::Preset, Section::Printer, Section::PrinterList, Section::Cloud] {
        if !acts.iter().any(|a| a.section == sec) {
            continue;
        }
        if !first {
            ui.separator();
        }
        first = false;
        ui.label(RichText::new(sec.heading(slicer)).weak().small());
        for (i, a) in acts.iter().enumerate().filter(|(_, a)| a.section == sec) {
            if gated(ui, &a.blocked, egui::Button::new(&a.label)).on_hover_text(&a.hover).clicked() {
                if clicked(ui.ctx(), a) {
                    pick = Some(i);
                }
                ui.close();
            }
        }
    }
    if first {
        ui.weak("Nothing to do with this one");
    }
    pick
}

impl App {
    /// Everything that can be done with row `r` now.
    pub(super) fn actions(&self, d: &Loaded, r: &Row) -> Vec<Act> {
        let busy = (self.job_rx.is_some(), BUSY);
        let printing = (self.printing(), PRINTING);
        let no_host = (self.host.trim().is_empty(), NO_HOST);
        let no_printer = (d.printer.is_none(), NO_PRINTER);
        let pname = d.printer.as_ref().and_then(|s| r.printer.first().map(|&i| s.materials[i].name.clone()));
        let mut v = vec![];
        let mut add = |section, label: String, hover: String, blocked: Vec<(bool, &'static str)>, run| {
            v.push(Act { section, label, hover, blocked, run });
        };

        if let Some(li) = r.local {
            let name = d.store.user[li].name.clone();
            if r.printer.is_empty() {
                add(Section::Printer, "Add".into(), "Add this filament to the printer's filament list over SSH (touchscreen restarts ~30 s)".into(),
                    vec![busy, no_host, no_printer, printing], Do::Job(Job::Push(name.clone())));
            } else {
                add(Section::Printer, "Update".into(), "Write this preset's current settings to the printer's filament list over SSH (touchscreen restarts ~30 s)".into(),
                    vec![busy, no_host, no_printer, printing], Do::Job(Job::Push(name.clone())));
            }
            if let Some(pn) = &pname {
                add(Section::Printer, "Remove…".into(), "Take it off the printer's list (the touchscreen and the CFS). The slicer preset stays.".into(),
                    vec![busy, no_host, printing], Do::Ask(ask_id("confirm-remove-printer", pn)));
            }
            add(Section::Preset, "Edit values…".into(), "Flow, pressure advance, temperatures… e.g. after calibrating".into(),
                vec![busy], Do::Job(Job::Edit(name.clone())));
            add(Section::Preset, "Calibrate…".into(), "This filament in the step-by-step calibration helper".into(),
                vec![busy], Do::Job(Job::Calibrate(name.clone())));
            add(Section::Preset, "Compare…".into(), "Compare with the maker's values in SpoolmanDB, and choose which to adopt".into(),
                vec![busy], Do::Job(Job::Compare(name.clone())));
            let other = d.store.slicer.other().name();
            let not_installed = d.store.slicer.other().find_root().is_err();
            add(Section::Preset, format!("Copy to {other}"),
                format!("Make the same filament in {other}, on top of {other}'s own preset for this material and printer. Replaces an existing copy there (backed up first)."),
                vec![busy, (not_installed, "The other slicer isn't installed (no settings folder found).")], Do::Job(Job::Copy(name.clone())));
            add(Section::Preset, "Rename…".into(), "Give the preset a new name; spools, calibrations, the cloud copy and the printer's list follow".into(),
                vec![busy], Do::Ask(ask_id("confirm-rename", &name)));
            add(Section::Preset, "Delete…".into(), "Delete the preset (backed up first)".into(),
                vec![busy], Do::Ask(ask_id("confirm-delete", &name)));
        } else if let Some(c) = &r.cloud {
            if d.store.login.is_some() {
                add(Section::Cloud, "Delete from cloud…".into(), "It has no local preset; deleting it stops Creality Print from downloading it again.".into(),
                    vec![busy], Do::Ask(ask_id("confirm-delete-cloud-only", &c.id)));
            }
        }

        if let Some(pn) = pname {
            if r.printer.len() > 1 {
                add(Section::PrinterList, "Keep one copy".into(),
                    format!("Remove the other {} copies of \"{pn}\" from the printer's list (keeps the newest). The touchscreen restarts once.", r.printer.len() - 1),
                    vec![busy, printing, no_host], Do::Job(Job::CleanPrinter { remove: vec![], dedupe: vec![pn.clone()] }));
            }
            if r.local.is_none() {
                add(Section::PrinterList, "Remove from printer…".into(), "Take it off the printer's list; it is no longer in your slicer.".into(),
                    vec![busy, printing, no_host], Do::Ask(ask_id("confirm-remove-printer", &pn)));
            }
        }
        v
    }

    /// The "Rename" box for row `r`, shown while it is asked for.
    pub(super) fn rename_confirm(&self, ui: &mut egui::Ui, r: &Row) -> Option<Job> {
        let d = self.data.as_ref()?;
        let p = &d.store.user[r.local?];
        let id = ask_id("confirm-rename", &p.name);
        if !is_open(ui.ctx(), id) {
            return None;
        }
        let text_id = id.with("text");
        let printer_id = id.with("printer");
        let cloud_id = id.with("cloud");
        let mut text = ui.ctx().data(|m| m.get_temp::<String>(text_id)).unwrap_or_else(|| p.name.clone());
        let busy = (self.job_rx.is_some(), BUSY);
        let printing = (self.printing(), PRINTING);
        let no_host = (self.host.trim().is_empty(), NO_HOST);
        let no_printer = (d.printer.is_none(), NO_PRINTER);
        let mut job = None;
        let mut close = false;
        ui.group(|ui| {
            ui.label(format!("Rename \"{}\" in {} to:", p.name, d.store.slicer.name()));
            let resp = ui.add(egui::TextEdit::singleline(&mut text).desired_width(f32::INFINITY));
            if resp.changed() {
                ui.ctx().data_mut(|m| m.insert_temp(text_id, text.clone()));
            }
            let check = crate::new_filament::check_new_name(&d.store, &p.name, &text);
            let unchanged = text.trim() == p.name;
            if let (Err(e), false) = (&check, unchanged) {
                ui.colored_label(egui::Color32::from_rgb(220, 80, 60), format!("{e}"));
            }

            let printer_names: Vec<String> = match &d.printer {
                Some(s) => r.printer.iter().map(|&i| s.materials[i].name.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect(),
                None => vec![],
            };
            let mut on_printer = false;
            if !r.printer.is_empty() {
                let mut also = ui.ctx().data(|m| m.get_temp::<bool>(printer_id)).unwrap_or(true);
                let blocked = [printing, no_host, no_printer];
                let mut shown = also && crate::ui_util::reason(&blocked).is_none();
                if gated(ui, &blocked, egui::Checkbox::new(&mut shown, "Also rename it on the printer's list"))
                    .on_hover_text("One write; the touchscreen restarts once (~30 s)")
                    .changed()
                {
                    also = shown;
                    ui.ctx().data_mut(|m| m.insert_temp(printer_id, also));
                }
                on_printer = shown;
                if !on_printer {
                    ui.small("The printer keeps the old name until you press Update.");
                }
            }

            let gone = d.cloud.is_some() && r.cloud.is_none();
            let in_cloud = r.cloud_id.as_ref().is_some_and(|id| !id.is_empty() && !gone) && d.store.login.is_some();
            let mut cloud = false;
            if in_cloud {
                let mut c = ui.ctx().data(|m| m.get_temp::<bool>(cloud_id)).unwrap_or(true);
                if ui
                    .checkbox(&mut c, "Delete the old copy from the Creality cloud")
                    .on_hover_text("Otherwise Creality Print downloads it again under the old name. The new name is uploaded at its next sync.")
                    .changed()
                {
                    ui.ctx().data_mut(|m| m.insert_temp(cloud_id, c));
                }
                cloud = c;
            }
            if self.slicer_open {
                ui.colored_label(
                    sev_color(Severity::Warn),
                    format!("{0} is open: it shows the old name until you restart it. Don't save the preset in {0} before that, or the old one comes back.", d.store.slicer.name()),
                );
            }
            if !r.slots.is_empty() {
                ui.colored_label(
                    sev_color(Severity::Warn),
                    format!("It is set on slot {}; set the slot again after renaming so it shows the new name.", r.slots.join(", ")),
                );
            }
            ui.horizontal(|ui| {
                let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                let bad = check.as_ref().err().map(|_| "Fix the name first.");
                let ok = gated(ui, &[busy, (bad.is_some(), bad.unwrap_or_default())], egui::Button::new("Rename")).clicked();
                if (ok || (enter && check.is_ok() && !busy.0)) && check.is_ok() {
                    job = Some(Job::Rename {
                        old: p.name.clone(),
                        new: text.trim().to_string(),
                        printer: if on_printer { printer_names.clone() } else { vec![] },
                        cloud,
                    });
                    close = true;
                }
                if ui.button("Cancel").clicked() {
                    close = true;
                }
            });
        });
        if close {
            ui.ctx().data_mut(|m| m.insert_temp(id, false));
        }
        job
    }
}
