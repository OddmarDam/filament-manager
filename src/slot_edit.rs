//! Turn a Creality Print preset into CFS slot settings, and log every slot change.

use crate::cp_store::{CpStore, Preset, first_str};
use crate::printer::{PrinterSnapshot, Slot, SlotWrite};
use anyhow::{Result, anyhow};
use serde_json::json;
use std::io::Write;

/// "Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle" -> "Anycubic PLA Basic"
pub fn display_name(preset_name: &str) -> String {
    match preset_name.find(" @") {
        Some(i) => preset_name[..i].trim().to_string(),
        None => preset_name.trim().to_string(),
    }
}

/// Creality base id of the printer's "Generic <type>" material, e.g. PLA -> "00001".
pub fn generic_id(snap: &PrinterSnapshot, material_type: &str) -> Option<String> {
    let want = format!("Generic {material_type}");
    snap.materials
        .iter()
        .find(|m| !m.is_user() && m.brand == "Generic" && m.name.eq_ignore_ascii_case(&want))
        .map(|m| m.base_id.clone())
}

#[derive(Debug, Clone, PartialEq)]
pub enum Binding {
    /// The printer already knows this name; it resolves to a real material id.
    Known,
    /// Custom name on the Generic base for its type; the printer reports material id 0, which
    /// Creality Print still maps by type and colour (tested 2026-11-28 with a cube on slot B).
    Custom,
}

pub fn from_preset(
    store: &CpStore,
    preset: &Preset,
    snap: &PrinterSnapshot,
    slot: &Slot,
    color: &str,
) -> Result<(SlotWrite, Binding)> {
    let eff = store.resolve(preset);
    let get = |k: &str| first_str(eff.get(k)).unwrap_or_default();
    let num = |k: &str| get(k).trim_end_matches('%').parse::<f64>().ok();
    let material_type = get("filament_type");
    let min_temp = num("nozzle_temperature_range_low").unwrap_or(190.0);
    let max_temp = num("nozzle_temperature_range_high").unwrap_or(240.0);
    let pressure = num("pressure_advance").unwrap_or(0.04);

    // A printer material whose name equals the preset (or its short form) binds properly.
    let short = display_name(&preset.name);
    let known = snap
        .materials
        .iter()
        .rev() // newest copy last in the list
        .find(|m| m.name == preset.name || m.name == short);

    let (w, binding) = match known {
        Some(m) => (
            SlotWrite {
                box_id: slot.box_id,
                slot: slot.slot,
                rfid: m.base_id.clone(),
                material_type: if m.material_type.is_empty() { material_type } else { m.material_type.clone() },
                vendor: m.brand.clone(),
                name: m.name.clone(),
                color: color.to_string(),
                min_temp,
                max_temp,
                pressure,
            },
            Binding::Known,
        ),
        None => {
            let rfid = generic_id(snap, &material_type)
                .ok_or_else(|| anyhow!("the printer has no \"Generic {material_type}\" material to bind to"))?;
            (
                SlotWrite {
                    box_id: slot.box_id,
                    slot: slot.slot,
                    rfid,
                    material_type,
                    vendor: "Generic".into(),
                    name: short,
                    color: color.to_string(),
                    min_temp,
                    max_temp,
                    pressure,
                },
                Binding::Custom,
            )
        }
    };
    Ok((w, binding))
}

/// Append one line per slot change to `~/.local/share/filament-manager/slot-log.jsonl`.
pub fn log_change(host: &str, before: Option<&Slot>, write: &SlotWrite, after: &Slot) -> Result<std::path::PathBuf> {
    let dirs = directories::ProjectDirs::from("", "", "filament-manager").ok_or_else(|| anyhow!("no data dir"))?;
    let dir = dirs.data_dir();
    std::fs::create_dir_all(dir)?;
    let path = dir.join("slot-log.jsonl");
    let line = json!({
        "time": chrono::Local::now().to_rfc3339(),
        "host": host,
        "slot": write.label(),
        "before": before,
        "sent": write,
        "after": after,
    });
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&path)?;
    writeln!(f, "{line}")?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::path::Path;

    fn fx(p: &str) -> Value {
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(p);
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }
    fn setup() -> (CpStore, PrinterSnapshot) {
        let store = CpStore::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp")).unwrap();
        let (slots, humidity) = crate::printer::parse_boxes(&fx("printer/boxsInfo.json"));
        let snap = PrinterSnapshot {
            materials: crate::printer::parse_materials(&fx("printer/retMaterials.json")),
            slots,
            humidity,
            auto_refill: None,
            print_state: None,
            status: None,
            ..Default::default()
        };
        (store, snap)
    }

    #[test]
    fn short_names() {
        assert_eq!(display_name("Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle"), "Anycubic PLA Basic");
        assert_eq!(display_name("Elegoo PLA"), "Elegoo PLA");
    }

    #[test]
    fn known_name_binds_to_printer_entry() {
        let (store, snap) = setup();
        let p = store.user.iter().find(|p| p.name == "Elegoo PLA").unwrap();
        let (w, b) = from_preset(&store, p, &snap, &snap.slots[2], "#000000").unwrap();
        assert_eq!(b, Binding::Known);
        assert_eq!(w.name, "Elegoo PLA");
        assert_eq!(w.rfid, "00001");
        assert_eq!(w.label(), "1C");
        w.validate().unwrap();
    }

    #[test]
    fn custom_name_binds_to_generic_base() {
        let (store, snap) = setup();
        let p = store.user.iter().find(|p| p.name == "Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle").unwrap();
        let (w, b) = from_preset(&store, p, &snap, &snap.slots[1], "#000000").unwrap();
        assert_eq!(b, Binding::Custom);
        assert_eq!(w.name, "Anycubic PLA Basic");
        assert_eq!(w.rfid, "00001");
        assert_eq!(w.vendor, "Generic");
        assert_eq!((w.min_temp, w.max_temp), (190.0, 240.0));
        assert_eq!(w.pressure, 0.04);
        w.validate().unwrap();
    }

    #[test]
    fn generic_ids() {
        let (_, snap) = setup();
        assert_eq!(generic_id(&snap, "PLA").as_deref(), Some("00001"));
        assert_eq!(generic_id(&snap, "PETG").as_deref(), Some("00003"));
        assert_eq!(generic_id(&snap, "NOPE"), None);
    }
}
