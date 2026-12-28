//! Creality Print's on-disk configuration: system presets, user presets and
//! the `.info` sidecars that link a user preset to its cloud copy.
//!
//! Layout (CP 7.x, flatpak):
//! `~/.var/app/io.github.crealityofficial.CrealityPrint/config/Creality/Creality Print/<ver>/`
//!   `Creality.conf`                      JSON, `cloud.user_id` / `cloud.token`
//!   `system/Creality/filament/*.json`    vendor presets, chained with `inherits`
//!   `user/<uid>/filament/*.json`         user presets (overrides on top of `inherits`)
//!   `user/<uid>/filament/base/*.json`    "custom vendor" presets: full settings, no parent
//!   `*.info`                             `setting_id` = cloud id, `base_id`, `updated_time`

use anyhow::{Context, Result, anyhow};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

pub type Json = Map<String, Value>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    System,
    /// `user/<uid>/filament/*.json`: inherits from a system preset.
    User,
    /// `user/<uid>/filament/base/*.json`: standalone custom-vendor preset.
    UserBase,
}

#[derive(Debug, Clone, Default)]
pub struct Info {
    pub setting_id: String,
    pub base_id: String,
    pub user_id: String,
    pub updated_time: i64,
}

#[derive(Debug, Clone)]
pub struct Preset {
    pub name: String,
    pub path: PathBuf,
    pub origin: Origin,
    pub raw: Json,
    pub info: Option<Info>,
}

impl Preset {
    pub fn inherits(&self) -> Option<&str> {
        self.raw
            .get("inherits")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    }
    /// System presets with `instantiation: false` are abstract parents (fdm_filament_pla, ...).
    pub fn is_abstract(&self) -> bool {
        self.raw.get("instantiation").and_then(Value::as_str) == Some("false")
    }
    pub fn compatible_printers(&self) -> Vec<String> {
        match self.raw.get("compatible_printers") {
            Some(Value::Array(a)) => a.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
            _ => vec![],
        }
    }
}

/// Which slicer a store belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
pub enum Slicer {
    #[default]
    CrealityPrint,
    Orca,
}

impl Slicer {
    pub fn name(self) -> &'static str {
        match self {
            Slicer::CrealityPrint => "Creality Print",
            Slicer::Orca => "OrcaSlicer",
        }
    }
    pub fn other(self) -> Slicer {
        match self {
            Slicer::CrealityPrint => Slicer::Orca,
            Slicer::Orca => Slicer::CrealityPrint,
        }
    }
    /// This slicer's config folder on this computer.
    pub fn find_root(self) -> Result<PathBuf> {
        match self {
            Slicer::CrealityPrint => find_root(),
            Slicer::Orca => crate::orca::find_root(),
        }
    }
    /// Find and load this slicer's presets.
    pub fn load(self) -> Result<CpStore> {
        CpStore::open(self, &self.find_root()?)
    }
}

#[derive(Debug, Clone, Default)]
pub struct CloudLogin {
    pub user_id: String,
    pub token: String,
}

#[derive(Debug, Default)]
pub struct CpStore {
    pub slicer: Slicer,
    pub root: PathBuf,
    pub user_id: Option<String>,
    pub login: Option<CloudLogin>,
    /// Printer preset selected in Creality Print (`presets.machine`).
    pub selected_machine: Option<String>,
    /// Creality Print's "Sync user presets" switch (`app.sync_user_preset`); None if not found.
    pub sync_user_presets: Option<bool>,
    /// Creality printer presets that can be chosen (system/Creality/machine).
    pub machines: Vec<String>,
    pub system: BTreeMap<String, Preset>,
    pub user: Vec<Preset>,
}

/// `<rel>` inside the config folder of every snap (`~/snap/<name>/current/.config/<rel>`), sorted.
/// A snap's settings live there instead of `~/.config`, and the snap name varies by publisher.
pub fn snap_config_dirs(home: &Path, rel: &str) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = fs::read_dir(home.join("snap"))
        .map(|rd| rd.flatten().map(|e| e.path().join("current/.config").join(rel)).filter(|p| p.is_dir()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Newest `Creality Print/<major.minor>` directory.
pub fn find_root() -> Result<PathBuf> {
    let base = directories::BaseDirs::new().ok_or_else(|| anyhow!("no home directory"))?;
    let home = base.home_dir().to_path_buf();
    let mut candidates = vec![
        home.join(".var/app/io.github.crealityofficial.CrealityPrint/config/Creality/Creality Print"),
        // ~/.config on Linux, %APPDATA% (Roaming) on Windows
        base.config_dir().join("Creality").join("Creality Print"),
    ];
    candidates.extend(snap_config_dirs(&home, "Creality/Creality Print"));
    for base in candidates {
        let Ok(rd) = fs::read_dir(&base) else { continue };
        let mut versions: Vec<(Vec<u32>, PathBuf)> = rd
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| {
                let name = e.file_name().to_string_lossy().to_string();
                let v: Option<Vec<u32>> = name.split('.').map(|p| p.parse().ok()).collect();
                v.map(|v| (v, e.path()))
            })
            .collect();
        versions.sort();
        if let Some((_, p)) = versions.pop() {
            return Ok(p);
        }
    }
    Err(anyhow!(
        "Creality Print config directory not found (looked in ~/.var/app/io.github.crealityofficial.CrealityPrint/config, \
         {} and ~/snap/*/current/.config). Start Creality Print once so it makes its folder.",
        base.config_dir().display()
    ))
}

pub fn parse_info(text: &str) -> Info {
    let mut info = Info::default();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else { continue };
        let v = v.trim().to_string();
        match k.trim() {
            "setting_id" => info.setting_id = v,
            "base_id" => info.base_id = v,
            "user_id" => info.user_id = v,
            "updated_time" => info.updated_time = v.parse().unwrap_or(0),
            _ => {}
        }
    }
    info
}

fn read_json(path: &Path) -> Result<Json> {
    let text = fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    match serde_json::from_str(&text).with_context(|| format!("parsing {}", path.display()))? {
        Value::Object(m) => Ok(m),
        _ => Err(anyhow!("{} is not a JSON object", path.display())),
    }
}

pub(crate) fn load_dir(dir: &Path, origin: Origin, out: &mut Vec<Preset>) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut paths: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        let Ok(raw) = read_json(&path) else { continue };
        let name = raw
            .get("name")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| path.file_stem().unwrap().to_string_lossy().to_string());
        let info = fs::read_to_string(path.with_extension("info")).ok().map(|t| parse_info(&t));
        out.push(Preset { name, path, origin, raw, info });
    }
}

/// Creality Print writes its switches as booleans; accept "true"/"1" strings too.
fn sync_flag(v: &Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(*b),
        Value::String(s) => Some(matches!(s.as_str(), "true" | "1")),
        Value::Number(n) => n.as_i64().map(|n| n != 0),
        _ => None,
    }
}

impl CpStore {
    /// The slicer's own settings file, which holds the printer it is set to.
    pub fn conf_path(&self) -> PathBuf {
        self.root.join(match self.slicer {
            Slicer::CrealityPrint => "Creality.conf",
            Slicer::Orca => "OrcaSlicer.conf",
        })
    }

    /// The system printer preset the slicer is set to at this moment (it saves the choice at once).
    /// A user's own printer preset stands for the one it inherits from. None if that isn't clear.
    pub fn machine_in_slicer(&self) -> Option<String> {
        let conf = read_json(&self.conf_path()).ok()?;
        let mut m = conf.get("presets")?.get("machine")?.as_str()?.to_string();
        for _ in 0..5 {
            if self.machines.contains(&m) {
                return Some(m);
            }
            let file = format!("{m}.json");
            let user = [self.user_id.as_deref(), Some("default")]
                .into_iter()
                .flatten()
                .find_map(|u| read_json(&self.root.join("user").join(u).join("machine").join(&file)).ok())?;
            m = user.get("inherits")?.as_str()?.to_string();
        }
        None
    }

    /// Load the presets of `slicer` from its config folder `root`.
    pub fn open(slicer: Slicer, root: &Path) -> Result<Self> {
        match slicer {
            Slicer::CrealityPrint => Self::load(root),
            Slicer::Orca => crate::orca::load(root),
        }
    }

    /// Creality Print's presets from `root`.
    pub fn load(root: &Path) -> Result<Self> {
        let mut store = CpStore { root: root.to_path_buf(), ..Default::default() };

        if let Ok(conf) = read_json(&root.join("Creality.conf")) {
            store.selected_machine = conf.get("presets").and_then(|p| p.get("machine")).and_then(Value::as_str).map(String::from);
            store.sync_user_presets = conf.get("app").and_then(|a| a.get("sync_user_preset")).and_then(sync_flag);
            if let Some(Value::Object(c)) = conf.get("cloud") {
                let uid = c.get("user_id").and_then(Value::as_str).unwrap_or("").to_string();
                let token = c.get("token").and_then(Value::as_str).unwrap_or("").to_string();
                if !uid.is_empty() {
                    store.user_id = Some(uid.clone());
                }
                if !uid.is_empty() && !token.is_empty() {
                    store.login = Some(CloudLogin { user_id: uid, token });
                }
            }
        }

        // Creality Print also keeps the login in user_info.json; some installs have it only there.
        if store.login.is_none() {
            if let Ok(u) = read_json(&root.join("user_info.json")) {
                let uid = match u.get("userId") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Number(n)) => n.to_string(),
                    _ => String::new(),
                };
                let token = u.get("token").and_then(Value::as_str).unwrap_or("").to_string();
                if !uid.is_empty() && store.user_id.is_none() {
                    store.user_id = Some(uid.clone());
                }
                if !uid.is_empty() && !token.is_empty() {
                    store.login = Some(CloudLogin { user_id: uid, token });
                }
            }
        }

        let mut machines = Vec::new();
        load_dir(&root.join("system/Creality/machine"), Origin::System, &mut machines);
        store.machines = machines.into_iter().filter(|m| !m.is_abstract() && m.name.contains(" nozzle")).map(|m| m.name).collect();
        store.machines.sort();

        let mut sys = Vec::new();
        load_dir(&root.join("system/Creality/filament"), Origin::System, &mut sys);
        // The system filament files carry no "version"; it lives in the vendor file. Creality Print
        // writes it into every user preset and skips user presets without one, so new presets
        // copy it from their parent.
        let vendor_version = read_json(&root.join("system/Creality.json")).ok().and_then(|v| v.get("version").cloned());
        if let Some(v) = vendor_version {
            for p in &mut sys {
                p.raw.entry("version").or_insert_with(|| v.clone());
            }
        }
        store.system = sys.into_iter().map(|p| (p.name.clone(), p)).collect();

        // Logged-in user dir first, else "default".
        let uid = store.user_id.clone().unwrap_or_else(|| "default".into());
        let fil = root.join("user").join(&uid).join("filament");
        load_dir(&fil, Origin::User, &mut store.user);
        load_dir(&fil.join("base"), Origin::UserBase, &mut store.user);
        Ok(store)
    }

    pub fn find(&self, name: &str) -> Option<&Preset> {
        self.user.iter().find(|p| p.name == name).or_else(|| self.system.get(name))
    }

    /// Effective settings: the `inherits` chain merged root-first, child keys win.
    pub fn resolve(&self, preset: &Preset) -> Json {
        let mut chain = vec![preset];
        let mut cur = preset;
        while let Some(parent) = cur.inherits().and_then(|n| self.find(n)) {
            if chain.iter().any(|p| p.name == parent.name) || chain.len() > 16 {
                break; // cycle guard
            }
            chain.push(parent);
            cur = parent;
        }
        let mut out = Json::new();
        for p in chain.iter().rev() {
            for (k, v) in &p.raw {
                out.insert(k.clone(), v.clone());
            }
        }
        if self.slicer == Slicer::Orca && first_str(out.get(COLOUR)).is_none_or(|c| c.is_empty()) {
            if let Some(c) = first_str(out.get("filament_notes")).and_then(|n| colour_in_notes(&n)) {
                out.insert(COLOUR.into(), serde_json::json!([c]));
            }
        }
        out
    }

    /// Keys whose value differs from the parent's effective value.
    pub fn overrides(&self, preset: &Preset) -> Vec<(String, Option<Value>, Value)> {
        let Some(parent) = preset.inherits().and_then(|n| self.find(n)) else {
            return vec![];
        };
        let base = self.resolve(parent);
        const META: &[&str] = &["name", "inherits", "from", "version", "filament_settings_id", "base_id", "setting_id", "is_custom_defined"];
        preset
            .raw
            .iter()
            .filter(|(k, _)| !META.contains(&k.as_str()))
            .filter(|(k, v)| base.get(*k) != Some(*v))
            .map(|(k, v)| (k.clone(), base.get(k).cloned(), v.clone()))
            .collect()
    }

    /// System presets usable as a parent for a filament on this printer preset.
    pub fn system_for_printer<'a>(&'a self, printer: &str) -> impl Iterator<Item = &'a Preset> + 'a {
        let printer = printer.to_string();
        self.system
            .values()
            .filter(move |p| !p.is_abstract() && p.compatible_printers().iter().any(|c| *c == printer))
    }
}

/// First element of an array-of-strings value, or the string itself.
/// The setting with a filament's own colour.
pub const COLOUR: &str = "default_filament_colour";

/// In OrcaSlicer the colour is a line in the notes instead. Orca draws a preset's own colour as a
/// square beside its name, which looks like the spool's: wrong for a filament used in two colours.
const COLOUR_LINE: &str = "Colour: ";

fn colour_line(line: &str) -> Option<&str> {
    let c = line.strip_prefix(COLOUR_LINE)?.trim();
    (c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())).then_some(c)
}

fn colour_in_notes(notes: &str) -> Option<String> {
    notes.lines().find_map(colour_line).map(String::from)
}

/// `notes` with `colour` as its colour line, or without one.
pub fn notes_with_colour(notes: &str, colour: Option<&str>) -> String {
    let mut lines: Vec<String> = notes.lines().filter(|l| colour_line(l).is_none()).map(String::from).collect();
    lines.extend(colour.map(|c| format!("{COLOUR_LINE}{c}")));
    lines.join("\n")
}

pub fn first_str(v: Option<&Value>) -> Option<String> {
    match v? {
        Value::String(s) => Some(s.clone()),
        Value::Array(a) => a.first().and_then(|x| x.as_str()).map(String::from),
        other => Some(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_snap_config_dirs() {
        let h = std::env::temp_dir().join(format!("fm-snap-test-{}", std::process::id()));
        fs::create_dir_all(h.join("snap/creality-print/current/.config/Creality/Creality Print/7.3")).unwrap();
        fs::create_dir_all(h.join("snap/firefox/current/.config")).unwrap();
        let found = snap_config_dirs(&h, "Creality/Creality Print");
        fs::remove_dir_all(&h).ok();
        assert_eq!(found, vec![h.join("snap/creality-print/current/.config/Creality/Creality Print")]);
    }

    #[test]
    fn login_from_user_info_when_conf_has_none() {
        let d = std::env::temp_dir().join(format!("fm-login-test-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("Creality.conf"), r#"{"presets":{}}"#).unwrap();
        std::fs::write(d.join("user_info.json"), r#"{"token":"abc","userId":123,"region":"Europe"}"#).unwrap();
        let s = CpStore::load(&d).unwrap();
        std::fs::remove_dir_all(&d).ok();
        let l = s.login.expect("login from user_info.json");
        assert_eq!((l.user_id.as_str(), l.token.as_str()), ("123", "abc"));
    }

    #[test]
    fn printer_the_slicer_is_set_to() {
        let d = std::env::temp_dir().join(format!("fm-machine-test-{}", std::process::id()));
        std::fs::create_dir_all(d.join("user/42/machine")).unwrap();
        let (pro, plus) = ("Creality K2 Pro 0.4 nozzle", "Creality K2 Plus 0.4 nozzle");
        let s = CpStore { root: d.clone(), user_id: Some("42".into()), machines: vec![pro.into(), plus.into()], ..Default::default() };
        let set = |m: &str| std::fs::write(d.join("Creality.conf"), format!(r#"{{"presets":{{"machine":"{m}"}}}}"#)).unwrap();
        assert_eq!(s.machine_in_slicer(), None, "no settings file");
        set(plus);
        assert_eq!(s.machine_in_slicer().as_deref(), Some(plus));
        set("My K2");
        assert_eq!(s.machine_in_slicer(), None, "unknown printer: no guess");
        std::fs::write(d.join("user/42/machine/My K2.json"), format!(r#"{{"inherits":"{pro}"}}"#)).unwrap();
        assert_eq!(s.machine_in_slicer().as_deref(), Some(pro), "own copy of a system printer");
        std::fs::write(d.join("user/42/machine/My K2.json"), r#"{"inherits":"My K2"}"#).unwrap();
        assert_eq!(s.machine_in_slicer(), None, "a preset that inherits from itself");
        std::fs::write(d.join("Creality.conf"), r#"{"presets":{"mach"#).unwrap();
        assert_eq!(s.machine_in_slicer(), None, "half-written file");
        std::fs::remove_dir_all(&d).ok();
    }

    fn fixture_store() -> CpStore {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp");
        CpStore::load(&root).unwrap()
    }

    #[test]
    fn info_parses() {
        let i = parse_info("sync_info = \nuser_id = 7\nsetting_id = abc\nbase_id = GFSA04\nupdated_time = 1780739724\n");
        assert_eq!(i.setting_id, "abc");
        assert_eq!(i.base_id, "GFSA04");
        assert_eq!(i.updated_time, 1780739724);
    }

    #[test]
    fn elegoo_resolves_over_generic_pla() {
        let s = fixture_store();
        let p = s.user.iter().find(|p| p.name == "Elegoo PLA").unwrap();
        let eff = s.resolve(p);
        assert_eq!(first_str(eff.get("hot_plate_temp")).as_deref(), Some("65"));
        // Inherited from the system chain, not present in the user file:
        assert!(p.raw.get("nozzle_temperature").is_none());
        assert!(eff.get("nozzle_temperature").is_some());
        assert_eq!(first_str(eff.get("filament_type")).as_deref(), Some("PLA"));
        let ov: Vec<_> = s.overrides(p).into_iter().map(|o| o.0).collect();
        assert!(ov.contains(&"hot_plate_temp".to_string()));
    }

    #[test]
    fn base_presets_are_standalone() {
        let s = fixture_store();
        let p = s.user.iter().find(|p| p.name.starts_with("Anycubic PLA Basic")).unwrap();
        assert_eq!(p.origin, Origin::UserBase);
        assert!(p.inherits().is_none());
    }
}
