//! The printer's own material list, edited over root SSH (ethernet only on the K2).
//!
//! `/mnt/UDISK/creality/userdata/box/material_database.json` is a stored cloud reply
//! (`result.list[]`). Creality's services (`/etc/init.d/app`) read it at startup, so a change
//! needs `/etc/init.d/app restart`; Klipper and Moonraker keep running.
//! Entries without a `userMaterial` path work when Creality Print is logged out.
//! Uses one shared SSH connection: network intrusion prevention (e.g. UniFi IPS) can flag many
//! short SSH sessions as a scan and block port 22 for a while.
//!
//! The touchscreen's brand → type → name menus come from `material_option.json` next to it
//! (`{"Generic": {"PLA": "Generic PLA\nGeneric PLA-CF"}, ...}`, names joined by newlines). A filament
//! gets its own brand on the screen and on a CFS slot when its entry has that brand and the
//! option file lists it (found by k2-custom-filament-brands, github.com/biycash).

use crate::cp_store::{CpStore, Json, first_str};
use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

pub const DB: &str = "/mnt/UDISK/creality/userdata/box/material_database.json";
/// What the backup step reads back for a file the printer doesn't have.
const MISSING: &str = "__fm_missing__";
pub const OPTIONS: &str = "/mnt/UDISK/creality/userdata/box/material_option.json";
/// First id for entries with their own brand. Creality's ids are five digits up to the 29000s;
/// k2-custom-filament-brands counts up from 90001, so this stays clear of both.
const FIRST_OWN_ID: u32 = 95001;
/// Brands the firmware ships; never dropped from the option file.
const STOCK_BRANDS: &[&str] = &["Creality", "Generic"];
/// Printer settings copied from Creality's own Generic entry, not from the preset.
const SKIP: &[&str] = &["compatible_printers", "compatible_printers_condition", "compatible_prints", "compatible_prints_condition", "inherits"];

pub(crate) fn ssh(host: &str, cmd: &str, stdin: Option<&[u8]>) -> Result<String> {
    if crate::sim::dir().is_some() {
        return Err(anyhow!("simulated printer (FM_SIMULATE): no SSH"));
    }
    let mut c = Command::new("ssh");
    c.args(["-o", "BatchMode=yes", "-o", "StrictHostKeyChecking=accept-new", "-o", "ConnectTimeout=10", "-o", "LogLevel=ERROR"]);
    // Windows' OpenSSH has no connection sharing, so there every call is its own connection.
    #[cfg(not(windows))]
    c.args(["-o", "ControlMaster=auto", "-o", "ControlPath=/tmp/fm-ssh-%C", "-o", "ControlPersist=10m"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing up for each call
    }
    // The key the "Printer access" window installs; ssh still tries the user's own keys too.
    if let Some(k) = crate::access::key_path().filter(|k| k.exists()) {
        c.arg("-i").arg(k);
    }
    c.args([&format!("root@{host}"), cmd]);
    c.stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().context("running ssh")?;
    if let Some(data) = stdin {
        child.stdin.take().unwrap().write_all(data)?;
    }
    let out = child.wait_with_output()?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let hint = if err.contains("timed out") || err.contains("Connection refused") {
            " (is root access on, and does the network let port 22 through? Intrusion prevention may block repeated SSH)"
        } else if err.contains("Permission denied") {
            " (the printer has no key from this computer yet: open Settings → Set up access… to install one with the root password)"
        } else if err.contains("IDENTIFICATION HAS CHANGED") || err.contains("Host key verification failed") {
            " (the printer's host key changed, e.g. after a firmware update: open Settings → Set up access… to forget the old one)"
        } else {
            ""
        };
        return Err(anyhow!("ssh {host}: {}{hint}", err.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn read(host: &str) -> Result<Value> {
    let text = match crate::sim::dir() {
        Some(_) => crate::sim::read_text("material_database.json")?.ok_or_else(|| anyhow!("simulation folder has no material_database.json"))?,
        None => ssh(host, &format!("cat {DB}"), None)?,
    };
    let v: Value = serde_json::from_str(&text).context("printer material_database.json is not valid JSON")?;
    if v.pointer("/result/list").and_then(Value::as_array).is_none() {
        return Err(anyhow!("printer material_database.json has no result.list"));
    }
    Ok(v)
}

fn list(db: &Value) -> &Vec<Value> {
    db.pointer("/result/list").and_then(Value::as_array).expect("checked in read()")
}

fn val(v: &Value) -> String {
    match v {
        Value::Array(a) => a.iter().map(|x| x.as_str().map(String::from).unwrap_or_else(|| x.to_string())).collect::<Vec<_>>().join(","),
        Value::String(s) => s.clone(),
        o => o.to_string(),
    }
}

static OWN_BRANDS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether filaments go on the printer's list under their own brand (see the module docs), the
/// default, or all as Generic. Set from the "Own brands on the printer" setting.
pub fn custom_brands() -> bool {
    OWN_BRANDS.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn set_custom_brands(on: bool) {
    OWN_BRANDS.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// The printer brand for a preset: its `filament_vendor`, or "Generic" without one.
pub fn brand_of(eff: &Json) -> String {
    first_str(eff.get("filament_vendor")).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).unwrap_or_else(|| "Generic".into())
}

/// Whether a printer material id is one of ours (own brand), not Creality's.
pub fn is_own_id(id: &str) -> bool {
    id.parse::<u32>().is_ok_and(|n| n >= FIRST_OWN_ID)
}

fn own_id_of(m: &Value) -> Option<u32> {
    m.pointer("/base/id").and_then(Value::as_str).and_then(|s| s.parse::<u32>().ok()).filter(|&n| n >= FIRST_OWN_ID)
}

/// The own-brand id of the last (newest) entry whose name matches: of several copies, the one
/// slots bind to and `prune` keeps.
fn newest_own_id(db: &Value, matches: impl Fn(&str) -> bool) -> Option<u32> {
    list(db).iter().filter(|m| m.pointer("/base/name").and_then(Value::as_str).is_some_and(&matches)).filter_map(own_id_of).last()
}

fn next_free_id(db: &Value) -> u32 {
    list(db).iter().filter_map(own_id_of).max().map_or(FIRST_OWN_ID, |n| n + 1)
}

/// Id for an entry with its own brand: the one it already has, else the next free one from
/// `FIRST_OWN_ID`. Generic entries share their Generic parent's id instead.
fn own_id(db: &Value, name: &str) -> String {
    let n = newest_own_id(db, |n| n == name).unwrap_or_else(|| next_free_id(db));
    format!("{n:05}")
}

fn option_names(v: &Value) -> Vec<String> {
    v.as_str().unwrap_or_default().split('\n').filter(|n| !n.is_empty()).map(String::from).collect()
}

/// Take `name` out of every brand → type list. Lists left empty go, and so do brands left empty
/// unless the firmware ships them. Returns true if anything changed.
pub fn options_remove(opt: &mut Value, name: &str) -> bool {
    let Some(brands) = opt.as_object_mut() else { return false };
    let mut changed = false;
    for types in brands.values_mut() {
        let Some(types) = types.as_object_mut() else { continue };
        for v in types.values_mut() {
            let names = option_names(v);
            if names.iter().any(|n| n == name) {
                *v = json!(names.into_iter().filter(|n| n != name).collect::<Vec<_>>().join("\n"));
                changed = true;
            }
        }
        types.retain(|_, v| !option_names(v).is_empty());
    }
    brands.retain(|b, t| STOCK_BRANDS.contains(&b.as_str()) || t.as_object().is_some_and(|t| !t.is_empty()));
    changed
}

/// The touchscreen's brand → type → names menu, rebuilt from the printer's list. A Creality cloud
/// download of the list deletes `material_option.json`; without this, own brands couldn't come back.
pub fn options_from_db(db: &Value) -> Value {
    let mut o = json!({});
    for m in list(db) {
        let get = |k: &str| m.pointer(&format!("/base/{k}")).and_then(Value::as_str).unwrap_or_default();
        let (brand, mtype, name) = (get("brand"), get("meterialType"), get("name"));
        if !brand.is_empty() && !mtype.is_empty() && !name.is_empty() {
            options_add(&mut o, brand, mtype, name);
        }
    }
    o
}

/// The brand menu to write with own brands on: the printer's, or one rebuilt from its list.
fn options_for(host: &str, db: &Value) -> Result<Option<Value>> {
    if !custom_brands() {
        return Ok(None);
    }
    Ok(Some(read_options(host)?.unwrap_or_else(|| options_from_db(db))))
}

/// List `name` under `brand` → `mtype` (once), creating the brand and type as needed.
pub fn options_add(opt: &mut Value, brand: &str, mtype: &str, name: &str) {
    let Some(brands) = opt.as_object_mut() else { return };
    let types = brands.entry(brand).or_insert_with(|| json!({}));
    if !types.is_object() {
        *types = json!({});
    }
    let v = types.as_object_mut().unwrap().entry(mtype).or_insert_with(|| json!(""));
    let mut names = option_names(v);
    if !names.iter().any(|n| n == name) {
        names.push(name.to_string());
    }
    *v = json!(names.join("\n"));
}

/// A printer entry for a Creality Print preset, modelled on the "Generic <type>" entry, with the
/// preset's own brand.
pub fn entry_from_preset(store: &CpStore, preset_name: &str, display_name: &str, color: &str, db: &Value) -> Result<Value> {
    entry_with_brands(store, preset_name, display_name, color, db, custom_brands())
}

/// `entry_from_preset`, with own brands on or off.
fn entry_with_brands(store: &CpStore, preset_name: &str, display_name: &str, color: &str, db: &Value, own_brands: bool) -> Result<Value> {
    let p = store.find(preset_name).ok_or_else(|| anyhow!("preset {preset_name} not found"))?;
    let eff = store.resolve(p);
    let mtype = first_str(eff.get("filament_type")).ok_or_else(|| anyhow!("preset has no filament_type"))?;
    let generic = list(db)
        .iter()
        .find(|m| m.get("userMaterial").is_none() && m.pointer("/base/brand") == Some(&json!("Generic")) && m.pointer("/base/name").and_then(Value::as_str).is_some_and(|n| n.eq_ignore_ascii_case(&format!("Generic {mtype}"))))
        .ok_or_else(|| anyhow!("the printer has no Generic {mtype} entry to model the new one on"))?;

    let mut kv = generic["kvParam"].as_object().cloned().unwrap_or_default();
    for (k, v) in kv.iter_mut() {
        if SKIP.contains(&k.as_str()) {
            continue;
        }
        if let Some(pv) = eff.get(k) {
            *v = json!(val(pv));
        }
    }
    let num = |k: &str, d: f64| first_str(eff.get(k)).and_then(|s| s.parse::<f64>().ok()).unwrap_or(d);
    let mut base = generic["base"].as_object().cloned().unwrap_or_default();
    base.remove("mixColorInfoList");
    base.remove("alias");
    let brand = if own_brands { brand_of(&eff) } else { "Generic".to_string() };
    if brand != "Generic" {
        base.insert("id".into(), json!(own_id(db, display_name)));
    }
    base.insert("name".into(), json!(display_name));
    base.insert("brand".into(), json!(brand));
    base.insert("meterialType".into(), json!(mtype));
    base.insert("colors".into(), json!([color]));
    base.insert("density".into(), json!(num("filament_density", 1.24)));
    base.insert("minTemp".into(), json!(num("nozzle_temperature_range_low", 190.0) as i64));
    base.insert("maxTemp".into(), json!(num("nozzle_temperature_range_high", 240.0) as i64));
    base.insert("rank".into(), json!(9100));

    let mut e = serde_json::Map::new();
    for k in ["engineVersion", "printerIntName", "nozzleDiameter"] {
        if let Some(v) = generic.get(k) {
            e.insert(k.into(), v.clone());
        }
    }
    e.insert("base".into(), Value::Object(base));
    e.insert("kvParam".into(), Value::Object(kv));
    Ok(Value::Object(e))
}

/// Replace the entry with the same name, or append. Of several copies the last (the newest) is
/// replaced: that is the one slots bind to and `prune` keeps. Returns true if one was replaced.
pub fn upsert(db: &mut Value, entry: Value) -> bool {
    let name = entry.pointer("/base/name").cloned();
    let l = db.pointer_mut("/result/list").and_then(Value::as_array_mut).unwrap();
    let replaced = match l.iter().rposition(|m| m.pointer("/base/name") == name.as_ref()) {
        Some(i) => {
            l[i] = entry;
            true
        }
        None => {
            l.push(entry);
            false
        }
    };
    let n = l.len();
    db["result"]["count"] = json!(n);
    replaced
}

/// The touchscreen's brand → type → names list, or None if the firmware has no such file.
pub fn read_options(host: &str) -> Result<Option<Value>> {
    let text = match crate::sim::dir() {
        Some(_) => crate::sim::read_text("material_option.json")?.unwrap_or_default(),
        None => ssh(host, &format!("if [ -f {OPTIONS} ]; then cat {OPTIONS}; fi"), None)?,
    };
    if text.trim().is_empty() {
        return Ok(None);
    }
    let v: Value = serde_json::from_str(&text).context("printer material_option.json is not valid JSON")?;
    if !v.is_object() {
        return Err(anyhow!("printer material_option.json is not a JSON object"));
    }
    Ok(Some(v))
}

/// Raise `result.version` by one. Phone apps that write CFS RFID tags (SpoolID) only fetch the
/// printer's list when its version is newer than their copy, so without this they never see the
/// filaments we add. +1 (not "now") so a later Creality cloud update, whose version is a
/// timestamp, still counts as newer.
fn bump_version(db: &mut Value) {
    let Some(r) = db.get_mut("result").and_then(Value::as_object_mut) else { return };
    let next = match r.get("version") {
        Some(Value::String(s)) => s.trim().parse::<u64>().ok().map(|n| json!((n + 1).to_string())),
        Some(Value::Number(n)) => n.as_u64().map(|n| json!(n + 1)),
        _ => None,
    };
    if let Some(v) = next {
        r.insert("version".into(), v);
    }
}

/// Back up locally, upload, swap in, restart Creality's services. Refuses during a print.
/// `options` is written alongside the material list when given.
pub fn write(host: &str, db: &Value, options: Option<&Value>) -> Result<std::path::PathBuf> {
    let state = crate::printer::print_state(host)?;
    if state == "printing" || state == "paused" {
        return Err(anyhow!("printer is {state}; not restarting its services now"));
    }
    let mut db = db.clone();
    bump_version(&mut db);
    let mut files = vec![(DB, serde_json::to_string_pretty(&db)?)];
    if let Some(o) = options {
        files.push((OPTIONS, serde_json::to_string_pretty(o)?));
    }
    let bdir = crate::backup::new_dir("printer-db")?;
    if crate::sim::dir().is_some() {
        for (path, text) in &files {
            let name = path.rsplit('/').next().unwrap();
            if let Some(cur) = crate::sim::read_text(name)? {
                crate::backup::write_text(&bdir, name, &cur)?;
            }
            crate::sim::write_text(name, text)?;
        }
        return Ok(bdir);
    }
    for (path, _) in &files {
        // The brand menu may be missing (a Creality cloud download deletes it): nothing to back up.
        let current = ssh(host, &format!("if [ -f {path} ]; then cat {path}; else echo {MISSING}; fi"), None)?;
        if current.trim() != MISSING {
            crate::backup::write_text(&bdir, path.rsplit('/').next().unwrap(), &current)?;
        }
    }

    let mut uploaded = Vec::new();
    for (path, text) in &files {
        let sum = format!("{:x}", md5::compute(text.as_bytes()));
        let got = ssh(host, &format!("cat > {path}.new && md5sum {path}.new"), Some(text.as_bytes()));
        uploaded.push(*path);
        if !got.as_deref().is_ok_and(|g| g.starts_with(&sum)) {
            let rm = uploaded.iter().map(|p| format!("{p}.new")).collect::<Vec<_>>().join(" ");
            ssh(host, &format!("rm -f {rm}"), None).ok();
            return Err(anyhow!("upload check failed for {path}; nothing changed"));
        }
    }
    let swap = files.iter().map(|(p, _)| format!("mv {p}.new {p}")).collect::<Vec<_>>().join(" && ");
    ssh(host, &format!("{swap} && sync && /etc/init.d/app restart"), None)?;
    Ok(bdir)
}

/// Add or update one filament on the printer and wait until it shows up.
pub fn add_filament(host: &str, store: &CpStore, preset_name: &str, display_name: &str, color: &str) -> Result<String> {
    add_filament_replacing(host, store, preset_name, display_name, color, &[])
}

/// Like `add_filament`, and in the same write (one touchscreen restart) remove the entries named
/// in `replaces`: a renamed filament's old entries.
pub fn add_filament_replacing(host: &str, store: &CpStore, preset_name: &str, display_name: &str, color: &str, replaces: &[String]) -> Result<String> {
    let mut db = read(host)?;
    let replaces: Vec<String> = replaces.iter().filter(|n| n.as_str() != display_name).cloned().collect();
    // A renamed filament keeps its own-brand id, so its refill group stays the same.
    let old_id = newest_own_id(&db, |n| replaces.iter().any(|r| r == n)).map(|n| format!("{n:05}"));
    let removed = prune(&mut db, &replaces, &[]);
    // Keep the name the printer already uses for this preset (older entries carry the full name).
    let has = |n: &str| list(&db).iter().any(|m| m.pointer("/base/name").and_then(Value::as_str) == Some(n));
    let display_name = if !has(display_name) && has(preset_name) { preset_name } else { display_name };
    let mut entry = entry_from_preset(store, preset_name, display_name, color, &db)?;
    let brand = entry.pointer("/base/brand").and_then(Value::as_str).unwrap_or("Generic").to_string();
    if let (Some(id), true) = (&old_id, brand != "Generic") {
        entry["base"]["id"] = json!(id);
    }
    let mtype = entry.pointer("/base/meterialType").and_then(Value::as_str).unwrap_or_default().to_string();
    // Without own brands the touchscreen menu file is left alone, as before.
    let mut options = options_for(host, &db)?;
    match options.as_mut() {
        Some(o) => {
            // The name moves if the brand or type changed since it was last added.
            for n in &replaces {
                options_remove(o, n);
            }
            options_remove(o, display_name);
            options_add(o, &brand, &mtype, display_name);
        }
        None if brand != "Generic" => {
            return Err(anyhow!(
                "this printer has no {OPTIONS}, so it can't show the brand \"{brand}\"; set the preset's vendor to Generic"
            ));
        }
        None => {}
    }
    let new_id = entry.pointer("/base/id").and_then(Value::as_str).filter(|id| is_own_id(id)).map(String::from);
    let replaced = upsert(&mut db, entry);
    let bdir = write(host, &db, options.as_ref())?;
    crate::printer_record::removed(host, &replaces);
    crate::printer_record::added(host, crate::printer_record::Added { preset: preset_name.into(), name: display_name.into(), id: new_id });
    // Services take ~20-60 s to come back.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        std::thread::sleep(std::time::Duration::from_secs(5));
        if let Ok(snap) = crate::printer::fetch(host) {
            if snap.materials.iter().any(|m| m.name == display_name) {
                let what = match (removed, replaced) {
                    (0, true) => "Updated".to_string(),
                    (0, false) => "Added".to_string(),
                    _ => format!("Renamed {} to", replaces.iter().map(|n| format!("\"{n}\"")).collect::<Vec<_>>().join(", ")),
                };
                return Ok(format!(
                    "{what} \"{display_name}\" (brand {brand}) on the printer ({} materials). Old list backed up in {}",
                    snap.materials.len(),
                    bdir.display()
                ));
            }
        }
        if std::time::Instant::now() > deadline {
            return Err(anyhow!("wrote the list, but the printer didn't show \"{display_name}\" within 2 minutes; backup in {}", bdir.display()));
        }
    }
}

/// Take entries out of the list: every entry named in `remove`, and for each name in `dedupe` all
/// but the last copy (the newest; the printer appends). Returns how many entries went.
pub fn prune(db: &mut Value, remove: &[String], dedupe: &[String]) -> usize {
    let Some(l) = db.pointer_mut("/result/list").and_then(Value::as_array_mut) else { return 0 };
    let name_of = |m: &Value| m.pointer("/base/name").and_then(Value::as_str).unwrap_or_default().to_string();
    let names: Vec<String> = l.iter().map(name_of).collect();
    let before = l.len();
    let mut i = 0;
    l.retain(|_| {
        let n = &names[i];
        let later_copy = names[i + 1..].contains(n);
        i += 1;
        !(remove.contains(n) || (dedupe.contains(n) && later_copy))
    });
    let n = l.len();
    db["result"]["count"] = json!(n);
    before - n
}

/// Names that appear more than once on the printer's list.
pub fn duplicated_names(names: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut seen = std::collections::BTreeMap::<String, usize>::new();
    for n in names {
        *seen.entry(n).or_default() += 1;
    }
    seen.into_iter().filter(|(_, c)| *c > 1).map(|(n, _)| n).collect()
}

/// The names in `remove` that are Creality's own "Generic <type>" entries. New entries are modelled
/// on those and slots fall back to them, so they are never taken off the list.
fn stock_generics<'a>(db: &Value, remove: &'a [String]) -> Vec<&'a str> {
    let is_stock = |n: &str| {
        list(db).iter().any(|m| {
            let get = |k: &str| m.pointer(&format!("/base/{k}")).and_then(Value::as_str).unwrap_or_default();
            get("name") == n && get("brand") == "Generic" && n.eq_ignore_ascii_case(&format!("Generic {}", get("meterialType")))
        })
    };
    remove.iter().map(String::as_str).filter(|n| is_stock(n)).collect()
}

/// Clean the printer's list in one write (one touchscreen restart): remove the filaments in
/// `remove` and keep only one copy of those in `dedupe`.
pub fn clean_list(host: &str, remove: &[String], dedupe: &[String]) -> Result<String> {
    let mut db = read(host)?;
    let stock = stock_generics(&db, remove);
    if !stock.is_empty() {
        return Err(anyhow!("\"{}\" is Creality's own entry, which other filaments are built on; it stays on the printer", stock.join("\", \"")));
    }
    let removed = prune(&mut db, remove, dedupe);
    if removed == 0 {
        return Ok("Nothing to remove: the printer's list already matches.".into());
    }
    let want = list(&db).len();
    let mut options = read_options(host)?;
    let options_changed = options.as_mut().is_some_and(|o| remove.iter().fold(false, |c, n| options_remove(o, n) || c));
    let bdir = write(host, &db, if options_changed { options.as_ref() } else { None })?;
    crate::printer_record::removed(host, remove);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        std::thread::sleep(std::time::Duration::from_secs(5));
        if let Ok(snap) = crate::printer::fetch(host) {
            if snap.materials.len() == want {
                return Ok(format!(
                    "Removed {removed} entr{} from the printer's list ({want} left). Old list backed up in {}",
                    if removed == 1 { "y" } else { "ies" },
                    bdir.display()
                ));
            }
        }
        if std::time::Instant::now() > deadline {
            return Err(anyhow!("wrote the list, but the printer didn't show {want} entries within 2 minutes; backup in {}", bdir.display()));
        }
    }
}

/// Put back filaments this app added that the printer's list lost (a firmware update resets it
/// to the factory copy): one write, one touchscreen restart. Each comes back under its own brand
/// with its old id where it had one, so slots bound to it work again. Filaments whose preset is
/// gone are skipped and named in the reply.
pub fn restore(host: &str, store: &CpStore, items: &[crate::printer_record::Added]) -> Result<String> {
    let mut db = read(host)?;
    let mut options = options_for(host, &db)?;
    // Those with a recorded id first, so a new id handed out to another never takes theirs.
    let mut items: Vec<_> = items.to_vec();
    items.sort_by_key(|a| a.id.is_none());
    let (mut done, mut skipped) = (Vec::new(), Vec::new());
    for a in &items {
        let Some(p) = store.find(&a.preset) else {
            skipped.push(format!("{} (its preset \"{}\" is gone)", a.name, a.preset));
            continue;
        };
        let color = first_str(store.resolve(p).get("default_filament_colour")).filter(|c| c.len() == 7).unwrap_or_else(|| "#000000".into());
        let mut entry = entry_from_preset(store, &a.preset, &a.name, &color, &db)?;
        let brand = entry.pointer("/base/brand").and_then(Value::as_str).unwrap_or("Generic").to_string();
        let mtype = entry.pointer("/base/meterialType").and_then(Value::as_str).unwrap_or_default().to_string();
        if brand != "Generic" {
            let taken = |id: &str| list(&db).iter().any(|m| m.pointer("/base/id").and_then(Value::as_str) == Some(id) && m.pointer("/base/name").and_then(Value::as_str) != Some(a.name.as_str()));
            if let Some(id) = a.id.as_deref().filter(|id| is_own_id(id) && !taken(id)) {
                entry["base"]["id"] = json!(id);
            }
        }
        match options.as_mut() {
            Some(o) => {
                options_remove(o, &a.name);
                options_add(o, &brand, &mtype, &a.name);
            }
            None if brand != "Generic" => {
                skipped.push(format!("{} (this printer has no {OPTIONS} for the brand {brand})", a.name));
                continue;
            }
            None => {}
        }
        let id = entry.pointer("/base/id").and_then(Value::as_str).filter(|id| is_own_id(id)).map(String::from);
        upsert(&mut db, entry);
        done.push(crate::printer_record::Added { preset: a.preset.clone(), name: a.name.clone(), id });
    }
    if done.is_empty() {
        return Err(anyhow!("nothing to put back: {}", skipped.join("; ")));
    }
    let bdir = write(host, &db, options.as_ref())?;
    for a in &done {
        crate::printer_record::added(host, a.clone());
    }
    let names = done.iter().map(|a| format!("\"{}\"", a.name)).collect::<Vec<_>>().join(", ");
    let skipped = if skipped.is_empty() { String::new() } else { format!(" Not put back: {}.", skipped.join("; ")) };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        std::thread::sleep(std::time::Duration::from_secs(5));
        if let Ok(snap) = crate::printer::fetch(host) {
            if done.iter().all(|a| snap.materials.iter().any(|m| m.name == a.name)) {
                return Ok(format!("Put back {names} on the printer ({} materials).{skipped} Old list backed up in {}", snap.materials.len(), bdir.display()));
            }
        }
        if std::time::Instant::now() > deadline {
            return Err(anyhow!("wrote the list, but the printer didn't show {names} within 2 minutes;{skipped} backup in {}", bdir.display()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn printer_db() -> Value {
        // The fixture is the websocket reply; wrap it like the file on disk.
        let p = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/printer/retMaterials.json");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        let l = v["retMaterials"].clone();
        json!({"code":0,"msg":"ok","reqId":"x","result":{"list": l, "count": 98, "version":"1"}})
    }

    #[test]
    fn brand_menu_rebuilt_from_the_list() {
        // A cloud download deletes material_option.json; the menu comes back from the list itself.
        let o = options_from_db(&printer_db());
        let names = |b: &str, t: &str| option_names(&o[b][t]);
        assert!(names("Generic", "PLA").contains(&"Generic PLA".to_string()));
        assert!(names("Creality", "PLA").contains(&"Hyper PLA".to_string()));
        let mut o = o;
        options_add(&mut o, "Anycubic", "PLA", "Anycubic PLA Basic");
        assert_eq!(option_names(&o["Anycubic"]["PLA"]), vec!["Anycubic PLA Basic"]);
    }

    #[test]
    fn builds_and_upserts_anycubic() {
        let store = CpStore::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp")).unwrap();
        let mut db = printer_db();
        let e = entry_with_brands(&store, "Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle", "Anycubic PLA Basic", "#000000", &db, true).unwrap();
        assert_eq!(e.pointer("/base/name").unwrap(), "Anycubic PLA Basic");
        // Its own brand and an id of its own, not Generic PLA's 00001.
        assert_eq!(e.pointer("/base/brand").unwrap(), "Anycubic");
        assert_eq!(e.pointer("/base/id").unwrap(), "95001");
        assert!(e.get("userMaterial").is_none());
        assert_eq!(e.pointer("/kvParam/filament_vendor").unwrap(), "Anycubic");
        // Same keys as the Generic PLA entry.
        let generic = list(&db).iter().find(|m| m.pointer("/base/name") == Some(&json!("Generic PLA"))).unwrap();
        assert_eq!(
            e["kvParam"].as_object().unwrap().keys().collect::<Vec<_>>(),
            generic["kvParam"].as_object().unwrap().keys().collect::<Vec<_>>()
        );
        assert!(!upsert(&mut db, e.clone()));
        assert_eq!(db["result"]["count"], 99);
        assert!(upsert(&mut db, e));
        assert_eq!(db["result"]["count"], 99);

        // Built again, it keeps its id; another brand's filament gets the next one.
        let again = entry_with_brands(&store, "Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle", "Anycubic PLA Basic", "#000000", &db, true).unwrap();
        assert_eq!(again.pointer("/base/id").unwrap(), "95001");
        let elegoo = entry_with_brands(&store, "Elegoo PLA", "Elegoo PLA", "#ffffff", &db, true).unwrap();
        assert_eq!(elegoo.pointer("/base/brand").unwrap(), "ELEGOO");
        assert_eq!(elegoo.pointer("/base/id").unwrap(), "95002");
    }

    #[test]
    fn own_brands_off_gives_generic() {
        assert!(custom_brands(), "own brands are on by default");
        let store = CpStore::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp")).unwrap();
        let db = printer_db();
        let e = entry_with_brands(&store, "Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle", "Anycubic PLA Basic", "#000000", &db, false).unwrap();
        assert_eq!(e.pointer("/base/brand").unwrap(), "Generic");
        assert_eq!(e.pointer("/base/id").unwrap(), "00001");
    }

    #[test]
    fn generic_vendor_keeps_generic_id() {
        let store = CpStore::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp")).unwrap();
        let db = printer_db();
        let e = entry_from_preset(&store, "Generic PLA @Creality K2 Pro 0.4 nozzle - Copy(1)", "My PLA", "#000000", &db).unwrap();
        assert_eq!(e.pointer("/base/brand").unwrap(), "Generic");
        assert_eq!(e.pointer("/base/id").unwrap(), "00001");
    }

    #[test]
    fn update_changes_the_copy_that_is_kept() {
        let entry = |id: &str, pa: &str| json!({"base": {"name": "Mine", "brand": "X", "meterialType": "PLA", "id": id}, "kvParam": {"pressure_advance": pa}});
        let mut db = json!({"result": {"list": [entry("95001", "0.01"), entry("95002", "0.02")]}});
        assert_eq!(own_id(&db, "Mine"), "95002", "the newest copy's id");
        assert_eq!(newest_own_id(&db, |n| n == "Mine"), Some(95002), "a rename keeps the same one");
        assert_eq!(own_id(&db, "Another"), "95003");
        assert!(upsert(&mut db, entry("95002", "0.05")));
        assert_eq!(prune(&mut db, &[], &["Mine".into()]), 1);
        assert_eq!(list(&db).len(), 1);
        assert_eq!(list(&db)[0].pointer("/kvParam/pressure_advance").unwrap(), "0.05", "the update survives removing duplicates");
    }

    #[test]
    fn stock_generic_entries_are_not_removed() {
        let db = printer_db();
        let names = vec!["Generic PLA".to_string(), "PrimaValue PLA+".to_string()];
        assert_eq!(stock_generics(&db, &names), vec!["Generic PLA"]);
    }

    #[test]
    fn option_lists() {
        let mut o = json!({"Creality": {"PLA": "Hyper PLA\nCR-PLA"}, "Generic": {"PLA": "Generic PLA"}});
        options_add(&mut o, "Anycubic", "PLA", "Anycubic PLA Basic");
        options_add(&mut o, "Anycubic", "PLA", "Anycubic PLA Basic");
        options_add(&mut o, "Anycubic", "PETG", "Anycubic PETG");
        options_add(&mut o, "Generic", "PLA", "My PLA");
        assert_eq!(o["Anycubic"], json!({"PLA": "Anycubic PLA Basic", "PETG": "Anycubic PETG"}));
        assert_eq!(o["Generic"]["PLA"], "Generic PLA\nMy PLA");

        assert!(options_remove(&mut o, "Anycubic PLA Basic"));
        assert_eq!(o["Anycubic"], json!({"PETG": "Anycubic PETG"}));
        assert!(options_remove(&mut o, "Anycubic PETG"));
        assert!(o.get("Anycubic").is_none(), "an empty own brand goes");
        assert!(!options_remove(&mut o, "not there"));
        assert_eq!(o["Creality"]["PLA"], "Hyper PLA\nCR-PLA");
        assert_eq!(o["Generic"]["PLA"], "Generic PLA\nMy PLA");
    }
}

#[cfg(test)]
mod live {
    use super::*;
    /// Read-only: reads the printer's list over SSH and builds an entry. `cargo test -- --ignored`
    #[test]
    #[ignore]
    fn read_printer_list() {
        let host = std::env::var("K2_HOST").expect("set K2_HOST to the printer address for live tests");
        let db = read(&host).unwrap();
        let store = CpStore::load(&crate::cp_store::find_root().unwrap()).unwrap();
        let e = entry_from_preset(&store, "Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle", "Anycubic PLA Basic", "#000000", &db).unwrap();
        let on_printer = list(&db).iter().find(|m| m.pointer("/base/name") == Some(&json!("Anycubic PLA Basic"))).unwrap();
        println!("printer list: {} entries", list(&db).len());
        for k in ["nozzle_temperature", "pressure_advance", "textured_plate_temp", "filament_flow_ratio"] {
            println!("{k}: built {} / on printer {}", e["kvParam"][k], on_printer["kvParam"][k]);
        }
    }

    #[test]
    fn version_goes_up_by_one() {
        let mut db = json!({"result": {"list": [], "version": "1796045501"}});
        bump_version(&mut db);
        assert_eq!(db["result"]["version"], json!("1796045502"));
        let mut db = json!({"result": {"list": [], "version": 7}});
        bump_version(&mut db);
        assert_eq!(db["result"]["version"], json!(8));
        let mut db = json!({"result": {"list": []}});
        bump_version(&mut db);
        assert!(db["result"].get("version").is_none());
    }

    #[test]
    fn prune_keeps_last_copy() {
        let e = |n: &str, u: &str| json!({"base": {"name": n}, "userMaterial": u});
        let mut db = json!({"result": {"count": 6, "list": [e("Stone PLA", "a-1"), e("Generic PLA", ""), e("Stone PLA", "a-2"), e("Old", "b"), e("Stone PLA", "a-3"), e("Old", "b-2")]}});
        let names: Vec<String> = list(&db).iter().map(|m| m["base"]["name"].as_str().unwrap().to_string()).collect();
        assert_eq!(duplicated_names(names), vec!["Old", "Stone PLA"]);
        assert_eq!(prune(&mut db, &["Old".into()], &["Stone PLA".into()]), 4);
        assert_eq!(db["result"]["count"], 2);
        assert_eq!(db["result"]["list"], json!([e("Generic PLA", ""), e("Stone PLA", "a-3")]));
        assert_eq!(prune(&mut db, &[], &["Stone PLA".into()]), 0);
    }

    #[test]
    #[ignore = "needs FM_SIMULATE_RESET=<copy of a simulation folder with the factory list>; changes it"]
    fn simulated_restore_after_reset() {
        use crate::printer_record::{Added, added, missing};
        let dir = std::env::var("FM_SIMULATE_RESET").unwrap();
        unsafe { std::env::set_var("FM_SIMULATE", &dir) };
        let store = CpStore::load(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp")).unwrap();
        // What was on the printer before its firmware update reset the list.
        added("sim", Added { preset: "Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle".into(), name: "Anycubic PLA Basic".into(), id: Some("95001".into()) });
        added("sim", Added { preset: "Elegoo PLA".into(), name: "Elegoo PLA".into(), id: Some("95002".into()) });
        added("sim", Added { preset: "Gone PETG".into(), name: "Gone PETG".into(), id: Some("95003".into()) });
        let snap = crate::printer::fetch("sim").unwrap();
        let gone = missing("sim", &snap);
        assert_eq!(gone.len(), 3, "factory list has none of them");
        let msg = restore("sim", &store, &gone).unwrap();
        println!("{msg}");
        assert!(msg.contains("Gone PETG"), "the one without a preset is named as skipped");
        let db = read("sim").unwrap();
        let id_of = |n: &str| list(&db).iter().find(|m| m.pointer("/base/name") == Some(&json!(n))).and_then(|m| m.pointer("/base/id")).cloned();
        assert_eq!(id_of("Anycubic PLA Basic"), Some(json!("95001")), "old id back, so bound slots work again");
        assert_eq!(id_of("Elegoo PLA"), Some(json!("95002")));
        let opt = read_options("sim").unwrap().unwrap();
        assert_eq!(opt["Anycubic"]["PLA"], "Anycubic PLA Basic");
        assert_eq!(opt["ELEGOO"]["PLA"], "Elegoo PLA");
        // Only the one without a preset is still missing.
        let left = missing("sim", &crate::printer::fetch("sim").unwrap());
        assert_eq!(left.iter().map(|a| a.name.as_str()).collect::<Vec<_>>(), vec!["Gone PETG"]);
    }

    #[test]
    #[ignore = "needs FM_SIMULATE_TEST=<copy of a simulation folder>; changes it"]
    fn simulated_clean_list() {
        let dir = std::env::var("FM_SIMULATE_TEST").unwrap();
        unsafe { std::env::set_var("FM_SIMULATE", &dir) };
        let before = crate::printer::fetch("sim").unwrap().materials.len();
        let msg = clean_list("sim", &["Flex TPU 95A".into()], &["Stone PLA".into(), "Elegoo PLA".into()]).unwrap();
        println!("{before} -> {msg}");
        let after = crate::printer::fetch("sim").unwrap().materials;
        assert_eq!(after.iter().filter(|m| m.name == "Stone PLA").count(), 1);
        assert_eq!(after.iter().filter(|m| m.name == "Elegoo PLA").count(), 1);
        assert_eq!(after.iter().filter(|m| m.name == "Flex TPU 95A").count(), 0);
        assert_eq!(after.iter().filter(|m| m.name == "Silk Rainbow PLA").count(), 4);
        assert!(crate::printer_db::ssh("sim", "true", None).is_err(), "no SSH while simulating");
    }
}
