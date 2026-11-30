//! The printer's own material list, edited over root SSH (ethernet only on the K2).
//!
//! `/mnt/UDISK/creality/userdata/box/material_database.json` is a stored cloud reply
//! (`result.list[]`). Creality's services (`/etc/init.d/app`) read it at startup, so a change
//! needs `/etc/init.d/app restart`; Klipper and Moonraker keep running.
//! Entries without a `userMaterial` path work when Creality Print is logged out.
//! Uses one shared SSH connection: network intrusion prevention (e.g. UniFi IPS) can flag many
//! short SSH sessions as a scan and block port 22 for a while.

use crate::cp_store::{CpStore, first_str};
use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

pub const DB: &str = "/mnt/UDISK/creality/userdata/box/material_database.json";
/// Printer settings copied from Creality's own Generic entry, not from the preset.
const SKIP: &[&str] = &["compatible_printers", "compatible_printers_condition", "compatible_prints", "compatible_prints_condition", "inherits"];

pub(crate) fn ssh(host: &str, cmd: &str, stdin: Option<&[u8]>) -> Result<String> {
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
            " (the printer has no key from this computer yet: open Printer access… to install one with the root password)"
        } else if err.contains("IDENTIFICATION HAS CHANGED") || err.contains("Host key verification failed") {
            " (the printer's host key changed, e.g. after a firmware update: open Printer access… to forget the old one)"
        } else {
            ""
        };
        return Err(anyhow!("ssh {host}: {}{hint}", err.trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).to_string())
}

pub fn read(host: &str) -> Result<Value> {
    let text = ssh(host, &format!("cat {DB}"), None)?;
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

/// A printer entry for a Creality Print preset, modelled on the "Generic <type>" entry.
pub fn entry_from_preset(store: &CpStore, preset_name: &str, display_name: &str, color: &str, db: &Value) -> Result<Value> {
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
    base.insert("name".into(), json!(display_name));
    base.insert("brand".into(), json!("Generic"));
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

/// Replace an entry with the same name, or append. Returns true if one was replaced.
pub fn upsert(db: &mut Value, entry: Value) -> bool {
    let name = entry.pointer("/base/name").cloned();
    let l = db.pointer_mut("/result/list").and_then(Value::as_array_mut).unwrap();
    let replaced = match l.iter().position(|m| m.pointer("/base/name") == name.as_ref()) {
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

/// Back up locally, upload, swap in, restart Creality's services. Refuses during a print.
pub fn write(host: &str, db: &Value) -> Result<std::path::PathBuf> {
    let state = crate::printer::print_state(host)?;
    if state == "printing" || state == "paused" {
        return Err(anyhow!("printer is {state}; not restarting its services now"));
    }
    let current = ssh(host, &format!("cat {DB}"), None)?;
    let bdir = crate::backup::new_dir("printer-db")?;
    crate::backup::write_text(&bdir, "material_database.json", &current)?;

    let text = serde_json::to_string_pretty(db)?;
    let sum = format!("{:x}", md5::compute(text.as_bytes()));
    let got = ssh(host, &format!("cat > {DB}.new && md5sum {DB}.new"), Some(text.as_bytes()))?;
    if !got.starts_with(&sum) {
        ssh(host, &format!("rm -f {DB}.new"), None).ok();
        return Err(anyhow!("upload check failed; nothing changed"));
    }
    ssh(host, &format!("mv {DB}.new {DB} && sync && /etc/init.d/app restart"), None)?;
    Ok(bdir)
}

/// Add or update one filament on the printer and wait until it shows up.
pub fn add_filament(host: &str, store: &CpStore, preset_name: &str, display_name: &str, color: &str) -> Result<String> {
    let mut db = read(host)?;
    // Keep the name the printer already uses for this preset (older entries carry the full name).
    let has = |n: &str| list(&db).iter().any(|m| m.pointer("/base/name").and_then(Value::as_str) == Some(n));
    let display_name = if !has(display_name) && has(preset_name) { preset_name } else { display_name };
    let entry = entry_from_preset(store, preset_name, display_name, color, &db)?;
    let replaced = upsert(&mut db, entry);
    let bdir = write(host, &db)?;
    // Services take ~20-60 s to come back.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        std::thread::sleep(std::time::Duration::from_secs(5));
        if let Ok(snap) = crate::printer::fetch(host) {
            if snap.materials.iter().any(|m| m.name == display_name) {
                return Ok(format!(
                    "{} \"{display_name}\" on the printer ({} materials). Old list backed up in {}",
                    if replaced { "Updated" } else { "Added" },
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

/// Remove every entry with this name from the printer's list and wait until it's gone.
pub fn remove_filament(host: &str, name: &str) -> Result<String> {
    let mut db = read(host)?;
    let l = db.pointer_mut("/result/list").and_then(Value::as_array_mut).unwrap();
    let before = l.len();
    l.retain(|m| m.pointer("/base/name").and_then(Value::as_str) != Some(name));
    let removed = before - l.len();
    if removed == 0 {
        return Ok(format!("\"{name}\" was not on the printer's list"));
    }
    let n = l.len();
    db["result"]["count"] = json!(n);
    let bdir = write(host, &db)?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        std::thread::sleep(std::time::Duration::from_secs(5));
        if let Ok(snap) = crate::printer::fetch(host) {
            if !snap.materials.iter().any(|m| m.name == name) {
                return Ok(format!("Removed \"{name}\" from the printer ({} materials). Old list backed up in {}", snap.materials.len(), bdir.display()));
            }
        }
        if std::time::Instant::now() > deadline {
            return Err(anyhow!("wrote the list, but \"{name}\" still shows after 2 minutes; backup in {}", bdir.display()));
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
    fn builds_and_upserts_anycubic() {
        let store = CpStore::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp")).unwrap();
        let mut db = printer_db();
        let e = entry_from_preset(&store, "Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle", "Anycubic PLA Basic", "#000000", &db).unwrap();
        assert_eq!(e.pointer("/base/name").unwrap(), "Anycubic PLA Basic");
        assert_eq!(e.pointer("/base/id").unwrap(), "00001");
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
}
