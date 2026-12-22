mod compare;
mod details;
mod plots;
mod sidebar;
mod theme;
mod tiles;
mod track;
mod vehicle;

use ardulog::analysis::Analysis;
use ardulog::dataflash::Log;
use ardulog::export::Format;
use ardulog::library::{self, Entry, Settings};
use chrono::{DateTime, Local};
use eframe::egui::{self, RichText};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// An open log and everything the user has set up for viewing it.
pub struct Document {
    pub path: PathBuf,
    pub log: Arc<Log>,
    pub analysis: Arc<Analysis>,
    pub plots: plots::Plots,
    /// The moment selected in all views, in seconds from the start of the log.
    pub cursor: f64,
    track: track::TrackView,
    tab: Tab,
    events: details::EventFilter,
    params: details::ParamFilter,
    reference: Option<Box<compare::Reference>>,
    include_location: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Overview,
    Events,
    Plots,
    Track,
    Parameters,
    Compare,
}

/// Results from background threads.
enum Done {
    Scanned(PathBuf, Result<Vec<Entry>, String>),
    Opened(PathBuf, Result<Box<Document>, String>),
    Compared(Arc<Analysis>, Result<Option<Box<compare::Reference>>, String>),
    Exported(Result<Option<PathBuf>, String>),
    PickedFile(Option<PathBuf>),
    PickedFolder(Option<PathBuf>),
}

pub struct App {
    settings: Settings,
    tiles: tiles::TileStore,
    map: tiles::MapStyle,
    vehicle: vehicle::VehicleView,
    show_vehicle: bool,
    library: Result<Vec<Entry>, String>,
    list: sidebar::LogList,
    sidebar_visible: Option<bool>,
    scanning: bool,
    comparing: bool,
    exporting: bool,
    exported: Option<PathBuf>,
    doc: Option<Box<Document>>,
    /// The file being opened; a later request supersedes an earlier one.
    opening: Option<PathBuf>,
    picking: bool,
    error: Option<String>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    ctx: egui::Context,
}

fn read_log(path: &Path) -> Result<(Log, Analysis), String> {
    let data = std::fs::read(path).map_err(|e| format!("Cannot read this file: {e}"))?;
    let log = Log::parse(data)?;
    let analysis = Analysis::new(&log);
    Ok((log, analysis))
}

fn open_document(path: &Path) -> Result<Box<Document>, String> {
    let (log, analysis) = read_log(path)?;
    let plots = plots::Plots::new(&log);
    let track = track::TrackView::new(&log);
    Ok(Box::new(Document {
        path: path.to_path_buf(),
        log: Arc::new(log),
        analysis: Arc::new(analysis),
        plots,
        cursor: 0.0,
        track,
        tab: Tab::Overview,
        events: Default::default(),
        params: Default::default(),
        reference: None,
        include_location: false,
    }))
}

pub fn date_text(utc: Option<i64>) -> String {
    utc.and_then(|t| DateTime::from_timestamp(t, 0))
        .map_or("Unknown date".into(), |t| t.with_timezone(&Local).format("%-d %b %Y, %H:%M").to_string())
}

pub fn size_text(bytes: u64) -> String {
    if bytes >= 1_000_000 { format!("{:.1} MB", bytes as f64 / 1e6) } else { format!("{:.0} kB", bytes as f64 / 1e3) }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn reveal(path: &Path) {
    let mut c;
    if cfg!(target_os = "macos") {
        c = std::process::Command::new("open");
        if path.is_file() {
            c.arg("-R");
        }
        c.arg(path);
    } else if cfg!(windows) {
        c = std::process::Command::new("explorer");
        c.arg(if path.is_file() { path.parent().unwrap_or(path) } else { path });
    } else {
        c = std::process::Command::new("xdg-open");
        c.arg(if path.is_file() { path.parent().unwrap_or(path) } else { path });
    }
    let _ = c.spawn();
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, open: Option<PathBuf>) -> App {
        theme::apply(&cc.egui_ctx);
        let (tx, rx) = channel();
        let settings = Settings::load();
        theme::appearance(&cc.egui_ctx, settings.dark);
        let mut app = App {
            tiles: Default::default(),
            map: tiles::MapStyle::from_name(&settings.map),
            settings,
            vehicle: vehicle::VehicleView::new(&cc.egui_ctx),
            show_vehicle: open.is_none(),
            library: Ok(Vec::new()),
            list: Default::default(),
            sidebar_visible: None,
            scanning: false,
            comparing: false,
            exporting: false,
            exported: None,
            doc: None,
            opening: None,
            picking: false,
            error: None,
            tx,
            rx,
            ctx: cc.egui_ctx.clone(),
        };
        app.rescan();
        if let Some(path) = open {
            app.open(path);
        }
        app
    }

    fn background(&self, work: impl FnOnce() -> Done + Send + 'static) {
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }

    fn rescan(&mut self) {
        self.scanning = true;
        let folder = self.settings.folder.clone();
        self.background(move || {
            let found = library::scan(&folder);
            Done::Scanned(folder, found)
        });
    }

    fn save_settings(&mut self) {
        if let Err(e) = self.settings.save() {
            self.error = Some(format!("Could not save settings and library labels: {e}"));
        }
    }

    fn open(&mut self, path: PathBuf) {
        self.error = None;
        self.opening = Some(path.clone());
        self.background(move || {
            // A damaged file must never leave the app waiting for an answer.
            let result = std::panic::catch_unwind(|| open_document(&path));
            Done::Opened(path, result.unwrap_or_else(|_| Err("This log is damaged in a way ArduLog cannot handle.".into())))
        });
    }

    fn compare(&mut self, path: Option<PathBuf>) {
        let Some(doc) = &mut self.doc else { return };
        if self.comparing {
            return;
        }
        self.comparing = true;
        self.show_vehicle = false;
        doc.track.pause();
        doc.tab = Tab::Compare;
        let current = doc.path.clone();
        let analysis = doc.analysis.clone();
        let dialog = path.is_none().then(|| {
            rfd::AsyncFileDialog::new().set_title("Choose reference flight").add_filter("ArduPilot log", &["bin", "BIN"]).pick_file()
        });
        self.background(move || {
            let path = path.or_else(|| pollster::block_on(dialog?).map(|f| f.path().to_path_buf()));
            let result = path.map(|path| {
                if current == path || current.canonicalize().is_ok_and(|p| Some(p) == path.canonicalize().ok()) {
                    return Err("Choose a different flight as the reference.".into());
                }
                std::panic::catch_unwind(|| {
                    let (_, other) = read_log(&path)?;
                    Ok(Box::new(compare::Reference::new(path, other, &analysis)))
                }).unwrap_or_else(|_| Err("This reference log is damaged.".into()))
            }).transpose();
            Done::Compared(analysis, result)
        });
    }

    fn export(&mut self, format: Format) {
        let Some(doc) = &mut self.doc else { return };
        let (log, analysis) = (doc.log.clone(), doc.analysis.clone());
        let location = std::mem::take(&mut doc.include_location);
        let (label, filename) = match format {
            Format::Report => ("Flight report", "flight-report.html"),
            Format::Telemetry => ("Telemetry", "telemetry.csv"),
        };
        let dialog = rfd::AsyncFileDialog::new()
            .set_title(label)
            .set_file_name(filename)
            .add_filter(label, &[format.extension()])
            .save_file();
        self.exported = None;
        self.exporting = true;
        self.background(move || {
            let result = pollster::block_on(dialog).map(|f| {
                format.save(f.path().to_path_buf(), &log, &analysis, location).map_err(|e| e.to_string())
            }).transpose();
            Done::Exported(result)
        });
    }

    fn pick_file(&mut self) {
        self.picking = true;
        let dialog = rfd::AsyncFileDialog::new().add_filter("ArduPilot log", &["bin", "BIN"]).pick_file();
        self.background(move || Done::PickedFile(pollster::block_on(dialog).map(|f| f.path().to_path_buf())));
    }

    fn pick_folder(&mut self) {
        self.picking = true;
        let dialog = rfd::AsyncFileDialog::new().set_directory(&self.settings.folder).pick_folder();
        self.background(move || Done::PickedFolder(pollster::block_on(dialog).map(|f| f.path().to_path_buf())));
    }

    fn handle_results(&mut self) {
        while let Ok(done) = self.rx.try_recv() {
            match done {
                Done::Scanned(folder, result) if folder == self.settings.folder => {
                    self.scanning = false;
                    self.library = result;
                }
                Done::Opened(path, result) if self.opening.as_ref() == Some(&path) => {
                    self.opening = None;
                    match result {
                        Ok(mut doc) => {
                            self.ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!("{} - ArduLog", file_name(&path))));
                            doc.track.charts = self.settings.replay_charts;
                            self.doc = Some(doc);
                            self.show_vehicle = false;
                        }
                        Err(e) => self.error = Some(format!("Could not open {}. {e}", file_name(&path))),
                    }
                }
                Done::Compared(analysis, result) => {
                    self.comparing = false;
                    // Reopening the same file starts a new flight view, not the old comparison.
                    if let Some(doc) = self.doc.as_mut().filter(|doc| Arc::ptr_eq(&doc.analysis, &analysis)) {
                        match result {
                            Ok(Some(reference)) => doc.reference = Some(reference),
                            Ok(None) => {}
                            Err(e) => self.error = Some(format!("Could not compare flights. {e}")),
                        }
                    }
                }
                Done::Exported(result) => {
                    self.exporting = false;
                    match result {
                        Ok(saved) => self.exported = saved,
                        Err(e) => self.error = Some(format!("Export failed. {e}")),
                    }
                }
                Done::PickedFile(path) => {
                    self.picking = false;
                    if let Some(p) = path {
                        self.open(p);
                    }
                }
                Done::PickedFolder(path) => {
                    self.picking = false;
                    if let Some(p) = path {
                        self.settings.folder = p;
                        self.save_settings();
                        self.rescan();
                    }
                }
                _ => {}
            }
        }
    }

    fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let icon = theme::icon(ui.ctx());
            ui.add(egui::Image::new(&icon).fit_to_exact_size(egui::vec2(38.0, 38.0)));
            ui.label(RichText::new("ArduLog").size(19.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button("Theme", |ui| {
                    for (choice, name) in [(None, "Follow system"), (Some(false), "Light"), (Some(true), "Dark")] {
                        if ui.selectable_value(&mut self.settings.dark, choice, name).changed() {
                            theme::appearance(ui.ctx(), choice);
                            self.save_settings();
                            ui.close();
                        }
                    }
                });
            });
        });
        ui.add_space(6.0);
        let label = if self.vehicle.connected() { "Flight controller  ✔" } else { "Flight controller" };
        let wide = |ui: &egui::Ui| egui::vec2(ui.available_width(), 30.0);
        if ui.add_sized(wide(ui), egui::Button::selectable(self.show_vehicle, label)).clicked() {
            if let Some(doc) = &mut self.doc {
                doc.track.pause();
            }
            self.show_vehicle = true;
        }
        let open_button = egui::Button::new("Open a log file…");
        if ui.add_enabled_ui(!self.picking, |ui| ui.add_sized(wide(ui), open_button)).inner.clicked() {
            self.pick_file();
        }
        if self.show_vehicle && self.doc.is_some() && ui.add_sized(wide(ui), egui::Button::new("Back to flight")).clicked() {
            self.show_vehicle = false;
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Library").strong());
            if self.scanning {
                ui.spinner();
            } else if let Ok(list) = &self.library {
                ui.weak(list.len().to_string());
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("×").on_hover_text("Hide library").clicked() {
                    self.sidebar_visible = Some(false);
                }
                ui.menu_button("…", |ui| {
                    if ui.button("Show folder").clicked() {
                        let _ = std::fs::create_dir_all(&self.settings.folder);
                        reveal(&self.settings.folder);
                    }
                    if ui.add_enabled(!self.picking, egui::Button::new("Change folder…")).clicked() {
                        self.pick_folder();
                    }
                    if ui.button("Refresh").clicked() {
                        self.rescan();
                    }
                })
                .response
                .on_hover_text(self.settings.folder.display().to_string());
            });
        });
        self.library_rows(ui);
    }

    fn welcome(&mut self, ui: &mut egui::Ui) {
        let size = ui.available_size();
        let height = (size.y - 190.0).min(size.x * 0.56).clamp(170.0, 520.0);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(size.x, height), egui::Sense::hover());
        // The art is empty on the left; in a narrow window the text needs more of it, so dim the rest.
        theme::hero(ui, rect, 0.45, if size.x < 800.0 { 125 } else { 255 });
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(26.0)));
        inner.label(RichText::new("Your flight, replayed.").size(if size.x < 600.0 { 24.0 } else { 32.0 }).color(theme::ON_ART));
        inner.label(RichText::new("See what happened, when, and where.").size(15.0).color(theme::ON_ART_WEAK));
        inner.add_space(10.0);
        let open = theme::primary("Open a log file…");
        if inner.add_enabled_ui(!self.picking, |ui| ui.add_sized([150.0, 34.0], open)).inner.clicked() {
            self.pick_file();
        }
        inner.add_space(2.0);
        inner.label(RichText::new("or drop a .bin file here").small().color(theme::ON_ART_WEAK));
        ui.add_space(8.0);
    }

    fn document(&mut self, ui: &mut egui::Ui, sidebar: bool) {
        let Some(doc) = &mut self.doc else { return };
        let in_library = doc.path.parent() == Some(&self.settings.folder);
        let mut copy = false;
        let mut close = false;
        let mut compare = false;
        let mut export = None;
        let previous = doc.tab;
        let compact = ui.available_width() < 720.0;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 5.0;
            if ui.button(if sidebar { "Hide library" } else { "Show library" }).clicked() {
                self.sidebar_visible = Some(!sidebar);
            }
            let tabs = [
                (Tab::Overview, "Overview"),
                (Tab::Events, "Events"),
                (Tab::Plots, "Plots"),
                (Tab::Track, "Replay"),
                (Tab::Parameters, "Parameters"),
                (Tab::Compare, "Compare"),
            ];
            if compact {
                let name = tabs.iter().find(|t| t.0 == doc.tab).unwrap().1;
                egui::ComboBox::from_id_salt("flight-page").selected_text(name).show_ui(ui, |ui| {
                    for (tab, name) in tabs {
                        ui.selectable_value(&mut doc.tab, tab, name);
                    }
                });
            } else {
                for (tab, name) in tabs {
                    let text = RichText::new(name).size(15.0);
                    let text = if tab == doc.tab { text.strong().color(theme::series(0, ui.visuals().dark_mode)) } else { text };
                    ui.selectable_value(&mut doc.tab, tab, text);
                }
            }
            ui.menu_button("File", |ui| {
                ui.set_max_width(320.0);
                let path = doc.path.display().to_string();
                ui.add(egui::Label::new(RichText::new(&path).weak()).truncate()).on_hover_text(path);
                if !in_library && ui.button("Add to library").clicked() {
                    copy = true;
                    ui.close();
                }
                if ui.button(if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in folder" }).clicked() {
                    reveal(&doc.path);
                    ui.close();
                }
                ui.separator();
                if ui.button("Close flight").on_hover_text("Close this view without deleting the log").clicked() {
                    close = true;
                    ui.close();
                }
                if in_library && ui.button(format!("Move to {}…", sidebar::TRASH)).clicked() {
                    self.list.removing = Some(doc.path.clone());
                    ui.close();
                }
            });
            ui.menu_button("Export", |ui| {
                ui.set_max_width(290.0);
                ui.checkbox(&mut doc.include_location, "Include GPS coordinates");
                if doc.include_location {
                    ui.colored_label(theme::series(3, ui.visuals().dark_mode), "This export will reveal the flight location.");
                } else {
                    ui.weak("Coordinates and the flight path are omitted.");
                }
                ui.separator();
                for (name, format, hint) in [
                    ("Flight report (.html)", Format::Report, "Open in a browser and print to save as PDF."),
                    ("Telemetry (.csv)", Format::Telemetry, "Numeric fields from the ready-made plots at their recorded times."),
                ] {
                    if ui.add_enabled(!self.exporting, egui::Button::new(name)).on_hover_text(hint).clicked() {
                        export = Some(format);
                        ui.close();
                    }
                }
            });
        });
        if close {
            self.opening = None;
            self.close_document();
            return;
        }
        if previous == Tab::Track && doc.tab != Tab::Track {
            doc.track.pause();
        }
        ui.separator();
        match doc.tab {
            Tab::Overview => details::overview(ui, doc, self.settings.flight_name(&doc.path)),
            Tab::Events => details::events(ui, doc),
            Tab::Plots => plots::show(ui, doc),
            Tab::Track => {
                let map_changed = track::show(ui, doc, &mut self.tiles, &mut self.map);
                if map_changed {
                    self.settings.map = self.map.name().to_string();
                }
                if map_changed || self.settings.replay_charts != doc.track.charts {
                    self.settings.replay_charts = doc.track.charts;
                    self.save_settings();
                }
            }
            Tab::Parameters => details::parameters(ui, doc),
            Tab::Compare => compare = compare::show(ui, doc, &self.settings, self.comparing),
        }
        if copy {
            self.add_to_library();
        }
        if compare {
            self.compare(None);
        }
        if let Some(format) = export {
            self.export(format);
        }
    }

    fn close_document(&mut self) {
        self.doc = None;
        self.show_vehicle = true;
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Title("ArduLog".into()));
    }

    fn add_to_library(&mut self) {
        let Some(from) = self.doc.as_ref().map(|d| d.path.clone()) else { return };
        let folder = self.settings.folder.clone();
        let stem = from.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let free = (1..).map(|n| folder.join(if n == 1 { format!("{stem}.bin") } else { format!("{stem} ({n}).bin") }));
        let to = free.into_iter().find(|p| !p.exists()).unwrap();
        match std::fs::create_dir_all(&folder).and_then(|_| std::fs::copy(&from, &to)) {
            Ok(_) => {
                if let Some(d) = &mut self.doc {
                    d.path = to;
                }
                self.rescan();
            }
            Err(e) => self.error = Some(format!("Could not copy the log into the library: {e}")),
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.handle_results();
        if self.vehicle.handle_updates() {
            self.rescan();
        }
        let ctx = ui.ctx().clone();
        let (dropped, hovering) =
            ctx.input(|i| (i.raw.dropped_files.iter().find_map(|f| f.path.clone()), !i.raw.hovered_files.is_empty()));
        if let Some(path) = dropped {
            self.open(path);
        }
        let open_shortcut = egui::KeyboardShortcut::new(egui::Modifiers::COMMAND, egui::Key::O);
        if !self.picking && ctx.input_mut(|i| i.consume_shortcut(&open_shortcut)) {
            self.pick_file();
        }

        let sidebar = self.sidebar_visible.unwrap_or(self.show_vehicle || self.doc.is_none() || ui.available_width() >= 920.0);
        if sidebar {
            let side = egui::Frame::side_top_panel(ui.style()).fill(theme::sidebar_fill(ui));
            let max_width = (ui.available_width() - 360.0).clamp(200.0, 380.0);
            egui::Panel::left("sidebar").frame(side).default_size(262.0).size_range(200.0..=max_width).show(ui, |ui| self.sidebar(ui));
        }
        egui::CentralPanel::default().show(ui, |ui| {
            if let Some(e) = self.error.clone() {
                ui.horizontal_wrapped(|ui| {
                    ui.colored_label(theme::critical(), format!("✖ {e}"));
                    if ui.small_button("Dismiss").clicked() {
                        self.error = None;
                    }
                });
                ui.separator();
            }
            if self.exporting {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Exporting…");
                });
            }
            if let Some(path) = self.exported.clone() {
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("Saved {}", file_name(&path)));
                    if ui.link("Show in folder").clicked() {
                        reveal(&path);
                    }
                    if ui.small_button("Dismiss").clicked() {
                        self.exported = None;
                    }
                });
                ui.separator();
            }
            if let Some(p) = &self.opening {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("Opening {}…", file_name(p)));
                });
            }
            if self.show_vehicle || self.doc.is_none() {
                if !sidebar {
                    ui.horizontal_wrapped(|ui| {
                        if ui.button("Show library").clicked() {
                            self.sidebar_visible = Some(true);
                        }
                        if self.doc.is_some() && ui.button("Back to flight").clicked() {
                            self.show_vehicle = false;
                        }
                    });
                }
                if !self.vehicle.connected() {
                    self.welcome(ui);
                }
                let library = self.library.as_deref().unwrap_or_default();
                if let Some(path) = self.vehicle.show(ui, library, &self.settings.folder) {
                    self.open(path);
                }
            } else {
                self.document(ui, sidebar);
            }
        });
        self.edit_labels(&ctx);
        self.confirm_removal(&ctx);
        if hovering {
            let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop")));
            let rect = ctx.content_rect();
            painter.rect_filled(rect, 0.0, egui::Color32::from_black_alpha(170));
            let font = egui::FontId::proportional(26.0);
            painter.text(rect.center(), egui::Align2::CENTER_CENTER, "Drop to open this log", font, egui::Color32::WHITE);
        }
    }

    fn on_exit(&mut self) {
        // Let the flight controller end a running transfer and return to normal logging.
        self.vehicle.shut_down(Duration::from_millis(600));
    }
}
