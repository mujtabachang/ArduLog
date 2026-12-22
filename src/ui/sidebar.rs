use super::{App, date_text, file_name, size_text, theme};
use ardulog::analysis::clock;
use ardulog::decode::Vehicle;
use ardulog::library::{self, Entry, Labels};
use eframe::egui::{self, RichText, ScrollArea, vec2};
use std::path::PathBuf;

#[derive(Clone, Copy, Default, PartialEq)]
enum Filter {
    #[default]
    All,
    Favorites,
    Incidents,
    Copter,
    Plane,
    Unreadable,
}

impl Filter {
    const ALL: [Self; 6] = [Self::All, Self::Favorites, Self::Incidents, Self::Copter, Self::Plane, Self::Unreadable];

    fn name(self) -> &'static str {
        match self {
            Self::All => "All flights",
            Self::Favorites => "Favorites",
            Self::Incidents => "With incidents",
            Self::Copter => "Copter",
            Self::Plane => "Plane",
            Self::Unreadable => "Unreadable",
        }
    }

    fn matches(self, entry: &Entry, labels: &Labels, query: &str) -> bool {
        let summary = entry.summary.as_ref().ok();
        let included = match self {
            Self::All => true,
            Self::Favorites => labels.favorite,
            Self::Incidents => summary.is_some_and(|s| s.incidents > 0),
            Self::Copter => summary.is_some_and(|s| s.vehicle == Vehicle::Copter),
            Self::Plane => summary.is_some_and(|s| s.vehicle == Vehicle::Plane),
            Self::Unreadable => summary.is_none(),
        };
        if !included || query.is_empty() {
            return included;
        }
        let mut text = format!("{} {} {}", entry.name(), labels.name, labels.tags.join(" "));
        if let Some(s) = summary {
            text += &format!(" {} {} {} {}", date_text(s.start_utc), s.vehicle.name(), s.board, s.firmware);
        }
        let text = text.to_lowercase();
        query.split_whitespace().all(|word| text.contains(word))
    }
}

struct Edit {
    path: PathBuf,
    name: String,
    tags: String,
    favorite: bool,
}

#[derive(Default)]
pub(super) struct LogList {
    query: String,
    filter: Filter,
    editing: Option<Edit>,
    /// The log the user is being asked about removing.
    pub(super) removing: Option<PathBuf>,
}

pub(super) const TRASH: &str = if cfg!(windows) { "Recycle Bin" } else { "Trash" };

enum Action {
    Open,
    Favorite,
    Edit,
    Compare,
    Remove,
}

const ROW_HEIGHT: f32 = 68.0;

fn row(ui: &mut egui::Ui, entry: &Entry, labels: &Labels, selected: bool, compare: bool) -> Option<Action> {
    let mut action = None;
    let filename = entry.name();
    let (title, detail, info) = match &entry.summary {
        Ok(s) => {
            let date = date_text(s.start_utc);
            let (title, extra) =
                if labels.name.is_empty() { (date, size_text(entry.size)) } else { (labels.name.clone(), date) };
            let detail = format!("{} · {} · {extra}", s.vehicle.name(), clock(s.duration));
            (title, detail, entry.path.display().to_string())
        }
        Err(e) => ("Unreadable file".into(), size_text(entry.size), e.clone()),
    };
    ui.horizontal_top(|ui| {
        let size = vec2((ui.available_width() - 42.0).max(80.0), ROW_HEIGHT);
        let (rect, response) = ui.allocate_exact_size(size, egui::Sense::click());
        response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, &title));
        let dark = ui.visuals().dark_mode;
        let painter = ui.painter();
        if selected || response.hovered() {
            let fill = if selected { ui.visuals().selection.bg_fill } else { ui.visuals().faint_bg_color };
            painter.rect_filled(rect, 8, fill);
        }
        if selected {
            painter.vline(
                rect.left() + 1.5,
                rect.top() + 8.0..=rect.bottom() - 8.0,
                egui::Stroke::new(3.0, theme::series(0, dark)),
            );
        }
        let inner = rect.shrink2(vec2(9.0, 6.0));
        let mut title_width = inner.width();
        if let Ok(s) = &entry.summary
            && s.incidents > 0
        {
            let color = theme::series(if s.errors > 0 { 7 } else { 3 }, dark);
            let badge = painter.text(
                inner.right_top(),
                egui::Align2::RIGHT_TOP,
                format!("⚠ {}", s.incidents),
                egui::FontId::proportional(12.0),
                color,
            );
            title_width = (title_width - badge.width() - 6.0).max(0.0);
        }
        let bottom = if labels.tags.is_empty() { filename } else { format!("#{}", labels.tags.join("  #")) };
        let lines = [
            (RichText::new(title).strong(), title_width),
            (RichText::new(detail).small(), inner.width()),
            (RichText::new(bottom).small().weak(), inner.width()),
        ];
        let mut at = inner.min;
        for (text, width) in lines {
            let line = egui::WidgetText::from(text).into_galley(
                ui,
                Some(egui::TextWrapMode::Truncate),
                width,
                egui::TextStyle::Body,
            );
            let height = line.size().y;
            painter.galley(at, line, ui.visuals().text_color());
            at.y += height + 2.0;
        }
        if response.on_hover_text(info).clicked() {
            action = Some(Action::Open);
        }
        ui.vertical(|ui| {
            let star = if labels.favorite {
                RichText::new("★").color(theme::series(3, dark))
            } else {
                RichText::new("☆").weak()
            };
            if ui.add(egui::Button::new(star).frame(false)).on_hover_text("Toggle favorite").clicked() {
                action = Some(Action::Favorite);
            }
            ui.menu_button("…", |ui| {
                if ui.button("Rename & tag…").clicked() {
                    action = Some(Action::Edit);
                    ui.close();
                }
                if ui
                    .add_enabled(compare && entry.summary.is_ok(), egui::Button::new("Compare with open flight"))
                    .clicked()
                {
                    action = Some(Action::Compare);
                    ui.close();
                }
                ui.separator();
                if ui.button(format!("Move to {TRASH}…")).clicked() {
                    action = Some(Action::Remove);
                    ui.close();
                }
            });
        });
    });
    action
}

impl App {
    pub(super) fn library_rows(&mut self, ui: &mut egui::Ui) {
        let list = match &self.library {
            Err(e) => {
                ui.colored_label(theme::critical(), e);
                return;
            }
            Ok(list) if list.is_empty() => {
                if !self.scanning {
                    ui.weak(
                        "Downloads appear here. Drop a .bin file to open it, then use File to add it to the library.",
                    );
                }
                return;
            }
            Ok(list) => list,
        };
        ui.add(
            egui::TextEdit::singleline(&mut self.list.query)
                .hint_text("Search flights or tags")
                .desired_width(f32::INFINITY),
        );
        ui.horizontal_wrapped(|ui| {
            egui::ComboBox::from_id_salt("library-filter").selected_text(self.list.filter.name()).show_ui(ui, |ui| {
                for f in Filter::ALL {
                    ui.selectable_value(&mut self.list.filter, f, f.name());
                }
            });
            if (self.list.filter != Filter::All || !self.list.query.is_empty()) && ui.small_button("Clear").clicked() {
                self.list.query.clear();
                self.list.filter = Filter::All;
            }
        });
        let empty = Labels::default();
        let query = self.list.query.trim().to_lowercase();
        let entries: Vec<_> = list
            .iter()
            .filter_map(|e| {
                let labels = self.settings.labels.get(&e.path).unwrap_or(&empty);
                self.list.filter.matches(e, labels, &query).then_some((e, labels))
            })
            .collect();
        if entries.is_empty() {
            ui.weak("No matching flights");
        }
        let mut selected = None;
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, ROW_HEIGHT, entries.len(), |ui, range| {
            for i in range {
                let (entry, labels) = entries[i];
                let active = self.doc.as_ref().is_some_and(|d| d.path == entry.path);
                let compare = self.doc.is_some() && !active && !self.comparing;
                let result =
                    ui.push_id(&entry.path, |ui| row(ui, entry, labels, active && !self.show_vehicle, compare));
                if let Some(action) = result.inner {
                    selected = Some((action, entry.path.clone(), labels.clone()));
                }
            }
        });
        let Some((action, path, mut labels)) = selected else { return };
        match action {
            Action::Open if self.doc.as_ref().is_some_and(|d| d.path == path) => self.show_vehicle = false,
            Action::Open => self.open(path),
            Action::Compare => self.compare(Some(path)),
            Action::Remove => self.list.removing = Some(path),
            Action::Favorite => {
                labels.favorite = !labels.favorite;
                self.settings.set_labels(path, labels);
                self.save_settings();
            }
            Action::Edit => {
                self.list.editing =
                    Some(Edit { path, name: labels.name, tags: labels.tags.join(", "), favorite: labels.favorite });
            }
        }
    }

    pub(super) fn confirm_removal(&mut self, ctx: &egui::Context) {
        let Some(path) = self.list.removing.clone() else { return };
        let (mut remove, mut cancel) = (false, false);
        let shown = theme::dialog(ctx, "remove-log").show(ctx, |ui| {
            ui.set_width(360.0f32.min(ui.ctx().content_rect().width() - 60.0));
            ui.heading(format!("Move this log to the {TRASH}?"));
            ui.add_space(4.0);
            if let Some(name) = self.settings.flight_name(&path) {
                ui.strong(name);
            }
            ui.add(egui::Label::new(file_name(&path)).truncate());
            ui.weak(format!(
                "You can still get it back from the {TRASH}. Its library name and tags are removed. \
                 Logs on the flight controller are not affected."
            ));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                cancel = ui.button("Cancel").clicked();
                remove = ui.add(theme::danger(&format!("Move to {TRASH}"))).clicked();
            });
        });
        if remove {
            self.remove_log(&path);
        }
        if remove || cancel || shown.should_close() {
            self.list.removing = None;
        }
    }

    fn remove_log(&mut self, path: &std::path::Path) {
        if let Err(e) = library::move_to_trash(path) {
            self.error = Some(format!("Could not move {} to the {TRASH}. {e}", file_name(path)));
            return;
        }
        // A later log can get the same file name; it must not inherit this one's name and tags.
        self.settings.set_labels(path.to_path_buf(), Labels::default());
        self.save_settings();
        if self.opening.as_deref() == Some(path) {
            self.opening = None;
        }
        if self.doc.as_ref().is_some_and(|d| d.path == path) {
            self.close_document();
        }
        if let Ok(list) = &mut self.library {
            list.retain(|e| e.path != path);
        }
        self.rescan();
    }

    pub(super) fn edit_labels(&mut self, ctx: &egui::Context) {
        let Some(edit) = &mut self.list.editing else { return };
        let (mut open, mut save, mut cancel) = (true, false, false);
        egui::Window::new("Organize flight").open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
            ui.strong(file_name(&edit.path));
            ui.label("Library name");
            ui.add(egui::TextEdit::singleline(&mut edit.name).hint_text("Use the flight date").desired_width(320.0));
            ui.weak("The original .bin file keeps its name.");
            ui.label("Tags, separated by commas");
            ui.add(egui::TextEdit::singleline(&mut edit.tags).hint_text("Test flight, windy").desired_width(320.0));
            ui.checkbox(&mut edit.favorite, "Favorite");
            ui.horizontal(|ui| {
                save = ui.add(theme::primary("Save")).clicked();
                cancel = ui.button("Cancel").clicked();
            });
        });
        if save {
            self.settings.set_labels(edit.path.clone(), Labels::new(&edit.name, &edit.tags, edit.favorite));
            self.save_settings();
        }
        if save || cancel || !open {
            self.list.editing = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ardulog::analysis::Summary;

    #[test]
    fn library_filters_combine_with_search_across_tags_and_flight_metadata() {
        let flight = Entry {
            path: "log_10.bin".into(),
            size: 100,
            modified: 0,
            summary: Ok(Summary { vehicle: Vehicle::Plane, incidents: 1, ..Default::default() }),
        };
        let labels = Labels::new("First flight", "Windy, practice", true);
        assert!(Filter::Favorites.matches(&flight, &labels, "windy plane"));
        assert!(Filter::Incidents.matches(&flight, &labels, "first log_10"));
        assert!(!Filter::Copter.matches(&flight, &labels, "first"));
        assert!(!Filter::Plane.matches(&flight, &labels, "first calm"));
    }
}
