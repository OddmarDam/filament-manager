//! Where the spool inventory and calibration log live: the app's own data folder, or a folder the
//! user chose so several computers share them (a NAS share, Dropbox, OneDrive, Google Drive...).
//!
//! - Writes go to a temporary file that then replaces the real one, so a dropped network
//!   connection never leaves half a file. The previous version is kept as `<name>.bak`.
//! - A background thread looks at the shared folder every few seconds: whether it can be reached
//!   and when each file last changed. The UI asks it instead of touching the network itself, so a
//!   NAS that is down never freezes the window.
//! - While the folder can't be reached, reads fall back to the last copy seen (kept in
//!   `<data dir>/shared-cache/`) and writes fail with a message; nothing is saved locally to be
//!   merged later.

use anyhow::{Context, Result, anyhow};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, RwLock};
use std::time::{Duration, SystemTime};

/// The files that follow the shared folder. Backups, logs and settings stay on each computer.
pub const FILES: [&str; 2] = ["spools.json", "calibrations.json"];

static FOLDER: RwLock<Option<PathBuf>> = RwLock::new(None);

#[derive(Default)]
struct Seen {
    /// The folder this was seen for.
    folder: Option<PathBuf>,
    /// None until the first look.
    reachable: Option<bool>,
    modified: HashMap<String, SystemTime>,
    /// Newest change time, number and total size of the shared preset files (`presets/`).
    presets: Option<PresetsStamp>,
}

pub type PresetsStamp = (Option<SystemTime>, usize, u64);

static SEEN: Mutex<Option<Seen>> = Mutex::new(None);
static WATCH: Once = Once::new();

/// The app's own data folder (`~/.local/share/filament-manager`, `%APPDATA%\filament-manager\data`).
pub fn local_dir() -> Result<PathBuf> {
    let d = directories::ProjectDirs::from("", "", "filament-manager").ok_or_else(|| anyhow!("no data dir"))?;
    std::fs::create_dir_all(d.data_dir())?;
    Ok(d.data_dir().to_path_buf())
}

fn cache_dir() -> Result<PathBuf> {
    let d = local_dir()?.join("shared-cache");
    std::fs::create_dir_all(&d)?;
    Ok(d)
}

/// The shared folder, if one is set.
pub fn folder() -> Option<PathBuf> {
    FOLDER.read().ok()?.clone()
}

/// Use `path` (empty = the app's own folder). Call at startup with the saved setting.
pub fn set_folder(path: &str) {
    let p = path.trim();
    let new = (!p.is_empty()).then(|| PathBuf::from(p));
    if let Ok(mut f) = FOLDER.write() {
        *f = new.clone();
    }
    if let Ok(mut s) = SEEN.lock() {
        *s = None;
    }
    if new.is_some() {
        WATCH.call_once(|| {
            std::thread::spawn(|| {
                loop {
                    look();
                    std::thread::sleep(Duration::from_secs(3));
                }
            });
        });
    }
}

/// One look at the shared folder (off the UI thread; also right after a preset sync, so the app
/// doesn't take its own changes for another computer's).
pub fn look() {
    let Some(dir) = folder() else { return };
    let reachable = dir.is_dir();
    let mut modified = HashMap::new();
    let mut presets = None;
    if reachable {
        for f in FILES {
            if let Ok(t) = std::fs::metadata(dir.join(f)).and_then(|m| m.modified()) {
                modified.insert(f.to_string(), t);
            }
        }
        presets = Some(presets_stamp_of(&dir.join("presets")));
    }
    if let Ok(mut s) = SEEN.lock() {
        *s = Some(Seen { folder: Some(dir), reachable: Some(reachable), modified, presets });
    }
}

/// Every `.json` file in `presets/<slicer>/` and `presets/<slicer>/base/`.
fn presets_stamp_of(dir: &Path) -> PresetsStamp {
    let (mut newest, mut n, mut size) = (None, 0, 0);
    let slicers = std::fs::read_dir(dir).map(|rd| rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_else(|_| vec![]);
    for d in slicers.iter().flat_map(|d| [d.clone(), d.join("base")]) {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("json") {
                continue;
            }
            if let Ok(m) = e.metadata() {
                n += 1;
                size += m.len();
                newest = newest.max(m.modified().ok());
            }
        }
    }
    (newest, n, size)
}

/// The shared preset files as last seen (None: no shared folder, can't be reached, or not seen
/// yet). The app syncs presets again when this changes.
pub fn presets_stamp() -> Option<PresetsStamp> {
    seen(|s| s.presets).flatten()
}

/// What the background look last saw for the current folder.
fn seen<T>(f: impl FnOnce(&Seen) -> T) -> Option<T> {
    let dir = folder()?;
    let s = SEEN.lock().ok()?;
    s.as_ref().filter(|s| s.folder.as_ref() == Some(&dir)).map(f)
}

/// A line for the UI when the shared folder can't be reached, else None.
pub fn problem() -> Option<String> {
    let dir = folder()?;
    (seen(|s| s.reachable) == Some(Some(false)))
        .then(|| format!("The shared folder {} can't be reached. Showing the last copy; changes can't be saved until it's back.", dir.display()))
}

/// When `name` last changed in the shared folder, as last seen (None: no shared folder, or not
/// seen yet). For noticing changes made on another computer without touching the network.
pub fn stamp(name: &str) -> Option<SystemTime> {
    seen(|s| s.modified.get(name).copied()).flatten()
}

/// The folder files are read from and written to now. Errs when the shared folder is down.
fn dir() -> Result<(PathBuf, bool)> {
    match folder() {
        None => Ok((local_dir()?, false)),
        Some(d) => {
            let up = match seen(|s| s.reachable).flatten() {
                Some(up) => up,
                None => d.is_dir(),
            };
            if up {
                Ok((d, true))
            } else {
                Err(anyhow!("the shared folder {} can't be reached", d.display()))
            }
        }
    }
}

/// The file's text, or None if it doesn't exist yet. Falls back to the last copy seen when the
/// shared folder is down.
pub fn read(name: &str) -> Result<Option<String>> {
    match dir() {
        Ok((d, shared)) => {
            let p = d.join(name);
            if !p.exists() {
                return Ok(None);
            }
            let t = std::fs::read_to_string(&p).with_context(|| format!("reading {}", p.display()))?;
            if shared {
                if let Ok(c) = cache_dir() {
                    let _ = std::fs::write(c.join(name), &t);
                }
            }
            Ok(Some(t))
        }
        Err(_) => {
            let c = cache_dir()?.join(name);
            Ok(if c.exists() { Some(std::fs::read_to_string(c)?) } else { None })
        }
    }
}

/// When the file was last changed (None if it doesn't exist).
pub fn modified(name: &str) -> Option<SystemTime> {
    let (d, _) = dir().ok()?;
    std::fs::metadata(d.join(name)).and_then(|m| m.modified()).ok()
}

/// Replace the file: write a temporary file next to it, keep the old one as `.bak`, rename.
pub fn write(name: &str, text: &str) -> Result<()> {
    let (d, shared) = dir().map_err(|e| anyhow!("{e}; not saved"))?;
    write_in(&d, name, text)?;
    if shared {
        if let Ok(c) = cache_dir() {
            let _ = std::fs::write(c.join(name), text);
        }
        look();
    }
    Ok(())
}

fn write_in(d: &Path, name: &str, text: &str) -> Result<()> {
    let p = d.join(name);
    let tmp = d.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    if p.exists() {
        let _ = std::fs::copy(&p, d.join(format!("{name}.bak")));
    }
    std::fs::rename(&tmp, &p).with_context(|| format!("replacing {}", p.display()))?;
    Ok(())
}

/// Start sharing through `target`. Files the folder doesn't have yet are copied there from this
/// computer; files it already has are used as they are (this computer's own copy stays in its
/// data folder). Returns a line saying which was which.
pub fn start_sharing(target: &Path) -> Result<String> {
    if !target.is_dir() {
        return Err(anyhow!("{} isn't a folder that can be reached from here", target.display()));
    }
    let probe = target.join(format!(".filament-manager-test.{}", std::process::id()));
    std::fs::write(&probe, b"test").with_context(|| format!("can't write to {}", target.display()))?;
    let _ = std::fs::remove_file(&probe);
    let local = local_dir()?;
    let (mut copied, mut used) = (vec![], vec![]);
    for f in FILES {
        if target.join(f).exists() {
            used.push(f);
        } else if local.join(f).exists() {
            write_in(target, f, &std::fs::read_to_string(local.join(f))?)?;
            copied.push(f);
        }
    }
    let mut msg = String::new();
    if !copied.is_empty() {
        msg += &format!("Copied this computer's {} there. ", copied.join(" and "));
    }
    if !used.is_empty() {
        msg += &format!("Using the {} already there (this computer's own copy stays in {}). ", used.join(" and "), local.display());
    }
    Ok(msg.trim().to_string())
}

/// Stop sharing: copy the shared files into this computer's own folder (the old local ones are
/// kept as `.bak`), so it carries on with the latest data.
pub fn stop_sharing() -> Result<String> {
    let Some(d) = folder() else { return Ok(String::new()) };
    let local = local_dir()?;
    let from_cache = !d.is_dir();
    let src = if from_cache { cache_dir()? } else { d };
    let mut copied = vec![];
    for f in FILES {
        if src.join(f).exists() {
            write_in(&local, f, &std::fs::read_to_string(src.join(f))?)?;
            copied.push(f);
        }
    }
    Ok(match (copied.is_empty(), from_cache) {
        (true, _) => String::new(),
        (false, false) => format!("Copied the shared {} to this computer.", copied.join(" and ")),
        (false, true) => format!("The shared folder can't be reached; kept the last copy seen of {}.", copied.join(" and ")),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn write_replaces_and_keeps_a_backup() {
        let d = std::env::temp_dir().join(format!("fm-shared-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        write_in(&d, "spools.json", "one").unwrap();
        write_in(&d, "spools.json", "two").unwrap();
        assert_eq!(std::fs::read_to_string(d.join("spools.json")).unwrap(), "two");
        assert_eq!(std::fs::read_to_string(d.join("spools.json.bak")).unwrap(), "one");
        let leftovers = std::fs::read_dir(&d).unwrap().filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().ends_with(".tmp")).count();
        assert_eq!(leftovers, 0);
        std::fs::remove_dir_all(&d).unwrap();
    }
}

/// Two computers on one shared folder, and the folder going away. Changes global state and the
/// data folder, so run it alone:
/// `XDG_DATA_HOME=$(mktemp -d) cargo test two_computers -- --ignored`
#[cfg(test)]
#[test]
#[ignore]
fn two_computers() {
    use crate::inventory::Inventory;
    let dir = std::env::temp_dir().join(format!("fm-two-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    start_sharing(&dir).unwrap();
    set_folder(dir.to_str().unwrap());

    let mut a = Inventory::load().unwrap();
    a.spools.clear();
    a.save().unwrap();
    let mut b = Inventory::load().unwrap();
    std::thread::sleep(Duration::from_millis(20));
    a.spools.push(serde_json::from_str(r#"{"id":1,"preset":"P","vendor":"V","material":"PLA","color":"","net_g":1000,"empty_g":200,"remaining_g":900}"#).unwrap());
    a.save().unwrap();
    // B read before A's change: its save is refused, and after reloading it sees A's spool.
    let e = b.save().unwrap_err().to_string();
    assert!(e.contains("another computer"), "{e}");
    look();
    assert!(b.changed_elsewhere());
    b = Inventory::load().unwrap();
    assert_eq!(b.spools.len(), 1);
    b.save().unwrap();

    // Folder gone: reads give the last copy, writes are refused, problem() says so.
    let gone = dir.with_extension("moved");
    std::fs::rename(&dir, &gone).unwrap();
    look();
    assert!(problem().is_some());
    let c = Inventory::load().unwrap();
    assert_eq!(c.spools.len(), 1);
    let mut c = c;
    assert!(c.save().unwrap_err().to_string().contains("can't be reached"));

    // Back again; stop sharing copies the shared list to this computer.
    std::fs::rename(&gone, &dir).unwrap();
    look();
    assert!(problem().is_none());
    assert!(stop_sharing().unwrap().contains("spools.json"));
    set_folder("");
    assert_eq!(Inventory::load().unwrap().spools.len(), 1);
    std::fs::remove_dir_all(&dir).unwrap();
}
