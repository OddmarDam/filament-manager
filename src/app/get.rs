//! OrcaSlicer only: "Get filaments from Creality Print…", and the note about filaments the CFS sync
//! can't pick.

use super::{App, Job};
use crate::cp_store::{CpStore, Slicer};
use crate::theme;
use crate::ui_util::{BUSY, gated};
use eframe::egui::{self, RichText};

struct Item {
    name: String,
    exists: bool,
    on: bool,
}

/// The "Get filaments from Creality Print" window.
pub struct GetWin {
    items: Vec<Item>,
    error: Option<String>,
}

impl GetWin {
    fn new(here: &CpStore) -> Self {
        match Slicer::CrealityPrint.load() {
            Ok(from) => GetWin { items: items(&from, here), error: None },
            Err(e) => GetWin { items: vec![], error: Some(format!("{e:#}")) },
        }
    }
}

/// The other slicer's own filaments; the ones that aren't here yet are ticked.
fn items(from: &CpStore, here: &CpStore) -> Vec<Item> {
    let mut v: Vec<Item> = from
        .user
        .iter()
        .map(|p| {
            let exists = here.user.iter().any(|h| h.name == p.name);
            Item { name: p.name.clone(), exists, on: !exists }
        })
        .collect();
    v.sort_by_key(|i| (i.exists, i.name.to_lowercase()));
    v
}

impl App {
    /// Next to the filter: opens the window.
    pub(super) fn get_button(&mut self, ui: &mut egui::Ui) {
        let Some(d) = &self.data else { return };
        if d.store.slicer == Slicer::Orca
            && ui.button("Get from Creality Print…").on_hover_text("Copy your own filaments from Creality Print into OrcaSlicer").clicked()
        {
            self.get = Some(GetWin::new(&d.store));
        }
    }

    pub(super) fn get_window(&mut self, ctx: &egui::Context) {
        let busy = (self.changing() || self.rx.is_some(), BUSY);
        if self.settings.slicer != Slicer::Orca {
            self.get = None;
        }
        let Some(w) = &mut self.get else { return };
        let mut open = true;
        let mut job = None;
        egui::Window::new("Get filaments from Creality Print").open(&mut open).collapsible(false).default_width(480.0).show(ctx, |ui| {
            if let Some(e) = &w.error {
                ui.colored_label(theme::red(ui), e);
                return;
            }
            if w.items.is_empty() {
                ui.label("You have no filaments of your own in Creality Print.");
                return;
            }
            ui.label("Tick the filaments to copy into OrcaSlicer. Creality Print keeps its own.");
            ui.add_space(4.0);
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for i in &mut w.items {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut i.on, &i.name);
                        if i.exists {
                            ui.label(RichText::new("already in OrcaSlicer; tick to replace it (backed up first)").small().weak());
                        }
                    });
                }
            });
            ui.add_space(6.0);
            let names: Vec<String> = w.items.iter().filter(|i| i.on).map(|i| i.name.clone()).collect();
            let text = match names.len() {
                1 => "Get 1 filament".to_string(),
                n => format!("Get {n} filaments"),
            };
            if gated(ui, &[(names.is_empty(), "Tick at least one filament."), busy], theme::primary(ui, text)).clicked() {
                job = Some(Job::Get(names));
            }
        });
        if !open || job.is_some() {
            self.get = None;
        }
        if let Some(j) = job {
            self.run_job(j);
        }
    }

    /// Under the top bar: OrcaSlicer filaments its CFS sync can't pick.
    pub(super) fn standalone_note(&mut self, ui: &mut egui::Ui) {
        if self.settings.hide_standalone_note {
            return;
        }
        let Some(d) = &self.data else { return };
        let names = crate::new_filament::not_standalone(&d.store);
        if names.is_empty() {
            return;
        }
        let blocked = [
            (self.changing() || self.rx.is_some(), BUSY),
            (self.slicer_open, "Close OrcaSlicer first: it would write its own copy back when it closes."),
        ];
        let mut job = None;
        ui.horizontal_wrapped(|ui| {
            let n = names.len();
            let text = if n == 1 {
                format!("OrcaSlicer's CFS sync can't pick \"{}\": it uses the Generic one instead.", names[0])
            } else {
                format!("OrcaSlicer's CFS sync can't pick {n} of your filaments: it uses the Generic ones instead.")
            };
            ui.colored_label(theme::amber(ui), text).on_hover_text(names.join("\n"));
            if gated(ui, &blocked, egui::Button::new("Fix").small())
                .on_hover_text(
                    "Gives each one its own ID, with all its settings in one file (backed up first). \
                     It no longer follows changes Orca makes to its Generic profile.",
                )
                .clicked()
            {
                job = Some(Job::Standalone(names));
            }
            if self.slicer_open {
                ui.weak("Close OrcaSlicer first.");
            }
            if ui.small_button("Hide").on_hover_text("Don't show this again on this computer").clicked() {
                self.settings.hide_standalone_note = true;
                self.settings.save();
            }
        });
        if let Some(j) = job {
            self.run_job(j);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn ticks_only_what_is_missing() {
        let from = CpStore::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp")).unwrap();
        let here = CpStore { user: vec![from.find("Elegoo PLA").unwrap().clone()], ..Default::default() };
        let v = items(&from, &here);
        assert_eq!(v.len(), from.user.len());
        assert!(v.iter().all(|i| i.on != i.exists && i.exists == (i.name == "Elegoo PLA")));
        assert_eq!(v.last().unwrap().name, "Elegoo PLA", "the ones already here come last");
    }
}
