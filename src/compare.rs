//! Compare an existing preset with a SpoolmanDB entry, and suggest which maker values to adopt.
//!
//! Rules: density, diameter and the temperature range are the maker's facts, so they are taken
//! when they differ. A nozzle or bed temperature inside the maker's range is kept (it was probably
//! chosen on purpose); outside it, the maker's value is suggested. Calibration values (flow,
//! pressure advance, volumetric speed) are not in SpoolmanDB and are never touched.

use crate::calibrate::Save;
use crate::cp_store::{Json, first_str};
use crate::spoolman::{self, Db, Filament};
use eframe::egui::{self, Color32};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

/// One compared setting.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub label: &'static str,
    pub preset: String,
    pub maker: String,
    /// Settings written when adopted; empty for information-only rows.
    pub values: Vec<(String, String)>,
    pub adopt: bool,
    pub reason: String,
}

fn num(eff: &Json, key: &str) -> Option<f64> {
    first_str(eff.get(key)).and_then(|s| s.trim().parse().ok())
}

pub fn fmt(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn opt(v: Option<f64>) -> String {
    v.map(fmt).unwrap_or_else(|| "–".into())
}

fn range(r: [f64; 2]) -> String {
    format!("{}–{}", fmt(r[0]), fmt(r[1]))
}

/// A temperature row: keep a value inside the maker's range (or within `slack` of the maker's
/// value when there is no range), else suggest the maker's value.
fn temp_line(label: &'static str, keys: &[&str], mine: Option<f64>, target: Option<f64>, rng: Option<[f64; 2]>, slack: f64) -> Option<Line> {
    let target = target.or(rng.map(|r| ((r[0] + r[1]) / 2.0 / 5.0).round() * 5.0))?;
    let values = keys.iter().map(|k| (k.to_string(), fmt(target))).collect();
    let maker = match rng {
        Some(r) => format!("{} ({})", fmt(target), range(r)),
        None => fmt(target),
    };
    let Some(m) = mine else {
        return Some(Line { label, preset: "–".into(), maker, values, adopt: true, reason: "not set: use the maker's".into() });
    };
    let (adopt, reason) = match rng {
        Some(r) if m < r[0] || m > r[1] => (true, format!("{} is outside {}: use {}", fmt(m), range(r), fmt(target))),
        Some(r) => (false, format!("{} is inside {}: keep", fmt(m), range(r))),
        None if (m - target).abs() > slack => (true, format!("more than {} °C from the maker's: use {}", fmt(slack), fmt(target))),
        None => (false, format!("close to the maker's {}: keep", fmt(target))),
    };
    Some(Line { label, preset: fmt(m), maker, values, adopt, reason })
}

/// A fact row (density, diameter): take the maker's value when it differs.
fn fact_line(label: &'static str, key: &str, mine: Option<f64>, maker: f64, tolerance: f64) -> Option<Line> {
    if maker <= 0.0 {
        return None;
    }
    let same = mine.is_some_and(|m| (m - maker).abs() <= tolerance);
    Some(Line {
        label,
        preset: opt(mine),
        maker: fmt(maker),
        values: vec![(key.to_string(), fmt(maker))],
        adopt: !same,
        reason: if same { "same".into() } else { "maker's value: use".into() },
    })
}

/// The comparison rows for preset values `eff` (inherited values resolved) against `f`.
pub fn suggest(eff: &Json, f: &Filament) -> Vec<Line> {
    let mut out = Vec::new();
    let nozzle = num(eff, "nozzle_temperature");
    out.extend(temp_line("Nozzle °C", &["nozzle_temperature"], nozzle, f.extruder_temp, f.extruder_temp_range, 10.0));
    out.extend(temp_line(
        "First layer °C",
        &["nozzle_temperature_initial_layer"],
        num(eff, "nozzle_temperature_initial_layer").or(nozzle),
        f.extruder_temp,
        f.extruder_temp_range,
        10.0,
    ));
    if let Some(r) = f.extruder_temp_range {
        let (lo, hi) = (num(eff, "nozzle_temperature_range_low"), num(eff, "nozzle_temperature_range_high"));
        let same = lo == Some(r[0]) && hi == Some(r[1]);
        out.push(Line {
            label: "Range °C",
            preset: format!("{}–{}", opt(lo), opt(hi)),
            maker: range(r),
            values: vec![
                ("nozzle_temperature_range_low".into(), fmt(r[0])),
                ("nozzle_temperature_range_high".into(), fmt(r[1])),
            ],
            adopt: !same,
            reason: if same { "same".into() } else { "maker's range (used for warnings): use".into() },
        });
    }
    let bed = num(eff, "textured_plate_temp").or(num(eff, "hot_plate_temp"));
    out.extend(temp_line(
        "Bed °C",
        &["hot_plate_temp", "hot_plate_temp_initial_layer", "textured_plate_temp", "textured_plate_temp_initial_layer"],
        bed,
        f.bed_temp,
        f.bed_temp_range,
        5.0,
    ));
    out.extend(fact_line("Density g/cm³", "filament_density", num(eff, "filament_density"), f.density, 0.005));
    out.extend(fact_line("Diameter mm", "filament_diameter", num(eff, "filament_diameter"), f.diameter, 0.01));
    if f.weight.is_some() || f.spool_weight.is_some() {
        out.push(Line {
            label: "Filament / spool g",
            preset: "–".into(),
            maker: format!("{} / {}", opt(f.weight), opt(f.spool_weight)),
            values: vec![],
            adopt: false,
            reason: "for Spools (not a slicer setting)".into(),
        });
    }
    out
}

/// Lower-case word pieces of a name ("eSun Pla-Basic" -> esun, pla, basic).
fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 1).map(str::to_lowercase).collect()
}

/// One product line: the first entry of each group of colours with the same specs.
pub struct Match {
    pub idx: usize,
    pub label: String,
    pub colours: usize,
    pub score: usize,
}

/// Lines matching `query`, best first for a preset called `preset_name`.
pub fn matches(db: &[Filament], query: &str, preset_name: &str) -> Vec<Match> {
    let mine = words(preset_name.split('@').next().unwrap_or(preset_name));
    let mut groups: HashMap<String, Match> = HashMap::new();
    let mut order = Vec::new();
    for i in spoolman::search_idx(db, query, 5000) {
        let f = &db[i];
        let key = f.line_key();
        if let Some(m) = groups.get_mut(&key) {
            m.colours += 1;
            continue;
        }
        let hay = words(&format!("{} {} {}", f.manufacturer, f.material, f.name));
        let score = mine.iter().filter(|w| hay.contains(w)).count();
        let mut label = spoolman::suggested_name(db, f);
        if let Some(fin) = f.finish.as_deref().filter(|s| !s.is_empty()) {
            label += &format!(" ({fin})");
        }
        if let Some(w) = f.weight {
            label += &format!(", {} g", fmt(w));
        }
        order.push(key.clone());
        groups.insert(key, Match { idx: i, label, colours: 1, score });
    }
    let mut out: Vec<Match> = order.into_iter().filter_map(|k| groups.remove(&k)).collect();
    out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.label.cmp(&b.label)));
    out
}

/// The search a preset starts with: its vendor (unless generic) and material.
pub fn first_query(eff: &Json) -> String {
    let vendor = first_str(eff.get("filament_vendor")).unwrap_or_default();
    let material = first_str(eff.get("filament_type")).unwrap_or_default();
    let vendor = if vendor.eq_ignore_ascii_case("generic") { String::new() } else { vendor };
    format!("{vendor} {material}").trim().to_string()
}

/// The "Compare with SpoolmanDB" window.
pub struct Compare {
    pub name: String,
    eff: Json,
    query: String,
    db: Option<Arc<Db>>,
    loading: Option<Receiver<anyhow::Result<Db>>>,
    found: Vec<Match>,
    sel: Option<usize>,
    lines: Vec<Line>,
    pub working: bool,
    pub error: Option<String>,
}

impl Compare {
    pub fn new(name: &str, eff: Json) -> Self {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(spoolman::load(false));
        });
        Compare {
            name: name.to_string(),
            query: first_query(&eff),
            eff,
            db: None,
            loading: Some(rx),
            found: vec![],
            sel: None,
            lines: vec![],
            working: false,
            error: None,
        }
    }

    fn search(&mut self) {
        let Some(db) = &self.db else { return };
        self.found = matches(&db.items, &self.query, &self.name);
        self.pick(if self.found.is_empty() { None } else { Some(0) });
    }

    fn pick(&mut self, n: Option<usize>) {
        self.sel = n;
        self.lines = match (n, &self.db) {
            (Some(n), Some(db)) => suggest(&self.eff, &db.items[self.found[n].idx]),
            _ => vec![],
        };
    }

    /// Returns the values to write when "Use ticked values" is pressed.
    pub fn show(&mut self, ctx: &egui::Context, open: &mut bool) -> Option<Save> {
        if let Some(rx) = &self.loading {
            if let Ok(r) = rx.try_recv() {
                self.loading = None;
                match r {
                    Ok(db) => {
                        self.db = Some(Arc::new(db));
                        self.search();
                    }
                    Err(e) => self.error = Some(format!("{e:#}")),
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        let mut save = None;
        egui::Window::new(format!("Compare with SpoolmanDB: {}", self.name))
            .open(open)
            .default_width(820.0)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Search");
                    let r = ui.add(egui::TextEdit::singleline(&mut self.query).desired_width(260.0).hint_text("maker and material"));
                    if r.changed() {
                        self.search();
                    }
                    if self.loading.is_some() {
                        ui.spinner();
                        ui.weak("loading SpoolmanDB…");
                    }
                });
                if let Some(e) = &self.error {
                    ui.colored_label(Color32::from_rgb(0xd9, 0x8a, 0x2b), e);
                }
                ui.separator();
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(260.0);
                        if self.db.is_some() && self.found.is_empty() {
                            ui.weak("No match. Try fewer words, e.g. just the maker.");
                        }
                        let mut pick = None;
                        egui::ScrollArea::vertical().id_salt("cmp-list").max_height(320.0).show(ui, |ui| {
                            for (n, m) in self.found.iter().enumerate() {
                                let text = format!("{}\n   {} colour{}", m.label, m.colours, if m.colours == 1 { "" } else { "s" });
                                if ui.selectable_label(self.sel == Some(n), text).clicked() {
                                    pick = Some(n);
                                }
                            }
                        });
                        if pick.is_some() {
                            self.pick(pick);
                        }
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        if self.lines.is_empty() {
                            ui.weak("Pick a filament on the left.");
                            return;
                        }
                        egui::Grid::new("cmp").striped(true).num_columns(5).show(ui, |ui| {
                            ui.strong("Setting");
                            ui.strong("Preset");
                            ui.strong("Maker");
                            ui.strong("Use");
                            ui.strong("Why");
                            ui.end_row();
                            for l in &mut self.lines {
                                ui.label(l.label);
                                ui.monospace(&l.preset);
                                ui.monospace(&l.maker);
                                if l.values.is_empty() {
                                    ui.label("");
                                } else {
                                    ui.checkbox(&mut l.adopt, "");
                                }
                                ui.weak(&l.reason);
                                ui.end_row();
                            }
                        });
                        ui.add_space(6.0);
                        ui.weak("Flow ratio, pressure advance and max volumetric speed come from calibrating and are not changed.");
                        let values: Vec<(String, String)> = self.lines.iter().filter(|l| l.adopt).flat_map(|l| l.values.clone()).collect();
                        ui.horizontal(|ui| {
                            let blocked = [(self.working, "Saving…"), (values.is_empty(), "Nothing ticked.")];
                            if crate::ui_util::gated(ui, &blocked, egui::Button::new("Use ticked values"))
                                .on_hover_text("Write them into the preset (backed up first). Creality Print shows them after a restart.")
                                .clicked()
                            {
                                save = Some(Save { name: self.name.clone(), values, push: false });
                            }
                            if self.working {
                                ui.spinner();
                            }
                        });
                    });
                });
            });
        if save.is_some() {
            self.working = true;
            self.error = None;
        }
        save
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn eff(v: Value) -> Json {
        match v {
            Value::Object(m) => m,
            _ => unreachable!(),
        }
    }

    fn esun() -> Filament {
        serde_json::from_value(json!({
            "id": "x", "manufacturer": "eSUN", "name": "PLA Basic Black", "material": "PLA",
            "density": 1.24, "diameter": 1.75, "weight": 1000.0, "spool_weight": 224.0,
            "extruder_temp": 210.0, "extruder_temp_range": [190.0, 230.0],
            "bed_temp": 60.0, "bed_temp_range": [45.0, 65.0]
        }))
        .unwrap()
    }

    #[test]
    fn keeps_values_inside_the_range_and_fixes_the_rest() {
        let e = eff(json!({
            "nozzle_temperature": ["215"], "nozzle_temperature_initial_layer": ["240"],
            "nozzle_temperature_range_low": ["210"], "nozzle_temperature_range_high": ["230"],
            "textured_plate_temp": ["65"], "filament_density": ["1.25"], "filament_diameter": ["1.75"]
        }));
        let l = suggest(&e, &esun());
        let get = |label: &str| l.iter().find(|x| x.label == label).unwrap();
        assert!(!get("Nozzle °C").adopt);
        assert!(get("First layer °C").adopt);
        assert_eq!(get("First layer °C").values, vec![("nozzle_temperature_initial_layer".to_string(), "210".to_string())]);
        assert!(get("Range °C").adopt);
        assert!(!get("Bed °C").adopt);
        assert!(get("Density g/cm³").adopt);
        assert!(!get("Diameter mm").adopt);
        assert!(get("Filament / spool g").values.is_empty());
    }

    #[test]
    fn best_match_first() {
        let mut other = esun();
        other.name = "PLA+ Black".into();
        other.density = 1.23;
        let db = vec![other, esun()];
        let m = matches(&db, "esun pla", "eSun Pla-Basic");
        assert_eq!(m.len(), 2);
        assert_eq!(m[0].idx, 1);
        assert_eq!(first_query(&eff(json!({"filament_vendor": ["Generic"], "filament_type": ["PLA"]}))), "PLA");
    }
}
