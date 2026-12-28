//! Timestamped backups under `~/.local/share/filament-manager/backups/`.

use anyhow::{Result, anyhow};
use std::path::{Path, PathBuf};

/// The folder the backups go in.
pub fn root() -> Result<PathBuf> {
    let d = directories::ProjectDirs::from("", "", "filament-manager").ok_or_else(|| anyhow!("no data dir"))?;
    Ok(d.data_dir().join("backups"))
}

/// `root`, except in tests: their made-up presets go in a temporary folder. The tests that change the
/// real printer (ignored unless asked for) still keep its list with the real backups.
fn root_for(label: &str) -> Result<PathBuf> {
    if cfg!(test) && label != "printer-db" {
        return Ok(std::env::temp_dir().join("fm-test-backups"));
    }
    root()
}

pub fn new_dir(label: &str) -> Result<PathBuf> {
    let dir = root_for(label)?.join(format!("{}-{label}", chrono::Local::now().format("%Y%m%d-%H%M%S")));
    std::fs::create_dir_all(&dir)?;
    Ok(dir)
}

/// Copy the files that exist into a new backup folder; returns the folder.
pub fn copy_files(paths: &[PathBuf], label: &str) -> Result<PathBuf> {
    let dir = new_dir(label)?;
    for p in paths.iter().filter(|p| p.exists()) {
        std::fs::copy(p, dir.join(p.file_name().unwrap()))?;
    }
    Ok(dir)
}

pub fn write_text(dir: &Path, name: &str, text: &str) -> Result<()> {
    std::fs::write(dir.join(name), text)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn tests_stay_out_of_the_real_backups() {
        let d = super::new_dir("preset-edit").unwrap();
        assert!(!d.starts_with(super::root().unwrap()), "{}", d.display());
        assert!(super::root_for("printer-db").unwrap() == super::root().unwrap());
    }
}
