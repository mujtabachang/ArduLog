//! The flight track on a map, from above or in 3D.

use super::plots::mode_slot;
use super::tiles::{MapStyle, TileStore};
use super::{Document, plots, theme};
use ardulog::analysis::{Analysis, TrackPoint, clock, clock_ms};
use ardulog::dataflash::Log;
use ardulog::decode::{Severity, Vehicle};
use ardulog::geo::{Camera, Tile, V3, View, add, round_step, visible_tiles};
use ardulog::plotdata::{Series, SeriesKey};
use eframe::egui::{self, Align2, Color32, FontId, Mesh, Painter, PointerButton, Pos2, Rect, RichText, Sense, Shape, Stroke, pos2, vec2};
use eframe::epaint::{PathStroke, Vertex};

const SPEEDS: [f64; 8] = [0.1, 0.25, 0.5, 1.0, 2.0, 5.0, 10.0, 30.0];
/// Map tiles are split this many times each way, so perspective looks right on them.
const TILE_GRID: usize = 8;

pub struct TrackView {
    three_d: bool,
    camera: Option<Camera>,
    height_scale: f64,
    playing: bool,
    stop_at: Option<f64>,
    speed: f64,
    pub(super) charts: bool,
    roll: Series,
    pitch: Series,
    yaw: Series,
}

impl TrackView {
    pub fn new(log: &Log) -> Self {
        let load = |field: &str| {
            let instance = log.instances("ATT").first().copied();
            Series::load(log, &SeriesKey { msg: "ATT".into(), instance, field: field.into() })
        };
        TrackView {
            three_d: false,
            camera: None,
            height_scale: 1.0,
            playing: false,
            stop_at: None,
            speed: 1.0,
            charts: true,
            roll: load("Roll"),
            pitch: load("Pitch"),
            yaw: load("Yaw"),
        }
    }

    pub fn replay(&mut self, time: f64, duration: f64) -> f64 {
        self.playing = true;
        self.speed = 1.0;
        self.stop_at = Some((time + 5.0).min(duration));
        (time - 5.0).max(0.0)
    }

    pub fn pause(&mut self) {
        self.playing = false;
        self.stop_at = None;
    }

    fn charts_button(&mut self, ui: &mut egui::Ui) {
        if ui.button(if self.charts { "Hide charts" } else { "Show charts" }).clicked() {
            self.charts = !self.charts;
        }
    }
}

/// A camera that shows the whole track.
fn fit(points: &[TrackPoint], home: Option<[f64; 2]>, three_d: bool, height_scale: f64, aspect: f64) -> Camera {
    let (mut lo, mut hi) = ([f64::MAX; 2], [f64::MIN; 2]);
    for p in points.iter().map(|p| [p.east, p.north]).chain(home) {
        for i in 0..2 {
            lo[i] = lo[i].min(p[i]);
            hi[i] = hi[i].max(p[i]);
        }
    }
    let top = if three_d { points.iter().map(|p| p.up).fold(0.0, f64::max) * height_scale } else { 0.0 };
    let size = ((hi[0] - lo[0]) / aspect.max(0.3)).max(hi[1] - lo[1]).max(top * 1.2).max(30.0);
    let target = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, top * 0.4];
    if three_d {
        Camera { target, distance: size * 1.9, yaw: 30.0, pitch: 32.0 }
    } else {
        Camera { target, distance: size * 1.45, yaw: 0.0, pitch: 90.0 }
    }
}

/// `map` is the chosen map style; returns true when the user changed it.
pub fn show(ui: &mut egui::Ui, doc: &mut Document, tiles: &mut TileStore, map: &mut MapStyle) -> bool {
    if doc.analysis.track.points.is_empty() {
        ui.horizontal_wrapped(|ui| {
            doc.track.charts_button(ui);
            ui.weak("No GPS positions with a 3D fix. You can still replay the recorded telemetry.");
        });
        playback(ui, doc);
        if doc.track.charts {
            plots::replay(ui, doc);
        }
        return false;
    }
    let before = *map;
    let Document { analysis: a, track: t, .. } = doc;
    let dark = ui.visuals().dark_mode;
    ui.horizontal_wrapped(|ui| {
        for (on, name) in [(false, "2D"), (true, "3D")] {
            if ui.selectable_label(t.three_d == on, RichText::new(name).strong()).clicked() && t.three_d != on {
                t.three_d = on;
                t.camera = None;
            }
        }
        egui::ComboBox::from_id_salt("map-style").width(118.0).selected_text(map.name()).show_ui(ui, |ui| {
            for style in MapStyle::ALL {
                ui.selectable_value(map, style, style.name());
            }
        });
        if ui.button("Fit track").clicked() {
            t.camera = None;
        }
        t.charts_button(ui);
        if t.three_d {
            ui.label("Height");
            egui::ComboBox::from_id_salt("height").width(56.0).selected_text(format!("{}×", t.height_scale)).show_ui(ui, |ui| {
                for s in [1.0, 2.0, 3.0, 5.0] {
                    ui.selectable_value(&mut t.height_scale, s, format!("{s}×"));
                }
            });
        }
    });
    ui.horizontal_wrapped(|ui| {
        for (i, (name, _)) in a.summary.modes.iter().enumerate() {
            let (rect, _) = ui.allocate_exact_size(vec2(14.0, 12.0), Sense::hover());
            ui.painter().rect_filled(rect.shrink2(vec2(0.0, 4.0)), 2.0, theme::series(i, dark));
            ui.label(name);
        }
        if a.summary.errors > 0 {
            ui.colored_label(theme::critical(), "✖ Error");
        }
        if a.track.gaps().next().is_some() {
            ui.colored_label(theme::series(3, dark), "○ GPS gap");
        }
    });
    playback(ui, doc);
    let size = ui.available_size();
    if doc.track.charts && size.x >= 720.0 {
        egui::Panel::right("replay-charts")
            .default_size(size.x * 0.45)
            .size_range(320.0..=size.x - 330.0)
            .show(ui, |ui| plots::replay(ui, doc));
        canvas(ui, doc, tiles, *map);
    } else if doc.track.charts {
        let height = (size.y * 0.46).max(160.0);
        egui::ScrollArea::vertical().id_salt("stacked-replay").auto_shrink(false).show(ui, |ui| {
            ui.allocate_ui(vec2(ui.available_width(), height), |ui| canvas(ui, doc, tiles, *map));
            ui.separator();
            ui.allocate_ui(vec2(ui.available_width(), (size.y - height - 16.0).max(240.0)), |ui| {
                plots::replay(ui, doc);
            });
        });
    } else {
        canvas(ui, doc, tiles, *map);
    }
    *map != before
}

fn step(points: &[TrackPoint], time: f64, forward: bool, duration: f64) -> f64 {
    if points.is_empty() {
        return (time + if forward { 1.0 / 30.0 } else { -1.0 / 30.0 }).clamp(0.0, duration);
    }
    if forward {
        let i = points.partition_point(|p| p.time <= time);
        points.get(i).map_or(duration, |p| p.time)
    } else {
        let i = points.partition_point(|p| p.time < time);
        i.checked_sub(1).map_or(0.0, |i| points[i].time)
    }
}

fn playback(ui: &mut egui::Ui, doc: &mut Document) {
    let Document { analysis: a, track: t, cursor, log, .. } = doc;
    let duration = log.duration;
    let width = ui.available_width();
    ui.horizontal_wrapped(|ui| {
        if ui.add(theme::primary(if t.playing { "Pause" } else { "Play" })).clicked() {
            if t.playing {
                t.pause();
            } else {
                if *cursor >= duration {
                    *cursor = 0.0;
                }
                t.playing = true;
            }
        }
        for (name, forward) in [("Prev", false), ("Next", true)] {
            let hint = if a.track.points.is_empty() { "Step 1/30 second" } else { "Step one recorded GPS fix" };
            if ui.button(name).on_hover_text(hint).clicked() {
                t.pause();
                *cursor = step(&a.track.points, *cursor, forward, duration);
            }
        }
        egui::ComboBox::from_id_salt("speed").width(66.0).selected_text(format!("{}×", t.speed)).show_ui(ui, |ui| {
            for s in SPEEDS {
                ui.selectable_value(&mut t.speed, s, format!("{s}×"));
            }
        });
        ui.monospace(format!("{} / {}", clock_ms(*cursor), clock(duration)));
        let remaining = ui.available_size_before_wrap().x;
        ui.spacing_mut().slider_width = if remaining >= 110.0 { remaining } else { width };
        if ui.add(egui::Slider::new(cursor, 0.0..=duration).show_value(false)).changed() {
            t.pause();
        }
    });
    if t.playing {
        *cursor += ui.input(|i| i.stable_dt.min(0.1)) as f64 * t.speed;
        let end = t.stop_at.unwrap_or(duration);
        if *cursor >= end {
            *cursor = end;
            t.pause();
        }
        ui.ctx().request_repaint();
    }
}

fn canvas(ui: &mut egui::Ui, doc: &mut Document, tiles: &mut TileStore, map: MapStyle) {
    let Document { analysis: a, track: t, cursor, .. } = doc;
    let points = &a.track.points;
    let dark = ui.visuals().dark_mode;
    let home = a.track.home_at(*cursor);
    let size = vec2(ui.available_width(), (ui.available_height() - 24.0).max(132.0));
    let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let (center, dims) = ((rect.center().x as f64, rect.center().y as f64), (rect.width() as f64, rect.height() as f64));
    let mut cam = t.camera.unwrap_or_else(|| fit(points, home, t.three_d, t.height_scale, dims.0 / dims.1));
    let previous = cam;
    let mut view = cam.view(center, dims);
    navigate(ui, &response, &mut cam, &mut view, t.three_d, center, dims);
    // Keep following the window size until the user moves the view.
    if cam != previous {
        t.camera = Some(cam);
    }

    let painter = ui.painter_at(rect);
    let scene = Scene { view, painter: &painter, three_d: t.three_d, scale: t.height_scale, ink: ui.visuals().text_color(), dark, map };
    let zenith = if dark { Color32::from_rgb(23, 46, 73) } else { Color32::from_rgb(204, 227, 249) };
    let mut background = Mesh::default();
    for pos in [rect.left_top(), rect.right_top(), rect.right_bottom(), rect.left_bottom()] {
        let sky = t.three_d && pos.y == rect.top();
        background.colored_vertex(pos, if sky { zenith } else { ui.visuals().extreme_bg_color });
    }
    background.add_triangle(0, 1, 2);
    background.add_triangle(0, 2, 3);
    painter.add(Shape::mesh(background));
    if map == MapStyle::Offline {
        tiles.update(ui.ctx(), map, &[]);
        scene.ground_grid(&cam, rect);
    } else {
        scene.ground_map(ui.ctx(), &cam, a, tiles, rect);
    }
    scene.track(a);
    scene.places(a, home);
    let mode = a.mode_at(*cursor).map_or("", |m| m.name.as_str());
    let detail = if let Some(here) = a.track.position_at(*cursor) {
        let at = |s: &Series| s.at(*cursor).filter(|v| v.is_finite()).unwrap_or(0.0);
        scene.vehicle(&here, at(&t.roll), at(&t.pitch), at(&t.yaw), a.summary.vehicle);
        let from = if home.is_some() { "home" } else { "first fix" };
        let [east, north] = home.unwrap_or_default();
        let away = (here.east - east).hypot(here.north - north);
        format!("{:.1} m high, {away:.0} m from {from}", (here.up * 10.0).round() / 10.0 + 0.0)
    } else {
        "No GPS fix at this time".to_string()
    };
    scene.badge(rect.left_top() + vec2(8.0, 8.0), Align2::LEFT_TOP, &format!("{}  {mode}\n{detail}", clock_ms(*cursor)), 13.0);
    scene.compass(rect, cam.yaw);
    scene.scale_bar(rect, &cam);
    painter.rect_stroke(rect, 0, theme::border(ui), egui::StrokeKind::Inside);
    if map != MapStyle::Offline {
        scene.badge(rect.right_bottom() - vec2(6.0, 6.0), Align2::RIGHT_BOTTOM, map.credit(), 10.5);
        if let Some(p) = &tiles.problem {
            scene.badge(rect.center_bottom() - vec2(0.0, 34.0), Align2::CENTER_BOTTOM, p, 12.0);
        }
    }

    if let Some(pos) = response.hover_pos().filter(|_| !response.dragged() && !t.playing && (!t.charts || response.clicked())) {
        let distance = |p: &TrackPoint| scene.point(scene.lift(p)).map_or(f32::MAX, |q| q.distance(pos));
        if let Some((d, p)) = points.iter().map(|p| (distance(p), p)).min_by(|a, b| a.0.total_cmp(&b.0))
            && d < 12.0 && *cursor != p.time
        {
            *cursor = p.time;
            ui.ctx().request_repaint();
        }
    }
    let note = match (map, t.three_d) {
        (MapStyle::Offline, _) => "Nothing is downloaded. Choosing a map fetches pictures from OpenStreetMap or Esri, which shows them the area of the flight, not the log.".to_string(),
        (_, true) => "Drag to turn, Shift-drag or right-drag to move, scroll to zoom. The ground is drawn flat at home height.".to_string(),
        (_, false) => "Drag to move, scroll or pinch to zoom. Map pictures are kept on this computer for reuse.".to_string(),
    };
    ui.add(egui::Label::new(RichText::new(&note).small().weak()).truncate()).on_hover_text(note);
}

fn navigate(ui: &egui::Ui, r: &egui::Response, cam: &mut Camera, view: &mut View, three_d: bool, center: (f64, f64), dims: (f64, f64)) {
    let d = r.drag_delta();
    let moving = !three_d || r.dragged_by(PointerButton::Secondary) || ui.input(|i| i.modifiers.shift);
    if r.dragged() && moving {
        let metres = cam.distance / view.focal;
        let (s, c) = cam.yaw.to_radians().sin_cos();
        let (x, y) = (-d.x as f64 * metres, d.y as f64 * metres / cam.pitch.to_radians().sin().max(0.35));
        cam.target[0] += x * c + y * s;
        cam.target[1] += -x * s + y * c;
    } else if r.dragged() {
        cam.yaw = (cam.yaw + d.x as f64 * 0.35).rem_euclid(360.0);
        cam.pitch = (cam.pitch + d.y as f64 * 0.3).clamp(4.0, 89.0);
    }
    if let Some(pos) = r.hover_pos() {
        let (pinch, wheel) = ui.input(|i| (i.zoom_delta() as f64, i.smooth_scroll_delta().y as f64));
        let factor = pinch * (wheel * 0.004).exp();
        if factor != 1.0 {
            let under = view.ground(pos.x as f64, pos.y as f64);
            cam.distance = (cam.distance / factor).clamp(8.0, if three_d { 2e6 } else { 2e5 });
            if !three_d {
                // Keep the place under the pointer where it is.
                let after = cam.view(center, dims).ground(pos.x as f64, pos.y as f64);
                if let (Some(a), Some(b)) = (under, after) {
                    cam.target[0] += a.0 - b.0;
                    cam.target[1] += a.1 - b.1;
                }
            }
        }
    }
    *view = cam.view(center, dims);
}

fn tile_mesh(grid: &[Option<Pos2>], texture: egui::TextureId, [left, top, size]: [f32; 3]) -> Option<Mesh> {
    let g = TILE_GRID;
    let mut mesh = Mesh::with_texture(texture);
    let mut numbers = vec![0u32; grid.len()];
    for (k, p) in grid.iter().enumerate() {
        if let Some(pos) = p {
            numbers[k] = mesh.vertices.len() as u32;
            let uv = pos2(left + (k % (g + 1)) as f32 / g as f32 * size, top + (k / (g + 1)) as f32 / g as f32 * size);
            mesh.vertices.push(Vertex { pos: *pos, uv, color: Color32::WHITE });
        }
    }
    for j in 0..g {
        for i in 0..g {
            let k = j * (g + 1) + i;
            let quad = [k, k + 1, k + g + 2, k + g + 1];
            if quad.iter().all(|q| grid[*q].is_some()) {
                let [a, b, c, d] = quad.map(|q| numbers[q]);
                mesh.add_triangle(a, b, c);
                mesh.add_triangle(a, c, d);
            }
        }
    }
    // A clipped tile can have a row of vertices but no triangles. wgpu rejects an empty index buffer.
    (!mesh.indices.is_empty()).then_some(mesh)
}

struct Scene<'a> {
    view: View,
    painter: &'a Painter,
    three_d: bool,
    scale: f64,
    ink: Color32,
    dark: bool,
    map: MapStyle,
}

impl Scene<'_> {
    fn point(&self, p: V3) -> Option<Pos2> {
        // Far outside the window is as good as behind the camera, and safer to draw.
        self.view.project(p).map(|(x, y, _)| pos2(x as f32, y as f32)).filter(|p| p.x.abs() < 1e5 && p.y.abs() < 1e5)
    }

    fn lift(&self, p: &TrackPoint) -> V3 {
        [p.east, p.north, if self.three_d { p.up.max(0.0) * self.scale } else { 0.0 }]
    }

    fn ground_map(&self, ctx: &egui::Context, cam: &Camera, a: &Analysis, store: &mut TileStore, rect: Rect) {
        let frame = &a.track.frame;
        let mut tiles = visible_tiles(frame, cam, &self.view, 256.0, 19);
        let middle = rect.center();
        let corner = |t: &Tile, u: f64, v: f64| self.point(t.local_point(frame, u, v));
        let offset = |t: &Tile| corner(t, 0.5, 0.5).map_or(f32::MAX, |p| p.distance(middle));
        tiles.sort_by(|a, b| offset(a).total_cmp(&offset(b)));
        store.update(ctx, self.map, &tiles);
        for t in &tiles {
            let pictures = store.pictures(self.map, *t);
            if pictures.is_empty() {
                continue;
            }
            let g = TILE_GRID;
            let grid: Vec<Option<Pos2>> = (0..=g)
                .flat_map(|j| (0..=g).map(move |i| (i, j)))
                .map(|(i, j)| corner(t, i as f64 / g as f64, j as f64 / g as f64))
                .collect();
            for (texture, part) in pictures {
                if let Some(mesh) = tile_mesh(&grid, texture, part) {
                    self.painter.add(Shape::mesh(mesh));
                }
            }
        }
    }

    fn ground_grid(&self, cam: &Camera, rect: Rect) {
        let step = round_step(cam.distance / 9.0);
        let reach = if self.three_d { 24 } else { (rect.aspect_ratio().max(1.0) * 6.0) as i32 + 4 };
        let (ce, cn) = ((cam.target[0] / step).round(), (cam.target[1] / step).round());
        let edge = reach as f64 * step;
        for i in -reach..=reach {
            let (e, n) = ((ce + i as f64) * step, (cn + i as f64) * step);
            let color = |axis: f64| self.ink.gamma_multiply(if axis.abs() < step * 0.1 { 0.35 } else { 0.13 });
            for (line, color) in [
                ([[e, cn * step - edge, 0.0], [e, cn * step + edge, 0.0]], color(e)),
                ([[ce * step - edge, n, 0.0], [ce * step + edge, n, 0.0]], color(n)),
            ] {
                // Short pieces, so a line that passes behind the camera is cut there.
                let pieces = 40;
                let along = |k: usize| add(line[0], add(line[1], line[0], -1.0), k as f64 / pieces as f64);
                for k in 0..pieces {
                    if let (Some(a), Some(b)) = (self.point(along(k)), self.point(along(k + 1))) {
                        self.painter.line_segment([a, b], Stroke::new(1.0, color));
                    }
                }
            }
        }
    }

    fn line(&self, points: impl Iterator<Item = V3>, stroke: Stroke) {
        let mut run = Vec::new();
        for p in points.map(|p| self.point(p)).chain([None]) {
            match p {
                Some(p) => run.push(p),
                None if run.len() > 1 => {
                    self.painter.add(Shape::line(std::mem::take(&mut run), PathStroke::from(stroke)));
                }
                None => run.clear(),
            }
        }
    }

    fn track(&self, a: &Analysis) {
        for run in a.track.points.chunk_by(|_, p| !p.gap_before) {
            self.track_run(a, run);
        }
        for (from, to) in a.track.gaps() {
            for point in [from, to] {
                if let Some(p) = self.point(self.lift(point)) {
                    self.painter.circle(p, 5.0, Color32::from_black_alpha(150), Stroke::new(2.0, theme::series(3, self.dark)));
                }
            }
        }
        for item in a.incidents.iter().filter(|i| i.severity == Severity::Error) {
            let Some(here) = a.track.position_at(item.time) else { continue };
            if let Some(p) = self.point(self.lift(&here)) {
                self.painter.circle_filled(p, 7.0, Color32::from_black_alpha(180));
                for d in [vec2(3.5, 3.5), vec2(3.5, -3.5)] {
                    self.painter.line_segment([p - d, p + d], Stroke::new(2.5, theme::series(7, true)));
                }
            }
        }
    }

    fn track_run(&self, a: &Analysis, points: &[TrackPoint]) {
        // One piece per flight mode, each reaching to where the next begins.
        let mut pieces = Vec::new();
        let mut start = 0;
        while start < points.len() {
            let mode = a.mode_at(points[start].time).map(|m| m.number);
            let same = |p: &&TrackPoint| a.mode_at(p.time).map(|m| m.number) == mode;
            let end = start + points[start..].iter().take_while(same).count().max(1);
            pieces.push((mode.unwrap_or(0), &points[start..(end + 1).min(points.len())]));
            start = end;
        }
        let color = |mode| theme::series(mode_slot(&a.modes, mode), self.dark || self.map.photo());
        if self.three_d {
            let shade = if self.map.photo() { Color32::from_black_alpha(130) } else { self.ink.gamma_multiply(0.35) };
            self.line(points.iter().map(|p| [p.east, p.north, 0.0]), Stroke::new(1.5, shade));
            for (mode, piece) in &pieces {
                let fill = color(*mode).gamma_multiply(0.23);
                let floor = color(*mode).gamma_multiply(0.025);
                let mut mesh = Mesh::default();
                for pair in piece.windows(2) {
                    let (p, q) = (self.lift(&pair[0]), self.lift(&pair[1]));
                    let corners = [p, q, [q[0], q[1], 0.0], [p[0], p[1], 0.0]].map(|c| self.point(c));
                    if let [Some(a), Some(b), Some(c), Some(d)] = corners {
                        let i = mesh.vertices.len() as u32;
                        mesh.colored_vertex(a, fill);
                        mesh.colored_vertex(b, fill);
                        mesh.colored_vertex(c, floor);
                        mesh.colored_vertex(d, floor);
                        mesh.add_triangle(i, i + 1, i + 2);
                        mesh.add_triangle(i, i + 2, i + 3);
                    }
                }
                self.painter.add(Shape::mesh(mesh));
            }
        }
        if self.map != MapStyle::Offline {
            let edge = if self.map.photo() { Color32::from_black_alpha(170) } else { Color32::from_white_alpha(220) };
            self.line(points.iter().map(|p| self.lift(p)), Stroke::new(5.5, edge));
        }
        for (mode, piece) in &pieces {
            if self.map == MapStyle::Offline {
                self.line(piece.iter().map(|p| self.lift(p)), Stroke::new(7.0, color(*mode).gamma_multiply(0.13)));
            }
            self.line(piece.iter().map(|p| self.lift(p)), Stroke::new(2.8, color(*mode)));
        }
    }

    fn places(&self, a: &Analysis, home: Option<[f64; 2]>) {
        let (first, last) = (a.track.points[0], a.track.points[a.track.points.len() - 1]);
        let mut used: Vec<Pos2> = Vec::new();
        let home = home.map(|h| [h[0], h[1], 0.0]);
        for (place, name) in [(home, "Home"), (Some(self.lift(&last)), "End"), (Some(self.lift(&first)), "Start")] {
            let Some(p) = place.and_then(|p| self.point(p)) else { continue };
            self.painter.circle(p, 5.0, Color32::WHITE, Stroke::new(2.0, Color32::BLACK));
            // Step down when places coincide, as they do after a short hop.
            let mut at = p + vec2(10.0, 0.0);
            while used.iter().any(|u| (u.x - at.x).abs() < 60.0 && (u.y - at.y).abs() < 20.0) {
                at.y += 21.0;
            }
            used.push(at);
            self.badge(at, Align2::LEFT_CENTER, name, 12.5);
        }
    }

    /// The aircraft, at a fixed size on screen and tilted as recorded.
    fn vehicle(&self, p: &TrackPoint, roll: f64, pitch: f64, yaw: f64, kind: Vehicle) {
        let at = self.lift(p);
        let Some((_, _, depth)) = self.view.project(at) else { return };
        let size = 20.0 * depth / self.view.focal;
        let (roll, pitch) = if self.three_d { (roll, pitch) } else { (0.0, 0.0) };
        let ((rs, rc), (ps, pc), (ys, yc)) = (roll.to_radians().sin_cos(), pitch.to_radians().sin_cos(), yaw.to_radians().sin_cos());
        // Body axes from the usual yaw-pitch-roll rotation, as (east, north, up).
        let nose = [pc * ys, pc * yc, ps];
        let right = [rs * ps * ys + rc * yc, rs * ps * yc - rc * ys, -rs * pc];
        let body = |f: f64, r: f64| add(add(at, nose, f * size), right, r * size);
        let draw = |points: &[V3], width: f32, color: Color32| {
            self.line(points.iter().copied(), Stroke::new(width + 3.0, Color32::from_black_alpha(200)));
            self.line(points.iter().copied(), Stroke::new(width, color));
        };
        if let Some(center) = self.point(at) {
            self.painter.circle_filled(center, 28.0, Color32::from_black_alpha(50));
            self.painter.circle_stroke(center, 28.0, Stroke::new(1.0, Color32::from_white_alpha(100)));
        }
        if self.three_d {
            let ground = [at[0], at[1], 0.0];
            self.line([at, ground].into_iter(), Stroke::new(1.5, self.ink));
            if let Some(p) = self.point(ground) {
                self.painter.circle_filled(p, 3.0, self.ink);
            }
        }
        let front = Color32::from_rgb(255, 90, 70);
        if kind == Vehicle::Plane {
            draw(&[body(-0.9, -0.4), body(-0.9, 0.4)], 2.5, Color32::WHITE);
            draw(&[body(0.1, -1.1), body(0.1, 1.1)], 3.0, Color32::WHITE);
            draw(&[body(-1.0, 0.0), body(0.9, 0.0)], 3.0, front);
        } else {
            for (f, r) in [(-0.7, -0.7), (-0.7, 0.7), (0.7, -0.7), (0.7, 0.7)] {
                let color = if f > 0.0 { front } else { Color32::WHITE };
                draw(&[at, body(f, r)], 2.5, color);
                let ring: Vec<V3> = (0..=14)
                    .map(|k| (k as f64 / 14.0 * std::f64::consts::TAU).sin_cos())
                    .map(|(s, c)| body(f + c * 0.42, r + s * 0.42))
                    .collect();
                draw(&ring, 1.6, color);
            }
        }
    }

    fn badge(&self, at: Pos2, align: Align2, text: &str, size: f32) {
        let text = self.painter.layout_no_wrap(text.to_string(), FontId::proportional(size), self.ink);
        let rect = align.anchor_size(at, text.size() + vec2(10.0, 4.0));
        let back = if self.dark { Color32::from_black_alpha(185) } else { Color32::from_white_alpha(215) };
        self.painter.rect_filled(rect, 4.0, back);
        self.painter.galley(rect.min + vec2(5.0, 2.0), text, self.ink);
    }

    fn compass(&self, rect: Rect, yaw: f64) {
        let c = rect.right_top() + vec2(-30.0, 30.0);
        let back = if self.dark { Color32::from_black_alpha(185) } else { Color32::from_white_alpha(215) };
        self.painter.circle_filled(c, 20.0, back);
        let (s, k) = (-yaw.to_radians()).sin_cos();
        let north = vec2(s as f32, -k as f32);
        let side = vec2(-north.y, north.x) * 4.0;
        self.painter.add(Shape::convex_polygon(vec![c + north * 9.0, c + side - north * 7.0, c - side - north * 7.0], theme::critical(), Stroke::NONE));
        self.painter.text(c + north * 14.5, Align2::CENTER_CENTER, "N", FontId::proportional(10.5), self.ink);
    }

    /// Exact from above; in 3D it applies at the centre of the view.
    fn scale_bar(&self, rect: Rect, cam: &Camera) {
        let per_metre = self.view.focal / cam.distance;
        let mut length = round_step(110.0 / per_metre);
        if length * per_metre > 180.0 {
            length /= 2.0;
        }
        let px = (length * per_metre) as f32;
        let label = if length >= 1000.0 { format!("{} km", length / 1000.0) } else { format!("{length} m") };
        let y = rect.bottom() - 12.0;
        let (a, b) = (pos2(rect.left() + 14.0, y), pos2(rect.left() + 14.0 + px, y));
        for (w, c) in [(5.0, Color32::from_white_alpha(230)), (2.0, Color32::BLACK)] {
            self.painter.line_segment([a, b], Stroke::new(w, c));
        }
        self.badge(a - vec2(2.0, 6.0), Align2::LEFT_BOTTOM, &label, 12.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipped_map_tiles_need_a_complete_cell_to_draw() {
        let side = TILE_GRID + 1;
        let mut grid = vec![None; side * side];
        let mesh = |grid: &[Option<Pos2>]| tile_mesh(grid, egui::TextureId::default(), [0.0, 0.0, 1.0]);
        for (i, p) in grid[..side].iter_mut().enumerate() {
            *p = Some(pos2(i as f32, 0.0));
        }
        assert!(mesh(&grid).is_none());

        grid[side] = Some(pos2(0.0, 1.0));
        grid[side + 1] = Some(pos2(1.0, 1.0));
        let visible = mesh(&grid).unwrap();
        assert!(visible.is_valid());
        assert_eq!(visible.triangles().count(), 2);
    }

    #[test]
    fn replaying_an_incident_respects_the_closed_chart_panel() {
        let mut track = TrackView::new(&Log::default());
        track.charts = false;
        track.replay(10.0, 60.0);
        assert!(track.playing);
        assert!(!track.charts);
    }

    #[test]
    fn stepping_uses_distinct_recorded_fixes_across_gaps_and_stops_at_the_ends() {
        let points = [0.2, 0.4, 0.4, 4.8].map(|time| TrackPoint {
            time, east: 0.0, north: 0.0, up: 0.0, gap_before: time == 4.8,
        });
        assert_eq!(step(&points, 0.4, true, 5.0), 4.8);
        assert_eq!(step(&points, 4.8, false, 5.0), 0.4);
        assert_eq!(step(&points, 0.4, false, 5.0), 0.2);
        assert_eq!(step(&points, 0.0, false, 5.0), 0.0);
        assert_eq!(step(&points, 5.0, true, 5.0), 5.0);
        assert_eq!(step(&[], 0.99, true, 1.0), 1.0);
    }
}
