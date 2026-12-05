//! Notices when the slicer changes its preset files while the app is open, and whether the
//! slicer is running.
//!
//! The app reads the presets once per refresh. Creality Print and OrcaSlicer write a user preset
//! when you save it there, when they sync with the cloud, and when they close. This module keeps
//! the change time and size of every preset file seen at the last load; when they differ, it
//! compares the files with the loaded presets and lists what really changed.

use crate::cp_store::{CpStore, Preset, Slicer, parse_info};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Change time and size of each `.json` / `.info` file in the watched folders.
pub type Snapshot = BTreeMap<PathBuf, (Option<SystemTime>, u64)>;

/// The folders the slicer keeps user filament presets in.
pub fn dirs(store: &CpStore) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for p in &store.user {
        if let Some(d) = p.path.parent() {
            if !out.iter().any(|x| x == d) {
                out.push(d.to_path_buf());
            }
        }
    }
    // A folder that was empty at load still has to be watched for new presets.
    let uid = store.user_id.clone().unwrap_or_else(|| "default".into());
    let fil = store.root.join("user").join(uid).join("filament");
    for d in [fil.join("base"), fil] {
        if !out.contains(&d) {
            out.push(d);
        }
    }
    out
}

pub fn snapshot(dirs: &[PathBuf]) -> Snapshot {
    let mut s = Snapshot::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("");
            if ext != "json" && ext != "info" {
                continue;
            }
            if let Ok(m) = e.metadata() {
                if m.is_file() {
                    s.insert(p, (m.modified().ok(), m.len()));
                }
            }
        }
    }
    s
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Added,
    Removed,
    /// Settings that differ: (key, before, after).
    Edited(Vec<(String, String, String)>),
    /// Only the cloud id in the `.info` changed (Creality Print uploaded it).
    Synced(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Change {
    pub name: String,
    pub kind: Kind,
}

fn show(v: Option<&Value>) -> String {
    match v {
        None => "–".into(),
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(a)) if a.len() == 1 => show(a.first()),
        Some(v) => v.to_string(),
    }
}

pub fn diff(old: &Map<String, Value>, new: &Map<String, Value>) -> Vec<(String, String, String)> {
    let mut keys: Vec<&String> = old.keys().chain(new.keys()).collect();
    keys.sort();
    keys.dedup();
    keys.into_iter()
        .filter(|k| old.get(*k) != new.get(*k))
        .map(|k| (k.clone(), show(old.get(k)), show(new.get(k))))
        .collect()
}

fn name_of(path: &Path, raw: Option<&Map<String, Value>>) -> String {
    raw.and_then(|r| r.get("name")).and_then(Value::as_str).map(String::from).unwrap_or_else(|| {
        path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
    })
}

fn read(path: &Path) -> Option<Map<String, Value>> {
    match serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// Compare the preset files on disk with the loaded store. Files whose content is unchanged
/// (a slicer rewriting the same preset on exit) are not listed.
pub fn changes(store: &CpStore, dirs: &[PathBuf]) -> Vec<Change> {
    let mut out = Vec::new();
    let mut on_disk: Vec<PathBuf> = Vec::new();
    for d in dirs {
        let Ok(rd) = std::fs::read_dir(d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) == Some("json") && p.is_file() {
                on_disk.push(p);
            }
        }
    }
    on_disk.sort();
    for p in &on_disk {
        let new = read(p);
        match store.user.iter().find(|u| &u.path == p) {
            None => out.push(Change { name: name_of(p, new.as_ref()), kind: Kind::Added }),
            Some(old) => {
                // A file caught half-written reads as None; the next check sees it whole.
                let Some(new) = new else { continue };
                let mut d = diff(&old.raw, &new);
                // A setting the slicer dropped falls back to the parent's value: show that one.
                // (And a setting it added used to come from the parent: show that value as before.)
                if d.iter().any(|(k, _, _)| !new.contains_key(k) || !old.raw.contains_key(k)) {
                    let eff_new = store.resolve(&Preset { raw: new.clone(), ..old.clone() });
                    let eff_old = store.resolve(old);
                    for (k, o, n) in d.iter_mut() {
                        if !new.contains_key(k.as_str()) {
                            *n = format!("{} (from parent)", show(eff_new.get(k.as_str())));
                        }
                        if !old.raw.contains_key(k.as_str()) {
                            *o = format!("{} (from parent)", show(eff_old.get(k.as_str())));
                        }
                    }
                }
                if !d.is_empty() {
                    out.push(Change { name: old.name.clone(), kind: Kind::Edited(d) });
                    continue;
                }
                let id = std::fs::read_to_string(p.with_extension("info")).ok().map(|t| parse_info(&t).setting_id).unwrap_or_default();
                let before = old.info.as_ref().map(|i| i.setting_id.clone()).unwrap_or_default();
                if id != before && !id.is_empty() {
                    out.push(Change { name: old.name.clone(), kind: Kind::Synced(id) });
                }
            }
        }
    }
    for u in &store.user {
        if !on_disk.contains(&u.path) {
            out.push(Change { name: u.name.clone(), kind: Kind::Removed });
        }
    }
    out
}

/// Is this slicer running? (It reads presets only at startup, and may write its own copy back.)
pub fn slicer_running(slicer: Slicer) -> bool {
    if crate::demo::active() {
        return false; // screenshot mode: the real slicer is none of the demo's business
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let Ok(out) = std::process::Command::new("tasklist").args(["/FO", "CSV", "/NH"]).creation_flags(CREATE_NO_WINDOW).output() else {
            return false;
        };
        let text = String::from_utf8_lossy(&out.stdout).to_lowercase();
        return text.lines().any(|l| {
            let exe = l.trim_start_matches('"').split('"').next().unwrap_or("");
            match slicer {
                Slicer::CrealityPrint => exe.starts_with("crealityprint"),
                Slicer::Orca => exe.starts_with("orca-slicer") || exe.starts_with("orcaslicer"),
            }
        });
    }
    #[cfg(not(windows))]
    {
        let me = std::process::id().to_string();
        let Ok(rd) = std::fs::read_dir("/proc") else { return false };
        rd.flatten().any(|e| {
            let pid = e.file_name().to_string_lossy().to_string();
            pid.chars().all(|c| c.is_ascii_digit())
                && pid != me
                && std::fs::read(e.path().join("cmdline")).map(|c| is_slicer_cmdline(slicer, &String::from_utf8_lossy(&c))).unwrap_or(false)
        })
    }
}

#[cfg_attr(windows, allow(dead_code))]
fn is_slicer_cmdline(slicer: Slicer, c: &str) -> bool {
    let exe = c.split('\0').next().unwrap_or("");
    let base = exe.rsplit('/').next().unwrap_or("");
    match slicer {
        Slicer::CrealityPrint => base == "CrealityPrint" || base.eq_ignore_ascii_case("crealityprint") || exe.ends_with("/CrealityPrint.AppImage"),
        Slicer::Orca => base.eq_ignore_ascii_case("orca-slicer") || base.eq_ignore_ascii_case("OrcaSlicer"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cp_store::Origin;
    use serde_json::json;

    fn obj(v: Value) -> Map<String, Value> {
        match v {
            Value::Object(m) => m,
            _ => unreachable!(),
        }
    }

    #[test]
    fn cmdlines() {
        assert!(is_slicer_cmdline(Slicer::CrealityPrint, "/app/CrealityPrint\0"));
        assert!(is_slicer_cmdline(Slicer::CrealityPrint, "/snap/crealityprint/12/usr/bin/crealityprint\0--x"));
        assert!(!is_slicer_cmdline(Slicer::CrealityPrint, "/usr/bin/zsh\0-c\0pgrep CrealityPrint"));
        assert!(is_slicer_cmdline(Slicer::Orca, "/opt/OrcaSlicer/bin/orca-slicer\0"));
    }

    #[test]
    fn finds_edits_new_and_deleted() {
        let dir = std::env::temp_dir().join(format!("fm-watch-{}", std::process::id()));
        let fil = dir.join("user/1/filament");
        std::fs::create_dir_all(&fil).unwrap();
        let a = fil.join("A.json");
        let b = fil.join("B.json");
        std::fs::write(&a, json!({"name": "A", "nozzle_temperature": ["210"]}).to_string()).unwrap();
        let store = CpStore {
            root: dir.clone(),
            user_id: Some("1".into()),
            user: vec![
                Preset { name: "A".into(), path: a.clone(), origin: Origin::User, raw: obj(json!({"name": "A", "nozzle_temperature": ["200"]})), info: None },
                Preset { name: "B".into(), path: b, origin: Origin::User, raw: obj(json!({"name": "B"})), info: None },
            ],
            ..Default::default()
        };
        std::fs::write(fil.join("C.json"), json!({"name": "C"}).to_string()).unwrap();
        let d = dirs(&store);
        let ch = changes(&store, &d);
        assert_eq!(ch.len(), 3, "{ch:?}");
        assert_eq!(ch[0].kind, Kind::Edited(vec![("nozzle_temperature".into(), "200".into(), "210".into())]));
        assert_eq!((ch[1].name.as_str(), &ch[1].kind), ("C", &Kind::Added));
        assert_eq!((ch[2].name.as_str(), &ch[2].kind), ("B", &Kind::Removed));
        assert_eq!(snapshot(&d).len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
