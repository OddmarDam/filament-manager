//! Timestamped backups under `~/.local/share/filament-manager/backups/`.

use anyhow::{Result, anyhow};
use std::path::{Path, PathBuf};

/// The folder the backups go in.
pub fn root() -> Result<PathBuf> {
    let d = directories::ProjectDirs::from("", "", "filament-manager").ok_or_else(|| anyhow!("no data dir"))?;
    Ok(d.data_dir().join("backups"))
}

pub fn new_dir(label: &str) -> Result<PathBuf> {
    let dir = root()?.join(format!("{}-{label}", chrono::Local::now().format("%Y%m%d-%H%M%S")));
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
