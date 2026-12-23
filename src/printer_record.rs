//! Which filaments this app put on each printer's list, kept in `printer-added.json` in the data
//! folder. A firmware update replaces the printer's list (and the touchscreen's brand menu) with
//! the factory copy, so filaments added here vanish and CFS slots bound to them come loose; with
//! this record the app can notice that and put them back in one write.
//!
//! The record is per computer: filaments added from another computer are not in it.

use crate::printer::PrinterSnapshot;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// One filament this app put on a printer's list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Added {
    /// The slicer preset it was made from.
    pub preset: String,
    /// Its name on the printer.
    pub name: String,
    /// Its own-brand id (95001 up), so a restored entry gets the same id and the slots and refill
    /// groups bound to it work again. None for Generic entries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
}

/// Printer address → what was added there.
type Record = BTreeMap<String, Vec<Added>>;

static CACHE: Mutex<Option<Record>> = Mutex::new(None);

fn path() -> Option<PathBuf> {
    // The simulated printer, screenshot mode and tests keep the real record out of it.
    if cfg!(test) || crate::sim::dir().is_some() {
        return None;
    }
    directories::ProjectDirs::from("", "", "filament-manager").map(|d| d.data_dir().join("printer-added.json"))
}

fn with<T>(f: impl FnOnce(&mut Record) -> (T, bool)) -> T {
    let mut guard = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let rec = guard.get_or_insert_with(|| {
        path().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    });
    let (out, changed) = f(rec);
    if changed {
        if let Some(p) = path() {
            if let Some(d) = p.parent() {
                std::fs::create_dir_all(d).ok();
            }
            if let Ok(t) = serde_json::to_string_pretty(rec) {
                let tmp = p.with_extension("json.tmp");
                if std::fs::write(&tmp, t).is_ok() {
                    std::fs::rename(&tmp, &p).ok();
                }
            }
        }
    }
    out
}

/// Note that `a` is on `host`'s list now (replacing an older note with the same name).
pub fn added(host: &str, a: Added) {
    with(|r| {
        let l = r.entry(host.to_string()).or_default();
        l.retain(|x| x.name != a.name);
        l.push(a);
        ((), true)
    })
}

/// Forget these names for `host`: they were taken off its list on purpose.
pub fn removed(host: &str, names: &[String]) {
    with(|r| {
        let Some(l) = r.get_mut(host) else { return ((), false) };
        let before = l.len();
        l.retain(|x| !names.contains(&x.name));
        ((), l.len() != before)
    })
}

/// A preset got a new name: what was put on any printer from it can still be put back.
pub fn preset_renamed(old: &str, new: &str) {
    with(|r| ((), rename_in(r, old, new)))
}

fn rename_in(r: &mut Record, old: &str, new: &str) -> bool {
    let mut changed = false;
    for a in r.values_mut().flatten().filter(|a| a.preset == old) {
        a.preset = new.to_string();
        changed = true;
    }
    changed
}

/// What was added to `host` that its list no longer has. Empty while the snapshot has no
/// materials (no reply from the printer), so a failed read never looks like a reset.
pub fn missing(host: &str, snap: &PrinterSnapshot) -> Vec<Added> {
    if snap.materials.is_empty() {
        return vec![];
    }
    with(|r| {
        let gone = r.get(host).map(|l| l.iter().filter(|a| !snap.materials.iter().any(|m| m.name == a.name)).cloned().collect()).unwrap_or_default();
        (gone, false)
    })
}

/// The first time a printer is seen, start its record from the own-brand entries already on it
/// (added before this record existed); `preset_for` finds the preset for a printer name.
/// Afterwards the record only changes when this app adds or removes filaments.
pub fn seed(host: &str, snap: &PrinterSnapshot, preset_for: impl Fn(&str) -> Option<String>) {
    if snap.materials.is_empty() || host.is_empty() {
        return;
    }
    with(|r| {
        if r.contains_key(host) {
            return ((), false);
        }
        let l = snap
            .materials
            .iter()
            .filter(|m| crate::printer_db::is_own_id(&m.base_id))
            .filter_map(|m| preset_for(&m.name).map(|preset| Added { preset, name: m.name.clone(), id: Some(m.base_id.clone()) }))
            .collect();
        r.insert(host.to_string(), l);
        ((), true)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::printer::PrinterMaterial;

    #[test]
    fn rename_follows_on_every_printer() {
        let a = |p: &str| Added { preset: p.into(), name: "Shown".into(), id: None };
        let mut r = Record::from([("one".into(), vec![a("Old"), a("Other")]), ("two".into(), vec![a("Old")])]);
        assert!(rename_in(&mut r, "Old", "New"));
        assert_eq!((r["one"][0].preset.as_str(), r["one"][1].preset.as_str(), r["two"][0].preset.as_str()), ("New", "Other", "New"));
        assert!(!rename_in(&mut r, "Old", "New"));
    }

    fn mat(name: &str, id: &str) -> PrinterMaterial {
        PrinterMaterial {
            base_id: id.into(),
            brand: "X".into(),
            name: name.into(),
            material_type: "PLA".into(),
            user_material: None,
            min_temp: 190.0,
            max_temp: 230.0,
            pressure_advance: None,
            nozzle_temp: None,
        }
    }

    #[test]
    fn seed_add_remove_missing() {
        // Under `cargo test` the record lives in memory only (see `path`).
        let host = "test-host.invalid";
        *CACHE.lock().unwrap() = Some(Record::new());
        let snap = PrinterSnapshot { materials: vec![mat("Generic PLA", "00001"), mat("Anycubic PLA Basic", "95001")], ..Default::default() };
        seed(host, &snap, |n| Some(format!("{n} @Creality K2 Pro 0.4 nozzle")));
        assert!(missing(host, &snap).is_empty());
        // Seeding happens once.
        seed(host, &PrinterSnapshot { materials: vec![mat("Other", "95009")], ..Default::default() }, |n| Some(n.into()));
        assert_eq!(with(|r| (r[host].len(), false)), 1);

        added(host, Added { preset: "Elegoo PLA".into(), name: "Elegoo PLA".into(), id: Some("95002".into()) });
        let factory = PrinterSnapshot { materials: vec![mat("Generic PLA", "00001")], ..Default::default() };
        let gone: Vec<String> = missing(host, &factory).into_iter().map(|a| a.name).collect();
        assert_eq!(gone, vec!["Anycubic PLA Basic", "Elegoo PLA"]);
        assert_eq!(missing(host, &factory)[0].id.as_deref(), Some("95001"));
        // No reply is not a reset.
        assert!(missing(host, &PrinterSnapshot::default()).is_empty());

        removed(host, &["Elegoo PLA".into()]);
        assert_eq!(missing(host, &factory).len(), 1);
    }
}
