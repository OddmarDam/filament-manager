//! The "About" window: version, links, licence and the app's own folders.

use crate::updater::CURRENT;
use eframe::egui::{self, RichText};
use std::path::PathBuf;

const REPO_URL: &str = "https://github.com/OddmarDam/filament-manager";

/// Where the app keeps its settings (config) and its backups, spools and calibrations (data).
fn folders() -> Vec<(&'static str, PathBuf)> {
    let Some(d) = directories::ProjectDirs::from("", "", "filament-manager") else { return vec![] };
    vec![
        ("Settings and printer key", d.config_dir().to_path_buf()),
        ("Backups, spools and calibrations", d.data_dir().to_path_buf()),
    ]
}

/// Opens a folder in the file manager.
fn open_folder(path: &std::path::Path) {
    let _ = std::fs::create_dir_all(path);
    #[cfg(windows)]
    let cmd = "explorer";
    #[cfg(not(windows))]
    let cmd = "xdg-open";
    let _ = std::process::Command::new(cmd).arg(path).spawn();
}

/// The app icon as a texture, decoded once and kept in egui's memory.
fn icon(ctx: &egui::Context) -> Option<egui::TextureHandle> {
    let id = egui::Id::unique("about-icon");
    if let Some(t) = ctx.data(|d| d.get_temp::<egui::TextureHandle>(id)) {
        return Some(t);
    }
    let png = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-64.png")).ok()?;
    let image = egui::ColorImage::from_rgba_unmultiplied([png.width as usize, png.height as usize], &png.rgba);
    let tex = ctx.load_texture("about-icon", image, egui::TextureOptions::LINEAR);
    ctx.data_mut(|d| d.insert_temp(id, tex.clone()));
    Some(tex)
}

/// Draws the window while `open`. Returns true when "Check for updates…" was pressed.
pub fn show(ctx: &egui::Context, open: &mut bool, update: Option<&str>) -> bool {
    let mut check = false;
    egui::Window::new("About Filament Manager").open(open).collapsible(false).resizable(false).default_width(460.0).show(ctx, |ui| {
        ui.horizontal(|ui| {
            if let Some(tex) = icon(ctx) {
                ui.add(egui::Image::new(&tex).fit_to_exact_size(egui::vec2(48.0, 48.0)));
            }
            ui.vertical(|ui| {
                ui.label(RichText::new("Filament Manager").strong().size(18.0));
                ui.label(format!("Version {CURRENT}"));
            });
        });
        ui.add_space(4.0);
        ui.label(env!("CARGO_PKG_DESCRIPTION"));
        ui.weak("Unofficial: not made by or affiliated with Creality.");
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            match update {
                Some(v) => ui.label(RichText::new(format!("{v} is available.")).strong()),
                None => ui.label("Updates:"),
            };
            if ui.button("Check for updates…").clicked() {
                check = true;
            }
        });
        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.hyperlink_to("Project page", REPO_URL);
            ui.label("·");
            ui.hyperlink_to("Report a problem", format!("{REPO_URL}/issues"));
            ui.label("·");
            ui.hyperlink_to("All releases", format!("{REPO_URL}/releases"));
        });
        ui.label("Licence: MIT or Apache-2.0, at your choice.");
        ui.separator();
        ui.label(RichText::new("The app's files").strong());
        egui::Grid::new("about-folders").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
            for (what, path) in folders() {
                ui.vertical(|ui| {
                    ui.label(what);
                    ui.small(path.display().to_string());
                });
                if ui.small_button("Open").clicked() {
                    open_folder(&path);
                }
                ui.end_row();
            }
        });
        ui.weak("Slicer presets stay in the slicer's own folders; the app backs them up before changing them.");
    });
    check
}
