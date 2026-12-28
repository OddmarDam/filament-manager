use crate::cloud::{self, CloudItem};
use crate::cp_store::{self, CpStore, Origin, Slicer};
use crate::model::{self, Inputs, Row, Severity};
use crate::printer::{self, PrinterSnapshot, Slot, SlotWrite};
use crate::slot_edit::{self, Binding};
use crate::wizard::Wizard;
use crate::calibrate::Calibrate;
use crate::ui_extra::{Spools, Tidy, TidyRequest};
use crate::inventory::Inventory;
use eframe::egui::{self, Color32, RichText, Sense, vec2};
use crate::theme;
use crate::ui_util::{BUSY, PRINTING, gated};
use std::sync::mpsc::{Receiver, channel};

mod get;
mod actions;
mod shots;
use actions::{act_menu, take_job};

pub struct Loaded {
    pub store: CpStore,
    pub cloud: Option<Vec<CloudItem>>,
    pub printer: Option<PrinterSnapshot>,
    pub rows: Vec<Row>,
    /// The colour of each row's filament.
    pub colors: Vec<Option<Color32>>,
    /// The slicer's user preset folders, and their files' change times when last compared.
    pub watch_dirs: Vec<std::path::PathBuf>,
    pub seen: crate::watch::Snapshot,
}

struct LoadResult {
    store: anyhow::Result<CpStore>,
    cloud: Option<anyhow::Result<Vec<CloudItem>>>,
    printer: anyhow::Result<PrinterSnapshot>,
    /// Filaments synced with the shared folder before loading (None: no shared folder).
    sync: anyhow::Result<Option<crate::preset_sync::Report>>,
}

pub struct App {
    host: String,
    settings: crate::settings::Settings,
    data: Option<Loaded>,
    errors: Vec<String>,
    rx: Option<Receiver<LoadResult>>,
    selected: Option<usize>,
    filter: String,
    only_issues: bool,
    editor: Option<Editor>,
    write_rx: Option<Receiver<Result<(Slot, std::path::PathBuf), String>>>,
    /// The slot change under way also puts the filament on the printer's list first.
    adding: bool,
    notice: Option<String>,
    /// Why the last job failed, until dismissed or the next one starts. (`errors` is about the
    /// last refresh, and a refresh follows every job.)
    job_error: Option<String>,
    wizard: Option<Wizard>,
    wizard_rx: Option<Receiver<Result<String, String>>>,
    job_rx: Option<Receiver<Result<String, String>>>,
    cal: Option<Calibrate>,
    compare: Option<crate::compare::Compare>,
    tidy: Option<Tidy>,
    get: Option<get::GetWin>,
    spools: Option<Spools>,
    inventory: Inventory,
    /// Spool id and location to record once the slot write succeeds.
    pending_load: Option<(u32, String)>,
    calib: Option<crate::cal_ui::Helper>,
    access: Option<crate::access::Access>,
    updater: crate::updater::Updater,
    about: bool,
    settings_win: Option<crate::settings_ui::SettingsWin>,
    /// Live print state: polled from Moonraker so printer actions unlock when a print ends.
    state_rx: Option<Receiver<(String, anyhow::Result<crate::printer::PrintStatus>)>>,
    state_at: std::time::Instant,
    /// Presets the slicer changed on disk since the last load.
    ext: Vec<crate::watch::Change>,
    /// The printer the slicer is set to, if known, and the one the user hid the warning for.
    slicer_machine: Option<String>,
    hidden_machine: Option<String>,
    show_ext: bool,
    /// The preset selected in the "Changed in …" window.
    ext_sel: usize,
    watch_at: std::time::Instant,
    /// Whether the chosen slicer is running (checked in the background every 2 s).
    slicer_open: bool,
    /// The app changed this slicer's presets while it was open: it shows them after a restart.
    restart_needed: bool,
    running_rx: Option<Receiver<bool>>,
    /// The last filament sync with the shared folder.
    sync: Option<crate::preset_sync::Report>,
    /// What it did, until dismissed.
    sync_msg: Option<String>,
    /// The shared preset files as of the last sync: a change means another computer saved some.
    presets_seen: Option<crate::shared::PresetsStamp>,
    show_conflicts: bool,
    conflict_sel: usize,
    /// The slicer saved filaments: send them to the shared folder once its folder is quiet.
    send_pending: bool,
    send_rx: Option<Receiver<anyhow::Result<Option<crate::preset_sync::Report>>>>,
    /// Select this filament once the list has loaded again (e.g. after a rename).
    select_after: Option<String>,
    /// Screenshot mode's script, and the row whose menu it shows.
    shots: Option<shots::Shots>,
    shot_menu: Option<String>,
}

/// Background work started from the detail panel.
pub enum Job {
    Push(String),
    /// Delete a local preset; `cloud` is its cloud id when the cloud copy goes too.
    /// `printer`: its entries on the printer's list, removed too (empty: leave the printer alone).
    Delete { name: String, printer: Vec<String>, cloud: Option<String> },
    /// Rename a local preset. `printer`: its entries on the printer's list, renamed too (empty:
    /// leave the printer alone). `cloud`: delete the old cloud copy.
    Rename { old: String, new: String, printer: Vec<String>, cloud: bool },
    /// Delete a preset that is only in the cloud (no local file).
    DeleteCloud(String),
    /// Opens the "Edit values" window (no background work).
    Edit(String),
    /// Opens the SpoolmanDB comparison for this preset.
    Compare(String),
    /// Opens the calibration helper for this preset.
    Calibrate(String),
    Save(crate::calibrate::Save),
    Tidy(TidyRequest),
    /// Copy a user preset to the other slicer.
    Copy(String),
    /// Copy these user presets from the other slicer into this one.
    Get(Vec<String>),
    /// Give these OrcaSlicer presets their own id, so its CFS sync can pick them.
    Standalone(Vec<String>),
    /// Clean the printer's filament list in one write: remove these filaments, keep one copy of those.
    CleanPrinter { remove: Vec<String>, dedupe: Vec<String> },
    /// Settle a filament changed both here and on another computer.
    Resolve { rel: String, keep_here: bool },
    /// Put back filaments this app added that the printer's list lost (firmware update).
    Restore(Vec<crate::printer_record::Added>),
}

/// State of the slot editor window.
struct Editor {
    slot: Slot,
    filter: String,
    preset: Option<String>,
    color: [u8; 3],
    hex: String,
    draft: Option<SlotWrite>,
    binding: Option<Binding>,
    error: Option<String>,
}

impl Editor {
    fn new(slot: Slot) -> Self {
        let color = parse_hex(&slot.color).unwrap_or([0, 0, 0]);
        Editor {
            hex: to_hex(color),
            color,
            slot,
            filter: String::new(),
            preset: None,
            draft: None,
            binding: None,
            error: None,
        }
    }
}

fn parse_hex(s: &str) -> Option<[u8; 3]> {
    let h = s.trim().trim_start_matches('#');
    if h.len() != 6 {
        return None;
    }
    let b = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([b(0)?, b(2)?, b(4)?])
}

fn to_hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        if crate::demo::active() {
            // eframe can't capture separate windows: draw them inside the main one and crop.
            cc.egui_ctx.set_embed_viewports(true);
        }
        theme::install(&cc.egui_ctx);
        let mut app = App {
            host: String::new(),
            settings: crate::settings::Settings::load(),
            data: None,
            errors: vec![],
            rx: None,
            selected: None,
            filter: String::new(),
            only_issues: false,
            editor: None,
            write_rx: None,
            adding: false,
            notice: None,
            job_error: None,
            wizard: None,
            wizard_rx: None,
            job_rx: None,
            cal: None,
            compare: None,
            tidy: None,
            get: None,
            spools: None,
            inventory: Inventory::load().unwrap_or_default(),
            pending_load: None,
            calib: None,
            access: None,
            updater: crate::updater::Updater::new(false),
            about: false,
            settings_win: None,
            state_rx: None,
            state_at: std::time::Instant::now(),
            ext: Vec::new(),
            slicer_machine: None,
            hidden_machine: None,
            show_ext: false,
            ext_sel: 0,
            watch_at: std::time::Instant::now(),
            slicer_open: false,
            restart_needed: false,
            running_rx: None,
            sync: None,
            sync_msg: None,
            presets_seen: None,
            show_conflicts: false,
            conflict_sel: 0,
            send_pending: false,
            send_rx: None,
            select_after: None,
            shots: crate::demo::out_dir().map(shots::Shots::new),
            shot_menu: None,
        };
        app.updater = crate::updater::Updater::new(!app.settings.skip_update_check);
        app.host = app.settings.host.clone();
        app.settings.look.apply(&cc.egui_ctx);
        crate::printer_db::set_custom_brands(!app.settings.generic_brand_only);
        app.refresh();
        app
    }

    fn refresh(&mut self) {
        let (tx, rx) = channel();
        let host = self.host.clone();
        let slicer = self.settings.slicer;
        let use_cloud = self.settings.compare_cloud && slicer == cp_store::Slicer::CrealityPrint;
        std::thread::spawn(move || {
            let mut store = slicer.load();
            // Filaments from the shared folder first, so the list shows them.
            let sync = match &store {
                Ok(s) if crate::shared::folder().is_some() => crate::preset_sync::sync(s, crate::watch::slicer_running(slicer)),
                _ => Ok(None),
            };
            if sync.as_ref().is_ok_and(|r| r.as_ref().is_some_and(|r| r.changed_here())) {
                store = slicer.load();
            }
            let login = store.as_ref().ok().and_then(|s| s.login.clone()).filter(|_| use_cloud);
            let cloud_h = login.map(|l| std::thread::spawn(move || cloud::list(&l)));
            let printer = if host.trim().is_empty() {
                Err(anyhow::anyhow!("no printer address set; enter it in the Printer field"))
            } else {
                printer::fetch(&host)
            };
            let cloud = cloud_h.map(|h| h.join().unwrap_or_else(|_| Err(anyhow::anyhow!("cloud thread panicked"))));
            let _ = tx.send(LoadResult { store, cloud, printer, sync });
        });
        self.rx = Some(rx);
    }

    fn receive(&mut self) {
        let Some(rx) = &self.rx else { return };
        let Ok(res) = rx.try_recv() else { return };
        self.rx = None;
        self.errors.clear();
        let store = match res.store {
            Ok(s) => s,
            Err(e) => {
                self.errors.push(format!("{} config: {e:#}", self.settings.slicer.name()));
                return;
            }
        };
        self.sync = None;
        match res.sync {
            Err(e) => self.errors.push(format!("Sharing filaments: {e:#}")),
            Ok(None) => {}
            Ok(Some(r)) => {
                self.errors.extend(r.problems.iter().map(|p| format!("Sharing filaments: {p}")));
                if let Some(m) = r.summary(self.settings.slicer) {
                    self.sync_msg = Some(m);
                }
                if r.conflicts.is_empty() {
                    self.show_conflicts = false;
                }
                self.sync = Some(r);
            }
        }
        self.presets_seen = crate::shared::presets_stamp();
        let cloud = match res.cloud {
            Some(Ok(c)) => Some(c),
            Some(Err(e)) => {
                self.errors.push(format!("Cloud: {e:#}"));
                None
            }
            None => {
                if self.settings.compare_cloud && self.settings.slicer == cp_store::Slicer::CrealityPrint {
                    self.errors.push(format!(
                        "Cloud: no Creality Print login found in {} (Creality.conf or user_info.json). Log in to your Creality account in Creality Print, close it, then press Refresh.",
                        store.root.display()
                    ));
                }
                None
            }
        };
        let printer = match res.printer {
            Ok(p) => Some(p),
            Err(e) => {
                self.errors.push(format!("Printer {}: {e:#}", self.host));
                None
            }
        };
        if self.settings.machine.is_empty() {
            self.settings.machine = store.selected_machine.clone().unwrap_or_else(|| "Creality K2 Pro 0.4 nozzle".into());
        }
        let nozzle = self.nozzle();
        let rows = model::build(&Inputs { store: &store, cloud: cloud.as_deref(), printer: printer.as_ref(), nozzle: &nozzle });
        self.selected = self.select_after.take().and_then(|n| rows.iter().position(|r| r.name == n));
        self.ext.clear();
        let watch_dirs = crate::watch::dirs(&store);
        // An empty snapshot makes the first check compare the files with what was just loaded.
        let colors = rows.iter().map(|r| row_color(&store, printer.as_ref(), r)).collect();
        self.slicer_machine = store.machine_in_slicer();
        self.data = Some(Loaded { store, cloud, printer, rows, colors, watch_dirs, seen: Default::default() });
    }
}

impl App {
    /// The chosen printer preset, e.g. "Creality K2 Pro 0.4 nozzle".
    fn machine(&self) -> String {
        if self.settings.machine.is_empty() { "Creality K2 Pro 0.4 nozzle".into() } else { self.settings.machine.clone() }
    }
    fn nozzle(&self) -> String {
        model::nozzle_of(&self.machine()).unwrap_or_else(|| "0.4".into())
    }
}

fn hex_color(s: &str) -> Option<Color32> {
    Color32::from_hex(s).ok()
}

fn swatch(ui: &mut egui::Ui, c: Option<Color32>) {
    let (rect, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
    match c {
        Some(c) => {
            ui.painter().rect_filled(rect, 3.0, c);
            ui.painter().rect_stroke(rect, 3.0, ui.visuals().widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
        }
        None => {
            ui.painter().rect_stroke(rect, 3.0, ui.visuals().widgets.noninteractive.bg_stroke, egui::StrokeKind::Inside);
        }
    }
}

/// Round colour dot (squares looked like checkboxes).
fn dot(ui: &mut egui::Ui, c: Option<Color32>) {
    let (rect, _) = ui.allocate_exact_size(vec2(16.0, 16.0), Sense::hover());
    if let Some(c) = c {
        ui.painter().circle_filled(rect.center(), 7.0, c);
    }
    ui.painter().circle_stroke(rect.center(), 7.0, egui::Stroke::new(1.5, Color32::from_gray(150)));
}

/// Chain-link icon, drawn with the painter so it does not depend on a font having the glyph.
fn chain_icon(ui: &egui::Ui, m: egui::Pos2, c: Color32) {
    let st = egui::Stroke::new(1.8, c);
    for dx in [-2.5_f32, 2.5] {
        ui.painter().rect_stroke(egui::Rect::from_center_size(m + vec2(dx, 0.0), vec2(8.0, 6.0)), 3.0, st, egui::StrokeKind::Middle);
    }
}

/// Bracket in the left gutter joining the rows of slots that auto-refill can swap between: a tick
/// from each slot, a vertical line, and the chain icon in the middle of it.
fn refill_bracket(ui: &mut egui::Ui, x: f32, rows: &[(f32, String, Vec<usize>)], names: &[String]) {
    let c = theme::green(ui);
    let st = egui::Stroke::new(1.8, c);
    let bg = ui.visuals().panel_fill;
    let mut done: Vec<usize> = vec![];
    for (i, (_, _, group)) in rows.iter().enumerate() {
        if group.len() < 2 || done.contains(&i) {
            continue;
        }
        done.extend(group.iter().copied());
        let ys: Vec<f32> = group.iter().map(|&g| rows[g].0).collect();
        let (top, bot) = (ys.iter().cloned().fold(f32::MAX, f32::min), ys.iter().cloned().fold(f32::MIN, f32::max));
        let painter = ui.painter();
        painter.line_segment([egui::pos2(x, top), egui::pos2(x, bot)], st);
        for y in &ys {
            painter.line_segment([egui::pos2(x, *y), egui::pos2(x + 9.0, *y)], st);
            painter.circle_filled(egui::pos2(x + 9.0, *y), 2.2, c);
        }
        let mid = egui::pos2(x, (top + bot) / 2.0);
        painter.rect_filled(egui::Rect::from_center_size(mid, vec2(18.0, 12.0)), 3.0, bg);
        chain_icon(ui, mid, c);
        let list = group.iter().map(|&g| names[g].clone()).collect::<Vec<_>>().join(", ");
        let resp = ui.interact(egui::Rect::from_center_size(mid, vec2(18.0, 14.0)), ui.make_persistent_id(("refill", i)), Sense::hover());
        resp.on_hover_text(format!("Auto-refill group {list}: the printer switches between these slots when one runs out (same filament and colour)."));
    }
}

fn sev_color(ui: &egui::Ui, s: Severity) -> Color32 {
    match s {
        Severity::Stale => theme::red(ui),
        Severity::Warn => theme::amber(ui),
        Severity::Info => theme::blue(ui),
    }
}

fn yes(ui: &mut egui::Ui, b: bool) {
    if b {
        ui.colored_label(theme::green(ui), "✔");
    } else {
        ui.weak("–");
    }
}

/// The colour to show for a filament: its preset's, else that of the slot it's in.
fn row_color(store: &CpStore, printer: Option<&PrinterSnapshot>, r: &Row) -> Option<Color32> {
    r.local
        .and_then(|i| cp_store::first_str(store.resolve(&store.user[i]).get("default_filament_colour")))
        .and_then(|c| hex_color(&c))
        .or_else(|| hex_color(&model::slot_of(printer?, r.slots.first()?)?.color))
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.receive();
        self.poll_print_state(&ctx);
        self.poll_slicer_files(&ctx);
        let loading = self.rx.is_some();
        if loading {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        let mut top_job: Option<Job> = None;
        let frame = theme::bar(ui, egui::Margin::symmetric(12, 8));
        egui::Panel::top("top").frame(frame).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label("Slicer");
                let mut sl = self.settings.slicer;
                egui::ComboBox::from_id_salt("slicer").selected_text(sl.name()).width(110.0).show_ui(ui, |ui| {
                    for x in [cp_store::Slicer::CrealityPrint, cp_store::Slicer::Orca] {
                        ui.selectable_value(&mut sl, x, x.name());
                    }
                });
                if sl != self.settings.slicer && !loading {
                    self.settings.slicer = sl;
                    self.settings.save();
                    self.notice = None;
                    self.refresh();
                }
                ui.label("Printer");
                let r = ui.add(egui::TextEdit::singleline(&mut self.host).hint_text("name or IP").desired_width(140.0));
                if r.lost_focus() && self.host != self.settings.host {
                    self.settings.host = self.host.trim().to_string();
                    self.settings.save();
                    self.refresh();
                }
                let machines = self.data.as_ref().map(|d| d.store.machines.clone()).unwrap_or_default();
                let mut m = self.machine();
                egui::ComboBox::from_id_salt("machine").selected_text(&m).width(230.0).show_ui(ui, |ui| {
                    for name in machines.iter().filter(|n| n.contains("K2")).chain(machines.iter().filter(|n| !n.contains("K2"))) {
                        ui.selectable_value(&mut m, name.clone(), name);
                    }
                });
                if m != self.machine() {
                    self.settings.machine = m;
                    self.settings.save();
                    self.refresh();
                }
                if gated(ui, &[(loading, "Loading…")], egui::Button::new("⟳ Refresh")).clicked() {
                    self.refresh();
                }
                if loading {
                    ui.spinner();
                }
                ui.separator();
                let no_store = if loading { "Still loading…" } else { "The slicer's presets couldn't be read; see the error below the top bar." };
                let no_store = (self.data.is_none(), no_store);
                if gated(ui, &[(self.wizard.is_some(), "The New filament window is already open."), no_store], theme::primary(ui, "＋ New filament")).on_hover_text(format!("Create a {} preset from SpoolmanDB", self.settings.slicer.name())).clicked() {
                    self.notice = None;
                    self.wizard = Some(Wizard::new());
                }
                if gated(ui, &[(self.calib.is_some(), "The calibration window is already open."), no_store], egui::Button::new("Calibrate…")).on_hover_text(format!("Step-by-step filament calibration with {}'s test prints", self.settings.slicer.name())).clicked() {
                    let first = self
                        .data
                        .as_ref()
                        .and_then(|d| {
                            let sel = self.selected.and_then(|i| d.rows.get(i)).and_then(|r| r.local).map(|l| d_name(d, l));
                            sel.or_else(|| d.store.user.first().map(|p| p.name.clone()))
                        })
                        .unwrap_or_default();
                    self.calib = Some(crate::cal_ui::Helper::new(&first));
                }
                if gated(ui, &[(self.spools.is_some(), "The Spools window is already open."), no_store], egui::Button::new("Spools")).on_hover_text("Your spools: what's on hand and how much is left").clicked() {
                    self.spools = Some(Spools::new());
                }
                let no_host = (self.host.trim().is_empty(), "Enter the printer's address (Printer, in the top bar) first.");
                if gated(ui, &[(self.tidy.is_some(), "The Tidy window is already open."), no_host], egui::Button::new("Tidy printer…")).on_hover_text("Delete old print files and logs on the printer").clicked() {
                    self.notice = None;
                    self.tidy = Some(Tidy::new(&self.host));
                }
                if let Some(u) = &self.updater.available {
                    let b = theme::positive(ui, format!("⬆ {} available", u.version));
                    if ui.add(b).on_hover_text("A newer version is out: see what changed and install it").clicked() {
                        self.updater.open = true;
                    }
                }
                if ui.button("⚙ Settings…").on_hover_text("Printer, slicer, sharing between computers, updates").clicked() {
                    self.settings_win.get_or_insert_with(Default::default);
                }
                if ui.small_button(format!("ⓘ v{}", crate::updater::CURRENT)).on_hover_text("About Filament Manager: version, updates, links").clicked() {
                    self.about = true;
                }
            });
            // What needs attention, on its own line and only when there is something.
            let sim = crate::sim::dir().filter(|_| !crate::demo::active());
            let offline = crate::shared::problem();
            let (mut dups, mut gone) = (vec![], vec![]);
            if let Some((d, p)) = self.data.as_ref().and_then(|d| Some((d, d.printer.as_ref()?))) {
                dups = crate::printer_db::duplicated_names(p.materials.iter().map(|m| m.name.clone()));
                // Filaments this app put on the printer that its list lost: a firmware update
                // resets the list to the factory one.
                crate::printer_record::seed(&self.host, p, |name| {
                    d.store.user.iter().find(|u| u.name == name || slot_edit::display_name(&u.name) == name).map(|u| u.name.clone())
                });
                gone = crate::printer_record::missing(&self.host, p);
            }
            if self.data.is_some() && (sim.is_some() || offline.is_some() || !dups.is_empty() || !gone.is_empty()) {
              ui.horizontal_wrapped(|ui| {
                if let Some(d) = &self.data {
                    if let Some(dir) = sim {
                        theme::pill(ui, "SIMULATED PRINTER", theme::amber(ui))
                            .on_hover_text(format!("FM_SIMULATE is set: printer reads and writes go to {}, not to a printer.", dir.display()));
                    }
                    if let Some(p) = offline {
                        theme::pill(ui, "Shared folder offline", theme::amber(ui)).on_hover_text(p);
                    }
                    if let Some(p) = &d.printer {
                        if !dups.is_empty() {
                            let extra = dups.iter().map(|n| p.materials.iter().filter(|m| &m.name == n).count() - 1).sum::<usize>();
                            let confirm_id = egui::Id::NULL.with("confirm-dedupe");
                            let busy = (self.changing(), BUSY);
                            let printing = (crate::printer::is_busy(p.print_state.as_deref()), PRINTING);
                            let label = format!("Remove {extra} duplicate{}…", if extra == 1 { "" } else { "s" });
                            if gated(ui, &[busy, printing], egui::Button::new(label))
                                .on_hover_text(format!("{} filaments are on the printer's list more than once. Keeps one copy (the newest) of each.", dups.len()))
                                .clicked()
                            {
                                ui.ctx().data_mut(|m| m.insert_temp(confirm_id, true));
                            }
                            if ui.ctx().data(|m| m.get_temp::<bool>(confirm_id)).unwrap_or(false) {
                                let mut open = true;
                                egui::Window::new("Remove duplicates").collapsible(false).open(&mut open).show(ui.ctx(), |ui| {
                                    ui.label(format!(
                                        "Keep one copy of each of these {} filaments on the printer's list and remove the other {extra} entries:",
                                        dups.len()
                                    ));
                                    egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                                        for n in &dups {
                                            ui.small(format!("{n} (×{})", p.materials.iter().filter(|m| &m.name == n).count()));
                                        }
                                    });
                                    ui.small("The list is backed up first. The touchscreen restarts once (about 30 s). Needs root SSH (Settings → Set up access).");
                                    ui.horizontal(|ui| {
                                        if gated(ui, &[busy, printing], egui::Button::new("Remove duplicates")).clicked() {
                                            top_job = Some(Job::CleanPrinter { remove: vec![], dedupe: dups.clone() });
                                            ui.ctx().data_mut(|m| m.insert_temp(confirm_id, false));
                                        }
                                        if ui.button("Cancel").clicked() {
                                            ui.ctx().data_mut(|m| m.insert_temp(confirm_id, false));
                                        }
                                    });
                                });
                                if !open {
                                    ui.ctx().data_mut(|m| m.insert_temp(confirm_id, false));
                                }
                            }
                        }
                        let store = &d.store;
                        if !gone.is_empty() {
                            let confirm_id = egui::Id::NULL.with("confirm-restore");
                            let busy = (self.changing(), BUSY);
                            let printing = (crate::printer::is_busy(p.print_state.as_deref()), PRINTING);
                            let label = format!("⚠ {} filament{} gone from the printer…", gone.len(), if gone.len() == 1 { "" } else { "s" });
                            if ui
                                .add(egui::Button::new(RichText::new(label).color(sev_color(ui, Severity::Stale))))
                                .on_hover_text("Filaments this app put on the printer's list are no longer there. A firmware update, or the printer fetching Creality's list from their cloud, replaces it with the factory one.")
                                .clicked()
                            {
                                ui.ctx().data_mut(|m| m.insert_temp(confirm_id, true));
                            }
                            if ui.ctx().data(|m| m.get_temp::<bool>(confirm_id)).unwrap_or(false) {
                                let mut open = true;
                                egui::Window::new("Filaments gone from the printer").collapsible(false).open(&mut open).show(ui.ctx(), |ui| {
                                    ui.label(format!(
                                        "Filament Manager put these {} filaments on the printer's list, and they are no longer there:",
                                        gone.len()
                                    ));
                                    egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| {
                                        for a in &gone {
                                            let note = if store.find(&a.preset).is_some() { String::new() } else { format!(" (preset \"{}\" is gone: can't put it back)", a.preset) };
                                            ui.small(format!("{}{note}", a.name));
                                        }
                                    });
                                    ui.label(
                                        "A firmware update, or the printer fetching Creality's list from their cloud (it does that when it can reach the internet), \
                                         replaces the printer's list and the touchscreen's brands with the factory ones, so CFS slots set to these filaments come loose.",
                                    );
                                    ui.small("Put back: one write, under their own brands and old ids, so loose slots bind again. The list is backed up first; the touchscreen restarts once (about 30 s).");
                                    ui.small("Forget: you took them off on purpose; stop asking about them.");
                                    ui.horizontal(|ui| {
                                        if gated(ui, &[busy, printing], egui::Button::new("Put them back")).clicked() {
                                            top_job = Some(Job::Restore(gone.clone()));
                                            ui.ctx().data_mut(|m| m.insert_temp(confirm_id, false));
                                        }
                                        if ui.button("Forget them").clicked() {
                                            crate::printer_record::removed(&self.host, &gone.iter().map(|a| a.name.clone()).collect::<Vec<_>>());
                                            ui.ctx().data_mut(|m| m.insert_temp(confirm_id, false));
                                        }
                                        if ui.button("Cancel").clicked() {
                                            ui.ctx().data_mut(|m| m.insert_temp(confirm_id, false));
                                        }
                                    });
                                });
                                if !open {
                                    ui.ctx().data_mut(|m| m.insert_temp(confirm_id, false));
                                }
                            }
                        }
                    }
                }
              });
            }
            for e in &self.errors {
                theme::banner(ui, e, theme::red(ui), false);
            }
            if self.job_error.as_ref().is_some_and(|e| theme::banner(ui, e, theme::red(ui), true)) {
                self.job_error = None;
            }
            if self.notice.as_ref().is_some_and(|n| theme::banner(ui, n, theme::green(ui), true)) {
                self.notice = None;
            }
            self.slicer_bar(ui);
            self.standalone_note(ui);
        });
        self.status_bar(ui);

        if let Some(j) = top_job {
            self.run_job(j);
        }
        let mut open_editor: Option<Slot> = None;
        let frame = theme::pane(ui);
        egui::Panel::left("cfs").frame(frame).resizable(true).default_size(310.0).min_size(250.0).show(ui, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, true]).show(ui, |ui| {
                if let Some(s) = self.cfs_panel(ui) {
                    open_editor = Some(s);
                }
            });
        });
        if let Some(s) = open_editor {
            let mut ed = Editor::new(s);
            // Preselect the local preset whose short name matches what the slot says.
            if let Some(d) = &self.data {
                if let Some(p) = d.store.user.iter().find(|p| slot_edit::display_name(&p.name) == ed.slot.name || p.name == ed.slot.name) {
                    ed.preset = Some(p.name.clone());
                    recompute(&mut ed, d);
                }
            }
            self.notice = None;
            self.editor = Some(ed);
        }
        self.receive_write();
        self.receive_job();
        if self.job_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        self.editor_window(&ctx);
        self.wizard_window(&ctx);
        self.extra_windows(&ctx);
        self.get_window(&ctx);

        // Starts at the width it had last time, else about a third of the window (at least 500).
        let width = self.settings.detail_width.unwrap_or_else(|| (ctx.content_rect().width() * 0.34).max(500.0));
        let frame = theme::pane(ui);
        let panel = egui::Panel::right("detail").frame(frame).resizable(true).default_size(width).min_size(300.0).show(ui, |ui| {
            let act = egui::ScrollArea::vertical().show(ui, |ui| self.detail(ui)).inner;
            if let Some(a) = act {
                self.run_job(a);
            }
        });
        // Remember a new width once the drag has ended.
        let w = panel.response.rect.width();
        if !ctx.input(|i| i.pointer.any_down()) && self.settings.detail_width.is_none_or(|old| (old - w).abs() > 2.0) {
            if self.settings.detail_width.is_some() || (w - width).abs() > 2.0 {
                self.settings.detail_width = Some(w);
                self.settings.save();
            }
        }

        let frame = theme::pane(ui);
        let picked = egui::CentralPanel::default().frame(frame).show(ui, |ui| {
            let mut clicked = None;
            let mut menu_pick = None;
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.filter).hint_text("Filter by name or brand").desired_width(280.0).margin(egui::Margin::symmetric(10, 5)));
                if !self.filter.is_empty() && ui.button("×").on_hover_text("Clear the filter").clicked() {
                    self.filter.clear();
                }
                let n = self.data.as_ref().map_or(0, |d| d.rows.iter().filter(|r| !r.issues.is_empty()).count());
                ui.checkbox(&mut self.only_issues, format!("only problems ({n})"));
                self.get_button(ui);
            });
            ui.add_space(4.0);
            let Some(d) = &self.data else { return None };
            let f = self.filter.to_lowercase();
            let visible: Vec<usize> = (0..d.rows.len())
                .filter(|&i| {
                    let r = &d.rows[i];
                    (f.is_empty() || r.name.to_lowercase().contains(&f) || r.vendor.to_lowercase().contains(&f))
                        && (!self.only_issues || !r.issues.is_empty())
                })
                .collect();

            if visible.is_empty() {
                ui.add_space(40.0);
                ui.vertical_centered(|ui| {
                    ui.weak(match (d.rows.is_empty(), self.only_issues) {
                        (true, _) => "No filaments yet. Make one with ＋ New filament.",
                        (false, true) => "No problems here.",
                        (false, false) => "No filament matches the filter.",
                    });
                });
                return None;
            }

            use egui_extras::{Column, TableBuilder};
            // Selectable text would swallow clicks meant for the row (and show an I-beam cursor).
            ui.style_mut().interaction.selectable_labels = false;
            TableBuilder::new(ui)
                .striped(true)
                .sense(Sense::click())
                .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
                .column(Column::remainder().at_least(220.0).clip(true))
                .column(Column::auto().at_least(56.0))
                .column(Column::auto().at_least(44.0))
                .column(Column::auto().at_least(44.0))
                .column(Column::auto().at_least(52.0))
                .column(Column::auto().at_least(44.0))
                .column(Column::auto().at_least(190.0))
                .header(28.0, |mut h| {
                    for t in ["Name", "Type", "Local", "Cloud", "Printer", "Slot", "Issues"] {
                        h.col(|ui| {
                            ui.label(RichText::new(t).small().weak());
                        });
                    }
                })
                .body(|body| {
                    body.rows(28.0, visible.len(), |mut row| {
                        let selected = self.selected;
                        let i = visible[row.index()];
                        let r = &d.rows[i];
                        row.set_selected(selected == Some(i));
                        row.col(|ui| {
                            ui.add_space(6.0);
                            dot(ui, d.colors[i]);
                            ui.add(egui::Label::new(RichText::new(&r.name).strong()).truncate());
                        });
                        row.col(|ui| {
                            ui.label(&r.material_type);
                        });
                        row.col(|ui| yes(ui, r.local.is_some()));
                        row.col(|ui| yes(ui, r.cloud.is_some()));
                        row.col(|ui| {
                            match r.printer.len() {
                                0 => ui.weak("–"),
                                1 => ui.label("×1"),
                                n => ui.colored_label(theme::red(ui), format!("×{n}")),
                            };
                        });
                        row.col(|ui| {
                            for s in &r.slots {
                                theme::pill(ui, s, theme::blue(ui));
                            }
                        });
                        row.col(|ui| {
                            for is in &r.issues {
                                theme::pill(ui, is.text(), sev_color(ui, is.severity()));
                            }
                        });
                        let resp = row.response();
                        if resp.clicked() || resp.secondary_clicked() {
                            clicked = Some(i);
                        }
                        let mut popup = egui::Popup::context_menu(&resp);
                        // Screenshot mode opens this row's menu by itself, next to the row.
                        let shown = self.shot_menu.as_deref() == Some(r.name.as_str());
                        if shown {
                            egui::Popup::open_id(&resp.ctx, egui::Popup::default_response_id(&resp));
                            popup = popup.at_position(resp.rect.left_top() + vec2(180.0, resp.rect.height()));
                        }
                        let menu = popup.show(|ui| {
                            ui.set_min_width(180.0);
                            if let Some(a) = act_menu(ui, &self.actions(d, r), d.store.slicer) {
                                menu_pick = Some((i, a));
                            }
                        });
                        if let (true, Some(m)) = (shown, menu) {
                            let rect = m.response.rect.union(resp.rect.with_max_x(resp.rect.min.x + 420.0));
                            resp.ctx.data_mut(|d| d.insert_temp(shots::crop_id(), rect));
                        }
                    });
                });
            if let Some(i) = clicked {
                return Some((i, None));
            }
            menu_pick.map(|(i, a)| (i, Some(a)))
        });
        // A right-click selects the row too, so a confirmation it asks for shows in the panel.
        if let Some((i, act)) = picked.inner {
            self.selected = Some(i);
            if let (Some(a), Some(d)) = (act, &self.data) {
                let mut acts = self.actions(d, &d.rows[i]);
                if let Some(job) = take_job(&mut acts, a) {
                    self.run_job(job);
                }
            }
        }
        self.drive_shots(&ctx);
    }
}

impl App {
    /// The "Remove from printer" confirmation for row `r`, shown while it is asked for.
    fn remove_printer_confirm(&self, ui: &mut egui::Ui, r: &model::Row) -> Option<Job> {
        let d = self.data.as_ref()?;
        let snap = d.printer.as_ref()?;
        let pname = snap.materials[*r.printer.first()?].name.clone();
        let confirm_id = egui::Id::NULL.with(("confirm-remove-printer", &pname));
        if !ui.ctx().data(|m| m.get_temp::<bool>(confirm_id)).unwrap_or(false) {
            return None;
        }
        let busy = (self.changing(), BUSY);
        let printing = (self.printing(), PRINTING);
        let no_host = (self.host.trim().is_empty(), "Enter the printer's address (Printer, in the top bar) first.");
        let mut job = None;
        ui.group(|ui| {
            ui.label(format!("Remove \"{pname}\" ({} entr{}) from the printer's list? The list is backed up first.", r.printer.len(), if r.printer.len() == 1 { "y" } else { "ies" }));
            if r.local.is_some() {
                ui.small("Your slicer preset is not changed; you can add it to the printer again later.");
            }
            if !r.slots.is_empty() {
                ui.colored_label(sev_color(ui, Severity::Warn), format!("It is set on slot {}; the slot keeps its name.", r.slots.join(", ")));
            }
            ui.horizontal(|ui| {
                if gated(ui, &[busy, printing, no_host], egui::Button::new("Remove")).clicked() {
                    job = Some(Job::CleanPrinter { remove: vec![pname.clone()], dedupe: vec![] });
                    ui.ctx().data_mut(|m| m.insert_temp(confirm_id, false));
                }
                if ui.button("Cancel").clicked() {
                    ui.ctx().data_mut(|m| m.insert_temp(confirm_id, false));
                }
            });
        });
        job
    }

    fn detail(&self, ui: &mut egui::Ui) -> Option<Job> {
        let mut job = None;
        let (Some(d), Some(i)) = (&self.data, self.selected) else {
            ui.weak("Select a filament. Right-click one in the list for what you can do with it.");
            return None;
        };
        let r = &d.rows[i];
        ui.heading(&r.name);
        if !r.issues.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for is in &r.issues {
                    theme::pill(ui, is.text(), sev_color(ui, is.severity()));
                }
            });
        }
        // The same menu as a right-click on the row in the list.
        ui.horizontal(|ui| {
            let mut acts = self.actions(d, r);
            let pick = egui::containers::menu::MenuButton::from_button(theme::primary(ui, "Actions ▾"))
                .ui(ui, |ui| {
                    ui.set_min_width(180.0);
                    act_menu(ui, &acts, d.store.slicer)
                })
                .1
                .and_then(|r| r.inner);
            if let Some(i) = pick {
                job = take_job(&mut acts, i);
            }
            if self.job_rx.is_some() {
                ui.spinner();
            }
            ui.weak("or right-click it in the list");
        });
        ui.add_space(4.0);

        if let Some(li) = r.local {
            let p = &d.store.user[li];
            if self.ext.iter().any(|c| c.name == p.name && matches!(c.kind, crate::watch::Kind::Edited(_) | crate::watch::Kind::Removed)) {
                ui.colored_label(
                    sev_color(ui, Severity::Warn),
                    format!("{} changed this preset since the list was loaded: press Reload above to see its new values.", d.store.slicer.name()),
                );
            }
            let printing = (self.printing(), PRINTING);
            let no_host = (self.host.trim().is_empty(), "Enter the printer's address (Printer, in the top bar) first.");
            let no_printer = (d.printer.is_none(), "The printer didn't answer at the last refresh; see the error below the top bar, then ⟳ Refresh.");
            let confirm_id = egui::Id::NULL.with(("confirm-delete", &p.name));
            let confirming = ui.ctx().data(|m| m.get_temp::<bool>(confirm_id)).unwrap_or(false);
            if let Some(j) = self.rename_confirm(ui, r) {
                job = Some(j);
            }
            if let Some(j) = self.remove_printer_confirm(ui, r) {
                job = Some(j);
            }
            if confirming {
                let printer_id = egui::Id::NULL.with(("confirm-delete-printer", &p.name));
                let mut also = ui.ctx().data(|m| m.get_temp::<bool>(printer_id)).unwrap_or(!r.printer.is_empty());
                ui.group(|ui| {
                    ui.label(format!("Delete \"{}\" from {}? The files are backed up first.", p.name, d.store.slicer.name()));
                    if !r.printer.is_empty() {
                        let mut shown = also && !printing.0;
                        let cb = gated(ui, &[printing, no_host, no_printer], egui::Checkbox::new(&mut shown, "Also remove it from the printer's list"));
                        if cb.changed() {
                            also = shown;
                            ui.ctx().data_mut(|m| m.insert_temp(printer_id, also));
                        }
                    }
                    let also = also && !printing.0 && !no_host.0 && !no_printer.0;
                    let cloud_id_key = egui::Id::NULL.with(("confirm-delete-cloud", &p.name));
                    let mut cloud_too = ui.ctx().data(|m| m.get_temp::<bool>(cloud_id_key)).unwrap_or(true);
                    // The .info cloud id is enough: the cloud list may not be loaded (Cloud unticked).
                    let gone = d.cloud.is_some() && r.cloud.is_none();
                    let in_cloud = r.cloud_id.clone().filter(|id| !id.is_empty() && !gone && d.store.login.is_some());
                    if in_cloud.is_some() {
                        if ui
                            .checkbox(&mut cloud_too, "Also delete it from the Creality cloud")
                            .on_hover_text("Otherwise Creality Print downloads it again from your account and it comes back.")
                            .changed()
                        {
                            ui.ctx().data_mut(|m| m.insert_temp(cloud_id_key, cloud_too));
                        }
                    }
                    let cloud = in_cloud.filter(|_| cloud_too);
                    if self.slicer_open {
                        ui.colored_label(
                            sev_color(ui, Severity::Warn),
                            format!("{0} is open: it shows this preset until you restart it. Don't save it in {0} before that, or it comes back.", d.store.slicer.name()),
                        );
                    }
                    if !r.slots.is_empty() {
                        ui.colored_label(sev_color(ui, Severity::Warn), format!("It is set on slot {}; the slot keeps its name.", r.slots.join(", ")));
                    }
                    ui.horizontal(|ui| {
                        if ui.button("Delete").clicked() {
                            let printer = match &d.printer {
                                Some(s) if also => model::printer_entries(s, r).iter().map(|m| m.name.clone()).collect::<std::collections::BTreeSet<_>>().into_iter().collect(),
                                _ => vec![],
                            };
                            job = Some(Job::Delete { name: p.name.clone(), printer, cloud });
                            ui.ctx().data_mut(|m| m.insert_temp(confirm_id, false));
                        }
                        if ui.button("Cancel").clicked() {
                            ui.ctx().data_mut(|m| m.insert_temp(confirm_id, false));
                        }
                    });
                });
            }
            theme::section(ui, &format!("{} preset", d.store.slicer.name()), |ui| {
            ui.label(match p.origin {
                Origin::User => format!("inherits: {}", p.inherits().unwrap_or("–")),
                Origin::UserBase => "custom vendor preset (no parent, full settings)".into(),
                Origin::System => "system".into(),
            });
            ui.small(p.path.strip_prefix(&d.store.root).unwrap_or(&p.path).display().to_string());
            let (n, g) = self.inventory.on_hand(&p.name);
            if n > 0 {
                ui.label(format!("On hand: {n} spool(s), {:.0} g", g));
            }
            ui.add_space(4.0);
            let eff = d.store.resolve(p);
            egui::Grid::new("eff").num_columns(2).min_col_width(150.0).min_row_height(18.0).show(ui, |ui| {
                for (label, key) in [
                    ("Vendor", "filament_vendor"),
                    ("Type", "filament_type"),
                    ("Nozzle °C", "nozzle_temperature"),
                    ("First layer °C", "nozzle_temperature_initial_layer"),
                    ("Range °C", "nozzle_temperature_range_low"),
                    ("Bed (textured) °C", "textured_plate_temp"),
                    ("Flow ratio", "filament_flow_ratio"),
                    ("Pressure advance", "pressure_advance"),
                    ("PA enabled", "enable_pressure_advance"),
                    ("Max vol. speed", "filament_max_volumetric_speed"),
                    ("Density", "filament_density"),
                    ("Cost", "filament_cost"),
                ] {
                    ui.weak(label);
                    let mut v = cp_store::first_str(eff.get(key)).unwrap_or_default();
                    if key == "nozzle_temperature_range_low" {
                        v = format!("{v}–{}", cp_store::first_str(eff.get("nozzle_temperature_range_high")).unwrap_or_default());
                    }
                    ui.label(RichText::new(v).strong());
                    ui.end_row();
                }
            });
            });
            let ov = d.store.overrides(p);
            if !ov.is_empty() {
                theme::section(ui, &format!("Overrides vs parent ({})", ov.len()), |ui| {
                    egui::Grid::new("ov").num_columns(3).min_row_height(16.0).show(ui, |ui| {
                        for (k, old, new) in ov {
                            ui.small(k);
                            ui.label(RichText::new(old.map(|o| cp_store::first_str(Some(&o)).unwrap_or_default()).unwrap_or("–".into())).small().weak());
                            ui.small(RichText::new(cp_store::first_str(Some(&new)).unwrap_or_default()).strong());
                            ui.end_row();
                        }
                    });
                });
            }
        }

        theme::section(ui, "Cloud", |ui| {
        match (&r.cloud, &r.cloud_id) {
            (Some(c), _) => {
                ui.label(format!("id {}", c.id));
                if let Some(t) = chrono::DateTime::from_timestamp(c.last_modify_time, 0) {
                    ui.label(format!("modified {}", t.format("%Y-%m-%d %H:%M")));
                }
                if r.local.is_none() && d.store.login.is_some() {
                    let cid = egui::Id::NULL.with(("confirm-delete-cloud-only", &c.id));
                    if ui.ctx().data(|m| m.get_temp::<bool>(cid)).unwrap_or(false) {
                        ui.group(|ui| {
                            ui.label("Delete this preset from your Creality cloud account? There is no local copy to back up.");
                            ui.horizontal(|ui| {
                                if ui.button("Delete").clicked() {
                                    job = Some(Job::DeleteCloud(c.id.clone()));
                                    ui.ctx().data_mut(|m| m.insert_temp(cid, false));
                                }
                                if ui.button("Cancel").clicked() {
                                    ui.ctx().data_mut(|m| m.insert_temp(cid, false));
                                }
                            });
                        });
                    }
                }
            }
            (None, Some(id)) if d.cloud.is_none() => {
                ui.label(format!("id {id} (turn on \"Also list my Creality cloud presets\" in Settings to check it)"));
            }
            (None, Some(id)) => {
                ui.label(format!("not in cloud (last known id {id})"));
            }
            (None, None) => {
                ui.label("never uploaded");
            }
        }
        });

        if let Some(snap) = &d.printer {
            theme::section(ui, &format!("Printer entries ({})", r.printer.len()), |ui| {
            if !r.printer.is_empty() {
                if r.local.is_none() {
                    if let Some(j) = self.remove_printer_confirm(ui, r) {
                        job = Some(j);
                    }
                }
            }
            let mut twins_shown = Vec::new();
            for m in model::printer_entries(snap, r) {
                ui.small(format!(
                    "{} · tag ID {} · PA {} · {} °C · {}",
                    m.name,
                    m.base_id,
                    m.pressure_advance.as_deref().unwrap_or("?"),
                    m.nozzle_temp.as_deref().unwrap_or("?"),
                    m.user_material.as_deref().and_then(|p| p.rsplit('/').next()).unwrap_or("")
                ))
                .on_hover_text("The ID an RFID tag stores for this filament (for tag apps such as SpoolID)");
                if twins_shown.contains(&m.base_id) {
                    continue;
                }
                let twins = model::tag_id_twins(snap, m);
                if !twins.is_empty() {
                    twins_shown.push(m.base_id.clone());
                    ui.small(egui::RichText::new(format!("⚠ Same tag ID as {}: on an RFID tag they look the same.", twins.join(", "))).color(ui.visuals().warn_fg_color))
                        .on_hover_text("A tag holds only the ID. Turn on \"Own brands on the printer\" in Settings and send the filament again to give it its own ID.");
                }
            }
            for l in &r.slots {
                if let Some(s) = model::slot_of(snap, l) {
                    ui.horizontal(|ui| {
                        ui.label(format!("In slot {l}"));
                        swatch(ui, hex_color(&s.color));
                    });
                }
            }
            });
        }
        job
    }
}

/// Rebuild the draft from the chosen preset and colour (overwrites manual edits).
/// The slot window's id: the same for every slot, so screenshot mode can find it.
pub fn slot_window_id() -> egui::Id {
    egui::Id::unique("slot-window")
}

fn recompute(ed: &mut Editor, d: &Loaded) {
    ed.error = None;
    let (Some(name), Some(snap)) = (&ed.preset, &d.printer) else {
        ed.draft = None;
        return;
    };
    let Some(p) = d.store.find(name) else {
        ed.error = Some(format!("preset {name} not found"));
        return;
    };
    match slot_edit::from_preset(&d.store, p, snap, &ed.slot, &ed.hex) {
        Ok((w, b)) => {
            ed.draft = Some(w);
            ed.binding = Some(b);
        }
        Err(e) => {
            ed.draft = None;
            ed.error = Some(format!("{e:#}"));
        }
    }
}

impl App {
    /// A change to the presets or the printer's list is being written.
    fn changing(&self) -> bool {
        self.job_rx.is_some() || (self.adding && self.write_rx.is_some())
    }

    fn receive_write(&mut self) {
        let Some(rx) = &self.write_rx else { return };
        let Ok(res) = rx.try_recv() else { return };
        self.write_rx = None;
        let added = std::mem::take(&mut self.adding);
        match res {
            Ok((slot, log)) => {
                self.notice = Some(format!(
                    "Slot {} set to \"{}\" {}. Old values logged in {}",
                    slot.label(),
                    slot.name,
                    slot.color,
                    log.display()
                ));
                let listed = |d: &Loaded| d.printer.as_ref().is_none_or(|p| p.materials.iter().any(|m| m.name == slot.name));
                if !added && !self.data.as_ref().is_none_or(listed) {
                    if let Some(n) = &mut self.notice {
                        *n += &format!(". It isn't on the printer's filament list, so the printer sees it as generic {}: click Edit on the slot to add it.", slot.material_type);
                    }
                }
                self.editor = None;
                if let Some((id, loc)) = self.pending_load.take() {
                    match &mut self.spools {
                        Some(sp) => sp.loaded_into(id, &loc),
                        None => {
                            if let Ok(mut inv) = Inventory::load() {
                                for s in inv.spools.iter_mut().filter(|s| s.location == loc) {
                                    s.location = "Shelf".into();
                                }
                                if let Some(s) = inv.get_mut(id) {
                                    s.location = loc.clone();
                                }
                                let _ = inv.save();
                            }
                        }
                    }
                    self.inventory = Inventory::load().unwrap_or_default();
                }
                self.refresh();
            }
            Err(e) => {
                if self.pending_load.take().is_some() {
                    if let Some(sp) = &mut self.spools {
                        sp.loading_slot = false;
                    }
                }
                if let Some(ed) = &mut self.editor {
                    ed.error = Some(e.clone());
                }
                self.errors.push(e);
                if added {
                    // The filament may be on the list by now.
                    self.refresh();
                }
            }
        }
    }

    fn editor_window(&mut self, ctx: &egui::Context) {
        let printer_name = self.machine();
        let (Some(ed), Some(d)) = (self.editor.as_mut(), self.data.as_ref()) else { return };
        let (writing, adding) = (self.write_rx.is_some(), self.adding);
        let job = self.job_rx.is_some();
        if ed.binding == Some(Binding::Custom) && !writing {
            // Added from elsewhere (or by a try that then failed) since the preset was picked.
            let known = |n: &String| d.printer.as_ref().is_some_and(|p| p.materials.iter().any(|m| m.name == *n || m.name == slot_edit::display_name(n)));
            if ed.preset.as_ref().is_some_and(known) {
                let error = ed.error.take();
                recompute(ed, d);
                ed.error = ed.error.take().or(error);
            }
        }
        if writing {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let printing = crate::printer::is_busy(d.printer.as_ref().and_then(|p| p.print_state.as_deref()));
        // During a print the printer takes changes to every slot but the one feeding the print.
        let active = d.printer.as_ref().and_then(|p| p.slots.iter().find(|s| s.selected && s.loaded)).cloned();
        let auto_refill_off = d.printer.as_ref().and_then(|p| p.auto_refill) == Some(false);
        let feeding = printing && active.as_ref().is_some_and(|a| a.box_id == ed.slot.box_id && a.slot == ed.slot.slot);
        let mut open = true;
        let mut cancel = false;
        let mut send: Option<SlotWrite> = None;
        let mut add_first: Option<String> = None;

        egui::Window::new(format!("Slot {}", ed.slot.label()))
            .id(slot_window_id())
            .open(&mut open)
            .collapsible(false)
            .default_width(480.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label("Now:");
                    swatch(ui, hex_color(&ed.slot.color));
                    ui.label(if ed.slot.name.is_empty() { "(unknown)" } else { &ed.slot.name });
                    if ed.slot.rfid.trim_start_matches('0').is_empty() {
                        ui.weak(format!("{} · generic, not linked to the printer's list", ed.slot.material_type));
                    } else {
                        ui.weak(format!("{} · base {}", ed.slot.material_type, ed.slot.rfid));
                    }
                });
                ui.separator();

                ui.horizontal(|ui| {
                    ui.strong("Preset");
                    ui.add(egui::TextEdit::singleline(&mut ed.filter).hint_text("filter").desired_width(220.0));
                });
                let f = ed.filter.to_lowercase();
                let mut picked: Option<String> = None;
                egui::ScrollArea::vertical().max_height(220.0).id_salt("presets").show(ui, |ui| {
                    ui.weak("Your presets");
                    for p in d.store.user.iter().filter(|p| f.is_empty() || p.name.to_lowercase().contains(&f)) {
                        if ui.selectable_label(ed.preset.as_deref() == Some(p.name.as_str()), &p.name).clicked() {
                            picked = Some(p.name.clone());
                        }
                    }
                    ui.add_space(4.0);
                    ui.weak(format!("Creality presets for {printer_name}"));
                    for p in d.store.system_for_printer(&printer_name).filter(|p| f.is_empty() || p.name.to_lowercase().contains(&f)) {
                        if ui.selectable_label(ed.preset.as_deref() == Some(p.name.as_str()), &p.name).clicked() {
                            picked = Some(p.name.clone());
                        }
                    }
                });
                ui.separator();

                let mut color_changed = false;
                ui.horizontal(|ui| {
                    ui.strong("Colour");
                    if egui::color_picker::color_edit_button_srgb(ui, &mut ed.color).changed() {
                        ed.hex = to_hex(ed.color);
                        color_changed = true;
                    }
                    if ui.add(egui::TextEdit::singleline(&mut ed.hex).desired_width(80.0)).changed() {
                        if let Some(c) = parse_hex(&ed.hex) {
                            ed.color = c;
                            color_changed = true;
                        }
                    }
                });

                if let Some(name) = picked {
                    ed.preset = Some(name);
                    recompute(ed, d);
                } else if color_changed {
                    if let Some(w) = &mut ed.draft {
                        w.color = to_hex(ed.color);
                    }
                }

                if let Some(w) = &mut ed.draft {
                    ui.separator();
                    egui::Grid::new("draft").num_columns(2).show(ui, |ui| {
                        ui.label("Name on printer");
                        ui.text_edit_singleline(&mut w.name);
                        ui.end_row();
                        ui.label("Vendor / type");
                        ui.label(format!("{} / {}", w.vendor, w.material_type));
                        ui.end_row();
                        ui.label("Base material id");
                        ui.monospace(&w.rfid);
                        ui.end_row();
                        ui.label("Nozzle range °C");
                        ui.horizontal(|ui| {
                            ui.add(crate::ui_util::dv(&mut w.min_temp).range(150.0..=350.0).speed(1.0));
                            ui.label("–");
                            ui.add(crate::ui_util::dv(&mut w.max_temp).range(150.0..=350.0).speed(1.0));
                        });
                        ui.end_row();
                        ui.label("Pressure advance");
                        ui.add(crate::ui_util::dv(&mut w.pressure).range(0.0..=1.0).speed(0.001).max_decimals(3));
                        ui.end_row();
                    });
                    match ed.binding {
                        Some(Binding::Known) => {
                            ui.small("The printer knows this name, so the slot gets a real material id.");
                        }
                        Some(Binding::Custom) => {
                            ui.add_space(4.0);
                            theme::banner(
                                ui,
                                &format!(
                                    "\"{}\" isn't on the printer's filament list yet. Without it the printer shows this slot as generic {}.",
                                    w.name,
                                    w.material_type
                                ),
                                sev_color(ui, Severity::Warn),
                                false,
                            );
                            ui.add_space(4.0);
                        }
                        None => {}
                    }
                    ui.small("Temperatures and pressure advance for the print come from the slicer preset in the g-code; these slot values are what the printer shows and uses when printing from its own screen.");
                }

                if let Some(e) = &ed.error {
                    ui.colored_label(sev_color(ui, Severity::Stale), e);
                }
                if feeding {
                    ui.colored_label(sev_color(ui, Severity::Warn), format!("Slot {} is feeding the print, so it can't be changed until the print ends.", ed.slot.label()));
                } else if printing {
                    match &active {
                        Some(a) => {
                            ui.label(format!("Printing from {} ({}). This slot can be changed now.", a.label(), a.name));
                            let spare = match &ed.draft {
                                Some(w) => printer::same_refill_group(&w.rfid, &w.color, a),
                                None => printer::same_refill_group(&ed.slot.rfid, &ed.slot.color, a),
                            };
                            if spare {
                                ui.colored_label(theme::green(ui), format!("✓ Same filament and colour as {}: auto-refill switches to this slot when {} runs out.", a.label(), a.label()));
                            } else {
                                ui.small(format!("To make this slot the spare for {}, give it the same filament and colour; auto-refill then switches to it when {} runs out.", a.label(), a.label()));
                                if ui.button(format!("Same as {}", a.label())).on_hover_text(format!("{} · {}", a.name, a.color)).clicked() {
                                    let c = parse_hex(&a.color).unwrap_or([0, 0, 0]);
                                    ed.color = c;
                                    ed.hex = to_hex(c);
                                    ed.preset = None;
                                    ed.binding = None;
                                    ed.error = None;
                                    ed.draft = Some(SlotWrite {
                                        box_id: ed.slot.box_id,
                                        slot: ed.slot.slot,
                                        rfid: a.rfid.clone(),
                                        material_type: a.material_type.clone(),
                                        vendor: a.vendor.clone(),
                                        name: a.name.clone(),
                                        color: a.color.clone(),
                                        min_temp: a.min_temp,
                                        max_temp: a.max_temp,
                                        pressure: if a.pressure > 0.0 { a.pressure } else { 0.04 },
                                    });
                                }
                            }
                            if auto_refill_off {
                                ui.colored_label(sev_color(ui, Severity::Warn), "Auto-refill is off on the printer, so it won't switch slots by itself.");
                            }
                        }
                        None => {
                            ui.small("The printer is printing. Slots that aren't feeding the print can be changed.");
                        }
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    let invalid = match ed.draft.as_ref().map(|w| w.validate()) {
                        None => Some("Pick a preset first.".to_string()),
                        Some(Err(e)) => Some(format!("{e:#}")),
                        Some(Ok(())) => None,
                    };
                    let blocked = [(writing, "Writing…"), (feeding, "This slot is feeding the print."), (invalid.is_some(), invalid.as_deref().unwrap_or(""))];
                    // A user preset the printer doesn't have: offer to add it in the same go.
                    let missing = ed.preset.clone().filter(|n| ed.binding == Some(Binding::Custom) && d.store.user.iter().any(|p| p.name == *n));
                    match (&missing, &ed.draft) {
                        (Some(preset), Some(w)) => {
                            let renamed = w.name != slot_edit::display_name(preset);
                            let mut why = vec![
                                (printing, PRINTING),
                                (job, BUSY),
                                (renamed, "The name on the printer has to be the preset's name to add it. Pick the preset again to put it back."),
                            ];
                            why.splice(0..0, blocked);
                            if gated(ui, &why, theme::primary(ui, "Add to printer and write to slot"))
                                .on_hover_text("Puts the filament on the printer's list over SSH, then sets the slot. The touchscreen restarts for about half a minute.")
                                .clicked()
                            {
                                send = ed.draft.clone();
                                add_first = missing.clone();
                            }
                            if gated(ui, &blocked, egui::Button::new(format!("Write as generic {}", w.material_type)))
                                .on_hover_text("Only sets the slot. The filament stays off the printer's list.")
                                .clicked()
                            {
                                send = ed.draft.clone();
                            }
                        }
                        _ => {
                            if gated(ui, &blocked, theme::primary(ui, "Write to slot")).clicked() {
                                send = ed.draft.clone();
                            }
                        }
                    }
                    if ui.button("Cancel").clicked() {
                        cancel = true;
                    }
                    if writing {
                        ui.spinner();
                        if !adding {
                            ui.label("writing…");
                        }
                    }
                    if let Some(w) = &ed.draft {
                        if let Err(e) = w.validate() {
                            ui.colored_label(sev_color(ui, Severity::Warn), e.to_string());
                        }
                    }
                });
                if writing && adding {
                    ui.label("Adding it to the printer, then setting the slot. The touchscreen restarts; this takes about a minute.");
                }
            });

        if let Some(w) = send {
            ed.error = None;
            self.adding = add_first.is_some();
            let host = self.host.clone();
            let (slicer, root) = (d.store.slicer, d.store.root.clone());
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let write = || match &add_first {
                    None => printer::write_slot(&host, &w).map(|(before, after)| (w.clone(), before, after)),
                    Some(name) => {
                        let store = CpStore::open(slicer, &root)?;
                        let p = store.find(name).ok_or_else(|| anyhow::anyhow!("no preset {name}"))?;
                        slot_edit::add_and_write(&host, &store, p, &w)
                    }
                };
                let res = write()
                    .and_then(|(sent, before, after)| slot_edit::log_change(&host, before.as_ref(), &sent, &after).map(|p| (after, p)))
                    .map_err(|e| format!("{e:#}"));
                let _ = tx.send(res);
            });
            self.write_rx = Some(rx);
        }
        if (!open || cancel) && !writing {
            self.editor = None;
        }
    }
}

impl App {
    fn wizard_window(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.wizard_rx {
            if let Ok(res) = rx.try_recv() {
                self.wizard_rx = None;
                match res {
                    Ok(msg) => {
                        self.notice = Some(msg);
                        self.wizard = None;
                        self.restart_needed |= self.slicer_open;
                        self.refresh();
                    }
                    Err(e) => {
                        if let Some(w) = &mut self.wizard {
                            w.working = false;
                            w.error = Some(e);
                        }
                    }
                }
            }
        }
        let printer = self.machine();
        let printing = self.printing();
        let (Some(w), Some(d)) = (self.wizard.as_mut(), self.data.as_ref()) else { return };
        w.printing = printing;
        let mut open = true;
        let req = ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("new-filament"), own_window("New filament", [860.0, 820.0]).with_min_inner_size(crate::wizard::MIN_SIZE), |ui, _class| {
            let r = egui::CentralPanel::default().frame(theme::bar(ui, egui::Margin::same(12))).show(ui, |ui| w.ui(ui, &d.store, &printer)).inner;
            if ui.ctx().input(|i| i.viewport().close_requested()) {
                open = false;
            }
            r
        });
        if !open && !w.working {
            self.wizard = None;
            return;
        }
        let Some(req) = req else { return };
        w.working = true;
        let root = d.store.root.clone();
        let slicer = d.store.slicer;
        let host = self.host.clone();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let run = || -> anyhow::Result<String> {
                let store = CpStore::open(slicer, &root)?;
                let path = crate::new_filament::write(&store, &req.draft, req.overwrite)?;
                let mut msg = format!("Created preset \"{}\" ({}).", req.draft.name.trim(), path.display());
                if req.to_printer {
                    let store = CpStore::open(slicer, &root)?;
                    match crate::printer_db::add_filament(&host, &store, req.draft.name.trim(), req.draft.name.trim(), &req.draft.color) {
                        Ok(m) => msg += &format!(" {m}"),
                        Err(e) => msg += &format!(" Printer list NOT updated: {e:#}"),
                    }
                } else {
                    msg += " It isn't on the printer's filament list yet; Edit on a CFS slot can add it.";
                }
                Ok(msg)
            };
            let _ = tx.send(run().map_err(|e| format!("{e:#}")));
        });
        self.wizard_rx = Some(rx);
    }
}

/// Do `f` for every name: one that fails doesn't stop the others. An error only when all failed.
fn each(names: &[String], done: &str, what: &str, f: impl Fn(&str) -> anyhow::Result<()>) -> anyhow::Result<String> {
    let failed: Vec<String> = names.iter().filter_map(|n| f(n).err().map(|e| format!("\"{n}\": {e:#}"))).collect();
    let ok = names.len() - failed.len();
    if ok == 0 {
        return Err(anyhow::anyhow!("{}", failed.join("; ")));
    }
    let mut msg = format!("{done} {ok} filament{} {what}.", if ok == 1 { "" } else { "s" });
    if !failed.is_empty() {
        msg += &format!(" NOT done: {}", failed.join("; "));
    }
    Ok(msg)
}

impl App {
    fn run_job(&mut self, job: Job) {
        let Some(d) = &self.data else { return };
        if self.slicer_open && matches!(job, Job::Delete { .. } | Job::Save(_) | Job::Rename { .. } | Job::Get(_)) {
            self.restart_needed = true;
        }
        if let Job::Rename { new, .. } = &job {
            self.select_after = Some(new.trim().to_string());
        }
        if let Job::Calibrate(name) = &job {
            self.calib = Some(crate::cal_ui::Helper::new(name));
            return;
        }
        if let Job::Compare(name) = &job {
            if let Some(p) = d.store.find(name) {
                self.compare = Some(crate::compare::Compare::new(name, d.store.resolve(p)));
            }
            return;
        }
        if let Job::Edit(name) = &job {
            let on_printer = d.rows.iter().any(|r| r.local.is_some_and(|i| d.store.user[i].name == *name) && !r.printer.is_empty());
            self.cal = Calibrate::new(&d.store, name, on_printer);
            return;
        }
        let root = d.store.root.clone();
        let slicer = d.store.slicer;
        let machine = self.machine();
        let host = self.host.clone();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let run = || -> anyhow::Result<String> {
                let store = CpStore::open(slicer, &root)?;
                match job {
                    Job::Push(name) => {
                        let p = store.find(&name).ok_or_else(|| anyhow::anyhow!("no preset {name}"))?;
                        let color = cp_store::first_str(store.resolve(p).get("default_filament_colour"))
                            .filter(|c| c.len() == 7)
                            .unwrap_or_else(|| "#000000".into());
                        crate::printer_db::add_filament(&host, &store, &name, &slot_edit::display_name(&name), &color)
                    }
                    Job::Edit(_) | Job::Calibrate(_) | Job::Compare(_) => unreachable!(),
                    Job::Save(save) => {
                        let kv: Vec<(&str, &str)> = save.values.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
                        let b = crate::new_filament::set_values(&store, &save.name, &kv)?;
                        let mut msg = format!("Saved {} value(s) in \"{}\" (backup in {}).", kv.len(), save.name, b.display());
                        if save.push {
                            let store = CpStore::open(slicer, &root)?;
                            let p = store.find(&save.name).ok_or_else(|| anyhow::anyhow!("no preset {}", save.name))?;
                            let color = cp_store::first_str(store.resolve(p).get("default_filament_colour"))
                                .filter(|c| c.len() == 7)
                                .unwrap_or_else(|| "#000000".into());
                            match crate::printer_db::add_filament(&host, &store, &save.name, &slot_edit::display_name(&save.name), &color) {
                                Ok(m) => msg += &format!(" {m}"),
                                Err(e) => msg += &format!(" Printer list NOT updated: {e:#}"),
                            }
                        }
                        Ok(msg)
                    }
                    Job::Tidy(t) => crate::printer_tidy::apply(&host, &t.plan, t.files, t.logs),
                    Job::DeleteCloud(id) => {
                        let login = store.login.as_ref().ok_or_else(|| anyhow::anyhow!("no Creality Print login found"))?;
                        crate::cloud::delete(login, &id)?;
                        Ok(format!("Deleted cloud preset {id}."))
                    }
                    Job::CleanPrinter { remove, dedupe } => crate::printer_db::clean_list(&host, &remove, &dedupe),
                    Job::Restore(items) => crate::printer_db::restore(&host, &store, &items),
                    Job::Resolve { rel, keep_here } => crate::preset_sync::resolve(&store, &rel, keep_here),
                    Job::Copy(name) => {
                        let to = slicer.other().load()?;
                        let existed = to.user.iter().any(|p| p.name == name);
                        let (path, parent) = crate::new_filament::copy_to(&store, &to, &name, &machine, true)?;
                        Ok(format!(
                            "{} \"{name}\" in {} on top of \"{parent}\" ({}). It shows after {} restarts.",
                            if existed { "Replaced" } else { "Created" },
                            to.slicer.name(),
                            path.display(),
                            to.slicer.name()
                        ))
                    }
                    Job::Get(names) => {
                        let from = slicer.other().load()?;
                        each(&names, "Copied", &format!("from {} into {}", from.slicer.name(), slicer.name()), |n| {
                            crate::new_filament::copy_to(&from, &store, n, &machine, true).map(|_| ())
                        })
                    }
                    Job::Standalone(names) => {
                        if crate::watch::slicer_running(slicer) {
                            return Err(anyhow::anyhow!("close {} first", slicer.name()));
                        }
                        each(&names, "Fixed", "for OrcaSlicer's CFS sync (old versions backed up)", |n| {
                            crate::new_filament::make_standalone(&store, n).map(|_| ())
                        })
                    }
                    Job::Rename { old, new, printer, cloud } => {
                        let new = new.trim().to_string();
                        let r = crate::new_filament::rename(&store, &old, &new)?;
                        let mut msg = format!("Renamed \"{old}\" to \"{new}\" (backup in {}).", r.backup.display());
                        if !r.children.is_empty() {
                            msg += &format!(" {} preset(s) based on it now name the new one.", r.children.len());
                        }
                        match (&r.old_cloud_id, &store.login, cloud) {
                            (Some(id), Some(login), true) => match crate::cloud::delete(login, id) {
                                Ok(()) => msg += " Old cloud copy deleted; the new name uploads at the slicer's next sync.",
                                Err(e) => msg += &format!(" Old cloud copy NOT deleted ({e:#}); Creality Print may download it again under the old name."),
                            },
                            (Some(_), None, _) => msg += " Not logged in: the old cloud copy is still there.",
                            _ => {}
                        }
                        crate::printer_record::preset_renamed(&old, &new);
                        match crate::inventory::Inventory::load() {
                            Ok(mut inv) => {
                                let n = inv.rename_preset(&old, &new);
                                if n > 0 {
                                    match inv.save() {
                                        Ok(()) => msg += &format!(" {n} spool(s) moved to the new name."),
                                        Err(e) => msg += &format!(" Spools NOT changed: {e:#}"),
                                    }
                                }
                            }
                            Err(e) => msg += &format!(" Spools NOT changed: {e:#}"),
                        }
                        match crate::calibration::Log::rename(&old, &new) {
                            Ok(true) => msg += " Calibration log moved too.",
                            Ok(false) => {}
                            Err(e) => msg += &format!(" Calibration log NOT changed: {e:#}"),
                        }
                        if !printer.is_empty() {
                            let store = CpStore::open(slicer, &root)?;
                            let p = store.find(&new).ok_or_else(|| anyhow::anyhow!("no preset {new}"))?;
                            let color = cp_store::first_str(store.resolve(p).get("default_filament_colour"))
                                .filter(|c| c.len() == 7)
                                .unwrap_or_else(|| "#000000".into());
                            match crate::printer_db::add_filament_replacing(&host, &store, &new, &slot_edit::display_name(&new), &color, &printer) {
                                Ok(m) => msg += &format!(" {m}"),
                                Err(e) => msg += &format!(" Printer list NOT changed: {e:#}"),
                            }
                        }
                        Ok(msg)
                    }
                    Job::Delete { name, printer, cloud } => {
                        let b = crate::new_filament::delete(&store, &name)?;
                        let mut msg = format!("Deleted preset \"{name}\" (backup in {}).", b.display());
                        if let (Some(id), Some(login)) = (cloud, &store.login) {
                            match crate::cloud::delete(login, &id) {
                                Ok(()) => msg += " Deleted from the cloud.",
                                Err(e) => msg += &format!(" Cloud copy NOT deleted: {e:#}"),
                            }
                        }
                        if !printer.is_empty() {
                            match crate::printer_db::clean_list(&host, &printer, &[]) {
                                Ok(m) => msg += &format!(" {m}"),
                                Err(e) => msg += &format!(" Printer list NOT changed: {e:#}"),
                            }
                        }
                        Ok(msg)
                    }
                }
            };
            let _ = tx.send(run().map_err(|e| format!("{e:#}")));
        });
        self.notice = None;
        self.job_error = None;
        self.job_rx = Some(rx);
    }

    fn receive_job(&mut self) {
        let Some(rx) = &self.job_rx else { return };
        let Ok(res) = rx.try_recv() else { return };
        self.job_rx = None;
        let ok = res.is_ok();
        if let Some(h) = self.calib.as_mut().filter(|h| h.working) {
            match &res {
                Ok(m) => h.saved(m),
                Err(e) => h.failed(e),
            }
            if let Ok(m) = &res {
                self.notice = Some(m.clone());
            }
            self.refresh();
            return;
        }
        match res {
            Ok(m) => self.notice = Some(m),
            Err(e) => {
                if let Some(c) = &mut self.cal {
                    c.working = false;
                    c.error = Some(e.clone());
                }
                if let Some(c) = &mut self.compare {
                    c.working = false;
                    c.error = Some(e.clone());
                }
                if let Some(t) = &mut self.tidy {
                    t.working = false;
                }
                self.job_error = Some(e);
            }
        }
        if ok {
            self.cal = None;
            self.compare = None;
            self.tidy = None;
        }
        self.refresh();
    }
}

impl App {
    /// Under the top bar: what the last filament sync with the shared folder did, what waits, and
    /// filaments changed on two computers.
    fn sync_bar(&mut self, ui: &mut egui::Ui) {
        let name = self.settings.slicer.name();
        if let Some(m) = self.sync_msg.clone() {
            ui.horizontal_wrapped(|ui| {
                ui.label(m);
                if ui.small_button("OK").clicked() {
                    self.sync_msg = None;
                }
            });
        }
        let Some(r) = &self.sync else { return };
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        if !r.waiting.is_empty() {
            let n = r.waiting.len();
            ui.colored_label(
                sev_color(ui, Severity::Warn),
                format!("{n} filament{} from other computers will be copied here when {name} is closed (it writes its own copies back when it closes).", plural(n)),
            )
            .on_hover_text(r.waiting.join("\n"));
        }
        if !r.conflicts.is_empty() {
            let n = r.conflicts.len();
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(
                    sev_color(ui, Severity::Warn),
                    format!("⚠ {n} filament{} changed both here and on another computer. Nothing was overwritten.", plural(n)),
                );
                if ui.button("Choose…").on_hover_text("See both versions and keep one").clicked() {
                    self.show_conflicts = true;
                    self.conflict_sel = 0;
                }
            });
            if self.show_conflicts {
                self.conflicts_window(ui.ctx());
            }
        }
    }

    fn conflicts_window(&mut self, ctx: &egui::Context) {
        let Some(r) = &self.sync else { return };
        if r.conflicts.is_empty() {
            return;
        }
        let busy = self.changing() || self.rx.is_some();
        let close_first = format!("Close {} first: it would write its own copy back when it closes.", self.settings.slicer.name());
        let slicer_open = self.slicer_open;
        let mut open = true;
        let mut job = None;
        let sel = self.conflict_sel.min(r.conflicts.len() - 1);
        egui::Window::new("Changed on two computers").open(&mut open).default_width(620.0).collapsible(false).show(ctx, |ui| {
            ui.label("These filaments were changed here and on another computer since they were last shared. Keep one version; the other goes to a backup.");
            ui.separator();
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    ui.set_width(200.0);
                    egui::ScrollArea::vertical().id_salt("conflict-list").max_height(380.0).show(ui, |ui| {
                        for (n, c) in r.conflicts.iter().enumerate() {
                            let text = format!("{}\n   {} setting{}", c.name, c.diffs.len(), if c.diffs.len() == 1 { "" } else { "s" });
                            if ui.selectable_label(n == sel, text).clicked() {
                                self.conflict_sel = n;
                            }
                        }
                    });
                });
                ui.separator();
                ui.vertical(|ui| {
                    let c = &r.conflicts[sel];
                    ui.strong(&c.name);
                    ui.add_space(4.0);
                    egui::ScrollArea::vertical().id_salt("conflict-detail").max_height(320.0).show(ui, |ui| {
                        egui::Grid::new(("conflict", &c.rel)).striped(true).num_columns(3).show(ui, |ui| {
                            ui.label(RichText::new("Setting").weak());
                            ui.label(RichText::new("This computer").weak());
                            ui.label(RichText::new("Shared folder").weak());
                            ui.end_row();
                            for (k, here, there) in &c.diffs {
                                ui.monospace(k);
                                ui.label(here);
                                ui.label(there);
                                ui.end_row();
                            }
                        });
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if gated(ui, &[(busy, BUSY)], egui::Button::new("Keep this computer's"))
                            .on_hover_text("Copy this computer's version to the shared folder; the other computers get it next")
                            .clicked()
                        {
                            job = Some(Job::Resolve { rel: c.rel.clone(), keep_here: true });
                        }
                        if gated(ui, &[(busy, BUSY), (slicer_open, &close_first)], egui::Button::new("Keep the shared folder's"))
                            .on_hover_text("Copy the shared folder's version over this computer's")
                            .clicked()
                        {
                            job = Some(Job::Resolve { rel: c.rel.clone(), keep_here: false });
                        }
                    });
                });
            });
        });
        if !open {
            self.show_conflicts = false;
        }
        if let Some(j) = job {
            self.run_job(j);
        }
    }
}

impl App {
    /// Every 2 s: is the slicer running, and has it changed preset files since the last load?
    fn poll_slicer_files(&mut self, ctx: &egui::Context) {
        const EVERY: std::time::Duration = std::time::Duration::from_secs(2);
        ctx.request_repaint_after(EVERY);
        if let Some(rx) = &self.running_rx {
            if let Ok(b) = rx.try_recv() {
                let closed = self.slicer_open && !b;
                self.slicer_open = b;
                if !b {
                    self.restart_needed = false;
                }
                self.running_rx = None;
                // Filaments from other computers waited for the slicer to close: bring them in now.
                if closed && self.rx.is_none() && self.sync.as_ref().is_some_and(|r| !r.waiting.is_empty()) {
                    self.refresh();
                }
            }
        }
        if self.watch_at.elapsed() < EVERY {
            return;
        }
        self.watch_at = std::time::Instant::now();
        if self.running_rx.is_none() {
            let (tx, rx) = channel();
            let slicer = self.settings.slicer;
            std::thread::spawn(move || {
                let _ = tx.send(crate::watch::slicer_running(slicer));
            });
            self.running_rx = Some(rx);
        }
        self.slicer_machine = self.data.as_ref().and_then(|d| d.store.machine_in_slicer());
        // The app's own writes are followed by a reload; don't report them as the slicer's.
        if self.rx.is_some() || self.job_rx.is_some() || self.wizard_rx.is_some() {
            return;
        }
        self.receive_send();
        let Some(d) = self.data.as_mut() else { return };
        let snap = crate::watch::snapshot(&d.watch_dirs);
        let shared = crate::shared::folder().is_some();
        if snap != d.seen {
            self.ext = crate::watch::changes(&d.store, &d.watch_dirs);
            d.seen = snap;
            // Any change, even one that undoes an earlier one (a filament added and deleted again
            // since the list was loaded): the shared folder may have the earlier state.
            self.send_pending |= shared;
        } else if self.send_pending && self.send_rx.is_none() && shared {
            // The folder stayed the same for one check: the slicer has finished saving. Send only;
            // nothing is written into the slicer's folder (changes from elsewhere wait as when it's open).
            self.send_pending = false;
            let store = CpStore { slicer: d.store.slicer, root: d.store.root.clone(), user_id: d.store.user_id.clone(), ..Default::default() };
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let _ = tx.send(crate::preset_sync::sync(&store, true));
            });
            self.send_rx = Some(rx);
        }
    }

    /// What sending the slicer's own changes to the shared folder did.
    fn receive_send(&mut self) {
        let Some(rx) = &self.send_rx else { return };
        let Ok(res) = rx.try_recv() else { return };
        self.send_rx = None;
        match res {
            Err(e) => self.errors.push(format!("Sharing filaments: {e:#}")),
            Ok(None) => {}
            Ok(Some(r)) => {
                self.errors.extend(r.problems.iter().map(|p| format!("Sharing filaments: {p}")));
                // Only what was sent: what waits and what conflicts comes with the next full sync.
                if let Some(m) = r.summary(self.settings.slicer) {
                    self.sync_msg = Some(m);
                }
            }
        }
        // Our own files in the shared folder are not another computer's change.
        self.presets_seen = crate::shared::presets_stamp();
    }

    /// Under the top bar: the slicer is open, and/or it changed presets since the last load.
    fn slicer_bar(&mut self, ui: &mut egui::Ui) {
        let name = self.settings.slicer.name();
        let cloud_sync = if self.settings.slicer == Slicer::CrealityPrint { self.data.as_ref().and_then(|d| d.store.sync_user_presets) } else { None };
        let shared = crate::shared::folder().is_some();
        let here = self.machine();
        if let Some(there) = self.slicer_machine.clone().filter(|m| *m != here && self.hidden_machine.as_ref() != Some(m)) {
            let text = format!(
                "{name} is set to {there}, but this app is set to {here}. Your filaments for {here} don't show up in {name} that way, \
                 and syncing the CFS there picks other filaments. Choose {here} in {name}, or change the printer in ⚙ Settings here."
            );
            if theme::banner(ui, &text, sev_color(ui, Severity::Warn), true) {
                self.hidden_machine = Some(there);
            }
        }
        if cloud_sync == Some(false) && !shared && !self.settings.hide_sync_off_note {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(
                    sev_color(ui, Severity::Warn),
                    "Filaments made on other computers don't show up here, and the ones made here stay on this computer: \
                     no shared folder is set and \"Sync user presets\" is off in Creality Print.",
                )
                .on_hover_text(
                    "Share them through a folder every computer can reach (⚙ Settings → Share between computers), or through the \
                     Creality cloud (\"Sync user presets\" in Creality Print → Preferences, then restart Creality Print). \
                     With only one computer, hide this note.",
                );
                if ui.small_button("Hide").on_hover_text("Don't show this again on this computer (Settings can show it again)").clicked() {
                    self.settings.hide_sync_off_note = true;
                    self.settings.save();
                }
            });
        }
        if cloud_sync == Some(true) && shared && !self.settings.hide_both_sync_note {
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(
                    sev_color(ui, Severity::Warn),
                    "Filaments go between computers twice: through the shared folder and through the Creality cloud. \
                     Turn off \"Sync user presets\" in Creality Print → Preferences so the two don't undo each other's changes.",
                )
                .on_hover_text("The shared folder does the same job without the cloud. Keep the cloud only if a computer without the shared folder needs these filaments.");
                if ui.small_button("Hide").on_hover_text("Don't show this again on this computer (Settings can show it again)").clicked() {
                    self.settings.hide_both_sync_note = true;
                    self.settings.save();
                }
            });
        }
        self.sync_bar(ui);
        if self.slicer_open && self.restart_needed {
            ui.colored_label(
                sev_color(ui, Severity::Warn),
                format!("Restart {name} to see the changes made here. (It reads presets only at startup; your changes are kept.)"),
            );
        }
        if self.ext.is_empty() {
            return;
        }
        let loading = self.rx.is_some();
        ui.horizontal_wrapped(|ui| {
            let n = self.ext.len();
            ui.colored_label(
                sev_color(ui, Severity::Warn),
                format!("⚠ {name} changed {n} preset{} since the list was loaded.", if n == 1 { "" } else { "s" }),
            );
            if ui.button("Show changes…").clicked() {
                self.show_ext = true;
                self.ext_sel = 0;
            }
            if gated(ui, &[(loading, BUSY)], egui::Button::new("Reload")).on_hover_text("Read the presets again (the same as ⟳ Refresh)").clicked() {
                self.notice = None;
                self.refresh();
            }
        });
        if self.show_ext {
            let mut open = true;
            let mut reload = false;
            egui::Window::new(format!("Changed in {name}"))
                .open(&mut open)
                .default_width(520.0)
                .collapsible(false)
                .show(ui.ctx(), |ui| {
                    ui.label(format!("{name} changed these presets since the list was loaded. Reload to work with the new values."));
                    ui.separator();
                    let sel = self.ext_sel.min(self.ext.len() - 1);
                    ui.horizontal_top(|ui| {
                        ui.vertical(|ui| {
                            ui.set_width(200.0);
                            egui::ScrollArea::vertical().id_salt("ext-list").max_height(380.0).show(ui, |ui| {
                                for (n, c) in self.ext.iter().enumerate() {
                                    let what = match &c.kind {
                                        crate::watch::Kind::Added => "new".to_string(),
                                        crate::watch::Kind::Removed => "deleted".to_string(),
                                        crate::watch::Kind::Edited(d) => format!("{} setting{}", d.len(), if d.len() == 1 { "" } else { "s" }),
                                        crate::watch::Kind::Synced(_) => "uploaded".to_string(),
                                    };
                                    let text = format!("{}\n   {what}", c.name);
                                    if ui.selectable_label(n == sel, text).clicked() {
                                        self.ext_sel = n;
                                    }
                                }
                            });
                        });
                        ui.separator();
                        ui.vertical(|ui| {
                            let c = &self.ext[sel];
                            ui.strong(&c.name);
                            ui.add_space(4.0);
                            egui::ScrollArea::vertical().id_salt("ext-detail").max_height(360.0).show(ui, |ui| match &c.kind {
                                crate::watch::Kind::Edited(diffs) => {
                                    egui::Grid::new(("ext", &c.name)).striped(true).num_columns(4).show(ui, |ui| {
                                        for (k, old, new) in diffs {
                                            ui.monospace(k);
                                            ui.label(old);
                                            ui.label("→");
                                            ui.label(RichText::new(new).strong());
                                            ui.end_row();
                                        }
                                    });
                                }
                                crate::watch::Kind::Added => {
                                    ui.label(format!("A new preset in {name}. Reload to see it in the list."));
                                }
                                crate::watch::Kind::Removed => {
                                    ui.label(format!("Deleted in {name}."));
                                }
                                crate::watch::Kind::Synced(id) => {
                                    ui.label(format!("{name} uploaded it to the cloud (id {id}). No settings changed."));
                                }
                            });
                        });
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if gated(ui, &[(loading, BUSY)], egui::Button::new("Reload")).clicked() {
                            reload = true;
                        }
                        if ui.button("Close").clicked() {
                            self.show_ext = false;
                        }
                    });
                });
            if !open {
                self.show_ext = false;
            }
            if reload {
                self.show_ext = false;
                self.notice = None;
                self.refresh();
            }
        }
    }

    /// Printing or paused, as of the last poll.
    fn printing(&self) -> bool {
        crate::printer::is_busy(self.data.as_ref().and_then(|d| d.printer.as_ref()).and_then(|p| p.print_state.as_deref()))
    }

    /// Asks the printer what it is doing every 15 s: shown in the CFS panel, and printer actions
    /// lock and unlock with prints.
    fn poll_print_state(&mut self, ctx: &egui::Context) {
        const EVERY: std::time::Duration = std::time::Duration::from_secs(15);
        if let Some(rx) = &self.state_rx {
            if let Ok((host, r)) = rx.try_recv() {
                self.state_rx = None;
                if let (true, Ok(st), Some(p)) = (host == self.host, r, self.data.as_mut().and_then(|d| d.printer.as_mut())) {
                    p.print_state = Some(st.state.clone());
                    p.status = Some(st);
                }
            }
        }
        let has_printer = self.data.as_ref().is_some_and(|d| d.printer.is_some());
        if self.state_rx.is_none() && self.rx.is_none() && has_printer && !self.host.trim().is_empty() && self.state_at.elapsed() >= EVERY {
            let host = self.host.clone();
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let r = crate::printer::print_status(&host);
                let _ = tx.send((host, r));
            });
            self.state_rx = Some(rx);
            self.state_at = std::time::Instant::now();
        }
        ctx.request_repaint_after(EVERY);
    }

    fn extra_windows(&mut self, ctx: &egui::Context) {
        if crate::shared::folder().is_some() {
            // Notice changes saved on another computer even while nobody touches this window.
            ctx.request_repaint_after(std::time::Duration::from_secs(3));
            if self.inventory.changed_elsewhere() {
                self.inventory = Inventory::load().unwrap_or_default();
            }
            // Another computer saved filaments there (or the folder is back): sync them.
            let stamp = crate::shared::presets_stamp();
            let idle = self.rx.is_none() && self.job_rx.is_none() && self.wizard_rx.is_none() && self.send_rx.is_none() && self.data.is_some();
            if stamp.is_some() && stamp != self.presets_seen && idle {
                self.presets_seen = stamp;
                self.refresh();
            }
        }
        let busy = self.changing();
        let printing = self.printing();
        let nozzle = self.nozzle();
        if let (Some(h), Some(d)) = (&mut self.calib, &self.data) {
            let mut open = true;
            let on_printer = |name: &str| d.rows.iter().any(|r| r.local.is_some_and(|i| d.store.user[i].name == name) && !r.printer.is_empty());
            let save = ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("calibrate"), own_window("Calibrate", [980.0, 720.0]), |ui, _| {
                let r = egui::CentralPanel::default().frame(theme::bar(ui, egui::Margin::same(12))).show(ui, |ui| h.ui(ui, &d.store, &nozzle, &on_printer, printing)).inner;
                if ui.ctx().input(|i| i.viewport().close_requested()) {
                    open = false;
                }
                r
            });
            if !open && !h.working {
                self.calib = None;
            } else if let Some(s) = save {
                if busy {
                    h.failed("another change is still running; try again in a moment");
                } else {
                    self.run_job(Job::Save(s));
                }
            }
        }
        if let Some(c) = &mut self.compare {
            let mut open = true;
            let save = c.show(ctx, &mut open);
            if !open && !c.working {
                self.compare = None;
            } else if let Some(s) = save {
                if !busy {
                    self.run_job(Job::Save(s));
                }
            }
        }
        if let Some(c) = &mut self.cal {
            let mut open = true;
            let save = c.show(ctx, &mut open, printing);
            if !open && !c.working {
                self.cal = None;
            } else if let Some(s) = save {
                c.working = true;
                if !busy {
                    self.run_job(Job::Save(s));
                }
            }
        }
        if self.about {
            let mut open = true;
            let available = self.updater.available.as_ref().map(|u| u.version.clone());
            if crate::about::show(ctx, &mut open, available.as_deref()) {
                self.updater.open = true;
                if available.is_none() && !self.updater.busy() {
                    self.updater.check();
                }
            }
            self.about = open;
        }
        let mut check = !self.settings.skip_update_check;
        let mut changed = false;
        if self.updater.show(ctx, &mut check, &mut changed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if changed {
            self.settings.skip_update_check = !check;
            self.settings.save();
        }
        if let Some(a) = &mut self.access {
            let mut open = true;
            a.show(ctx, &self.host, &mut open);
            if !open {
                self.access = None;
            }
        }
        if self.settings_win.is_some() {
            let mut open = true;
            let loading = self.rx.is_some();
            let machine = self.machine();
            let machines = self.data.as_ref().map(|d| d.store.machines.clone()).unwrap_or_default();
            let cloud_sync = self.data.as_ref().and_then(|d| d.store.sync_user_presets);
            let win = self.settings_win.as_mut().unwrap();
            let out = win.show(ctx, &mut open, &mut self.settings, crate::settings_ui::Ctx { host: &mut self.host, machines: &machines, machine, loading, cloud_sync });
            if !open {
                self.settings_win = None;
            }
            if out.brands {
                crate::printer_db::set_custom_brands(!self.settings.generic_brand_only);
            }
            if out.data_moved {
                self.inventory = Inventory::load().unwrap_or_default();
                if let Some(sp) = &mut self.spools {
                    sp.reload();
                }
                if let Some(h) = &mut self.calib {
                    h.reload_log();
                }
            }
            if out.open_access && self.access.is_none() {
                self.access = Some(crate::access::Access::new());
            }
            if out.open_updates {
                self.updater.open = true;
                if self.updater.available.is_none() && !self.updater.busy() {
                    self.updater.check();
                }
            }
            if out.refresh && !loading {
                self.notice = None;
                self.refresh();
            }
        }
        if let Some(t) = &mut self.tidy {
            let mut open = true;
            let req = t.show(ctx, &self.host, &mut open, printing);
            if !open && !t.working {
                self.tidy = None;
            } else if let Some(r) = req {
                t.working = true;
                if !busy {
                    self.run_job(Job::Tidy(r));
                }
            }
        }
        if let (Some(sp), Some(d)) = (&mut self.spools, &self.data) {
            let mut open = true;
            ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("spools"), own_window("Spools", [1260.0, 640.0]), |ui, _class| {
                egui::CentralPanel::default().frame(theme::bar(ui, egui::Margin::same(12))).show(ui, |ui| sp.ui(ui, &d.store, d.printer.as_ref()));
                if ui.ctx().input(|i| i.viewport().close_requested()) {
                    open = false;
                }
            });
            let req = sp.load_request.take();
            if !open {
                self.spools = None;
                self.inventory = Inventory::load().unwrap_or_default();
            }
            if let Some((id, slot)) = req {
                self.load_spool(id, slot);
            }
        }
    }
}

/// A separate OS window (resizable, movable outside the main window) with the app icon.
fn own_window(title: &str, size: [f32; 2]) -> egui::ViewportBuilder {
    let mut b = egui::ViewportBuilder::default().with_title(title).with_inner_size(size).with_app_id("filament-manager");
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon-256.png")) {
        b = b.with_icon(icon);
    }
    b
}

impl App {
    /// Write a CFS slot from a spool's preset and colour (same path as the slot editor).
    fn load_spool(&mut self, id: u32, slot: Slot) {
        let fail = |app: &mut App, e: String| {
            if let Some(sp) = &mut app.spools {
                sp.loading_slot = false;
            }
            app.errors.push(e);
        };
        if self.write_rx.is_some() {
            return fail(self, "another slot change is still running".into());
        }
        let Some(d) = &self.data else { return };
        let Some(snap) = &d.printer else { return fail(self, "printer not loaded".into()) };
        let spool = crate::inventory::Inventory::load().ok().and_then(|i| i.spools.into_iter().find(|s| s.id == id));
        let Some(spool) = spool else { return fail(self, format!("spool {id} not found")) };
        let Some(preset) = d.store.find(&spool.preset) else {
            return fail(self, format!("spool {id}: preset \"{}\" not found in {}", spool.preset, d.store.slicer.name()));
        };
        let w = match slot_edit::from_preset(&d.store, preset, snap, &slot, &spool.color) {
            Ok((w, _)) => w,
            Err(e) => return fail(self, format!("{e:#}")),
        };
        let loc = crate::ui_extra::slot_location(&slot);
        let host = self.host.clone();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let res = printer::write_slot(&host, &w)
                .and_then(|(before, after)| slot_edit::log_change(&host, before.as_ref(), &w, &after).map(|p| (after, p)))
                .map_err(|e| format!("{e:#}"));
            let _ = tx.send(res);
        });
        self.notice = None;
        self.pending_load = Some((id, loc));
        self.write_rx = Some(rx);
    }
}

fn d_name(d: &Loaded, local: usize) -> String {
    d.store.user[local].name.clone()
}

impl App {
    /// The line at the bottom: how many filaments are where.
    fn status_bar(&self, ui: &mut egui::Ui) {
        let frame = theme::bar(ui, egui::Margin::symmetric(12, 5));
        egui::Panel::bottom("status").frame(frame).show(ui, |ui| {
            let Some(d) = &self.data else {
                ui.small(if self.rx.is_some() { "Loading…" } else { "Nothing loaded" });
                return;
            };
            let mut parts = vec![format!("{} local", d.store.user.len())];
            if let Some(c) = &d.cloud {
                parts.push(format!("{} cloud", c.iter().filter(|i| i.is_filament()).count()));
            }
            parts.push(match &d.printer {
                Some(p) => format!("{} on the printer ({} user)", p.materials.len(), p.materials.iter().filter(|m| m.is_user()).count()),
                None => "printer not loaded".into(),
            });
            ui.label(RichText::new(parts.join("  ·  ")).small().weak());
        });
    }

    /// The CFS slots, one card each, and what the printer is doing. Returns the slot to edit.
    fn cfs_panel(&self, ui: &mut egui::Ui) -> Option<Slot> {
        let mut edit = None;
        ui.heading("CFS");
        let Some(snap) = self.data.as_ref().and_then(|d| d.printer.as_ref()) else {
            ui.weak(if self.rx.is_some() { "Loading…" } else { "printer not loaded" });
            return None;
        };
        let mut facts = vec![];
        if snap.cfs_connected == Some(false) {
            facts.push("not connected".to_string());
        }
        if let Some(h) = snap.humidity {
            facts.push(format!("Humidity {h:.0} %"));
        }
        if let Some(a) = snap.auto_refill {
            facts.push(format!("Auto-refill {}", if a { "on" } else { "off" }));
        }
        if !facts.is_empty() {
            ui.weak(facts.join("  ·  "));
        }
        ui.add_space(4.0);

        let all: Vec<&Slot> = snap.slots.iter().chain(snap.external.iter()).collect();
        let names: Vec<String> = all.iter().map(|s| s.label()).collect();
        let in_group = |s: &Slot| s.loaded && !s.external;
        let groups: Vec<Vec<usize>> = (0..all.len())
            .map(|i| {
                let s = all[i];
                if !in_group(s) {
                    return vec![];
                }
                (0..all.len()).filter(|&j| in_group(all[j]) && (j == i || printer::same_refill_group(&all[j].rfid, &all[j].color, s))).collect()
            })
            .collect();
        // Room for the refill bracket, only when there is one to draw.
        let gutter = if groups.iter().any(|g| g.len() > 1) { 20 } else { 0 };
        let gutter_x = ui.min_rect().left() + 7.0;
        let printing = self.printing();
        let mut rows: Vec<(f32, String, Vec<usize>)> = vec![];
        egui::Frame::new().inner_margin(egui::Margin { left: gutter, ..Default::default() }).show(ui, |ui| {
            for (s, group) in all.iter().zip(groups) {
                let mut card = theme::card(ui).inner_margin(egui::Margin::symmetric(10, 8));
                if printing && s.selected && s.loaded {
                    card = card.stroke(egui::Stroke::new(1.5, theme::accent(ui)));
                }
                let r = card.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    if self.slot_card(ui, s) {
                        edit = Some((*s).clone());
                    }
                });
                rows.push((r.response.rect.center().y, s.label(), group));
            }
        });
        refill_bracket(ui, gutter_x, &rows, &names);
        ui.add_space(8.0);
        if let Some(st) = &snap.status {
            theme::card(ui).show(ui, |ui| {
                ui.set_width(ui.available_width());
                print_status_ui(ui, st);
            });
        } else if let Some(st) = &snap.print_state {
            ui.label(format!("Printer: {st}"));
        }
        edit
    }

    /// What one slot holds; true when Edit was clicked.
    fn slot_card(&self, ui: &mut egui::Ui, s: &Slot) -> bool {
        ui.horizontal(|ui| {
            dot(ui, if s.loaded { hex_color(&s.color) } else { None });
            ui.label(RichText::new(s.label()).small().weak());
            let name = match (s.loaded, s.name.as_str()) {
                (false, _) => "empty",
                (true, "") => "(unknown)",
                (true, n) => n,
            };
            let text = if s.loaded { theme::bold(name) } else { RichText::new(name).weak() };
            ui.add(egui::Label::new(text).truncate()).on_hover_text(name);
        });
        if !s.loaded {
            return false;
        }
        let mut clicked = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} · {:.0}–{:.0} °C", s.material_type, s.min_temp, s.max_temp)).small().weak());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let blocked = [
                    (s.external, "Set the spool holder's filament on the printer's touchscreen."),
                    (self.editor.is_some(), "A slot editor is already open."),
                    (self.write_rx.is_some(), BUSY),
                ];
                clicked = gated(ui, &blocked, egui::Button::new(RichText::new("Edit").small())).clicked();
            });
        });
        let loc = crate::ui_extra::slot_location(s);
        if let Some(sp) = self.inventory.spools.iter().find(|x| !x.empty && x.location == loc) {
            theme::level(ui, sp.percent() as f32 / 100.0);
            ui.label(RichText::new(format!("spool #{} · {:.0} g left", sp.id, sp.remaining_g)).small().weak());
        }
        clicked
    }
}

/// The "what is the printer doing" block at the bottom of the CFS panel.
fn print_status_ui(ui: &mut egui::Ui, st: &crate::printer::PrintStatus) {
    use crate::printer::duration_label;
    let busy = crate::printer::is_busy(Some(&st.state));
    ui.label(theme::bold(st.state_label()));
    if busy || st.state == "complete" {
        if let Some(f) = &st.file {
            let short = f.strip_suffix(".gcode").unwrap_or(f);
            ui.add(egui::Label::new(short).truncate()).on_hover_text(f);
        }
    }
    if busy {
        if let Some(p) = st.progress {
            let mut text = format!("{p:.0} %");
            if let Some((l, t)) = st.layer {
                text += &format!(" · layer {l}/{t}");
            }
            theme::progress(ui, (p / 100.0) as f32);
            ui.label(text);
        }
        if let Some(left) = st.left_s {
            let done = chrono::Local::now() + chrono::Duration::seconds(left);
            ui.label(format!("{} left · done about {}", duration_label(left), done.format("%H:%M")));
        }
        if let Some(e) = st.elapsed_s {
            let mut text = format!("Printing for {}", duration_label(e));
            if let Some(sp) = st.speed_pct.filter(|&sp| sp != 100) {
                text += &format!(" · speed {sp} %");
            }
            ui.small(text);
        }
    }
    let temp = |(c, t): (f64, f64)| if t > 0.0 { format!("{c:.0}/{t:.0} °C") } else { format!("{c:.0} °C") };
    let mut temps = vec![];
    if let Some(n) = st.nozzle {
        temps.push(format!("Nozzle {}", temp(n)));
    }
    if let Some(b) = st.bed {
        temps.push(format!("Bed {}", temp(b)));
    }
    if !temps.is_empty() {
        ui.small(temps.join(" · "));
    }
}
