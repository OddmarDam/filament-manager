//! Build a slicer user preset (Creality Print or OrcaSlicer) from a SpoolmanDB entry and write it.
//!
//! The preset inherits from a K2 system preset (like `Elegoo PLA.json` does), so it only
//! stores what differs; K2-specific g-code, fans and speeds stay with Creality's parent.

use crate::cp_store::{COLOUR, notes_with_colour, CpStore, Json, Preset, Slicer, first_str};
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
        .ok_or_else(|| anyhow!("{} has no {} preset for {printer} to build on", store.slicer.name(), f.material))?;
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
        .ok_or_else(|| anyhow!("{} has no {material} preset for {printer} to build on", store.slicer.name()))?;
    based_on(store, vendor, material, parent)
}

/// A new preset built on one chosen system preset (its material, temperatures and, until you
/// calibrate, its flow and pressure advance).
pub fn from_system(store: &CpStore, vendor: &str, parent: &str) -> Result<Draft> {
    let p = store.system.get(parent).ok_or_else(|| anyhow!("no system preset \"{parent}\""))?;
    let material = first_str(store.resolve(p).get("filament_type")).unwrap_or_else(|| "PLA".into());
    let mut d = based_on(store, vendor, &material, p)?;
    d.notes = format!("Based on {parent}");
    Ok(d)
}

fn based_on(store: &CpStore, vendor: &str, material: &str, parent: &Preset) -> Result<Draft> {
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

/// The name is also the file name, on every computer that shares the presets. On Windows a `:`
/// would even hide the preset inside another file.
fn check_file_name(name: &str) -> Result<()> {
    match name.chars().find(|c| r#"/\:*?"<>|"#.contains(*c) || c.is_control()) {
        Some(c) => Err(anyhow!("the name can't contain {c}")),
        None => Ok(()),
    }
}

pub fn validate(store: &CpStore, d: &Draft) -> Result<()> {
    let name = d.name.trim();
    if name.is_empty() {
        return Err(anyhow!("give the preset a name"));
    }
    check_file_name(name)?;
    if store.system.contains_key(name) {
        return Err(anyhow!("a {} system preset already has that name", store.slicer.name()));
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


/// Write `<name>.json` + `.info` into the user's filament folder. Returns the JSON path.
pub fn write(store: &CpStore, d: &Draft, overwrite: bool) -> Result<PathBuf> {
    validate(store, d)?;
    // With "sync user presets" off, the slicer only writes a preset when you save it there,
    // so writing a new file while it runs is safe; it shows up after the slicer restarts.
    let name = d.name.trim();
    let (j, base_id) = preset_json(store, &Draft { name: name.to_string(), ..d.clone() })?;
    write_file(store, name, j, &base_id, overwrite)
}

/// Write a preset made on top of a system preset. In OrcaSlicer it becomes a standalone one (see
/// `standalone`), which Orca keeps in the `base` folder.
fn write_file(store: &CpStore, name: &str, j: Json, base_id: &str, overwrite: bool) -> Result<PathBuf> {
    let uid = store.user_id.clone().unwrap_or_else(|| "default".into());
    let fil = store.root.join("user").join(&uid).join("filament");
    let file = format!("{name}.json");
    let (j, base_id, dir, other_dir) = match store.slicer {
        Slicer::Orca => (standalone(store, name, j)?, "", fil.join("base"), fil),
        Slicer::CrealityPrint => (j, base_id, fil.clone(), fil.join("base")),
    };
    let (path, other) = (dir.join(&file), other_dir.join(&file));
    let old: Vec<&PathBuf> = [&path, &other].into_iter().filter(|p| p.exists()).collect();
    // A replaced preset keeps its cloud id, so the slicer updates that cloud copy instead of
    // uploading a second one.
    let mut setting_id = String::new();
    if !old.is_empty() {
        if !overwrite {
            return Err(anyhow!("a preset called \"{name}\" already exists in {}", store.slicer.name()));
        }
        for p in &old {
            crate::backup::copy_files(&[p.to_path_buf(), p.with_extension("info")], "preset-overwrite")?;
        }
        if let Ok(t) = std::fs::read_to_string(old[0].with_extension("info")) {
            setting_id = crate::cp_store::parse_info(&t).setting_id;
        }
    }
    std::fs::create_dir_all(&dir)?;
    std::fs::write(&path, serde_json::to_string_pretty(&Value::Object(j))?)?;
    let logged_in = (uid != "default").then_some(uid.as_str());
    std::fs::write(path.with_extension("info"), info_text(logged_in, &setting_id, base_id))?;
    // The same name in the other folder would be a second preset by that name.
    if other.exists() {
        std::fs::remove_file(&other)?;
        let _ = std::fs::remove_file(other.with_extension("info"));
    }
    Ok(path)
}

/// Keys of a system preset that say what it is, not how to print: never part of a standalone one.
const IDENTITY: &[&str] = &["base_id", "setting_id", "filament_id", "instantiation", "description", "type", "renamed_from", "include"];

/// `j` (overrides on top of a system preset) as a preset with every setting, no parent and a
/// filament id of its own.
///
/// OrcaSlicer's CFS sync finds the right preset by name, but then keeps only its filament id and
/// looks that up among presets without a parent (`PresetBundle::sync_ams_list`, 2.5.4). A preset
/// with a parent has the parent's id, so the sync always ended at "Generic PETG".
fn standalone(store: &CpStore, name: &str, j: Json) -> Result<Json> {
    let parent = j
        .get("inherits")
        .and_then(Value::as_str)
        .and_then(|n| store.find(n))
        .ok_or_else(|| anyhow!("the preset \"{name}\" is based on isn't in {}", store.slicer.name()))?;
    let mut out = store.resolve(parent);
    let version = j.get("version").or_else(|| out.get("version")).cloned();
    out.extend(j);
    out.retain(|k, _| !IDENTITY.contains(&k.as_str()));
    out.insert("filament_id".into(), json!(own_filament_id(store, name)));
    out.insert("filament_settings_id".into(), json!([name]));
    out.insert("from".into(), json!("User"));
    out.insert("inherits".into(), json!(""));
    out.insert("name".into(), json!(name));
    // The colour goes in the notes (see `cp_store::COLOUR`).
    if let Some(c) = first_str(out.remove(COLOUR).as_ref()).filter(|c| c.len() == 7 && c.starts_with('#')) {
        let notes = first_str(out.get("filament_notes")).unwrap_or_default();
        out.insert("filament_notes".into(), json!([notes_with_colour(&notes, Some(&c))]));
    }
    // Orca skips a user preset without a version.
    out.insert("version".into(), version.ok_or_else(|| anyhow!("no {} profile version found", store.slicer.name()))?);
    Ok(out)
}

/// The filament id `name` has, or a new one like Orca's own "Create filament" gives: P + 7 hex
/// digits from the name, which no other preset uses.
fn own_filament_id(store: &CpStore, name: &str) -> String {
    let id = |p: &Preset| p.raw.get("filament_id").and_then(Value::as_str).filter(|s| !s.is_empty()).map(String::from);
    if let Some(i) = store.user.iter().find(|p| p.name == name && p.inherits().is_none()).and_then(id) {
        return i;
    }
    let taken: std::collections::HashSet<String> =
        store.user.iter().filter(|p| p.name != name).chain(store.system.values()).filter_map(id).collect();
    (0..)
        .map(|n| {
            let text = if n == 0 { name.to_string() } else { format!("{name}#{n}") };
            format!("P{}", &format!("{:x}", md5::compute(text))[..7])
        })
        .find(|i| !taken.contains(i))
        .unwrap()
}

/// OrcaSlicer presets the CFS sync can't pick: based straight on a system preset, so without an id
/// of their own. Early ones this app made have no version either, and Orca doesn't load
/// those at all.
pub fn not_standalone(store: &CpStore) -> Vec<String> {
    if store.slicer != Slicer::Orca {
        return vec![];
    }
    store.user.iter().filter(|p| p.inherits().is_some_and(|n| store.system.contains_key(n))).map(|p| p.name.clone()).collect()
}

/// Make `name` (see `not_standalone`) a standalone preset with the same settings. The old files
/// are backed up first.
pub fn make_standalone(store: &CpStore, name: &str) -> Result<PathBuf> {
    if !not_standalone(store).iter().any(|n| n == name) {
        return Err(anyhow!("\"{name}\" isn't an OrcaSlicer preset based on a system preset"));
    }
    let p = store.user.iter().find(|p| p.name == name).unwrap();
    write_file(store, name, p.raw.clone(), "", true)
}

/// A new preset's `.info`. Logged in (`uid`), it is flagged for upload, so Creality Print sends it
/// to the cloud instead of replacing it with an older cloud copy.
pub fn info_text(uid: Option<&str>, setting_id: &str, base_id: &str) -> String {
    format!(
        "sync_info = {}\nuser_id = {}\nsetting_id = {setting_id}\nbase_id = {base_id}\nupdated_time = {}\n",
        if uid.is_some() { "update" } else { "" },
        uid.unwrap_or(""),
        chrono::Utc::now().timestamp()
    )
}

/// Mark a changed preset for upload: Creality Print uploads a user preset at its next cloud sync
/// only when its `.info` says `sync_info = update` (tested 2026-12-01: an edit without it stayed
/// local and the cloud kept the old copy). Other lines are kept as they are.
pub fn mark_for_upload(json_path: &std::path::Path) -> Result<()> {
    let info = json_path.with_extension("info");
    let Ok(text) = std::fs::read_to_string(&info) else { return Ok(()) };
    if crate::cp_store::parse_info(&text).user_id.is_empty() {
        return Ok(()); // logged out: nothing syncs
    }
    std::fs::write(&info, marked(&text, chrono::Utc::now().timestamp()))?;
    Ok(())
}

fn marked(text: &str, now: i64) -> String {
    let mut out = String::new();
    let (mut sync, mut time) = (false, false);
    for line in text.lines() {
        let key = line.split('=').next().unwrap_or("").trim();
        match key {
            "sync_info" => {
                out += "sync_info = update\n";
                sync = true;
            }
            "updated_time" => {
                out += &format!("updated_time = {now}\n");
                time = true;
            }
            _ => {
                out += line;
                out.push('\n');
            }
        }
    }
    if !sync {
        out.insert_str(0, "sync_info = update\n");
    }
    if !time {
        out += &format!("updated_time = {now}\n");
    }
    out
}

#[cfg(test)]
mod sync_tests {
    #[test]
    fn marks_for_upload_and_keeps_id() {
        let t = "sync_info = \nuser_id = 7\nsetting_id = abc\nbase_id = GFSA04\nupdated_time = 1\n";
        assert_eq!(super::marked(t, 99), "sync_info = update\nuser_id = 7\nsetting_id = abc\nbase_id = GFSA04\nupdated_time = 99\n");
    }
}

/// Filament settings always carried over when copying a preset to the other slicer
/// (taken from the effective values, so calibrated values come along even if inherited).
const COPY_KEYS: &[&str] = &[
    "filament_vendor",
    "default_filament_colour",
    "filament_density",
    "filament_cost",
    "filament_diameter",
    "filament_notes",
    "filament_flow_ratio",
    "pressure_advance",
    "enable_pressure_advance",
    "filament_max_volumetric_speed",
    "filament_retraction_length",
    "nozzle_temperature",
    "nozzle_temperature_initial_layer",
    "nozzle_temperature_range_low",
    "nozzle_temperature_range_high",
    "hot_plate_temp",
    "hot_plate_temp_initial_layer",
    "textured_plate_temp",
    "textured_plate_temp_initial_layer",
    "cool_plate_temp",
    "cool_plate_temp_initial_layer",
    "eng_plate_temp",
    "eng_plate_temp_initial_layer",
    "fan_min_speed",
    "fan_max_speed",
    "overhang_fan_speed",
    // The rest of the Cooling tab (the settings both slicers have). A standalone preset has no parent
    // to compare with, so a cooling setting missing here silently becomes the generic parent's value.
    "additional_cooling_fan_speed",
    "close_fan_the_first_x_layers",
    "full_fan_speed_layer",
    "fan_cooling_layer_time",
    "reduce_fan_stop_start_freq",
    "enable_overhang_bridge_fan",
    "overhang_fan_threshold",
    "support_material_interface_fan_speed",
    "slow_down_for_layer_cooling",
    "slow_down_layer_time",
    "slow_down_min_speed",
    "activate_air_filtration",
    "during_print_exhaust_fan_speed",
    "complete_print_exhaust_fan_speed",
];

/// Keys never copied: identity, linkage and printer-specific lists.
const NO_COPY: &[&str] = &[
    "name", "inherits", "from", "version", "filament_settings_id", "base_id", "setting_id", "filament_id",
    "is_custom_defined", "compatible_printers", "compatible_printers_condition", "compatible_prints",
    "instantiation", "filament_type",
];

/// What copying `name` from one slicer to the other would write: (parent, preset JSON, base id).
pub fn copy_plan(from: &CpStore, to: &CpStore, name: &str, printer: &str) -> Result<(String, Json, String)> {
    let src = from.user.iter().find(|p| p.name == name).ok_or_else(|| anyhow!("no user preset called \"{name}\""))?;
    let eff = from.resolve(src);
    let material = first_str(eff.get("filament_type")).ok_or_else(|| anyhow!("\"{name}\" has no filament type"))?;
    // Same parent if the other slicer has it (and it fits this printer), else its own preset for the material.
    let parent = src
        .inherits()
        .and_then(|n| to.system.get(n))
        .filter(|p| p.compatible_printers().iter().any(|c| c == printer))
        .or_else(|| pick_parent(to, &material, printer))
        .ok_or_else(|| anyhow!("{} has no {material} preset for {printer} to build on", to.slicer.name()))?;
    let base = to.resolve(parent);
    let mut keys: Vec<String> = COPY_KEYS.iter().map(|k| k.to_string()).collect();
    if src.origin == crate::cp_store::Origin::User {
        // Everything this preset changes from its own parent comes along too.
        keys.extend(src.raw.keys().filter(|k| !NO_COPY.contains(&k.as_str())).cloned());
    }
    let mut out = Json::new();
    for k in keys {
        if out.contains_key(&k) {
            continue;
        }
        // Orca's system presets carry exact types (list or single value); Creality Print accepts both.
        let like = if to.slicer == crate::cp_store::Slicer::Orca { base.get(&k) } else { None };
        let Some(mut v) = eff.get(&k).map(|v| reshape(v, like)) else { continue };
        if k == "filament_notes" {
            // The colour is copied as a setting of its own.
            v = json!([notes_with_colour(&first_str(Some(&v)).unwrap_or_default(), None)]);
        }
        let same = base.get(&k).is_some_and(|b| reshape(b, Some(&v)) == v);
        let empty = match &v {
            Value::Array(a) => a.iter().all(|x| x.as_str().is_some_and(|s| s.is_empty() || s == "nil")),
            Value::String(s) => s.is_empty() || s == "nil",
            _ => false,
        };
        if !empty && !same {
            out.insert(k, v);
        }
    }
    let base_id = parent.raw.get("setting_id").and_then(Value::as_str).unwrap_or("").to_string();
    if !base_id.is_empty() {
        out.insert("base_id".into(), json!(base_id));
    }
    out.insert("filament_settings_id".into(), json!([name]));
    out.insert("from".into(), json!("User"));
    out.insert("inherits".into(), json!(parent.name));
    out.insert("name".into(), json!(name));
    if let Some(v) = parent.raw.get("version") {
        out.insert("version".into(), v.clone());
    }
    Ok((parent.name.clone(), out, base_id))
}

/// A value in the shape the other slicer uses for that key: a list of strings or one string.
/// Creality Print writes an empty list as the string `""` (with the quotes).
fn reshape(v: &Value, like: Option<&Value>) -> Value {
    let items: Vec<String> = match v {
        Value::Array(a) => a.iter().map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).collect(),
        Value::String(s) if s == "\"\"" => vec![String::new()],
        Value::String(s) => vec![s.clone()],
        other => vec![other.to_string()],
    };
    match like {
        Some(Value::String(_)) => Value::String(items.into_iter().next().unwrap_or_default()),
        Some(Value::Array(_)) => json!(items),
        _ => match v {
            Value::String(s) if s == "\"\"" => json!(""),
            _ => v.clone(),
        },
    }
}

/// Copy a user preset to the other slicer, on top of that slicer's matching parent preset.
pub fn copy_to(from: &CpStore, to: &CpStore, name: &str, printer: &str, overwrite: bool) -> Result<(PathBuf, String)> {
    let (parent, j, base_id) = copy_plan(from, to, name, printer)?;
    let path = write_file(to, name, j, &base_id, overwrite)?;
    Ok((path, parent))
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
        // Creality Print skips a user preset without the vendor profile version.
        assert_eq!(j["version"], json!("26.11.3.20"));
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

/// Check a new name for user preset `old`; returns it trimmed.
pub fn check_new_name(store: &CpStore, old: &str, new: &str) -> Result<String> {
    let new = new.trim();
    if new.is_empty() {
        return Err(anyhow!("give the preset a name"));
    }
    if new == old {
        return Err(anyhow!("that is already its name"));
    }
    check_file_name(new)?;
    if store.system.contains_key(new) {
        return Err(anyhow!("a {} system preset already has that name", store.slicer.name()));
    }
    // Case-only changes of its own name are fine; any other preset by that name (in any case,
    // since Windows file names ignore case) is not.
    if store.user.iter().any(|p| p.name != old && p.name.eq_ignore_ascii_case(new)) {
        return Err(anyhow!("a preset called \"{new}\" already exists in {}", store.slicer.name()));
    }
    Ok(new.to_string())
}

/// What a rename did to the preset files.
#[derive(Debug)]
pub struct Renamed {
    pub backup: PathBuf,
    /// The old preset's cloud id (to delete: the slicer would download it again under the old name).
    pub old_cloud_id: Option<String>,
    /// User presets that inherited from it and now name the new one.
    pub children: Vec<String>,
}

/// Rename user preset `old` to `new`: the file moves to `<new>.json` (same folder) with its
/// `name` and `filament_settings_id`, and its `.info` loses the cloud id and is flagged for
/// upload, so Creality Print uploads it as a new cloud preset. User presets that inherit from it
/// follow. Everything changed is backed up first.
pub fn rename(store: &CpStore, old: &str, new: &str) -> Result<Renamed> {
    let new = check_new_name(store, old, new)?;
    let path = user_file(store, old)?;
    let info = path.with_extension("info");
    let children: Vec<&crate::cp_store::Preset> = store.user.iter().filter(|p| p.inherits() == Some(old)).collect();
    let mut files = vec![path.clone(), info.clone()];
    files.extend(children.iter().flat_map(|c| [c.path.clone(), c.path.with_extension("info")]));
    let backup = crate::backup::copy_files(&files, "preset-rename")?;

    let mut j: Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    let o = j.as_object_mut().ok_or_else(|| anyhow!("preset is not a JSON object"))?;
    o.insert("name".into(), json!(new));
    if let Some(v) = o.get_mut("filament_settings_id") {
        *v = if v.is_string() { json!(new) } else { json!([new]) };
    }
    let old_info = std::fs::read_to_string(&info).ok().map(|t| crate::cp_store::parse_info(&t)).unwrap_or_default();
    let uid = (!old_info.user_id.is_empty()).then_some(old_info.user_id.as_str());
    let base_id = if old_info.base_id.is_empty() { o.get("base_id").and_then(Value::as_str).unwrap_or("").to_string() } else { old_info.base_id.clone() };
    let new_path = path.with_file_name(format!("{new}.json"));
    // Old files go first: on Windows a case-only rename is the same file.
    std::fs::remove_file(&path)?;
    if info.exists() {
        std::fs::remove_file(&info)?;
    }
    let written = (|| -> Result<()> {
        std::fs::write(&new_path, serde_json::to_string_pretty(&j)?)?;
        std::fs::write(new_path.with_extension("info"), info_text(uid, "", &base_id))?;
        Ok(())
    })();
    if let Err(e) = written {
        let _ = std::fs::copy(backup.join(path.file_name().unwrap()), &path);
        let _ = std::fs::copy(backup.join(info.file_name().unwrap()), &info);
        return Err(e.context("writing the renamed preset (the old one was put back)"));
    }

    let mut child_names = vec![];
    for c in children {
        let mut cj: Value = serde_json::from_str(&std::fs::read_to_string(&c.path)?)?;
        cj["inherits"] = json!(new);
        std::fs::write(&c.path, serde_json::to_string_pretty(&cj)?)?;
        mark_for_upload(&c.path)?;
        child_names.push(c.name.clone());
    }
    Ok(Renamed {
        backup,
        old_cloud_id: Some(old_info.setting_id).filter(|s| !s.is_empty()),
        children: child_names,
    })
}

/// Set single settings in a user preset file (values stored as one-element string arrays).
pub fn set_values(store: &CpStore, name: &str, values: &[(&str, &str)]) -> Result<PathBuf> {
    let path = user_file(store, name)?;
    let bdir = crate::backup::copy_files(&[path.clone(), path.with_extension("info")], "preset-edit")?;
    // Keep each setting's own shape: most are one-element lists, a few are plain strings
    // ("filament_shrink": "100%").
    let eff = store.find(name).map(|p| store.resolve(p)).unwrap_or_default();
    let mut j: Value = serde_json::from_str(&std::fs::read_to_string(&path)?)?;
    let o = j.as_object_mut().ok_or_else(|| anyhow!("preset is not a JSON object"))?;
    for (k, v) in values {
        o.insert(k.to_string(), reshape(&json!([v]), eff.get(*k)));
    }
    std::fs::write(&path, serde_json::to_string_pretty(&j)?)?;
    mark_for_upload(&path)?;
    Ok(bdir)
}

#[cfg(test)]
mod copy_tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn reshape_matches_target() {
        assert_eq!(reshape(&json!("0"), Some(&json!(["1"]))), json!(["0"]));
        assert_eq!(reshape(&json!(["0.9"]), Some(&json!("1"))), json!("0.9"));
        assert_eq!(reshape(&json!("\"\""), Some(&json!([""]))), json!([""]));
        assert_eq!(reshape(&json!(["x"]), None), json!(["x"]));
    }

    #[test]
    fn copy_keeps_overrides_and_parent() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp");
        let mut from = CpStore::load(&root).unwrap();
        from.slicer = Slicer::Orca;
        let to = CpStore::load(&root).unwrap();
        let p = from.user.iter().find(|p| p.name == "Elegoo PLA").unwrap();
        let printer = from.system.get(p.inherits().unwrap()).unwrap().compatible_printers()[0].clone();
        let (parent, j, _) = copy_plan(&from, &to, "Elegoo PLA", &printer).unwrap();
        assert_eq!(parent, p.inherits().unwrap());
        assert_eq!(j["inherits"], json!(parent));
        assert_eq!(j["hot_plate_temp"], p.raw["hot_plate_temp"]);
        assert!(j.get("compatible_printers").is_none());
        // Inherited values equal to the parent's are not repeated.
        assert!(j.get("nozzle_temperature").is_none());
    }

    /// A standalone preset has no parent to compare with; its cooling settings must come along anyway.
    #[test]
    fn copy_of_a_standalone_preset_keeps_its_cooling() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp");
        let to = CpStore::load(&root).unwrap();
        let mut from = CpStore::load(&root).unwrap();
        let i = from.user.iter().position(|p| p.name == "Elegoo PLA").unwrap();
        let parent = from.user[i].inherits().unwrap().to_string();
        let printer = from.system[&parent].compatible_printers()[0].clone();
        let mut raw = from.resolve(&from.user[i]);
        let cooling = [
            ("additional_cooling_fan_speed", "21"),
            ("close_fan_the_first_x_layers", "4"),
            ("during_print_exhaust_fan_speed", "22"),
            ("slow_down_layer_time", "13"),
            ("fan_cooling_layer_time", "71"),
        ];
        for (k, v) in cooling {
            raw.insert(k.into(), json!([v]));
        }
        raw.insert("inherits".into(), json!(""));
        from.user[i].raw = raw;
        from.user[i].origin = crate::cp_store::Origin::UserBase;
        let (_, j, _) = copy_plan(&from, &to, "Elegoo PLA", &printer).unwrap();
        for (k, v) in cooling {
            assert_eq!(j.get(k), Some(&json!([v])), "{k}");
        }
    }

    /// Dry run against both slicers installed on this machine: prints what each copy would write.
    #[test]
    #[ignore]
    fn copy_plan_dry_run() {
        let cp = Slicer::CrealityPrint.load().unwrap();
        let orca = Slicer::Orca.load().unwrap();
        for p in &cp.user {
            match copy_plan(&cp, &orca, &p.name, "Creality K2 Pro 0.4 nozzle") {
                Ok((parent, j, _)) => println!("{} -> {parent}\n{}\n", p.name, serde_json::to_string_pretty(&Value::Object(j)).unwrap()),
                Err(e) => println!("{}: {e:#}\n", p.name),
            }
        }
    }
}

#[cfg(test)]
mod standalone_tests {
    use super::*;
    use std::path::Path;

    const PRINTER: &str = "Creality K2 Pro 0.4 nozzle";

    /// The Creality Print test presets, loaded as if they were OrcaSlicer's, in a folder of their own.
    fn orca(tag: &str) -> CpStore {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp");
        let dst = std::env::temp_dir().join(format!("fm-standalone-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dst);
        assert!(std::process::Command::new("cp").arg("-r").arg(&src).arg(&dst).status().unwrap().success());
        reload(&dst)
    }
    fn reload(root: &Path) -> CpStore {
        let mut s = CpStore::load(root).unwrap();
        s.slicer = Slicer::Orca;
        s
    }

    #[test]
    fn same_settings_but_own_id() {
        let s = orca("convert");
        let old = s.find("Elegoo PLA").unwrap().clone();
        let before = s.resolve(&old);
        assert!(not_standalone(&s).contains(&"Elegoo PLA".to_string()));
        // As written by the versions that forgot it: Orca skips such a preset.
        let mut raw = old.raw.clone();
        raw.remove("version");
        std::fs::write(&old.path, Value::Object(raw).to_string()).unwrap();
        let s = reload(&s.root);

        let path = make_standalone(&s, "Elegoo PLA").unwrap();
        assert!(path.ends_with("filament/base/Elegoo PLA.json"));
        assert!(path.with_extension("info").exists());
        assert!(!old.path.exists() && !old.path.with_extension("info").exists(), "no second preset by that name");

        let s = reload(&s.root);
        assert_eq!(s.user.iter().filter(|p| p.name == "Elegoo PLA").count(), 1);
        assert!(!not_standalone(&s).contains(&"Elegoo PLA".to_string()));
        let new = s.find("Elegoo PLA").unwrap();
        assert_eq!(new.raw["inherits"], json!(""));
        assert!(new.raw["version"].as_str().is_some_and(|v| !v.is_empty()));
        let id = new.raw["filament_id"].as_str().unwrap();
        assert!(id.len() == 8 && id.starts_with('P'), "{id}");
        assert!(!s.system.values().any(|p| p.raw.get("filament_id") == new.raw.get("filament_id")));
        let after = s.resolve(new);
        let meta = |k: &str| IDENTITY.contains(&k) || ["inherits", "version", "filament_notes", COLOUR].contains(&k);
        for (k, v) in before.iter().filter(|(k, _)| !meta(k)) {
            assert_eq!(after.get(k), Some(v), "{k}");
        }
        for k in IDENTITY.iter().filter(|k| **k != "filament_id") {
            assert!(!new.raw.contains_key(*k), "{k}");
        }
        assert!(make_standalone(&s, "Elegoo PLA").is_err(), "already done");
        std::fs::remove_dir_all(&s.root).unwrap();
    }

    /// Orca shows no colour square, the app still knows the colour, and Creality Print gets it back.
    #[test]
    fn colour_is_kept_in_the_notes() {
        let s = orca("colour");
        let mut d = manual(&s, "Acme", "PLA", PRINTER).unwrap();
        (d.name, d.color, d.notes) = ("Acme PLA".into(), "#12abEF".into(), "First line\nSecond".into());
        write(&s, &d, false).unwrap();
        let s = reload(&s.root);
        let p = s.find("Acme PLA").unwrap();
        assert!(!p.raw.contains_key(COLOUR));
        assert_eq!(p.raw["filament_notes"], json!(["First line\nSecond\nColour: #12abEF"]));
        assert_eq!(s.resolve(p)[COLOUR], json!(["#12abEF"]));

        // Orca writes the empty setting when you save there; a colour picked there wins.
        let mut q = p.clone();
        q.raw.insert(COLOUR.into(), json!([""]));
        assert_eq!(s.resolve(&q)[COLOUR], json!(["#12abEF"]));
        q.raw.insert(COLOUR.into(), json!(["#000000"]));
        assert_eq!(s.resolve(&q)[COLOUR], json!(["#000000"]));

        let mut cp = CpStore::load(&s.root).unwrap();
        cp.user.clear();
        let (_, j, _) = copy_plan(&s, &cp, "Acme PLA", PRINTER).unwrap();
        assert_eq!(j[COLOUR], json!(["#12abEF"]));
        assert_eq!(j["filament_notes"], json!(["First line\nSecond"]));
        std::fs::remove_dir_all(&s.root).unwrap();
    }

    #[test]
    fn new_and_copied_presets_are_standalone() {
        let s = orca("new");
        let mut d = manual(&s, "Acme", "PLA", PRINTER).unwrap();
        d.name = "Acme PLA".into();
        write(&s, &d, false).unwrap();
        let s = reload(&s.root);
        assert!(write(&s, &d, false).is_err(), "found in the base folder too");
        let id = s.find("Acme PLA").unwrap().raw["filament_id"].clone();

        // Written again (a copy from the other slicer): the id stays, so projects keep finding it.
        let mut from = CpStore::load(&s.root).unwrap();
        from.user.retain(|p| p.name == "Elegoo PLA");
        from.user[0].name = "Acme PLA".into();
        copy_to(&from, &s, "Acme PLA", PRINTER, true).unwrap();
        let s = reload(&s.root);
        assert_eq!(s.find("Acme PLA").unwrap().raw["filament_id"], id);

        // Renamed, its id goes along; a new preset by the old name gets another one.
        rename(&s, "Acme PLA", "Acme PLA black").unwrap();
        let s = reload(&s.root);
        assert_eq!(s.find("Acme PLA black").unwrap().raw["filament_id"], id);
        write(&s, &d, false).unwrap();
        let s = reload(&s.root);
        assert_ne!(s.find("Acme PLA").unwrap().raw["filament_id"], id);
        std::fs::remove_dir_all(&s.root).unwrap();
    }

    #[test]
    fn creality_print_presets_keep_their_parent() {
        let mut s = orca("cp");
        s.slicer = Slicer::CrealityPrint;
        assert!(not_standalone(&s).is_empty());
        let mut d = manual(&s, "Acme", "PLA", PRINTER).unwrap();
        // One that is in `base` now: replaced, not doubled.
        d.name = "Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle".into();
        let path = write(&s, &d, true).unwrap();
        let s = CpStore::load(&s.root).unwrap();
        assert_eq!(s.user.iter().filter(|p| p.name == d.name).count(), 1);
        assert_eq!(s.find(&d.name).unwrap().path, path);
        assert!(s.find(&d.name).unwrap().inherits().is_some());
        std::fs::remove_dir_all(&s.root).unwrap();
    }

    /// With the slicers on this computer: prints what a conversion would write. Writes nothing.
    #[test]
    #[ignore]
    fn standalone_dry_run() {
        let s = Slicer::Orca.load().unwrap();
        for n in not_standalone(&s) {
            let j = standalone(&s, &n, s.find(&n).unwrap().raw.clone()).unwrap();
            println!("{n}: {} settings, id {}, printers {}", j.len(), j["filament_id"], j.get("compatible_printers").unwrap_or(&Value::Null));
        }
    }
}

#[cfg(test)]
mod rename_tests {
    use super::*;
    use std::path::Path;

    /// A copy of the test slicer folder, with a child preset inheriting from "Elegoo PLA".
    fn fixture(tag: &str) -> PathBuf {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp");
        let dst = std::env::temp_dir().join(format!("fm-rename-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dst);
        let st = std::process::Command::new("cp").arg("-r").arg(&src).arg(&dst).status().unwrap();
        assert!(st.success());
        let fil = dst.join("user/1000000000/filament");
        std::fs::write(fil.join("Child.json"), r#"{"name":"Child","inherits":"Elegoo PLA","from":"User"}"#).unwrap();
        std::fs::write(fil.join("Child.info"), "sync_info = \nuser_id = 1000000000\nsetting_id = c1\nbase_id = \nupdated_time = 1\n").unwrap();
        dst
    }

    #[test]
    fn rename_moves_file_name_and_children() {
        let root = fixture("ok");
        let store = CpStore::load(&root).unwrap();
        let r = rename(&store, "Elegoo PLA", "  Elegoo PLA Black ").unwrap();
        assert_eq!(r.old_cloud_id.as_deref(), Some("6a23ee8c675aeed975fc9f9e"));
        assert_eq!(r.children, vec!["Child".to_string()]);

        let fil = root.join("user/1000000000/filament");
        assert!(!fil.join("Elegoo PLA.json").exists());
        assert!(!fil.join("Elegoo PLA.info").exists());
        let j: Value = serde_json::from_str(&std::fs::read_to_string(fil.join("Elegoo PLA Black.json")).unwrap()).unwrap();
        assert_eq!(j["name"], json!("Elegoo PLA Black"));
        assert_eq!(j["filament_settings_id"], json!(["Elegoo PLA Black"]));
        let info = crate::cp_store::parse_info(&std::fs::read_to_string(fil.join("Elegoo PLA Black.info")).unwrap());
        assert_eq!(info.setting_id, "", "a new cloud preset, not the old one's id");
        assert_eq!(info.user_id, "1000000000");
        assert_eq!(info.base_id, "GFSA04");
        assert!(std::fs::read_to_string(fil.join("Elegoo PLA Black.info")).unwrap().contains("sync_info = update"));

        let store = CpStore::load(&root).unwrap();
        assert_eq!(store.find("Child").unwrap().inherits(), Some("Elegoo PLA Black"));
        assert!(std::fs::read_to_string(fil.join("Child.info")).unwrap().contains("sync_info = update"));
        // The effective values still come through the renamed parent.
        assert!(store.resolve(store.find("Child").unwrap()).contains_key("filament_vendor"));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rename_in_base_folder_stays_there() {
        let root = fixture("base");
        let store = CpStore::load(&root).unwrap();
        let old = "Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle";
        rename(&store, old, "Anycubic PLA Black @Creality K2 Pro 0.4 nozzle").unwrap();
        let base = root.join("user/1000000000/filament/base");
        assert!(base.join("Anycubic PLA Black @Creality K2 Pro 0.4 nozzle.json").exists());
        assert!(!base.join(format!("{old}.json")).exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn rename_refuses_bad_names() {
        let root = fixture("bad");
        let store = CpStore::load(&root).unwrap();
        assert!(check_new_name(&store, "Elegoo PLA", "").is_err());
        assert!(check_new_name(&store, "Elegoo PLA", "Elegoo PLA").is_err());
        assert!(check_new_name(&store, "Elegoo PLA", "a/b").is_err());
        assert!(check_new_name(&store, "Elegoo PLA", "PLA: red").is_err());
        assert!(check_new_name(&store, "Elegoo PLA", "PLA+ (red) 50% & co.").is_ok());
        assert!(check_new_name(&store, "Elegoo PLA", "child").is_err(), "another preset, other case");
        assert!(check_new_name(&store, "Elegoo PLA", "Generic PLA @Creality K2 Pro 0.4 nozzle").is_err(), "system preset");
        assert_eq!(check_new_name(&store, "Elegoo PLA", "elegoo pla").unwrap(), "elegoo pla", "case-only change of its own name");
        assert!(rename(&store, "Elegoo PLA", "Child").is_err());
        assert!(root.join("user/1000000000/filament/Elegoo PLA.json").exists(), "nothing changed");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
