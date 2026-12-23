use std::collections::HashSet;
use std::sync::mpsc::Receiver;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use drift_core::{
    AppStatus, FiledFile, HistoryEntry, InboxItem, RulesState, ThemeMode, TrashedFile,
    WatchedFolder,
};
use drift_service::Change;
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Key, Layout, RichText, Stroke, Vec2,
};

use crate::backend::Backend;
use crate::tray::{NativeEvent, NativeRuntime};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum View {
    #[default]
    Inbox,
    Folders,
    Rules,
    History,
    Settings,
}

#[derive(Clone, Copy)]
enum NoticeTone {
    Info,
    Success,
    Error,
}

struct Notice {
    tone: NoticeTone,
    text: String,
    learn_from: Option<FiledFile>,
}

struct UndoEntry {
    operation_id: i64,
    name: String,
    kind: &'static str,
}

pub struct DriftApp {
    backend: Backend,
    changes: Receiver<Change>,
    native: NativeRuntime,
    inbox: Vec<InboxItem>,
    folders: Vec<WatchedFolder>,
    rules: RulesState,
    history: Vec<HistoryEntry>,
    status: AppStatus,
    palette: Palette,
    accent_cache: Option<(Instant, Option<(u8, u8, u8)>)>,
    seen_inbox_ids: HashSet<i64>,
    last_notify_at: Option<Instant>,
    pending_notify: Option<(usize, String)>,
    loaded: bool,
    view: View,
    selected: usize,
    notice: Option<Notice>,
    undo: Vec<UndoEntry>,
    was_visible: bool,
    pending_refocus: bool,
    quit_requested: bool,
}

impl DriftApp {
    pub fn new(
        backend: Backend,
        changes: Receiver<Change>,
        mut native: NativeRuntime,
        ctx: egui::Context,
        show_at_start: bool,
    ) -> Self {
        native.start_event_pump(ctx.clone());
        let initial_status = backend.status();
        native.set_paused(initial_status.paused);
        native.set_status(&initial_status);
        let mut app = Self {
            status: initial_status,
            palette: LIGHT_PALETTE,
            accent_cache: None,
            seen_inbox_ids: HashSet::new(),
            last_notify_at: None,
            pending_notify: None,
            backend,
            changes,
            native,
            inbox: Vec::new(),
            folders: Vec::new(),
            rules: RulesState {
                path: String::new(),
                rules: Vec::new(),
                error: None,
            },
            history: Vec::new(),
            loaded: false,
            view: View::Inbox,
            selected: 0,
            notice: None,
            undo: Vec::new(),
            was_visible: show_at_start,
            pending_refocus: false,
            quit_requested: false,
        };
        app.refresh_all();
        if show_at_start {
            // Request focus only now that startup refresh has finished.
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        app
    }

    fn refresh_all(&mut self) {
        match self.backend.inbox() {
            Ok(items) => self.inbox = items,
            Err(error) => self.set_error(error),
        }
        if let Ok(folders) = self.backend.folders() {
            self.folders = folders;
        }
        if let Ok(rules) = self.backend.rules() {
            self.rules = rules;
        }
        if let Ok(history) = self.backend.history() {
            self.history = history;
        }
        self.status = self.backend.status();
        self.native.set_status(&self.status);
        self.loaded = true;
        self.clamp_selection();
        // Seed silently: files already in the inbox are not "new".
        self.seen_inbox_ids = self.inbox.iter().map(|item| item.id).collect();
    }

    fn refresh_changed(&mut self, change: Change) {
        self.backend.accept_change(change.clone());
        if let Some(inbox) = change.inbox {
            let fresh: Vec<&InboxItem> = inbox
                .iter()
                .filter(|item| !self.seen_inbox_ids.contains(&item.id))
                .collect();
            if !fresh.is_empty() {
                let (count, first) = match &self.pending_notify {
                    Some((count, first)) => (*count + fresh.len(), first.clone()),
                    None => (fresh.len(), fresh[0].name.clone()),
                };
                self.pending_notify = Some((count, first));
            }
            self.seen_inbox_ids = inbox.iter().map(|item| item.id).collect();
            self.inbox = inbox;
            self.clamp_selection();
        }
        if let Some(folders) = change.folders {
            self.folders = folders;
        }
        if let Some(rules) = change.rules {
            self.rules = rules;
        }
        if let Some(history) = change.history {
            self.history = history;
        }
        self.status = self.backend.status();
        self.native.set_status(&self.status);
        self.loaded = true;
    }

    /// Sends a coalesced toast for genuinely new inbox files, but only while
    /// the window is not focused and at most once every 30 seconds.
    fn maybe_notify(&mut self, ctx: &egui::Context) {
        if !self.backend.notifications() {
            self.pending_notify = None;
            return;
        }
        let Some((count, first_name)) = self.pending_notify.clone() else {
            return;
        };
        if ctx.input(|input| input.viewport().focused) == Some(true) {
            return;
        }
        if self
            .last_notify_at
            .is_some_and(|at| at.elapsed() < Duration::from_secs(30))
        {
            return;
        }
        let (summary, body) = if count == 1 {
            (
                "New file arrived".to_owned(),
                format!("New file: {first_name} — open Drift to review it."),
            )
        } else {
            (
                "New files arrived".to_owned(),
                format!("{count} new files — open Drift to review them."),
            )
        };
        crate::notify::notify_new_files(summary, body, self.native.sender.clone());
        self.last_notify_at = Some(Instant::now());
        self.pending_notify = None;
    }

    fn resolved_palette(&mut self, ctx: &egui::Context) -> Palette {
        let mut palette = match self.backend.theme() {
            Some(ThemeMode::Dark) => DARK_PALETTE,
            Some(ThemeMode::Light) => LIGHT_PALETTE,
            None => {
                if ctx.system_theme() == Some(egui::Theme::Dark) {
                    DARK_PALETTE
                } else {
                    LIGHT_PALETTE
                }
            }
        };
        if self.backend.system_accent() {
            let fresh = self
                .accent_cache
                .is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(1));
            if !fresh {
                let accent = crate::accent::system_accent();
                self.accent_cache = Some((Instant::now(), accent));
            }
            if let Some((_, Some((r, g, b)))) = self.accent_cache {
                // Use the system accent exactly as reported; no luminance
                // adjustment that would shift or invert its hue.
                let accent = Color32::from_rgb(r, g, b);
                palette.accent = accent;
                // Tint the surfaces themselves so the accent reads as the
                // window's color cast, not as a foreign control color.
                let base_surface = palette.surface;
                let (bg_tint, surface_tint, faint_tint, selected_tint) = if palette.dark {
                    (0.18, 0.22, 0.30, 0.34)
                } else {
                    (0.10, 0.08, 0.18, 0.28)
                };
                palette.bg = mix_color(palette.bg, accent, bg_tint);
                palette.surface = mix_color(base_surface, accent, surface_tint);
                palette.faint = mix_color(base_surface, accent, faint_tint);
                palette.selected = mix_color(base_surface, accent, selected_tint);
            }
        }
        palette
    }

    fn clamp_selection(&mut self) {
        self.selected = self.selected.min(self.inbox.len().saturating_sub(1));
    }

    fn set_error(&mut self, message: String) {
        self.notice = Some(Notice {
            tone: NoticeTone::Error,
            text: message,
            learn_from: None,
        });
    }

    fn info(&mut self, message: impl Into<String>) {
        self.notice = Some(Notice {
            tone: NoticeTone::Info,
            text: message.into(),
            learn_from: None,
        });
    }

    fn success(&mut self, message: impl Into<String>, learn_from: Option<FiledFile>) {
        self.notice = Some(Notice {
            tone: NoticeTone::Success,
            text: message.into(),
            learn_from,
        });
    }

    fn show(&mut self, ctx: &egui::Context) {
        self.refresh_all();
        self.pending_notify = None;
        self.view = View::Inbox;
        self.notice = None;
        self.selected = 0;
        self.was_visible = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
    }

    fn hide(&mut self, ctx: &egui::Context) {
        self.was_visible = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
    }

    fn close(&mut self, ctx: &egui::Context) {
        self.hide(ctx);
    }

    fn set_view(&mut self, view: View) {
        self.view = view;
        self.notice = None;
    }

    fn selected_item(&self) -> Option<InboxItem> {
        self.inbox.get(self.selected).cloned()
    }

    fn approve_selected(&mut self) {
        let Some(item) = self.selected_item() else {
            return;
        };
        let Some(suggestion) = item.suggestion.as_ref() else {
            self.info(format!(
                "No rule matches “{}”. Choose a folder or add a rule.",
                item.name
            ));
            return;
        };
        let suggested_name = suggestion.suggested_name.clone();
        match self.backend.approve_file(item.id) {
            Ok(filed) => {
                self.undo.push(UndoEntry {
                    operation_id: filed.operation_id,
                    name: filed.original_name.clone(),
                    kind: "move",
                });
                let message = filed_message(&filed, &suggested_name);
                self.success(message, None);
                self.refresh_all();
            }
            Err(error) => self.set_error(error),
        }
    }

    fn choose_destination(&mut self) {
        let Some(item) = self.selected_item() else {
            return;
        };
        let Some(destination) = self.pick_folder("Choose a destination folder") else {
            return;
        };
        match self.backend.file_to_folder(item.id, &destination) {
            Ok(filed) => {
                self.undo.push(UndoEntry {
                    operation_id: filed.operation_id,
                    name: filed.original_name.clone(),
                    kind: "move",
                });
                let message = filed_message(&filed, &filed.target_name);
                self.success(message, Some(filed));
                self.refresh_all();
            }
            Err(error) => self.set_error(error),
        }
    }

    fn trash_selected(&mut self) {
        let Some(item) = self.selected_item() else {
            return;
        };
        match self.backend.trash_file(item.id) {
            Ok(trashed) => {
                self.remember_trash(trashed);
                self.refresh_all();
            }
            Err(error) => self.set_error(error),
        }
    }

    fn remember_trash(&mut self, trashed: TrashedFile) {
        self.undo.push(UndoEntry {
            operation_id: trashed.operation_id,
            name: trashed.original_name.clone(),
            kind: "trash",
        });
        self.info(format!("Moved “{}” to the Trash.", trashed.original_name));
    }

    fn ignore_selected(&mut self) {
        let Some(item) = self.selected_item() else {
            return;
        };
        match self.backend.ignore_file(item.id) {
            Ok(()) => {
                self.info(format!(
                    "Ignored “{}”. The file stays where it is.",
                    item.name
                ));
                self.refresh_all();
            }
            Err(error) => self.set_error(error),
        }
    }

    fn undo_last(&mut self) {
        let Some(entry) = self.undo.last() else {
            self.info("Nothing to undo in this session.");
            return;
        };
        let operation_id = entry.operation_id;
        let name = entry.name.clone();
        let kind = entry.kind;
        match self.backend.undo_operation(operation_id) {
            Ok(()) => {
                self.undo.pop();
                let source = if kind == "trash" {
                    "the Trash"
                } else {
                    "its folder"
                };
                self.success(format!("Restored “{name}” to {source}."), None);
                self.refresh_all();
            }
            Err(error) => self.set_error(error),
        }
    }

    fn undo_history(&mut self, entry: &HistoryEntry) {
        match self.backend.undo_operation(entry.id) {
            Ok(()) => {
                self.undo.retain(|item| item.operation_id != entry.id);
                let message = if entry.kind == "trash" {
                    format!("Restored “{}” from the Trash.", entry.file_name)
                } else {
                    format!("Restored “{}” to its folder.", entry.file_name)
                };
                self.success(message, None);
                self.refresh_all();
            }
            Err(error) => self.set_error(error),
        }
    }

    fn open_selected(&mut self, reveal: bool) {
        let Some(item) = self.selected_item() else {
            return;
        };
        match self.backend.file_path(item.id) {
            Ok(path) => {
                let result = if reveal {
                    self.backend.reveal_path(&path)
                } else {
                    self.backend.open_path(&path)
                };
                if let Err(error) = result {
                    self.set_error(error);
                }
            }
            Err(error) => self.set_error(error),
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        let widget_focused = ctx.memory(|memory| memory.focused().is_some());
        let (escape, undo, down, up, enter, choose, trash, ignore, open, reveal, view_keys) = ctx
            .input(|input| {
                let modifier = input.modifiers.command || input.modifiers.ctrl;
                (
                    input.key_pressed(Key::Escape),
                    modifier && input.key_pressed(Key::Z),
                    input.key_pressed(Key::ArrowDown) || input.key_pressed(Key::J),
                    input.key_pressed(Key::ArrowUp) || input.key_pressed(Key::K),
                    input.key_pressed(Key::Enter),
                    input.key_pressed(Key::E),
                    input.key_pressed(Key::Delete),
                    input.key_pressed(Key::I),
                    input.key_pressed(Key::O),
                    input.key_pressed(Key::R),
                    [
                        input.key_pressed(Key::Num1),
                        input.key_pressed(Key::Num2),
                        input.key_pressed(Key::Num3),
                        input.key_pressed(Key::Num4),
                        input.key_pressed(Key::Num5),
                    ],
                )
            });
        if escape {
            self.close(ctx);
        }
        if undo {
            self.undo_last();
        }
        if self.view == View::Inbox {
            if down {
                self.selected = (self.selected + 1).min(self.inbox.len().saturating_sub(1));
            } else if up {
                self.selected = self.selected.saturating_sub(1);
            }
            if enter && !widget_focused {
                self.approve_selected();
            }
            if choose {
                self.choose_destination();
            }
            if trash {
                self.trash_selected();
            }
            if ignore {
                self.ignore_selected();
            }
            if open {
                self.open_selected(false);
            }
            if reveal {
                self.open_selected(true);
            }
        }
        if view_keys[0] {
            self.set_view(View::Inbox);
        } else if view_keys[1] {
            self.set_view(View::Folders);
        } else if view_keys[2] {
            self.set_view(View::Rules);
        } else if view_keys[3] {
            self.set_view(View::History);
        } else if view_keys[4] {
            self.set_view(View::Settings);
        }
    }

    fn draw_header(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Drift")
                    .size(21.0)
                    .strong()
                    .color(self.palette.ink),
            );
            ui.add_space(18.0);
            for (view, number, title, key) in [
                (View::Inbox, "01", "Inbox", "1"),
                (View::Folders, "02", "Folders", "2"),
                (View::Rules, "03", "Rules", "3"),
                (View::History, "04", "History", "4"),
                (View::Settings, "05", "Settings", "5"),
            ] {
                if matches!(view, View::Settings) {
                    ui.separator();
                }
                let count = match view {
                    View::Inbox => Some(self.inbox.len()),
                    View::Folders => Some(self.folders.len()),
                    _ => None,
                };
                let label = match count {
                    Some(count) => format!("{number} {title}  {count}"),
                    None => format!("{number} {title}"),
                };
                let response = ui.add(
                    egui::Button::new(label)
                        .min_size(Vec2::new(104.0, 30.0))
                        .selected(self.view == view),
                );
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::accesskit::Role::Button,
                        true,
                        self.view == view,
                        format!("{title} view. Press {key} to open."),
                    )
                });
                if response.clicked() {
                    self.set_view(view);
                }
                response.on_hover_text(format!("{title} view · press {key}"));
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let status = if self.status.paused {
                    ("Paused", self.palette.amber)
                } else if !self.status.hotkey_registered {
                    ("No hotkey", self.palette.rose)
                } else if self.status.inbox_count > 0 {
                    ("Files to review", self.palette.sage)
                } else if self.status.watched_folder_count == 0 {
                    ("No folders", self.palette.muted)
                } else {
                    ("Watching", self.palette.sage)
                };
                ui.label(
                    RichText::new(status.0.to_uppercase())
                        .small()
                        .monospace()
                        .strong()
                        .color(status.1),
                )
                .on_hover_text(self.status.hotkey_hint.as_deref().unwrap_or(
                    if self.status.paused {
                        "Folder watching is paused."
                    } else {
                        "Drift is watching your selected folders."
                    },
                ));
                let pause_label = if self.status.paused {
                    "Resume"
                } else {
                    "Pause"
                };
                let pause = ui.button(pause_label);
                pause.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::Button,
                        true,
                        if self.status.paused {
                            "Resume watching folders."
                        } else {
                            "Pause watching folders."
                        },
                    )
                });
                if pause
                    .on_hover_text(if self.status.paused {
                        "Resume watching folders"
                    } else {
                        "Pause watching folders"
                    })
                    .clicked()
                {
                    let _ = self.native.sender.send(NativeEvent::TogglePause);
                }
            });
        });
    }

    fn draw_notice(&mut self, ui: &mut egui::Ui) {
        let Some((tone, text, learn_from)) = self
            .notice
            .as_ref()
            .map(|notice| (notice.tone, notice.text.clone(), notice.learn_from.clone()))
        else {
            return;
        };
        let (color, label) = match tone {
            NoticeTone::Info => (self.palette.blue, "Info"),
            NoticeTone::Success => (self.palette.sage, "Done"),
            NoticeTone::Error => (self.palette.rose, "Error"),
        };
        let mut learn_clicked = false;
        let mut dismiss_clicked = false;
        let fill = match tone {
            NoticeTone::Info => self.palette.faint,
            NoticeTone::Success => self.palette.pale_sage,
            NoticeTone::Error => self.palette.pale_rose,
        };
        egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.5, color))
            .corner_radius(2)
            .inner_margin(10)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(label).strong().color(color));
                    ui.label(&text);
                    let mut learn_clicked_now = false;
                    if learn_from.is_some() {
                        let always = ui.button("Always");
                        always.widget_info(|| {
                            egui::WidgetInfo::labeled(
                                egui::accesskit::Role::Button,
                                true,
                                "Always create a rule for files like this.",
                            )
                        });
                        learn_clicked_now = always
                            .on_hover_text("Create a rule for similar files")
                            .clicked();
                    }
                    if learn_clicked_now {
                        learn_clicked = true;
                    }
                    if ui
                        .button("Dismiss")
                        .on_hover_text("Close this message")
                        .clicked()
                    {
                        dismiss_clicked = true;
                    }
                });
            });
        if learn_clicked && let Some(filed) = learn_from {
            match self.backend.learn_rule(filed.operation_id) {
                Ok(rule_name) => {
                    self.success(format!("Added rule “{rule_name}”."), None);
                    self.refresh_all();
                }
                Err(error) => self.set_error(error),
            }
        } else if dismiss_clicked {
            self.notice = None;
        }
    }

    fn draw_inbox(&mut self, ui: &mut egui::Ui) {
        if !self.loaded {
            ui.centered_and_justified(|ui| {
                ui.label("Starting Drift…");
            });
            return;
        }
        let subtitle = if self.inbox.is_empty() {
            "Nothing waiting".to_owned()
        } else if self.inbox.len() == 1 {
            "1 file waiting".to_owned()
        } else {
            format!("{} files waiting", self.inbox.len())
        };
        section_heading(ui, &self.palette, "01", "Inbox", &subtitle);
        ui.add_space(12.0);
        if self.inbox.is_empty() {
            let (title, body) = if self.folders.is_empty() {
                (
                    "Start with a folder",
                    "Choose a folder such as Downloads. New files will appear here.",
                )
            } else if self.folders.iter().all(|folder| folder.missing) {
                (
                    "Folder not found",
                    "A watched folder is unavailable. Open Folders to review it.",
                )
            } else {
                (
                    "Inbox is clear",
                    "New files in watched folders will appear here when they are ready.",
                )
            };
            ui.vertical(|ui| {
                ui.add_space(24.0);
                ui.label(
                    RichText::new("01 — INBOX")
                        .small()
                        .monospace()
                        .strong()
                        .color(self.palette.accent),
                );
                ui.add_space(8.0);
                ui.label(
                    RichText::new(title)
                        .size(25.0)
                        .strong()
                        .color(self.palette.ink),
                );
                ui.add_space(6.0);
                ui.label(RichText::new(body).color(self.palette.muted));
                ui.add_space(14.0);
                if self.folders.is_empty() {
                    ui.label(
                        RichText::new("1. Add a folder.  2. New files appear here.")
                            .small()
                            .monospace()
                            .color(self.palette.muted),
                    );
                    ui.add_space(10.0);
                    if ui
                        .button("Add folder…")
                        .on_hover_text("Choose a folder for Drift to watch")
                        .clicked()
                    {
                        self.add_folder();
                    }
                } else if self.folders.iter().all(|folder| folder.missing) {
                    ui.label(
                        RichText::new("1. Open Folders.  2. Check the folder path.")
                            .small()
                            .monospace()
                            .color(self.palette.muted),
                    );
                    ui.add_space(10.0);
                    if ui
                        .button("Open Folders")
                        .on_hover_text("Review watched folders")
                        .clicked()
                    {
                        self.set_view(View::Folders);
                    }
                } else {
                    ui.label(
                        RichText::new(format!(
                            "WATCHING {} {}",
                            self.folders.len(),
                            if self.folders.len() == 1 {
                                "FOLDER"
                            } else {
                                "FOLDERS"
                            }
                        ))
                        .small()
                        .monospace()
                        .color(self.palette.muted),
                    );
                }
            });
            return;
        }

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("FILE")
                    .small()
                    .monospace()
                    .strong()
                    .color(self.palette.muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new("SIZE")
                        .small()
                        .monospace()
                        .strong()
                        .color(self.palette.muted),
                );
            });
        });
        ui.separator();

        // Reserve the separator and action row below the list. Without this,
        // a full-height scroll area pushes those controls outside the window.
        let list_max_height = (ui.available_height() - 58.0).max(120.0);
        egui::ScrollArea::vertical()
            .max_height(list_max_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (index, item) in self.inbox.clone().iter().enumerate() {
                    let selected = self.selected == index;
                    let row_response = egui::Frame::new()
                        .fill(if selected {
                            self.palette.selected
                        } else {
                            self.palette.surface
                        })
                        .stroke(Stroke::new(
                            1.0,
                            if selected {
                                self.palette.accent
                            } else {
                                self.palette.line
                            },
                        ))
                        .corner_radius(2)
                        .inner_margin(10)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(kind_mark(item))
                                        .monospace()
                                        .strong()
                                        .color(if selected {
                                            self.palette.accent
                                        } else {
                                            self.palette.ink
                                        })
                                        .background_color(self.palette.faint),
                                );
                                let response = ui.selectable_label(selected, item.name.clone());
                                response.widget_info(|| {
                                    egui::WidgetInfo::selected(
                                        egui::accesskit::Role::Button,
                                        true,
                                        selected,
                                        format!(
                                            "{}. {} file from {}. Full path: {}.",
                                            item.name,
                                            file_kind(&item.kind),
                                            item.folder_name,
                                            item.path,
                                        ),
                                    )
                                });
                                if response.clicked() {
                                    self.selected = index;
                                    response.surrender_focus();
                                }
                                response.on_hover_text(format!(
                                    "Select file. Full path: {}",
                                    item.path
                                ));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format_bytes(item.size_bytes))
                                            .monospace()
                                            .color(self.palette.muted),
                                    )
                                    .on_hover_text("File size");
                                });
                            });
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{} · {} · {}",
                                        item.folder_name,
                                        file_caption(item),
                                        relative_time(item.detected_at_ms)
                                    ))
                                    .small()
                                    .monospace()
                                    .color(self.palette.muted),
                                );
                                if let Some(duplicate) = &item.duplicate {
                                    ui.label(
                                        RichText::new(format!("COPY OF {}", duplicate.of_name))
                                            .small()
                                            .monospace()
                                            .strong()
                                            .color(self.palette.blue),
                                    )
                                    .on_hover_text(format!(
                                        "Same file contents as {} at {}",
                                        duplicate.of_name, duplicate.of_path
                                    ));
                                }
                            });
                            if let Some(suggestion) = &item.suggestion {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("→").strong().color(self.palette.accent),
                                    );
                                    ui.label(
                                        RichText::new(&suggestion.destination_display)
                                            .monospace()
                                            .color(self.palette.ink),
                                    );
                                    ui.label(
                                        RichText::new(format!("via {}", suggestion.rule_name))
                                            .small()
                                            .color(self.palette.muted),
                                    );
                                    if suggestion.renamed {
                                        ui.label(
                                            RichText::new(format!(
                                                "as {}",
                                                suggestion.suggested_name
                                            ))
                                            .small()
                                            .color(self.palette.muted),
                                        );
                                    }
                                });
                            } else {
                                ui.label(
                                    RichText::new("No rule — press E to choose")
                                        .small()
                                        .strong()
                                        .color(self.palette.amber),
                                )
                                .on_hover_text("Choose a destination folder or add a rule.");
                            }
                        });
                    if selected {
                        let rect = row_response.response.rect;
                        ui.painter().rect_filled(
                            egui::Rect::from_min_size(
                                egui::pos2(rect.min.x + 2.0, rect.min.y + 8.0),
                                egui::vec2(3.0, (rect.height() - 16.0).max(0.0)),
                            ),
                            CornerRadius::same(1),
                            self.palette.accent,
                        );
                    }
                    ui.add_space(6.0);
                }
            });

        ui.separator();
        ui.horizontal_wrapped(|ui| {
            ui.label(
                RichText::new("SELECTED")
                    .small()
                    .monospace()
                    .strong()
                    .color(self.palette.muted),
            );
            if primary_button(
                ui,
                &self.palette,
                "File",
                "Enter",
                "File using the suggested folder",
            )
            .clicked()
            {
                self.approve_selected();
            }
            if button(ui, "Choose", "E", "Choose a destination folder").clicked() {
                self.choose_destination();
            }
            if button(ui, "Trash", "Del", "Move this file to the system Trash").clicked() {
                self.trash_selected();
            }
            if button(
                ui,
                "Ignore",
                "I",
                "Remove from the inbox without moving the file",
            )
            .clicked()
            {
                self.ignore_selected();
            }
            if button(ui, "Open", "O", "Open with the default application").clicked() {
                self.open_selected(false);
            }
            if button(ui, "Reveal", "R", "Show in the file manager").clicked() {
                self.open_selected(true);
            }
        });
    }

    fn pick_folder(&mut self, title: &str) -> Option<std::path::PathBuf> {
        let picked = rfd::FileDialog::new().set_title(title).pick_folder();
        self.pending_refocus = true;
        picked
    }

    fn add_folder(&mut self) {
        if let Some(path) = self.pick_folder("Choose a folder to watch") {
            if let Err(error) = self.backend.add_folder(&path) {
                self.set_error(error);
            } else {
                self.info(format!("Now watching {}.", path.display()));
                self.refresh_all();
            }
        }
    }

    fn draw_folders(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                section_heading(
                    ui,
                    &self.palette,
                    "02",
                    "Watched folders",
                    "Only new arrivals are collected; existing files are left alone.",
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("Add folder…")
                    .on_hover_text("Choose a folder for Drift to watch")
                    .clicked()
                {
                    self.add_folder();
                }
            });
        });
        ui.add_space(12.0);
        if self.folders.is_empty() {
            ui.label("No folders yet. Add one to start collecting new files.");
        }
        for (index, folder) in self.folders.clone().iter().enumerate() {
            egui::Frame::new()
                .fill(self.palette.surface)
                .stroke(Stroke::new(1.0, self.palette.line))
                .corner_radius(2)
                .inner_margin(10)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(format!("{:02}", index + 1))
                                .monospace()
                                .strong()
                                .color(self.palette.accent),
                        );
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&folder.name).strong());
                            ui.label(
                                RichText::new(&folder.path)
                                    .small()
                                    .monospace()
                                    .color(self.palette.muted),
                            );
                            if folder.missing {
                                ui.label(
                                    RichText::new("NOT FOUND")
                                        .small()
                                        .monospace()
                                        .strong()
                                        .color(self.palette.amber),
                                );
                            }
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if ui
                                .button("Remove")
                                .on_hover_text(format!("Stop watching {}", folder.name))
                                .clicked()
                            {
                                if let Err(error) = self.backend.remove_folder(folder.id) {
                                    self.set_error(error);
                                } else {
                                    self.info(format!("Stopped watching {}.", folder.name));
                                    self.refresh_all();
                                }
                            }
                        });
                    });
                });
            ui.add_space(6.0);
        }
    }

    fn draw_rules(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                section_heading(
                    ui,
                    &self.palette,
                    "03",
                    "Rules",
                    "Highest priority wins; ties go to the rule listed first.",
                );
                ui.label(
                    RichText::new(self.rules.path.as_str())
                        .small()
                        .monospace()
                        .color(self.palette.muted),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui
                    .button("Edit")
                    .on_hover_text("Open rules.toml in your text editor")
                    .clicked()
                    && let Err(error) = self.backend.open_rules()
                {
                    self.set_error(error);
                }
                if ui
                    .button("Reveal")
                    .on_hover_text("Show rules.toml in the file manager")
                    .clicked()
                    && let Err(error) = self.backend.reveal_rules()
                {
                    self.set_error(error);
                }
                if ui
                    .button("Reload")
                    .on_hover_text("Reload rules.toml now")
                    .clicked()
                {
                    if let Err(error) = self.backend.reload_rules() {
                        self.set_error(error);
                    } else {
                        self.refresh_all();
                    }
                }
            });
        });
        ui.add_space(12.0);
        if let Some(error) = &self.rules.error {
            egui::Frame::new()
                .fill(self.palette.pale_rose)
                .stroke(Stroke::new(1.5, self.palette.rose))
                .inner_margin(10)
                .corner_radius(2)
                .show(ui, |ui| {
                    ui.label(
                        RichText::new("Rules could not be loaded")
                            .strong()
                            .color(self.palette.rose),
                    );
                    ui.label(error);
                });
            ui.add_space(8.0);
        }
        if self.rules.rules.is_empty() {
            ui.label("No rules yet. Add a [[rules]] entry to rules.toml and save the file.");
            return;
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            for rule in &self.rules.rules {
                egui::Frame::new()
                    .fill(self.palette.surface)
                    .stroke(Stroke::new(1.0, self.palette.line))
                    .corner_radius(2)
                    .inner_margin(10)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("{}", rule.priority))
                                    .monospace()
                                    .strong()
                                    .color(self.palette.accent),
                            );
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&rule.name).strong());
                                ui.label(
                                    RichText::new(&rule.description)
                                        .small()
                                        .color(self.palette.muted),
                                );
                                ui.label(
                                    RichText::new(format!("→ {}", rule.destination))
                                        .small()
                                        .monospace(),
                                );
                                if let Some(filename) = &rule.filename {
                                    ui.label(
                                        RichText::new(format!("Filename: {filename}"))
                                            .small()
                                            .color(self.palette.muted),
                                    );
                                }
                            });
                        });
                    });
                ui.add_space(6.0);
            }
        });
    }

    fn draw_history(&mut self, ui: &mut egui::Ui) {
        section_heading(
            ui,
            &self.palette,
            "04",
            "History",
            "Recent moves and trashes. Undo restores files when possible.",
        );
        ui.add_space(12.0);
        if self.history.is_empty() {
            ui.label("Nothing filed or trashed yet.");
            return;
        }
        egui::ScrollArea::vertical().show(ui, |ui| {
            for entry in self.history.clone() {
                egui::Frame::new()
                    .fill(self.palette.surface)
                    .stroke(Stroke::new(1.0, self.palette.line))
                    .corner_radius(2)
                    .inner_margin(10)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&entry.file_name).strong());
                                let action = history_action(&entry);
                                ui.label(RichText::new(action).color(self.palette.muted));
                                ui.label(
                                    RichText::new(relative_time(
                                        entry.completed_at_ms.unwrap_or(entry.created_at_ms),
                                    ))
                                    .small()
                                    .monospace()
                                    .color(self.palette.muted),
                                );
                            });
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if entry.can_undo
                                    && ui
                                        .button("Undo")
                                        .on_hover_text(format!("Restore {}", entry.file_name))
                                        .clicked()
                                {
                                    self.undo_history(&entry);
                                }
                            });
                        });
                    });
                ui.add_space(6.0);
            }
        });
    }

    fn draw_settings(&mut self, ui: &mut egui::Ui) {
        section_heading(
            ui,
            &self.palette,
            "05",
            "Settings",
            "Preferences apply right away.",
        );
        ui.add_space(12.0);

        // Appearance: System follows the OS; Light/Dark are explicit overrides.
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Appearance").strong());
                ui.label(
                    RichText::new("Follow your system, or choose Light or Dark.")
                        .small()
                        .color(self.palette.muted),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let current = self.backend.theme();
                // Added Dark-first so the row reads System | Light | Dark.
                for (label, value, desc) in [
                    (
                        "Dark",
                        Some(ThemeMode::Dark),
                        "Always use the dark appearance.",
                    ),
                    (
                        "Light",
                        Some(ThemeMode::Light),
                        "Always use the light appearance.",
                    ),
                    (
                        "System",
                        None,
                        "Follow your operating system light or dark appearance.",
                    ),
                ] {
                    let selected = current == value;
                    let button = ui.add(egui::Button::new(label).selected(selected));
                    button.widget_info(|| {
                        egui::WidgetInfo::selected(
                            egui::accesskit::Role::Button,
                            true,
                            selected,
                            format!("Appearance: {label}. {desc}"),
                        )
                    });
                    if button.on_hover_text(desc).clicked()
                        && let Err(error) = self.backend.set_theme(value)
                    {
                        self.set_error(error);
                    }
                }
            });
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        // Accent color.
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Accent color").strong());
                ui.label(
                    RichText::new("Use your system accent color.")
                        .small()
                        .color(self.palette.muted),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let enabled = self.backend.system_accent();
                let response = ui.button(if enabled { "On" } else { "Off" });
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::accesskit::Role::CheckBox,
                        true,
                        enabled,
                        format!(
                            "System accent. {}.",
                            if enabled {
                                "Currently on"
                            } else {
                                "Currently off"
                            }
                        ),
                    )
                });
                if response
                    .on_hover_text(if enabled {
                        "Use the Drift accent instead"
                    } else {
                        "Use your system accent color"
                    })
                    .clicked()
                {
                    if let Err(error) = self.backend.set_system_accent(!enabled) {
                        self.set_error(error);
                    }
                }
                let accent = self.palette.accent;
                ui.label(
                    RichText::new(format!(
                        "#{:02X}{:02X}{:02X}",
                        accent.r(),
                        accent.g(),
                        accent.b()
                    ))
                    .small()
                    .monospace()
                    .color(self.palette.muted),
                )
                .on_hover_text("Current accent color");
                let (rect, _) = ui.allocate_exact_size(Vec2::new(18.0, 18.0), egui::Sense::hover());
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(2), accent);
            });
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        // Notifications.
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Notifications").strong());
                ui.label(
                    RichText::new("Tell me when new files arrive in the Inbox.")
                        .small()
                        .color(self.palette.muted),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let enabled = self.backend.notifications();
                let response = ui.button(if enabled { "On" } else { "Off" });
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::accesskit::Role::CheckBox,
                        true,
                        enabled,
                        format!(
                            "Notifications. {}.",
                            if enabled {
                                "Currently on"
                            } else {
                                "Currently off"
                            }
                        ),
                    )
                });
                if response
                    .on_hover_text(if enabled {
                        "Stay silent when new files arrive"
                    } else {
                        "Notify me when new files arrive"
                    })
                    .clicked()
                {
                    if let Err(error) = self.backend.set_notifications(!enabled) {
                        self.set_error(error);
                    }
                }
            });
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        // Startup.
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Launch at login").strong());
                ui.label(
                    RichText::new("Start Drift quietly in the tray when you sign in.")
                        .small()
                        .color(self.palette.muted),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let enabled = self.status.autostart_enabled;
                let response = ui.button(if enabled { "On" } else { "Off" });
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::accesskit::Role::CheckBox,
                        true,
                        enabled,
                        format!(
                            "Launch at login. {}.",
                            if enabled {
                                "Currently on"
                            } else {
                                "Currently off"
                            }
                        ),
                    )
                });
                if response
                    .on_hover_text(if enabled {
                        "Turn off launching Drift when you sign in"
                    } else {
                        "Launch Drift when you sign in"
                    })
                    .clicked()
                {
                    if let Err(error) = self.backend.set_autostart(!enabled) {
                        self.set_error(error);
                    } else {
                        self.native.set_autostart(!enabled);
                        self.refresh_all();
                    }
                }
            });
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        // Watching.
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Watching").strong());
                ui.label(
                    RichText::new(if self.status.paused {
                        "Paused — new files are not analyzed until you resume."
                    } else {
                        "New files in watched folders appear in the Inbox."
                    })
                    .small()
                    .color(self.palette.muted),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let pause_label = if self.status.paused {
                    "Resume"
                } else {
                    "Pause"
                };
                let pause = ui.button(pause_label);
                pause.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::Button,
                        true,
                        if self.status.paused {
                            "Resume watching folders."
                        } else {
                            "Pause watching folders."
                        },
                    )
                });
                if pause
                    .on_hover_text(if self.status.paused {
                        "Resume watching folders"
                    } else {
                        "Pause watching folders"
                    })
                    .clicked()
                {
                    let _ = self.native.sender.send(NativeEvent::TogglePause);
                }
            });
        });
        ui.add_space(6.0);
        ui.separator();
        ui.add_space(6.0);

        // Shortcut (display-only: editable in settings.json, applied on restart).
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.label(RichText::new("Global shortcut").strong());
                ui.label(
                    RichText::new("Edit the hotkey in settings.json, then restart Drift.")
                        .small()
                        .color(self.palette.muted),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new(&self.status.hotkey_label)
                        .monospace()
                        .strong()
                        .color(self.palette.ink),
                )
                .on_hover_text("Shortcut that shows or hides Drift");
            });
        });
    }

    fn draw_footer(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if self.view == View::Inbox && !self.inbox.is_empty() {
                ui.label(
                    RichText::new("Select")
                        .small()
                        .monospace()
                        .color(self.palette.muted),
                )
                .on_hover_text("Move with ↑ or ↓");
                ui.separator();
                ui.label(
                    RichText::new("File")
                        .small()
                        .monospace()
                        .color(self.palette.muted),
                )
                .on_hover_text("Press Enter to use the suggested folder");
                ui.separator();
            }
            ui.label(
                RichText::new("Undo")
                    .small()
                    .monospace()
                    .color(self.palette.muted),
            )
            .on_hover_text("Press Ctrl+Z to undo the last action");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let close = ui.button("Close");
                close.widget_info(|| {
                    egui::WidgetInfo::labeled(
                        egui::accesskit::Role::Button,
                        true,
                        "Close window and leave Drift running in the tray.",
                    )
                });
                if close.on_hover_text("Hide Drift · press Esc").clicked() {
                    let _ = self.native.sender.send(NativeEvent::Hide);
                }
                if self.status.hotkey_registered {
                    ui.label(
                        RichText::new("Toggle")
                            .small()
                            .monospace()
                            .color(self.palette.muted),
                    )
                    .on_hover_text(format!("Show or hide with {}", self.status.hotkey_label));
                } else {
                    ui.label(
                        RichText::new("Open")
                            .small()
                            .monospace()
                            .color(self.palette.muted),
                    )
                    .on_hover_text("Open Drift from the tray");
                }
            });
        });
    }
}

impl eframe::App for DriftApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(change) = self.changes.try_recv() {
            self.refresh_changed(change);
        }
        while let Ok(event) = self.native.events.try_recv() {
            match event {
                NativeEvent::Toggle => {
                    if self.was_visible {
                        self.hide(ctx);
                    } else {
                        self.show(ctx);
                    }
                }
                NativeEvent::Show => self.show(ctx),
                NativeEvent::Hide => self.hide(ctx),
                NativeEvent::TogglePause => {
                    if let Err(error) = self.backend.set_paused(!self.status.paused) {
                        self.set_error(error);
                    } else {
                        self.native.set_paused(!self.status.paused);
                        self.refresh_all();
                    }
                }
                NativeEvent::ToggleAutostart => {
                    if let Err(error) = self.backend.set_autostart(!self.status.autostart_enabled) {
                        self.set_error(error);
                    } else {
                        self.native.set_autostart(!self.status.autostart_enabled);
                        self.refresh_all();
                    }
                }
                NativeEvent::Quit => self.quit_requested = true,
            }
        }

        if self.pending_refocus {
            self.pending_refocus = false;
            self.was_visible = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }

        self.maybe_notify(ctx);

        // The window stays open when another app gains focus; it hides only
        // via Esc, Close, the tray, or the global hotkey.
        let close_requested = ctx.input(|input| input.viewport().close_requested());
        if close_requested && !self.quit_requested {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide(ctx);
        }
        self.handle_keys(ctx);
        if self.quit_requested {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.palette = self.resolved_palette(&ctx);
        apply_theme(&ctx, &self.palette);
        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(self.palette.bg)
                    .stroke(Stroke::new(1.0, self.palette.line))
                    .corner_radius(2)
                    .inner_margin(16),
            )
            .show(ui, |ui| {
                self.draw_header(ui);
                ui.add_space(10.0);
                self.draw_notice(ui);
                ui.add_space(8.0);
                ui.separator();
                // Reserve the footer area first so the content frame can never
                // grow over it at the minimum window size.
                let content_height = (ui.available_height() - 52.0).max(180.0);
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), content_height),
                    Layout::top_down(Align::Min),
                    |ui| {
                        egui::Frame::new()
                            .fill(self.palette.surface)
                            .stroke(Stroke::new(1.0, self.palette.line))
                            .corner_radius(2)
                            .inner_margin(14)
                            .show(ui, |ui| match self.view {
                                View::Inbox => self.draw_inbox(ui),
                                View::Folders => self.draw_folders(ui),
                                View::Rules => self.draw_rules(ui),
                                View::History => self.draw_history(ui),
                                View::Settings => self.draw_settings(ui),
                            });
                    },
                );
                ui.add_space(8.0);
                ui.separator();
                self.draw_footer(ui);
            });
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}

#[derive(Clone, Copy)]
struct Palette {
    dark: bool,
    bg: Color32,
    surface: Color32,
    faint: Color32,
    selected: Color32,
    ink: Color32,
    muted: Color32,
    line: Color32,
    accent: Color32,
    sage: Color32,
    pale_sage: Color32,
    amber: Color32,
    rose: Color32,
    pale_rose: Color32,
    blue: Color32,
}

const LIGHT_PALETTE: Palette = Palette {
    dark: false,
    bg: Color32::from_rgb(246, 241, 231),
    surface: Color32::from_rgb(255, 253, 246),
    faint: Color32::from_rgb(239, 233, 220),
    selected: Color32::from_rgb(242, 233, 214),
    ink: Color32::from_rgb(35, 38, 32),
    muted: Color32::from_rgb(94, 102, 91),
    line: Color32::from_rgb(217, 209, 190),
    accent: Color32::from_rgb(179, 84, 46),
    sage: Color32::from_rgb(78, 122, 88),
    pale_sage: Color32::from_rgb(231, 238, 227),
    amber: Color32::from_rgb(154, 107, 31),
    rose: Color32::from_rgb(166, 75, 63),
    pale_rose: Color32::from_rgb(247, 232, 224),
    blue: Color32::from_rgb(74, 107, 124),
};

const DARK_PALETTE: Palette = Palette {
    dark: true,
    bg: Color32::from_rgb(35, 38, 32),
    surface: Color32::from_rgb(44, 48, 40),
    faint: Color32::from_rgb(53, 59, 48),
    selected: Color32::from_rgb(64, 56, 42),
    ink: Color32::from_rgb(239, 233, 218),
    muted: Color32::from_rgb(169, 176, 158),
    line: Color32::from_rgb(74, 81, 66),
    accent: Color32::from_rgb(217, 138, 95),
    sage: Color32::from_rgb(168, 195, 160),
    pale_sage: Color32::from_rgb(51, 64, 47),
    amber: Color32::from_rgb(217, 174, 95),
    rose: Color32::from_rgb(224, 138, 123),
    pale_rose: Color32::from_rgb(74, 46, 40),
    blue: Color32::from_rgb(147, 184, 201),
};

fn luminance(color: Color32) -> f32 {
    (0.2126 * f32::from(color.r()) + 0.7152 * f32::from(color.g()) + 0.0722 * f32::from(color.b()))
        / 255.0
}

fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let channel = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8;
    Color32::from_rgb(
        channel(a.r(), b.r()),
        channel(a.g(), b.g()),
        channel(a.b(), b.b()),
    )
}

fn apply_theme(ctx: &egui::Context, palette: &Palette) {
    let theme = if palette.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    let mut visuals = if palette.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.override_text_color = Some(palette.ink);
    visuals.panel_fill = palette.bg;
    visuals.window_fill = palette.bg;
    visuals.extreme_bg_color = palette.surface;
    visuals.faint_bg_color = palette.faint;
    visuals.selection.bg_fill = palette.selected;
    visuals.selection.stroke = Stroke::new(1.0, palette.accent);
    visuals.widgets.noninteractive.bg_fill = palette.surface;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, palette.ink);
    visuals.widgets.inactive.bg_fill = palette.surface;
    visuals.widgets.inactive.weak_bg_fill = palette.faint;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, palette.ink);
    visuals.widgets.hovered.bg_fill = palette.selected;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, palette.accent);
    visuals.widgets.active.bg_fill = palette.accent;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.open.bg_fill = palette.selected;
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, palette.ink);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(2);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(2);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(2);
    visuals.widgets.active.corner_radius = CornerRadius::same(2);
    visuals.widgets.open.corner_radius = CornerRadius::same(2);
    ctx.set_visuals(visuals);
    let mut style = ctx.style_of(theme).as_ref().clone();
    style.spacing.item_spacing = Vec2::new(8.0, 6.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style
        .text_styles
        .insert(egui::TextStyle::Body, FontId::proportional(13.5));
    style
        .text_styles
        .insert(egui::TextStyle::Button, FontId::proportional(13.5));
    style
        .text_styles
        .insert(egui::TextStyle::Small, FontId::proportional(11.5));
    style
        .text_styles
        .insert(egui::TextStyle::Heading, FontId::proportional(20.0));
    style
        .text_styles
        .insert(egui::TextStyle::Monospace, FontId::monospace(12.0));
    ctx.set_style_of(theme, style);
    ctx.set_theme(theme);
}

fn section_heading(
    ui: &mut egui::Ui,
    palette: &Palette,
    number: &str,
    title: &str,
    subtitle: &str,
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(number)
                .monospace()
                .strong()
                .color(palette.accent),
        );
        ui.label(RichText::new(title).size(19.0).strong().color(palette.ink));
    });
    ui.add_space(2.0);
    ui.label(RichText::new(subtitle).color(palette.muted));
}

fn button(ui: &mut egui::Ui, label: &str, key: &str, description: &str) -> egui::Response {
    let response = ui.button(format!("{label}  {key}"));
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::accesskit::Role::Button,
            true,
            format!("{label}. {description}. Shortcut: {key}."),
        )
    });
    response.on_hover_text(description)
}

fn primary_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    key: &str,
    description: &str,
) -> egui::Response {
    let text_color = if luminance(palette.accent) > 0.6 {
        Color32::from_rgb(35, 38, 32)
    } else {
        Color32::WHITE
    };
    let response = ui.add(
        egui::Button::new(RichText::new(format!("{label}  {key}")).color(text_color))
            .fill(palette.accent)
            .stroke(Stroke::new(1.0, palette.accent)),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::accesskit::Role::Button,
            true,
            format!("{label}. {description}. Shortcut: {key}."),
        )
    });
    response.on_hover_text(description)
}

fn filed_message(filed: &FiledFile, target_name: &str) -> String {
    if target_name != filed.original_name {
        format!(
            "Filed “{}” as “{}” to {}.",
            filed.original_name, target_name, filed.destination_display
        )
    } else {
        format!(
            "Filed “{}” to {}.",
            filed.original_name, filed.destination_display
        )
    }
}

fn file_caption(item: &InboxItem) -> String {
    if item.ext.is_empty() {
        file_kind(&item.kind).to_owned()
    } else {
        item.ext.to_uppercase()
    }
}

fn kind_mark(item: &InboxItem) -> String {
    if !item.ext.is_empty() {
        return item.ext.to_uppercase();
    }
    match item.kind {
        drift_core::FileKind::Image => "IMG".to_owned(),
        drift_core::FileKind::Document => "DOC".to_owned(),
        drift_core::FileKind::Archive => "ARC".to_owned(),
        drift_core::FileKind::Installer => "APP".to_owned(),
        drift_core::FileKind::Audio => "AUD".to_owned(),
        drift_core::FileKind::Video => "VID".to_owned(),
        drift_core::FileKind::Code => "COD".to_owned(),
        drift_core::FileKind::Other => "FILE".to_owned(),
    }
}

fn file_kind(kind: &drift_core::FileKind) -> &'static str {
    match kind {
        drift_core::FileKind::Image => "Image",
        drift_core::FileKind::Document => "Document",
        drift_core::FileKind::Archive => "Archive",
        drift_core::FileKind::Installer => "Installer",
        drift_core::FileKind::Audio => "Audio",
        drift_core::FileKind::Video => "Video",
        drift_core::FileKind::Code => "Code",
        drift_core::FileKind::Other => "File",
    }
}

fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let units = ["KB", "MB", "GB", "TB"];
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 1024.0 && unit < units.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    let formatted = if value >= 100.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}").trim_end_matches(".0").to_owned()
    };
    format!("{formatted} {}", units[unit])
}

fn relative_time(timestamp_ms: i64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64;
    let seconds = (now.saturating_sub(timestamp_ms) / 1000).max(0);
    if seconds < 45 {
        "just now".to_owned()
    } else if seconds < 3600 {
        format!("{} min ago", (seconds / 60).max(1))
    } else if seconds < 86_400 {
        format!("{} hr ago", seconds / 3600)
    } else {
        format!("{} days ago", seconds / 86_400)
    }
}

fn history_action(entry: &HistoryEntry) -> String {
    match (entry.kind.as_str(), entry.status.as_str()) {
        ("trash", "done") => "Moved to the Trash".to_owned(),
        ("trash", "undone") => "Restored from the Trash".to_owned(),
        ("trash", "failed") => "Could not move to the Trash".to_owned(),
        ("trash", _) => "Moving to the Trash…".to_owned(),
        (_, "done") => format!(
            "Filed to {}",
            entry.destination_display.as_deref().unwrap_or("a folder")
        ),
        (_, "undone") => "Restored to its folder".to_owned(),
        (_, "failed") => "Could not be filed".to_owned(),
        _ => "Filing…".to_owned(),
    }
}
