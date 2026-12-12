//! K2 Pro / CFS over Creality's websocket (`ws://<host>:9999`).
//!
//! Reads:  `{"method":"get","params":{"reqMaterials":1}}` -> `retMaterials` (material DB)
//!         `{"method":"get","params":{"boxsInfo":1}}`     -> CFS boxes and slots
//!         `{"method":"get","params":{"boxConfig":1}}`    -> auto-refill etc.
//! Slot write (used by Creality Print's device page):
//!         `{"method":"set","params":{"modifyMaterial":{boxId,id,rfid,type,vendor,name,color,minTemp,maxTemp,pressure}}}`
//! The printer pushes a status object every second or so; we skip anything we did not ask for.

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::net::TcpStream;
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket, stream::MaybeTlsStream};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrinterMaterial {
    /// Creality material id, e.g. "00001" (Generic PLA) or "01001" (Hyper PLA).
    pub base_id: String,
    pub brand: String,
    pub name: String,
    pub material_type: String,
    /// `/mnt/UDISK/creality/userdata/box/usrMaterial/<uid>/<cloud setting id>[-n]` for user materials.
    pub user_material: Option<String>,
    pub min_temp: f64,
    pub max_temp: f64,
    pub pressure_advance: Option<String>,
    pub nozzle_temp: Option<String>,
}

impl PrinterMaterial {
    /// Cloud setting id this entry was downloaded from (the `-1` suffix stripped).
    pub fn cloud_id(&self) -> Option<String> {
        let p = self.user_material.as_ref()?;
        let last = p.rsplit('/').next()?;
        Some(last.split('-').next().unwrap_or(last).to_string())
    }
    pub fn is_user(&self) -> bool {
        self.user_material.is_some()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Slot {
    pub box_id: i64,
    pub slot: i64,
    pub name: String,
    pub vendor: String,
    pub material_type: String,
    /// Creality base id the slot is bound to ("00001"), or "" when empty.
    pub rfid: String,
    /// "#rrggbb" (the printer's stray leading 0 removed).
    pub color: String,
    pub min_temp: f64,
    pub max_temp: f64,
    pub percent: i64,
    pub loaded: bool,
    /// The external spool holder, not a CFS slot.
    #[serde(default)]
    pub external: bool,
    /// The slot the printer feeds from (or fed from last). During a print, this one is in use.
    #[serde(default)]
    pub selected: bool,
    #[serde(default)]
    pub pressure: f64,
}

impl Slot {
    pub fn label(&self) -> String {
        if self.external {
            return "Ext".into();
        }
        format!("{}{}", self.box_id, (b'A' + self.slot as u8) as char)
    }
}

#[derive(Debug, Clone, Default)]
pub struct PrinterSnapshot {
    pub materials: Vec<PrinterMaterial>,
    pub slots: Vec<Slot>,
    /// The external spool holder, when the printer reports one with a filament set.
    pub external: Option<Slot>,
    /// Whether the printer reports a CFS at all (None: no reply).
    pub cfs_connected: Option<bool>,
    pub humidity: Option<f64>,
    pub auto_refill: Option<bool>,
    /// Klipper `print_stats.state` via Moonraker: standby, printing, paused, complete, error, cancelled.
    pub print_state: Option<String>,
    /// What the printer is doing, refreshed with `print_state`.
    pub status: Option<PrintStatus>,
}

/// What the printer is doing: Moonraker for the state, file and temperatures, the printer's own
/// status push for time left, progress and layer (the same numbers its touchscreen shows).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PrintStatus {
    pub state: String,
    /// File name without folder.
    pub file: Option<String>,
    /// 0–100.
    pub progress: Option<f64>,
    pub left_s: Option<i64>,
    pub elapsed_s: Option<i64>,
    pub layer: Option<(i64, i64)>,
    /// (current, target) °C
    pub nozzle: Option<(f64, f64)>,
    pub bed: Option<(f64, f64)>,
    pub speed_pct: Option<i64>,
}

impl PrintStatus {
    /// "standby" → "Idle" etc.
    pub fn state_label(&self) -> &str {
        match self.state.as_str() {
            "printing" => "Printing",
            "paused" => "Paused",
            "standby" => "Idle",
            "complete" => "Print finished",
            "cancelled" => "Print cancelled",
            "error" => "Error",
            s => s,
        }
    }
}

/// "5 h 38 min", "12 min".
pub fn duration_label(secs: i64) -> String {
    let m = (secs.max(0) + 30) / 60;
    if m >= 60 { format!("{} h {:02} min", m / 60, m % 60) } else { format!("{m} min") }
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))
}

/// Moonraker's `print_stats`, `extruder` and `heater_bed`.
fn parse_moonraker(st: &Value) -> Option<PrintStatus> {
    let ps = st.get("print_stats")?;
    let pair = |k: &str| Some((num(st.pointer(&format!("/{k}/temperature"))?)?, num(st.pointer(&format!("/{k}/target"))?)?));
    let file = ps.get("filename").and_then(Value::as_str).filter(|f| !f.is_empty()).map(|f| f.rsplit('/').next().unwrap_or(f).to_string());
    Some(PrintStatus {
        state: ps.get("state")?.as_str()?.to_string(),
        file,
        progress: st.pointer("/virtual_sdcard/progress").and_then(num).map(|p| p * 100.0),
        elapsed_s: ps.get("print_duration").and_then(num).map(|d| d as i64),
        nozzle: pair("extruder"),
        bed: pair("heater_bed"),
        ..Default::default()
    })
}

/// Fill in what the printer's own status push has (fields are merged across messages).
fn merge_push(s: &mut PrintStatus, push: &Value) {
    let int = |k: &str| push.get(k).and_then(num).map(|x| x as i64);
    if let Some(l) = int("printLeftTime") {
        s.left_s = Some(l);
    }
    if let Some(p) = int("printProgress") {
        s.progress = Some(p as f64);
    }
    if let Some(e) = int("printJobTime") {
        s.elapsed_s = Some(e);
    }
    if let (Some(l), Some(t)) = (int("layer"), int("TotalLayer")) {
        if t > 0 {
            s.layer = Some((l, t));
        }
    }
    if let Some(f) = int("curFeedratePct") {
        s.speed_pct = Some(f);
    }
}

/// The print status. The printer's push is only read during a print; if it fails, Moonraker's
/// numbers are kept.
pub fn print_status(host: &str) -> Result<PrintStatus> {
    if crate::sim::dir().is_some() {
        return Ok(PrintStatus { state: "standby".into(), nozzle: Some((24.0, 0.0)), bed: Some((23.0, 0.0)), ..Default::default() });
    }
    let v: Value = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?
        .get(format!("http://{host}:7125/printer/objects/query?print_stats&virtual_sdcard&extruder&heater_bed"))
        .send()?
        .json()?;
    let mut s = v.pointer("/result/status").and_then(parse_moonraker).ok_or_else(|| anyhow!("no print_stats in Moonraker reply"))?;
    if is_busy(Some(&s.state)) {
        if let Ok(mut ws) = connect(host) {
            let mut push = serde_json::Map::new();
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline && !push.contains_key("printLeftTime") {
                match ws.read() {
                    Ok(Message::Text(t)) => {
                        if let Ok(Value::Object(o)) = serde_json::from_str::<Value>(&t) {
                            push.extend(o);
                        }
                    }
                    Ok(_) => {}
                    Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                    Err(_) => break,
                }
            }
            let _ = ws.close(None);
            merge_push(&mut s, &Value::Object(push));
        }
    }
    Ok(s)
}

fn s(v: &Value, k: &str) -> String {
    match v.get(k) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(o) => o.to_string(),
    }
}
fn f(v: &Value, k: &str) -> f64 {
    v.get(k).and_then(|x| x.as_f64().or_else(|| x.as_str().and_then(|s| s.parse().ok()))).unwrap_or(0.0)
}

pub fn normalize_color(c: &str) -> String {
    // "#0ffffff" / "0ffffff" -> "#ffffff"
    let h = c.trim_start_matches('#');
    let h = if h.len() == 7 { &h[1..] } else { h };
    if h.len() == 6 { format!("#{}", h.to_ascii_lowercase()) } else { String::new() }
}

pub fn parse_materials(ret: &Value) -> Vec<PrinterMaterial> {
    let Some(arr) = ret.get("retMaterials").and_then(Value::as_array) else { return vec![] };
    arr.iter()
        .map(|m| {
            let b = m.get("base").cloned().unwrap_or(Value::Null);
            let kv = m.get("kvParam").cloned().unwrap_or(Value::Null);
            PrinterMaterial {
                base_id: s(&b, "id"),
                brand: s(&b, "brand"),
                name: s(&b, "name"),
                material_type: s(&b, "meterialType"),
                user_material: m.get("userMaterial").and_then(Value::as_str).map(String::from),
                min_temp: f(&b, "minTemp"),
                max_temp: f(&b, "maxTemp"),
                pressure_advance: kv.get("pressure_advance").and_then(Value::as_str).map(String::from),
                nozzle_temp: kv.get("nozzle_temperature").and_then(Value::as_str).map(String::from),
            }
        })
        .collect()
}

pub fn parse_boxes(info: &Value) -> (Vec<Slot>, Option<f64>) {
    let mut slots = vec![];
    let mut humidity = None;
    let Some(boxes) = info.pointer("/boxsInfo/materialBoxs").and_then(Value::as_array) else {
        return (slots, None);
    };
    for b in boxes {
        // type 0 = CFS, type 1 = the external spool holder.
        if b.get("type").and_then(Value::as_i64) != Some(0) {
            continue;
        }
        let box_id = b.get("id").and_then(Value::as_i64).unwrap_or(0);
        if humidity.is_none() {
            humidity = b.get("humidity").and_then(Value::as_f64);
        }
        for m in b.get("materials").and_then(Value::as_array).into_iter().flatten() {
            slots.push(slot_from(box_id, m, false));
        }
    }
    (slots, humidity)
}

fn slot_from(box_id: i64, m: &Value, external: bool) -> Slot {
    Slot {
        box_id,
        slot: m.get("id").and_then(Value::as_i64).unwrap_or(0),
        name: s(m, "name"),
        vendor: s(m, "vendor"),
        material_type: s(m, "type"),
        rfid: s(m, "rfid"),
        color: normalize_color(&s(m, "color")),
        min_temp: f(m, "minTemp"),
        max_temp: f(m, "maxTemp"),
        percent: m.get("percent").and_then(Value::as_i64).unwrap_or(0),
        loaded: m.get("state").and_then(Value::as_i64) == Some(1),
        external,
        selected: m.get("selected").and_then(Value::as_i64) == Some(1),
        pressure: f(m, "pressure"),
    }
}

/// The external spool holder (box type 1) when a filament is set on it. Its `state` is 1 even
/// when nothing is set, so a name is what counts.
pub fn parse_external(info: &Value) -> Option<Slot> {
    let boxes = info.pointer("/boxsInfo/materialBoxs")?.as_array()?;
    let b = boxes.iter().find(|b| b.get("type").and_then(Value::as_i64) == Some(1))?;
    let m = b.get("materials")?.as_array()?.first()?;
    let slot = slot_from(b.get("id").and_then(Value::as_i64).unwrap_or(0), m, true);
    (!slot.name.is_empty()).then_some(slot)
}

/// Whether the reply lists a CFS (box type 0). Unplugged, only the spool holder is listed.
pub fn cfs_connected(info: &Value) -> bool {
    info.pointer("/boxsInfo/materialBoxs")
        .and_then(Value::as_array)
        .is_some_and(|b| b.iter().any(|b| b.get("type").and_then(Value::as_i64) == Some(0)))
}

type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

fn connect(host: &str) -> Result<Ws> {
    let url = format!("ws://{host}:9999");
    let (ws, _) = tungstenite::connect(&url).map_err(|e| anyhow!("connect {url}: {e}"))?;
    if let MaybeTlsStream::Plain(s) = ws.get_ref() {
        s.set_read_timeout(Some(Duration::from_millis(500)))?;
    }
    Ok(ws)
}

/// Send `get` requests and collect replies that carry the wanted top-level keys.
fn request(ws: &mut Ws, gets: &[(&str, &str)], timeout: Duration) -> Result<Vec<(String, Value)>> {
    for (param, _) in gets {
        ws.send(Message::text(json!({"method":"get","params":{ *param: 1 }}).to_string()))?;
    }
    let mut got: Vec<(String, Value)> = vec![];
    let deadline = Instant::now() + timeout;
    while got.len() < gets.len() && Instant::now() < deadline {
        match ws.read() {
            Ok(Message::Text(t)) => {
                let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
                for (_, reply) in gets {
                    if v.get(*reply).is_some() && !got.iter().any(|(k, _)| k == reply) {
                        got.push((reply.to_string(), v.clone()));
                    }
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e))
                if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(got)
}

pub fn fetch(host: &str) -> Result<PrinterSnapshot> {
    if crate::sim::dir().is_some() {
        let db = crate::sim::read_json("material_database.json")?;
        let info = crate::sim::read_json("boxsInfo.json")?;
        let (slots, humidity) = parse_boxes(&info);
        let st = print_status(host)?;
        return Ok(PrinterSnapshot {
            materials: parse_materials(&json!({"retMaterials": db.pointer("/result/list").cloned().unwrap_or(json!([]))})),
            slots,
            external: parse_external(&info),
            cfs_connected: Some(cfs_connected(&info)),
            humidity,
            auto_refill: Some(true),
            print_state: Some(st.state.clone()),
            status: Some(st),
        });
    }
    let mut ws = connect(host)?;
    let got = request(
        &mut ws,
        &[("reqMaterials", "retMaterials"), ("boxsInfo", "boxsInfo"), ("boxConfig", "boxConfig")],
        Duration::from_secs(10),
    )?;
    let _ = ws.close(None);
    let mut snap = PrinterSnapshot::default();
    for (k, v) in got {
        match k.as_str() {
            "retMaterials" => snap.materials = parse_materials(&v),
            "boxsInfo" => {
                (snap.slots, snap.humidity) = parse_boxes(&v);
                snap.external = parse_external(&v);
                snap.cfs_connected = Some(cfs_connected(&v));
            }
            "boxConfig" => snap.auto_refill = v.pointer("/boxConfig/autoRefill").and_then(Value::as_i64).map(|x| x == 1),
            _ => {}
        }
    }
    if snap.materials.is_empty() {
        return Err(anyhow!("printer did not return its material list"));
    }
    if let Ok(st) = print_status(host) {
        snap.print_state = Some(st.state.clone());
        snap.status = Some(st);
    }
    Ok(snap)
}

/// Printing or paused: the printer list, slots and files are left alone until the print ends.
pub fn is_busy(state: Option<&str>) -> bool {
    state.is_some_and(|s| BUSY.contains(&s))
}

/// `print_stats.state` from Moonraker (port 7125).
pub fn print_state(host: &str) -> Result<String> {
    if crate::sim::dir().is_some() {
        return Ok(print_status(host)?.state);
    }
    let v: Value = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()?
        .get(format!("http://{host}:7125/printer/objects/query?print_stats"))
        .send()?
        .json()?;
    v.pointer("/result/status/print_stats/state")
        .and_then(Value::as_str)
        .map(String::from)
        .ok_or_else(|| anyhow!("no print_stats in Moonraker reply"))
}

/// What to put in one CFS slot. Mirrors Creality Print's `DeviceInterface.SetMaterials`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlotWrite {
    pub box_id: i64,
    /// 0..=3 for A..D
    pub slot: i64,
    /// Creality base material id the slot is bound to, e.g. "00001" (Generic PLA).
    pub rfid: String,
    pub material_type: String,
    pub vendor: String,
    pub name: String,
    /// "#rrggbb"
    pub color: String,
    pub min_temp: f64,
    pub max_temp: f64,
    pub pressure: f64,
}

impl SlotWrite {
    pub fn label(&self) -> String {
        format!("{}{}", self.box_id, (b'A' + self.slot as u8) as char)
    }

    /// The websocket message. The printer wants `#0rrggbb` (an extra 0 after `#`), and Creality Print
    /// adds 1e-8 to the temperatures so they always serialise as floats; both copied as-is.
    pub fn message(&self) -> Value {
        let hex = self.color.trim_start_matches('#').to_ascii_lowercase();
        json!({"method":"set","params":{"modifyMaterial":{
            "boxId": self.box_id,
            "id": self.slot,
            "rfid": self.rfid,
            "type": self.material_type,
            "vendor": self.vendor,
            "name": self.name,
            "color": format!("#0{hex}"),
            "minTemp": self.min_temp + 1e-8,
            "maxTemp": self.max_temp + 1e-8,
            "pressure": self.pressure,
        }}})
    }

    pub fn validate(&self) -> Result<()> {
        let hex = self.color.trim_start_matches('#');
        if hex.len() != 6 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err(anyhow!("colour must be #rrggbb"));
        }
        if !(0..=3).contains(&self.slot) {
            return Err(anyhow!("slot must be A–D"));
        }
        if self.name.trim().is_empty() || self.material_type.trim().is_empty() {
            return Err(anyhow!("name and type are required"));
        }
        if !(150.0..=350.0).contains(&self.min_temp) || !(150.0..=350.0).contains(&self.max_temp) || self.min_temp > self.max_temp {
            return Err(anyhow!("temperature range looks wrong"));
        }
        if !(0.0..=1.0).contains(&self.pressure) {
            return Err(anyhow!("pressure advance must be 0–1"));
        }
        Ok(())
    }
}

const BUSY: &[&str] = &["printing", "paused"];

/// Write one slot, then read the slots back and check the printer took it.
/// Returns (slot before, slot after).
pub fn write_slot(host: &str, w: &SlotWrite) -> Result<(Option<Slot>, Slot)> {
    w.validate()?;
    let state = print_state(host)?;
    let busy = BUSY.contains(&state.as_str()).then_some(state.as_str());
    if crate::sim::dir().is_some() {
        return sim_write_slot(w, busy);
    }
    let mut ws = connect(host)?;
    let before = request(&mut ws, &[("boxsInfo", "boxsInfo")], Duration::from_secs(5))?
        .into_iter()
        .next()
        .map(|(_, v)| parse_boxes(&v).0)
        .unwrap_or_default();
    let before_slot = before.iter().find(|s| s.box_id == w.box_id && s.slot == w.slot).cloned();
    check_writable(before_slot.as_ref(), w, busy)?;
    ws.send(Message::text(w.message().to_string()))?;
    std::thread::sleep(Duration::from_millis(800));
    let after = request(&mut ws, &[("boxsInfo", "boxsInfo")], Duration::from_secs(5))?
        .into_iter()
        .next()
        .map(|(_, v)| parse_boxes(&v).0)
        .unwrap_or_default();
    let _ = ws.close(None);
    let slot = after
        .into_iter()
        .find(|s| s.box_id == w.box_id && s.slot == w.slot)
        .ok_or_else(|| anyhow!("slot {} missing after write", w.label()))?;
    if slot.name != w.name || slot.color != normalize_color(&w.color) {
        return Err(anyhow!("printer did not take the change: slot {} is \"{}\" {}", w.label(), slot.name, slot.color));
    }
    Ok((before_slot, slot))
}

/// Whether the slot may be written. `busy` is the print state while printing or paused: then only
/// the slot the print feeds from is refused. The printer itself takes changes to the other slots
/// during a print (its touchscreen does not offer it), which is how a spare is added mid-print.
fn check_writable(before: Option<&Slot>, w: &SlotWrite, busy: Option<&str>) -> Result<()> {
    match before {
        None => Err(anyhow!("slot {} not found", w.label())),
        Some(s) if !s.loaded => Err(anyhow!("slot {} has no filament loaded; the CFS only accepts settings for a loaded slot", w.label())),
        Some(s) if s.selected && busy.is_some() => Err(anyhow!("printer is {}; slot {} is feeding the print, so it can't be changed until the print ends", busy.unwrap_or_default(), w.label())),
        _ => Ok(()),
    }
}

/// Whether `s` would be a refill partner for `active`: the printer groups slots by material id and
/// exact colour.
pub fn same_refill_group(s_rfid: &str, s_color: &str, active: &Slot) -> bool {
    !active.rfid.is_empty() && s_rfid == active.rfid && normalize_color(s_color).eq_ignore_ascii_case(&active.color)
}

/// Simulated slot write: changes the slot in the simulation's `boxsInfo.json` the way the printer
/// stores it (colour as `#0rrggbb`).
fn sim_write_slot(w: &SlotWrite, busy: Option<&str>) -> Result<(Option<Slot>, Slot)> {
    let mut info = crate::sim::read_json("boxsInfo.json")?;
    let before = parse_boxes(&info).0.into_iter().find(|s| s.box_id == w.box_id && s.slot == w.slot);
    check_writable(before.as_ref(), w, busy)?;
    let msg = w.message();
    let m = &msg["params"]["modifyMaterial"];
    let boxes = info.pointer_mut("/boxsInfo/materialBoxs").and_then(Value::as_array_mut).ok_or_else(|| anyhow!("boxsInfo.json has no materialBoxs"))?;
    let b = boxes.iter_mut().find(|b| b["id"].as_i64() == Some(w.box_id)).ok_or_else(|| anyhow!("box {} not found", w.box_id))?;
    let mats = b["materials"].as_array_mut().ok_or_else(|| anyhow!("box {} has no materials", w.box_id))?;
    let s = mats.iter_mut().find(|s| s["id"].as_i64() == Some(w.slot)).ok_or_else(|| anyhow!("slot {} not found", w.label()))?;
    for k in ["rfid", "type", "vendor", "name", "color", "pressure"] {
        s[k] = m[k].clone();
    }
    s["minTemp"] = json!(w.min_temp);
    s["maxTemp"] = json!(w.max_temp);
    crate::sim::write_text("boxsInfo.json", &serde_json::to_string_pretty(&info)?)?;
    let after = parse_boxes(&info).0.into_iter().find(|s| s.box_id == w.box_id && s.slot == w.slot).ok_or_else(|| anyhow!("slot {} missing after write", w.label()))?;
    Ok((before, after))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn during_a_print_only_the_feeding_slot_is_refused() {
        let info: Value = serde_json::from_str(r##"{"boxsInfo":{"materialBoxs":[{"id":1,"type":0,"materials":[
            {"id":2,"vendor":"Generic","type":"PLA","name":"PrimaValue PLA+","rfid":"00001","color":"#0000000","minTemp":190,"maxTemp":240,"pressure":0.04,"state":1,"selected":0},
            {"id":3,"vendor":"Anycubic","type":"PLA","name":"Anycubic PLA Basic","rfid":"95001","color":"#0000000","minTemp":190,"maxTemp":230,"pressure":0.04,"state":1,"selected":1}]}]}}"##).unwrap();
        let slots = parse_boxes(&info).0;
        let (c, d) = (&slots[0], &slots[1]);
        assert!(d.selected && !c.selected);
        assert_eq!(d.pressure, 0.04);
        let w = |slot| SlotWrite { box_id: 1, slot, rfid: "95001".into(), material_type: "PLA".into(), vendor: "Anycubic".into(), name: "Anycubic PLA Basic".into(), color: "#000000".into(), min_temp: 190.0, max_temp: 230.0, pressure: 0.04 };
        assert!(check_writable(Some(c), &w(2), Some("printing")).is_ok());
        assert!(check_writable(Some(d), &w(3), Some("printing")).is_err());
        assert!(check_writable(Some(d), &w(3), None).is_ok());
        assert!(same_refill_group("95001", "#000000", d));
        assert!(!same_refill_group("00001", "#000000", d));
        assert!(!same_refill_group("95001", "#111111", d));
    }

    fn load(name: &str) -> Value {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/printer").join(name);
        serde_json::from_str(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    #[test]
    fn material_db_parses() {
        let m = parse_materials(&load("retMaterials.json"));
        assert_eq!(m.len(), 98);
        assert_eq!(m.iter().filter(|x| x.is_user()).count(), 43);
        let prima: Vec<_> = m.iter().filter(|x| x.name == "PrimaValue PLA+").collect();
        assert_eq!(prima.len(), 8);
        assert!(prima.iter().all(|x| x.cloud_id().as_deref() == Some("69b72616675aeed975f32915")));
    }

    #[test]
    fn slot_message_matches_creality_print() {
        let w = SlotWrite {
            box_id: 1, slot: 1, rfid: "00001".into(), material_type: "PLA".into(), vendor: "Generic".into(),
            name: "Anycubic PLA Basic".into(), color: "#000000".into(), min_temp: 190.0, max_temp: 240.0, pressure: 0.04,
        };
        w.validate().unwrap();
        let m = w.message();
        let mm = &m["params"]["modifyMaterial"];
        assert_eq!(m["method"], "set");
        assert_eq!(mm["color"], "#0000000");
        assert_eq!(mm["id"], 1);
        assert!(mm["minTemp"].as_f64().unwrap() > 190.0);
        assert_eq!(w.label(), "1B");
        let bad = SlotWrite { color: "black".into(), ..w.clone() };
        assert!(bad.validate().is_err());
        let bad = SlotWrite { min_temp: 250.0, ..w };
        assert!(bad.validate().is_err());
    }

    #[test]
    fn slots_parse() {
        let (slots, hum) = parse_boxes(&load("boxsInfo.json"));
        assert_eq!(slots.len(), 4);
        assert_eq!(slots[0].label(), "1A");
        assert_eq!(slots[0].name, "PrimaValue PLA+");
        assert_eq!(slots[0].color, "#ffffff");
        assert_eq!(slots[2].color, "#000000");
        assert!(!slots[3].loaded);
        assert_eq!(hum, Some(31.0));
        // CFS connected, nothing set on the spool holder.
        assert!(cfs_connected(&load("boxsInfo.json")));
        assert!(parse_external(&load("boxsInfo.json")).is_none());
    }

    /// The K2's reply with the CFS unplugged, printing from the spool holder (2026-12-02).
    #[test]
    fn spool_holder_without_cfs() {
        let info = json!({"boxsInfo": {"same_material": [], "materialBoxs": [{"id": 0, "state": 1, "type": 1, "materials": [
            {"id": 0, "vendor": "CopyMaster3D", "type": "PETG-CF", "color": "#0000000", "name": "CopyMaster3D PETG-CF",
             "minTemp": 240, "maxTemp": 260, "selected": 1, "pressure": 0.04, "percent": 100, "editStatus": 1, "rfid": "95003", "state": 1}]}],
            "colorMatch": [{"id": "T1A", "boxId": 1, "materialId": 0}], "enable": 0}});
        assert!(!cfs_connected(&info));
        assert!(parse_boxes(&info).0.is_empty());
        let ext = parse_external(&info).unwrap();
        assert_eq!(ext.label(), "Ext");
        assert_eq!(ext.name, "CopyMaster3D PETG-CF");
        assert_eq!(ext.color, "#000000");
        assert_eq!(crate::ui_extra::slot_location(&ext), "Spool holder");
    }
}

#[cfg(test)]
mod live {
    use super::*;
    /// Writes slot 1B's current values back unchanged. Run with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn rewrite_slot_b_unchanged() {
        let host = std::env::var("K2_HOST").expect("set K2_HOST to the printer address for live tests");
        let snap = fetch(&host).unwrap();
        let b = snap.slots.iter().find(|s| s.label() == "1B").unwrap().clone();
        assert!(b.loaded, "slot B must be loaded");
        let w = SlotWrite {
            box_id: b.box_id, slot: b.slot, rfid: b.rfid.clone(), material_type: if b.material_type.is_empty() { "PLA".into() } else { b.material_type.clone() },
            vendor: b.vendor.clone(), name: b.name.clone(), color: b.color.clone(),
            min_temp: b.min_temp, max_temp: b.max_temp, pressure: 0.04,
        };
        let (before, after) = write_slot(&host, &w).unwrap();
        println!("before {before:?}\nafter  {after:?}");
        assert_eq!(after.name, b.name);
    }

    #[test]
    fn print_status_from_moonraker_and_push() {
        let st = json!({
            "print_stats": {"filename": "Body1_PLA_21h25m52s.gcode", "print_duration": 51812.0, "state": "printing"},
            "virtual_sdcard": {"progress": 0.6917},
            "extruder": {"temperature": 209.47, "target": 210.0},
            "heater_bed": {"temperature": 60.09, "target": 60.0}
        });
        let mut s = parse_moonraker(&st).unwrap();
        assert_eq!(s.state_label(), "Printing");
        assert_eq!(s.file.as_deref(), Some("Body1_PLA_21h25m52s.gcode"));
        assert_eq!(s.nozzle, Some((209.47, 210.0)));
        assert!((s.progress.unwrap() - 69.17).abs() < 0.01);
        // The printer's push: numbers as ints and strings, the touchscreen's own time left.
        merge_push(&mut s, &json!({"printLeftTime": 20263, "printProgress": 69, "printJobTime": 51823, "layer": 533, "TotalLayer": 765, "curFeedratePct": 125, "nozzleTemp": "209.52"}));
        assert_eq!(s.left_s, Some(20263));
        assert_eq!(s.progress, Some(69.0));
        assert_eq!(s.layer, Some((533, 765)));
        assert_eq!(s.speed_pct, Some(125));
        assert_eq!(duration_label(20263), "5 h 38 min");
        assert_eq!(duration_label(600), "10 min");
    }

    #[test]
    #[ignore = "reads the real printer: set K2_HOST"]
    fn live_print_status() {
        let host = std::env::var("K2_HOST").expect("set K2_HOST to the printer address for live tests");
        println!("{:?}", print_status(&host).unwrap());
    }
}
