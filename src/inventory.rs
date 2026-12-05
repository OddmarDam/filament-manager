//! Spool inventory: one record per physical spool, in `spools.json` in the app's data folder or
//! the shared folder (see `shared`).
//! Remaining filament comes from weighing: gross weight minus the empty-spool weight.

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spool {
    pub id: u32,
    /// Creality Print preset this spool prints with.
    pub preset: String,
    pub vendor: String,
    pub material: String,
    /// "#rrggbb"
    pub color: String,
    /// Filament on a full spool, g.
    pub net_g: f64,
    /// Empty spool (cardboard/plastic), g.
    pub empty_g: f64,
    pub remaining_g: f64,
    #[serde(default)]
    pub price: Option<f64>,
    /// YYYY-MM-DD
    #[serde(default)]
    pub purchased: String,
    /// "CFS A", "Shelf", "Dry box", ...
    #[serde(default)]
    pub location: String,
    #[serde(default)]
    pub empty: bool,
    #[serde(default)]
    pub last_weighed: Option<String>,
    #[serde(default)]
    pub notes: String,
}

impl Spool {
    pub fn percent(&self) -> f64 {
        if self.net_g <= 0.0 { 0.0 } else { (self.remaining_g / self.net_g * 100.0).clamp(0.0, 100.0) }
    }
    /// Gross weight on the scale -> filament left.
    pub fn weigh(&mut self, gross_g: f64) {
        self.remaining_g = (gross_g - self.empty_g).max(0.0);
        self.last_weighed = Some(chrono::Local::now().format("%Y-%m-%d").to_string());
    }
    pub fn label(&self) -> String {
        crate::slot_edit::display_name(&self.preset)
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Inventory {
    pub spools: Vec<Spool>,
    /// When the file had been changed last as this was read; a save refuses to overwrite a
    /// newer file (another computer sharing the folder saved in between).
    #[serde(skip)]
    pub loaded: Option<std::time::SystemTime>,
}

const FILE: &str = "spools.json";

impl Inventory {
    pub fn load() -> Result<Self> {
        let loaded = crate::shared::modified(FILE);
        let mut inv: Inventory = match crate::shared::read(FILE)? {
            Some(t) => serde_json::from_str(&t)?,
            None => Inventory::default(),
        };
        inv.loaded = loaded;
        Ok(inv)
    }

    /// True when the shared file changed since this was read (another computer saved).
    pub fn changed_elsewhere(&self) -> bool {
        crate::shared::stamp(FILE).is_some_and(|t| Some(t) != self.loaded)
    }

    /// Write via a temp file and rename; the previous file is kept as `spools.json.bak`.
    pub fn save(&mut self) -> Result<()> {
        let now = crate::shared::modified(FILE);
        if now.is_some() && now != self.loaded {
            return Err(anyhow!("the spool list was changed on another computer (or in another window) since it was read here; it has been reloaded, so make your change again"));
        }
        crate::shared::write(FILE, &serde_json::to_string_pretty(self)?)?;
        self.loaded = crate::shared::modified(FILE);
        Ok(())
    }

    pub fn next_id(&self) -> u32 {
        self.spools.iter().map(|s| s.id).max().unwrap_or(0) + 1
    }

    pub fn add(&mut self, mut s: Spool) -> u32 {
        s.id = self.next_id();
        let id = s.id;
        self.spools.push(s);
        id
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Spool> {
        self.spools.iter_mut().find(|s| s.id == id)
    }

    pub fn remove(&mut self, id: u32) {
        self.spools.retain(|s| s.id != id);
    }

    /// Point spools of preset `old` at `new`; returns how many changed.
    pub fn rename_preset(&mut self, old: &str, new: &str) -> usize {
        let mut n = 0;
        for s in self.spools.iter_mut().filter(|s| s.preset == old) {
            s.preset = new.to_string();
            n += 1;
        }
        n
    }

    /// Grams on hand per preset, counting only spools not marked empty.
    pub fn on_hand(&self, preset: &str) -> (usize, f64) {
        let v: Vec<&Spool> = self.spools.iter().filter(|s| !s.empty && s.preset == preset).collect();
        (v.len(), v.iter().map(|s| s.remaining_g).sum())
    }
}

/// Typical empty-spool weight for a vendor + material from SpoolmanDB (most common value).
pub fn empty_spool_weight(db: &[crate::spoolman::Filament], vendor: &str, material: &str) -> Option<f64> {
    let v = vendor.to_lowercase();
    let mut counts: std::collections::BTreeMap<i64, usize> = Default::default();
    for f in db.iter().filter(|f| f.manufacturer.to_lowercase() == v && f.material.eq_ignore_ascii_case(material)) {
        if let Some(w) = f.spool_weight {
            *counts.entry(w.round() as i64).or_default() += 1;
        }
    }
    counts.into_iter().max_by_key(|(_, n)| *n).map(|(w, _)| w as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rename_preset_moves_only_its_spools() {
        let mk = |id, preset: &str| Spool { id, preset: preset.into(), ..spool() };
        let mut inv = Inventory { spools: vec![mk(1, "A"), mk(2, "B"), mk(3, "A")], loaded: None };
        assert_eq!(inv.rename_preset("A", "C"), 2);
        assert_eq!(inv.spools.iter().map(|s| s.preset.as_str()).collect::<Vec<_>>(), ["C", "B", "C"]);
    }

    fn spool() -> Spool {
        Spool {
            id: 0,
            preset: "Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle".into(),
            vendor: "Anycubic".into(),
            material: "PLA".into(),
            color: "#000000".into(),
            net_g: 1000.0,
            empty_g: 127.0,
            remaining_g: 1000.0,
            price: Some(165.0),
            purchased: "2026-11-28".into(),
            location: "CFS B".into(),
            empty: false,
            last_weighed: None,
            notes: String::new(),
        }
    }

    #[test]
    fn weighing_and_totals() {
        let mut inv = Inventory::default();
        let a = inv.add(spool());
        let b = inv.add(spool());
        assert_eq!((a, b), (1, 2));
        inv.get_mut(a).unwrap().weigh(627.0);
        assert_eq!(inv.get_mut(a).unwrap().remaining_g, 500.0);
        assert_eq!(inv.get_mut(a).unwrap().percent(), 50.0);
        inv.get_mut(b).unwrap().weigh(100.0); // lighter than the empty spool
        assert_eq!(inv.get_mut(b).unwrap().remaining_g, 0.0);
        inv.get_mut(b).unwrap().empty = true;
        assert_eq!(inv.on_hand("Anycubic PLA Basic @Creality K2 Pro 0.4 nozzle"), (1, 500.0));
        assert_eq!(spool().label(), "Anycubic PLA Basic");
        let json = serde_json::to_string(&inv).unwrap();
        let back: Inventory = serde_json::from_str(&json).unwrap();
        assert_eq!(back.spools, inv.spools);
    }

    #[test]
    fn spool_weight_from_spoolman() {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/spoolman/anycubic_pla.json");
        let db = crate::spoolman::parse(&std::fs::read_to_string(p).unwrap()).unwrap();
        let w = empty_spool_weight(&db, "Anycubic", "PLA").unwrap();
        assert!(w == 127.0 || w == 125.0, "{w}");
        assert_eq!(empty_spool_weight(&db, "Nobody", "PLA"), None);
    }
}
