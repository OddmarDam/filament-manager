//! Screenshot mode's script (see `crate::demo`): opens each view in turn, waits for it to settle,
//! captures its window and saves a PNG.

use super::App;
use crate::demo::SHOWN;
use eframe::egui::{self, ColorImage, Rect, ViewportCommand, ViewportId};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

#[derive(Clone, Copy, PartialEq)]
enum Shot {
    Main,
    Menu,
    Rename,
    Slot,
    NewFilament,
    Calibrate,
    Spools,
    Settings,
}

const SHOTS: [(&str, Shot); 8] = [
    ("main", Shot::Main),
    ("menu", Shot::Menu),
    ("rename", Shot::Rename),
    ("slot", Shot::Slot),
    ("new-filament", Shot::NewFilament),
    ("calibrate", Shot::Calibrate),
    ("spools", Shot::Spools),
    ("settings", Shot::Settings),
];

/// Frames to let a view settle (layout, fonts, background loads) before capturing it.
const SETTLE: u32 = 40;
const GIVE_UP: u32 = 1200;

/// Where a view draws the part worth cropping to, recorded while drawing.
pub fn crop_id() -> egui::Id {
    egui::Id::NULL.with("screenshot-crop")
}

pub struct Shots {
    dir: PathBuf,
    step: usize,
    frames: u32,
    set_up: bool,
    rx: Option<Receiver<Arc<ColorImage>>>,
    pub saved: Vec<PathBuf>,
}

impl Shots {
    pub fn new(dir: PathBuf) -> Self {
        Shots { dir, step: 0, frames: 0, set_up: false, rx: None, saved: vec![] }
    }
}

impl App {
    /// One step of the script; called at the end of every frame in screenshot mode.
    pub(super) fn drive_shots(&mut self, ctx: &egui::Context) {
        let Some(mut s) = self.shots.take() else { return };
        ctx.request_repaint();
        if self.data.is_none() || self.rx.is_some() {
            self.shots = Some(s);
            return;
        }
        let Some(&(name, shot)) = SHOTS.get(s.step) else {
            for p in &s.saved {
                println!("saved {}", p.display());
            }
            crate::demo::cleanup();
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        };
        if !s.set_up {
            self.shot_setup(ctx, shot);
            s.set_up = true;
            s.frames = 0;
        }
        s.frames += 1;
        let ready = match shot {
            Shot::NewFilament => self.wizard.as_ref().is_some_and(|w| w.demo_ready()),
            _ => true,
        };
        if let Some(vp) = window(shot) {
            if let Some(r) = ctx.memory(|m| m.area_rect(egui::Id::unique(vp))) {
                ctx.data_mut(|m| m.insert_temp(crop_id(), r));
            }
        }
        if shot == Shot::Settings {
            if let Some(r) = ctx.memory(|m| m.area_rect(crate::settings_ui::window_id())) {
                ctx.data_mut(|m| m.insert_temp(crop_id(), r));
            }
        }
        if shot == Shot::Slot {
            if let Some(r) = ctx.memory(|m| m.area_rect(super::slot_window_id())) {
                ctx.data_mut(|m| m.insert_temp(crop_id(), r));
            }
        }
        if s.rx.is_none() && ready && s.frames > SETTLE {
            let (tx, rx) = channel();
            let cb = egui::ScreenshotCallback::new(move |img| {
                let _ = tx.send(img);
            });
            ctx.send_viewport_cmd(ViewportCommand::Screenshot(cb));
            s.rx = Some(rx);
        }
        let got = s.rx.as_ref().and_then(|rx| rx.try_recv().ok());
        if let Some(img) = got {
            let crop = (shot != Shot::Main).then(|| ctx.data(|m| m.get_temp::<Rect>(crop_id()))).flatten();
            let margin = if window(shot).is_some() { 0.0 } else { 16.0 };
            match save(&img, crop, margin, ctx.pixels_per_point(), &s.dir.join(format!("{name}.png"))) {
                Ok(p) => s.saved.push(p),
                Err(e) => eprintln!("screenshot {name}: {e:#}"),
            }
            self.shot_teardown(ctx);
            s.step += 1;
            s.set_up = false;
            s.rx = None;
        } else if s.frames > GIVE_UP {
            eprintln!("screenshot {name}: the view never got ready; skipped");
            self.shot_teardown(ctx);
            s.step += 1;
            s.set_up = false;
            s.rx = None;
        }
        self.shots = Some(s);
    }

    fn shot_setup(&mut self, ctx: &egui::Context, shot: Shot) {
        if let Some(d) = &self.data {
            self.selected = d.rows.iter().position(|r| r.name == SHOWN);
        }
        ctx.data_mut(|m| m.remove::<Rect>(crop_id()));
        match shot {
            Shot::Main => {}
            Shot::Menu => self.shot_menu = Some(SHOWN.to_string()),
            Shot::Rename => {
                let id = super::actions::ask_id("confirm-rename", SHOWN);
                ctx.data_mut(|m| {
                    m.insert_temp(id, true);
                    m.insert_temp(id.with("text"), format!("{SHOWN} (matte)"));
                });
            }
            Shot::Slot => {
                // A filament that isn't on the printer's list yet.
                if let Some(d) = &self.data {
                    let slot = d.printer.as_ref().and_then(|p| p.slots.iter().find(|s| s.slot == 3 && !s.external)).cloned();
                    if let Some(slot) = slot {
                        let mut ed = super::Editor::new(slot);
                        ed.preset = Some("Elegoo PLA Silk Gold".into());
                        ed.color = [0xd4, 0xaf, 0x37];
                        ed.hex = super::to_hex(ed.color);
                        super::recompute(&mut ed, d);
                        self.editor = Some(ed);
                    }
                }
            }
            Shot::NewFilament => {
                let mut w = crate::wizard::Wizard::new();
                w.demo("prusament galaxy petg");
                self.wizard = Some(w);
            }
            Shot::Calibrate => self.calib = Some(crate::cal_ui::Helper::new(SHOWN)),
            Shot::Spools => self.spools = Some(crate::ui_extra::Spools::new()),
            Shot::Settings => self.settings_win = Some(Default::default()),
        }
    }

    fn shot_teardown(&mut self, ctx: &egui::Context) {
        self.shot_menu = None;
        ctx.data_mut(|m| m.insert_temp(super::actions::ask_id("confirm-rename", SHOWN), false));
        egui::Popup::close_all(ctx);
        self.editor = None;
        self.wizard = None;
        self.calib = None;
        self.spools = None;
        self.settings_win = None;
    }
}

/// The separate window a shot shows (drawn inside the main one in screenshot mode).
fn window(shot: Shot) -> Option<ViewportId> {
    match shot {
        Shot::NewFilament => Some(ViewportId::from_hash_of("new-filament")),
        Shot::Calibrate => Some(ViewportId::from_hash_of("calibrate")),
        Shot::Spools => Some(ViewportId::from_hash_of("spools")),
        _ => None,
    }
}

/// Write the capture as PNG, cut to `crop` (in points, plus `margin`) if given.
fn save(img: &ColorImage, crop: Option<Rect>, margin: f32, ppp: f32, path: &std::path::Path) -> anyhow::Result<PathBuf> {
    let [w, h] = img.size;
    let raw: Vec<u8> = img.pixels.iter().flat_map(|c| c.to_array()).collect();
    let full = image::RgbaImage::from_raw(w as u32, h as u32, raw).ok_or_else(|| anyhow::anyhow!("bad capture size"))?;
    let out = match crop {
        Some(r) => {
            let r = r.expand(margin);
            let x0 = ((r.min.x * ppp).max(0.0) as u32).min(w as u32 - 1);
            let y0 = ((r.min.y * ppp).max(0.0) as u32).min(h as u32 - 1);
            let x1 = ((r.max.x * ppp) as u32).clamp(x0 + 1, w as u32);
            let y1 = ((r.max.y * ppp) as u32).clamp(y0 + 1, h as u32);
            image::imageops::crop_imm(&full, x0, y0, x1 - x0, y1 - y0).to_image()
        }
        None => full,
    };
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    out.save(path)?;
    Ok(path.to_path_buf())
}
