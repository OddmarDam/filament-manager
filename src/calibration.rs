//! Calibration helper: guides through the slicer's built-in calibration prints (Creality Print or OrcaSlicer) in a sensible
//! order, asks for what you read off the print, works out the new setting and saves it.
//!
//! The tests themselves come from Creality Print (Calibration menu, OrcaSlicer lineage):
//! - Flow rate pass 1 / pass 2: blocks named by a percent modifier; the printed flow is
//!   `flow_ratio * (1 + modifier/100)`, so the new flow ratio is that for the best block.
//! - Temperature: a tower, 5 °C per block, the temperature is printed on each block.
//! - Pressure advance: line/pattern tests print the PA value next to each line; the tower
//!   changes PA with height: `start + height_mm * step`.
//! - Max flowrate: a tower whose volumetric speed rises with height: `start + height_mm * step`.
//! - Retraction distance: a tower; read the distance at the cleanest height.
//! - Shrinkage: measure a printed cube; `filament_shrink` (X/Y) and
//!   `filament_shrinkage_compensation_z` are "measured / designed" in percent, e.g. 99.5%.
//! - Tolerance test: only guidance; its result belongs in the process preset (X-Y hole
//!   compensation), which this app doesn't edit.

use crate::cp_store::{CpStore, first_str};
use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Step {
    Temperature,
    FlowPass1,
    FlowPass2,
    PressureAdvance,
    MaxFlow,
    Retraction,
    Shrinkage,
    Tolerance,
}

pub const ORDER: [Step; 8] = [
    Step::Temperature,
    Step::FlowPass1,
    Step::FlowPass2,
    Step::PressureAdvance,
    Step::MaxFlow,
    Step::Shrinkage,
    Step::Retraction,
    Step::Tolerance,
];

pub struct Guide {
    pub title: &'static str,
    pub optional: bool,
    pub why: &'static str,
    pub how: &'static [&'static str],
    pub read: &'static str,
}

impl Step {
    pub fn guide(self) -> Guide {
        match self {
            Step::Temperature => Guide {
                title: "Temperature",
                optional: true,
                why: "Finds the nozzle temperature with the best surface, bridges and layer bonding. Worth doing for a new brand; skip it if the maker's temperature prints well.",
                how: &[
                    "In Creality Print, select this filament preset and the CFS slot it's in.",
                    "Calibration ▸ Temperature. Keep the suggested range (it follows the filament type) and press OK.",
                    "Slice and print the tower. Each block shows its temperature.",
                ],
                read: "The temperature of the best-looking block (clean overhangs, no stringing, good surface).",
            },
            Step::FlowPass1 => Guide {
                title: "Flow rate, pass 1",
                optional: false,
                why: "Sets how much plastic is pushed out. Too much gives rough, ridged top surfaces; too little gives gaps.",
                how: &[
                    "In Creality Print, select this filament preset and its CFS slot.",
                    "Calibration ▸ Flow rate ▸ Pass 1. Slice and print (9 small blocks).",
                    "Look at the top surfaces, ideally with light from the side. Pick the smoothest one, without gaps and without ridges.",
                ],
                read: "The number on the best block (from -20 to 20).",
            },
            Step::FlowPass2 => Guide {
                title: "Flow rate, pass 2",
                optional: false,
                why: "Fine-tunes the flow in 1 % steps around the pass 1 result.",
                how: &[
                    "Restart Creality Print first, so it loads the flow ratio saved from pass 1.",
                    "Select this filament preset and its CFS slot.",
                    "Calibration ▸ Flow rate ▸ Pass 2. Slice and print.",
                    "Pick the smoothest top surface again.",
                ],
                read: "The number on the best block (from -9 to 0).",
            },
            Step::PressureAdvance => Guide {
                title: "Pressure advance",
                optional: false,
                why: "Compensates for pressure in the nozzle so corners stay sharp and lines keep an even width when the speed changes.",
                how: &[
                    "Restart Creality Print if you changed the flow since it started.",
                    "Select this filament preset and its CFS slot.",
                    "Calibration ▸ Pressure advance. Extruder type: DDE (the K2 Pro is direct drive). Method: \"PA Pattern\" (or \"PA Line\").",
                    "Set Start PA 0, End PA 0.08, PA step 0.005 (the step must be smaller than the range), and press OK.",
                    "Print it. Each pattern or line has its PA value printed next to it.",
                    "With \"Tower\" instead: measure the height (mm) where the corners look best.",
                ],
                read: "The PA value of the sharpest corners / most even line, or the tower height.",
            },
            Step::MaxFlow => Guide {
                title: "Max volumetric speed",
                optional: false,
                why: "The most plastic per second the hot end can melt for this filament. The slicer slows down to stay under it.",
                how: &[
                    "Select this filament preset and its CFS slot.",
                    "Calibration ▸ Max flowrate. Note the start value and step in the dialog (defaults are fine), then print.",
                    "Find the height where the walls start to look rough, thin or gappy, and measure it from the bed with calipers.",
                ],
                read: "The start and step from the dialog, and the height (mm) where it starts to fail.",
            },
            Step::Retraction => Guide {
                title: "Retraction distance",
                optional: true,
                why: "Reduces stringing between parts. Only needed if this filament strings.",
                how: &[
                    "Select this filament preset and its CFS slot.",
                    "Calibration ▸ Retraction test ▸ Retraction distance test. Note the start and step in the dialog, then print.",
                    "Find the lowest height with no strings and measure it.",
                ],
                read: "Start and step from the dialog, and the height (mm) with clean travel.",
            },
            Step::Shrinkage => Guide {
                title: "Shrinkage",
                optional: true,
                why: "Some filaments shrink as they cool, so parts come out slightly small. It matters most for PETG, ABS/ASA, nylon and filled filaments (CF, GF); PLA rarely needs it.",
                how: &[
                    "Print a calibration cube of 50–100 mm with this filament (scale up a 20 mm cube if that's what you have; small cubes hide shrinkage).",
                    "Let it cool completely, then measure X, Y and Z with calipers across the middle of each side.",
                ],
                read: "The cube's designed size and the X, Y and Z you measured (mm).",
            },
            Step::Tolerance => Guide {
                title: "Tolerance test",
                optional: true,
                why: "Shows how tightly holes and pegs fit. The result belongs in the process (print) preset, not this filament, so it applies to every filament: do it once per printer and nozzle.",
                how: &[
                    "Calibration ▸ Tolerance Test. It loads a test model; slice and print it with your usual process preset.",
                    "Try each peg in its hole; the tolerance is printed next to each one.",
                    "If only the loose ones fit, holes come out too small: raise Quality ▸ Precision ▸ X-Y hole compensation a little (e.g. +0.05 mm). If even the tightest one wobbles, lower it.",
                    "Make that change in Creality Print's process preset and save it there.",
                ],
                read: "Nothing to enter here: this app doesn't change process presets.",
            },
        }
    }
}

/// What the user typed for a step.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Input {
    /// Temperature °C, a flow modifier %, or a PA value read directly.
    Value(f64),
    /// Tower: start + height_mm * step.
    Tower { start: f64, step: f64, height: f64 },
    /// A printed cube: designed size and measured X, Y, Z (mm).
    Measured { size: f64, x: f64, y: f64, z: f64 },
}

/// Current values relevant to calibration.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Current {
    pub flow_ratio: f64,
    pub pressure_advance: f64,
    pub max_volumetric: f64,
    pub nozzle: f64,
    pub retraction: f64,
    /// `filament_shrink` and `filament_shrinkage_compensation_z`, in percent.
    pub shrink_xy: f64,
    pub shrink_z: f64,
}

pub fn current(store: &CpStore, preset: &str) -> Option<Current> {
    let p = store.find(preset)?;
    let eff = store.resolve(p);
    let n = |k: &str, d: f64| first_str(eff.get(k)).and_then(|s| s.trim_end_matches('%').parse().ok()).unwrap_or(d);
    Some(Current {
        flow_ratio: n("filament_flow_ratio", 1.0),
        pressure_advance: n("pressure_advance", 0.04),
        max_volumetric: n("filament_max_volumetric_speed", 12.0),
        nozzle: n("nozzle_temperature", 210.0),
        retraction: n("filament_retraction_length", 0.8),
        shrink_xy: n("filament_shrink", 100.0),
        shrink_z: n("filament_shrinkage_compensation_z", 100.0),
    })
}

fn r(v: f64, places: i32) -> f64 {
    let f = 10f64.powi(places);
    (v * f).round() / f
}

fn fmt(v: f64) -> String {
    let s = format!("{v:.4}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The settings to write for a result: (key, value) pairs plus a short explanation.
pub fn result(step: Step, cur: &Current, input: &Input) -> Result<(Vec<(String, String)>, String)> {
    let tower = |i: &Input| match i {
        Input::Tower { start, step, height } => start + height * step,
        Input::Value(v) => *v,
        Input::Measured { .. } => f64::NAN,
    };
    match step {
        Step::Temperature => {
            let t = tower(input).round();
            if !(150.0..=350.0).contains(&t) {
                return Err(anyhow!("temperature looks wrong"));
            }
            Ok((
                vec![("nozzle_temperature".into(), fmt(t)), ("nozzle_temperature_initial_layer".into(), fmt(t))],
                format!("nozzle {} → {} °C", fmt(cur.nozzle), fmt(t)),
            ))
        }
        Step::FlowPass1 | Step::FlowPass2 => {
            let Input::Value(m) = input else { return Err(anyhow!("enter the block's number")) };
            let (lo, hi) = if step == Step::FlowPass1 { (-20.0, 20.0) } else { (-10.0, 10.0) };
            if !(lo..=hi).contains(m) {
                return Err(anyhow!("the block numbers go from {lo} to {hi}"));
            }
            let f = r(cur.flow_ratio * (1.0 + m / 100.0), 3);
            Ok((
                vec![("filament_flow_ratio".into(), fmt(f))],
                format!("flow ratio {} × (1 {} {}/100) = {}", fmt(cur.flow_ratio), if *m < 0.0 { "−" } else { "+" }, fmt(m.abs()), fmt(f)),
            ))
        }
        Step::PressureAdvance => {
            let k = r(tower(input), 4);
            if !(0.0..=1.0).contains(&k) {
                return Err(anyhow!("pressure advance looks wrong (0–1)"));
            }
            Ok((
                vec![("pressure_advance".into(), fmt(k)), ("enable_pressure_advance".into(), "1".into())],
                format!("pressure advance {} → {} (and turned on)", fmt(cur.pressure_advance), fmt(k)),
            ))
        }
        Step::MaxFlow => {
            let v = tower(input);
            if !(1.0..=100.0).contains(&v) {
                return Err(anyhow!("max volumetric speed looks wrong"));
            }
            // Leave ~10 % margin below where it failed.
            let safe = (v * 0.9 * 2.0).floor() / 2.0;
            Ok((
                vec![("filament_max_volumetric_speed".into(), fmt(safe))],
                format!("fails at {} mm³/s → use {} mm³/s (10 % margin; was {})", fmt(r(v, 2)), fmt(safe), fmt(cur.max_volumetric)),
            ))
        }
        Step::Retraction => {
            let d = r(tower(input), 2);
            if !(0.0..=10.0).contains(&d) {
                return Err(anyhow!("retraction distance looks wrong"));
            }
            Ok((
                vec![("filament_retraction_length".into(), fmt(d))],
                format!("retraction {} → {} mm", fmt(cur.retraction), fmt(d)),
            ))
        }
        Step::Shrinkage => {
            let Input::Measured { size, x, y, z } = *input else { return Err(anyhow!("enter the cube's size and measurements")) };
            if size < 10.0 {
                return Err(anyhow!("enter the cube's designed size (mm)"));
            }
            if x <= 0.0 || y <= 0.0 || z <= 0.0 {
                return Err(anyhow!("enter the measured X, Y and Z"));
            }
            // The cube was printed with the current compensation, so scale from that.
            let xy = r(cur.shrink_xy * (x + y) / 2.0 / size, 2);
            let zz = r(cur.shrink_z * z / size, 2);
            if !(90.0..=110.0).contains(&xy) || !(90.0..=110.0).contains(&zz) {
                return Err(anyhow!("more than 10 % off: check the size and the measurements"));
            }
            Ok((
                vec![
                    ("filament_shrink".into(), format!("{}%", fmt(xy))),
                    ("filament_shrinkage_compensation_z".into(), format!("{}%", fmt(zz))),
                ],
                format!("shrinkage X/Y {}% → {}%, Z {}% → {}%", fmt(cur.shrink_xy), fmt(xy), fmt(cur.shrink_z), fmt(zz)),
            ))
        }
        Step::Tolerance => Err(anyhow!("nothing to save: change X-Y hole compensation in the process preset")),
    }
}

// ---------------------------------------------------------------- log

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    pub step: Step,
    pub date: String,
    pub input: Input,
    pub values: Vec<(String, String)>,
    pub summary: String,
}

/// `calibrations.json` (app data folder or the shared folder): preset name -> results, newest last.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Log(pub BTreeMap<String, Vec<Entry>>);

const LOG_FILE: &str = "calibrations.json";

impl Log {
    pub fn load() -> Self {
        crate::shared::read(LOG_FILE).ok().flatten().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    /// Reads the file again first, so entries another computer added meanwhile are kept.
    pub fn add(preset: &str, e: Entry) -> Result<()> {
        let mut l = Self::load();
        l.0.entry(preset.to_string()).or_default().push(e);
        crate::shared::write(LOG_FILE, &serde_json::to_string_pretty(&l)?)
    }
    /// True when the shared log changed after `since`.
    pub fn changed_since(since: Option<std::time::SystemTime>) -> bool {
        crate::shared::stamp(LOG_FILE).is_some_and(|t| Some(t) != since)
    }
    pub fn stamp() -> Option<std::time::SystemTime> {
        crate::shared::modified(LOG_FILE)
    }
    /// Move `old`'s results to `new` (after any `new` already has). False if `old` had none.
    pub fn rename_in(&mut self, old: &str, new: &str) -> bool {
        let Some(mut v) = self.0.remove(old) else { return false };
        let e = self.0.entry(new.to_string()).or_default();
        e.append(&mut v);
        e.sort_by(|a, b| a.date.cmp(&b.date));
        true
    }
    /// Rename a preset in the saved log. Reads the file again first.
    pub fn rename(old: &str, new: &str) -> Result<bool> {
        let mut l = Self::load();
        if !l.rename_in(old, new) {
            return Ok(false);
        }
        crate::shared::write(LOG_FILE, &serde_json::to_string_pretty(&l)?)?;
        Ok(true)
    }
    pub fn last(&self, preset: &str, step: Step) -> Option<&Entry> {
        self.0.get(preset)?.iter().rev().find(|e| e.step == step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrinkage_from_a_cube() {
        let cur = Current { shrink_xy: 100.0, shrink_z: 100.0, ..Default::default() };
        let (v, _) = result(Step::Shrinkage, &cur, &Input::Measured { size: 100.0, x: 99.4, y: 99.6, z: 99.8 }).unwrap();
        assert_eq!(v, vec![("filament_shrink".to_string(), "99.5%".to_string()), ("filament_shrinkage_compensation_z".to_string(), "99.8%".to_string())]);
        // Printed with 99.5 % already and still 0.2 % small: compensate further.
        let cur = Current { shrink_xy: 99.5, shrink_z: 100.0, ..Default::default() };
        let (v, _) = result(Step::Shrinkage, &cur, &Input::Measured { size: 50.0, x: 49.9, y: 49.9, z: 50.0 }).unwrap();
        assert_eq!(v[0].1, "99.3%");
        assert!(result(Step::Tolerance, &cur, &Input::Value(0.0)).is_err());
    }

    #[test]
    fn log_rename_merges_by_date() {
        let e = |date: &str| Entry { step: Step::FlowPass1, date: date.into(), input: Input::Value(0.0), values: vec![], summary: date.into() };
        let mut l = Log::default();
        l.0.insert("Old".into(), vec![e("2026-11-01"), e("2026-12-03")]);
        l.0.insert("New".into(), vec![e("2026-12-01")]);
        assert!(l.rename_in("Old", "New"));
        assert!(!l.0.contains_key("Old"));
        assert_eq!(l.0["New"].iter().map(|e| e.date.as_str()).collect::<Vec<_>>(), ["2026-11-01", "2026-12-01", "2026-12-03"]);
        assert!(!l.rename_in("Missing", "New"));
    }

    fn cur() -> Current {
        Current { flow_ratio: 0.98, pressure_advance: 0.035, max_volumetric: 12.0, nozzle: 210.0, retraction: 0.8, shrink_xy: 100.0, shrink_z: 100.0 }
    }

    #[test]
    fn flow_passes() {
        let (v, _) = result(Step::FlowPass1, &cur(), &Input::Value(-5.0)).unwrap();
        assert_eq!(v, vec![("filament_flow_ratio".to_string(), "0.931".to_string())]);
        let c2 = Current { flow_ratio: 0.931, ..cur() };
        let (v, _) = result(Step::FlowPass2, &c2, &Input::Value(-3.0)).unwrap();
        assert_eq!(v[0].1, "0.903");
        assert!(result(Step::FlowPass1, &cur(), &Input::Value(25.0)).is_err());
    }

    #[test]
    fn pa_and_towers() {
        let (v, _) = result(Step::PressureAdvance, &cur(), &Input::Value(0.042)).unwrap();
        assert!(v.contains(&("pressure_advance".to_string(), "0.042".to_string())));
        assert!(v.contains(&("enable_pressure_advance".to_string(), "1".to_string())));
        let (v, _) = result(Step::PressureAdvance, &cur(), &Input::Tower { start: 0.0, step: 0.002, height: 21.0 }).unwrap();
        assert_eq!(v[0].1, "0.042");
        // Max flow: 5 + 23 * 0.5 = 16.5 -> 90 % = 14.85 -> rounded down to 14.5
        let (v, s) = result(Step::MaxFlow, &cur(), &Input::Tower { start: 5.0, step: 0.5, height: 23.0 }).unwrap();
        assert_eq!(v[0].1, "14.5");
        assert!(s.contains("16.5"));
        let (v, _) = result(Step::Temperature, &cur(), &Input::Value(215.0)).unwrap();
        assert_eq!(v.len(), 2);
    }
}
