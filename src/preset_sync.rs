//! Keeps the slicer's user filament presets the same on every computer that shares a folder
//! (Settings → Share between computers), without the Creality cloud.
//!
//! The shared folder gets `presets/creality-print/` and `presets/orcaslicer/`: a copy of each
//! user filament preset (`<name>.json`, and `base/<name>.json` for custom-vendor presets), plus
//! `deleted.json`, the presets deleted on some computer. Each computer remembers which version of
//! each preset it last synced (a hash of its settings) in its own data folder, so for each preset
//! it can tell where it changed:
//!
//! - changed only here: copied to the shared folder;
//! - changed only in the shared folder: copied into this computer's slicer folder;
//! - changed in both: nothing is overwritten; the app shows both and asks which to keep;
//! - deleted here: deleted in the shared folder and recorded in `deleted.json`, and the other
//!   computers delete it too. A preset missing from the shared folder without such a record is
//!   put back, so a folder that went empty never deletes anyone's presets.
//!
//! Anything overwritten or deleted, here or in the shared folder, is copied to a backup first.
//! Nothing is written into the slicer's folder while the slicer runs (it rewrites its presets when
//! it closes); those changes wait until it is closed. The `.info` files (cloud ids) and the
//! account folder (`user/<uid>`) stay per computer, so computers logged in differently, or not at
//! all, work. The settings hash leaves out `version`, which each computer's slicer stamps itself.

use crate::cp_store::{CpStore, Json, Slicer};
use anyhow::{Context, Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

const DELETED: &str = "deleted.json";

fn key(slicer: Slicer) -> &'static str {
    match slicer {
        Slicer::CrealityPrint => "creality-print",
        Slicer::Orca => "orcaslicer",
    }
}

/// The shared folder's copy of this slicer's presets.
pub fn shared_dir(folder: &Path, slicer: Slicer) -> PathBuf {
    folder.join("presets").join(key(slicer))
}

/// This computer's folder of user filament presets (the logged-in account's, else `default`).
pub fn local_dir(store: &CpStore) -> PathBuf {
    store.root.join("user").join(store.user_id.as_deref().unwrap_or("default")).join("filament")
}

/// What one sync did.
#[derive(Debug, Default, Clone)]
pub struct Report {
    /// Presets copied to the shared folder.
    pub sent: Vec<String>,
    /// Presets copied here from the shared folder.
    pub received: Vec<String>,
    pub deleted_here: Vec<String>,
    pub deleted_there: Vec<String>,
    /// Changes from other computers that wait until the slicer is closed.
    pub waiting: Vec<String>,
    pub conflicts: Vec<Conflict>,
    /// Files that couldn't be read or written; the rest went on.
    pub problems: Vec<String>,
    pub backup: Option<PathBuf>,
}

/// A preset changed both here and on another computer since the last sync.
#[derive(Debug, Clone)]
pub struct Conflict {
    /// Path inside the filament folder, e.g. `PLA.json` or `base/PLA.json`.
    pub rel: String,
    pub name: String,
    /// (setting, this computer's value, the shared folder's value)
    pub diffs: Vec<(String, String, String)>,
}

impl Report {
    /// Whether presets in this computer's slicer folder changed (they have to be read again).
    pub fn changed_here(&self) -> bool {
        !self.received.is_empty() || !self.deleted_here.is_empty()
    }

    /// One line for the UI, if anything moved.
    pub fn summary(&self, slicer: Slicer) -> Option<String> {
        let mut parts = vec![];
        let list = |v: &[String]| {
            if v.len() <= 3 { v.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", ") } else { format!("{} filaments", v.len()) }
        };
        if !self.received.is_empty() {
            parts.push(format!("got {} from other computers", list(&self.received)));
        }
        if !self.deleted_here.is_empty() {
            parts.push(format!("deleted {} here (deleted on another computer)", list(&self.deleted_here)));
        }
        if !self.sent.is_empty() {
            parts.push(format!("sent {} to the other computers", list(&self.sent)));
        }
        if !self.deleted_there.is_empty() {
            parts.push(format!("deleted {} on the other computers too", list(&self.deleted_there)));
        }
        if parts.is_empty() {
            return None;
        }
        let mut s = format!("Shared folder: {}.", parts.join("; "));
        if self.changed_here() {
            s += &format!(" They show in {} after it starts.", slicer.name());
        }
        if let Some(b) = &self.backup {
            s += &format!(" Backup in {}.", b.display());
        }
        Some(s)
    }
}

#[derive(Serialize, Deserialize, Default)]
struct State {
    /// The shared preset folder and the local one this was synced between. Another pair (a new
    /// shared folder, another Creality account) starts afresh: nothing is deleted on its account.
    shared: PathBuf,
    local: PathBuf,
    /// Settings hash of each preset as last synced.
    files: BTreeMap<String, String>,
    /// Deletions (`deleted.json` id) this computer made or carried out already. A preset made
    /// again later with the same settings is new, not a leftover of that deletion.
    #[serde(default)]
    deletions_done: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone)]
struct Deleted {
    /// Settings hash of the deleted version.
    hash: String,
    /// When (Unix time).
    when: i64,
    /// Tells this deletion from an earlier or later one of a preset with the same name.
    #[serde(default)]
    id: String,
}

/// A preset file as read.
struct File {
    hash: String,
    text: String,
    json: Json,
}

fn hash(j: &Json) -> String {
    use sha2::Digest;
    let mut j = j.clone();
    j.remove("version");
    // serde_json's map keeps keys sorted, so the same settings always give the same text.
    let text = Value::Object(j).to_string();
    sha2::Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// None when the file isn't a whole JSON object (being written right now, or damaged).
fn read(path: &Path) -> Option<File> {
    let text = std::fs::read_to_string(path).ok()?;
    match serde_json::from_str(&text).ok()? {
        Value::Object(json) => Some(File { hash: hash(&json), text, json }),
        _ => None,
    }
}

/// The presets in a filament folder: `X.json` and `base/X.json` → path.
fn list(dir: &Path) -> BTreeMap<String, PathBuf> {
    let mut out = BTreeMap::new();
    for (prefix, d) in [("", dir.to_path_buf()), ("base/", dir.join("base"))] {
        let Ok(rd) = std::fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || p.extension().and_then(|x| x.to_str()) != Some("json") || !p.is_file() {
                continue;
            }
            if prefix.is_empty() && name == DELETED {
                continue;
            }
            out.insert(format!("{prefix}{name}"), p);
        }
    }
    out
}

/// Write through a temporary file, so a dropped connection never leaves half a preset.
fn write_atomic(path: &Path, text: &str) -> Result<()> {
    let dir = path.parent().ok_or_else(|| anyhow!("no folder for {}", path.display()))?;
    std::fs::create_dir_all(dir).with_context(|| format!("making {}", dir.display()))?;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = dir.join(format!(".{name}.{}.tmp", std::process::id()));
    std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Same,
    /// Copy the shared folder's version here.
    Pull,
    /// Copy this computer's version to the shared folder.
    Push,
    DeleteHere,
    DeleteThere,
    Conflict,
}

/// What to do with one preset, from its settings hash here (`l`), in the shared folder (`s`), as
/// last synced (`b`) and as deleted on some computer (`t`). An edit always beats a deletion.
fn decide(l: Option<&str>, s: Option<&str>, b: Option<&str>, t: Option<&str>) -> Action {
    if l == s {
        return Action::Same;
    }
    if b.is_some() && l == b {
        return match s {
            Some(_) => Action::Pull,
            // Gone from the shared folder: deleted on purpose only if it was recorded.
            None if t.is_some() => Action::DeleteHere,
            None => Action::Push,
        };
    }
    if b.is_some() && s == b {
        return if l.is_some() { Action::Push } else { Action::DeleteThere };
    }
    match (l, s) {
        // Never synced here (or edited since): delete only the very version deleted elsewhere.
        (Some(l), None) => {
            if t == Some(l) {
                Action::DeleteHere
            } else {
                Action::Push
            }
        }
        // New elsewhere, or deleted here while edited elsewhere: the edit wins.
        (None, Some(_)) => Action::Pull,
        _ => Action::Conflict,
    }
}

/// One sync between a local and a shared filament folder.
struct Sync {
    local: PathBuf,
    shared: PathBuf,
    state_file: PathBuf,
    backup_root: PathBuf,
    /// The slicer account id, written into new `.info` files (None: not logged in).
    uid: Option<String>,
    state: State,
    deleted: BTreeMap<String, Deleted>,
    deleted_changed: bool,
    backup: Option<PathBuf>,
}

impl Sync {
    fn open(local: &Path, shared: &Path, state_file: &Path, backup_root: &Path, uid: Option<String>) -> Result<Self> {
        std::fs::create_dir_all(shared).with_context(|| format!("making {}", shared.display()))?;
        let state = std::fs::read_to_string(state_file)
            .ok()
            .and_then(|t| serde_json::from_str::<State>(&t).ok())
            .filter(|s| s.shared == shared && s.local == local)
            .unwrap_or_else(|| State { shared: shared.to_path_buf(), local: local.to_path_buf(), ..Default::default() });
        let deleted = match std::fs::read_to_string(shared.join(DELETED)) {
            Ok(t) => serde_json::from_str(&t).with_context(|| format!("reading {}", shared.join(DELETED).display()))?,
            Err(_) => BTreeMap::new(),
        };
        Ok(Sync {
            local: local.to_path_buf(),
            shared: shared.to_path_buf(),
            state_file: state_file.to_path_buf(),
            backup_root: backup_root.to_path_buf(),
            uid,
            state,
            deleted,
            deleted_changed: false,
            backup: None,
        })
    }

    /// Copy a file into this run's backup folder (`here/…` or `shared/…`), made on first use.
    fn back_up(&mut self, path: &Path, side: &str, rel: &str) -> Result<()> {
        if !path.exists() {
            return Ok(());
        }
        let dir = match &self.backup {
            Some(d) => d.clone(),
            None => {
                let d = self.backup_root.join(format!("{}-preset-sync", chrono::Local::now().format("%Y%m%d-%H%M%S")));
                self.backup = Some(d.clone());
                d
            }
        };
        let to = dir.join(side).join(rel).with_extension(path.extension().unwrap_or_default());
        std::fs::create_dir_all(to.parent().unwrap())?;
        std::fs::copy(path, &to).with_context(|| format!("backing up {}", path.display()))?;
        Ok(())
    }

    fn pull(&mut self, rel: &str, f: &File) -> Result<()> {
        let path = self.local.join(rel);
        let info = path.with_extension("info");
        self.back_up(&path, "here", rel)?;
        self.back_up(&info, "here", rel)?;
        write_atomic(&path, &f.text)?;
        // The cloud id stays this computer's own. Flag the preset for upload so Creality Print
        // doesn't download an older cloud copy over it.
        if info.exists() {
            crate::new_filament::mark_for_upload(&path)?;
        } else {
            let base_id = f.json.get("base_id").and_then(Value::as_str).unwrap_or("");
            std::fs::write(&info, crate::new_filament::info_text(self.uid.as_deref(), "", base_id))?;
        }
        self.state.files.insert(rel.to_string(), f.hash.clone());
        self.forget_deleted(rel);
        Ok(())
    }

    fn push(&mut self, rel: &str, f: &File) -> Result<()> {
        let path = self.shared.join(rel);
        self.back_up(&path, "shared", rel)?;
        write_atomic(&path, &f.text)?;
        self.state.files.insert(rel.to_string(), f.hash.clone());
        self.forget_deleted(rel);
        Ok(())
    }

    fn delete_here(&mut self, rel: &str) -> Result<()> {
        let path = self.local.join(rel);
        let info = path.with_extension("info");
        self.back_up(&path, "here", rel)?;
        self.back_up(&info, "here", rel)?;
        std::fs::remove_file(&path).with_context(|| format!("deleting {}", path.display()))?;
        let _ = std::fs::remove_file(&info);
        self.state.files.remove(rel);
        if let Some(d) = self.deleted.get(rel) {
            self.state.deletions_done.insert(rel.to_string(), d.id.clone());
        }
        Ok(())
    }

    fn delete_there(&mut self, rel: &str, hash: &str) -> Result<()> {
        let path = self.shared.join(rel);
        self.back_up(&path, "shared", rel)?;
        std::fs::remove_file(&path).with_context(|| format!("deleting {}", path.display()))?;
        let id = uuid::Uuid::new_v4().to_string();
        self.deleted.insert(rel.to_string(), Deleted { hash: hash.to_string(), when: chrono::Utc::now().timestamp(), id: id.clone() });
        self.state.deletions_done.insert(rel.to_string(), id);
        self.deleted_changed = true;
        self.state.files.remove(rel);
        Ok(())
    }

    fn forget_deleted(&mut self, rel: &str) {
        if self.deleted.remove(rel).is_some() {
            self.deleted_changed = true;
        }
    }

    fn save(&self) -> Result<()> {
        if self.deleted_changed {
            write_atomic(&self.shared.join(DELETED), &serde_json::to_string_pretty(&self.deleted)?)?;
        }
        if let Some(d) = self.state_file.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::fs::write(&self.state_file, serde_json::to_string_pretty(&self.state)?)?;
        Ok(())
    }

    fn run(&mut self, slicer_open: bool) -> Report {
        let mut r = Report::default();
        let here = list(&self.local);
        let there = list(&self.shared);
        // A side with nothing at all (a fresh shared folder, a reinstalled slicer) is filled from
        // the other one instead of deleting everything there.
        if here.is_empty() || there.is_empty() {
            self.state.files.clear();
        }
        let rels: BTreeSet<String> = here.keys().chain(there.keys()).chain(self.state.files.keys()).cloned().collect();
        for rel in rels {
            let l = match here.get(&rel) {
                None => None,
                Some(p) => match read(p) {
                    Some(f) => Some(f),
                    None => {
                        r.problems.push(format!("{} isn't a whole preset file; skipped it this time", p.display()));
                        continue;
                    }
                },
            };
            let s = match there.get(&rel) {
                None => None,
                Some(p) => match read(p) {
                    Some(f) => Some(f),
                    None => {
                        r.problems.push(format!("{} isn't a whole preset file; skipped it this time", p.display()));
                        continue;
                    }
                },
            };
            let name = l.as_ref().or(s.as_ref()).and_then(|f| f.json.get("name").and_then(Value::as_str).map(String::from)).unwrap_or_else(|| {
                rel.trim_start_matches("base/").trim_end_matches(".json").to_string()
            });
            let base = self.state.files.get(&rel).cloned();
            // Only a deletion this computer hasn't carried out yet can delete the preset here.
            let gone = self.deleted.get(&rel).filter(|d| self.state.deletions_done.get(&rel) != Some(&d.id)).map(|d| d.hash.clone());
            let action = decide(l.as_ref().map(|f| f.hash.as_str()), s.as_ref().map(|f| f.hash.as_str()), base.as_deref(), gone.as_deref());
            let done = match action {
                Action::Same => {
                    match &l {
                        Some(f) => {
                            self.state.files.insert(rel.clone(), f.hash.clone());
                            self.forget_deleted(&rel);
                        }
                        None => {
                            self.state.files.remove(&rel);
                        }
                    }
                    Ok(())
                }
                Action::Pull | Action::DeleteHere if slicer_open => {
                    r.waiting.push(name.clone());
                    Ok(())
                }
                Action::Pull => self.pull(&rel, s.as_ref().unwrap()).map(|_| r.received.push(name.clone())),
                Action::Push => self.push(&rel, l.as_ref().unwrap()).map(|_| r.sent.push(name.clone())),
                Action::DeleteHere => self.delete_here(&rel).map(|_| r.deleted_here.push(name.clone())),
                Action::DeleteThere => self.delete_there(&rel, base.as_deref().unwrap_or("")).map(|_| r.deleted_there.push(name.clone())),
                Action::Conflict => {
                    let (l, s) = (l.as_ref().unwrap(), s.as_ref().unwrap());
                    r.conflicts.push(Conflict { rel: rel.clone(), name: name.clone(), diffs: crate::watch::diff(&l.json, &s.json) });
                    Ok(())
                }
            };
            if let Err(e) = done {
                r.problems.push(format!("\"{name}\": {e:#}"));
            }
        }
        if let Err(e) = self.save() {
            r.problems.push(format!("saving the sync state: {e:#}"));
        }
        r.backup = self.backup.clone();
        r
    }
}

fn state_file(slicer: Slicer) -> Result<PathBuf> {
    Ok(crate::shared::local_dir()?.join(format!("preset-sync-{}.json", key(slicer))))
}

/// The folder for `store`'s slicer in the shared folder, if one is set and can be reached.
fn shared_for(store: &CpStore) -> Option<PathBuf> {
    let folder = crate::shared::folder()?;
    folder.is_dir().then(|| shared_dir(&folder, store.slicer))
}

fn open(store: &CpStore, shared: &Path) -> Result<Sync> {
    Sync::open(&local_dir(store), shared, &state_file(store.slicer)?, &crate::backup::root()?, store.user_id.clone())
}

/// Sync `store`'s user filament presets with the shared folder. None when no shared folder is set
/// or it can't be reached (the top bar says so). Runs off the UI thread: it touches the network.
/// With `slicer_open`, only this computer's changes go out; nothing is written into its folder.
pub fn sync(store: &CpStore, slicer_open: bool) -> Result<Option<Report>> {
    let Some(shared) = shared_for(store) else { return Ok(None) };
    let r = open(store, &shared)?.run(slicer_open);
    crate::shared::look();
    Ok(Some(r))
}

/// Settle a conflict: keep this computer's version (`keep_here`) or the shared folder's.
pub fn resolve(store: &CpStore, rel: &str, keep_here: bool) -> Result<String> {
    let shared = shared_for(store).ok_or_else(|| anyhow!("the shared folder can't be reached"))?;
    let mut s = open(store, &shared)?;
    let read_side = |dir: &Path| read(&dir.join(rel)).ok_or_else(|| anyhow!("{} can't be read", dir.join(rel).display()));
    let msg = if keep_here {
        let f = read_side(&s.local)?;
        s.push(rel, &f)?;
        "Kept this computer's version and sent it to the other computers."
    } else {
        if crate::watch::slicer_running(store.slicer) {
            return Err(anyhow!("close {} first: it would write its own copy back when it closes", store.slicer.name()));
        }
        let f = read_side(&s.shared)?;
        s.pull(rel, &f)?;
        "Kept the shared folder's version."
    };
    s.save()?;
    crate::shared::look();
    let name = rel.trim_start_matches("base/").trim_end_matches(".json");
    Ok(match &s.backup {
        Some(b) => format!("\"{name}\": {msg} (backup in {}).", b.display()),
        None => format!("\"{name}\": {msg}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn decisions() {
        use Action::*;
        let (a, b, c) = (Some("a"), Some("b"), Some("c"));
        assert_eq!(decide(a, a, None, None), Same);
        assert_eq!(decide(None, None, a, None), Same);
        // One side changed since the last sync.
        assert_eq!(decide(a, b, a, None), Pull);
        assert_eq!(decide(b, a, a, None), Push);
        // Both changed, or never synced and different.
        assert_eq!(decide(b, c, a, None), Conflict);
        assert_eq!(decide(a, b, None, None), Conflict);
        // New on one side.
        assert_eq!(decide(a, None, None, None), Push);
        assert_eq!(decide(None, a, None, None), Pull);
        // Deleted here: delete there. Deleted there with a record: delete here.
        assert_eq!(decide(None, a, a, None), DeleteThere);
        assert_eq!(decide(a, None, a, a), DeleteHere);
        // Gone from the shared folder without a record: put it back.
        assert_eq!(decide(a, None, a, None), Push);
        // An edit beats a deletion, both ways.
        assert_eq!(decide(b, None, a, a), Push);
        assert_eq!(decide(None, b, a, None), Pull);
        // Never synced here, but deleted elsewhere: only that very version goes.
        assert_eq!(decide(a, None, None, a), DeleteHere);
        assert_eq!(decide(b, None, None, a), Push);
    }

    #[test]
    fn hash_ignores_version_and_layout() {
        let a: Json = serde_json::from_str(r#"{"name":"P","version":"1","x":["1"]}"#).unwrap();
        let b: Json = serde_json::from_str("{\n  \"x\": [\"1\"],\n  \"version\": \"2\",\n  \"name\": \"P\"\n}").unwrap();
        let c: Json = serde_json::from_str(r#"{"name":"P","version":"1","x":["2"]}"#).unwrap();
        assert_eq!(hash(&a), hash(&b));
        assert_ne!(hash(&a), hash(&c));
    }

    struct Pc {
        local: PathBuf,
        state: PathBuf,
    }

    fn pc(root: &Path, n: &str) -> Pc {
        let local = root.join(n).join("user/1/filament");
        std::fs::create_dir_all(&local).unwrap();
        Pc { local, state: root.join(n).join("state.json") }
    }

    fn run(root: &Path, pc: &Pc, open: bool) -> Report {
        let shared = root.join("shared/presets/creality-print");
        Sync::open(&pc.local, &shared, &pc.state, &root.join("backups"), Some("1".into())).unwrap().run(open)
    }

    fn put(dir: &Path, rel: &str, temp: &str) {
        let p = dir.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        let name = rel.trim_start_matches("base/").trim_end_matches(".json");
        std::fs::write(p, json!({"name": name, "nozzle_temperature": [temp]}).to_string()).unwrap();
    }

    fn temp(dir: &Path, rel: &str) -> Option<String> {
        let f = read(&dir.join(rel))?;
        Some(f.json["nozzle_temperature"][0].as_str().unwrap().to_string())
    }

    #[test]
    fn two_computers() {
        let root = std::env::temp_dir().join(format!("fm-preset-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (a, b) = (pc(&root, "a"), pc(&root, "b"));
        let shared = root.join("shared/presets/creality-print");

        // A has two presets, B one of its own: after a sync each, both have all three.
        put(&a.local, "PLA.json", "210");
        put(&a.local, "base/Own.json", "200");
        put(&b.local, "PETG.json", "240");
        assert_eq!(run(&root, &a, false).sent.len(), 2);
        let r = run(&root, &b, false);
        assert_eq!((r.sent.len(), r.received.len()), (1, 2), "{r:?}");
        assert_eq!(temp(&b.local, "base/Own.json").as_deref(), Some("200"));
        assert!(b.local.join("PLA.info").exists(), "a received preset gets its own .info");
        assert!(std::fs::read_to_string(b.local.join("PLA.info")).unwrap().contains("user_id = 1"));
        assert_eq!(run(&root, &a, false).received, vec!["PETG".to_string()]);
        assert!(run(&root, &a, false).summary(Slicer::CrealityPrint).is_none(), "nothing left to do");

        // An edit on A reaches B; while B's slicer is open it waits.
        put(&a.local, "PLA.json", "215");
        assert_eq!(run(&root, &a, false).sent, vec!["PLA".to_string()]);
        assert_eq!(run(&root, &b, true).waiting, vec!["PLA".to_string()]);
        assert_eq!(temp(&b.local, "PLA.json").as_deref(), Some("210"));
        let r = run(&root, &b, false);
        assert_eq!(r.received, vec!["PLA".to_string()]);
        assert!(r.backup.as_ref().unwrap().join("here/PLA.json").exists(), "the old version is backed up");
        assert_eq!(temp(&b.local, "PLA.json").as_deref(), Some("215"));

        // Edited on both: a conflict, nothing overwritten; keeping B's settles it.
        put(&a.local, "PLA.json", "220");
        put(&b.local, "PLA.json", "225");
        run(&root, &a, false);
        let r = run(&root, &b, false);
        assert_eq!(r.conflicts.len(), 1);
        assert_eq!(r.conflicts[0].diffs, vec![("nozzle_temperature".to_string(), "225".to_string(), "220".to_string())]);
        assert_eq!(temp(&b.local, "PLA.json").as_deref(), Some("225"));
        assert_eq!(temp(&shared, "PLA.json").as_deref(), Some("220"));
        let mut s = Sync::open(&b.local, &shared, &b.state, &root.join("backups"), None).unwrap();
        let f = read(&b.local.join("PLA.json")).unwrap();
        s.push("PLA.json", &f).unwrap();
        s.save().unwrap();
        assert!(run(&root, &b, false).conflicts.is_empty());
        let r = run(&root, &a, false);
        assert!(r.conflicts.is_empty(), "A had synced 220, so the shared 225 is just newer");
        assert_eq!(temp(&a.local, "PLA.json").as_deref(), Some("225"));

        // Deleted on A: gone from the shared folder and then from B, with a record.
        std::fs::remove_file(a.local.join("PETG.json")).unwrap();
        assert_eq!(run(&root, &a, false).deleted_there, vec!["PETG".to_string()]);
        assert!(std::fs::read_to_string(shared.join(DELETED)).unwrap().contains("PETG.json"));
        assert_eq!(run(&root, &b, false).deleted_here, vec!["PETG".to_string()]);
        assert!(!b.local.join("PETG.json").exists());
        assert!(!b.local.join("PETG.info").exists());

        // Made again on A with the very same settings: new, not a leftover of that deletion.
        put(&a.local, "PETG.json", "240");
        assert_eq!(run(&root, &a, true).sent, vec!["PETG".to_string()], "sent even while the slicer is open");
        assert_eq!(run(&root, &b, false).received, vec!["PETG".to_string()]);
        std::fs::remove_file(a.local.join("PETG.json")).unwrap();
        run(&root, &a, false);
        run(&root, &b, false);
        assert!(!b.local.join("PETG.json").exists());

        // Removed from the shared folder by hand (no record): put back, not deleted.
        std::fs::remove_file(shared.join("PLA.json")).unwrap();
        assert_eq!(run(&root, &b, false).sent, vec!["PLA".to_string()]);
        assert!(a.local.join("PLA.json").exists());

        // An emptied shared folder is filled again, never emptying the computers.
        std::fs::remove_dir_all(&shared).unwrap();
        let r = run(&root, &a, false);
        assert!(r.deleted_here.is_empty() && r.sent.len() == 2, "{r:?}");

        // A half-written file is skipped, not taken for a deletion or an edit.
        std::fs::write(shared.join("PLA.json"), "{\"name\": \"PL").unwrap();
        let r = run(&root, &b, false);
        assert_eq!(r.problems.len(), 1);
        assert!(b.local.join("PLA.json").exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
