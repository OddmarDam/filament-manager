//! Calibration helper window.

use crate::calibrate::Save;
use crate::calibration::{self, Entry, Input, Log, ORDER, Step};
use crate::cp_store::CpStore;
use eframe::egui::{self, Color32, RichText};

const RED: Color32 = Color32::from_rgb(0xd9, 0x53, 0x4f);
const GREEN: Color32 = Color32::from_rgb(0x4c, 0xa8, 0x6a);

pub struct Helper {
    pub preset: String,
    step: Step,
    value: f64,
    tower: bool,
    start: f64,
    stepv: f64,
    height: f64,
    push: bool,
    log: Log,
    /// When the log file had last changed as it was read.
    log_at: Option<std::time::SystemTime>,
    /// Shrinkage: designed cube size and measured X, Y, Z.
    size: f64,
    mx: f64,
    my: f64,
    mz: f64,
    pub working: bool,
    pub error: Option<String>,
    /// Shown after a successful save.
    pub done: Option<String>,
    pending: Option<Entry>,
    slicer: crate::cp_store::Slicer,
}

impl Helper {
    pub fn new(preset: &str) -> Self {
        let mut h = Helper {
            preset: preset.to_string(),
            step: Step::FlowPass1,
            value: 0.0,
            tower: false,
            start: 0.0,
            stepv: 0.0,
            height: 0.0,
            push: true,
            size: 100.0,
            mx: 0.0,
            my: 0.0,
            mz: 0.0,
            log: Log::load(),
            log_at: Log::stamp(),
            working: false,
            error: None,
            done: None,
            pending: None,
            slicer: Default::default(),
        };
        h.step = h.next_step();
        h.reset_inputs(None);
        h
    }

    /// First non-optional step without a result, else pass 1.
    fn next_step(&self) -> Step {
        ORDER
            .into_iter()
            .find(|s| !s.guide().optional && self.log.last(&self.preset, *s).is_none())
            .unwrap_or(Step::FlowPass1)
    }

    fn reset_inputs(&mut self, cur: Option<&calibration::Current>) {
        self.error = None;
        match self.step {
            Step::Temperature => {
                self.tower = false;
                self.value = cur.map(|c| c.nozzle).unwrap_or(210.0);
            }
            Step::FlowPass1 | Step::FlowPass2 => {
                self.tower = false;
                self.value = 0.0;
            }
            Step::PressureAdvance => {
                self.value = cur.map(|c| c.pressure_advance).unwrap_or(0.04);
                (self.start, self.stepv, self.height) = (0.0, 0.002, 0.0);
            }
            Step::MaxFlow => {
                self.tower = true;
                (self.start, self.stepv, self.height) = (5.0, 0.5, 0.0);
            }
            Step::Retraction => {
                self.tower = true;
                (self.start, self.stepv, self.height) = (0.0, 0.1, 0.0);
            }
            Step::Shrinkage => {
                self.tower = false;
                (self.size, self.mx, self.my, self.mz) = (100.0, 0.0, 0.0, 0.0);
            }
            Step::Tolerance => {
                self.tower = false;
            }
        }
    }

    /// Read the calibration log again (another computer added to it, or the folder changed).
    pub fn reload_log(&mut self) {
        self.log = Log::load();
        self.log_at = Log::stamp();
    }

    /// Called by the app once the values are saved.
    pub fn saved(&mut self, msg: &str) {
        self.working = false;
        if let Some(e) = self.pending.take() {
            if let Err(err) = Log::add(&self.preset, e.clone()) {
                self.error = Some(format!("The values are saved in the preset, but not in the calibration log: {err:#}"));
            }
            self.reload_log();
            let next = ORDER.iter().position(|s| *s == e.step).and_then(|i| ORDER.get(i + 1)).copied();
            self.done = Some(format!(
                "Saved: {}. {msg}\nRestart {} before the next test, so it uses the new value.",
                e.summary,
                self.slicer.name()
            ));
            if let Some(n) = next {
                self.step = n;
            }
            self.reset_inputs(None);
        }
    }

    pub fn failed(&mut self, e: &str) {
        self.working = false;
        self.pending = None;
        self.error = Some(e.to_string());
    }

    /// Returns the values to save (and update on the printer if asked).
    pub fn ui(&mut self, ui: &mut egui::Ui, store: &CpStore, nozzle: &str, on_printer: &dyn Fn(&str) -> bool, printing: bool) -> Option<Save> {
        if Log::changed_since(self.log_at) {
            self.reload_log();
        }
        let mut out = None;
        ui.style_mut().interaction.selectable_labels = false;
        self.slicer = store.slicer;
        let presets: Vec<String> = store
            .user
            .iter()
            .filter(|p| crate::model::nozzle_of(&p.name).is_none_or(|n| n == nozzle))
            .map(|p| p.name.clone())
            .collect();

        ui.horizontal(|ui| {
            ui.strong("Filament");
            let before = self.preset.clone();
            egui::ComboBox::from_id_salt("cal-preset").selected_text(&self.preset).width(380.0).show_ui(ui, |ui| {
                for p in &presets {
                    ui.selectable_value(&mut self.preset, p.clone(), p);
                }
            });
            if self.preset != before {
                self.done = None;
                self.step = self.next_step();
                self.push = on_printer(&self.preset);
                let cur = calibration::current(store, &self.preset);
                self.reset_inputs(cur.as_ref());
            }
        });
        let Some(cur) = calibration::current(store, &self.preset) else {
            ui.colored_label(RED, "Pick one of your filament presets.");
            return None;
        };
        ui.weak(format!(
            "Now: flow {}  ·  PA {}  ·  max {} mm³/s  ·  nozzle {} °C  ·  retraction {} mm",
            cur.flow_ratio, cur.pressure_advance, cur.max_volumetric, cur.nozzle, cur.retraction
        ));
        ui.separator();

        ui.columns(2, |cols| {
            // Steps
            let ui = &mut cols[0];
            ui.strong("Steps, in this order");
            for s in ORDER {
                let g = s.guide();
                let last = self.log.last(&self.preset, s);
                let mark = match last {
                    Some(_) => "✔",
                    None if g.optional => "○",
                    None => "●",
                };
                let label = format!("{mark}  {}{}", g.title, if g.optional { " (optional)" } else { "" });
                let r = ui.selectable_label(self.step == s, label);
                if let Some(e) = last {
                    ui.indent(("done", s as u8), |ui| {
                        ui.small(format!("{}: {}", e.date, e.summary));
                    });
                }
                if r.clicked() && !self.working {
                    self.step = s;
                    self.done = None;
                    self.reset_inputs(Some(&cur));
                }
            }
            ui.add_space(8.0);
            ui.small("✔ done   ● to do   ○ optional");

            // Current step
            let ui = &mut cols[1];
            // Not justified: columns stretch wrapped lines to the full width otherwise.
            ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
              egui::ScrollArea::vertical().id_salt("cal-step").auto_shrink([false, false]).show(ui, |ui| {
                let g = self.step.guide();
                ui.heading(g.title);
                ui.label(g.why);
                ui.add_space(4.0);
                for (i, line) in g.how.iter().enumerate() {
                    ui.label(format!("{}. {}", i + 1, line.replace("Creality Print", store.slicer.name())));
                }
                if store.slicer == crate::cp_store::Slicer::Orca && matches!(self.step, Step::FlowPass1 | Step::FlowPass2) {
                    ui.weak("OrcaSlicer also has \"YOLO\" flow tests in the same menu. Use Pass 1 and Pass 2 here; their numbers work with this calculation.");
                }
                ui.add_space(4.0);
                ui.label(RichText::new(format!("Enter: {}", g.read)).strong());
                if self.step == Step::Tolerance {
                    return; // guidance only
                }

                if self.step == Step::PressureAdvance {
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut self.tower, false, "Pattern / line (read the value)");
                        ui.radio_value(&mut self.tower, true, "Tower (height)");
                    });
                }
                ui.horizontal(|ui| {
                    if self.step == Step::Shrinkage {
                        for (label, v) in [("size", &mut self.size), ("X", &mut self.mx), ("Y", &mut self.my), ("Z", &mut self.mz)] {
                            ui.label(label);
                            ui.add(egui::DragValue::new(v).speed(0.05).range(0.0..=400.0).max_decimals(2).suffix(" mm"));
                        }
                    } else if self.tower {
                        ui.label("start");
                        ui.add(egui::DragValue::new(&mut self.start).speed(0.01).max_decimals(4));
                        ui.label("step / mm");
                        ui.add(egui::DragValue::new(&mut self.stepv).speed(0.001).max_decimals(4));
                        ui.label("height mm");
                        ui.add(egui::DragValue::new(&mut self.height).speed(0.1).range(0.0..=300.0).max_decimals(1));
                    } else {
                        let (label, speed, decimals) = match self.step {
                            Step::Temperature => ("°C", 1.0, 0),
                            Step::FlowPass1 | Step::FlowPass2 => ("block number", 1.0, 0),
                            _ => ("value", 0.001, 4),
                        };
                        ui.label(label);
                        ui.add(egui::DragValue::new(&mut self.value).speed(speed).max_decimals(decimals));
                    }
                });

                let input = if self.step == Step::Shrinkage {
                    Input::Measured { size: self.size, x: self.mx, y: self.my, z: self.mz }
                } else if self.tower {
                    Input::Tower { start: self.start, step: self.stepv, height: self.height }
                } else {
                    Input::Value(self.value)
                };
                let res = calibration::result(self.step, &cur, &input);
                match &res {
                    Ok((_, summary)) => {
                        ui.label(RichText::new(format!("→ {summary}")).color(GREEN));
                    }
                    Err(e) => {
                        ui.colored_label(RED, e.to_string());
                    }
                }
                let mut push = self.push && !printing;
                if crate::ui_util::gated(ui, &[(printing, "The printer is printing; update its list after the print (Update on printer list).")], egui::Checkbox::new(&mut push, "Also update the printer's filament list (touchscreen restarts ~30 s)")).changed() {
                    self.push = push;
                }
                ui.horizontal(|ui| {
                    let invalid = res.as_ref().err().map(|e| format!("{e:#}"));
                    let blocked = [(self.working, "Saving…"), (invalid.is_some(), invalid.as_deref().unwrap_or(""))];
                    if crate::ui_util::gated(ui, &blocked, egui::Button::new("Save to the preset")).clicked() {
                        let (values, summary) = res.as_ref().unwrap().clone();
                        self.pending = Some(Entry {
                            step: self.step,
                            date: chrono::Local::now().format("%Y-%m-%d").to_string(),
                            input: input.clone(),
                            values: values.clone(),
                            summary,
                        });
                        self.working = true;
                        self.done = None;
                        self.error = None;
                        out = Some(Save { name: self.preset.clone(), values, push: self.push && !printing });
                    }
                    if self.working {
                        ui.spinner();
                    }
                });
                if let Some(d) = &self.done {
                    ui.colored_label(GREEN, d);
                }
                if let Some(e) = &self.error {
                    ui.colored_label(RED, e);
                }
              });
            });
        });
        out
    }
}
