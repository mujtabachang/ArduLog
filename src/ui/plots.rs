use super::{Document, theme};
use ardulog::analysis::{clock, clock_ms};
use ardulog::dataflash::Log;
use ardulog::decode::Severity;
use ardulog::geo::round_step;
use ardulog::plotdata::{PRESETS, Series, SeriesKey, preset};
use eframe::egui::{self, Align2, Color32, RichText, ScrollArea, Sense, Vec2};
use egui_plot::{GridMark, Line, LineStyle, Plot, Span, VLine};
use std::collections::HashMap;
use std::sync::Arc;

const MIN_SPAN_S: f64 = 0.05;
const MIN_PANE_HEIGHT: f32 = 130.0;

struct Pane {
    id: u64,
    title: String,
    /// Each series keeps its colour slot when others are removed.
    series: Vec<(SeriesKey, usize)>,
}

/// One entry of the field list: a message, or one instance of it.
struct Node {
    title: String,
    msg: String,
    instance: Option<i64>,
    fields: Vec<(String, String)>,
}

pub struct Plots {
    panes: Vec<Pane>,
    target: usize,
    next_id: u64,
    pub view: (f64, f64),
    duration: f64,
    nodes: Vec<Node>,
    cache: HashMap<SeriesKey, Arc<Series>>,
    search: String,
    preset: Option<&'static str>,
    show_modes: bool,
    show_errors: bool,
    auto_y: bool,
    /// Vertical ranges while automatic fitting is off, by pane id.
    fixed_y: HashMap<u64, (f64, f64)>,
    select_from: Option<f64>,
}

impl Plots {
    pub fn new(log: &Log) -> Plots {
        let mut nodes = Vec::new();
        for (f, _) in log.messages() {
            let timed = f.fields.first().is_some_and(|x| x.name.starts_with("Time"));
            if !timed || matches!(f.name.as_str(), "FMTU" | "UNIT" | "MULT" | "PARM" | "FILE") {
                continue;
            }
            let fields: Vec<_> = f
                .fields
                .iter()
                .enumerate()
                .skip(1)
                .filter(|(i, x)| x.is_numeric() && f.instance != Some(*i))
                .map(|(_, x)| (x.name.clone(), x.unit.clone()))
                .collect();
            if fields.is_empty() {
                continue;
            }
            let instances = log.instances(&f.name);
            if instances.is_empty() {
                nodes.push(Node { title: f.name.clone(), msg: f.name.clone(), instance: None, fields });
            } else {
                for i in instances {
                    let title = format!("{}[{i}]", f.name);
                    nodes.push(Node { title, msg: f.name.clone(), instance: Some(i), fields: fields.clone() });
                }
            }
        }
        let duration = log.duration.max(MIN_SPAN_S);
        let mut p = Plots {
            panes: Vec::new(),
            target: 0,
            next_id: 0,
            view: (0.0, duration),
            duration,
            nodes,
            cache: HashMap::new(),
            search: String::new(),
            preset: None,
            show_modes: true,
            show_errors: true,
            auto_y: true,
            fixed_y: HashMap::new(),
            select_from: None,
        };
        p.load_preset(log, "Battery");
        p
    }

    fn load_preset(&mut self, log: &Log, name: &'static str) {
        self.panes.clear();
        self.fixed_y.clear();
        for p in preset(log, name) {
            let series = p.series.into_iter().take(theme::SERIES_COLORS).enumerate().map(|(i, k)| (k, i)).collect();
            self.next_id += 1;
            self.panes.push(Pane { id: self.next_id, title: p.title, series });
        }
        self.target = 0;
        self.preset = Some(name);
    }

    fn add_pane(&mut self) {
        self.next_id += 1;
        self.panes.push(Pane { id: self.next_id, title: String::new(), series: Vec::new() });
        self.target = self.panes.len() - 1;
        self.preset = None;
    }

    /// Adds a field to the selected chart, or removes it if it is already there.
    fn toggle(&mut self, key: SeriesKey) {
        if self.panes.is_empty() {
            self.add_pane();
        }
        self.target = self.target.min(self.panes.len() - 1);
        let pane = &mut self.panes[self.target];
        if let Some(i) = pane.series.iter().position(|s| s.0 == key) {
            pane.series.remove(i);
        } else if let Some(slot) = (0..theme::SERIES_COLORS).find(|c| pane.series.iter().all(|s| s.1 != *c)) {
            pane.series.push((key, slot));
        }
        self.preset = None;
    }

    /// Centres the view on a moment, zooming in if the whole log is shown.
    pub fn focus(&mut self, t: f64) {
        let span = (self.view.1 - self.view.0).min(40.0).min(self.duration);
        self.set_view(t - span / 2.0, t + span / 2.0);
    }

    fn set_view(&mut self, from: f64, to: f64) {
        let span = (to - from).clamp(MIN_SPAN_S, self.duration);
        let from = from.clamp(0.0, self.duration - span);
        self.view = (from, from + span);
    }

    fn series(&mut self, log: &Log, key: &SeriesKey) -> Arc<Series> {
        self.cache.entry(key.clone()).or_insert_with(|| Arc::new(Series::load(log, key))).clone()
    }
}

pub fn show(ui: &mut egui::Ui, doc: &mut Document) {
    // On a narrow window the charts need the room more than the list does.
    let most = (ui.available_width() * 0.4).clamp(130.0, 360.0);
    egui::Panel::left("fields").default_size(210.0).size_range(130.0..=most).show(ui, |ui| {
        ui.add_space(6.0);
        field_list(ui, doc);
    });
    egui::CentralPanel::default().show(ui, |ui| charts(ui, doc));
}

fn field_list(ui: &mut egui::Ui, doc: &mut Document) {
    let p = &mut doc.plots;
    ui.label(RichText::new("Ready-made").strong());
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        for name in PRESETS {
            if ui.selectable_label(p.preset == Some(name), name).clicked() {
                p.load_preset(&doc.log, name);
            }
        }
    });
    ui.separator();
    ui.label(RichText::new("All fields").strong());
    ui.add(egui::TextEdit::singleline(&mut p.search).hint_text("Search, e.g. volt").desired_width(f32::INFINITY));
    ui.label(RichText::new("Click a field to add it to the selected chart.").small().weak());
    let query = p.search.trim().to_lowercase();
    let mut clicked = None;
    let used: Vec<SeriesKey> =
        p.panes.get(p.target).map(|x| x.series.iter().map(|s| s.0.clone()).collect()).unwrap_or_default();
    ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
        for n in &p.nodes {
            let whole = n.title.to_lowercase().contains(&query);
            let hits: Vec<_> = n
                .fields
                .iter()
                .filter(|f| whole || format!("{}.{}", n.title, f.0).to_lowercase().contains(&query))
                .collect();
            if hits.is_empty() {
                continue;
            }
            egui::CollapsingHeader::new(&n.title)
                .id_salt((&n.title, query.is_empty()))
                .default_open(!query.is_empty())
                .show(ui, |ui| {
                    for (field, unit) in hits {
                        let key = SeriesKey { msg: n.msg.clone(), instance: n.instance, field: field.clone() };
                        let text = if unit.is_empty() { field.clone() } else { format!("{field}  ({unit})") };
                        if ui.selectable_label(used.contains(&key), text).clicked() {
                            clicked = Some(key);
                        }
                    }
                });
        }
    });
    if let Some(key) = clicked {
        p.toggle(key);
    }
}

fn charts(ui: &mut egui::Ui, doc: &mut Document) {
    let Document { log, analysis, plots: p, cursor, .. } = doc;
    let dark = ui.visuals().dark_mode;
    ui.horizontal_wrapped(|ui| {
        if ui.add_enabled(p.view != (0.0, p.duration), egui::Button::new("Whole log")).clicked() {
            p.view = (0.0, p.duration);
        }
        if ui.button("➕ New chart").clicked() {
            p.add_pane();
        }
        ui.checkbox(&mut p.show_modes, "Flight modes");
        ui.checkbox(&mut p.show_errors, "Errors");
        ui.checkbox(&mut p.auto_y, "Fit height")
            .on_hover_text("Fit the vertical scale to what is visible. Turn off to drag and zoom vertically too.");
        let mode = analysis.mode_at(*cursor).map_or(String::new(), |m| format!("  {}", m.name));
        ui.label(RichText::new(format!("Cursor {}{mode}", clock_ms(*cursor))).strong());
    });
    ui.label(RichText::new("Scroll or pinch to zoom, drag to move, Shift-drag to zoom to a selection, double-click to reset.").small().weak());
    if p.panes.is_empty() {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| ui.weak("This log has no data for that view. Pick another one, or a field from the list."));
        return;
    }
    let rows = p.panes.len() as f32;
    let height = ((ui.available_height() - 24.0) / rows).max(MIN_PANE_HEIGHT + 32.0) - 38.0;
    let mut hovered_time = None;
    let mut remove_pane = None;
    let mut remove_series = None;
    // The wheel zooms the charts, so a long stack is scrolled with the scroll bar.
    let source = egui::scroll_area::ScrollSource { mouse_wheel: false, ..Default::default() };
    ScrollArea::vertical().auto_shrink(false).scroll_source(source).show(ui, |ui| {
        for i in 0..p.panes.len() {
            let pane_id = p.panes[i].id;
            let items: Vec<(SeriesKey, usize, Arc<Series>)> =
                p.panes[i].series.clone().into_iter().map(|(k, c)| (k.clone(), c, p.series(log, &k))).collect();
            let title = p.panes[i].title.clone();
            let selected = p.target == i;
            ui.horizontal_wrapped(|ui| {
                let name = if title.is_empty() { format!("Chart {}", i + 1) } else { title };
                let hint = "Select this chart, then click fields in the list to add them";
                if ui.selectable_label(selected, RichText::new(name).strong()).on_hover_text(hint).clicked() {
                    p.target = i;
                }
                for (k, slot, data) in &items {
                    let (rect, _) = ui.allocate_exact_size(Vec2::new(12.0, 12.0), Sense::hover());
                    ui.painter().rect_filled(rect.shrink(1.0), 2.0, theme::series(*slot, dark));
                    let value = match data.at(*cursor) {
                        Some(v) if v.is_finite() => format!("{} {}", number(v), data.unit),
                        Some(_) => "no data".to_string(),
                        None => "–".to_string(), // before the first sample
                    };
                    ui.label(format!("{}  ", k.label()));
                    ui.label(RichText::new(value.trim()).monospace());
                    if ui.small_button("×").on_hover_text("Remove from chart").clicked() {
                        remove_series = Some((i, k.clone()));
                    }
                }
                if ui.small_button("Close").on_hover_text("Remove this chart").clicked() {
                    remove_pane = Some(i);
                }
            });
            let view = p.view;
            let width = ui.available_width().max(100.0) as f64;
            let buckets = width as usize;
            let mut lines: Vec<(Color32, String, Vec<[f64; 2]>)> = Vec::new();
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for (k, slot, data) in &items {
                for l in data.lines(view.0, view.1, buckets) {
                    for v in l.iter().filter(|v| v[0] >= view.0 && v[0] <= view.1) {
                        lo = lo.min(v[1]);
                        hi = hi.max(v[1]);
                    }
                    lines.push((theme::series(*slot, dark), k.label(), l));
                }
            }
            if lo > hi {
                (lo, hi) = (0.0, 1.0);
            }
            let pad = if hi - lo > 1e-9 { (hi - lo) * 0.08 } else { (hi.abs() * 0.1).max(0.5) };
            let mut y = (lo - pad, hi + pad);
            if p.auto_y {
                p.fixed_y.insert(pane_id, y);
            } else {
                y = *p.fixed_y.entry(pane_id).or_insert(y);
            }
            let modes: Vec<_> = if p.show_modes { analysis.modes.clone() } else { Vec::new() };
            let errors: Vec<f64> = if p.show_errors {
                analysis.events.iter().filter(|e| e.severity == Severity::Error).map(|e| e.time).collect()
            } else {
                Vec::new()
            };
            let now = *cursor;
            let selection = p.select_from;
            let units: Vec<&str> = items.iter().map(|s| s.2.unit.as_str()).collect();
            let unit = if units.iter().all(|u| *u == units[0]) { units.first().copied().unwrap_or("") } else { "" };
            let ink = ui.visuals().text_color();
            let response = Plot::new(("chart", pane_id))
                .height(height)
                .allow_zoom(false)
                .allow_drag(false)
                .allow_scroll(false)
                .allow_boxed_zoom(false)
                .allow_axis_zoom_drag(false)
                .allow_double_click_reset(false)
                .show_crosshair(false)
                .label_formatter(|_| None)
                .x_grid_spacer(move |_| marks(view, time_step((view.1 - view.0) * 95.0 / width)))
                .y_grid_spacer(move |_| marks(y, round_step((y.1 - y.0) * 34.0 / height as f64)))
                .y_axis_formatter(|m: GridMark, _: &_| {
                    let digits = (-m.step_size.log10()).ceil().clamp(0.0, 9.0) as usize;
                    format!("{:.digits$}", if m.value.abs() < m.step_size * 0.01 { 0.0 } else { m.value })
                })
                .grid_color(ink.gamma_multiply(0.22))
                .y_axis_min_width(52.0)
                .y_axis_label(unit.to_string())
                .x_axis_formatter(move |m: GridMark, _: &_| time_tick(m))
                .show(ui, |plot| {
                    plot.set_plot_bounds_x(view.0..=view.1);
                    plot.set_plot_bounds_y(y.0..=y.1);
                    for m in &modes {
                        let tint = theme::series(mode_slot(&modes, m.number), dark).gamma_multiply(if dark { 0.11 } else { 0.10 });
                        let name = if i == 0 { m.name.clone() } else { String::new() };
                        let span = Span::new(name, m.start..=m.end).fill(tint).border_width(0.0);
                        plot.span(span.label_align(Align2::LEFT_TOP));
                    }
                    for t in errors {
                        let style = LineStyle::Dashed { length: 5.0 };
                        plot.vline(VLine::new("", t).color(theme::critical().gamma_multiply(0.75)).width(1.0).style(style));
                    }
                    for (color, name, points) in lines {
                        plot.line(Line::new(name, points).color(color).width(1.6));
                    }
                    if let (Some(a), Some(b)) = (selection, plot.pointer_coordinate()) {
                        let (a, b) = (a.min(b.x), a.max(b.x));
                        plot.span(Span::new("", a..=b).fill(ink.gamma_multiply(0.15)).border_width(0.0));
                    }
                    plot.vline(VLine::new("", now).color(ink.gamma_multiply(0.7)).width(1.0));
                });
            let (r, transform) = (response.response, response.transform);
            let per_pixel = transform.dvalue_dpos();
            if let Some(pos) = r.hover_pos() {
                let at = transform.value_from_position(pos);
                hovered_time = Some(at.x.clamp(0.0, p.duration));
                let (pinch, wheel) = ui.input(|i| (i.zoom_delta() as f64, i.smooth_scroll_delta()));
                let factor = pinch * (wheel.y as f64 * 0.004).exp();
                if factor != 1.0 {
                    let (a, b) = (at.x - (at.x - view.0) / factor, at.x + (view.1 - at.x) / factor);
                    if b - a >= p.duration {
                        p.view = (0.0, p.duration);
                    } else {
                        p.set_view(a, b);
                    }
                    if !p.auto_y {
                        p.fixed_y.insert(pane_id, (at.y - (at.y - y.0) / factor, at.y + (y.1 - at.y) / factor));
                    }
                } else if wheel.x != 0.0 {
                    let d = -wheel.x as f64 * per_pixel[0];
                    p.set_view(view.0 + d, view.1 + d);
                }
                // Name the error under the pointer.
                if p.show_errors {
                    let near = |e: &&ardulog::analysis::Event| (e.time - at.x).abs() < per_pixel[0].abs() * 5.0;
                    let found: Vec<String> = analysis
                        .events
                        .iter()
                        .filter(|e| e.severity == Severity::Error)
                        .filter(near)
                        .map(|e| format!("{}  {}", clock(e.time), e.text))
                        .collect();
                    if !found.is_empty() {
                        r.clone().on_hover_text_at_pointer(found.join("\n"));
                    }
                }
            }
            let shift = ui.input(|i| i.modifiers.shift);
            if r.drag_started() && shift {
                p.select_from = r.interact_pointer_pos().map(|pos| transform.value_from_position(pos).x);
            }
            if r.drag_stopped() {
                if let (Some(a), Some(b)) = (p.select_from.take(), r.interact_pointer_pos()) {
                    let b = transform.value_from_position(b).x;
                    if (a - b).abs() > per_pixel[0].abs() * 6.0 {
                        p.set_view(a.min(b), a.max(b));
                    }
                }
            } else if r.dragged() && p.select_from.is_none() {
                let d = r.drag_delta();
                p.set_view(view.0 - d.x as f64 * per_pixel[0], view.1 - d.x as f64 * per_pixel[0]);
                if !p.auto_y {
                    let dy = d.y as f64 * per_pixel[1];
                    p.fixed_y.insert(pane_id, (y.0 - dy, y.1 - dy));
                }
            }
            if r.clicked() {
                p.target = i;
            }
            if r.double_clicked() {
                p.view = (0.0, p.duration);
                p.fixed_y.remove(&pane_id);
            }
        }
    });
    if let Some(t) = hovered_time {
        *cursor = t;
    }
    if let Some((i, key)) = remove_series {
        p.panes[i].series.retain(|s| s.0 != key);
        p.preset = None;
    }
    if let Some(i) = remove_pane {
        p.panes.remove(i);
        p.target = p.target.min(p.panes.len().saturating_sub(1));
        p.preset = None;
    }
}

/// A mode keeps one colour throughout a log: the order in which modes first appear.
pub fn mode_slot(modes: &[ardulog::analysis::ModeSpan], number: i64) -> usize {
    let mut seen: Vec<i64> = Vec::new();
    for m in modes {
        if !seen.contains(&m.number) {
            seen.push(m.number);
        }
    }
    seen.iter().position(|n| *n == number).unwrap_or(0)
}

fn marks(range: (f64, f64), step: f64) -> Vec<GridMark> {
    let (a, b) = ((range.0 / step).ceil() as i64, (range.1 / step).floor() as i64);
    (a..=b.min(a + 200)).map(|i| GridMark { value: i as f64 * step, step_size: step }).collect()
}

/// The next step that reads well on a clock.
fn time_step(v: f64) -> f64 {
    let steps = [0.1, 0.2, 0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0];
    steps.into_iter().find(|s| *s >= v).unwrap_or_else(|| (v / 3600.0).ceil() * 3600.0)
}

fn time_tick(m: GridMark) -> String {
    if m.value < 0.0 {
        String::new()
    } else if m.step_size < 1.0 {
        format!("{}.{}", clock(m.value + 1e-6), ((m.value + 1e-6).fract() * 10.0) as u32)
    } else {
        clock(m.value + 1e-6)
    }
}

/// Enough digits to be useful without noise.
pub fn number(v: f64) -> String {
    let digits = match v.abs() {
        a if a >= 1000.0 || a == 0.0 || (v.fract() == 0.0 && a < 1e15) => 0,
        a if a >= 100.0 => 1,
        a if a >= 1.0 => 2,
        a if a >= 0.001 => 4,
        _ => return format!("{v:.2e}"),
    };
    format!("{v:.digits$}")
}
