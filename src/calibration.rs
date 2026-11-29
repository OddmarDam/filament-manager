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
}

pub const ORDER: [Step; 6] = [Step::Temperature, Step::FlowPass1, Step::FlowPass2, Step::PressureAdvance, Step::MaxFlow, Step::Retraction];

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
                    "Calibration ▸ Pressure advance. Choose \"Pattern\" (or \"Line\") with the default range 0 – 0.08 / 0.1, and press OK.",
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
}

/// Current values relevant to calibration.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Current {
    pub flow_ratio: f64,
    pub pressure_advance: f64,
    pub max_volumetric: f64,
    pub nozzle: f64,
    pub retraction: f64,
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

/// `~/.local/share/filament-manager/calibrations.json`: preset name -> results, newest last.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Log(pub BTreeMap<String, Vec<Entry>>);

fn log_path() -> Result<std::path::PathBuf> {
    let d = directories::ProjectDirs::from("", "", "filament-manager").ok_or_else(|| anyhow!("no data dir"))?;
    std::fs::create_dir_all(d.data_dir())?;
    Ok(d.data_dir().join("calibrations.json"))
}

impl Log {
    pub fn load() -> Self {
        log_path().ok().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    pub fn add(preset: &str, e: Entry) -> Result<()> {
        let mut l = Self::load();
        l.0.entry(preset.to_string()).or_default().push(e);
        std::fs::write(log_path()?, serde_json::to_string_pretty(&l)?)?;
        Ok(())
    }
    pub fn last(&self, preset: &str, step: Step) -> Option<&Entry> {
        self.0.get(preset)?.iter().rev().find(|e| e.step == step)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cur() -> Current {
        Current { flow_ratio: 0.98, pressure_advance: 0.035, max_volumetric: 12.0, nozzle: 210.0, retraction: 0.8 }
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
