//! SpoolmanDB (https://github.com/Donkie/SpoolmanDB): an open filament database.
//! The compiled list is one entry per product, colour, weight and diameter.

use anyhow::{Context, Result, anyhow};
use serde::Deserialize;
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

pub const URL: &str = "https://donkie.github.io/SpoolmanDB/filaments.json";
const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 3600);

#[derive(Debug, Clone, Deserialize)]
#[allow(dead_code)] // mirrors the external format
pub struct Filament {
    pub id: String,
    pub manufacturer: String,
    /// Line and colour together, e.g. "Basic Black".
    pub name: String,
    pub material: String,
    pub density: f64,
    #[serde(default)]
    pub weight: Option<f64>,
    #[serde(default)]
    pub spool_weight: Option<f64>,
    #[serde(default)]
    pub diameter: f64,
    #[serde(default)]
    pub color_hex: Option<String>,
    #[serde(default)]
    pub extruder_temp: Option<f64>,
    #[serde(default)]
    pub extruder_temp_range: Option<[f64; 2]>,
    #[serde(default)]
    pub bed_temp: Option<f64>,
    #[serde(default)]
    pub bed_temp_range: Option<[f64; 2]>,
    #[serde(default)]
    pub finish: Option<String>,
    #[serde(default)]
    pub glow: bool,
}

impl Filament {
    pub fn color(&self) -> Option<String> {
        let h = self.color_hex.as_deref()?.trim_start_matches('#');
        (h.len() == 6).then(|| format!("#{}", h.to_ascii_lowercase()))
    }
    /// Key for "same product line, different colour".
    pub fn line_key(&self) -> String {
        format!(
            "{}|{}|{}|{:?}|{:?}|{:?}|{:?}|{}|{}",
            self.manufacturer, self.material, self.density, self.extruder_temp, self.bed_temp, self.spool_weight, self.finish, self.diameter, self.glow
        )
    }
}

#[allow(dead_code)] // mirrors the external format
pub struct Db {
    pub items: Vec<Filament>,
    pub fetched: SystemTime,
    pub stale: bool,
}

fn cache_path() -> Result<PathBuf> {
    let d = directories::ProjectDirs::from("", "", "filament-manager").ok_or_else(|| anyhow!("no cache dir"))?;
    std::fs::create_dir_all(d.cache_dir())?;
    Ok(d.cache_dir().join("spoolmandb-filaments.json"))
}

pub fn parse(text: &str) -> Result<Vec<Filament>> {
    let mut v: Vec<Filament> = serde_json::from_str(text).context("parsing SpoolmanDB")?;
    v.retain(|f| (f.diameter - 1.75).abs() < 0.01);
    Ok(v)
}

/// Cached copy if younger than a week, else download; falls back to an old cache when offline.
pub fn load(force: bool) -> Result<Db> {
    let path = cache_path()?;
    let age = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let fresh = age.and_then(|t| t.elapsed().ok()).is_some_and(|a| a < MAX_AGE);
    if fresh && !force {
        let text = std::fs::read_to_string(&path)?;
        return Ok(Db { items: parse(&text)?, fetched: age.unwrap(), stale: false });
    }
    let download = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(60))
        .build()?
        .get(URL)
        .send()
        .and_then(|r| r.error_for_status())
        .and_then(|r| r.text());
    match download {
        Ok(text) => {
            let items = parse(&text)?;
            std::fs::write(&path, &text)?;
            Ok(Db { items, fetched: SystemTime::now(), stale: false })
        }
        Err(e) => match age {
            Some(t) => Ok(Db { items: parse(&std::fs::read_to_string(&path)?)?, fetched: t, stale: true }),
            None => Err(anyhow!("downloading SpoolmanDB: {e}")),
        },
    }
}

/// Indexes of entries where all words appear in manufacturer, name or material (case-insensitive).
pub fn search_idx(db: &[Filament], query: &str, limit: usize) -> Vec<usize> {
    let words: Vec<String> = query.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return vec![];
    }
    db.iter()
        .enumerate()
        .filter(|(_, f)| {
            let hay = format!("{} {} {}", f.manufacturer, f.name, f.material).to_lowercase();
            words.iter().all(|w| hay.contains(w))
        })
        .map(|(i, _)| i)
        .take(limit)
        .collect()
}

#[cfg(test)]
pub fn search<'a>(db: &'a [Filament], query: &str, limit: usize) -> Vec<&'a Filament> {
    search_idx(db, query, limit).into_iter().map(|i| &db[i]).collect()
}

/// "ANYCUBIC" -> "Anycubic"; mixed case ("eSUN", "Polymaker") is kept.
pub fn nice_vendor(m: &str) -> String {
    let letters: Vec<char> = m.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.len() > 4 && letters.iter().all(|c| c.is_uppercase()) {
        m.split(' ')
            .map(|w| {
                let mut c = w.chars();
                c.next().map(|f| f.to_string() + &c.as_str().to_lowercase()).unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join(" ")
    } else {
        m.to_string()
    }
}

/// The product line without the colour: the words all colour variants share at the start.
/// "Basic Black" among "Basic White", "Basic Red"... -> "Basic"; plain "Black" -> "".
pub fn line_name(db: &[Filament], f: &Filament) -> String {
    let key = f.line_key();
    let names: Vec<Vec<&str>> = db
        .iter()
        .filter(|o| o.line_key() == key)
        .map(|o| o.name.split_whitespace().collect())
        .collect();
    if names.len() < 2 {
        return String::new(); // can't tell line from colour with one variant
    }
    let mut prefix: Vec<&str> = names[0].clone();
    for n in &names[1..] {
        let common = prefix.iter().zip(n.iter()).take_while(|(a, b)| a.eq_ignore_ascii_case(b)).count();
        prefix.truncate(common);
    }
    prefix.join(" ")
}

/// Suggested preset name, e.g. "Anycubic PLA Basic".
pub fn suggested_name(db: &[Filament], f: &Filament) -> String {
    let line = line_name(db, f);
    [nice_vendor(&f.manufacturer), f.material.clone(), line]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<Filament> {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/spoolman/anycubic_pla.json");
        parse(&std::fs::read_to_string(p).unwrap()).unwrap()
    }

    #[test]
    fn finds_anycubic_basic_black() {
        let db = sample();
        let hits = search(&db, "anycubic basic black", 50);
        let f = hits.iter().find(|f| f.name == "Basic Black").unwrap();
        assert_eq!(f.material, "PLA");
        assert_eq!(f.extruder_temp, Some(210.0));
        assert_eq!(f.bed_temp, Some(60.0));
        assert_eq!(f.density, 1.24);
        assert_eq!(f.spool_weight, Some(127.0));
        assert_eq!(line_name(&db, f), "Basic");
        assert_eq!(suggested_name(&db, f), "Anycubic PLA Basic");
    }

    #[test]
    fn plain_colour_has_no_line() {
        let db = sample();
        let f = db.iter().find(|f| f.name == "Black" && f.material == "PLA").unwrap();
        assert_eq!(suggested_name(&db, f), "Anycubic PLA");
    }

    #[test]
    fn vendor_case() {
        assert_eq!(nice_vendor("ANYCUBIC"), "Anycubic");
        assert_eq!(nice_vendor("eSUN"), "eSUN");
        assert_eq!(nice_vendor("Polymaker"), "Polymaker");
    }
}
