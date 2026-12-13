//! What to plot and how to thin it out for drawing. No UI code, so it can be tested.

use crate::dataflash::Log;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SeriesKey {
    pub msg: String,
    pub instance: Option<i64>,
    pub field: String,
}

impl SeriesKey {
    pub fn label(&self) -> String {
        match self.instance {
            Some(i) => format!("{}[{i}].{}", self.msg, self.field),
            None => format!("{}.{}", self.msg, self.field),
        }
    }
}

pub struct Series {
    pub points: Vec<[f64; 2]>,
    pub unit: String,
}

impl Series {
    pub fn load(log: &Log, key: &SeriesKey) -> Series {
        let mut points = log.series(&key.msg, key.instance, &key.field);
        if !points.is_sorted_by(|a, b| a[0] <= b[0]) {
            points.sort_by(|a, b| a[0].total_cmp(&b[0]));
        }
        let unit = log.format(&key.msg).and_then(|f| f.field(&key.field)).map_or(String::new(), |f| f.unit.clone());
        Series { points, unit }
    }

    /// The latest sample at or before `t`.
    pub fn at(&self, t: f64) -> Option<f64> {
        let i = self.points.partition_point(|p| p[0] <= t);
        i.checked_sub(1).map(|i| self.points[i][1])
    }

    /// Lines to draw for a time range: at most the extremes of each bucket, so spikes are never
    /// lost, and broken where values are missing (NaN).
    pub fn lines(&self, from: f64, to: f64, buckets: usize) -> Vec<Vec<[f64; 2]>> {
        let p = &self.points;
        // One extra point on each side, so lines run off the edge of the plot.
        let a = p.partition_point(|x| x[0] < from).saturating_sub(1);
        let b = (p.partition_point(|x| x[0] <= to) + 1).min(p.len());
        let visible = &p[a.min(b)..b];
        let mut out = vec![Vec::new()];
        let step = visible.len().div_ceil(buckets.max(1));
        for chunk in visible.chunks(if step <= 4 { usize::MAX } else { step }) {
            for run in chunk.split_inclusive(|x| !x[1].is_finite()) {
                let finite = &run[..run.iter().position(|x| !x[1].is_finite()).unwrap_or(run.len())];
                let line = out.last_mut().unwrap();
                if step <= 4 {
                    line.extend(finite);
                } else if !finite.is_empty() {
                    let lo = (0..finite.len()).min_by(|i, j| finite[*i][1].total_cmp(&finite[*j][1])).unwrap();
                    let hi = (0..finite.len()).max_by(|i, j| finite[*i][1].total_cmp(&finite[*j][1])).unwrap();
                    line.push(finite[lo.min(hi)]);
                    if lo != hi {
                        line.push(finite[lo.max(hi)]);
                    }
                }
                if finite.len() < run.len() && !line.is_empty() {
                    out.push(Vec::new());
                }
            }
        }
        out.retain(|l| !l.is_empty());
        out
    }
}

pub struct PresetPane {
    pub title: String,
    pub series: Vec<SeriesKey>,
}

pub const PRESETS: [&str; 10] = [
    "Battery",
    "RC signal",
    "Attitude",
    "Altitude",
    "Vibration",
    "GPS quality",
    "Motors",
    "Compass",
    "EKF health",
    "Pilot sticks",
];

/// Panes for a preset, using only what the log contains. Field names differ between firmware
/// versions and vehicles, so each entry lists alternatives and the first match wins.
pub fn preset(log: &Log, name: &str) -> Vec<PresetPane> {
    let all = |alternatives: &[&str], limit: usize| -> Vec<SeriesKey> {
        for alt in alternatives {
            let (msg, field) = alt.split_once('.').unwrap();
            if log.count(msg) == 0 || log.format(msg).and_then(|f| f.field(field)).is_none() {
                continue;
            }
            let key = |instance| SeriesKey { msg: msg.into(), instance, field: field.into() };
            let instances = log.instances(msg);
            if instances.is_empty() {
                return vec![key(None)];
            }
            return instances.into_iter().take(limit).map(|i| key(Some(i))).collect();
        }
        Vec::new()
    };
    let one = |list: &[&str]| -> Vec<SeriesKey> { list.iter().flat_map(|s| all(&[s], 1)).collect() };
    let per_instance = |title: &str, msg: &str, fields: &[&str]| -> Vec<(String, Vec<SeriesKey>)> {
        let instances = log.instances(msg);
        let many = instances.len() > 1;
        let list: Vec<Option<i64>> =
            if instances.is_empty() { vec![None] } else { instances.into_iter().map(Some).collect() };
        list.into_iter()
            .take(3)
            .map(|instance| {
                let keys = fields
                    .iter()
                    .filter(|f| log.count(msg) > 0 && log.format(msg).is_some_and(|x| x.field(f).is_some()))
                    .map(|f| SeriesKey { msg: msg.into(), instance, field: f.to_string() })
                    .collect();
                (if many { format!("{title} {}", instance.unwrap_or(0) + 1) } else { title.to_string() }, keys)
            })
            .collect()
    };
    let panes: Vec<(String, Vec<SeriesKey>)> = match name {
        "Battery" => vec![
            ("Voltage".into(), all(&["BAT.Volt", "CURR.Volt"], 4)),
            ("Current".into(), all(&["BAT.Curr", "CURR.Curr"], 4)),
            ("Capacity used".into(), all(&["BAT.CurrTot", "CURR.CurrTot"], 4)),
        ],
        "RC signal" => {
            vec![("Link quality".into(), one(&["RSSI.RXLQ"])), ("Signal strength (0 to 1)".into(), one(&["RSSI.RXRSSI"]))]
        }
        "Attitude" => vec![
            ("Roll".into(), one(&["ATT.DesRoll", "ATT.Roll"])),
            ("Pitch".into(), one(&["ATT.DesPitch", "ATT.Pitch"])),
            ("Yaw".into(), one(&["ATT.DesYaw", "ATT.Yaw"])),
        ],
        "Altitude" => vec![
            ("Altitude".into(), one(&["CTUN.DAlt", "CTUN.Alt", "BARO.Alt", "POS.RelHomeAlt"])),
            ("Climb rate".into(), one(&["CTUN.DCRt", "CTUN.CRt"])),
            ("Throttle".into(), all(&["CTUN.ThO"], 1)),
        ],
        "Vibration" => {
            let mut v = per_instance("Vibration, IMU", "VIBE", &["VibeX", "VibeY", "VibeZ"]);
            v.push(("Accelerometer clipping (count)".into(), all(&["VIBE.Clip", "VIBE.Clip0"], 4)));
            v
        }
        "GPS quality" => vec![
            ("Satellites".into(), all(&["GPS.NSats"], 2)),
            ("HDOP (lower is better)".into(), all(&["GPS.HDop"], 2)),
            ("Estimated accuracy".into(), one(&["GPA.HAcc", "GPA.VAcc"])),
            ("Fix type (3 = 3D)".into(), all(&["GPS.Status"], 2)),
        ],
        "Motors" => vec![
            ("Motor outputs".into(), motor_outputs(log)),
            ("Motor RPM".into(), all(&["ESC.RPM"], 8)),
        ],
        "Compass" => per_instance("Magnetic field, compass", "MAG", &["MagX", "MagY", "MagZ"]),
        "EKF health" => {
            let msg = ["XKF4", "NKF4", "EKF4"].into_iter().find(|m| log.count(m) > 0).unwrap_or("XKF4");
            per_instance("EKF test ratios (above 1 = rejected), core", msg, &["SV", "SP", "SH", "SM"])
        }
        "Pilot sticks" => ["Roll", "Pitch", "Throttle", "Yaw"]
            .iter()
            .enumerate()
            .map(|(i, n)| (format!("{n} input"), one(&[&format!("RCIN.C{}", i + 1)])))
            .collect(),
        _ => Vec::new(),
    };
    panes.into_iter().filter(|p| !p.1.is_empty()).map(|(title, series)| PresetPane { title, series }).collect()
}

/// Output channels that SERVOn_FUNCTION assigns to motors, or the first four when unknown.
/// Planes have no motor functions on most airframes, so throttle (70) and the surfaces count too.
fn motor_outputs(log: &Log) -> Vec<SeriesKey> {
    let mut functions = [0i64; 32];
    for r in log.rows("PARM") {
        let Some(name) = r.text("Name") else { continue };
        let n = name.strip_prefix("SERVO").and_then(|s| s.strip_suffix("_FUNCTION")).and_then(|s| s.parse::<usize>().ok());
        if let (Some(n @ 1..=32), Some(v)) = (n, r.num("Value")) {
            functions[n - 1] = v as i64;
        }
    }
    let is_motor = |f: i64| matches!(f, 33..=40 | 82..=85 | 160..=179);
    let is_surface = |f: i64| matches!(f, 4 | 19 | 21 | 70 | 73..=75 | 77..=80);
    let mut channels: Vec<usize> = (1..=32).filter(|n| is_motor(functions[n - 1])).collect();
    if channels.is_empty() {
        channels = (1..=32).filter(|n| is_surface(functions[n - 1])).collect();
    }
    if channels.is_empty() {
        channels = (1..=4).collect();
    }
    channels
        .into_iter()
        .filter_map(|n| {
            let field = format!("C{n}");
            let msg = ["RCOU", "RCO2", "RCO3"]
                .into_iter()
                .find(|m| log.count(m) > 0 && log.format(m).is_some_and(|f| f.field(&field).is_some()))?;
            Some(SeriesKey { msg: msg.into(), instance: None, field })
        })
        .take(8)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn series(values: &[f64]) -> Series {
        Series { points: values.iter().enumerate().map(|(i, v)| [i as f64, *v]).collect(), unit: String::new() }
    }

    #[test]
    fn missing_values_break_the_line() {
        let s = series(&[f64::NAN, 1.0, 2.0, f64::NAN, f64::NAN, 3.0]);
        assert_eq!(s.lines(0.0, 9.0, 100), vec![vec![[1.0, 1.0], [2.0, 2.0]], vec![[5.0, 3.0]]]);
        assert!(series(&[f64::NAN; 5000]).lines(0.0, 5000.0, 10).is_empty());
        assert!(series(&[]).lines(0.0, 1.0, 10).is_empty());
    }

    #[test]
    fn thinning_keeps_spikes() {
        let mut v = vec![0.0; 100_000];
        v[54_321] = 99.0;
        v[77_777] = -99.0;
        let l = series(&v).lines(0.0, 1e5, 500);
        assert!(l[0].len() <= 1000);
        assert!(l[0].contains(&[54_321.0, 99.0]) && l[0].contains(&[77_777.0, -99.0]));
    }

    #[test]
    fn zoomed_range_includes_neighbours_only() {
        let s = series(&[0.0; 100]);
        let l = s.lines(10.5, 12.5, 100);
        assert_eq!(l[0].iter().map(|p| p[0]).collect::<Vec<_>>(), [10.0, 11.0, 12.0, 13.0]);
        assert_eq!(s.lines(200.0, 300.0, 100)[0].len(), 1);
    }

    #[test]
    fn value_at_a_time() {
        let s = series(&[5.0, 6.0]);
        assert_eq!((s.at(-1.0), s.at(0.5), s.at(9.0)), (None, Some(5.0), Some(6.0)));
    }
}
