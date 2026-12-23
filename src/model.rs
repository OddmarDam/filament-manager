//! Joins the four places a filament lives into one row per logical filament.
//!
//! Join keys: local `.info` `setting_id` == cloud `id` == printer `userMaterial` file name
//! (minus a `-n` suffix). CFS slots refer to a material by name only.

use crate::cloud::CloudItem;
use crate::cp_store::{CpStore, Origin};
use crate::printer::{PrinterMaterial, PrinterSnapshot, Slot};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Info,
    Warn,
    Stale,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Issue {
    /// The printer holds several copies of the same cloud preset.
    PrinterDuplicates(usize),
    /// On the printer, but the cloud preset it came from is gone.
    PrinterOrphan,
    /// Name like "Generic PLA … - Copy(1)".
    CopyName,
    /// Local preset that is not (yet) in the cloud, so the printer cannot get it.
    NotInCloud,
    /// In the cloud but there is no local file for it.
    CloudOnly,
    /// A `base/` preset for a nozzle other than the one configured.
    OtherNozzle(String),
}

impl Issue {
    pub fn severity(&self) -> Severity {
        match self {
            Issue::PrinterDuplicates(_) | Issue::PrinterOrphan | Issue::CopyName => Severity::Stale,
            Issue::NotInCloud | Issue::CloudOnly => Severity::Warn,
            Issue::OtherNozzle(_) => Severity::Info,
        }
    }
    pub fn text(&self) -> String {
        match self {
            Issue::PrinterDuplicates(n) => format!("printer holds {n} copies"),
            Issue::PrinterOrphan => "deleted from cloud, still on printer".into(),
            Issue::CopyName => "looks like an accidental copy".into(),
            Issue::NotInCloud => "not in cloud: the printer can't see it".into(),
            Issue::CloudOnly => "in cloud, no local preset".into(),
            Issue::OtherNozzle(n) => format!("for a {n} mm nozzle"),
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Row {
    pub name: String,
    pub vendor: String,
    pub material_type: String,
    /// Index into `CpStore::user`.
    pub local: Option<usize>,
    pub cloud: Option<CloudItem>,
    pub cloud_id: Option<String>,
    /// Indexes into `PrinterSnapshot::materials`.
    pub printer: Vec<usize>,
    /// Slot labels ("1A") whose material name matches.
    pub slots: Vec<String>,
    pub issues: Vec<Issue>,
}

impl Row {
    pub fn worst(&self) -> Option<Severity> {
        self.issues.iter().map(Issue::severity).max()
    }
}

pub struct Inputs<'a> {
    pub store: &'a CpStore,
    /// None when the cloud has not been loaded (no login, offline).
    pub cloud: Option<&'a [CloudItem]>,
    pub printer: Option<&'a PrinterSnapshot>,
    pub nozzle: &'a str,
}

/// "Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle" and "Anycubic PLA Basic" are the same filament.
/// Only a trailing "@<printer> nozzle" may differ ("… - Copy(1)" after it does not count).
pub fn same_name(preset: &str, other: &str) -> bool {
    preset == other || preset.strip_prefix(other).is_some_and(|rest| rest.starts_with(" @") && rest.ends_with(" nozzle"))
}

pub fn nozzle_of(name: &str) -> Option<String> {
    // "... @Creality K2 Pro 0.4 nozzle"
    let i = name.rfind(" nozzle")?;
    let head = &name[..i];
    Some(head.rsplit(' ').next()?.to_string())
}

pub fn build(inp: &Inputs) -> Vec<Row> {
    let mut rows: Vec<Row> = vec![];

    for (i, p) in inp.store.user.iter().enumerate() {
        let eff = inp.store.resolve(p);
        let id = p.info.as_ref().map(|i| i.setting_id.clone()).filter(|s| !s.is_empty());
        rows.push(Row {
            name: p.name.clone(),
            vendor: crate::cp_store::first_str(eff.get("filament_vendor")).unwrap_or_default(),
            material_type: crate::cp_store::first_str(eff.get("filament_type")).unwrap_or_default(),
            local: Some(i),
            cloud_id: id,
            ..Default::default()
        });
    }

    if let Some(cloud) = inp.cloud {
        for c in cloud.iter().filter(|c| c.is_filament()) {
            if let Some(r) = rows.iter_mut().find(|r| r.cloud_id.as_deref() == Some(&c.id)) {
                r.cloud = Some(c.clone());
            } else {
                rows.push(Row {
                    name: format!("(cloud {})", &c.id),
                    cloud_id: Some(c.id.clone()),
                    cloud: Some(c.clone()),
                    ..Default::default()
                });
            }
        }
    }

    if let Some(snap) = inp.printer {
        for (i, m) in snap.materials.iter().enumerate() {
            let Some(cid) = m.cloud_id() else {
                // Entries without a cloud path (added locally, or cleaned): match a local preset by
                // name, with or without the "@printer" part. Creality's own entries match nothing.
                if let Some(r) = rows.iter_mut().find(|r| r.local.is_some() && same_name(&r.name, &m.name)) {
                    r.printer.push(i);
                }
                continue;
            };
            if let Some(r) = rows.iter_mut().find(|r| r.cloud_id.as_deref() == Some(&cid)) {
                r.printer.push(i);
                if r.name.starts_with("(cloud ") {
                    r.name = m.name.clone();
                }
            } else {
                rows.push(Row {
                    name: m.name.clone(),
                    vendor: m.brand.clone(),
                    material_type: m.material_type.clone(),
                    cloud_id: Some(cid),
                    printer: vec![i],
                    ..Default::default()
                });
            }
        }
        for s in snap.slots.iter().chain(snap.external.iter()).filter(|s| s.loaded && !s.name.is_empty()) {
            // Prefer a row that is also on the printer; names are not unique.
            let idx = rows
                .iter()
                .position(|r| same_name(&r.name, &s.name) && !r.printer.is_empty())
                .or_else(|| rows.iter().position(|r| same_name(&r.name, &s.name)));
            if let Some(i) = idx {
                rows[i].slots.push(s.label());
            }
        }
    }

    for r in rows.iter_mut() {
        r.issues = issues(r, inp);
    }
    rows.sort_by(|a, b| b.worst().cmp(&a.worst()).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    rows
}

fn issues(r: &Row, inp: &Inputs) -> Vec<Issue> {
    let mut v = vec![];
    if r.printer.len() > 1 {
        v.push(Issue::PrinterDuplicates(r.printer.len()));
    }
    if let Some(_cloud) = inp.cloud {
        // Entries this app added over SSH never came from the cloud.
        let from_cloud = inp.printer.is_some_and(|s| r.printer.iter().any(|&i| s.materials[i].is_user()));
        if from_cloud && r.cloud.is_none() {
            v.push(Issue::PrinterOrphan);
        }
        if r.local.is_some() && r.cloud.is_none() && r.printer.is_empty() {
            v.push(Issue::NotInCloud);
        }
        if r.local.is_none() && r.cloud.is_some() {
            v.push(Issue::CloudOnly);
        }
    }
    if r.name.contains(" - Copy(") {
        v.push(Issue::CopyName);
    }
    if let Some(i) = r.local {
        let p = &inp.store.user[i];
        if p.origin == Origin::UserBase {
            if let Some(n) = nozzle_of(&p.name).filter(|n| n != inp.nozzle) {
                v.push(Issue::OtherNozzle(n));
            }
        }
    }
    v
}

pub fn slot_of<'a>(snap: &'a PrinterSnapshot, label: &str) -> Option<&'a Slot> {
    snap.slots.iter().chain(snap.external.iter()).find(|s| s.label() == label)
}

pub fn printer_entries<'a>(snap: &'a PrinterSnapshot, r: &Row) -> Vec<&'a PrinterMaterial> {
    r.printer.iter().map(|&i| &snap.materials[i]).collect()
}

/// Other filaments on the printer with the same tag ID as `m` (by name, sorted, once each).
/// An RFID tag holds only this ID, so on a tag these look like the same filament.
pub fn tag_id_twins<'a>(snap: &'a PrinterSnapshot, m: &PrinterMaterial) -> Vec<&'a str> {
    let mut v: Vec<&str> = snap.materials.iter().filter(|o| o.base_id == m.base_id && o.name != m.name).map(|o| o.name.as_str()).collect();
    v.sort_unstable();
    v.dedup();
    v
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

    #[test]
    fn joins_and_flags_real_data() {
        let store = CpStore::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp")).unwrap();
        let cloud = crate::cloud::parse_list(&fx("cloud/list.json")).unwrap();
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
        let rows = build(&Inputs { store: &store, cloud: Some(&cloud), printer: Some(&snap), nozzle: "0.4" });
        let get = |n: &str| rows.iter().find(|r| r.name == n).unwrap_or_else(|| panic!("no row {n}"));

        // Every printer user entry lands in exactly one row.
        assert_eq!(rows.iter().map(|r| r.printer.len()).sum::<usize>(), 43);

        let elegoo = get("Elegoo PLA");
        assert!(elegoo.local.is_some() && elegoo.cloud.is_some());
        assert_eq!(elegoo.printer.len(), 2);
        assert_eq!(elegoo.slots, vec!["1C"]);
        assert!(elegoo.issues.contains(&Issue::PrinterDuplicates(2)));

        // Deleted in the cloud long ago, 6 copies still on the printer.
        let hyper = get("Hyper PLA @Creality K2 Pro 0.4 nozzle - Copy(1)");
        assert_eq!(hyper.printer.len(), 6);
        assert!(hyper.issues.contains(&Issue::PrinterOrphan));
        assert!(hyper.issues.contains(&Issue::CopyName));

        // The Anycubic 0.4 preset made today has no cloud id yet.
        let any = get("Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle");
        assert!(any.issues.contains(&Issue::NotInCloud));

        // Cloud presets the fixture has no local file for.
        assert!(rows.iter().any(|r| r.issues.contains(&Issue::CloudOnly)));
    }

    #[test]
    fn matches_cleaned_printer_entries_by_name() {
        let store = CpStore::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp")).unwrap();
        let (slots, humidity) = crate::printer::parse_boxes(&fx("printer/boxsInfo.json"));
        let mut materials = crate::printer::parse_materials(&fx("printer/retMaterials.json"));
        for m in materials.iter_mut() {
            m.user_material = None; // as after the cleanup
        }
        materials.push(PrinterMaterial { name: "Anycubic PLA Basic".into(), ..materials[0].clone() });
        let mut slots = slots;
        slots[1].name = "Anycubic PLA Basic".into();
        let snap = PrinterSnapshot { materials, slots, humidity, auto_refill: None, print_state: None, status: None, ..Default::default() };
        // With the cloud checked: added over SSH is neither "deleted from cloud" nor unseen.
        let rows = build(&Inputs { store: &store, cloud: Some(&[]), printer: Some(&snap), nozzle: "0.4" });
        let any = rows.iter().find(|r| r.name.starts_with("Anycubic PLA Basic") && !r.printer.is_empty()).unwrap();
        assert!(!any.issues.contains(&Issue::PrinterOrphan) && !any.issues.contains(&Issue::NotInCloud));

        let rows = build(&Inputs { store: &store, cloud: None, printer: Some(&snap), nozzle: "0.4" });
        let get = |n: &str| rows.iter().find(|r| r.name == n).unwrap();
        assert_eq!(get("Elegoo PLA").printer.len(), 2);
        assert_eq!(get("Elegoo PLA").slots, vec!["1C"]);
        let any = get("Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle");
        assert_eq!(any.printer.len(), 1);
        assert_eq!(any.slots, vec!["1B"]);
        // Creality's own entries are not attached to anything.
        assert!(rows.iter().all(|r| r.printer.iter().all(|&i| !snap.materials[i].name.starts_with("Hyper PLA") || r.name.starts_with("Hyper PLA"))));
    }

    #[test]
    fn same_name_rules() {
        assert!(same_name("Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle", "Anycubic PLA Basic"));
        assert!(same_name("Elegoo PLA", "Elegoo PLA"));
        assert!(!same_name("Generic PLA @Creality K2 Pro 0.4 nozzle - Copy(1)", "Generic PLA"));
        assert!(!same_name("Elegoo PLA", "Elegoo"));
    }

    #[test]
    fn nozzle_from_name() {
        assert_eq!(nozzle_of("Anycubic PLA Basic @Creality K2 Pro 0.6 nozzle").as_deref(), Some("0.6"));
        assert_eq!(nozzle_of("Elegoo PLA"), None);
    }

    #[test]
    fn tag_id_twins_lists_other_names_once() {
        let m = |id: &str, name: &str| PrinterMaterial { base_id: id.into(), name: name.into(), ..crate::printer::parse_materials(&fx("printer/retMaterials.json"))[0].clone() };
        let snap = PrinterSnapshot { materials: vec![m("00001", "Generic PLA"), m("00001", "My PLA"), m("00001", "My PLA"), m("00001", "Generic PLA"), m("95001", "Own PLA")], ..Default::default() };
        assert_eq!(tag_id_twins(&snap, &snap.materials[0]), vec!["My PLA"]);
        assert!(tag_id_twins(&snap, &snap.materials[4]).is_empty());
    }
}
