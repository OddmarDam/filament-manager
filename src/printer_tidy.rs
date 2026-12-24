//! "Tidy printer": old print files and logs on the K2.
//! Print files go through Moonraker (it also drops their thumbnails); .3mf projects and logs
//! over SSH. Always planned first and shown to the user; nothing is deleted while printing.

use crate::printer_db::ssh;
use anyhow::{Result, anyhow};
use serde_json::Value;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const GCODES: &str = "/mnt/UDISK/printer_data/gcodes";
const KLIPPER_LOGS: &str = "/mnt/UDISK/printer_data/logs";
const CREALITY_LOGS: &str = "/mnt/UDISK/creality/userdata/log";
/// Current logs bigger than this get emptied.
const BIG_LOG: u64 = 1_000_000;

#[derive(Debug, Clone, Default)]
pub struct Plan {
    /// Moonraker paths relative to the gcodes root, with size.
    pub files: Vec<(String, u64)>,
    /// Absolute paths of .3mf projects Creality Print uploaded.
    pub projects: Vec<(String, u64)>,
    /// Old rotated / packed logs to delete.
    pub old_logs: Vec<(String, u64)>,
    /// Current logs to empty.
    pub big_logs: Vec<(String, u64)>,
    /// Files kept because they're newer than the cut-off or in use.
    pub kept: usize,
}

pub fn mb(b: u64) -> String {
    format!("{:.0} MB", b as f64 / 1e6)
}

impl Plan {
    pub fn files_bytes(&self) -> u64 {
        self.files.iter().chain(&self.projects).map(|f| f.1).sum()
    }
    pub fn logs_bytes(&self) -> u64 {
        self.old_logs.iter().chain(&self.big_logs).map(|f| f.1).sum()
    }
}

fn moonraker(host: &str, path: &str) -> Result<Value> {
    Ok(reqwest::blocking::Client::builder().timeout(Duration::from_secs(10)).build()?.get(format!("http://{host}:7125{path}")).send()?.json()?)
}

/// `size path` lines from a shell loop over the given glob (literal directory, no variables).
fn sizes(host: &str, glob: &str) -> Result<Vec<(String, u64)>> {
    let out = ssh(host, &format!("for f in {glob}; do [ -f \"$f\" ] && echo \"$(wc -c < \"$f\") $f\"; done; true"), None)?;
    Ok(out
        .lines()
        .filter_map(|l| {
            let (n, p) = l.trim().split_once(' ')?;
            Some((p.to_string(), n.parse().ok()?))
        })
        .collect())
}

/// `days`: delete print files older than this; None = all print files.
pub fn plan(host: &str, days: Option<u32>) -> Result<Plan> {
    let mut p = Plan::default();
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs_f64();
    let cutoff = days.map(|d| now - d as f64 * 86400.0);
    let stats = moonraker(host, "/printer/objects/query?print_stats")?;
    let current = stats.pointer("/result/status/print_stats/filename").and_then(Value::as_str).unwrap_or("").to_string();

    let list = moonraker(host, "/server/files/list?root=gcodes")?;
    for f in list.pointer("/result").and_then(Value::as_array).into_iter().flatten() {
        let path = f["path"].as_str().unwrap_or("").to_string();
        let size = f["size"].as_u64().unwrap_or(0);
        let modified = f["modified"].as_f64().unwrap_or(now);
        let old = cutoff.is_none_or(|c| modified < c);
        if old && !path.is_empty() && path != current {
            p.files.push((path, size));
        } else {
            p.kept += 1;
        }
    }
    let find = match days {
        Some(d) => format!("find {GCODES} -maxdepth 1 -type f -name '*.3mf' -mtime +{d}"),
        None => format!("find {GCODES} -maxdepth 1 -type f -name '*.3mf'"),
    };
    let out = ssh(host, &format!("{find} | while read f; do echo \"$(wc -c < \"$f\") $f\"; done; true"), None)?;
    p.projects = out
        .lines()
        .filter_map(|l| {
            let (n, f) = l.trim().split_once(' ')?;
            Some((f.to_string(), n.parse().ok()?))
        })
        .collect();

    p.old_logs = sizes(host, &format!("{KLIPPER_LOGS}/*.log.* {CREALITY_LOGS}/*.log.*.gz"))?;
    p.big_logs = sizes(host, &format!("{KLIPPER_LOGS}/*.log {CREALITY_LOGS}/*.log"))?
        .into_iter()
        .filter(|f| f.1 > BIG_LOG)
        .collect();
    Ok(p)
}

/// The folders that hold no more files. When the printer can't say, the folder stays.
fn emptied(host: &str, dirs: std::collections::BTreeSet<String>) -> Vec<String> {
    if dirs.is_empty() {
        return vec![];
    }
    let Ok(list) = moonraker(host, "/server/files/list?root=gcodes") else { return vec![] };
    let Some(left) = list.get("result").and_then(Value::as_array) else { return vec![] };
    let left: Vec<&str> = left.iter().filter_map(|f| f["path"].as_str()).collect();
    dirs.into_iter()
        .filter(|d| !holds_any(d, &left))
        .filter(|d| {
            // The list above has print files only; the folder may hold others. In the folders the
            // printer unpacks a sliced project into (".Name_gcode.3mf") those are its own leftovers.
            let unpacked = d.starts_with('.') && d.ends_with(".3mf");
            unpacked || moonraker(host, &format!("/server/files/directory?path=gcodes/{}", urlencode(d)))
                .is_ok_and(|v| nothing_in(&v))
        })
        .collect()
}

/// Whether a Moonraker folder listing shows no files and no subfolders (`.thumbs` doesn't count:
/// Moonraker makes it for print previews). A listing without these fields counts as not empty.
fn nothing_in(listing: &Value) -> bool {
    let get = |k: &str| listing.pointer(k).and_then(Value::as_array);
    let (Some(files), Some(dirs)) = (get("/result/files"), get("/result/dirs")) else { return false };
    files.is_empty() && dirs.iter().all(|d| d["dirname"].as_str() == Some(".thumbs"))
}

/// Whether one of `paths` lies in folder `dir` or below it.
fn holds_any(dir: &str, paths: &[&str]) -> bool {
    paths.iter().any(|p| p.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/')))
}

#[cfg(test)]
mod folder_tests {
    #[test]
    fn folder_with_a_subfolder_is_not_empty() {
        use serde_json::json;
        let l = |files, dirs| json!({"result": {"files": files, "dirs": dirs}});
        assert!(super::nothing_in(&l(json!([]), json!([]))));
        assert!(super::nothing_in(&l(json!([]), json!([{"dirname": ".thumbs"}]))));
        assert!(!super::nothing_in(&l(json!([]), json!([{"dirname": "stl"}]))));
        assert!(!super::nothing_in(&l(json!([{"filename": "hull.stl"}]), json!([]))));
        assert!(!super::nothing_in(&json!({"error": {"code": 404}})));
    }

    #[test]
    fn folder_with_kept_files_stays() {
        let left = ["parts/new.gcode", "boat/sub/a.gcode", "partsbox.gcode"];
        assert!(super::holds_any("parts", &left));
        assert!(super::holds_any("boat", &left));
        assert!(!super::holds_any("part", &left));
        assert!(!super::holds_any("old", &left));
    }
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn apply(host: &str, plan: &Plan, files: bool, logs: bool) -> Result<String> {
    let state = crate::printer::print_state(host)?;
    if state == "printing" || state == "paused" {
        return Err(anyhow!("printer is {state}; not tidying during a print"));
    }
    let client = reqwest::blocking::Client::builder().timeout(Duration::from_secs(20)).build()?;
    let mut msg = vec![];
    if files {
        let mut ok = 0;
        let mut dirs = std::collections::BTreeSet::new();
        for (path, _) in &plan.files {
            if let Some((d, _)) = path.split_once('/') {
                dirs.insert(d.to_string());
            }
            let url = format!("http://{host}:7125/server/files/gcodes/{}", urlencode(path));
            if client.delete(url).send().is_ok_and(|r| r.status().is_success()) {
                ok += 1;
            }
        }
        // A folder goes only when nothing is left in it: it can hold newer files that are kept.
        for d in emptied(host, dirs) {
            let url = format!("http://{host}:7125/server/files/directory?path=gcodes/{}&force=true", urlencode(&d));
            let _ = client.delete(url).send();
        }
        // .3mf projects: only paths we listed ourselves, quoted.
        let mut gone = 0;
        for (path, _) in &plan.projects {
            if path.starts_with(&format!("{GCODES}/")) && path.ends_with(".3mf") && !path.contains("/../") {
                ssh(host, &format!("rm -f -- {}", quote(path)), None)?;
                gone += 1;
            }
        }
        msg.push(format!("deleted {ok} of {} print files and {gone} projects", plan.files.len()));
    }
    if logs {
        for (path, _) in &plan.old_logs {
            if path.starts_with(KLIPPER_LOGS) || path.starts_with(CREALITY_LOGS) {
                ssh(host, &format!("rm -f -- {}", quote(path)), None)?;
            }
        }
        for (path, _) in &plan.big_logs {
            if path.starts_with(KLIPPER_LOGS) || path.starts_with(CREALITY_LOGS) {
                ssh(host, &format!(": > {}", quote(path)), None)?;
            }
        }
        msg.push(format!("removed {} old logs and emptied {}", plan.old_logs.len(), plan.big_logs.len()));
    }
    let free = ssh(host, "df -h /mnt/UDISK | tail -1", None).unwrap_or_default();
    let used = free.split_whitespace().nth(4).unwrap_or("?").to_string();
    Ok(format!("Printer tidied: {}. Storage now {used} used.", msg.join("; ")))
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn encodes_paths_and_quotes() {
        assert_eq!(urlencode(".Kitchen Dashboard_gcode.3mf/plate 1.gcode"), ".Kitchen%20Dashboard_gcode.3mf/plate%201.gcode");
        assert_eq!(urlencode("组合体.gcode"), "%E7%BB%84%E5%90%88%E4%BD%93.gcode");
        assert_eq!(quote("it's.3mf"), "'it'\\''s.3mf'");
    }
}

#[cfg(test)]
mod live {
    /// Read-only: shows what Tidy would delete. `cargo test plan_only -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn plan_only() {
        let host = std::env::var("K2_HOST").expect("set K2_HOST to the printer address for live tests");
        let p = super::plan(&host, Some(30)).unwrap();
        println!("older than 30 d: {} files, {} projects ({}); kept {}", p.files.len(), p.projects.len(), super::mb(p.files_bytes()), p.kept);
        println!("logs: {} old, {} big ({})", p.old_logs.len(), p.big_logs.len(), super::mb(p.logs_bytes()));
        for (f, s) in p.big_logs.iter().chain(&p.old_logs) {
            println!("  {} {f}", super::mb(*s));
        }
    }
}
