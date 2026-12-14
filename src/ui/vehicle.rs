use super::{date_text, reveal, size_text, theme};
use ardulog::download::{Command, Port, RemoteLog, Update, VehicleInfo, Worker, list_ports, spawn};
use ardulog::library::Entry;
use eframe::egui::{self, RichText};
use egui_extras::{Column, TableBuilder};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

enum Link {
    Off,
    Connecting,
    On(VehicleInfo),
}

struct Progress {
    id: u16,
    received: u32,
    size: u32,
    started: Instant,
}

/// The flight controller screen: connection, onboard logs and downloads.
pub struct VehicleView {
    worker: Worker,
    link: Link,
    ports: Vec<Port>,
    ports_at: Instant,
    /// `None` picks the flight controller automatically.
    port: Option<String>,
    logs: Option<Vec<RemoteLog>>,
    listing: bool,
    selected: BTreeSet<u16>,
    /// Logs still to download, including the current one.
    queue: Vec<u16>,
    progress: Option<Progress>,
    message: Option<String>,
    notice: Option<String>,
}

impl VehicleView {
    pub fn new(ctx: &egui::Context) -> Self {
        let ctx = ctx.clone();
        VehicleView {
            worker: spawn(move || ctx.request_repaint()),
            link: Link::Off,
            ports: list_ports(),
            ports_at: Instant::now(),
            port: None,
            logs: None,
            listing: false,
            selected: BTreeSet::new(),
            queue: Vec::new(),
            progress: None,
            message: None,
            notice: None,
        }
    }

    pub fn connected(&self) -> bool {
        matches!(self.link, Link::On(_))
    }

    fn send(&self, c: Command) {
        let _ = self.worker.commands.send(c);
    }

    pub fn shut_down(&mut self, patience: Duration) {
        if !self.connected() {
            return;
        }
        self.worker.cancel.store(true, Ordering::Relaxed);
        self.send(Command::Disconnect);
        let start = Instant::now();
        while let Some(left) = patience.checked_sub(start.elapsed()) {
            if matches!(self.worker.updates.recv_timeout(left), Err(_) | Ok(Update::Disconnected(_))) {
                break;
            }
        }
    }

    /// Returns true when a new log was saved.
    pub fn handle_updates(&mut self) -> bool {
        let mut saved = false;
        while let Ok(u) = self.worker.updates.try_recv() {
            match u {
                Update::Connected(i) => {
                    self.link = Link::On(i);
                    self.message = None;
                }
                Update::Info(i) => self.link = Link::On(i),
                Update::Listing => self.listing = true,
                Update::Logs(l) => {
                    self.listing = false;
                    self.message = None;
                    self.selected.retain(|id| l.iter().any(|x| x.id == *id));
                    self.logs = Some(l);
                }
                Update::Progress { id, received, size } => match &mut self.progress {
                    Some(p) if p.id == id => p.received = received,
                    p => *p = Some(Progress { id, received, size, started: Instant::now() }),
                },
                Update::Saved { id, path } => {
                    self.queue.retain(|x| *x != id);
                    self.selected.remove(&id);
                    self.progress = None;
                    self.notice = Some(format!("Saved {}", super::file_name(&path)));
                    saved = true;
                }
                Update::Problem(m) => {
                    self.listing = false;
                    self.message = Some(m);
                }
                Update::Idle => {
                    self.queue.clear();
                    self.progress = None;
                }
                Update::Disconnected(why) => {
                    self.link = Link::Off;
                    self.logs = None;
                    self.listing = false;
                    self.queue.clear();
                    self.progress = None;
                    self.message = why;
                }
            }
        }
        saved
    }

    /// Returns a library file to open when the user asks for one.
    pub fn show(&mut self, ui: &mut egui::Ui, library: &[Entry], folder: &Path) -> Option<PathBuf> {
        ui.add_space(4.0);
        ui.heading("Flight controller");
        ui.add_space(4.0);
        theme::card(ui).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            self.connection(ui);
        });
        if let Some(m) = &self.message {
            ui.add_space(4.0);
            let message = format!("✖ {m}");
            ui.horizontal_wrapped(|ui| {
                ui.colored_label(theme::critical(), message);
                if ui.small_button("Dismiss").clicked() {
                    self.message = None;
                }
            });
        }
        if !self.connected() {
            return None;
        }
        ui.add_space(10.0);
        self.log_list(ui, library, folder)
    }

    fn connection(&mut self, ui: &mut egui::Ui) {
        match &self.link {
            Link::Off => {
                if self.ports_at.elapsed() > Duration::from_secs(2) {
                    self.ports = list_ports();
                    self.ports_at = Instant::now();
                }
                ui.ctx().request_repaint_after(Duration::from_secs(2));
                if self.port.as_ref().is_some_and(|n| self.ports.iter().all(|p| p.name != *n)) {
                    self.port = None;
                }
                let auto = match self.ports.iter().find(|p| p.ardupilot) {
                    Some(p) => format!("Automatic: {}", p.label),
                    None => "Automatic".into(),
                };
                ui.horizontal_wrapped(|ui| {
                    let chosen = self.port.as_ref().and_then(|n| self.ports.iter().find(|p| p.name == *n));
                    egui::ComboBox::from_id_salt("port")
                        .width(340.0f32.min(ui.available_width() - 110.0).max(120.0))
                        .selected_text(chosen.map_or(auto.clone(), |p| p.label.clone()))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut self.port, None, auto);
                            for p in &self.ports {
                                ui.selectable_value(&mut self.port, Some(p.name.clone()), &p.label);
                            }
                        });
                    if ui.add(theme::primary("Connect")).clicked() {
                        self.message = None;
                        self.notice = None;
                        self.send(Command::Connect(self.port.clone()));
                        self.link = Link::Connecting;
                    }
                });
                ui.weak(if self.ports.iter().any(|p| p.ardupilot) {
                    "ArduPilot found on USB. Connecting only reads from it; nothing on it is changed."
                } else {
                    "Plug the flight controller in with a USB data cable. Connecting only reads from it."
                });
            }
            Link::Connecting => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Looking for an ArduPilot flight controller…");
                });
            }
            Link::On(i) => {
                let version = i.firmware.clone().map_or("version unknown".into(), |v| format!("{} {v}", i.vehicle.name()));
                let hash = if i.git_hash.is_empty() { String::new() } else { format!(" ({})", i.git_hash) };
                let (armed, port, kind, mode) = (i.armed, i.port.clone(), i.kind, i.mode.clone());
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new(kind).strong());
                    ui.label(format!("ArduPilot {version}{hash}"));
                    ui.weak(format!("{mode} mode"));
                    if armed {
                        ui.label(RichText::new("⚠ ARMED").strong().color(theme::critical()));
                    } else {
                        ui.label("✔ Disarmed");
                    }
                    ui.weak(port);
                    if ui.button("Disconnect").on_hover_text("Frees the port for other programs").clicked() {
                        self.worker.cancel.store(true, Ordering::Relaxed);
                        self.send(Command::Disconnect);
                    }
                });
                if armed {
                    ui.label("Logs cannot be listed or downloaded while the vehicle is armed.");
                }
            }
        }
    }

    fn log_list(&mut self, ui: &mut egui::Ui, library: &[Entry], folder: &Path) -> Option<PathBuf> {
        let armed = matches!(&self.link, Link::On(i) if i.armed);
        let busy = !self.queue.is_empty();
        let logs = self.logs.clone().unwrap_or_default();
        let saved = |l: &RemoteLog| {
            library.iter().find(|e| e.size == l.size as u64 && e.name().starts_with(&format!("log_{}_", l.id)))
        };
        ui.horizontal_wrapped(|ui| {
            let chosen: Vec<RemoteLog> = logs.iter().filter(|l| self.selected.contains(&l.id)).copied().collect();
            let total: u64 = chosen.iter().map(|l| l.size as u64).sum();
            let label = match chosen.len() {
                0 => "Download selected".to_string(),
                n => format!("Download {n} ({})", size_text(total)),
            };
            if ui.add_enabled(!chosen.is_empty() && !busy && !armed && !self.listing, egui::Button::new(label)).clicked() {
                self.queue = chosen.iter().map(|l| l.id).collect();
                self.message = None;
                self.notice = None;
                self.worker.cancel.store(false, Ordering::Relaxed);
                self.send(Command::Download(chosen, folder.to_path_buf()));
            }
            ui.add_enabled_ui(!busy, |ui| {
                if ui.button("Select all").clicked() {
                    self.selected = logs.iter().map(|l| l.id).collect();
                }
                if ui.button("Select new").on_hover_text("Logs that are not in the library yet").clicked() {
                    self.selected = logs.iter().filter(|l| saved(l).is_none()).map(|l| l.id).collect();
                }
                if ui.button("Select none").clicked() {
                    self.selected.clear();
                }
                if ui.add_enabled(!armed && !self.listing, egui::Button::new("Refresh")).clicked() {
                    self.listing = true;
                    self.send(Command::Refresh);
                }
            });
            if busy && ui.button("Cancel").clicked() {
                self.worker.cancel.store(true, Ordering::Relaxed);
            }
        });
        if let Some(p) = &self.progress {
            let part = p.received as f32 / p.size.max(1) as f32;
            let speed = p.received as f64 / p.started.elapsed().as_secs_f64().max(0.2);
            let left = (p.size - p.received.min(p.size)) as f64 / speed.max(1.0);
            let waiting = if self.queue.len() > 1 { format!(", {} more after this", self.queue.len() - 1) } else { String::new() };
            ui.add(egui::ProgressBar::new(part).text(format!("Log {}: {:.0}%", p.id, part * 100.0)));
            ui.weak(format!(
                "{} of {} at {}/s, about {:.0} s left{waiting}",
                size_text(p.received as u64),
                size_text(p.size as u64),
                size_text(speed as u64),
                left
            ));
        } else if self.listing {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Reading the list of logs…");
            });
        } else if let Some(n) = &self.notice {
            let notice = format!("✔ {n}");
            ui.horizontal_wrapped(|ui| {
                ui.label(notice);
                if ui.link("Show folder").clicked() {
                    reveal(folder);
                }
                if ui.small_button("Dismiss").clicked() {
                    self.notice = None;
                }
            });
        }
        ui.add_space(6.0);
        if logs.is_empty() {
            if self.logs.is_some() && !self.listing {
                ui.weak("There are no logs on this flight controller.");
            }
            return None;
        }
        let mut open = None;
        TableBuilder::new(ui)
            .striped(true)
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::exact(28.0))
            .column(Column::exact(60.0))
            .column(Column::exact(155.0))
            .column(Column::exact(75.0))
            .column(Column::remainder().clip(true))
            .header(24.0, |mut h| {
                for t in ["", "Log", "Date", "Size", ""] {
                    h.col(|ui| {
                        ui.strong(t);
                    });
                }
            })
            .body(|body| {
                body.rows(28.0, logs.len(), |mut row| {
                    // Newest first: the last flight is what people usually want.
                    let l = &logs[logs.len() - 1 - row.index()];
                    row.col(|ui| {
                        let mut on = self.selected.contains(&l.id);
                        if ui.add_enabled(!busy, egui::Checkbox::without_text(&mut on)).changed() {
                            if on { self.selected.insert(l.id) } else { self.selected.remove(&l.id) };
                        }
                    });
                    row.col(|ui| {
                        ui.label(l.id.to_string());
                    });
                    row.col(|ui| {
                        if l.utc.is_some() {
                            ui.label(date_text(l.utc));
                        } else {
                            ui.weak("Unknown date").on_hover_text("The flight controller had no GPS time");
                        }
                    });
                    row.col(|ui| {
                        ui.label(size_text(l.size as u64));
                    });
                    row.col(|ui| {
                        if let Some(e) = saved(l) {
                            ui.label("✔ In library");
                            if ui.button("Open").clicked() {
                                open = Some(e.path.clone());
                            }
                        }
                    });
                });
            });
        open
    }
}
