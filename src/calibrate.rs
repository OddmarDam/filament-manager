//! "Edit values" window: change the main settings of one of your own presets, e.g. after
//! calibrating flow and pressure advance, and optionally update the printer list too.

use crate::cp_store::{CpStore, first_str};
use eframe::egui::{self, Color32};

/// The settings offered, as (label, key, step, range). Bed temperature writes all four plate keys.
const FIELDS: &[(&str, &str, f64, (f64, f64))] = &[
    ("Flow ratio", "filament_flow_ratio", 0.005, (0.5, 1.5)),
    ("Pressure advance", "pressure_advance", 0.001, (0.0, 1.0)),
    ("Max volumetric speed mm³/s", "filament_max_volumetric_speed", 0.5, (1.0, 100.0)),
    ("Nozzle °C", "nozzle_temperature", 1.0, (150.0, 350.0)),
    ("Nozzle first layer °C", "nozzle_temperature_initial_layer", 1.0, (150.0, 350.0)),
    ("Bed °C (textured and smooth)", "textured_plate_temp", 1.0, (0.0, 130.0)),
    ("Density g/cm³", "filament_density", 0.01, (0.5, 3.0)),
    ("Price per kg", "filament_cost", 1.0, (0.0, 10000.0)),
    ("Retraction length mm", "filament_retraction_length", 0.1, (0.0, 10.0)),
];
const BED_KEYS: &[&str] = &["textured_plate_temp", "textured_plate_temp_initial_layer", "hot_plate_temp", "hot_plate_temp_initial_layer"];

pub struct Save {
    pub name: String,
    pub values: Vec<(String, String)>,
    pub push: bool,
}

pub struct Calibrate {
    pub name: String,
    orig: Vec<f64>,
    vals: Vec<f64>,
    pa_on: bool,
    pa_on_orig: bool,
    push: bool,
    pub working: bool,
    pub error: Option<String>,
}

fn fmt(v: f64) -> String {
    let s = format!("{v:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    s.to_string()
}

impl Calibrate {
    pub fn new(store: &CpStore, name: &str, on_printer: bool) -> Option<Self> {
        let p = store.user.iter().find(|p| p.name == name)?;
        let eff = store.resolve(p);
        let num = |k: &str| first_str(eff.get(k)).and_then(|s| s.trim_end_matches('%').parse::<f64>().ok()).unwrap_or(0.0);
        let vals: Vec<f64> = FIELDS.iter().map(|f| num(f.1)).collect();
        let pa_on = first_str(eff.get("enable_pressure_advance")).as_deref() == Some("1");
        Some(Calibrate {
            name: name.to_string(),
            orig: vals.clone(),
            vals,
            pa_on,
            pa_on_orig: pa_on,
            push: on_printer,
            working: false,
            error: None,
        })
    }

    fn changes(&self) -> Vec<(String, String)> {
        let mut out = vec![];
        for (i, f) in FIELDS.iter().enumerate() {
            if (self.vals[i] - self.orig[i]).abs() > 1e-9 {
                if f.1 == "textured_plate_temp" {
                    for k in BED_KEYS {
                        out.push((k.to_string(), fmt(self.vals[i])));
                    }
                } else {
                    out.push((f.1.to_string(), fmt(self.vals[i])));
                }
            }
        }
        if self.pa_on != self.pa_on_orig {
            out.push(("enable_pressure_advance".into(), if self.pa_on { "1" } else { "0" }.into()));
        }
        out
    }

    /// `printing`: the printer list can't be updated now (the checkbox is disabled).
    pub fn show(&mut self, ctx: &egui::Context, open: &mut bool, printing: bool) -> Option<Save> {
        let mut save = None;
        egui::Window::new(format!("Edit values: {}", self.name)).open(open).collapsible(false).default_width(460.0).show(ctx, |ui| {
            egui::Grid::new("cal").num_columns(3).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.weak("");
                ui.weak("now");
                ui.weak("new");
                ui.end_row();
                for (i, (label, key, step, (lo, hi))) in FIELDS.iter().enumerate() {
                    ui.label(*label);
                    ui.weak(fmt(self.orig[i]));
                    ui.horizontal(|ui| {
                        ui.add(egui::DragValue::new(&mut self.vals[i]).speed(*step).range(*lo..=*hi).max_decimals(3));
                        if *key == "pressure_advance" {
                            ui.checkbox(&mut self.pa_on, "on");
                        }
                    });
                    ui.end_row();
                }
            });
            ui.small("Values are written into the preset itself; anything you don't change still comes from its parent.");
            let mut push = self.push && !printing;
            if crate::ui_util::gated(ui, &[(printing, "The printer is printing; update its list after the print (Update on printer list).")], egui::Checkbox::new(&mut push, "Also update the printer's filament list (touchscreen restarts ~30 s)")).changed() {
                self.push = push;
            }
            let changes = self.changes();
            if let Some(e) = &self.error {
                ui.colored_label(Color32::from_rgb(0xd9, 0x53, 0x4f), e);
            }
            ui.horizontal(|ui| {
                let label = if changes.is_empty() { "No changes".to_string() } else { format!("Save {} change(s)", changes.len()) };
                let blocked = [(self.working, "Saving…"), (changes.is_empty(), "Change a value first.")];
                if crate::ui_util::gated(ui, &blocked, egui::Button::new(label)).clicked() {
                    self.error = None;
                    save = Some(Save { name: self.name.clone(), values: changes.clone(), push: self.push && !printing });
                }
                if self.working {
                    ui.spinner();
                }
            });
        });
        save
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn only_changed_values_are_saved() {
        let store = CpStore::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp")).unwrap();
        let mut c = Calibrate::new(&store, "Elegoo PLA", true).unwrap();
        assert!(c.changes().is_empty());
        c.vals[0] = 0.97; // flow ratio
        c.vals[5] = 60.0; // bed
        let ch = c.changes();
        assert!(ch.contains(&("filament_flow_ratio".into(), "0.97".into())));
        assert_eq!(ch.iter().filter(|(k, _)| k.contains("plate_temp")).count(), 4);
        assert!(ch.iter().all(|(_, v)| v == "0.97" || v == "60"));
    }
}
