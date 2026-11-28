//! Import a filament profile file (OrcaSlicer / Bambu Studio / Creality Print JSON; they share
//! key names) into a draft on top of a K2 parent preset.

use crate::cp_store::{CpStore, first_str};
use crate::new_filament::{self, Draft};
use anyhow::{Context, Result, anyhow};
use serde_json::{Map, Value};
use std::path::{Path, PathBuf};

fn get(j: &Map<String, Value>, k: &str) -> Option<String> {
    first_str(j.get(k)).map(|s| s.trim().to_string()).filter(|s| !s.is_empty() && s != "nil")
}
fn getf(j: &Map<String, Value>, k: &str) -> Option<f64> {
    get(j, k)?.trim_end_matches('%').parse().ok()
}

pub fn draft_from_json(store: &CpStore, j: &Map<String, Value>, source: &str, printer: &str) -> Result<Draft> {
    let material = get(j, "filament_type").ok_or_else(|| anyhow!("the file has no filament_type; is it a filament profile?"))?;
    let vendor = get(j, "filament_vendor").unwrap_or_default();
    let mut d = new_filament::manual(store, &vendor, &material, printer)?;
    if let Some(n) = get(j, "name").or_else(|| get(j, "filament_settings_id")) {
        d.name = crate::slot_edit::display_name(&n);
    }
    if let Some(v) = getf(j, "nozzle_temperature") {
        d.nozzle = v;
        d.first_layer = v;
    }
    if let Some(v) = getf(j, "nozzle_temperature_initial_layer") {
        d.first_layer = v;
    }
    if let Some(v) = getf(j, "nozzle_temperature_range_low") {
        d.range_low = v;
    }
    if let Some(v) = getf(j, "nozzle_temperature_range_high") {
        d.range_high = v;
    }
    // Keep the range around the nozzle temperature if the file has none.
    d.range_low = d.range_low.min(d.nozzle);
    d.range_high = d.range_high.max(d.nozzle);
    if let Some(v) = getf(j, "textured_plate_temp").or_else(|| getf(j, "hot_plate_temp")) {
        d.bed = v;
    }
    if let Some(v) = getf(j, "filament_density") {
        d.density = v;
    }
    d.cost = getf(j, "filament_cost").filter(|c| *c > 0.0);
    d.flow_ratio = getf(j, "filament_flow_ratio");
    let pa_on = get(j, "enable_pressure_advance").map(|v| v == "1" || v == "true").unwrap_or(true);
    d.pressure_advance = getf(j, "pressure_advance").filter(|_| pa_on);
    d.max_volumetric = getf(j, "filament_max_volumetric_speed");
    if let Some(c) = get(j, "default_filament_colour").or_else(|| get(j, "filament_colour")) {
        if c.len() == 7 && c.starts_with('#') {
            d.color = c.to_ascii_lowercase();
        }
    }
    d.notes = format!("Imported from {source}");
    if let Some(i) = get(j, "inherits") {
        d.notes += &format!(" (it inherited from \"{i}\"; values that came only from that parent are not in the file)");
    }
    Ok(d)
}

pub fn from_file(store: &CpStore, path: &Path, printer: &str) -> Result<Draft> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    if bytes.starts_with(b"PK") {
        return Err(anyhow!("this is a zip bundle; unzip it and pick the filament .json inside"));
    }
    let v: Value = serde_json::from_slice(&bytes).context("not a JSON file")?;
    let j = v.as_object().ok_or_else(|| anyhow!("expected one profile (a JSON object)"))?;
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    draft_from_json(store, j, &name, printer)
}

/// Newest .json files in ~/Downloads, for the picker.
pub fn recent_downloads(limit: usize) -> Vec<PathBuf> {
    let Some(dirs) = directories::UserDirs::new() else { return vec![] };
    let Some(dl) = dirs.download_dir() else { return vec![] };
    let Ok(rd) = std::fs::read_dir(dl) else { return vec![] };
    let mut v: Vec<(std::time::SystemTime, PathBuf)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("json")))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    v.sort_by(|a, b| b.0.cmp(&a.0));
    v.into_iter().take(limit).map(|(_, p)| p).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn imports_an_orca_profile() {
        let store = CpStore::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp")).unwrap();
        let j = json!({
            "type": "filament", "name": "Copymaster3D PETG CF @Bambu Lab X1C", "inherits": "Generic PETG-CF @base",
            "filament_type": ["PLA"], "filament_vendor": ["Copymaster3D"],
            "nozzle_temperature": ["215"], "nozzle_temperature_initial_layer": ["220"],
            "textured_plate_temp": ["55"], "filament_density": ["1.24"], "filament_flow_ratio": ["0.97"],
            "pressure_advance": ["0.03"], "filament_max_volumetric_speed": ["18"], "default_filament_colour": ["#000000"]
        });
        let d = draft_from_json(&store, j.as_object().unwrap(), "x.json", "Creality K2 Pro 0.4 nozzle").unwrap();
        assert_eq!(d.name, "Copymaster3D PETG CF");
        assert_eq!(d.vendor, "Copymaster3D");
        assert_eq!(d.parent, "Generic PLA @Creality K2 Pro 0.4 nozzle");
        assert_eq!((d.nozzle, d.first_layer, d.bed, d.density), (215.0, 220.0, 55.0, 1.24));
        assert_eq!((d.flow_ratio, d.pressure_advance, d.max_volumetric), (Some(0.97), Some(0.03), Some(18.0)));
        assert_eq!(d.color, "#000000");
        assert!(d.notes.contains("Generic PETG-CF @base"));
        new_filament::validate(&store, &d).unwrap();
        let (p, _) = new_filament::preset_json(&store, &d).unwrap();
        assert_eq!(p["filament_flow_ratio"], json!(["0.97"]));
        assert_eq!(p["enable_pressure_advance"], json!(["1"]));
    }

    #[test]
    fn rejects_non_filament_json() {
        let store = CpStore::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp")).unwrap();
        let j = json!({"name": "a printer"});
        assert!(draft_from_json(&store, j.as_object().unwrap(), "x", "Creality K2 Pro 0.4 nozzle").is_err());
    }
}
