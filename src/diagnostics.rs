//! Relate controller reports by their numeric codes, not by matching translated messages.

use crate::analysis::{Event, clock_ms};
use crate::dataflash::Log;
use crate::decode::{self, Severity, Vehicle};
use crate::plotdata::{Series, preset};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Code {
    Error { subsystem: i64, code: i64 },
    Mode { number: i64, reason: i64 },
    Event(i64),
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Topic {
    Radio,
    Battery,
    Gps,
    Estimator,
    Compass,
    Vibration,
    Thrust,
    Control,
    Fence,
    Terrain,
    GroundStation,
}

impl Code {
    fn topic(self) -> Option<Topic> {
        use Code::*;
        use Topic::*;
        Some(match self {
            Error { subsystem: 2 | 5, .. } | Mode { reason: 3 | 48, .. } => Radio,
            Error { subsystem: 6, .. } | Mode { reason: 4, .. } => Battery,
            Error { subsystem: 7 | 11, .. } | Mode { reason: 7, .. } | Event(19) => Gps,
            Error { subsystem: 16 | 17 | 24 | 31, .. } | Mode { reason: 6 | 50, .. } => Estimator,
            Error { subsystem: 3, .. } => Compass,
            Error { subsystem: 29, .. } => Vibration,
            Error { subsystem: 25, .. } => Thrust,
            Error { subsystem: 12, .. } | Mode { reason: 19, .. } => Control,
            Error { subsystem: 9, .. } | Mode { reason: 10, .. } => Fence,
            Error { subsystem: 21 | 23, .. } | Mode { reason: 11, .. } => Terrain,
            Error { subsystem: 8, .. } | Mode { reason: 5, .. } => GroundStation,
            _ => return None,
        })
    }

    pub fn preset(self) -> Option<&'static str> {
        use Topic::*;
        Some(match self.topic() {
            Some(Radio) => "RC signal",
            Some(Battery) => "Battery",
            Some(Gps) => "GPS quality",
            Some(Estimator) => "EKF health",
            Some(Compass) => "Compass",
            Some(Vibration) => "Vibration",
            Some(Thrust) => "Motors",
            Some(Control) => "Attitude",
            Some(Terrain) => "Altitude",
            _ => match self {
                Code::Error { subsystem: 18, .. } => "Altitude",
                Code::Error { subsystem: 28, .. } => "Pilot sticks",
                Code::Event(54 | 59) => "Motors",
                Code::Event(34 | 35) => "Attitude",
                _ => return None,
            },
        })
    }

    pub fn fields(self) -> String {
        match self {
            Code::Error { subsystem, code } => format!("Subsys={subsystem} ECode={code}"),
            Code::Mode { number, reason } => format!("Mode={number} Rsn={reason}"),
            Code::Event(id) => format!("Id={id}"),
            Code::Other => String::new(),
        }
    }
}

#[derive(Debug)]
pub struct Incident {
    pub time: f64,
    pub severity: Severity,
    pub title: String,
    pub explanation: String,
    pub readings: Vec<String>,
    /// Indices into the original chronological event list.
    pub records: Vec<usize>,
}

fn describe(events: &[Event], item: &mut Incident, vehicle: Vehicle) {
    let first = &events[item.records[0]];
    let records = || item.records.iter().map(|&i| &events[i]);
    let has = |subsystem, code| records().any(|e| e.code == Code::Error { subsystem, code });
    let mode = records().find_map(|e| match e.code {
        Code::Mode { number, reason } => Some((number, reason)),
        _ => None,
    });
    let mut text = Vec::new();
    if has(2, 2) {
        text.push("The controller did not receive a radio frame on time.".to_string());
    }
    if has(16, 2) {
        text.push("The controller flagged its position estimate as unreliable.".to_string());
    }
    // Only a logged mode reason attributes a mode change to a fault.
    if let Some((number, reason)) = mode {
        let name = decode::mode_name(vehicle, number);
        let name = if name == "RTL" { "Return to Launch (RTL)".into() } else { name };
        let reason = decode::mode_reason(reason).unwrap_or("unknown");
        text.push(format!("The controller switched to {name}. Recorded reason: {reason}."));
    }
    use Topic::*;
    let hint = match first.code.topic() {
        Some(Radio) => {
            if has(5, 1) || mode.is_some() {
                item.title = "Radio failsafe".into();
            }
            "A weak link or interrupted receiver power can cause signal loss. Check link quality just before the event."
        }
        Some(Battery) => {
            "A voltage dip under load or low remaining capacity can trigger this. Compare voltage, current and capacity used."
        }
        Some(Gps) => {
            "Check fix type, satellite count and accuracy for signs of lost reception or an unreliable position."
        }
        Some(Estimator) => {
            "The estimator combines several sensors. Check which EKF test ratios rose and compare them with GPS quality."
        }
        Some(Compass) => "Compare magnetic field readings across compasses for interference or disagreement.",
        Some(Vibration) => "Check the axes for spikes and the accelerometer clipping counters for increases.",
        Some(Thrust) => "Compare motor outputs and RPM for a motor that stopped responding to demand.",
        Some(Control) => "Compare commanded and measured attitude to see when they diverged.",
        Some(Fence) => "Compare the recorded position and altitude with the configured fence.",
        Some(Terrain) => "Check the altitude trace and the controller's terrain messages at this time.",
        Some(GroundStation) => "The ground station link is separate from the radio receiver link.",
        None => "",
    };
    if !hint.is_empty() {
        text.push(hint.to_string());
    }
    item.explanation = text.join(" ");
}

fn readings(log: &Log, events: &[Event], items: &mut [Incident]) {
    // Decode each field once, even when the same fault repeats many times.
    let mut groups = HashMap::<_, Vec<&mut Incident>>::new();
    for item in items {
        if let Some(name) = events[item.records[0]].code.preset() {
            groups.entry(name).or_default().push(item);
        }
    }
    for (name, mut group) in groups {
        for key in preset(log, name).into_iter().flat_map(|p| p.series).take(3) {
            let series = Series::load(log, &key);
            for item in &mut group {
                let end = series.points.partition_point(|p| p[0] <= item.time);
                let Some(&[time, value]) = series.points[..end].last() else { continue };
                if item.time - time > 1.0 || !value.is_finite() {
                    continue;
                }
                let value = format!("{value:.2}");
                let value = value.trim_end_matches('0').trim_end_matches('.');
                let unit = series.unit.as_str();
                item.readings.push(format!("{}  {value}{unit} at {}", key.label(), clock_ms(time)));
            }
        }
    }
}

pub fn incidents(log: &Log, events: &[Event], vehicle: Vehicle) -> Vec<Incident> {
    let mut result: Vec<Incident> = Vec::new();
    let mut recent: HashMap<Topic, usize> = HashMap::new();
    for (i, event) in events.iter().enumerate() {
        let topic = event.code.topic();
        if event.severity < Severity::Warning {
            if let Some(topic) = topic {
                recent.remove(&topic);
            }
            continue;
        }
        // Anchor to the first report, so repeating errors cannot swallow an entire flight.
        if let Some(index) = topic.and_then(|t| recent.get(&t).copied()) {
            let item = &mut result[index];
            if event.time - item.time <= 1.0 {
                item.records.push(i);
                item.severity = item.severity.max(event.severity);
                continue;
            }
        }
        if let Some(topic) = topic {
            recent.insert(topic, result.len());
        }
        let title = match event.code {
            Code::Mode { reason, .. } => {
                let reason = decode::mode_reason(reason).unwrap_or("unknown reason");
                format!("Mode change: {reason}")
            }
            _ => event.text.clone(),
        };
        result.push(Incident {
            time: event.time,
            severity: event.severity,
            title,
            explanation: String::new(),
            readings: Vec::new(),
            records: vec![i],
        });
    }
    for item in &mut result {
        describe(events, item, vehicle);
    }
    readings(log, events, &mut result);
    result
}
