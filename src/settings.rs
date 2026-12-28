//! User settings in `~/.config/filament-manager/settings.json`.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Settings {
    /// Printer address (name or IP). `K2_HOST` overrides it.
    #[serde(default)]
    pub host: String,
    /// Creality Print printer preset, e.g. "Creality K2 Pro 0.4 nozzle". Empty = the one selected in Creality Print.
    #[serde(default)]
    pub machine: String,
    /// Also list the user's Creality cloud presets (unofficial API, uses Creality Print's login).
    #[serde(default)]
    pub compare_cloud: bool,
    /// Which slicer's presets to manage.
    #[serde(default)]
    pub slicer: crate::cp_store::Slicer,
    /// Don't ask GitHub for a newer release at startup.
    #[serde(default)]
    pub skip_update_check: bool,
    /// Add filaments to the printer's list as Generic instead of under their own brand.
    #[serde(default)]
    pub generic_brand_only: bool,
    /// Dark, light, or the desktop's choice.
    #[serde(default)]
    pub look: crate::theme::Look,
    /// Width of the details panel on the right, as last set by dragging it.
    #[serde(default)]
    pub detail_width: Option<f32>,
    /// Folder for the spool inventory and calibration log, shared between computers (NAS share,
    /// Dropbox, ...). Empty = the app's own data folder.
    #[serde(default)]
    pub data_folder: String,
    /// Don't show the note that Creality Print's "Sync user presets" is off.
    #[serde(default)]
    pub hide_sync_off_note: bool,
    /// Don't show the note that both the shared folder and Creality Print's cloud sync move
    /// filaments between computers.
    #[serde(default)]
    pub hide_both_sync_note: bool,
    /// Don't show the note about OrcaSlicer filaments its CFS sync can't pick.
    #[serde(default)]
    pub hide_standalone_note: bool,
}

fn path() -> Option<std::path::PathBuf> {
    let d = directories::ProjectDirs::from("", "", "filament-manager")?;
    Some(d.config_dir().join("settings.json"))
}

impl Settings {
    pub fn load() -> Self {
        let mut s: Settings = path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        if let Ok(h) = std::env::var("K2_HOST") {
            if !h.is_empty() {
                s.host = h;
            }
        }
        s
    }

    pub fn save(&self) {
        if let Some(p) = path() {
            let _ = std::fs::create_dir_all(p.parent().unwrap());
            let _ = std::fs::write(p, serde_json::to_string_pretty(self).unwrap_or_default());
        }
    }
}
