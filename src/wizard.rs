//! "New filament" window: from SpoolmanDB, from scratch, or from a downloaded profile file.

use crate::cp_store::CpStore;
use crate::new_filament::{self, Draft};
use crate::spoolman::{self, Db};
use eframe::egui::{self, Color32, Sense, vec2};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

pub struct Create {
    pub draft: Draft,
    pub to_printer: bool,
    pub overwrite: bool,
}

#[derive(PartialEq, Clone, Copy)]
enum Source {
    Spoolman,
    System,
    Manual,
    File,
}


pub struct Wizard {
    source: Source,
    // SpoolmanDB
    db: Option<Arc<Db>>,
    loading: Option<Receiver<anyhow::Result<Db>>>,
    load_error: Option<String>,
    query: String,
    searched: String,
    results: Vec<usize>,
    picked: Option<usize>,
    // From scratch
    m_vendor: String,
    m_material: String,
    // From a system profile
    s_query: String,
    // From file
    f_path: String,
    downloads: Vec<PathBuf>,
    // The draft being edited
    draft: Option<Draft>,
    cost_on: bool,
    to_printer: bool,
    overwrite: bool,
    /// Set by the app each frame: the printer list can't be changed during a print.
    pub printing: bool,
    pub error: Option<String>,
    pub working: bool,
    cp_running: bool,
    slicer: crate::cp_store::Slicer,
    cp_checked: Instant,
    /// Screenshot mode: search for this and pick the first hit once SpoolmanDB has loaded.
    demo: Option<String>,
}

/// The smallest useful window: the list, some of the form, and the bottom part.
pub const MIN_SIZE: [f32; 2] = [620.0, 520.0];

impl Wizard {
    pub fn new() -> Self {
        let mut w = Self::empty();
        w.load(false);
        w
    }

    /// Without SpoolmanDB (which `new` fetches in the background).
    fn empty() -> Self {
        Wizard {
            source: Source::Spoolman,
            db: None,
            loading: None,
            load_error: None,
            query: String::new(),
            searched: String::new(),
            results: vec![],
            picked: None,
            m_vendor: String::new(),
            m_material: "PLA".into(),
            s_query: String::new(),
            f_path: String::new(),
            downloads: crate::import::recent_downloads(8),
            draft: None,
            cost_on: false,
            to_printer: true,
            overwrite: false,
            printing: false,
            error: None,
            working: false,
            cp_running: false,
            slicer: Default::default(),
            cp_checked: Instant::now(),
            demo: None,
        }
    }

    /// Screenshot mode: search for `query` and pick its first hit.
    pub fn demo(&mut self, query: &str) {
        self.demo = Some(query.to_string());
    }

    /// The demo search has been made and its first hit picked.
    pub fn demo_ready(&self) -> bool {
        self.demo.is_none() && self.draft.is_some()
    }

    fn load(&mut self, force: bool) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(spoolman::load(force));
        });
        self.loading = Some(rx);
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.loading {
            if let Ok(r) = rx.try_recv() {
                self.loading = None;
                match r {
                    Ok(db) => {
                        self.db = Some(Arc::new(db));
                        self.load_error = None;
                        self.searched.clear(); // re-run the search
                    }
                    Err(e) => self.load_error = Some(format!("{e:#}")),
                }
            }
        }
        if self.cp_checked.elapsed() > Duration::from_secs(1) {
            self.cp_running = crate::watch::slicer_running(self.slicer);
            self.cp_checked = Instant::now();
        }
    }

    fn set_draft(&mut self, r: anyhow::Result<Draft>) {
        match r {
            Ok(d) => {
                self.cost_on = d.cost.is_some();
                self.draft = Some(d);
                self.error = None;
            }
            Err(e) => {
                self.draft = None;
                self.error = Some(format!("{e:#}"));
            }
        }
    }

    /// Returns a request to create the preset when the user clicks Create.
    /// Draws the window's contents; the caller puts it in its own OS window.
    pub fn ui(&mut self, ui: &mut egui::Ui, store: &CpStore, printer: &str) -> Option<Create> {
        self.slicer = store.slicer;
        self.poll();
        ui.ctx().request_repaint_after(if self.loading.is_some() || self.working { Duration::from_millis(100) } else { Duration::from_secs(1) });
        // The bottom part gets its room first, so Create is visible whatever the window's height.
        let clicked = self.footer_ui(ui, store);
        {
            {
                ui.horizontal(|ui| {
                    for (s, label) in [(Source::Spoolman, "From SpoolmanDB"), (Source::System, "From a system profile"), (Source::Manual, "From scratch"), (Source::File, "From a profile file")] {
                        if ui.selectable_label(self.source == s, label).clicked() && self.source != s {
                            self.source = s;
                            self.draft = None;
                            self.picked = None;
                            self.error = None;
                        }
                    }
                });
                ui.separator();
                match self.source {
                    Source::Spoolman => self.spoolman_ui(ui, store, printer),
                    Source::System => self.system_ui(ui, store, printer),
                    Source::Manual => self.manual_ui(ui, store, printer),
                    Source::File => self.file_ui(ui, store, printer),
                }
                self.draft_ui(ui, store, printer);
            }
        }
        // Taken after the form is drawn: a field left by this very click has its value by now.
        let d = self.draft.as_ref().filter(|d| clicked && new_filament::validate(store, d).is_ok())?;
        self.error = None;
        Some(Create { draft: d.clone(), to_printer: self.to_printer && !self.printing, overwrite: self.overwrite })
    }

    fn spoolman_ui(&mut self, ui: &mut egui::Ui, store: &CpStore, printer: &str) {
        ui.horizontal(|ui| {
            ui.strong("Search");
            let r = ui.add(egui::TextEdit::singleline(&mut self.query).hint_text("e.g. anycubic basic black").desired_width(320.0));
            if self.draft.is_none() && self.picked.is_none() {
                r.request_focus();
            }
            if self.loading.is_some() {
                ui.spinner();
                ui.label("loading SpoolmanDB…");
            } else if let Some(db) = &self.db {
                ui.weak(format!("{} filaments{}", db.items.len(), if db.stale { " (offline: cached copy)" } else { "" }));
                if ui.small_button("update").on_hover_text("Download SpoolmanDB again").clicked() {
                    self.load(true);
                }
            }
        });
        if let Some(e) = &self.load_error {
            ui.colored_label(crate::theme::red(ui), e);
        }
        let Some(db) = self.db.clone() else { return };
        let demo = self.demo.take();
        if let Some(q) = &demo {
            self.query = q.clone();
        }
        if self.query != self.searched {
            self.searched = self.query.clone();
            self.results = spoolman::search_idx(&db.items, &self.query, 300);
        }
        let mut pick = None;
        // Fill the window while searching; give most of it to the form once a filament is picked.
        let h = if self.draft.is_some() { (ui.available_height() * 0.3).max(120.0) } else { ui.available_height() };
        egui::ScrollArea::vertical().id_salt("hits").max_height(h).auto_shrink([false, true]).show(ui, |ui| {
            if self.results.is_empty() && !self.query.trim().is_empty() {
                ui.weak("No matches. Try fewer words, or use \"From scratch\" / \"From a profile file\" for brands SpoolmanDB doesn't have.");
            }
            for &i in &self.results {
                let f = &db.items[i];
                ui.horizontal(|ui| {
                    swatch(ui, f.color().as_deref());
                    let label = format!(
                        "{} · {} · {}   {} °C · bed {} °C{}",
                        f.manufacturer,
                        f.name,
                        f.material,
                        f.extruder_temp.map(new_filament::fmt).unwrap_or("?".into()),
                        f.bed_temp.map(new_filament::fmt).unwrap_or("?".into()),
                        f.weight.map(|w| format!(" · {} g", new_filament::fmt(w))).unwrap_or_default()
                    );
                    if ui.selectable_label(self.picked == Some(i), label).clicked() {
                        pick = Some(i);
                    }
                });
            }
        });
        if demo.is_some() {
            pick = self.results.first().copied();
        }
        if let Some(i) = pick {
            self.picked = Some(i);
            let r = new_filament::from_spoolman(store, &db.items, &db.items[i], printer);
            self.set_draft(r);
        }
    }

    fn system_ui(&mut self, ui: &mut egui::Ui, store: &CpStore, printer: &str) {
        ui.label(format!(
            "For a filament nobody has data for: start from the closest of {}'s own presets for this printer (e.g. a Hyper PLA or a Generic PETG), and calibrate from there.",
            store.slicer.name()
        ));
        ui.horizontal(|ui| {
            ui.label("Brand");
            ui.add(egui::TextEdit::singleline(&mut self.m_vendor).hint_text("brand on the spool").desired_width(180.0));
            ui.label("Search");
            ui.add(egui::TextEdit::singleline(&mut self.s_query).hint_text("e.g. petg, hyper, silk").desired_width(200.0));
        });
        let words: Vec<String> = self.s_query.split_whitespace().map(str::to_lowercase).collect();
        let mut list: Vec<(&str, String, String)> = store
            .system_for_printer(printer)
            .filter(|p| !p.is_abstract())
            .map(|p| {
                let eff = store.resolve(p);
                let t = crate::cp_store::first_str(eff.get("filament_type")).unwrap_or_default();
                let temp = crate::cp_store::first_str(eff.get("nozzle_temperature")).unwrap_or_default();
                (p.name.as_str(), t, temp)
            })
            .filter(|(n, t, _)| {
                let hay = format!("{n} {t}").to_lowercase();
                words.iter().all(|w| hay.contains(w))
            })
            .collect();
        list.sort_by(|a, b| a.1.cmp(&b.1).then(a.0.cmp(b.0)));
        let no_brand = self.m_vendor.trim().is_empty();
        if no_brand {
            ui.colored_label(crate::theme::amber(ui), "Type the brand first (e.g. Copymaster3D); then click a preset below.");
        } else {
            ui.weak("Click the preset closest to your filament.");
        }
        let h = if self.draft.is_some() { (ui.available_height() * 0.3).max(120.0) } else { ui.available_height() };
        let mut pick = None;
        egui::ScrollArea::vertical().id_salt("sys").max_height(h).auto_shrink([false, true]).show(ui, |ui| {
            if list.is_empty() {
                ui.weak("No preset matches.");
            }
            for (name, t, temp) in &list {
                let label = format!("{t:<8} {name}   {temp} °C");
                if crate::ui_util::gated(ui, &[(no_brand, "Enter the brand first.")], egui::Button::new(label).frame(false)).clicked() {
                    pick = Some(name.to_string());
                }
            }
        });
        if let Some(parent) = pick {
            let r = new_filament::from_system(store, &self.m_vendor, &parent);
            self.set_draft(r);
        }
    }

    fn manual_ui(&mut self, ui: &mut egui::Ui, store: &CpStore, printer: &str) {
        ui.label("For brands SpoolmanDB doesn't have. Starts from the slicer's own preset for the material; you fill in the rest.");
        let mut start = false;
        ui.horizontal(|ui| {
            ui.label("Brand");
            ui.add(egui::TextEdit::singleline(&mut self.m_vendor).hint_text("brand on the spool").desired_width(180.0));
            ui.label("Material");
            egui::ComboBox::from_id_salt("material").selected_text(&self.m_material).show_ui(ui, |ui| {
                for m in new_filament::materials(store, printer) {
                    ui.selectable_value(&mut self.m_material, m.clone(), m);
                }
            });
            start = crate::ui_util::gated(ui, &[(self.m_vendor.trim().is_empty(), "Enter the manufacturer first.")], egui::Button::new("Start")).clicked();
        });
        if start {
            let r = new_filament::manual(store, &self.m_vendor, &self.m_material, printer);
            self.set_draft(r);
        }
    }

    fn file_ui(&mut self, ui: &mut egui::Ui, store: &CpStore, printer: &str) {
        ui.label("An OrcaSlicer, Bambu Studio or Creality Print filament profile (.json), e.g. from the Export button on 3dfilamentprofiles.com.");
        let mut load: Option<PathBuf> = None;
        ui.horizontal(|ui| {
            ui.label("File");
            ui.add(egui::TextEdit::singleline(&mut self.f_path).hint_text("/path/to/profile.json").desired_width(460.0));
            if crate::ui_util::gated(ui, &[(self.f_path.trim().is_empty(), "Enter the path of a profile file first.")], egui::Button::new("Load")).clicked() {
                load = Some(PathBuf::from(self.f_path.trim()));
            }
        });
        if !self.downloads.is_empty() {
            ui.weak("Recent .json files in Downloads:");
            for p in &self.downloads {
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                if ui.link(name).clicked() {
                    self.f_path = p.display().to_string();
                    load = Some(p.clone());
                }
            }
        }
        if ui.small_button("refresh list").clicked() {
            self.downloads = crate::import::recent_downloads(8);
        }
        if let Some(p) = load {
            let r = crate::import::from_file(store, &p, printer);
            self.set_draft(r);
        }
    }

    /// The form for the picked filament; it scrolls when the window is too low for it.
    fn draft_ui(&mut self, ui: &mut egui::Ui, store: &CpStore, printer: &str) {
        let Some(d) = &mut self.draft else {
            if let Some(e) = &self.error {
                ui.colored_label(crate::theme::red(ui), e);
            }
            return;
        };
        ui.separator();
        egui::ScrollArea::vertical().id_salt("draft").show(ui, |ui| {
            egui::Grid::new("draft").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
                ui.label("Preset name");
                ui.add(egui::TextEdit::singleline(&mut d.name).desired_width(320.0));
                ui.end_row();
                ui.label("Vendor");
                ui.add(egui::TextEdit::singleline(&mut d.vendor).desired_width(200.0));
                ui.end_row();
                ui.label("Based on");
                egui::ComboBox::from_id_salt("parent").selected_text(&d.parent).width(320.0).show_ui(ui, |ui| {
                    for p in new_filament::parents_for(store, &d.material, printer) {
                        ui.selectable_value(&mut d.parent, p.name.clone(), &p.name);
                    }
                });
                ui.end_row();
                ui.label("Colour");
                ui.horizontal(|ui| {
                    let mut rgb = parse_hex(&d.color).unwrap_or([128, 128, 128]);
                    if egui::color_picker::color_edit_button_srgb(ui, &mut rgb).changed() {
                        d.color = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
                    }
                    ui.add(egui::TextEdit::singleline(&mut d.color).desired_width(80.0));
                });
                ui.end_row();
                ui.label("Nozzle °C");
                ui.horizontal(|ui| {
                    ui.add(crate::ui_util::dv(&mut d.nozzle).range(150.0..=350.0));
                    ui.label("first layer");
                    ui.add(crate::ui_util::dv(&mut d.first_layer).range(150.0..=350.0));
                    ui.label("range");
                    ui.add(crate::ui_util::dv(&mut d.range_low).range(150.0..=350.0));
                    ui.label("–");
                    ui.add(crate::ui_util::dv(&mut d.range_high).range(150.0..=350.0));
                });
                ui.end_row();
                ui.label("Bed °C");
                ui.add(crate::ui_util::dv(&mut d.bed).range(0.0..=130.0))
                    .on_hover_text("Set for the textured and the smooth (hot) plate, first and other layers");
                ui.end_row();
                ui.label("Density g/cm³");
                ui.add(crate::ui_util::dv(&mut d.density).range(0.5..=3.0).speed(0.01).max_decimals(2));
                ui.end_row();
                ui.label("Price per kg");
                ui.horizontal(|ui| {
                    ui.checkbox(&mut self.cost_on, "");
                    if self.cost_on {
                        let c = d.cost.get_or_insert(0.0);
                        ui.add(crate::ui_util::dv(c).range(0.0..=10000.0));
                    } else {
                        d.cost = None;
                        ui.weak("keep the parent's");
                    }
                });
                ui.end_row();
                optional(ui, "Flow ratio", &mut d.flow_ratio, 0.95, 0.005, 0.5..=1.5);
                optional(ui, "Pressure advance", &mut d.pressure_advance, 0.04, 0.001, 0.0..=1.0);
                optional(ui, "Max volumetric mm³/s", &mut d.max_volumetric, 12.0, 0.5, 1.0..=100.0);
                ui.label("Notes");
                ui.small(&d.notes);
                ui.end_row();
            });
            ui.small("Speeds, fans, retraction and g-code come from the preset it's based on.");
        });
    }

    /// Options, warnings and the Create button, fixed to the bottom of the window.
    /// Returns true when Create was clicked.
    fn footer_ui(&mut self, ui: &mut egui::Ui, store: &CpStore) -> bool {
        let Some(d) = &self.draft else { return false };
        let mut clicked = false;
        let frame = egui::Frame::new().inner_margin(egui::Margin { top: 8, ..Default::default() });
        egui::Panel::bottom("new-filament-footer").frame(frame).show(ui, |ui| {
            let mut to_printer = self.to_printer && !self.printing;
            if crate::ui_util::gated(ui, &[(self.printing, "The printer is printing; update its list after the print (Actions ▾ → Update).")], egui::Checkbox::new(&mut to_printer, "Also add it to the printer's filament list"))
                .on_hover_text("Over SSH. The touchscreen restarts for about half a minute.")
                .changed()
            {
                self.to_printer = to_printer;
            }
            ui.checkbox(&mut self.overwrite, "Replace a preset with the same name (backed up first)");

            let valid = new_filament::validate(store, d);
            if let Err(e) = &valid {
                ui.colored_label(crate::theme::amber(ui), e.to_string());
            }
            if self.cp_running {
                ui.colored_label(
                    crate::theme::amber(ui),
                    format!(
                        "{0} is running: that's fine, but it only shows the new preset after a restart. \
                         If you replace a preset, don't save that preset in {0} before restarting it.",
                        self.slicer.name()
                    ),
                );
            }
            if let Some(e) = &self.error {
                ui.colored_label(crate::theme::red(ui), e);
            }
            ui.horizontal(|ui| {
                let invalid = valid.as_ref().err().map(|e| format!("{e:#}"));
                let blocked = [(self.working, "Creating…"), (invalid.is_some(), invalid.as_deref().unwrap_or(""))];
                if crate::ui_util::gated(ui, &blocked, crate::theme::primary(ui, "Create preset")).clicked() {
                    clicked = true;
                }
                if self.working {
                    ui.spinner();
                    ui.label(if self.to_printer { "writing preset and updating the printer…" } else { "writing preset…" });
                }
            });
        });
        clicked
    }
}

/// A row with a checkbox: unticked keeps the parent's value.
fn optional(ui: &mut egui::Ui, label: &str, v: &mut Option<f64>, default: f64, speed: f64, range: std::ops::RangeInclusive<f64>) {
    ui.label(label);
    ui.horizontal(|ui| {
        let mut on = v.is_some();
        if ui.checkbox(&mut on, "").changed() {
            *v = if on { Some(default) } else { None };
        }
        match v {
            Some(x) => {
                ui.add(crate::ui_util::dv(x).range(range).speed(speed).max_decimals(3));
            }
            None => {
                ui.weak("keep the parent's until you calibrate");
            }
        }
    });
    ui.end_row();
}

fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([b(0)?, b(2)?, b(4)?])
}

fn swatch(ui: &mut egui::Ui, hex: Option<&str>) {
    let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
    if let Some(c) = hex.and_then(parse_hex) {
        ui.painter().rect_filled(rect, 3.0, Color32::from_rgb(c[0], c[1], c[2]));
    }
    ui.painter().rect_stroke(rect, 3.0, ui.visuals().widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    const PRINTER: &str = "Creality K2 Pro 0.4 nozzle";

    /// Draws the window at `size` with every warning showing; returns where the Create button is.
    fn create_button(size: egui::Vec2) -> egui::Rect {
        let store = CpStore::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cp")).unwrap();
        let mut w = Wizard::empty();
        let list = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/spoolman/anycubic_pla.json");
        let items = spoolman::parse(&std::fs::read_to_string(list).unwrap()).unwrap();
        w.db = Some(Arc::new(spoolman::Db { items, fetched: std::time::SystemTime::now(), stale: false }));
        w.query = "anycubic".into();
        w.set_draft(new_filament::manual(&store, "Testbrand", "PLA", PRINTER));
        assert!(w.draft.is_some(), "{:?}", w.error);
        w.error = Some("The preset could not be written: no space left on the disk".into());
        let ctx = egui::Context::default();
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size);
        let mut found = None;
        // A few frames: panels take their final height from the frame before.
        for _ in 0..4 {
            w.cp_running = true;
            w.cp_checked = Instant::now();
            let mut out = ctx.run_ui(egui::RawInput { screen_rect: Some(screen), ..Default::default() }, |ui| {
                w.ui(ui, &store, PRINTER);
            });
            out.textures_delta.clear();
            found = out.shapes.iter().find_map(|c| match &c.shape {
                egui::Shape::Text(t) if t.galley.text() == "Create preset" => {
                    let r = t.visual_bounding_rect();
                    assert!(c.clip_rect.contains_rect(r), "cut off at {size}: {r} in {}", c.clip_rect);
                    Some(r)
                }
                _ => None,
            });
        }
        found.expect("no Create button drawn")
    }

    #[test]
    fn create_button_is_visible_at_any_window_height() {
        for size in [vec2(860.0, 820.0), vec2(720.0, 640.0), vec2(MIN_SIZE[0], MIN_SIZE[1])] {
            let r = create_button(size);
            assert!(r.max.y <= size.y && r.min.y > size.y - 60.0, "at {size}: {r}");
        }
    }
}
