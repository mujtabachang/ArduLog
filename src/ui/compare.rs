use super::{Document, date_text, file_name, plots::number, theme};
use ardulog::analysis::{Analysis, Param, Summary};
use ardulog::library::Settings;
use eframe::egui::{self, RichText};
use egui_extras::{Column, TableBuilder};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

struct Row {
    name: String,
    reference: Option<f64>,
    current: Option<f64>,
}

fn parameters(reference: &[Param], current: &[Param]) -> Vec<Row> {
    let mut values = BTreeMap::new();
    for (side, params) in [reference, current].into_iter().enumerate() {
        for p in params {
            values.entry(&p.name).or_insert([None; 2])[side] = Some(p.value);
        }
    }
    values
        .into_iter()
        .filter_map(|(name, [reference, current])| {
            let equal = reference.zip(current).is_some_and(|(a, b)| a == b || (a.is_nan() && b.is_nan()));
            (!equal).then(|| Row { name: name.clone(), reference, current })
        })
        .collect()
}

fn performance(reference: &Summary, current: &Summary) -> Vec<Row> {
    let flights = [reference, current];
    let mut rows = Vec::new();
    let mut add = |name: String, [reference, current]: [Option<f64>; 2]| {
        if reference.is_some() || current.is_some() {
            rows.push(Row { name, reference, current });
        }
    };
    add("Duration (s)".into(), flights.map(|s| Some(s.duration)));
    add("Incidents".into(), flights.map(|s| Some(s.incidents as f64)));
    add("Lowest link quality (%)".into(), flights.map(|s| s.min_link_quality));
    let batteries: BTreeSet<_> = flights.iter().flat_map(|s| s.batteries.iter().map(|b| b.instance)).collect();
    for id in batteries {
        let pair = flights.map(|s| s.batteries.iter().find(|b| b.instance == id));
        let name = format!("Battery {}", id + 1);
        add(format!("{name} start (V)"), pair.map(|b| b.map(|b| b.start_volts)));
        add(format!("{name} minimum (V)"), pair.map(|b| b.map(|b| b.min_volts)));
        add(format!("{name} drop (V)"), pair.map(|b| b.map(|b| b.start_volts - b.min_volts)));
        add(format!("{name} used (mAh)"), pair.map(|b| b.and_then(|b| b.used_mah)));
        add(format!("{name} peak (A)"), pair.map(|b| b.and_then(|b| b.max_amps)));
    }
    let sensors: BTreeSet<_> = flights.iter().flat_map(|s| s.vibration.iter().map(|v| v.instance)).collect();
    for id in sensors {
        for (i, axis) in ["X", "Y", "Z"].iter().enumerate() {
            let peaks = flights.map(|s| s.vibration.iter().find(|v| v.instance == id).and_then(|v| v.peaks[i]));
            add(format!("IMU {} peak {axis} (m/s²)", id + 1), peaks);
        }
    }
    rows
}

pub(super) struct Reference {
    path: PathBuf,
    summary: Summary,
    metrics: Vec<Row>,
    changes: Vec<Row>,
    show_params: bool,
    query: String,
}

impl Reference {
    pub fn new(path: PathBuf, reference: Analysis, current: &Analysis) -> Self {
        Self {
            path,
            metrics: performance(&reference.summary, &current.summary),
            changes: parameters(&reference.params, &current.params),
            summary: reference.summary,
            show_params: false,
            query: String::new(),
        }
    }
}

/// Returns true when the user wants to pick a different reference file.
pub(super) fn show(ui: &mut egui::Ui, doc: &mut Document, settings: &Settings, busy: bool) -> bool {
    let mut pick = false;
    ui.horizontal_wrapped(|ui| {
        ui.heading("Compare flights");
        pick = ui.add_enabled(!busy, theme::primary("Choose reference…")).clicked();
        if busy {
            ui.spinner();
        } else if doc.reference.is_some() && ui.button("Clear reference").clicked() {
            doc.reference = None;
        }
    });
    let Some(other) = &mut doc.reference else {
        ui.add_space(12.0);
        theme::card(ui).show(ui, |ui| {
            ui.strong("What changed since a good flight?");
            ui.label("Choose a second .bin file or select “Compare with open flight” from a library row’s … menu.");
            ui.weak("Compare battery performance, peak vibration and recorded parameter values. The current log stays open.");
        });
        return pick;
    };
    let s = &doc.analysis.summary;
    let dark = ui.visuals().dark_mode;
    for (side, color, path, flight) in [("Reference", 4, &other.path, &other.summary), ("Current", 0, &doc.path, s)] {
        ui.horizontal(|ui| {
            theme::badge(ui, side, theme::series(color, dark));
            let name = settings.flight_name(path).map_or_else(|| file_name(path), str::to_string);
            let label = format!("{name}   ·   {}   ·   {}", date_text(flight.start_utc), flight.firmware);
            ui.add(egui::Label::new(label).truncate()).on_hover_text(path.display().to_string());
        });
    }
    if other.summary.vehicle != s.vehicle || other.summary.firmware != s.firmware {
        ui.colored_label(theme::series(3, dark), "Different vehicles or firmware. Fields and defaults may differ.");
    }
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        ui.selectable_value(&mut other.show_params, false, "Performance");
        ui.selectable_value(&mut other.show_params, true, format!("Parameter differences ({})", other.changes.len()));
        if other.show_params {
            ui.add(egui::TextEdit::singleline(&mut other.query).hint_text("Filter parameters").desired_width(165.0));
            if !other.query.is_empty() && ui.small_button("Clear filter").clicked() {
                other.query.clear();
            }
        }
    });
    let rows = if other.show_params { &other.changes } else { &other.metrics };
    let query = other.query.trim().to_uppercase();
    let rows: Vec<_> = rows.iter().filter(|r| !other.show_params || r.name.contains(&query)).collect();
    if rows.is_empty() {
        ui.weak(if other.changes.is_empty() && doc.analysis.params.is_empty() {
            "Neither log contains recorded parameters."
        } else if other.changes.is_empty() {
            "No recorded parameter differences."
        } else {
            "No parameters match this filter."
        });
        return pick;
    }
    let note = if other.show_params {
        "Last recorded values."
    } else {
        "Vibration is the peak absolute reading on each axis."
    };
    ui.weak(format!("{note} Change = current minus reference. A dash means no reading."));
    let col = (ui.available_width() * 0.19).clamp(62.0, 158.0);
    let text = |v: f64| if other.show_params { (v as f32).to_string() } else { number(v) };
    TableBuilder::new(ui)
        .striped(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::remainder().clip(true))
        .column(Column::exact(col).clip(true))
        .column(Column::exact(col).clip(true))
        .column(Column::exact(col).clip(true))
        .header(28.0, |mut h| {
            for t in [if other.show_params { "Parameter" } else { "Measurement" }, "Reference", "Current", "Change"] {
                h.col(|ui| {
                    ui.strong(t);
                });
            }
        })
        .body(|body| {
            body.rows(27.0, rows.len(), |mut row| {
                let r = rows[row.index()];
                row.col(|ui| {
                    ui.add(egui::Label::new(&r.name).truncate()).on_hover_text(&r.name);
                });
                for v in [r.reference, r.current] {
                    row.col(|ui| {
                        let value = v.map_or_else(|| "–".into(), text);
                        ui.add(egui::Label::new(RichText::new(&value).monospace()).truncate()).on_hover_text(value);
                    });
                }
                row.col(|ui| {
                    let (change, color) = match (r.reference, r.current) {
                        (Some(a), Some(b)) if a == b => ("0".into(), ui.visuals().weak_text_color()),
                        (Some(a), Some(b)) => {
                            let sign = if b > a { "+" } else { "" };
                            (format!("{sign}{}", number(b - a)), theme::series(if b > a { 0 } else { 1 }, dark))
                        }
                        (Some(_), None) => ("Reference only".into(), theme::series(4, dark)),
                        _ => ("Current only".into(), theme::series(0, dark)),
                    };
                    ui.add(egui::Label::new(RichText::new(&change).color(color)).truncate()).on_hover_text(change);
                });
            });
        });
    pick
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardulog::analysis::Battery;

    #[test]
    fn includes_only_changed_and_one_sided_parameters() {
        let p = |name: &str, value| Param { name: name.into(), value, default: None, changes: 0 };
        let rows = parameters(&[p("A", 1.0), p("B", 2.0), p("C", 3.0)], &[p("B", 8.0), p("C", 3.0), p("D", 4.0)]);
        let diff: Vec<_> = rows.iter().map(|r| (r.name.as_str(), r.reference, r.current)).collect();
        assert_eq!(diff, [("A", Some(1.0), None), ("B", Some(2.0), Some(8.0)), ("D", None, Some(4.0))]);
    }

    #[test]
    fn batteries_match_by_instance_not_position() {
        let flight = |instance| Summary {
            batteries: vec![Battery { instance, start_volts: 12.1, min_volts: 11.0, used_mah: None, max_amps: None }],
            ..Default::default()
        };
        let metrics = performance(&flight(1), &flight(0));
        let minima: Vec<_> =
            metrics.iter().filter(|r| r.name.contains("minimum")).map(|r| (r.reference, r.current)).collect();
        assert_eq!(minima, [(None, Some(11.0)), (Some(11.0), None)]);
    }
}
