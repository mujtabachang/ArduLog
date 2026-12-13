mod details;
mod plots;
mod theme;
mod tiles;
mod track;
mod vehicle;

use ardulog::analysis::{Analysis, clock};
use ardulog::dataflash::Log;
use ardulog::library::{self, Entry, Settings};
use chrono::{DateTime, Local};
use eframe::egui::{self, RichText, ScrollArea};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// An open log and everything the user has set up for viewing it.
pub struct Document {
    pub path: PathBuf,
    pub log: Log,
    pub analysis: Analysis,
    pub plots: plots::Plots,
    /// The moment selected in all views, in seconds from the start of the log.
    pub cursor: f64,
    track: track::TrackView,
    tab: Tab,
    events: details::EventFilter,
    params: details::ParamFilter,
}

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Overview,
    Events,
    Plots,
    Track,
    Parameters,
}

/// Results from background threads.
enum Done {
    Scanned(PathBuf, Result<Vec<Entry>, String>),
    Opened(PathBuf, Result<Box<Document>, String>),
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
    scanning: bool,
    doc: Option<Box<Document>>,
    /// The file being opened; a later request supersedes an earlier one.
    opening: Option<PathBuf>,
    picking: bool,
    error: Option<String>,
    tx: Sender<Done>,
    rx: Receiver<Done>,
    ctx: egui::Context,
}

fn open_document(path: &Path) -> Result<Box<Document>, String> {
    let data = std::fs::read(path).map_err(|e| format!("Cannot read this file: {e}"))?;
    let log = Log::parse(data)?;
    let analysis = Analysis::new(&log);
    let plots = plots::Plots::new(&log);
    let track = track::TrackView::new(&log);
    Ok(Box::new(Document {
        path: path.to_path_buf(),
        log,
        analysis,
        plots,
        cursor: 0.0,
        track,
        tab: Tab::Overview,
        events: Default::default(),
        params: Default::default(),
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
        let mut app = App {
            tiles: Default::default(),
            map: tiles::MapStyle::from_name(&settings.map),
            settings,
            vehicle: vehicle::VehicleView::new(&cc.egui_ctx),
            show_vehicle: open.is_none(),
            library: Ok(Vec::new()),
            scanning: false,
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

    fn open(&mut self, path: PathBuf) {
        self.error = None;
        self.opening = Some(path.clone());
        self.background(move || {
            // A damaged file must never leave the app waiting for an answer.
            let result = std::panic::catch_unwind(|| open_document(&path));
            Done::Opened(path, result.unwrap_or_else(|_| Err("This log is damaged in a way ArduLog cannot handle.".into())))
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
                        Ok(doc) => {
                            self.ctx.send_viewport_cmd(egui::ViewportCommand::Title(format!("{} - ArduLog", file_name(&path))));
                            self.doc = Some(doc);
                            self.show_vehicle = false;
                        }
                        Err(e) => self.error = Some(format!("Could not open {}. {e}", file_name(&path))),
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
                        self.settings.save();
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
        });
        ui.add_space(6.0);
        let label = if self.vehicle.connected() { "Flight controller  ●" } else { "Flight controller" };
        let wide = |ui: &egui::Ui| egui::vec2(ui.available_width(), 30.0);
        if ui.add_sized(wide(ui), egui::Button::selectable(self.show_vehicle, label)).clicked() {
            self.show_vehicle = true;
        }
        let open_button = egui::Button::new("Open a log file…");
        if ui.add_enabled_ui(!self.picking, |ui| ui.add_sized(wide(ui), open_button)).inner.clicked() {
            self.pick_file();
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Library").strong());
            if self.scanning {
                ui.spinner();
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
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
        let mut open = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| match &self.library {
            Err(e) => {
                ui.colored_label(theme::critical(), e);
            }
            Ok(list) if list.is_empty() && !self.scanning => {
                ui.weak("Logs you download appear here. You can also drop a .bin file anywhere in this window.");
            }
            Ok(list) => {
                for e in list {
                    let current = !self.show_vehicle && self.doc.as_ref().is_some_and(|d| d.path == e.path);
                    let (title, detail) = match &e.summary {
                        Ok(s) => (
                            date_text(s.start_utc),
                            format!("{} · {} · {}", s.vehicle.name(), clock(s.duration), size_text(e.size)),
                        ),
                        Err(_) => ("Unreadable file".into(), size_text(e.size)),
                    };
                    let (rect, row) =
                        ui.allocate_exact_size(egui::vec2(ui.available_width(), 62.0), egui::Sense::click());
                    let label = format!("{title}, {}", e.name());
                    row.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, current, &label));
                    if current {
                        ui.painter().rect_filled(rect, 8.0, ui.visuals().selection.bg_fill);
                    } else if row.hovered() {
                        ui.painter().rect_filled(rect, 8.0, ui.visuals().faint_bg_color);
                    }
                    // Painted rather than added as labels, so the row is a single thing to click.
                    let inner = rect.shrink2(egui::vec2(10.0, 6.0));
                    let mut at = inner.min;
                    for text in [RichText::new(title).strong(), RichText::new(detail).small(), RichText::new(e.name()).small().weak()] {
                        let text = egui::WidgetText::from(text);
                        let wrap = Some(egui::TextWrapMode::Truncate);
                        let line = text.into_galley(ui, wrap, inner.width(), egui::TextStyle::Body);
                        let height = line.size().y;
                        ui.painter().galley(at, line, ui.visuals().text_color());
                        at.y += height + 1.0;
                    }
                    let hover = match &e.summary {
                        Ok(_) => e.path.display().to_string(),
                        Err(why) => why.clone(),
                    };
                    if row.on_hover_text(hover).clicked() {
                        open = Some(e.path.clone());
                    }
                }
            }
        });
        if let Some(path) = open {
            if self.doc.as_ref().is_some_and(|d| d.path == path) {
                self.show_vehicle = false;
            } else {
                self.open(path);
            }
        }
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

    fn document(&mut self, ui: &mut egui::Ui) {
        let Some(doc) = &mut self.doc else { return };
        let in_library = doc.path.parent() == Some(&self.settings.folder);
        let mut copy = false;
        ui.horizontal_wrapped(|ui| {
            for (tab, name) in [
                (Tab::Overview, "Overview"),
                (Tab::Events, "Events"),
                (Tab::Plots, "Plots"),
                (Tab::Track, "Flight track"),
                (Tab::Parameters, "Parameters"),
            ] {
                ui.selectable_value(&mut doc.tab, tab, RichText::new(name).size(15.0));
            }
            ui.menu_button("File", |ui| {
                ui.weak(doc.path.display().to_string());
                if !in_library && ui.button("Add to library").clicked() {
                    copy = true;
                }
                if ui.button(if cfg!(target_os = "macos") { "Show in Finder" } else { "Show in folder" }).clicked() {
                    reveal(&doc.path);
                }
            });
        });
        ui.separator();
        match doc.tab {
            Tab::Overview => details::overview(ui, doc),
            Tab::Events => details::events(ui, doc),
            Tab::Plots => plots::show(ui, doc),
            Tab::Track => {
                if track::show(ui, doc, &mut self.tiles, &mut self.map) {
                    self.settings.map = self.map.name().to_string();
                    self.settings.save();
                }
            }
            Tab::Parameters => details::parameters(ui, doc),
        }
        if copy {
            self.add_to_library();
        }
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

        let side = egui::Frame::side_top_panel(ui.style()).fill(theme::sidebar_fill(ui));
        egui::Panel::left("sidebar").frame(side).default_size(230.0).size_range(170.0..=380.0).show(ui, |ui| self.sidebar(ui));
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
            if let Some(p) = &self.opening {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(format!("Opening {}…", file_name(p)));
                });
            }
            if self.show_vehicle || self.doc.is_none() {
                if !self.vehicle.connected() {
                    self.welcome(ui);
                }
                let library = self.library.as_deref().unwrap_or_default();
                if let Some(path) = self.vehicle.show(ui, library, &self.settings.folder) {
                    self.open(path);
                }
            } else {
                self.document(ui);
            }
        });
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
