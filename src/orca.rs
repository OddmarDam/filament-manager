//! OrcaSlicer support.
//!
//! User presets are the same JSON files as Creality Print's (`user/<id>/filament/*.json` + `.info`).
//! System presets are different: OrcaSlicer 2.5 ships them as one binary bundle per vendor,
//! `system/<Vendor>.opc`, instead of a folder of JSON files. This module reads the filament
//! presets out of those bundles (and the printer names) and turns them into the same JSON shape
//! as Creality Print's system presets, so the rest of the app treats both slicers alike.
//!
//! `.opc` layout (little-endian; strings are a u64 length + UTF-8 bytes):
//!   "ZCRO", u32 version, u64 size, u32 checksum, u32 ?, string vendor, string bundle version,
//!   u64 n + n strings              option keys (index = key id)
//!   u64 n + n u16                  option type per key (Orca's ConfigOptionType; 0x4000 = vector)
//!   u64 n + n strings              enum value names (index 0 = "", meaning a raw int follows)
//!   then the presets, each:
//!   string name, string "filament/<name>.json", u32 option count,
//!   options: u16 key id + value (see `value`),
//!   string inherits, string, string, string instantiation, string setting_id, string filament_id,
//!   u64 n + n strings (renamed_from)
//!
//! Only the filament presets are decoded; machine and process presets are listed by name.

use crate::cp_store::{CpStore, Json, Origin, Preset, Slicer};
use anyhow::{Context, Result, anyhow};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

/// OrcaSlicer's config folder: the flatpak (new and old app id), a native install or a snap
/// (`~/.config/OrcaSlicer` on Linux, `%APPDATA%\OrcaSlicer` on Windows).
pub fn find_root() -> Result<PathBuf> {
    let base = directories::BaseDirs::new().ok_or_else(|| anyhow!("no home directory"))?;
    let home = base.home_dir().to_path_buf();
    let mut candidates = vec![
        home.join(".var/app/com.orcaslicer.OrcaSlicer/config/OrcaSlicer"),
        home.join(".var/app/io.github.softfever.OrcaSlicer/config/OrcaSlicer"),
        base.config_dir().join("OrcaSlicer"),
    ];
    candidates.extend(crate::cp_store::snap_config_dirs(&home, "OrcaSlicer"));
    candidates
        .into_iter()
        .find(|p| p.join("system").is_dir() || p.join("user").is_dir())
        .ok_or_else(|| anyhow!("OrcaSlicer config directory not found"))
}

struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.p.checked_add(n).filter(|e| *e <= self.d.len()).ok_or_else(|| anyhow!("truncated at {}", self.p))?;
        let s = &self.d[self.p..end];
        self.p = end;
        Ok(s)
    }
    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into()?))
    }
    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_le_bytes(self.take(4)?.try_into()?))
    }
    fn u64(&mut self) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into()?))
    }
    fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_le_bytes(self.take(8)?.try_into()?))
    }
    fn count(&mut self, max: u64) -> Result<usize> {
        let n = self.u64()?;
        if n > max {
            return Err(anyhow!("implausible count {n} at {}", self.p - 8));
        }
        Ok(n as usize)
    }
    fn string(&mut self) -> Result<String> {
        let n = self.count(1 << 20)?;
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

/// Orca writes floats without a trailing ".0" and "nil" for unset values.
fn float(v: f64) -> String {
    if v.is_nan() {
        "nil".into()
    } else {
        crate::new_filament::fmt(v)
    }
}

pub struct Bundle {
    keys: Vec<String>,
    types: Vec<u16>,
    enums: Vec<String>,
    data: Vec<u8>,
    body: usize,
    /// The bundle's profile version ("2.3.2.90"). Orca skips a user preset without a "version",
    /// so it goes into every decoded preset for new presets to copy from their parent.
    version: String,
}

impl Bundle {
    pub fn read(path: &Path) -> Result<Self> {
        let data = fs::read(path).with_context(|| format!("reading {}", path.display()))?;
        Self::parse(data)
    }

    pub fn parse(data: Vec<u8>) -> Result<Self> {
        if data.get(..4) != Some(b"ZCRO") {
            return Err(anyhow!("not an OrcaSlicer preset bundle"));
        }
        let mut r = Reader { d: &data, p: 4 };
        let _version = r.u32()?;
        let _size = r.u64()?;
        let _sum = r.u32()?;
        let _x = r.u32()?;
        let _vendor = r.string()?;
        let version = r.string()?;
        let n = r.count(100_000)?;
        let keys = (0..n).map(|_| r.string()).collect::<Result<Vec<_>>>()?;
        let n = r.count(100_000)?;
        let types = (0..n).map(|_| r.u16()).collect::<Result<Vec<_>>>()?;
        let n = r.count(100_000)?;
        let enums = (0..n).map(|_| r.string()).collect::<Result<Vec<_>>>()?;
        let body = r.p;
        Ok(Bundle { keys, types, enums, data, body, version })
    }

    fn enum_value(&self, r: &mut Reader) -> Result<String> {
        let i = r.u16()? as usize;
        if i == 0 {
            let v = r.i32()?;
            return Ok(if v == i32::MAX { "nil".into() } else { v.to_string() });
        }
        self.enums.get(i).cloned().ok_or_else(|| anyhow!("bad enum index {i}"))
    }

    fn value(&self, r: &mut Reader, t: u16) -> Result<String> {
        Ok(match t & 0xff {
            1 => float(r.f64()?),
            4 => format!("{}%", float(r.f64()?)),
            2 => match r.i32()? {
                i32::MAX => "nil".into(),
                v => v.to_string(),
            },
            3 => r.string()?,
            5 => {
                let v = float(r.f64()?);
                if r.u8()? != 0 { format!("{v}%") } else { v }
            }
            6 => format!("{}x{}", float(r.f64()?), float(r.f64()?)),
            8 => match r.u8()? {
                0 => "0".into(),
                255 => "nil".into(),
                _ => "1".into(),
            },
            9 => self.enum_value(r)?,
            _ => return Err(anyhow!("unknown option type {t:#x}")),
        })
    }

    fn option(&self, r: &mut Reader) -> Result<(String, Value)> {
        let k = r.u16()? as usize;
        let key = self.keys.get(k).ok_or_else(|| anyhow!("bad key id {k}"))?.clone();
        let t = self.types[k];
        let v = if t == 0x4009 {
            // Enum vectors use a u32 count.
            let n = r.u32()?;
            Value::Array((0..n).map(|_| self.enum_value(r).map(Value::String)).collect::<Result<_>>()?)
        } else if t == 0x9 {
            // A single enum is stored the same way, with a count of 1 (machine and process
            // presets have these; filament presets don't).
            let n = r.u32()?;
            let vals = (0..n).map(|_| self.enum_value(r)).collect::<Result<Vec<_>>>()?;
            Value::String(vals.into_iter().next().unwrap_or_default())
        } else if t & 0x4000 != 0 {
            let n = r.count(100_000)?;
            Value::Array((0..n).map(|_| self.value(r, t).map(Value::String)).collect::<Result<_>>()?)
        } else {
            Value::String(self.value(r, t)?)
        };
        Ok((key, v))
    }

    /// Positions of length-prefixed strings "<kind>/<name>.json" in the body.
    fn paths(&self, kind: &str) -> Vec<(String, usize)> {
        let d = &self.data;
        let needle = format!("{kind}/");
        let mut out = Vec::new();
        let mut i = self.body;
        while let Some(off) = find(&d[i..], needle.as_bytes()) {
            let start = i + off;
            i = start + 1;
            if start < 8 {
                continue;
            }
            let len = u64::from_le_bytes(d[start - 8..start].try_into().unwrap()) as usize;
            let Some(s) = d.get(start..start + len) else { continue };
            let Ok(s) = std::str::from_utf8(s) else { continue };
            if !s.ends_with(".json") || s.len() <= needle.len() + 5 {
                continue;
            }
            let name = s[needle.len()..s.len() - 5].to_string();
            out.push((name, start + len));
            i = start + len;
        }
        out
    }

    /// All filament presets as JSON objects like Creality Print's system files.
    /// Presets that fail to decode are skipped.
    pub fn filaments(&self) -> Vec<Json> {
        self.paths("filament").into_iter().filter_map(|(name, at)| self.record(&name, at).ok()).collect()
    }

    fn record(&self, name: &str, at: usize) -> Result<Json> {
        let mut r = Reader { d: &self.data, p: at };
        let n = r.u32()?;
        if n > 5000 {
            return Err(anyhow!("implausible option count"));
        }
        let mut j = Json::new();
        for _ in 0..n {
            let (k, v) = self.option(&mut r)?;
            j.insert(k, v);
        }
        let inherits = r.string()?;
        let _a = r.string()?;
        let _b = r.string()?;
        let instantiation = r.string()?;
        let setting_id = r.string()?;
        let filament_id = r.string()?;
        j.insert("name".into(), json!(name));
        j.insert("inherits".into(), json!(inherits));
        j.insert("instantiation".into(), json!(instantiation));
        if !setting_id.is_empty() {
            j.insert("setting_id".into(), json!(setting_id));
        }
        if !filament_id.is_empty() {
            j.insert("filament_id".into(), json!(filament_id));
        }
        if !self.version.is_empty() {
            j.insert("version".into(), json!(self.version));
        }
        Ok(j)
    }

    /// Printer preset names ("Creality K2 Pro 0.4 nozzle", ...).
    pub fn machines(&self) -> Vec<String> {
        self.paths("machine").into_iter().map(|(n, _)| n).filter(|n| n.contains(" nozzle") && !n.starts_with("fdm_")).collect()
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

fn read_conf(root: &Path) -> Option<Json> {
    match serde_json::from_str(&fs::read_to_string(root.join("OrcaSlicer.conf")).ok()?).ok()? {
        Value::Object(m) => Some(m),
        _ => None,
    }
}

/// Load OrcaSlicer's presets into a `CpStore`.
pub fn load(root: &Path) -> Result<CpStore> {
    let mut store = CpStore { root: root.to_path_buf(), slicer: Slicer::Orca, ..Default::default() };
    let sys = root.join("system");
    // The filament library first: vendor bundles may inherit from it, and their own presets win.
    let mut bundles: Vec<PathBuf> = fs::read_dir(&sys)
        .with_context(|| format!("reading {}", sys.display()))?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("opc"))
        .collect();
    bundles.sort_by_key(|p| (p.file_stem().and_then(|s| s.to_str()) != Some("OrcaFilamentLibrary"), p.clone()));
    let mut system = BTreeMap::new();
    let mut machines = Vec::new();
    for path in bundles {
        let b = match Bundle::read(&path) {
            Ok(b) => b,
            Err(_) => continue,
        };
        for raw in b.filaments() {
            let name = raw.get("name").and_then(Value::as_str).unwrap_or_default().to_string();
            system.insert(name.clone(), Preset { name, path: path.clone(), origin: Origin::System, raw, info: None });
        }
        machines.extend(b.machines());
    }
    store.system = system;
    machines.sort();
    machines.dedup();
    store.machines = machines;

    let conf = read_conf(root);
    let selected = conf.as_ref().and_then(|c| c.get("presets")).and_then(|p| p.get("machine")).and_then(Value::as_str).map(String::from);
    let user_dir = conf
        .as_ref()
        .and_then(|c| c.get("app"))
        .and_then(|a| a.get("preset_folder"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("default")
        .to_string();
    // A user printer preset ("... - Copy") stands for the system printer it inherits from.
    store.selected_machine = selected.map(|m| {
        let f = root.join("user").join(&user_dir).join("machine").join(format!("{m}.json"));
        fs::read_to_string(f)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.get("inherits").and_then(Value::as_str).map(String::from))
            .filter(|s| !s.is_empty())
            .unwrap_or(m)
    });
    if user_dir != "default" {
        store.user_id = Some(user_dir.clone());
    }
    let fil = root.join("user").join(&user_dir).join("filament");
    crate::cp_store::load_dir(&fil, Origin::User, &mut store.user);
    crate::cp_store::load_dir(&fil.join("base"), Origin::UserBase, &mut store.user);
    Ok(store)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(out: &mut Vec<u8>, v: &str) {
        out.extend((v.len() as u64).to_le_bytes());
        out.extend(v.as_bytes());
    }

    /// A tiny bundle with two filament presets, one inheriting from the other.
    fn sample() -> Vec<u8> {
        let mut d = b"ZCRO".to_vec();
        d.extend(2u32.to_le_bytes());
        d.extend(0u64.to_le_bytes());
        d.extend(0u32.to_le_bytes());
        d.extend(2u32.to_le_bytes());
        s(&mut d, "Test");
        s(&mut d, "1.0");
        let keys = ["filament_flow_ratio", "filament_type", "compatible_printers", "filament_z_hop_types", "enable_pressure_advance"];
        d.extend((keys.len() as u64).to_le_bytes());
        for k in keys {
            s(&mut d, k);
        }
        let types: [u16; 5] = [0x4001, 0x4003, 0x4003, 0x4009, 0x4008];
        d.extend((types.len() as u64).to_le_bytes());
        for t in types {
            d.extend(t.to_le_bytes());
        }
        d.extend(2u64.to_le_bytes());
        s(&mut d, "");
        s(&mut d, "Auto Lift");
        // parent
        s(&mut d, "base_pla");
        s(&mut d, "filament/base_pla.json");
        d.extend(3u32.to_le_bytes());
        d.extend(0u16.to_le_bytes());
        d.extend(1u64.to_le_bytes());
        d.extend(0.98f64.to_le_bytes());
        d.extend(1u16.to_le_bytes());
        d.extend(1u64.to_le_bytes());
        s(&mut d, "PLA");
        d.extend(3u16.to_le_bytes());
        d.extend(1u32.to_le_bytes());
        d.extend(1u16.to_le_bytes()); // "Auto Lift"
        for v in ["", "", "", "false", "", ""] {
            s(&mut d, v);
        }
        d.extend(0u64.to_le_bytes());
        // child
        s(&mut d, "Generic PLA @Test");
        s(&mut d, "filament/Generic PLA @Test.json");
        d.extend(3u32.to_le_bytes());
        d.extend(0u16.to_le_bytes());
        d.extend(1u64.to_le_bytes());
        d.extend(f64::NAN.to_le_bytes());
        d.extend(2u16.to_le_bytes());
        d.extend(1u64.to_le_bytes());
        s(&mut d, "Creality K2 Pro 0.4 nozzle");
        d.extend(4u16.to_le_bytes());
        d.extend(1u64.to_le_bytes());
        d.push(1);
        for v in ["base_pla", "", "", "true", "SID1", "FID1"] {
            s(&mut d, v);
        }
        d.extend(0u64.to_le_bytes());
        s(&mut d, "Creality K2 Pro 0.4 nozzle");
        s(&mut d, "machine/Creality K2 Pro 0.4 nozzle.json");
        d
    }

    #[test]
    fn reads_a_bundle() {
        let b = Bundle::parse(sample()).unwrap();
        let f = b.filaments();
        assert_eq!(f.len(), 2);
        assert_eq!(f[0]["filament_flow_ratio"], json!(["0.98"]));
        assert_eq!(f[0]["filament_z_hop_types"], json!(["Auto Lift"]));
        assert_eq!(f[0]["instantiation"], json!("false"));
        assert_eq!(f[1]["name"], json!("Generic PLA @Test"));
        assert_eq!(f[1]["inherits"], json!("base_pla"));
        assert_eq!(f[1]["filament_flow_ratio"], json!(["nil"]));
        assert_eq!(f[1]["enable_pressure_advance"], json!(["1"]));
        assert_eq!(f[1]["setting_id"], json!("SID1"));
        assert_eq!(f[1]["version"], json!("1.0"));
        assert_eq!(b.machines(), vec!["Creality K2 Pro 0.4 nozzle".to_string()]);
    }

    /// Against the OrcaSlicer install on this machine, if there is one.
    #[test]
    #[ignore]
    fn reads_installed_orca() {
        let store = load(&find_root().unwrap()).unwrap();
        let p = store.system.get("Generic PLA @K2 Pro-all").expect("K2 Pro PLA preset");
        let eff = store.resolve(p);
        assert_eq!(crate::cp_store::first_str(eff.get("filament_type")).as_deref(), Some("PLA"));
        assert!(store.system_for_printer("Creality K2 Pro 0.4 nozzle").count() > 20);
        assert!(store.machines.iter().any(|m| m == "Creality K2 Pro 0.4 nozzle"));
    }
}

#[cfg(test)]
mod decode_check {
    /// Every preset in the installed Creality bundle decodes. `cargo test decode_all -- --ignored`
    #[test]
    #[ignore]
    fn decode_all() {
        let root = super::find_root().unwrap();
        let b = super::Bundle::read(&root.join("system/Creality.opc")).unwrap();
        for kind in ["machine", "process", "filament"] {
            let paths = b.paths(kind);
            let bad: Vec<_> = paths.iter().filter_map(|(n, at)| b.record(n, *at).err().map(|e| format!("{n}: {e}"))).collect();
            println!("{kind}: {} ok, {} bad {:?}", paths.len() - bad.len(), bad.len(), bad.iter().take(3).collect::<Vec<_>>());
            assert!(bad.is_empty());
        }
    }
}
