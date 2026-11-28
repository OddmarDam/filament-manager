//! Build a Creality Print user preset from a SpoolmanDB entry and write it.
//!
//! The preset inherits from a K2 system preset (like `Elegoo PLA.json` does), so it only
//! stores what differs; K2-specific g-code, fans and speeds stay with Creality's parent.

use crate::cp_store::{CpStore, Json, Preset, first_str};
use crate::spoolman::{self, Filament};
use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub name: String,
    pub vendor: String,
    pub material: String,
    pub parent: String,
    pub color: String,
    pub nozzle: f64,
    pub first_layer: f64,
    pub range_low: f64,
    pub range_high: f64,
    pub bed: f64,
    pub density: f64,
    pub cost: Option<f64>,
    /// Calibration values; None keeps the parent's until you calibrate.
    pub flow_ratio: Option<f64>,
    pub pressure_advance: Option<f64>,
    pub max_volumetric: Option<f64>,
    pub notes: String,
}

pub fn fmt(n: f64) -> String {
    if n.fract() == 0.0 { format!("{}", n as i64) } else { format!("{n}") }
}

fn num(eff: &Json, key: &str) -> Option<f64> {
    first_str(eff.get(key))?.trim_end_matches('%').parse().ok()
}

/// "Generic PLA @Creality K2 Pro 0.4 nozzle" for PLA, else any K2 preset of that type.
pub fn pick_parent<'a>(store: &'a CpStore, material: &str, printer: &str) -> Option<&'a Preset> {
    let candidates: Vec<&Preset> = store
        .system_for_printer(printer)
        .filter(|p| first_str(store.resolve(p).get("filament_type")).is_some_and(|t| t.eq_ignore_ascii_case(material)))
        .collect();
    let generic = format!("Generic {material} @");
    candidates
        .iter()
        .find(|p| p.name.to_lowercase().starts_with(&generic.to_lowercase()))
        .or_else(|| candidates.first())
        .copied()
}

pub fn parents_for<'a>(store: &'a CpStore, material: &str, printer: &str) -> Vec<&'a Preset> {
    store
        .system_for_printer(printer)
        .filter(|p| first_str(store.resolve(p).get("filament_type")).is_some_and(|t| t.eq_ignore_ascii_case(material)))
        .collect()
}

pub fn from_spoolman(store: &CpStore, db: &[Filament], f: &Filament, printer: &str) -> Result<Draft> {
    let parent = pick_parent(store, &f.material, printer)
        .ok_or_else(|| anyhow!("Creality Print has no {} preset for {printer} to build on", f.material))?;
    let eff = store.resolve(parent);
    let nozzle = f.extruder_temp.or_else(|| num(&eff, "nozzle_temperature")).unwrap_or(210.0);
    let (lo, hi) = match f.extruder_temp_range {
        Some([a, b]) => (a, b),
        None => (
            num(&eff, "nozzle_temperature_range_low").unwrap_or(nozzle - 20.0),
            num(&eff, "nozzle_temperature_range_high").unwrap_or(nozzle + 20.0),
        ),
    };
    let mut notes = format!("Baseline from SpoolmanDB {}", f.id);
    if let (Some(w), Some(s)) = (f.weight, f.spool_weight) {
        notes += &format!(" ({} g on a {} g spool)", fmt(w), fmt(s));
    }
    Ok(Draft {
        name: spoolman::suggested_name(db, f),
        vendor: spoolman::nice_vendor(&f.manufacturer),
        material: f.material.clone(),
        parent: parent.name.clone(),
        color: f.color().unwrap_or_else(|| "#808080".into()),
        nozzle,
        first_layer: nozzle,
        range_low: lo,
        range_high: hi,
        bed: f.bed_temp.or_else(|| num(&eff, "textured_plate_temp")).unwrap_or(60.0),
        density: f.density,
        cost: None,
        flow_ratio: None,
        pressure_advance: None,
        max_volumetric: None,
        notes,
    })
}

/// A blank draft on top of a parent preset: the parent's values, the user's name and vendor.
pub fn manual(store: &CpStore, vendor: &str, material: &str, printer: &str) -> Result<Draft> {
    let parent = pick_parent(store, material, printer)
        .ok_or_else(|| anyhow!("Creality Print has no {material} preset for {printer} to build on"))?;
    let eff = store.resolve(parent);
    let nozzle = num(&eff, "nozzle_temperature").unwrap_or(210.0);
    Ok(Draft {
        name: format!("{} {}", vendor.trim(), material).trim().to_string(),
        vendor: vendor.trim().to_string(),
        material: material.to_string(),
        parent: parent.name.clone(),
        color: "#808080".into(),
        nozzle,
        first_layer: num(&eff, "nozzle_temperature_initial_layer").unwrap_or(nozzle),
        range_low: num(&eff, "nozzle_temperature_range_low").unwrap_or(nozzle - 20.0),
        range_high: num(&eff, "nozzle_temperature_range_high").unwrap_or(nozzle + 20.0),
        bed: num(&eff, "textured_plate_temp").unwrap_or(60.0),
        density: num(&eff, "filament_density").unwrap_or(1.24),
        cost: None,
        flow_ratio: None,
        pressure_advance: None,
        max_volumetric: None,
        notes: String::new(),
    })
}

/// Materials Creality Print has K2 presets for (PLA, PETG, PETG-CF, ...).
pub fn materials(store: &CpStore, printer: &str) -> Vec<String> {
    let mut v: Vec<String> = store
        .system_for_printer(printer)
        .filter_map(|p| first_str(store.resolve(p).get("filament_type")))
        .collect();
    v.sort();
    v.dedup();
    v
}

/// The settings this filament sets, as Creality Print stores them (arrays of strings).
pub fn settings(d: &Draft) -> Vec<(&'static str, Value)> {
    let s = |n: f64| json!([fmt(n)]);
    let mut v = vec![
        ("filament_vendor", json!([d.vendor])),
        ("nozzle_temperature", s(d.nozzle)),
        ("nozzle_temperature_initial_layer", s(d.first_layer)),
        ("nozzle_temperature_range_low", s(d.range_low)),
        ("nozzle_temperature_range_high", s(d.range_high)),
        ("hot_plate_temp", s(d.bed)),
        ("hot_plate_temp_initial_layer", s(d.bed)),
        ("textured_plate_temp", s(d.bed)),
        ("textured_plate_temp_initial_layer", s(d.bed)),
        ("filament_density", s(d.density)),
        ("default_filament_colour", json!([d.color])),
        ("filament_notes", json!([d.notes])),
    ];
    if let Some(c) = d.cost {
        v.push(("filament_cost", s(c)));
    }
    if let Some(f) = d.flow_ratio {
        v.push(("filament_flow_ratio", s(f)));
    }
    if let Some(k) = d.pressure_advance {
        v.push(("pressure_advance", s(k)));
        v.push(("enable_pressure_advance", json!(["1"])));
    }
    if let Some(m) = d.max_volumetric {
        v.push(("filament_max_volumetric_speed", s(m)));
    }
    v
}

/// Preset JSON with only the keys that differ from the parent.
pub fn preset_json(store: &CpStore, d: &Draft) -> Result<(Json, String)> {
    let parent = store.find(&d.parent).ok_or_else(|| anyhow!("parent preset {} not found", d.parent))?;
    let eff = store.resolve(parent);
    let base_id = parent.raw.get("setting_id").and_then(Value::as_str).unwrap_or("").to_string();
    let mut out = Json::new();
    for (k, v) in settings(d) {
        if eff.get(k) != Some(&v) {
            out.insert(k.into(), v);
        }
    }
    if !base_id.is_empty() {
        out.insert("base_id".into(), json!(base_id));
    }
    out.insert("filament_settings_id".into(), json!([d.name]));
    out.insert("from".into(), json!("User"));
    out.insert("inherits".into(), json!(d.parent));
    out.insert("name".into(), json!(d.name));
    if let Some(v) = parent.raw.get("version") {
        out.insert("version".into(), v.clone());
    }
    Ok((out, base_id))
}

pub fn validate(store: &CpStore, d: &Draft) -> Result<()> {
    let name = d.name.trim();
    if name.is_empty() {
        return Err(anyhow!("give the preset a name"));
    }
    if name.contains('/') || name.contains('\\') {
        return Err(anyhow!("the name can't contain / or \\"));
    }
    if store.system.contains_key(name) {
        return Err(anyhow!("a Creality system preset already has that name"));
    }
    if !(150.0..=350.0).contains(&d.nozzle) || !(150.0..=350.0).contains(&d.first_layer) {
        return Err(anyhow!("nozzle temperature looks wrong"));
    }
    if d.range_low > d.range_high || d.nozzle < d.range_low || d.nozzle > d.range_high {
        return Err(anyhow!("nozzle temperature must sit inside the range"));
    }
    if !(0.0..=130.0).contains(&d.bed) {
        return Err(anyhow!("bed temperature looks wrong"));
    }
    if !(0.5..=3.0).contains(&d.density) {
        return Err(anyhow!("density looks wrong"));
    }
    if d.flow_ratio.is_some_and(|f| !(0.5..=1.5).contains(&f)) {
        return Err(anyhow!("flow ratio looks wrong (0.5–1.5)"));
    }
    if d.pressure_advance.is_some_and(|k| !(0.0..=1.0).contains(&k)) {
        return Err(anyhow!("pressure advance looks wrong (0–1)"));
    }
    if d.max_volumetric.is_some_and(|m| !(1.0..=100.0).contains(&m)) {
        return Err(anyhow!("max volumetric speed looks wrong"));
    }
    Ok(())
}

/// Is Creality Print running? It rewrites its presets on exit, so we never write while it runs.
pub fn creality_print_running() -> bool {
    let me = std::process::id().to_string();
    let Ok(rd) = std::fs::read_dir("/proc") else { return false };
    rd.flatten().any(|e| {
        let pid = e.file_name().to_string_lossy().to_string();
        pid.chars().all(|c| c.is_ascii_digit())
            && pid != me
            && std::fs::read(e.path().join("cmdline"))
                .map(|c| {
                    let c = String::from_utf8_lossy(&c);
                    c.starts_with("/app/CrealityPrint") || c.contains("/CrealityPrint\0") || c.contains("bin/CrealityPrint")
                })
                .unwrap_or(false)
    })
}

/// Write `<name>.json` + `.info` into the user's filament folder. Returns the JSON path.
pub fn write(store: &CpStore, d: &Draft, overwrite: bool) -> Result<PathBuf> {
    validate(store, d)?;
    // With "sync user presets" off, Creality Print only writes a preset when you save it there,
    // so writing a new file while it runs is safe; it shows up after Creality Print restarts.
    let uid = store.user_id.clone().unwrap_or_else(|| "default".into());
    let dir = store.root.join("user").join(&uid).join("filament");
    std::fs::create_dir_all(&dir)?;
    let name = d.name.trim();
    let path = dir.join(format!("{name}.json"));
    if path.exists() {
        if !overwrite {
            return Err(anyhow!("a preset called \"{name}\" already exists"));
        }
        crate::backup::copy_files(&[path.clone(), path.with_extension("info")], "preset-overwrite")?;
    }
    let (j, base_id) = preset_json(store, &Draft { name: name.to_string(), ..d.clone() })?;
    std::fs::write(&path, serde_json::to_string_pretty(&Value::Object(j))?)?;
    let info = format!(
        "sync_info = \nuser_id = {}\nsetting_id = \nbase_id = {}\nupdated_time = {}\n",
        if uid == "default" { "" } else { &uid },
        base_id,
        chrono::Utc::now().timestamp()
    );
    std::fs::write(path.with_extension("info"), info)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn store() -> CpStore {
        CpStore::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp")).unwrap()
    }
    fn anycubic() -> (Vec<Filament>, Filament) {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/spoolman/anycubic_pla.json");
        let db = spoolman::parse(&std::fs::read_to_string(p).unwrap()).unwrap();
        let f = db.iter().find(|f| f.name == "Basic Black").unwrap().clone();
        (db, f)
    }

    #[test]
    fn draft_from_spoolman() {
        let s = store();
        let (db, f) = anycubic();
        let d = from_spoolman(&s, &db, &f, "Creality K2 Pro 0.4 nozzle").unwrap();
        assert_eq!(d.name, "Anycubic PLA Basic");
        assert_eq!(d.parent, "Generic PLA @Creality K2 Pro 0.4 nozzle");
        assert_eq!((d.nozzle, d.bed, d.density), (210.0, 60.0, 1.24));
        assert_eq!(d.color, "#212721");
        validate(&s, &d).unwrap();

        let (j, base_id) = preset_json(&s, &d).unwrap();
        assert_eq!(base_id, "GFSA04");
        assert_eq!(j["inherits"], "Generic PLA @Creality K2 Pro 0.4 nozzle");
        assert_eq!(j["nozzle_temperature"], json!(["210"]));
        assert_eq!(j["textured_plate_temp"], json!(["60"]));
        assert_eq!(j["filament_vendor"], json!(["Anycubic"]));
        // Only overrides: nothing equal to the parent is stored.
        let parent = s.resolve(s.find(&d.parent).unwrap());
        for (k, v) in &j {
            if !["name", "inherits", "from", "version", "filament_settings_id", "base_id"].contains(&k.as_str()) {
                assert_ne!(parent.get(k), Some(v), "{k} equals the parent");
            }
        }
    }

    #[test]
    fn rejects_bad_drafts() {
        let s = store();
        let (db, f) = anycubic();
        let d = from_spoolman(&s, &db, &f, "Creality K2 Pro 0.4 nozzle").unwrap();
        assert!(validate(&s, &Draft { name: "".into(), ..d.clone() }).is_err());
        assert!(validate(&s, &Draft { name: "Generic PLA @Creality K2 Pro 0.4 nozzle".into(), ..d.clone() }).is_err());
        assert!(validate(&s, &Draft { nozzle: 250.0, ..d.clone() }).is_err()); // outside 190-230 range
        assert!(validate(&s, &Draft { name: "a/b".into(), ..d }).is_err());
    }
}

/// The file of a user preset (top level or `base/`).
pub fn user_file(store: &CpStore, name: &str) -> Result<PathBuf> {
    store
        .user
        .iter()
        .find(|p| p.name == name)
        .map(|p| p.path.clone())
        .ok_or_else(|| anyhow!("no user preset called \"{name}\""))
}

/// Delete a user preset (.json + .info), after copying both to a backup folder.
pub fn delete(store: &CpStore, name: &str) -> Result<PathBuf> {
    let path = user_file(store, name)?;
    let info = path.with_extension("info");
    let bdir = crate::backup::copy_files(&[path.clone(), info.clone()], "preset-delete")?;
    std::fs::remove_file(&path)?;
    if info.exists() {
        std::fs::remove_file(&info)?;
    }
    Ok(bdir)
}

/// Set single settings in a user preset file (values stored as one-element string arrays).
pub fn set_values(store: &CpStore, name: &str, values: &[(&str, &str)]) -> Result<PathBuf> {
    let path = user_file(store, name)?;
    let bdir = crate::backup::copy_files(&[path.clone(), path.with_extension("info")], "preset-edit")?;
    let mut j: Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    let o = j.as_object_mut().ok_or_else(|| anyhow!("preset is not a JSON object"))?;
    for (k, v) in values {
        o.insert(k.to_string(), json!([v]));
    }
    std::fs::write(&path, serde_json::to_string_pretty(&j)?)?;
    Ok(bdir)
}
