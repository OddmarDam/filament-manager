//! Creality cloud user presets (`https://api.crealitycloud.com`).
//!
//! Endpoints (from CrealityPrint `src/slic3r/GUI/CommunicateWithCXCloud.cpp`), all POST JSON:
//!   `/api/cxy/v2/slice/profile/user/list`             `{"version":""}` -> `result.list[]`
//!   `/api/cxy/v2/slice/profile/user/deleteProfile`    `{"id": "<setting id>"}`
//!   `/api/cxy/v2/slice/profile/user/preUploadProfile` create (md5 + type, then OSS form upload)
//!   `/api/cxy/v2/slice/profile/user/editProfile`      update
//! Auth is the `__CXY_UID_` / `__CXY_TOKEN_` pair Creality Print keeps in `Creality.conf`.
//! The printer downloads user materials from here, so the cloud is what the printer sees.

use crate::cp_store::CloudLogin;
use anyhow::{Result, anyhow};
use serde::Deserialize;
use serde_json::{Value, json};

const BASE: &str = "https://api.crealitycloud.com";

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)] // mirrors the external format
pub struct CloudItem {
    pub id: String,
    /// "materia" (sic) for filament presets, "sync_data" for bookkeeping blobs.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub last_modify_time: i64,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub printer_int_name: String,
    #[serde(default)]
    pub nozzle_diameter: Vec<String>,
}

impl CloudItem {
    pub fn is_filament(&self) -> bool {
        self.kind == "materia"
    }
}

fn client() -> Result<reqwest::blocking::Client> {
    Ok(reqwest::blocking::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()?)
}

fn post(login: &CloudLogin, path: &str, body: Value) -> Result<Value> {
    let resp = client()?
        .post(format!("{BASE}{path}"))
        .header("__CXY_REQUESTID_", uuid::Uuid::new_v4().to_string())
        .header("__CXY_APP_ID_", "creality_model")
        .header("__CXY_PLATFORM_", "11")
        .header("__CXY_BRAND_", "creality")
        .header("__CXY_APP_CH_", "creality")
        .header("__CXY_OS_LANG_", "0")
        .header("__CXY_DUID_", "xxxmac") // what Creality Print sends on Linux
        .header("__CXY_APP_VER_", "7.3.0")
        .header("__CXY_TIMEZONE_", "0")
        .header("__CXY_OS_VER_", "linux")
        .header("__CXY_UID_", &login.user_id)
        .header("__CXY_TOKEN_", &login.token)
        .json(&body)
        .send()?;
    let status = resp.status();
    let v: Value = resp.json().map_err(|e| anyhow!("cloud {path}: HTTP {status}, {e}"))?;
    match v.get("code").and_then(Value::as_i64) {
        Some(0) => Ok(v),
        Some(4) => Err(anyhow!("cloud login expired: open Creality Print and log in again")),
        c => Err(anyhow!("cloud {path}: code {c:?} {}", v.get("msg").unwrap_or(&Value::Null))),
    }
}

pub fn parse_list(v: &Value) -> Result<Vec<CloudItem>> {
    let list = v.pointer("/result/list").cloned().unwrap_or(Value::Array(vec![]));
    Ok(serde_json::from_value(list)?)
}

pub fn list(login: &CloudLogin) -> Result<Vec<CloudItem>> {
    parse_list(&post(login, "/api/cxy/v2/slice/profile/user/list", json!({"version": ""}))?)
}

/// Delete one user preset from the cloud, so Creality Print doesn't download it again.
pub fn delete(login: &CloudLogin, id: &str) -> Result<()> {
    post(login, "/api/cxy/v2/slice/profile/user/deleteProfile", json!({ "id": id }))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn list_parses() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cloud/list.json");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap();
        let items = parse_list(&v).unwrap();
        assert_eq!(items.len(), 11);
        assert_eq!(items.iter().filter(|i| i.is_filament()).count(), 9);
    }
}
