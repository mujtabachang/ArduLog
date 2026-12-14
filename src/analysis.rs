//! Derived views of a log: summary, flight modes, events, flight track and parameters.

use crate::dataflash::Log;
use crate::decode::{self, Severity, Vehicle};
use crate::diagnostics::{Code, Incident, incidents};
use crate::geo::Frame;
use chrono::{DateTime, TimeDelta, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const GPS_LEAP_SECONDS: i64 = 18;

/// What the library list and overview show. Cached on disk for the library.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub vehicle: Vehicle,
    pub firmware: String,
    pub board: String,
    pub frame: String,
    /// Start of the log in UTC seconds, taken from GPS time inside the log.
    pub start_utc: Option<i64>,
    pub duration: f64,
    pub armed: f64,
    /// No arming records: armed time follows from the vehicle only logging while armed.
    pub armed_inferred: bool,
    pub modes: Vec<(String, f64)>,
    pub batteries: Vec<Battery>,
    pub vibration: Vec<Vibration>,
    /// Metres, and the field it came from.
    pub max_altitude: Option<(f64, String)>,
    pub max_distance: Option<f64>,
    pub max_speed: Option<f64>,
    pub min_link_quality: Option<f64>,
    pub errors: usize,
    pub incidents: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Vibration {
    pub instance: i64,
    /// Largest absolute vibration per axis, in m/s².
    pub peaks: [Option<f64>; 3],
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Battery {
    pub instance: i64,
    pub start_volts: f64,
    pub min_volts: f64,
    pub used_mah: Option<f64>,
    pub max_amps: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ModeSpan {
    pub number: i64,
    pub name: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub time: f64,
    /// Source record type: MSG, ERR, EV, MODE or ARM.
    pub kind: &'static str,
    pub code: Code,
    pub text: String,
    pub severity: Severity,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TrackPoint {
    pub time: f64,
    /// Metres east and north of the origin.
    pub east: f64,
    pub north: f64,
    /// Metres above home (or above the first fix when only GPS height exists).
    pub up: f64,
    /// A reported loss of fix or a recording gap separates this point from its predecessor.
    pub gap_before: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Track {
    pub points: Vec<TrackPoint>,
    /// Home positions in track coordinates, in order of recording.
    pub homes: Vec<(f64, [f64; 2])>,
    /// Where the track's (0, 0) is on Earth.
    pub frame: Frame,
}

impl Track {
    pub fn home_at(&self, time: f64) -> Option<[f64; 2]> {
        let i = self.homes.partition_point(|h| h.0 <= time);
        self.homes.get(i.saturating_sub(1)).map(|h| h.1)
    }

    pub fn gaps(&self) -> impl Iterator<Item = (&TrackPoint, &TrackPoint)> {
        self.points.windows(2).filter(|p| p[1].gap_before).map(|p| (&p[0], &p[1]))
    }

    pub fn position_at(&self, time: f64) -> Option<TrackPoint> {
        let i = self.points.partition_point(|p| p.time <= time);
        let a = self.points[i.checked_sub(1)?];
        if a.time == time {
            return Some(a);
        }
        let b = self.points.get(i)?;
        if b.gap_before {
            return None;
        }
        let k = (time - a.time) / (b.time - a.time);
        let mix = |x: f64, y: f64| x + (y - x) * k;
        Some(TrackPoint {
            time,
            east: mix(a.east, b.east),
            north: mix(a.north, b.north),
            up: mix(a.up, b.up),
            gap_before: false,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Param {
    pub name: String,
    pub value: f64,
    pub default: Option<f64>,
    /// Times the value was changed while logging.
    pub changes: usize,
}

pub struct Analysis {
    pub summary: Summary,
    pub modes: Vec<ModeSpan>,
    pub armed: Vec<Span>,
    pub events: Vec<Event>,
    pub incidents: Vec<Incident>,
    pub track: Track,
    pub params: Vec<Param>,
}

impl Analysis {
    pub fn new(log: &Log) -> Analysis {
        let params = params(log);
        let (vehicle, firmware, board, frame) = identity(log);
        let modes = modes(log, vehicle);
        let (armed, armed_inferred) = armed(log, &params);
        let events = events(log, vehicle);
        let incidents = incidents(log, &events, vehicle);
        let (track, max_distance) = track(log, vehicle);
        let mut mode_times: Vec<(String, f64)> = Vec::new();
        for m in &modes {
            match mode_times.iter_mut().find(|x| x.0 == m.name) {
                Some(x) => x.1 += m.end - m.start,
                None => mode_times.push((m.name.clone(), m.end - m.start)),
            }
        }
        let summary = Summary {
            vehicle,
            firmware,
            board,
            frame,
            start_utc: start_utc(log),
            duration: log.duration,
            armed: armed.iter().map(|s| s.end - s.start).sum(),
            armed_inferred,
            modes: mode_times,
            batteries: batteries(log, &armed),
            vibration: vibration(log),
            max_altitude: max_altitude(log, vehicle),
            max_distance,
            max_speed: log
                .rows("GPS")
                .filter(|r| r.num("Status").is_some_and(|s| s >= 3.0))
                .filter_map(|r| r.num("Spd"))
                .reduce(f64::max),
            min_link_quality: finite(log, "RSSI", None, "RXLQ").map(|p| p[1]).reduce(f64::min),
            errors: events.iter().filter(|e| e.severity == Severity::Error).count(),
            incidents: incidents.len(),
        };
        Analysis { summary, modes, armed, events, incidents, track, params }
    }

    pub fn mode_at(&self, t: f64) -> Option<&ModeSpan> {
        self.modes.iter().rev().find(|m| m.start <= t)
    }
}

fn finite(log: &Log, msg: &str, instance: Option<i64>, field: &str) -> impl Iterator<Item = [f64; 2]> {
    log.series(msg, instance, field).into_iter().filter(|p| p[1].is_finite())
}

fn identity(log: &Log) -> (Vehicle, String, String, String) {
    let messages: Vec<String> = log.rows("MSG").filter_map(|r| r.text("Message")).collect();
    let ver = log.rows("VER").next();
    let banner = ver
        .and_then(|r| r.text("FWS"))
        .filter(|s| !s.is_empty())
        .or_else(|| messages.iter().find(|m| Vehicle::from_banner(m) != Vehicle::Unknown && m.contains(" V")).cloned())
        .unwrap_or_default();
    let mut vehicle = Vehicle::from_banner(&banner);
    if vehicle == Vehicle::Unknown {
        // VER.BU is the vehicle the firmware was built for (APM_BUILD_*).
        vehicle = match ver.and_then(|r| r.num("BU")).map(|b| b as i64) {
            Some(1) => Vehicle::Rover,
            Some(2) => Vehicle::Copter,
            Some(3) => Vehicle::Plane,
            Some(4) => Vehicle::Tracker,
            Some(7) => Vehicle::Sub,
            _ => Vehicle::Unknown,
        };
    }
    let frame = messages.iter().find_map(|m| m.strip_prefix("Frame: ")).unwrap_or_default().to_string();
    // The board line is the board name followed by the chip id as three hex words.
    let board = messages
        .iter()
        .find_map(|m| {
            let words: Vec<&str> = m.split_whitespace().collect();
            let hex = |w: &&str| w.len() == 8 && w.bytes().all(|b| b.is_ascii_hexdigit());
            (words.len() == 4 && words[1..].iter().all(|w| hex(&w))).then(|| words[0].to_string())
        })
        .unwrap_or_default();
    (vehicle, banner, board, frame)
}

fn start_utc(log: &Log) -> Option<i64> {
    let epoch = Utc.with_ymd_and_hms(1980, 1, 6, 0, 0, 0).unwrap();
    log.rows("GPS").find_map(|r| {
        let (status, week, ms, t) = (r.num("Status")?, r.num("GWk")?, r.num("GMS")?, r.time()?);
        if status < 3.0 || week < 1000.0 {
            return None;
        }
        let offset = TimeDelta::milliseconds(ms as i64 - (t * 1000.0) as i64);
        let at: DateTime<Utc> = epoch + TimeDelta::weeks(week as i64) + offset - TimeDelta::seconds(GPS_LEAP_SECONDS);
        Some(at.timestamp())
    })
}

fn modes(log: &Log, vehicle: Vehicle) -> Vec<ModeSpan> {
    let mut out: Vec<ModeSpan> = Vec::new();
    for r in log.rows("MODE") {
        let Some(t) = r.time() else { continue };
        let Some(number) = r.num("ModeNum").or_else(|| r.num("Mode")).map(|m| m as i64) else { continue };
        if out.last().is_some_and(|m| m.number == number) {
            continue;
        }
        if let Some(last) = out.last_mut() {
            last.end = t;
        }
        out.push(ModeSpan { number, name: decode::mode_name(vehicle, number), start: t, end: log.duration });
    }
    out
}

/// Armed periods, and whether they had to be inferred.
fn armed(log: &Log, params: &[Param]) -> (Vec<Span>, bool) {
    let mut changes: Vec<(f64, bool)> =
        log.rows("ARM").filter_map(|r| Some((r.time()?, r.num("ArmState")? != 0.0))).collect();
    if changes.is_empty() {
        changes = log
            .rows("EV")
            .filter_map(|r| match r.num("Id")? as i64 {
                10 => Some((r.time()?, true)),
                11 => Some((r.time()?, false)),
                _ => None,
            })
            .collect();
    }
    let Some(first) = changes.first() else {
        // With LOG_DISARMED = 0 the log only exists while the vehicle is armed.
        let only_when_armed = params.iter().any(|p| p.name == "LOG_DISARMED" && p.value == 0.0);
        let spans = if only_when_armed { vec![Span { start: 0.0, end: log.duration }] } else { Vec::new() };
        return (spans, only_when_armed);
    };
    let mut spans = Vec::new();
    // A log that opens with a disarm was already armed when it began.
    let mut since = (!first.1).then_some(0.0);
    for (t, on) in changes {
        match (on, since) {
            (true, None) => since = Some(t),
            (false, Some(start)) => {
                spans.push(Span { start, end: t });
                since = None;
            }
            _ => {}
        }
    }
    if let Some(start) = since {
        spans.push(Span { start, end: log.duration });
    }
    (spans, false)
}

fn events(log: &Log, vehicle: Vehicle) -> Vec<Event> {
    let mut out = Vec::new();
    let mut push = |time: Option<f64>, kind, code, text: String, severity| {
        if let Some(time) = time {
            out.push(Event { time, kind, code, text, severity });
        }
    };
    for r in log.rows("MSG") {
        let text = r.text("Message").unwrap_or_default();
        push(r.time(), "MSG", Code::Other, text, Severity::Info);
    }
    for r in log.rows("ERR") {
        let (Some(s), Some(c)) = (r.num("Subsys"), r.num("ECode")) else { continue };
        let (text, severity) = decode::error_text(vehicle, s as i64, c as i64);
        push(r.time(), "ERR", Code::Error { subsystem: s as i64, code: c as i64 }, text, severity);
    }
    for r in log.rows("EV") {
        let Some(id) = r.num("Id").map(|v| v as i64) else { continue };
        let (text, severity) =
            decode::event_name(id).map_or((format!("Event {id}"), Severity::Info), |(t, s)| (t.to_string(), s));
        push(r.time(), "EV", Code::Event(id), text, severity);
    }
    for r in log.rows("MODE") {
        let Some(n) = r.num("ModeNum").or_else(|| r.num("Mode")) else { continue };
        let reason = r.num("Rsn").map_or(0, |v| v as i64);
        let why = decode::mode_reason(reason).map_or(String::new(), |w| format!(" ({w})"));
        let severity = if matches!(reason, 3..=7 | 10 | 11 | 19 | 25 | 29 | 50 | 51) { Severity::Warning } else { Severity::Info };
        let code = Code::Mode { number: n as i64, reason };
        push(r.time(), "MODE", code, format!("{}{why}", decode::mode_name(vehicle, n as i64)), severity);
    }
    for r in log.rows("ARM") {
        let on = r.num("ArmState").is_some_and(|v| v != 0.0);
        let mut text = if on { "Armed" } else { "Disarmed" }.to_string();
        if let Some(m) = r.num("Method").and_then(|m| decode::arm_method(m as i64)) {
            text += &format!(" ({m})");
        }
        if r.num("Forced").is_some_and(|v| v != 0.0) {
            text += ", forced";
        }
        push(r.time(), "ARM", Code::Other, text, Severity::Info);
    }
    out.sort_by(|a, b| a.time.total_cmp(&b.time));
    out
}

fn vibration(log: &Log) -> Vec<Vibration> {
    let mut sensors = BTreeMap::new();
    for row in log.rows("VIBE") {
        let sensor = row.format.instance.map(|i| row.format.fields[i].name.as_str()).unwrap_or("IMU");
        let instance = row.num(sensor).unwrap_or(0.0) as i64;
        let v = sensors.entry(instance).or_insert(Vibration { instance, peaks: [None; 3] });
        for (peak, name) in v.peaks.iter_mut().zip(["VibeX", "VibeY", "VibeZ"]) {
            if let Some(x) = row.num(name).filter(|v| v.is_finite()) {
                *peak = Some(peak.map_or(x.abs(), |p| p.max(x.abs())));
            }
        }
    }
    sensors.into_values().filter(|v| v.peaks.iter().any(Option::is_some)).collect()
}

fn batteries(log: &Log, armed: &[Span]) -> Vec<Battery> {
    let msg = if log.count("BAT") > 0 { "BAT" } else { "CURR" };
    let instances = log.instances(msg);
    let list: Vec<Option<i64>> =
        if instances.is_empty() { vec![None] } else { instances.into_iter().map(Some).collect() };
    list.into_iter()
        .filter_map(|inst| {
            let volts: Vec<[f64; 2]> = finite(log, msg, inst, "Volt").collect();
            // Voltage after disarming includes unplugging the battery, so look at armed time first.
            let while_armed = || volts.iter().filter(|p| armed.iter().any(|s| s.start <= p[0] && p[0] <= s.end));
            let min = while_armed().map(|p| p[1]).reduce(f64::min);
            let start = while_armed().map(|p| p[1]).next().or(volts.first().map(|p| p[1]))?;
            let used: Vec<f64> = finite(log, msg, inst, "CurrTot").map(|p| p[1]).collect();
            Some(Battery {
                instance: inst.unwrap_or(0),
                start_volts: start,
                min_volts: min.or(volts.iter().map(|p| p[1]).reduce(f64::min))?,
                used_mah: used.first().zip(used.last()).map(|(a, b)| b - a),
                max_amps: finite(log, msg, inst, "Curr").map(|p| p[1]).reduce(f64::max),
            })
        })
        .collect()
}

/// Fields giving height above home, best first.
fn height_sources(vehicle: Vehicle) -> &'static [(&'static str, &'static str)] {
    match vehicle {
        Vehicle::Copter => &[("POS", "RelHomeAlt"), ("CTUN", "Alt"), ("BARO", "Alt")],
        _ => &[("POS", "RelHomeAlt"), ("BARO", "Alt")],
    }
}

/// Height above home over time, falling back to GPS height relative to the first fix.
fn heights(log: &Log, vehicle: Vehicle) -> Vec<[f64; 2]> {
    for (m, f) in height_sources(vehicle) {
        let v: Vec<_> = finite(log, m, log.instances(m).first().copied(), f).collect();
        if !v.is_empty() {
            return v;
        }
    }
    let mut v: Vec<_> = finite(log, "GPS", log.instances("GPS").first().copied(), "Alt").collect();
    let ground = v.first().map_or(0.0, |p| p[1]);
    v.iter_mut().for_each(|p| p[1] -= ground);
    v
}

fn interpolate(points: &[[f64; 2]], t: f64) -> f64 {
    let i = points.partition_point(|p| p[0] <= t);
    match (i.checked_sub(1).map(|i| points[i]), points.get(i)) {
        (Some(a), Some(b)) => a[1] + (b[1] - a[1]) * (t - a[0]) / (b[0] - a[0]).max(1e-9),
        (Some(p), None) => p[1],
        (None, Some(p)) => p[1],
        (None, None) => 0.0,
    }
}

fn max_altitude(log: &Log, vehicle: Vehicle) -> Option<(f64, String)> {
    height_sources(vehicle).iter().find_map(|(m, f)| {
        let instance = log.instances(m).first().copied();
        let max = finite(log, m, instance, f).map(|p| p[1]).reduce(f64::max)?;
        Some((max, format!("{m}.{f}")))
    })
}

fn params(log: &Log) -> Vec<Param> {
    let mut map: BTreeMap<String, Param> = BTreeMap::new();
    for r in log.rows("PARM") {
        let (Some(name), Some(value)) = (r.text("Name"), r.num("Value")) else { continue };
        let default = r.num("Default").filter(|d| d.is_finite());
        map.entry(name.clone())
            .and_modify(|p| {
                p.changes += (p.value != value) as usize;
                p.value = value;
                p.default = default.or(p.default);
            })
            .or_insert(Param { name, value, default, changes: 0 });
    }
    map.into_values().collect()
}

/// The GPS track in metres, and the furthest distance from home (or from the first fix).
fn track(log: &Log, vehicle: Vehicle) -> (Track, Option<f64>) {
    let instance = log.format("GPS").and_then(|f| f.instance.map(|i| f.fields[i].name.as_str())).unwrap_or("I");
    let first_gps = log.rows("GPS").filter_map(|r| r.num(instance)).min_by(f64::total_cmp);
    let usable = |lat: f64, lon: f64| lat.abs() <= 90.0 && lon.abs() <= 180.0 && (lat != 0.0 || lon != 0.0);
    let mut samples: Vec<_> = log
        .rows("GPS")
        .filter(|r| r.num(instance) == first_gps)
        .filter_map(|r| {
            let fix = r.num("Lat").zip(r.num("Lng")).filter(|&(lat, lon)| {
                r.num("Status").is_none_or(|s| s >= 3.0) && usable(lat, lon)
            });
            Some((r.time()?, fix))
        })
        .collect();
    samples.sort_by(|a, b| a.0.total_cmp(&b.0));
    let Some(first) = samples.iter().find_map(|s| s.1) else { return (Track::default(), None) };
    // ORGN type 1 is the home position, which may move (for example when arming again).
    let homes: Vec<(f64, f64, f64)> = log
        .rows("ORGN")
        .filter(|r| r.num("Type") == Some(1.0))
        .filter_map(|r| Some((r.time()?, r.num("Lat")?, r.num("Lng")?)))
        .filter(|p| usable(p.1, p.2))
        .collect();
    let (lat, lon) = homes.first().map_or(first, |h| (h.1, h.2));
    let frame = Frame { lat, lon };
    let mut track = Track { frame, ..Default::default() };
    for (time, lat, lon) in homes {
        let (east, north) = frame.to_local(lat, lon);
        track.homes.push((time, [east, north]));
    }
    track.homes.sort_by(|a, b| a.0.total_cmp(&b.0));
    let heights = heights(log, vehicle);
    let mut furthest: f64 = 0.0;
    let mut lost = false;
    for (time, fix) in samples {
        let Some((lat, lon)) = fix else {
            lost = true;
            continue;
        };
        let (east, north) = frame.to_local(lat, lon);
        let [he, hn] = track.home_at(time).unwrap_or_default();
        furthest = furthest.max((east - he).hypot(north - hn));
        let gap_before = track.points.last().is_some_and(|p| lost || time - p.time > 2.0);
        track.points.push(TrackPoint { time, east, north, up: interpolate(&heights, time), gap_before });
        lost = false;
    }
    (track, Some(furthest))
}

/// "5:29" or "1:02:03"
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

/// "4:03.152"
pub fn clock_ms(seconds: f64) -> String {
    let ms = (seconds.max(0.0) * 1000.0).round() as u64;
    format!("{}.{:03}", clock((ms / 1000) as f64), ms % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataflash::test_data::{fmt, msg, pad};

    #[test]
    fn diagnostics_keep_evidence_and_only_link_matching_faults_until_recovery() {
        let mut data = fmt(1, 71, "MSG", "IZ", "TimeMS,Message");
        data.extend(fmt(2, 9, "ERR", "IBB", "TimeMS,Subsys,ECode"));
        data.extend(fmt(3, 9, "MODE", "IBB", "TimeMS,ModeNum,Rsn"));
        data.extend(fmt(4, 8, "RSSI", "IB", "TimeMS,RXLQ"));
        data.extend(msg(1, &[&0u32.to_le_bytes(), &pad("ArduCopter V4.6", 64)]));
        data.extend(msg(4, &[&995u32.to_le_bytes(), &[8]]));
        data.extend(msg(4, &[&1020u32.to_le_bytes(), &[97]]));
        for (id, ms, fields) in [
            (2, 1000u32, [2, 2]),
            (2, 1001, [6, 1]),
            (2, 1002, [5, 1]),
            (3, 1003, [6, 3]),
            (2, 1010, [5, 0]),
            (2, 1100, [5, 1]),
            (2, 3000, [5, 1]),
        ] {
            data.extend(msg(id, &[&ms.to_le_bytes(), &fields]));
        }
        let a = Analysis::new(&Log::parse(data).unwrap());
        assert_eq!((a.summary.incidents, a.summary.errors), (4, 5));
        let first = &a.incidents[0];
        assert_eq!(first.records, [1, 3, 4]);
        assert!(first.explanation.contains("Return to Launch"));
        assert!(first.readings[0].contains("8 at 0:00.995"));
        assert!(a.incidents[3].readings.is_empty());
        assert_eq!(a.events[first.records[0]].code.preset(), Some("RC signal"));
        assert_eq!(a.events[a.incidents[1].records[0]].code.preset(), Some("Battery"));
        assert!(!a.incidents[2].explanation.contains("Return to Launch"));
    }

    #[test]
    fn replay_never_invents_positions_during_fix_loss_or_a_log_gap() {
        let mut data = fmt(1, 16, "GPS", "IBLL", "TimeMS,Status,Lat,Lng");
        for (ms, status) in [(0u32, 3), (200, 3), (300, 2), (400, 3), (3500, 3)] {
            data.extend(msg(1, &[&ms.to_le_bytes(), &[status], &100_000_000i32.to_le_bytes(), &ms.to_le_bytes()]));
        }
        let track = Analysis::new(&Log::parse(data).unwrap()).track;
        assert_eq!(track.gaps().count(), 2);
        assert!(track.position_at(0.1).unwrap().east > 0.0);
        for t in [-0.1, 0.3, 1.0, 3.6] {
            assert!(track.position_at(t).is_none(), "unexpected position at {t}");
        }
        for point in &track.points {
            assert_eq!(track.position_at(point.time), Some(*point));
        }
    }

    #[test]
    fn interpolation_holds_at_the_ends() {
        let p = [[1.0, 10.0], [3.0, 20.0]];
        assert_eq!([0.0, 2.0, 9.0].map(|t| interpolate(&p, t)), [10.0, 15.0, 20.0]);
        assert_eq!(interpolate(&[], 1.0), 0.0);
    }

    #[test]
    fn clocks() {
        assert_eq!(clock(329.9), "5:29");
        assert_eq!(clock(3723.0), "1:02:03");
        assert_eq!(clock_ms(59.9996), "1:00.000");
    }
}
