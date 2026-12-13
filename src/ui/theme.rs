use ardulog::decode::Severity;
use eframe::egui::{self, Color32, CornerRadius, FontId, Rect, Stroke, TextStyle, TextureHandle, pos2};

/// Eight hues in a fixed order chosen to stay distinguishable with colour-blind vision,
/// stepped separately for light and dark backgrounds.
const LIGHT: [u32; 8] = [0x257de0, 0xf47230, 0x00b894, 0xf2a600, 0xee7fac, 0x008a17, 0x6a4ce2, 0xec4647];
const DARK: [u32; 8] = [0x338ced, 0xe76624, 0x00a888, 0xd28e05, 0xe24d8b, 0x0aac23, 0x9887ef, 0xeb6263];
pub const SERIES_COLORS: usize = 8;

fn rgb(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub fn series(i: usize, dark: bool) -> Color32 {
    rgb(if dark { DARK } else { LIGHT }[i % SERIES_COLORS])
}

pub fn critical() -> Color32 {
    rgb(0xdc3c3d)
}

pub fn severity(s: Severity, ui: &egui::Ui) -> (&'static str, Color32) {
    match s {
        Severity::Info => ("•", ui.visuals().weak_text_color()),
        Severity::Good => ("✔", rgb(if ui.visuals().dark_mode { 0x0aac23 } else { 0x008a17 })),
        Severity::Warning => ("⚠", rgb(if ui.visuals().dark_mode { 0xfbb315 } else { 0xb87800 })),
        Severity::Error => ("✖", critical()),
    }
}

pub fn apply(ctx: &egui::Context) {
    for theme in [egui::Theme::Light, egui::Theme::Dark] {
        ctx.style_mut_of(theme, |s| {
            s.text_styles.insert(TextStyle::Body, FontId::proportional(14.0));
            s.text_styles.insert(TextStyle::Button, FontId::proportional(14.0));
            s.text_styles.insert(TextStyle::Small, FontId::proportional(11.5));
            s.text_styles.insert(TextStyle::Heading, FontId::proportional(20.0));
            s.spacing.item_spacing = egui::vec2(8.0, 6.0);
            s.spacing.button_padding = egui::vec2(9.0, 4.0);
            let v = &mut s.visuals;
            let accent = series(0, v.dark_mode);
            v.selection.bg_fill = accent.gamma_multiply(if v.dark_mode { 0.55 } else { 0.3 });
            v.hyperlink_color = accent;
            if v.dark_mode {
                v.panel_fill = rgb(0x0d1424);
                v.window_fill = rgb(0x141e33);
                v.window_stroke.color = rgb(0x2a3957);
                v.extreme_bg_color = rgb(0x080d19);
                v.faint_bg_color = rgb(0x141d30);
                v.override_text_color = Some(rgb(0xe3e9f4));
                let w = &mut v.widgets;
                w.noninteractive.bg_stroke.color = rgb(0x212d45);
                for (state, fill) in [(&mut w.inactive, 0x1b2740), (&mut w.hovered, 0x26365a), (&mut w.active, 0x30446f), (&mut w.open, 0x22304e)] {
                    state.weak_bg_fill = rgb(fill);
                    state.bg_fill = rgb(fill);
                }
                w.inactive.bg_stroke = Stroke::new(1.0, rgb(0x2f3f61));
            } else {
                v.panel_fill = rgb(0xfbfcfe);
                v.extreme_bg_color = rgb(0xf1f4f9);
                v.faint_bg_color = rgb(0xf2f5fa);
                v.override_text_color = Some(rgb(0x18212f));
                v.widgets.noninteractive.bg_stroke.color = rgb(0xdde4ee);
                v.widgets.inactive.bg_stroke = Stroke::new(1.0, rgb(0xcbd5e3));
            }
            let w = &mut v.widgets;
            for state in [&mut w.noninteractive, &mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
                state.corner_radius = CornerRadius::same(7);
            }
        });
    }
}

/// The sidebar sits a little darker than the content beside it.
pub fn sidebar_fill(ui: &egui::Ui) -> Color32 {
    if ui.visuals().dark_mode { rgb(0x090f1c) } else { rgb(0xf1f4f9) }
}

pub fn border(ui: &egui::Ui) -> Stroke {
    ui.visuals().widgets.noninteractive.bg_stroke
}

/// A raised box that groups related things.
pub fn card(ui: &egui::Ui) -> egui::Frame {
    egui::Frame::new().fill(ui.visuals().faint_bg_color).stroke(border(ui)).corner_radius(10).inner_margin(14)
}

/// The main action on a screen.
pub fn primary(text: &str) -> egui::Button<'_> {
    egui::Button::new(egui::RichText::new(text).color(Color32::WHITE)).fill(rgb(0x1f6fd0))
}

fn picture(ctx: &egui::Context, name: &'static str, bytes: &[u8]) -> TextureHandle {
    let id = egui::Id::new(name);
    if let Some(t) = ctx.data(|d| d.get_temp::<TextureHandle>(id)) {
        return t;
    }
    let image = image::load_from_memory(bytes).expect("built-in picture").into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let options = egui::TextureOptions { mipmap_mode: Some(egui::TextureFilter::Linear), ..egui::TextureOptions::LINEAR };
    let t = ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied(size, &image), options);
    ctx.data_mut(|d| d.insert_temp(id, t.clone()));
    t
}

pub fn icon(ctx: &egui::Context) -> TextureHandle {
    picture(ctx, "icon", include_bytes!("../../assets/icon-small.png"))
}

/// Fills `rect` with the hero art, cropped to fit around height `focus` (0 top, 1 bottom).
/// The art is dark in both themes, so text on it is always light.
pub fn hero(ui: &egui::Ui, rect: Rect, focus: f32, brightness: u8) {
    let art = picture(ui.ctx(), "hero", include_bytes!("../../assets/hero.jpg"));
    let size = art.size_vec2();
    let scale = (rect.width() / size.x).max(rect.height() / size.y);
    let seen = rect.size() / (size * scale);
    let left = (1.0 - seen.x) * 0.75;
    let top = (focus - seen.y / 2.0).clamp(0.0, 1.0 - seen.y);
    let uv = Rect::from_min_max(pos2(left, top), pos2(left + seen.x, top + seen.y));
    let shape = egui::epaint::RectShape::filled(rect, 12, Color32::from_gray(brightness)).with_texture(art.id(), uv);
    ui.painter().add(shape);
    ui.painter().rect_stroke(rect, 12, border(ui), egui::StrokeKind::Inside);
}

pub const ON_ART: Color32 = Color32::from_rgb(0xf2, 0xf6, 0xfd);
pub const ON_ART_WEAK: Color32 = Color32::from_rgb(0xb4, 0xc3, 0xda);
