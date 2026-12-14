//! Parser for ArduPilot DataFlash `.bin` logs.
//!
//! The log describes itself: FMT records give each message's layout, and FMTU/UNIT/MULT records
//! give units and multipliers. The only layout known in advance is that of FMT itself.
//!
//! Parsing only indexes record positions; values are decoded from the raw bytes on demand.

use std::collections::HashMap;

const HEAD: [u8; 2] = [0xA3, 0x95];
const FMT_TYPE: u8 = 128;
const FMT_LEN: usize = 89;
/// While recovering from damage, a record whose time jumps more than this is treated as garbage.
const MAX_RESYNC_JUMP_S: f64 = 3600.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i64),
    UInt(u64),
    Float(f64),
    Text(String),
    Array(Vec<i16>),
}

impl Value {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(v) => Some(*v as f64),
            Value::UInt(v) => Some(*v as f64),
            Value::Float(v) => Some(*v),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub kind: u8,
    pub offset: usize,
    /// Display unit, e.g. "V", "°", "mAh". Empty when the log gives none.
    pub unit: String,
    /// Extra factor applied on top of the format's own scaling, to match `unit`.
    pub factor: f64,
}

impl Field {
    pub fn is_numeric(&self) -> bool {
        !matches!(self.kind, b'a' | b'n' | b'N' | b'Z')
    }
}

#[derive(Clone, Debug)]
pub struct Format {
    pub type_id: u8,
    pub name: String,
    pub len: usize,
    pub fields: Vec<Field>,
    /// Index of the field holding the sensor instance number (unit '#').
    pub instance: Option<usize>,
}

impl Format {
    pub fn field(&self, name: &str) -> Option<&Field> {
        self.fields.iter().find(|f| f.name == name)
    }
}

/// Size in bytes and the scaling implied by a format character.
fn kind_info(kind: u8) -> Option<(usize, f64)> {
    Some(match kind {
        b'a' => (64, 1.0),
        b'b' | b'B' | b'M' => (1, 1.0),
        b'h' | b'H' => (2, 1.0),
        b'c' | b'C' => (2, 0.01),
        b'i' | b'I' | b'f' | b'n' => (4, 1.0),
        b'e' | b'E' => (4, 0.01),
        b'L' => (4, 1e-7),
        b'd' | b'q' | b'Q' => (8, 1.0),
        b'g' => (2, 1.0),
        b'N' => (16, 1.0),
        b'Z' => (64, 1.0),
        _ => return None,
    })
}

#[derive(Default)]
pub struct Log {
    data: Vec<u8>,
    formats: Vec<Option<Format>>,
    records: Vec<Vec<u32>>,
    by_name: HashMap<String, u8>,
    /// Boot time in seconds of the earliest record. All times returned are relative to it.
    pub start: f64,
    /// Seconds from the first to the last record.
    pub duration: f64,
    /// Bytes that did not belong to any valid record.
    pub skipped_bytes: usize,
    /// The last record was cut short, as happens when power is lost while logging.
    pub truncated: bool,
}

fn text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).trim_end().to_string()
}

impl Log {
    pub fn parse(data: Vec<u8>) -> Result<Log, String> {
        if data.len() > u32::MAX as usize {
            return Err("This file is larger than 4 GB, which is not supported.".into());
        }
        let mut log = Log {
            formats: vec![None; 256],
            records: vec![Vec::new(); 256],
            data,
            ..Default::default()
        };
        log.formats[FMT_TYPE as usize] = make_format(FMT_TYPE, "FMT", FMT_LEN, "BBnNZ", "Type,Length,Name,Format,Columns");
        log.index();
        if log.records[FMT_TYPE as usize].is_empty() {
            return Err("This is not an ArduPilot DataFlash .bin log (no format records found).".into());
        }
        for f in log.formats.iter().flatten() {
            if !log.records[f.type_id as usize].is_empty() || !log.by_name.contains_key(&f.name) {
                log.by_name.insert(f.name.clone(), f.type_id);
            }
        }
        log.apply_units();
        log.find_time_range();
        Ok(log)
    }

    fn index(&mut self) {
        let n = self.data.len();
        let mut pos = 0;
        let mut damaged = false;
        let mut last_time: Option<f64> = None;
        while pos + 3 <= n {
            if self.data[pos..pos + 2] != HEAD {
                pos += 1;
                self.skipped_bytes += 1;
                damaged = true;
                continue;
            }
            let id = self.data[pos + 2];
            let Some(len) = self.formats[id as usize].as_ref().map(|f| f.len) else {
                pos += 1;
                self.skipped_bytes += 1;
                damaged = true;
                continue;
            };
            let end = pos + len;
            if end > n {
                self.truncated = true;
                // After damage this may be a false header, so keep looking for real records.
                if damaged {
                    pos += 1;
                    self.skipped_bytes += 1;
                    continue;
                }
                return;
            }
            let time = self.raw_time(id, pos);
            let next_ok = end == n || self.data[end..n.min(end + 2)] == HEAD[..(n - end).min(2)];
            let time_ok = match (time, last_time) {
                (Some(t), Some(l)) => (t - l).abs() < MAX_RESYNC_JUMP_S,
                _ => true,
            };
            // A record is suspect when damage precedes or follows it.
            if (damaged && !next_ok) || ((damaged || !next_ok) && !time_ok) {
                pos += 1;
                self.skipped_bytes += 1;
                damaged = true;
                continue;
            }
            damaged = false;
            // Only trust the clock of records with intact neighbours, so garbage cannot set it.
            if time.is_some() && next_ok {
                last_time = time;
            }
            if id == FMT_TYPE {
                self.learn_format(pos);
            }
            self.records[id as usize].push(pos as u32);
            pos = end;
        }
        if pos < n {
            self.skipped_bytes += n - pos;
            self.truncated = true;
        }
        if damaged && pos >= n {
            self.truncated = true;
        }
    }

    fn learn_format(&mut self, pos: usize) {
        let d = &self.data[pos + 3..pos + FMT_LEN];
        let (id, len) = (d[0], d[1] as usize);
        // Never change a layout that already has records: their bounds were checked against it.
        if id == FMT_TYPE || !self.records[id as usize].is_empty() {
            return;
        }
        if let Some(f) = make_format(id, &text(&d[2..6]), len, &text(&d[6..22]), &text(&d[22..86])) {
            self.formats[id as usize] = Some(f);
        }
    }

    fn raw_time(&self, id: u8, pos: usize) -> Option<f64> {
        let f = self.formats[id as usize].as_ref()?.fields.first()?;
        let scale = match f.name.as_str() {
            "TimeUS" => 1e-6,
            "TimeMS" => 1e-3,
            _ => return None,
        };
        Some(self.number(pos, f.kind, f.offset) * scale)
    }

    fn find_time_range(&mut self) {
        let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
        for id in 0..=255u8 {
            let r = &self.records[id as usize];
            if let (Some(a), Some(b)) = (r.first(), r.last()) {
                if let (Some(a), Some(b)) = (self.raw_time(id, *a as usize), self.raw_time(id, *b as usize)) {
                    lo = lo.min(a);
                    hi = hi.max(b);
                }
            }
        }
        if lo <= hi {
            self.start = lo;
            self.duration = hi - lo;
        }
    }

    fn apply_units(&mut self) {
        let table = |name: &str, value: &str| -> HashMap<u8, Value> {
            self.rows(name).filter_map(|r| Some((r.num("Id")? as i64 as u8, r.get(value)?))).collect()
        };
        let units = table("UNIT", "Label");
        let mults = table("MULT", "Mult");
        let todo: Vec<(u8, String, String)> = self
            .rows("FMTU")
            .filter_map(|r| Some((r.num("FmtType")? as u8, r.text("UnitIds")?, r.text("MultIds")?)))
            .collect();
        for (id, unit_ids, mult_ids) in todo {
            let Some(f) = self.formats[id as usize].as_mut() else { continue };
            for (i, field) in f.fields.iter_mut().enumerate() {
                let u = unit_ids.as_bytes().get(i).copied().unwrap_or(b'-');
                let m = mult_ids.as_bytes().get(i).copied().unwrap_or(b'-');
                if u == b'#' {
                    f.instance = Some(i);
                    continue;
                }
                let label = match units.get(&u) {
                    Some(Value::Text(s)) => s.as_str(),
                    _ => "",
                };
                let mult = mults.get(&m).and_then(Value::as_f64).filter(|m| *m != 0.0);
                let implied = kind_info(field.kind).map_or(1.0, |k| k.1);
                (field.unit, field.factor) = display_unit(label, mult.map_or(1.0, |m| m / implied));
            }
        }
    }

    fn number(&self, pos: usize, kind: u8, offset: usize) -> f64 {
        let b = &self.data[pos + offset..];
        macro_rules! n {
            ($t:ty) => {
                <$t>::from_le_bytes(b[..size_of::<$t>()].try_into().unwrap()) as f64
            };
        }
        match kind {
            b'b' => n!(i8),
            b'B' | b'M' => n!(u8),
            b'h' => n!(i16),
            b'H' => n!(u16),
            // Dividing (rather than multiplying by 0.01) gives exactly rounded decimals.
            b'c' => n!(i16) / 100.0,
            b'C' => n!(u16) / 100.0,
            b'i' => n!(i32),
            b'I' => n!(u32),
            b'e' => n!(i32) / 100.0,
            b'E' => n!(u32) / 100.0,
            b'L' => n!(i32) / 1e7,
            b'f' => n!(f32),
            b'd' => n!(f64),
            b'q' => n!(i64),
            b'Q' => n!(u64),
            b'g' => half(u16::from_le_bytes([b[0], b[1]])),
            _ => f64::NAN,
        }
    }

    pub fn size(&self) -> usize {
        self.data.len()
    }

    pub fn format(&self, name: &str) -> Option<&Format> {
        self.formats[*self.by_name.get(name)? as usize].as_ref()
    }

    /// All message types that occur in the log, by name.
    pub fn messages(&self) -> Vec<(&Format, usize)> {
        let mut v: Vec<_> = self
            .formats
            .iter()
            .flatten()
            .map(|f| (f, self.records[f.type_id as usize].len()))
            .filter(|(_, n)| *n > 0)
            .collect();
        v.sort_by(|a, b| a.0.name.cmp(&b.0.name));
        v
    }

    pub fn count(&self, name: &str) -> usize {
        self.by_name.get(name).map_or(0, |id| self.records[*id as usize].len())
    }

    pub fn rows<'a>(&'a self, name: &str) -> impl Iterator<Item = Row<'a>> + 'a {
        let id = self.by_name.get(name).copied();
        let id = id.or_else(|| self.formats.iter().flatten().find(|f| f.name == name).map(|f| f.type_id));
        id.into_iter().flat_map(move |id| {
            let format = self.formats[id as usize].as_ref().unwrap();
            self.records[id as usize].iter().map(move |p| Row { log: self, format, pos: *p as usize })
        })
    }

    /// Distinct instance numbers of a message, or empty when it has no instance field.
    pub fn instances(&self, name: &str) -> Vec<i64> {
        let Some(i) = self.format(name).and_then(|f| f.instance) else { return Vec::new() };
        let mut v: Vec<i64> = self.rows(name).map(|r| r.num_at(i) as i64).collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Time series of one numeric field, in display units. Non-finite values are kept.
    pub fn series(&self, msg: &str, instance: Option<i64>, field: &str) -> Vec<[f64; 2]> {
        let Some(f) = self.format(msg) else { return Vec::new() };
        let Some(i) = f.fields.iter().position(|x| x.name == field && x.is_numeric()) else { return Vec::new() };
        let factor = f.fields[i].factor;
        self.rows(msg)
            .filter(|r| match (instance, f.instance) {
                (Some(want), Some(col)) => r.num_at(col) as i64 == want,
                _ => true,
            })
            .filter_map(|r| Some([r.time()?, r.num_at(i) * factor]))
            .collect()
    }
}

#[derive(Clone, Copy)]
pub struct Row<'a> {
    log: &'a Log,
    pub format: &'a Format,
    pos: usize,
}

impl Row<'_> {
    /// Seconds since the start of the log.
    pub fn time(&self) -> Option<f64> {
        self.log.raw_time(self.format.type_id, self.pos).map(|t| t - self.log.start)
    }

    fn num_at(&self, i: usize) -> f64 {
        let f = &self.format.fields[i];
        self.log.number(self.pos, f.kind, f.offset)
    }

    /// Numeric value with only the format's own scaling applied (what pymavlink reports).
    pub fn num(&self, name: &str) -> Option<f64> {
        let f = self.format.field(name).filter(|f| f.is_numeric())?;
        Some(self.log.number(self.pos, f.kind, f.offset))
    }

    pub fn text(&self, name: &str) -> Option<String> {
        match self.get(name)? {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }

    pub fn get(&self, name: &str) -> Option<Value> {
        let f = self.format.field(name)?;
        let b = &self.log.data[self.pos + f.offset..];
        Some(match f.kind {
            b'n' => Value::Text(text(&b[..4])),
            b'N' => Value::Text(text(&b[..16])),
            b'Z' => Value::Text(text(&b[..64])),
            b'a' => Value::Array(b[..64].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]])).collect()),
            b'Q' => Value::UInt(u64::from_le_bytes(b[..8].try_into().unwrap())),
            b'q' => Value::Int(i64::from_le_bytes(b[..8].try_into().unwrap())),
            b'b' | b'B' | b'M' | b'h' | b'H' | b'i' | b'I' => Value::Int(self.log.number(self.pos, f.kind, f.offset) as i64),
            _ => Value::Float(self.log.number(self.pos, f.kind, f.offset)),
        })
    }
}

/// Builds a format, or `None` if the description is inconsistent.
fn make_format(type_id: u8, name: &str, len: usize, kinds: &str, columns: &str) -> Option<Format> {
    if name.is_empty() || len < 3 {
        return None;
    }
    let mut offset = 3;
    let mut fields = Vec::new();
    let names: Vec<&str> = columns.split(',').collect();
    for (i, kind) in kinds.bytes().enumerate() {
        let (size, _) = kind_info(kind)?;
        if offset + size > len {
            return None;
        }
        let name = names.get(i).map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        fields.push(Field { name: name.unwrap_or(format!("field{i}")), kind, offset, unit: String::new(), factor: 1.0 });
        offset += size;
    }
    Some(Format { type_id, name: name.to_string(), len, fields, instance: None })
}

/// Turns a log unit and its leftover multiplier into a label and a factor, using an SI prefix
/// ("mAh", "cm/s") where that reads naturally and scaling the value otherwise.
fn display_unit(label: &str, mult: f64) -> (String, f64) {
    let near = |x: f64| (mult / x - 1.0).abs() < 1e-6;
    let pretty = match label {
        "UNKNOWN" | "instance" | "satellites" => "",
        "deg" | "degheading" | "deglatitude" | "deglongitude" => "°",
        "deg/s" => "°/s",
        "deg/s/s" => "°/s²",
        "m/s/s" => "m/s²",
        "rad/s/s" => "rad/s²",
        "degC" => "°C",
        "Ohm" => "Ω",
        "Watt" => "W",
        "W.h" => "Wh",
        "us" => "µs",
        other => other,
    };
    if near(1.0) {
        return (pretty.to_string(), 1.0);
    }
    let prefixable = matches!(label, "A" | "Ah" | "V" | "Watt" | "W.h" | "Gauss" | "m" | "m/s" | "m/s/s" | "s" | "Pa" | "Ohm");
    let prefix = [(1e-2, "c"), (1e-3, "m"), (1e-6, "µ"), (1e-9, "n"), (1e3, "k")].iter().find(|p| near(p.0));
    match prefix {
        Some((v, p)) if prefixable && (*v != 1e-2 || label.starts_with('m')) => (format!("{p}{pretty}"), 1.0),
        _ => (pretty.to_string(), mult),
    }
}

fn half(h: u16) -> f64 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = ((h >> 10) & 0x1f) as i32;
    let frac = (h & 0x3ff) as f64;
    sign * match exp {
        0 => frac * 2f64.powi(-24),
        31 if frac == 0.0 => f64::INFINITY,
        31 => f64::NAN,
        _ => (1.0 + frac / 1024.0) * 2f64.powi(exp - 15),
    }
}

#[cfg(test)]
pub(crate) mod test_data {
    pub fn pad(s: &str, n: usize) -> Vec<u8> {
        let mut v = s.as_bytes().to_vec();
        v.resize(n, 0);
        v
    }

    pub fn fmt(id: u8, len: u8, name: &str, kinds: &str, cols: &str) -> Vec<u8> {
        let mut v = vec![0xA3, 0x95, 128, id, len];
        v.extend(pad(name, 4));
        v.extend(pad(kinds, 16));
        v.extend(pad(cols, 64));
        v
    }

    pub fn msg(id: u8, body: &[&[u8]]) -> Vec<u8> {
        let mut v = vec![0xA3, 0x95, id];
        body.iter().for_each(|b| v.extend(*b));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::test_data::*;
    use super::*;

    fn bat(t: u64, inst: u8, volt: f32, curr: i16) -> Vec<u8> {
        msg(10, &[&t.to_le_bytes(), &[inst], &volt.to_le_bytes(), &curr.to_le_bytes()])
    }

    fn sample() -> Vec<u8> {
        let mut v = fmt(128, 89, "FMT", "BBnNZ", "Type,Length,Name,Format,Columns");
        v.extend(fmt(10, 18, "BAT", "QBfc", "TimeUS,Inst,Volt,Curr"));
        v.extend(bat(5_000_000, 0, 16.5, 1234));
        v.extend(bat(6_000_000, 1, 12.0, -50));
        v.extend(bat(7_000_000, 0, f32::NAN, 0));
        v
    }

    #[test]
    fn reads_records_from_their_own_format() {
        let log = Log::parse(sample()).unwrap();
        assert_eq!(log.count("BAT"), 3);
        assert_eq!((log.start, log.duration), (5.0, 2.0));
        let r = log.rows("BAT").next().unwrap();
        assert_eq!(r.num("Volt"), Some(16.5));
        assert_eq!(r.num("Curr"), Some(12.34));
        assert_eq!(r.get("TimeUS"), Some(Value::UInt(5_000_000)));
        assert!(log.series("BAT", None, "Volt")[2][1].is_nan());
        assert!(!log.truncated);
        assert_eq!(log.skipped_bytes, 0);
    }

    #[test]
    fn units_multipliers_and_instances_come_from_the_log() {
        let mut v = fmt(1, 28, "UNIT", "QbZ", "TimeUS,Id,Label");
        v[4] = 76;
        v.extend(fmt(2, 20, "MULT", "Qbd", "TimeUS,Id,Mult"));
        v.extend(fmt(3, 44, "FMTU", "QBNN", "TimeUS,FmtType,UnitIds,MultIds"));
        v.extend(sample());
        let t = 5_000_000u64.to_le_bytes();
        v.extend(msg(1, &[&t, b"v", &pad("V", 64)]));
        v.extend(msg(1, &[&t, b"a", &pad("Ah", 64)]));
        v.extend(msg(2, &[&t, b"C", &1e-3f64.to_le_bytes()]));
        v.extend(msg(2, &[&t, b"E", &1e-5f64.to_le_bytes()]));
        v.extend(msg(3, &[&t, &[10], &pad("s#va", 16), &pad("F-CE", 16)]));
        let log = Log::parse(v).unwrap();
        let f = log.format("BAT").unwrap();
        assert_eq!(f.instance, Some(1));
        assert_eq!(f.field("Volt").unwrap().unit, "mV");
        assert_eq!(f.field("Curr").unwrap().unit, "mAh");
        assert_eq!(log.instances("BAT"), vec![0, 1]);
        assert_eq!(log.series("BAT", Some(1), "Volt"), vec![[1.0, 12.0]]);
    }

    #[test]
    fn every_truncation_point_is_safe_and_keeps_whole_records() {
        let full = sample();
        for n in 89..full.len() {
            let log = Log::parse(full[..n].to_vec()).unwrap();
            assert_eq!(log.count("BAT"), n.saturating_sub(178) / 18, "cut at {n}");
            assert_eq!(log.truncated, n > 89 && n < 178 || n > 178 && (n - 178) % 18 != 0, "cut at {n}");
        }
    }

    #[test]
    fn unknown_messages_and_garbage_are_skipped() {
        let mut v = sample();
        v.extend(msg(77, &[&[1, 2, 3, 4, 5]])); // no FMT for type 77
        v.extend(bat(8_000_000, 0, 15.0, 0));
        v.extend([0xA3, 0x95, 10, 9, 9, 9]); // a BAT header with the rest missing
        v.extend(bat(9_000_000, 0, 14.0, 0));
        v.extend(bat(10_000_000, 0, 13.0, 0));
        let log = Log::parse(v).unwrap();
        assert!(log.skipped_bytes > 0);
        let volts: Vec<f64> = log.series("BAT", None, "Volt").iter().map(|p| p[1]).collect();
        assert_eq!(volts[3..], [15.0, 14.0, 13.0]);
    }

    #[test]
    fn formats_that_do_not_add_up_are_ignored() {
        let mut v = fmt(20, 5, "BAD", "QQ", "a,b"); // 19 bytes declared as 5
        v.extend(fmt(21, 0, "ZERO", "", ""));
        v.extend(fmt(22, 7, "ODD", "?", "a"));
        v.extend(sample());
        v.extend(fmt(10, 200, "BAT", "Z", "Other")); // redefinition after use
        let log = Log::parse(v).unwrap();
        assert!(log.format("BAD").is_none() && log.format("ZERO").is_none() && log.format("ODD").is_none());
        assert_eq!(log.series("BAT", None, "Volt").len(), 3);
    }

    #[test]
    fn files_that_are_not_logs_are_refused() {
        assert!(Log::parse(Vec::new()).is_err());
        assert!(Log::parse(b"hello, this is a text file".repeat(50)).is_err());
        assert!(Log::parse(vec![0xA3; 4096]).is_err());
    }

    #[test]
    fn half_floats() {
        assert_eq!(half(0x3C00), 1.0);
        assert_eq!(half(0xC000), -2.0);
        assert_eq!(half(0x0000), 0.0);
        assert!(half(0x7E00).is_nan());
    }

    #[test]
    fn unit_labels() {
        assert_eq!(display_unit("Ah", 1e-3), ("mAh".into(), 1.0));
        assert_eq!(display_unit("m/s", 1e-2), ("cm/s".into(), 1.0));
        assert_eq!(display_unit("deg", 1e-2), ("°".into(), 1e-2));
        assert_eq!(display_unit("V", 1.0), ("V".into(), 1.0));
    }
}
