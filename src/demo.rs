//! Screenshot mode: `FM_SCREENSHOTS=<folder> filament-manager` (Linux).
//!
//! `FM_SCREENSHOTS_THEME=light` takes them in the light theme (dark otherwise).
//!
//! The app runs on a made-up setup in a temporary folder, walks through its main views by itself,
//! saves a PNG of each into `<folder>` and quits. Nothing of the real setup is read or changed
//! except two read-only sources: Creality Print's system presets (linked in, they're Creality's
//! own) and the cached SpoolmanDB download. `HOME` and the `XDG_*` folders point into the temporary
//! folder, so settings, spools, calibrations, backups and the printer key are the demo's; the
//! printer is the simulated one (`sim`), with a filament list built from the system entries of
//! `~/.local/share/filament-manager/simulated-printer-start/material_database.json`.

use crate::cp_store::{CpStore, Slicer};
use crate::new_filament;
use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

pub const PRINTER: &str = "Creality K2 Pro 0.4 nozzle";
pub const HOST: &str = "k2pro.local";

/// The folder the screenshots go to, when screenshot mode is on.
pub fn out_dir() -> Option<PathBuf> {
    std::env::var_os("FM_SCREENSHOTS").filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn active() -> bool {
    std::env::var_os("FM_DEMO_HOME").is_some()
}

/// One demo filament: (vendor, material, name, colour, flow, pressure advance, on the printer, slot).
struct Fil {
    vendor: &'static str,
    material: &'static str,
    name: &'static str,
    color: &'static str,
    flow: Option<f64>,
    pa: Option<f64>,
    cost: f64,
    printer: usize,
    slot: Option<usize>,
}

const FILAMENTS: &[Fil] = &[
    Fil { vendor: "Polymaker", material: "PLA", name: "PolyTerra PLA Charcoal Black", color: "#2B2B2B", flow: Some(0.97), pa: Some(0.04), cost: 22.0, printer: 1, slot: Some(0) },
    Fil { vendor: "Sunlu", material: "PLA", name: "Sunlu PLA+ White", color: "#F2F2F2", flow: Some(0.95), pa: Some(0.036), cost: 18.0, printer: 2, slot: Some(1) },
    Fil { vendor: "Prusament", material: "PETG", name: "Prusament PETG Galaxy Black", color: "#1E1E24", flow: Some(0.94), pa: Some(0.055), cost: 30.0, printer: 1, slot: Some(2) },
    Fil { vendor: "eSUN", material: "PLA", name: "eSUN PLA+ Fire Engine Red", color: "#C8102E", flow: None, pa: None, cost: 20.0, printer: 1, slot: Some(3) },
    Fil { vendor: "Elegoo", material: "PLA", name: "Elegoo PLA Silk Gold", color: "#D4AF37", flow: None, pa: None, cost: 21.0, printer: 0, slot: None },
    Fil { vendor: "Generic", material: "ASA", name: "Generic ASA Grey @Creality K2 Pro 0.4 nozzle", color: "#8A8D8F", flow: None, pa: None, cost: 25.0, printer: 0, slot: None },
    Fil { vendor: "Sunlu", material: "PLA", name: "Sunlu PLA+ White - Copy(1)", color: "#F2F2F2", flow: None, pa: None, cost: 18.0, printer: 0, slot: None },
];

/// The filament the screenshots select.
pub const SHOWN: &str = "PolyTerra PLA Charcoal Black";

fn set(k: &str, v: impl AsRef<std::ffi::OsStr>) {
    // SAFETY: called at the very start of main, before any other thread exists.
    unsafe { std::env::set_var(k, v) };
}

/// Build the demo setup and point the app at it. Must run first thing in `main`.
pub fn prepare() -> Result<()> {
    // Read the real locations before HOME moves.
    let cp_root = Slicer::CrealityPrint.find_root().context("screenshots need Creality Print installed (its system presets)")?;
    let real_data = directories::ProjectDirs::from("", "", "filament-manager").ok_or_else(|| anyhow!("no data dir"))?;
    let sim_start = real_data.data_dir().join("simulated-printer-start/material_database.json");
    let spoolman_cache = real_data.cache_dir().join("spoolmandb-filaments.json");

    let home = std::env::temp_dir().join(format!("fm-screenshots-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    for d in ["home", "config", "data", "cache", "printer"] {
        std::fs::create_dir_all(home.join(d))?;
    }
    set("HOME", home.join("home"));
    set("XDG_CONFIG_HOME", home.join("config"));
    set("XDG_DATA_HOME", home.join("data"));
    set("XDG_CACHE_HOME", home.join("cache"));
    set("FM_SIMULATE", home.join("printer"));
    set("FM_DEMO_HOME", &home);
    // SAFETY: as above.
    unsafe { std::env::remove_var("K2_HOST") };

    // Creality Print: Creality's own system presets, no login, no user presets yet.
    let root = home.join("config/Creality/Creality Print/7.3");
    std::fs::create_dir_all(&root)?;
    symlink(&cp_root.join("system"), &root.join("system"))?;
    std::fs::write(root.join("Creality.conf"), json!({"presets": {"machine": PRINTER}, "app": {"sync_user_preset": false}}).to_string())?;

    // App settings.
    let cfg = home.join("config/filament-manager");
    std::fs::create_dir_all(&cfg)?;
    let settings = json!({
        "host": HOST, "machine": PRINTER, "slicer": "CrealityPrint", "skip_update_check": true,
        "hide_sync_off_note": true, "hide_both_sync_note": true, "detail_width": 460.0,
        "look": if std::env::var("FM_SCREENSHOTS_THEME").is_ok_and(|v| v == "light") { "Light" } else { "Dark" },
    });
    std::fs::write(cfg.join("settings.json"), serde_json::to_string_pretty(&settings)?)?;
    if spoolman_cache.exists() {
        let c = home.join("cache/filament-manager");
        std::fs::create_dir_all(&c)?;
        std::fs::copy(&spoolman_cache, c.join("spoolmandb-filaments.json"))?;
    }

    let store = CpStore::open(Slicer::CrealityPrint, &root)?;
    write_presets(&store)?;
    let store = CpStore::open(Slicer::CrealityPrint, &root)?;
    write_printer(&store, &sim_start, &home.join("printer"))?;
    write_spools_and_log()?;
    Ok(())
}

fn symlink(from: &Path, to: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(from, to).with_context(|| format!("linking {}", from.display()))
    }
    #[cfg(not(unix))]
    {
        let _ = (from, to);
        Err(anyhow!("screenshot mode runs on Linux"))
    }
}

fn write_presets(store: &CpStore) -> Result<()> {
    for f in FILAMENTS {
        let mut d = new_filament::manual(store, f.vendor, f.material, PRINTER)?;
        d.name = f.name.into();
        d.color = f.color.into();
        d.flow_ratio = f.flow;
        d.pressure_advance = f.pa;
        d.cost = Some(f.cost);
        new_filament::write(store, &d, false).with_context(|| format!("demo preset {}", f.name))?;
    }
    Ok(())
}

/// The simulated printer: its system entries, the demo filaments on its list, and the CFS.
fn write_printer(store: &CpStore, sim_start: &Path, dir: &Path) -> Result<()> {
    let text = std::fs::read_to_string(sim_start).with_context(|| {
        format!("screenshots need a simulated printer's filament list at {} (system entries only are used)", sim_start.display())
    })?;
    let mut db: Value = serde_json::from_str(&text)?;
    let list = db.pointer_mut("/result/list").and_then(Value::as_array_mut).ok_or_else(|| anyhow!("no list in {}", sim_start.display()))?;
    // Only Creality's own entries: no user filaments, no own brands.
    list.retain(|m| {
        let s = |k: &str| m.pointer(k).and_then(Value::as_str).unwrap_or_default();
        let own_brand = s("/base/id").parse::<u32>().is_ok_and(|n| n >= 95000);
        let added = s("/base/brand") == "Generic" && !s("/base/name").starts_with("Generic ");
        m.get("userMaterial").is_none() && !own_brand && !added
    });
    for f in FILAMENTS {
        for _ in 0..f.printer {
            let entry = crate::printer_db::entry_from_preset(store, f.name, &crate::slot_edit::display_name(f.name), f.color, &db)?;
            let l = db.pointer_mut("/result/list").and_then(Value::as_array_mut).unwrap();
            l.push(entry);
        }
    }
    let n = db.pointer("/result/list").and_then(Value::as_array).map_or(0, Vec::len);
    db["result"]["count"] = json!(n);
    std::fs::write(dir.join("material_database.json"), serde_json::to_string(&db)?)?;
    std::fs::write(dir.join("material_option.json"), "{}")?;

    let mut slots = vec![];
    for i in 0..4 {
        let m = match FILAMENTS.iter().find(|f| f.slot == Some(i)) {
            Some(f) => {
                let p = store.find(f.name).ok_or_else(|| anyhow!("no demo preset {}", f.name))?;
                let eff = store.resolve(p);
                let num = |k: &str| crate::cp_store::first_str(eff.get(k)).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
                json!({"id": i, "vendor": "Generic", "type": f.material, "name": crate::slot_edit::display_name(f.name),
                       "rfid": "00001", "color": format!("#0{}", &f.color[1..]).to_lowercase(),
                       "minTemp": num("nozzle_temperature_range_low") as i64, "maxTemp": num("nozzle_temperature_range_high") as i64,
                       "pressure": f.pa.unwrap_or(0.04), "percent": 100, "state": 1, "selected": (i == 0) as i64, "editStatus": 1, "scrap": 0})
            }
            None => json!({"id": i, "vendor": "", "type": "", "name": "", "rfid": "0", "color": "", "minTemp": 0, "maxTemp": 0,
                           "percent": 0, "state": 0, "selected": 0, "editStatus": 1, "scrap": 0}),
        };
        slots.push(m);
    }
    let info = json!({"boxsInfo": {"same_material": [], "materialBoxs": [
        {"id": 0, "state": 0, "type": 1, "materials": [{"id": 0, "vendor": "", "type": "", "color": "", "name": "", "minTemp": 0, "maxTemp": 0,
            "selected": 0, "percent": 100, "editStatus": 2, "rfid": "0", "state": 1}]},
        {"id": 1, "materialBoxName": "CFS", "ac": 0, "state": 1, "type": 0, "temp": 24, "humidity": 31, "materials": slots},
    ]}});
    std::fs::write(dir.join("boxsInfo.json"), serde_json::to_string_pretty(&info)?)?;
    Ok(())
}

fn write_spools_and_log() -> Result<()> {
    use crate::inventory::{Inventory, Spool};
    let mut inv = Inventory::default();
    let spools: &[(&str, &str, &str, &str, f64, &str, &str)] = &[
        ("PolyTerra PLA Charcoal Black", "Polymaker", "PLA", "#2B2B2B", 612.0, "CFS A", "2026-10-02"),
        ("PolyTerra PLA Charcoal Black", "Polymaker", "PLA", "#2B2B2B", 1000.0, "Shelf", "2026-11-14"),
        ("Sunlu PLA+ White", "Sunlu", "PLA", "#F2F2F2", 284.0, "CFS B", "2026-09-20"),
        ("Prusament PETG Galaxy Black", "Prusament", "PETG", "#1E1E24", 845.0, "CFS C", "2026-11-01"),
        ("eSUN PLA+ Fire Engine Red", "eSUN", "PLA", "#C8102E", 930.0, "CFS D", "2026-11-20"),
        ("Elegoo PLA Silk Gold", "Elegoo", "PLA", "#D4AF37", 1000.0, "Dry box", "2026-11-20"),
    ];
    for (preset, vendor, material, color, left, location, bought) in spools {
        inv.add(Spool {
            id: 0,
            preset: preset.to_string(),
            vendor: vendor.to_string(),
            material: material.to_string(),
            color: color.to_string(),
            net_g: 1000.0,
            empty_g: 160.0,
            remaining_g: *left,
            price: Some(20.0),
            purchased: bought.to_string(),
            location: location.to_string(),
            empty: false,
            last_weighed: Some("2026-12-01".into()),
            notes: String::new(),
        });
    }
    inv.save()?;

    use crate::calibration::{Entry, Input, Log, Step};
    let entries = [
        (Step::FlowPass1, Input::Value(-5.0), "filament_flow_ratio", "0.931", "Flow pass 1: -5 → 0.931"),
        (Step::FlowPass2, Input::Value(4.0), "filament_flow_ratio", "0.968", "Flow pass 2: +4 → 0.968"),
        (Step::PressureAdvance, Input::Tower { start: 0.0, step: 0.002, height: 20.0 }, "pressure_advance", "0.04", "PA tower at 20 mm → 0.04"),
        (Step::MaxFlow, Input::Tower { start: 5.0, step: 0.5, height: 15.0 }, "filament_max_volumetric_speed", "12", "fails at 12.5 mm³/s → 12"),
    ];
    for (step, input, key, value, summary) in entries {
        Log::add(SHOWN, Entry { step, date: "2026-11-15".into(), input, values: vec![(key.into(), value.into())], summary: summary.into() })?;
    }
    Ok(())
}

/// Remove the temporary setup.
pub fn cleanup() {
    if let Some(h) = std::env::var_os("FM_DEMO_HOME") {
        let _ = std::fs::remove_dir_all(h);
    }
}
