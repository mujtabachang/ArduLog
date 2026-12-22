//! Finds a flight controller, lists, downloads and erases its logs, on a background thread.

use crate::decode::{self, Vehicle};
use crate::mavlink::{self, Body, Decoder, LOG_CHUNK, Message, Request};
use serialport::{SerialPortType, available_ports};
use std::collections::BTreeMap;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

const ARMED_MESSAGE: &str = "The vehicle is armed. Disarm it before working with its logs.";
/// Logs recorded without GPS time are dated 1980; nothing real is older than this (2010-01-01).
const EARLIEST_REAL_DATE: u32 = 1_262_304_000;
/// USB ids ArduPilot uses by default. Windows does not report the name the board gives itself.
const ARDUPILOT_USB: [(u16, u16); 2] = [(0x1209, 0x5740), (0x1209, 0x5741)];

#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub name: String,
    pub label: String,
    /// The USB description says ArduPilot.
    pub ardupilot: bool,
    pub usb: bool,
}

pub fn list_ports() -> Vec<Port> {
    let mut ports: Vec<Port> = available_ports()
        .unwrap_or_default()
        .into_iter()
        // macOS lists each port twice; the tty.* twin waits for a modem signal when opened.
        .filter(|p| !p.port_name.starts_with("/dev/tty."))
        .filter(|p| !["Bluetooth-Incoming", "debug-console"].iter().any(|s| p.port_name.contains(s)))
        .map(|p| {
            let (mut label, mut text, mut usb, mut known) = (String::new(), String::new(), false, false);
            if let SerialPortType::UsbPort(u) = &p.port_type {
                usb = true;
                known = ARDUPILOT_USB.contains(&(u.vid, u.pid));
                label = u.product.clone().unwrap_or_default();
                text = format!("{label} {}", u.manufacturer.clone().unwrap_or_default()).to_lowercase();
            }
            let short = p.port_name.trim_start_matches("/dev/").to_string();
            // Windows already puts the port in the name, as in "USB Serial Device (COM5)".
            let label = match label {
                l if l.is_empty() => short,
                l if l.contains(&format!("({short})")) => l,
                l => format!("{l} ({short})"),
            };
            Port { name: p.port_name, label, ardupilot: known || text.contains("ardupilot"), usb }
        })
        .collect();
    ports.sort_by_key(|p| (!p.ardupilot, !p.usb, p.name.clone()));
    ports
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct VehicleInfo {
    pub port: String,
    pub kind: &'static str,
    pub vehicle: Vehicle,
    pub firmware: Option<String>,
    pub git_hash: String,
    pub mode: String,
    pub armed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RemoteLog {
    pub id: u16,
    pub size: u32,
    /// `None` when the vehicle had no GPS time.
    pub utc: Option<i64>,
}

#[derive(Debug, PartialEq)]
pub enum Failure {
    Cancelled,
    Armed,
    /// The logs are not the ones the user agreed to erase. Nothing was erased.
    Changed(Vec<RemoteLog>),
    Lost(String),
    Other(String),
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Failure::Cancelled => f.write_str("Cancelled."),
            Failure::Armed => f.write_str(ARMED_MESSAGE),
            Failure::Changed(_) => {
                f.write_str("The logs on the flight controller have changed, so nothing was erased. Check the list and try again.")
            }
            Failure::Lost(m) | Failure::Other(m) => f.write_str(m),
        }
    }
}

/// One open connection. Generic so tests can use a simulated vehicle.
pub struct Session<L> {
    link: L,
    decoder: Decoder,
    seq: u8,
    target: (u8, u8),
    sent_heartbeat: Option<Instant>,
    heard: Instant,
    /// How long without log data before asking again.
    stall: Duration,
    pub info: VehicleInfo,
}

impl<L: Read + Write> Session<L> {
    /// Waits for an ArduPilot heartbeat without sending anything, so that other USB devices are
    /// never disturbed, then asks for the firmware version.
    pub fn open(link: L, port: &str, wait: Duration) -> Result<Self, Failure> {
        let mut s = Session {
            link,
            decoder: Decoder::default(),
            seq: 0,
            target: (0, 0),
            sent_heartbeat: None,
            heard: Instant::now(),
            stall: Duration::from_millis(700),
            info: VehicleInfo { port: port.to_string(), ..Default::default() },
        };
        let start = Instant::now();
        while s.target == (0, 0) {
            if start.elapsed() > wait {
                return Err(Failure::Other(format!("No ArduPilot heartbeat on {port}.")));
            }
            s.receive()?;
        }
        for _ in 0..3 {
            s.send(Request::Version)?;
            let asked = Instant::now();
            while s.info.firmware.is_none() && asked.elapsed() < Duration::from_millis(700) {
                s.receive()?;
            }
        }
        Ok(s)
    }

    fn send(&mut self, r: Request) -> Result<(), Failure> {
        let bytes = r.encode(self.target, self.seq);
        self.seq = self.seq.wrapping_add(1);
        self.link.write_all(&bytes).map_err(lost)
    }

    /// Reads whatever has arrived, keeping heartbeats going and vehicle state up to date.
    pub fn receive(&mut self) -> Result<Vec<Message>, Failure> {
        if self.target != (0, 0) && self.sent_heartbeat.is_none_or(|t| t.elapsed() > Duration::from_secs(1)) {
            self.send(Request::Heartbeat)?;
            self.sent_heartbeat = Some(Instant::now());
        }
        let mut buf = [0; 8192];
        let n = match self.link.read(&mut buf) {
            Ok(n) => n,
            Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted | ErrorKind::WouldBlock) => 0,
            Err(e) => return Err(lost(e)),
        };
        let mut messages = self.decoder.push(&buf[..n]);
        messages.retain(|m| {
            if self.target == (0, 0) {
                // Autopilot type 3 is ArduPilot; component 1 is the flight controller itself.
                match m.body {
                    Body::Heartbeat { autopilot: 3, .. } if m.component == 1 => self.target = (m.system, 1),
                    _ => return false,
                }
            }
            (m.system, m.component) == self.target
        });
        for m in &messages {
            match &m.body {
                Body::Heartbeat { kind, base_mode, custom_mode, .. } => {
                    self.heard = Instant::now();
                    self.info.kind = decode::mav_type_name(*kind);
                    self.info.vehicle = Vehicle::from_mav_type(*kind);
                    self.info.mode = decode::mode_name(self.info.vehicle, *custom_mode as i64);
                    self.info.armed = base_mode & 0x80 != 0;
                }
                Body::Version { firmware, git_hash } => {
                    self.info.firmware = Some(mavlink::firmware_version(*firmware));
                    self.info.git_hash = git_hash.clone();
                }
                _ => {}
            }
        }
        if self.target != (0, 0) && self.heard.elapsed() > Duration::from_secs(8) {
            return Err(Failure::Lost("The flight controller stopped responding.".into()));
        }
        Ok(messages)
    }

    pub fn list_logs(&mut self) -> Result<Vec<RemoteLog>, Failure> {
        if self.info.armed {
            return Err(Failure::Armed);
        }
        let mut found: BTreeMap<u16, RemoteLog> = BTreeMap::new();
        let mut expected: Option<Vec<u16>> = None;
        let mut range = (0, 0xFFFF);
        for _ in 0..8 {
            self.send(Request::LogList { first: range.0, last: range.1 })?;
            // The SD card can take a while to answer the first request.
            let patience = self.stall * if expected.is_none() { 4 } else { 1 };
            let mut last = Instant::now();
            while last.elapsed() < patience {
                for m in self.receive()? {
                    let Body::LogEntry { utc, size, id, num_logs, last: last_id } = m.body else { continue };
                    last = Instant::now();
                    if num_logs == 0 {
                        return Ok(Vec::new());
                    }
                    if expected.is_none() {
                        expected = Some((last_id.saturating_sub(num_logs - 1).max(1)..=last_id).collect());
                    }
                    found.insert(id, RemoteLog { id, size, utc: (utc >= EARLIEST_REAL_DATE).then_some(utc as i64) });
                }
                if self.info.armed {
                    return Err(Failure::Armed);
                }
                if let Some(want) = &expected {
                    let missing: Vec<&u16> = want.iter().filter(|id| !found.contains_key(id)).collect();
                    match (missing.first(), missing.last()) {
                        (Some(a), Some(b)) => range = (**a, **b),
                        _ => return Ok(found.into_values().collect()),
                    }
                }
            }
        }
        Err(Failure::Other("The flight controller did not send a complete log list. Try Refresh.".into()))
    }

    /// Permanently erases every log, after checking that they are still the ones in `confirmed`,
    /// which the user agreed to lose. Returns what is on the card afterwards.
    pub fn erase_logs(&mut self, confirmed: &[RemoteLog], patience: Duration) -> Result<Vec<RemoteLog>, Failure> {
        let now = self.list_logs()?;
        // The newest log may still be growing if the vehicle logs while disarmed.
        let same = now.len() == confirmed.len()
            && now.iter().zip(confirmed).enumerate().all(|(i, (a, b))| {
                let growing = i + 1 == now.len() && a.size > b.size;
                a.id == b.id && a.utc == b.utc && (a.size == b.size || growing)
            });
        if !same {
            return Err(Failure::Changed(now));
        }
        self.send(Request::EraseAllLogs)?;
        // There is no reply, and old numbers stay listed with no size until the vehicle has finished.
        let start = Instant::now();
        while start.elapsed() < patience {
            let pause = Instant::now();
            while pause.elapsed() < self.stall * 2 {
                self.receive()?;
            }
            let left = match self.list_logs() {
                Ok(l) => l,
                Err(Failure::Other(_)) => continue, // busy erasing
                Err(e) => return Err(e),
            };
            let old_remains = left.iter().any(|l| confirmed.iter().any(|c| c.id == l.id && l.size >= c.size));
            // A vehicle that logs while disarmed starts a new log at once.
            if !old_remains && left.len() <= 1 && left.iter().all(|l| l.size > 0) {
                return Ok(left);
            }
        }
        Err(Failure::Other(
            "The flight controller did not confirm that the logs are erased. Press Refresh to see what is left.".into(),
        ))
    }

    /// Downloads one log, asking again for any part that goes missing.
    /// `progress` gets the bytes received so far and returns false to cancel.
    pub fn download(&mut self, id: u16, size: u32, mut progress: impl FnMut(u32) -> bool) -> Result<Vec<u8>, Failure> {
        let result = self.transfer(id, size, &mut progress);
        // Always hand the card back to the logger, unless the connection is gone.
        if !matches!(result, Err(Failure::Lost(_))) {
            let _ = self.send(Request::LogEnd);
        }
        result
    }

    fn transfer(&mut self, id: u16, size: u32, progress: &mut dyn FnMut(u32) -> bool) -> Result<Vec<u8>, Failure> {
        let mut data = vec![0u8; size as usize];
        let chunks = (size as usize).div_ceil(LOG_CHUNK);
        let mut have = vec![false; chunks];
        let (mut received, mut first_missing, mut fruitless) = (0u32, 0usize, 0);
        while first_missing < chunks {
            if self.info.armed {
                return Err(Failure::Armed);
            }
            // Ask for one gap at a time: requests are ignored while a transfer is running.
            let gap_end = (first_missing..chunks).find(|i| have[*i]).unwrap_or(chunks);
            let offset = first_missing * LOG_CHUNK;
            let end = (gap_end * LOG_CHUNK).min(size as usize);
            self.send(Request::LogData { id, offset: offset as u32, count: (end - offset) as u32 })?;
            let before = received;
            let mut last_data = Instant::now();
            'gap: while last_data.elapsed() < self.stall {
                for m in self.receive()? {
                    let Body::LogData { offset, id: from, data: bytes } = m.body else { continue };
                    let (at, i) = (offset as usize, offset as usize / LOG_CHUNK);
                    let want = LOG_CHUNK.min((size as usize).saturating_sub(at));
                    if from != id || at % LOG_CHUNK != 0 || i >= chunks || bytes.len() < want {
                        continue;
                    }
                    last_data = Instant::now();
                    if !have[i] {
                        have[i] = true;
                        data[at..at + want].copy_from_slice(&bytes[..want]);
                        received += want as u32;
                    }
                    // The last piece of this request has arrived, so the transfer is over.
                    if at + want >= end {
                        break 'gap;
                    }
                }
                if !progress(received) {
                    return Err(Failure::Cancelled);
                }
                if self.info.armed {
                    return Err(Failure::Armed);
                }
            }
            while first_missing < chunks && have[first_missing] {
                first_missing += 1;
            }
            fruitless = if received == before { fruitless + 1 } else { 0 };
            if fruitless >= 10 {
                return Err(Failure::Other(format!(
                    "The flight controller stopped sending log {id} at {}%. Its SD card may be unreadable at that point.",
                    received as u64 * 100 / size.max(1) as u64
                )));
            }
        }
        progress(received);
        Ok(data)
    }
}

fn lost(e: std::io::Error) -> Failure {
    Failure::Lost(format!("The connection was lost ({e}). Was the USB cable unplugged?"))
}

/// Names of other programs that have the port open, where the system can tell us.
fn port_users(port: &str) -> Vec<String> {
    if cfg!(windows) {
        return Vec::new();
    }
    let twin = port.replace("/dev/cu.", "/dev/tty.");
    let lsof = if Path::new("/usr/sbin/lsof").exists() { "/usr/sbin/lsof" } else { "lsof" };
    let Ok(out) = std::process::Command::new(lsof).args(["-F", "pc", port, &twin]).output() else { return Vec::new() };
    let (mut names, mut pid) = (Vec::new(), String::new());
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.to_string();
        } else if let Some(c) = line.strip_prefix('c') {
            if pid != std::process::id().to_string() {
                names.push(c.replace("\\x20", " "));
            }
        }
    }
    names.sort();
    names.dedup();
    names
}

fn busy_message(port: &str, users: &[String]) -> String {
    let who = if users.is_empty() { "another program".to_string() } else { users.join(", ") };
    format!(
        "{port} is being used by {who}. Only one program can use the flight controller at a time: close it there \
         (QGroundControl, Mission Planner or a script), then connect again."
    )
}

fn open_port(port: &Port) -> Result<Session<Box<dyn serialport::SerialPort>>, Failure> {
    // Some programs do not lock the port. Opening it anyway would corrupt both connections.
    let users = port_users(&port.name);
    if !users.is_empty() {
        return Err(Failure::Other(busy_message(&port.name, &users)));
    }
    let mut result = Err(Failure::Other(String::new()));
    // USB flight controllers ignore the speed. 57600 is the usual telemetry radio speed.
    for baud in if port.ardupilot { &[115_200][..] } else { &[115_200, 57_600][..] } {
        let mut builder = serialport::new(&port.name, *baud).timeout(Duration::from_millis(50));
        if cfg!(windows) {
            // Other systems raise this "ready" signal by themselves; some boards stay silent without it.
            builder = builder.dtr_on_open(true);
        }
        let link = builder.open().map_err(|e| {
            let text = e.to_string().to_lowercase();
            Failure::Other(match e.kind {
                _ if text.contains("busy") || text.contains("lock") || text.contains("denied") && cfg!(windows) => {
                    busy_message(&port.name, &[])
                }
                serialport::ErrorKind::Io(ErrorKind::PermissionDenied) => {
                    let fix = if cfg!(target_os = "linux") {
                        " Run \"sudo usermod -aG dialout $USER\" in a terminal (the group is \"uucp\" on Arch), then sign \
                          out and in again."
                    } else {
                        ""
                    };
                    format!("You do not have permission to open {}.{fix}", port.name)
                }
                _ => format!("Could not open {}: {e}", port.name),
            })
        })?;
        result = Session::open(link, &port.name, Duration::from_millis(3500));
        if result.is_ok() {
            break;
        }
    }
    result
}

fn connect(choice: Option<String>) -> Result<Session<Box<dyn serialport::SerialPort>>, Failure> {
    let mut ports = list_ports();
    match &choice {
        Some(name) => ports.retain(|p| p.name == *name),
        None if ports.iter().any(|p| p.ardupilot) => ports.retain(|p| p.ardupilot),
        None => ports.retain(|p| p.usb),
    }
    if ports.is_empty() {
        return Err(Failure::Other(match choice {
            Some(p) => format!("{p} is no longer connected."),
            None => "No flight controller found. Plug it in with a USB data cable and try again.".into(),
        }));
    }
    let mut problems = Vec::new();
    for p in &ports {
        match open_port(p) {
            Ok(s) => return Ok(s),
            Err(e) => problems.push(e.to_string()),
        }
    }
    Err(Failure::Other(problems.join("\n")))
}

pub enum Command {
    /// A port name, or `None` to find the flight controller automatically.
    Connect(Option<String>),
    Disconnect,
    Refresh,
    Download(Vec<RemoteLog>, PathBuf),
    /// Erases every log, provided they are still exactly these.
    EraseAll(Vec<RemoteLog>),
}

pub enum Update {
    Connected(VehicleInfo),
    Info(VehicleInfo),
    Listing,
    Erasing,
    /// All logs were erased; a `Logs` update with the new list follows.
    Erased,
    Logs(Vec<RemoteLog>),
    Progress { id: u16, received: u32, size: u32 },
    Saved { id: u16, path: PathBuf },
    /// A problem to show; the connection stays up.
    Problem(String),
    /// The current batch of downloads is over, whatever the outcome.
    Idle,
    Disconnected(Option<String>),
}

pub struct Worker {
    pub commands: Sender<Command>,
    pub updates: Receiver<Update>,
    pub cancel: Arc<AtomicBool>,
}

/// Starts the thread that owns the serial port. `wake` is called after each update.
pub fn spawn(wake: impl Fn() + Send + 'static) -> Worker {
    let (commands, rx) = channel();
    let (tx, updates) = channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let stop = cancel.clone();
    std::thread::spawn(move || {
        let send = |u| {
            let _ = tx.send(u);
            wake();
        };
        while let Ok(command) = rx.recv() {
            let Command::Connect(choice) = command else { continue };
            match connect(choice) {
                Err(e) => send(Update::Disconnected(Some(e.to_string()))),
                Ok(mut session) => {
                    send(Update::Connected(session.info.clone()));
                    let end = serve(&mut session, &rx, &stop, &send);
                    drop(session);
                    send(Update::Disconnected(end));
                }
            }
        }
    });
    Worker { commands, updates, cancel }
}

/// Handles commands on an open connection until it ends; returns the reason if it was not asked for.
fn serve<L: Read + Write>(
    s: &mut Session<L>,
    rx: &Receiver<Command>,
    stop: &AtomicBool,
    send: &dyn Fn(Update),
) -> Option<String> {
    let mut shown = s.info.clone();
    let mut list_now = !s.info.armed;
    loop {
        let command = match rx.try_recv() {
            Ok(c) => Some(c),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => return None,
        };
        let result = match command {
            Some(Command::Disconnect) => return None,
            Some(Command::Download(logs, folder)) => {
                stop.store(false, Ordering::Relaxed);
                let r = download_all(s, &logs, &folder, stop, send);
                send(Update::Idle);
                r
            }
            Some(Command::EraseAll(confirmed)) => {
                send(Update::Erasing);
                match s.erase_logs(&confirmed, Duration::from_secs(60)) {
                    Ok(left) => {
                        send(Update::Erased);
                        send(Update::Logs(left));
                        Ok(())
                    }
                    Err(Failure::Changed(now)) => {
                        send(Update::Logs(now.clone()));
                        Err(Failure::Changed(now))
                    }
                    Err(e) => Err(e),
                }
            }
            c => {
                if matches!(c, Some(Command::Refresh)) || std::mem::take(&mut list_now) {
                    send(Update::Listing);
                    s.list_logs().map(|logs| send(Update::Logs(logs)))
                } else {
                    s.receive().map(|_| ())
                }
            }
        };
        match result {
            Ok(()) => {}
            Err(Failure::Lost(m)) => return Some(m),
            Err(Failure::Cancelled) => {}
            Err(e) => send(Update::Problem(e.to_string())),
        }
        if s.info != shown {
            shown = s.info.clone();
            send(Update::Info(shown.clone()));
        }
    }
}

fn download_all<L: Read + Write>(
    s: &mut Session<L>,
    logs: &[RemoteLog],
    folder: &Path,
    stop: &AtomicBool,
    send: &dyn Fn(Update),
) -> Result<(), Failure> {
    for log in logs {
        let mut shown: Option<Instant> = None;
        let data = s.download(log.id, log.size, |received| {
            if received == log.size || shown.is_none_or(|t| t.elapsed() > Duration::from_millis(60)) {
                shown = Some(Instant::now());
                send(Update::Progress { id: log.id, received, size: log.size });
            }
            !stop.load(Ordering::Relaxed)
        })?;
        let path = save(folder, log, &data)
            .map_err(|e| Failure::Other(format!("Could not save log {} in {}: {e}", log.id, folder.display())))?;
        send(Update::Saved { id: log.id, path });
    }
    Ok(())
}

/// "log_2_2026-12-13_11-45.bin", or "log_2_unknown-date.bin"
pub fn file_stem(log: &RemoteLog) -> String {
    let date = log
        .utc
        .and_then(|t| chrono::DateTime::from_timestamp(t, 0))
        .map(|t| t.with_timezone(&chrono::Local).format("%Y-%m-%d_%H-%M").to_string());
    format!("log_{}_{}", log.id, date.unwrap_or("unknown-date".into()))
}

/// Saves without ever replacing a different log: numbers are reused after the card is erased.
fn save(folder: &Path, log: &RemoteLog, data: &[u8]) -> std::io::Result<PathBuf> {
    std::fs::create_dir_all(folder)?;
    let stem = file_stem(log);
    let mut n = 1;
    let path = loop {
        let name = if n == 1 { format!("{stem}.bin") } else { format!("{stem} ({n}).bin") };
        let path = folder.join(name);
        if !path.exists() {
            break path;
        }
        if std::fs::metadata(&path)?.len() == data.len() as u64 && std::fs::read(&path)? == data {
            return Ok(path);
        }
        n += 1;
    };
    // Write under another name first so an interrupted save never looks like a complete log.
    let part = path.with_extension("part");
    std::fs::write(&part, data)?;
    std::fs::rename(&part, &path)?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mavlink::frame_v1;
    use std::collections::VecDeque;

    /// Behaves like ArduPilot's AP_Logger_MAVLinkLogTransfer, over a link that loses messages.
    struct FakeVehicle {
        logs: Vec<Vec<u8>>,
        armed: bool,
        arm_after: Option<usize>,
        /// Drops the nth, 2nth, ... reply.
        drop_every: usize,
        sent: usize,
        out: VecDeque<u8>,
        requests: Vec<u8>,
        last_heartbeat: Option<Instant>,
        dead_from: usize,
        ignore_erase: bool,
        /// Lists still answered with empty old logs after an erase request, as a real vehicle does.
        erasing: Option<usize>,
        logs_when_disarmed: bool,
    }

    impl FakeVehicle {
        fn new(sizes: &[usize]) -> Self {
            let logs = sizes.iter().map(|n| (0..*n).map(|i| (i * 7 + i / 251) as u8).collect()).collect();
            FakeVehicle {
                logs,
                armed: false,
                arm_after: None,
                drop_every: 0,
                sent: 0,
                out: VecDeque::new(),
                requests: Vec::new(),
                last_heartbeat: None,
                dead_from: usize::MAX,
                ignore_erase: false,
                erasing: None,
                logs_when_disarmed: false,
            }
        }

        fn reply(&mut self, id: u32, payload: &[u8]) {
            self.sent += 1;
            if self.drop_every == 0 || self.sent % self.drop_every != 0 {
                self.out.extend(frame_v1(id, payload, (1, 1), 0));
            }
        }

        fn heartbeat(&mut self) {
            let mode = if self.armed { 0xD1 } else { 0x51 };
            self.out.extend(frame_v1(0, &[5, 0, 0, 0, 2, 3, mode, 3, 3], (1, 1), 0));
        }
    }

    impl Read for FakeVehicle {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.last_heartbeat.is_none_or(|t| t.elapsed() > Duration::from_millis(5)) {
                self.last_heartbeat = Some(Instant::now());
                self.heartbeat();
            }
            if self.out.is_empty() {
                std::thread::sleep(Duration::from_millis(1));
                return Err(ErrorKind::TimedOut.into());
            }
            let n = buf.len().min(self.out.len()).min(777);
            self.out.drain(..n).zip(buf).for_each(|(a, b)| *b = a);
            Ok(n)
        }
    }

    impl Write for FakeVehicle {
        fn write(&mut self, f: &[u8]) -> std::io::Result<usize> {
            let (id, p) = (f[5], &f[6..f.len() - 2]);
            self.requests.push(id);
            let u16_at = |i: usize| u16::from_le_bytes([p[i], p[i + 1]]) as usize;
            let u32_at = |i: usize| u32::from_le_bytes(p[i..i + 4].try_into().unwrap()) as usize;
            match id {
                76 => {
                    let mut v = vec![0; 60];
                    v[16..20].copy_from_slice(&[255, 2, 6, 4]);
                    v[36..44].copy_from_slice(b"1ebd4d99");
                    self.reply(148, &v);
                }
                121 if !self.armed && !self.ignore_erase => {
                    self.logs.iter_mut().for_each(Vec::clear);
                    self.erasing = Some(2);
                }
                117 if !self.armed => {
                    match &mut self.erasing {
                        Some(0) => {
                            self.erasing = None;
                            self.logs = if self.logs_when_disarmed { vec![vec![0; 20]] } else { Vec::new() };
                        }
                        Some(n) => *n -= 1,
                        None => {}
                    }
                    let n = self.logs.len();
                    if n == 0 {
                        self.reply(118, &[0; 14]);
                    }
                    for i in u16_at(0).max(1)..=u16_at(2).min(n) {
                        let utc = if i == 1 { 315_532_800u32 } else { 1_797_162_306 };
                        let mut v = utc.to_le_bytes().to_vec();
                        v.extend((self.logs[i - 1].len() as u32).to_le_bytes());
                        [i, n, n].iter().for_each(|x| v.extend((*x as u16).to_le_bytes()));
                        self.reply(118, &v);
                    }
                }
                119 if !self.armed => {
                    let log = self.logs[u16_at(8) - 1].clone();
                    let mut at = u32_at(0);
                    let end = (at + u32_at(4)).min(log.len());
                    while at < end {
                        if self.arm_after.is_some_and(|n| self.sent > n) {
                            self.armed = true;
                            self.heartbeat();
                            break;
                        }
                        let n = (end - at).min(90);
                        let n = if at >= self.dead_from { 0 } else { n };
                        let mut v = (at as u32).to_le_bytes().to_vec();
                        v.extend([p[8], p[9], n as u8]);
                        v.extend(&log[at..at + n]);
                        v.resize(97, 0);
                        self.reply(120, &v);
                        if n == 0 {
                            break;
                        }
                        at += n;
                    }
                }
                _ => {}
            }
            Ok(f.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    fn open(v: FakeVehicle) -> Session<FakeVehicle> {
        let mut s = Session::open(v, "test", Duration::from_secs(1)).unwrap();
        s.stall = Duration::from_millis(40);
        s
    }

    #[test]
    fn identifies_the_vehicle() {
        let s = open(FakeVehicle::new(&[]));
        assert_eq!(s.info.kind, "Quadcopter");
        assert_eq!(s.info.mode, "Loiter");
        assert_eq!(s.info.firmware.as_deref(), Some("4.6.2"));
        assert_eq!(s.info.git_hash, "1ebd4d99");
        assert!(!s.info.armed);
    }

    #[test]
    fn lists_logs_despite_losses_and_hides_the_1980_date() {
        let mut v = FakeVehicle::new(&[100, 200, 300, 400, 500]);
        v.drop_every = 3;
        let logs = open(v).list_logs().unwrap();
        assert_eq!(logs.iter().map(|l| l.size).collect::<Vec<_>>(), [100, 200, 300, 400, 500]);
        assert_eq!((logs[0].utc, logs[1].utc), (None, Some(1_797_162_306)));
        assert_eq!(open(FakeVehicle::new(&[])).list_logs().unwrap(), []);
    }

    #[test]
    fn missing_chunks_are_requested_again() {
        for size in [1, 89, 90, 91, 50_000] {
            let mut v = FakeVehicle::new(&[10, size]);
            v.drop_every = if size > 1000 { 23 } else { 2 };
            let want = v.logs[1].clone();
            let mut s = open(v);
            let mut last = 0;
            let got = s
                .download(2, size as u32, |n| {
                    assert!(n >= last);
                    last = n;
                    true
                })
                .unwrap();
            assert!(got == want, "size {size}");
            assert_eq!(last, size as u32);
        }
    }

    #[test]
    fn refuses_while_armed_and_stops_when_arming() {
        let mut v = FakeVehicle::new(&[50_000]);
        v.armed = true;
        let mut s = open(v);
        assert_eq!(s.list_logs(), Err(Failure::Armed));
        assert_eq!(s.download(1, 50_000, |_| true), Err(Failure::Armed));
        assert!(!s.link.requests.contains(&117) && !s.link.requests.contains(&119));

        let mut v = FakeVehicle::new(&[50_000]);
        v.arm_after = Some(100);
        assert_eq!(open(v).download(1, 50_000, |_| true), Err(Failure::Armed));
    }

    #[test]
    fn erasing_waits_until_the_old_logs_are_gone() {
        for (disarmed, want) in [(false, vec![]), (true, vec![20])] {
            let mut v = FakeVehicle::new(&[100, 200, 300]);
            v.logs_when_disarmed = disarmed;
            let mut s = open(v);
            let logs = s.list_logs().unwrap();
            let left = s.erase_logs(&logs, Duration::from_secs(5)).unwrap();
            assert_eq!(left.iter().map(|l| l.size).collect::<Vec<_>>(), want);
            assert_eq!(s.link.requests.iter().filter(|r| **r == 121).count(), 1);
        }
    }

    #[test]
    fn nothing_is_erased_while_armed_or_if_the_logs_changed() {
        let mut s = open(FakeVehicle::new(&[100, 200]));
        let logs = s.list_logs().unwrap();
        s.link.logs.push(vec![1; 50]); // a flight the user has not seen
        assert!(matches!(s.erase_logs(&logs, Duration::from_secs(1)), Err(Failure::Changed(now)) if now.len() == 3));
        let mut other = logs.clone();
        other[0].size = 99; // another flight controller, or another card
        s.link.logs.pop();
        assert!(matches!(s.erase_logs(&other, Duration::from_secs(1)), Err(Failure::Changed(_))));
        s.link.armed = true;
        s.link.heartbeat();
        s.receive().unwrap();
        assert_eq!(s.erase_logs(&logs, Duration::from_secs(1)), Err(Failure::Armed));
        assert!(!s.link.requests.contains(&121));
    }

    #[test]
    fn an_ignored_erase_is_not_reported_as_done() {
        let mut v = FakeVehicle::new(&[100, 200]);
        v.ignore_erase = true;
        let mut s = open(v);
        let logs = s.list_logs().unwrap();
        assert!(matches!(s.erase_logs(&logs, Duration::from_millis(400)), Err(Failure::Other(_))));
    }

    #[test]
    fn listing_and_downloading_never_erase() {
        let mut s = open(FakeVehicle::new(&[500]));
        s.list_logs().unwrap();
        s.download(1, 500, |_| true).unwrap();
        assert!(!s.link.requests.contains(&121));
    }

    #[test]
    fn cancelling_ends_the_transfer_on_the_vehicle() {
        let mut s = open(FakeVehicle::new(&[50_000]));
        assert_eq!(s.download(1, 50_000, |n| n < 10_000), Err(Failure::Cancelled));
        assert_eq!(s.link.requests.last(), Some(&122));
    }

    #[test]
    fn unreadable_card_is_reported_instead_of_hanging() {
        let mut v = FakeVehicle::new(&[9_000]);
        v.dead_from = 4_500;
        let e = open(v).download(1, 9_000, |_| true).unwrap_err().to_string();
        assert!(e.contains("at 50%"), "{e}");
    }

    #[test]
    fn saving_never_replaces_a_different_log() {
        let dir = std::env::temp_dir().join(format!("ardulog-test-{}", std::process::id()));
        let log = RemoteLog { id: 2, size: 3, utc: None };
        let a = save(&dir, &log, b"one").unwrap();
        assert_eq!(a.file_name().unwrap(), "log_2_unknown-date.bin");
        assert_eq!(save(&dir, &log, b"one").unwrap(), a);
        let b = save(&dir, &log, b"two").unwrap();
        assert_eq!(b.file_name().unwrap(), "log_2_unknown-date (2).bin");
        assert_eq!(std::fs::read(a).unwrap(), b"one");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
