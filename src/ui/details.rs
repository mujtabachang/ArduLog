//! Overview, events and parameters.

use super::plots::{mode_slot, number};
use super::{Document, Tab, date_text, size_text, theme};
use ardulog::analysis::{Analysis, clock, clock_ms};
use ardulog::decode::Severity;
use eframe::egui::{self, Align2, FontId, RichText, ScrollArea, Sense, Stroke, vec2};
use egui_extras::{Column, TableBuilder};

pub struct EventFilter {
    search: String,
    kinds: [(&'static str, &'static str, bool); 5],
}

impl Default for EventFilter {
    fn default() -> Self {
        let kinds = [("MSG", "Messages"), ("ERR", "Errors"), ("EV", "Events"), ("MODE", "Modes"), ("ARM", "Arming")];
        EventFilter { search: String::new(), kinds: kinds.map(|(k, n)| (k, n, true)) }
    }
}

#[derive(Default)]
pub struct ParamFilter {
    search: String,
    changed_only: bool,
}

/// A bar of flight modes with error marks. Clicking selects a moment.
fn timeline(ui: &mut egui::Ui, a: &Analysis, cursor: &mut f64) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click_and_drag());
    let painter = ui.painter_at(rect);
    let dark = ui.visuals().dark_mode;
    let ink = ui.visuals().text_color();
    let total = a.summary.duration.max(1e-3);
    let x = |t: f64| rect.left() + (t / total) as f32 * rect.width();
    let bar = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), rect.top() + 26.0));
    painter.rect_filled(bar, 4.0, ui.visuals().faint_bg_color);
    for m in &a.modes {
        let part = egui::Rect::from_x_y_ranges(x(m.start)..=(x(m.end) - 2.0).max(x(m.start) + 1.0), bar.y_range());
        let color = theme::series(mode_slot(&a.modes, m.number), dark);
        painter.rect_filled(part, 3.0, color.gamma_multiply(if dark { 0.45 } else { 0.3 }));
        let text = painter.layout_no_wrap(m.name.clone(), FontId::proportional(12.5), ink);
        if text.size().x + 10.0 < part.width() {
            painter.galley(part.left_center() + vec2(6.0, -text.size().y / 2.0), text, ink);
        }
    }
    for e in a.events.iter().filter(|e| e.severity == Severity::Error) {
        painter.vline(x(e.time), bar.y_range(), Stroke::new(2.0, theme::critical()));
    }
    let now = x(*cursor);
    painter.vline(now, bar.y_range(), Stroke::new(1.5, ink));
    let font = FontId::proportional(11.5);
    let weak = ui.visuals().weak_text_color();
    painter.text(rect.left_bottom(), Align2::LEFT_BOTTOM, "0:00", font.clone(), weak);
    painter.text(rect.right_bottom(), Align2::RIGHT_BOTTOM, clock(total), font.clone(), weak);
    let at = now.clamp(rect.left() + 50.0, (rect.right() - 50.0).max(rect.left() + 50.0));
    painter.text(egui::pos2(at, rect.bottom()), Align2::CENTER_BOTTOM, clock(*cursor), font, ink);
    if let Some(pos) = r.interact_pointer_pos() {
        *cursor = (((pos.x - rect.left()) / rect.width()) as f64).clamp(0.0, 1.0) * total;
    }
    if let Some(pos) = r.hover_pos() {
        let t = ((pos.x - rect.left()) / rect.width()) as f64 * total;
        let near = 4.0 / rect.width() as f64 * total;
        let mut text = format!("{}  {}", clock(t), a.mode_at(t).map_or("", |m| m.name.as_str()));
        for e in a.events.iter().filter(|e| e.severity == Severity::Error && (e.time - t).abs() < near) {
            text += &format!("\n{}", e.text);
        }
        r.on_hover_text_at_pointer(text);
    }
}

/// Summary figures in equal columns that fill the width, as many per row as fit.
fn tiles(ui: &mut egui::Ui, items: &[(String, String, String)]) {
    const GAP: f32 = 8.0;
    const PAD: f32 = 12.0;
    let width = ui.available_width();
    let columns = (((width + GAP) / (165.0 + GAP)) as usize).clamp(1, items.len().max(1));
    let each = (width - GAP * (columns - 1) as f32) / columns as f32;
    for row in items.chunks(columns) {
        let (rect, _) = ui.allocate_exact_size(vec2(width, 82.0), Sense::hover());
        for (i, (label, value, note)) in row.iter().enumerate() {
            let cell = egui::Rect::from_min_size(rect.min + vec2(i as f32 * (each + GAP), 0.0), vec2(each, rect.height()));
            ui.painter().rect(cell, 10.0, ui.visuals().faint_bg_color, theme::border(ui), egui::StrokeKind::Inside);
            let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(cell.shrink2(vec2(PAD, 9.0))));
            inner.spacing_mut().item_spacing.y = 2.0;
            inner.add(egui::Label::new(RichText::new(label).weak()).truncate());
            inner.add(egui::Label::new(RichText::new(value).size(21.0).strong()).truncate());
            inner.add(egui::Label::new(RichText::new(note).small().weak()).truncate());
        }
    }
}

pub fn overview(ui: &mut egui::Ui, doc: &mut Document) {
    let (a, log) = (&doc.analysis, &doc.log);
    let s = &a.summary;
    let mut go = None;
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        let mut about = vec![date_text(s.start_utc), size_text(log.size() as u64)];
        about.extend([&s.board, &s.frame].into_iter().filter(|x| !x.is_empty()).cloned());
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 104.0), Sense::hover());
        theme::hero(ui, rect, 0.36, if rect.width() < 700.0 { 110 } else { 215 });
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink2(vec2(18.0, 24.0))));
        let name = if s.firmware.is_empty() { s.vehicle.name() } else { &s.firmware };
        inner.add(egui::Label::new(RichText::new(name).size(22.0).color(theme::ON_ART)).truncate());
        inner.add(egui::Label::new(RichText::new(about.join("   ·   ")).color(theme::ON_ART_WEAK)).truncate());
        ui.add_space(8.0);
        let mut items: Vec<(String, String, String)> = Vec::new();
        let mut tile = |label: &str, value: String, note: &str| items.push((label.into(), value, note.into()));
        tile("Duration", clock(s.duration), "minutes : seconds");
        let armed_note = if s.armed_inferred { "inferred from settings" } else { "from arming records" };
        tile("Armed", if a.armed.is_empty() { "None".into() } else { clock(s.armed) }, armed_note);
        for b in &s.batteries {
            let name = if s.batteries.len() > 1 { format!("Battery {}", b.instance + 1) } else { "Battery".into() };
            tile(&format!("{name} voltage"), format!("{:.2} V", b.start_volts), &format!("start; lowest {:.2} V", b.min_volts));
            if let Some(used) = b.used_mah {
                let peak = b.max_amps.map_or(String::new(), |v| format!("peak current {v:.1} A"));
                tile(&format!("{name} used"), format!("{used:.0} mAh"), &peak);
            }
        }
        if let Some((v, source)) = &s.max_altitude {
            tile("Max altitude", format!("{v:.1} m"), source);
        }
        match s.max_distance {
            Some(v) => {
                let note = if a.track.home.is_some() { "furthest from home" } else { "furthest from first fix" };
                tile("Max distance", format!("{v:.0} m"), note);
            }
            None => tile("Max distance", "Unknown".into(), "no GPS position"),
        }
        if let Some(v) = s.max_speed {
            tile("Max ground speed", format!("{v:.1} m/s"), &format!("{:.0} km/h", v * 3.6));
        }
        if let Some(v) = s.min_link_quality {
            tile("Lowest link quality", format!("{v:.0}%"), "RC receiver");
        }
        tiles(ui, &items);
        ui.add_space(12.0);
        ui.label(RichText::new("Flight modes").strong());
        timeline(ui, a, &mut doc.cursor);
        let modes: Vec<String> = s.modes.iter().map(|(n, t)| format!("{n} {}", clock(*t))).collect();
        ui.weak(if modes.is_empty() { "No mode records".into() } else { modes.join("   ·   ") });
        ui.add_space(12.0);
        let problems: Vec<_> = a.events.iter().filter(|e| e.severity >= Severity::Warning).collect();
        ui.label(RichText::new("Errors and warnings").strong());
        if problems.is_empty() {
            ui.label("✔ None recorded");
        }
        for e in &problems {
            let (icon, color) = theme::severity(e.severity, ui);
            ui.horizontal(|ui| {
                ui.monospace(clock_ms(e.time));
                ui.colored_label(color, icon);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Show in plots").clicked() {
                        go = Some(e.time);
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        let text = if e.kind == "MODE" { format!("Mode changed to {}", e.text) } else { e.text.clone() };
                        ui.add(egui::Label::new(text).truncate());
                    });
                });
            });
        }
        if log.skipped_bytes > 0 {
            ui.add_space(10.0);
            ui.weak(format!("{} bytes of this file were damaged and skipped.", log.skipped_bytes));
        }
    });
    if let Some(t) = go {
        show_in_plots(doc, t);
    }
}

fn show_in_plots(doc: &mut Document, t: f64) {
    doc.cursor = t;
    doc.plots.focus(t);
    doc.tab = Tab::Plots;
}

pub fn events(ui: &mut egui::Ui, doc: &mut Document) {
    timeline(ui, &doc.analysis, &mut doc.cursor);
    let f = &mut doc.events;
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::TextEdit::singleline(&mut f.search).hint_text("Search events").desired_width(200.0));
        for (_, name, on) in &mut f.kinds {
            ui.checkbox(on, *name);
        }
    });
    let query = f.search.trim().to_lowercase();
    let on = |kind: &str| f.kinds.iter().any(|k| k.0 == kind && k.2);
    let list: Vec<_> =
        doc.analysis.events.iter().filter(|e| on(e.kind) && e.text.to_lowercase().contains(&query)).collect();
    ui.weak(format!("{} of {} events. Click one to move the cursor there.", list.len(), doc.analysis.events.len()));
    let mut go = None;
    let mut select = None;
    TableBuilder::new(ui)
        .striped(true)
        .sense(Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(86.0))
        .column(Column::exact(56.0))
        .column(Column::remainder().clip(true))
        .column(Column::exact(110.0))
        .header(24.0, |mut h| {
            for t in ["Time", "Type", "Event", ""] {
                h.col(|ui| {
                    ui.strong(t);
                });
            }
        })
        .body(|body| {
            body.rows(26.0, list.len(), |mut row| {
                let e = list[row.index()];
                row.set_selected((e.time - doc.cursor).abs() < 1e-9);
                row.col(|ui| {
                    ui.add(egui::Label::new(RichText::new(clock_ms(e.time)).monospace()).selectable(false));
                });
                row.col(|ui| {
                    ui.add(egui::Label::new(RichText::new(e.kind).weak()).selectable(false));
                });
                row.col(|ui| {
                    let (icon, color) = theme::severity(e.severity, ui);
                    ui.add(egui::Label::new(RichText::new(icon).color(color)).selectable(false));
                    ui.add(egui::Label::new(&e.text).selectable(false).truncate());
                });
                row.col(|ui| {
                    if ui.small_button("Show in plots").clicked() {
                        go = Some(e.time);
                    }
                });
                if row.response().clicked() {
                    select = Some(e.time);
                }
            });
        });
    if let Some(t) = select {
        doc.cursor = t;
    }
    if let Some(t) = go {
        show_in_plots(doc, t);
    }
}

pub fn parameters(ui: &mut egui::Ui, doc: &mut Document) {
    let f = &mut doc.params;
    let all = &doc.analysis.params;
    if all.is_empty() {
        ui.weak("This log contains no parameters.");
        return;
    }
    let has_defaults = all.iter().any(|p| p.default.is_some());
    ui.horizontal_wrapped(|ui| {
        ui.add(egui::TextEdit::singleline(&mut f.search).hint_text("Search, e.g. FS_THR or batt").desired_width(260.0));
        ui.add_enabled(has_defaults, egui::Checkbox::new(&mut f.changed_only, "Only values changed from default"));
    });
    let query = f.search.trim().to_uppercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let changed = |p: &ardulog::analysis::Param| p.default.is_some_and(|d| d != p.value);
    let list: Vec<_> = all
        .iter()
        .filter(|p| words.iter().all(|w| p.name.contains(w)))
        .filter(|p| !f.changed_only || !has_defaults || changed(p))
        .collect();
    ui.weak(format!("{} of {} parameters, as recorded in this log", list.len(), all.len()));
    // Parameters are stored as 32-bit floats; print them as such, so 0.135 is not 0.13500000536.
    let wide = ui.available_width().min(800.0);
    let text = |v: f64| format!("{}", v as f32);
    TableBuilder::new(ui)
        .striped(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::exact(wide * 0.36).clip(true))
        .column(Column::exact(wide * 0.2).clip(true))
        .column(Column::exact(wide * 0.2).clip(true))
        .column(Column::remainder().clip(true))
        .header(24.0, |mut h| {
            for t in ["Name", "Value", "Default", ""] {
                h.col(|ui| {
                    ui.strong(t);
                });
            }
        })
        .body(|body| {
            body.rows(24.0, list.len(), |mut row| {
                let p = list[row.index()];
                row.col(|ui| {
                    ui.monospace(&p.name);
                });
                row.col(|ui| {
                    let t = RichText::new(text(p.value)).monospace();
                    ui.label(if changed(p) { t.strong() } else { t });
                });
                row.col(|ui| {
                    ui.label(RichText::new(p.default.map_or("not recorded".into(), text)).monospace().weak());
                });
                row.col(|ui| {
                    if p.changes > 0 {
                        let text = format!("changed {} during the log; last value shown", times(p.changes));
                        ui.add(egui::Label::new(&text).truncate()).on_hover_text(text);
                    } else if changed(p) {
                        ui.weak("changed").on_hover_text("Differs from the firmware default");
                    }
                });
            });
        });
}

fn times(n: usize) -> String {
    if n == 1 { "once".into() } else { format!("{} times", number(n as f64)) }
}
