use ardulog::decode::Severity;
use eframe::egui::{self, Color32, FontId, TextStyle};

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
                v.panel_fill = rgb(0x191919);
                v.extreme_bg_color = rgb(0x101010);
                v.faint_bg_color = rgb(0x222222);
                v.override_text_color = Some(rgb(0xe4e4e4));
            } else {
                v.panel_fill = Color32::WHITE;
                v.extreme_bg_color = rgb(0xf6f6f6);
                v.faint_bg_color = rgb(0xf4f5f7);
                v.override_text_color = Some(rgb(0x1f1f1f));
            }
        });
    }
}
