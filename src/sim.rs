//! Simulated printer, for trying printer-list and slot changes without a printer.
//!
//! Start the app with `FM_SIMULATE=<folder>`. The folder holds the printer's files:
//! `material_database.json` and `material_option.json` (as on the printer, under
//! `/mnt/UDISK/creality/userdata/box/`) and `boxsInfo.json` (the websocket reply). Reads and
//! writes of the printer list and the CFS slots then go to these files; the printer is idle and
//! SSH (Tidy, Printer access) is refused. Nothing is sent to a real printer.

use anyhow::{Context, Result, anyhow};
use serde_json::Value;
use std::path::PathBuf;

/// The simulation folder, if `FM_SIMULATE` is set.
pub fn dir() -> Option<PathBuf> {
    std::env::var_os("FM_SIMULATE").filter(|v| !v.is_empty()).map(PathBuf::from)
}

fn path(name: &str) -> Result<PathBuf> {
    Ok(dir().ok_or_else(|| anyhow!("not simulating"))?.join(name))
}

pub fn read_text(name: &str) -> Result<Option<String>> {
    let p = path(name)?;
    if !p.exists() {
        return Ok(None);
    }
    Ok(Some(std::fs::read_to_string(&p).with_context(|| format!("simulation: read {}", p.display()))?))
}

pub fn read_json(name: &str) -> Result<Value> {
    let t = read_text(name)?.ok_or_else(|| anyhow!("simulation folder has no {name}"))?;
    serde_json::from_str(&t).with_context(|| format!("simulation: {name} is not valid JSON"))
}

pub fn write_text(name: &str, text: &str) -> Result<()> {
    let p = path(name)?;
    std::fs::write(&p, text).with_context(|| format!("simulation: write {}", p.display()))
}
