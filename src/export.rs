//! Standalone reports and original-rate telemetry. Coordinates are opt-in for each export.

use crate::analysis::{Analysis, Track, clock, clock_ms};
use crate::dataflash::Log;
use crate::plotdata::{PRESETS, preset};
use chrono::DateTime;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;

#[derive(Clone, Copy)]
pub enum Format {
    Report,
    Telemetry,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Report => "html",
            Self::Telemetry => "csv",
        }
    }

    pub fn save(self, mut path: PathBuf, log: &Log, a: &Analysis, location: bool) -> io::Result<PathBuf> {
        let ext = self.extension();
        if path.extension().is_none() {
            path.set_extension(ext);
        }
        if !path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext)) {
            return Err(io::Error::other(format!("Choose a file ending in .{ext}")));
        }
        let file = File::create_new(&path).map_err(|e| match e.kind() {
            io::ErrorKind::AlreadyExists => io::Error::other("File already exists. Choose a new filename."),
            _ => e,
        })?;
        let mut out = BufWriter::new(file);
        let written = match self {
            Self::Report => report(&mut out, log, a, location),
            Self::Telemetry => telemetry(&mut out, log, location),
        };
        if let Err(e) = written.and_then(|()| out.flush()) {
            drop(out);
            let _ = std::fs::remove_file(&path);
            return Err(e);
        }
        Ok(path)
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

const HEADER: &str = r#"<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<title>ArduLog flight report</title>
<style>
body{margin:auto;padding:2rem;max-width:56rem;color:#152238;font:16px/1.5 system-ui,sans-serif}
header{border-top:5px solid #0871be;padding-top:1rem;color:#155a91}
h1,h2,p{margin:.4em 0}h2{font-size:1.15rem;margin-top:1.5rem;break-after:avoid}
section{display:flex;flex-wrap:wrap;gap:.6rem}section div{flex:auto;min-width:8rem}
section div,article{border:1px solid #cbd9e8;border-radius:.6rem;padding:.8rem;break-inside:avoid}
strong{display:block;font-size:1.3rem}article{margin:.7rem 0;border-left:4px solid #d95e36}
small,li{color:#455870}time{font-variant-numeric:tabular-nums;color:#155a91;margin-right:.7rem}
svg{display:block;width:100%;break-inside:avoid}footer{border-top:1px solid #cbd9e8;margin-top:2rem;padding-top:.6rem}
@media print{body{padding:0;font-size:10pt}}
</style><body>"#;

fn report(out: &mut impl Write, log: &Log, a: &Analysis, location: bool) -> io::Result<()> {
    let s = &a.summary;
    let date = s
        .start_utc
        .and_then(|t| DateTime::from_timestamp(t, 0))
        .map_or("Unknown date".into(), |t| t.format("%Y-%m-%d %H:%M UTC").to_string());
    writeln!(out, "{HEADER}<header>ArduLog / Flight report<h1>{} &middot; {date}</h1></header>", s.vehicle.name())?;
    let mut metrics = vec![
        ("Duration".to_string(), clock(s.duration)),
        (if s.armed_inferred { "Armed (inferred)" } else { "Armed" }.into(), clock(s.armed)),
        ("Incidents".into(), s.incidents.to_string()),
    ];
    for (label, value, unit) in [
        ("Max altitude", s.max_altitude.as_ref().map(|v| v.0), "m"),
        ("Max distance", s.max_distance, "m"),
        ("Top speed", s.max_speed, "m/s"),
        ("Lowest link quality", s.min_link_quality, "%"),
    ] {
        if let Some(v) = value {
            metrics.push((label.into(), format!("{v:.1} {unit}")));
        }
    }
    writeln!(out, "<section>")?;
    for (label, value) in metrics {
        writeln!(out, "<div>{label}<strong>{value}</strong></div>")?;
    }
    writeln!(out, "</section>")?;
    if log.truncated || log.skipped_bytes > 0 {
        writeln!(out, "<p>Incomplete recording: {} bytes skipped. Some events may be missing.</p>", log.skipped_bytes)?;
    }
    for b in &s.batteries {
        write!(
            out,
            "<h2>Battery {}</h2><p>Start {:.2} V &middot; Minimum {:.2} V",
            b.instance + 1,
            b.start_volts,
            b.min_volts
        )?;
        if let Some(v) = b.used_mah {
            write!(out, " &middot; Used {v:.0} mAh")?;
        }
        if let Some(v) = b.max_amps {
            write!(out, " &middot; Peak {v:.1} A")?;
        }
        writeln!(out, "</p>")?;
    }
    for v in &s.vibration {
        let [x, y, z] = v.peaks.map(|p| p.map_or("not recorded".into(), |p| format!("{p:.2}")));
        writeln!(out, "<p>IMU {} peak vibration (m/s²): X {x}, Y {y}, Z {z}</p>", v.instance + 1)?;
    }
    if !a.modes.is_empty() {
        writeln!(out, r#"<h2>Flight modes</h2><svg viewBox="0 0 1000 28" aria-label="Flight modes and incidents">"#)?;
        let x = |t: f64| 1000.0 * t / s.duration.max(0.001);
        let palette = ["#167ac5", "#da672a", "#078b74", "#815ec6", "#c14984"];
        for m in &a.modes {
            let i = s.modes.iter().position(|(name, _)| *name == m.name).unwrap_or_default();
            let color = palette[i % palette.len()];
            writeln!(
                out,
                r#"<rect x="{:.2}" width="{:.2}" height="28" fill="{color}"><title>{} {}</title></rect>"#,
                x(m.start),
                x(m.end - m.start),
                escape(&m.name),
                clock(m.start)
            )?;
        }
        for item in &a.incidents {
            writeln!(out, r##"<rect x="{:.2}" width="3" height="28" fill="#b71025"/>"##, x(item.time))?;
        }
        let modes = s.modes.iter().map(|(name, t)| format!("{} {}", escape(name), clock(*t))).collect::<Vec<_>>();
        writeln!(out, "</svg><p>{}</p>", modes.join(" &middot; "))?;
    }
    writeln!(out, "<h2>Flight diagnostics</h2>")?;
    if a.incidents.is_empty() {
        writeln!(out, "<p>No errors or warnings recorded.</p>")?;
    }
    for item in &a.incidents {
        writeln!(
            out,
            "<article><b><time>{}</time>{}</b><p>{}</p>",
            clock_ms(item.time),
            escape(&item.title),
            escape(&item.explanation)
        )?;
        if !item.readings.is_empty() {
            writeln!(out, "<small>{}</small>", escape(&item.readings.join(" / ")))?;
        }
        writeln!(out, "<ul>")?;
        for &i in &item.records {
            let e = &a.events[i];
            writeln!(
                out,
                "<li>{} &middot; {} {} &middot; {}</li>",
                clock_ms(e.time),
                e.kind,
                e.code.fields(),
                escape(&e.text)
            )?;
        }
        writeln!(out, "</ul></article>")?;
    }
    if location && !a.track.points.is_empty() {
        route(out, &a.track)?;
    }
    let privacy = if location { "Location included where recorded." } else { "GPS coordinates and route omitted." };
    writeln!(
        out,
        "<footer><small>{privacy} GPS gaps: {}. Generated locally by ArduLog.</small></footer></body></html>",
        a.track.gaps().count()
    )
}

fn route(out: &mut impl Write, track: &Track) -> io::Result<()> {
    let first = track.points[0];
    let (lat, lon) = track.frame.to_geo(first.east, first.north);
    writeln!(out, "<h2>Flight track</h2><p>First fix: {lat:.7}, {lon:.7} &middot; North up</p>")?;
    let (mut x0, mut x1, mut y0, mut y1) = (first.east, first.east, first.north, first.north);
    for p in &track.points {
        (x0, x1) = (x0.min(p.east), x1.max(p.east));
        (y0, y1) = (y0.min(p.north), y1.max(p.north));
    }
    let scale = (760.0 / (x1 - x0).max(1.0)).min(260.0 / (y1 - y0).max(1.0));
    writeln!(out, r##"<svg viewBox="0 0 800 300" stroke="#167ac5" stroke-width="2" fill="none">"##)?;
    for run in track.points.chunk_by(|_, p| !p.gap_before) {
        write!(out, r#"<polyline points=""#)?;
        for p in run {
            let x = 400.0 + scale * (p.east - (x0 + x1) / 2.0);
            let y = 150.0 - scale * (p.north - (y0 + y1) / 2.0);
            write!(out, "{x:.1},{y:.1} ")?;
        }
        writeln!(out, "\"/>")?;
    }
    writeln!(out, "</svg>")
}

fn telemetry(out: &mut impl Write, log: &Log, location: bool) -> io::Result<()> {
    // Use the chart definitions as an allowlist. In particular, never copy arbitrary
    // parameters, messages or vendor position fields into a redacted export.
    let mut fields = BTreeMap::<String, BTreeSet<String>>::new();
    for name in PRESETS {
        for key in preset(log, name).into_iter().flat_map(|p| p.series) {
            fields.entry(key.msg).or_default().insert(key.field);
        }
    }
    let gps = fields.entry("GPS".into()).or_default();
    gps.insert("Spd".into());
    if location {
        gps.extend(["Lat".into(), "Lng".into(), "Alt".into()]);
    }
    writeln!(out, "time_s,message,instance,field,value,unit")?;
    let mut any = false;
    for (name, wanted) in fields {
        let Some(format) = log.format(&name) else { continue };
        let cols: Vec<_> = format.fields.iter().filter(|f| f.is_numeric() && wanted.contains(&f.name)).collect();
        let instance = format.instance.map(|i| format.fields[i].name.as_str());
        for row in log.rows(&name) {
            let Some(time) = row.time().filter(|t| t.is_finite()) else { continue };
            let id = instance.and_then(|i| row.num(i)).map_or(String::new(), |n| (n as i64).to_string());
            for field in &cols {
                let Some(v) = row.num(&field.name).map(|v| v * field.factor).filter(|v| v.is_finite()) else {
                    continue;
                };
                let unit = field.unit.as_str();
                let unit = if unit.chars().all(|c| c.is_alphabetic() || "/%.°²³".contains(c)) { unit } else { "" };
                writeln!(out, "{time:.6},{name},{id},{},{v},{unit}", field.name)?;
                any = true;
            }
        }
    }
    if !any {
        return Err(io::Error::other("No supported telemetry samples were recorded."));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dataflash::test_data::{fmt, msg, pad};

    #[test]
    fn both_exports_respect_location_choice_and_omit_free_text() {
        let mut data = fmt(1, 20, "GPS", "IBLLf", "TimeMS,Status,Lat,Lng,Spd");
        data.extend(fmt(2, 71, "MSG", "IZ", "TimeMS,Message"));
        data.extend(msg(2, &[&0u32.to_le_bytes(), &pad("private location", 64)]));
        for ms in [100u32, 200, 4000, 4500] {
            data.extend(msg(
                1,
                &[
                    &ms.to_le_bytes(),
                    &[3],
                    &123456789i32.to_le_bytes(),
                    &987654321i32.to_le_bytes(),
                    &5.5f32.to_le_bytes(),
                ],
            ));
        }
        let log = Log::parse(data).unwrap();
        let a = Analysis::new(&log);
        for location in [false, true] {
            let (mut csv, mut html) = (Vec::new(), Vec::new());
            telemetry(&mut csv, &log, location).unwrap();
            report(&mut html, &log, &a, location).unwrap();
            let csv = String::from_utf8(csv).unwrap();
            let html = String::from_utf8(html).unwrap();
            assert!(csv.contains("0.100000,GPS,,Spd,5.5,"));
            assert_eq!(html.matches("<polyline").count(), if location { 2 } else { 0 });
            for output in [csv, html] {
                assert_eq!(output.contains("12.3456789"), location);
                assert_eq!(output.contains("98.7654321"), location);
                assert!(!output.contains("private location"));
            }
        }
    }
}
