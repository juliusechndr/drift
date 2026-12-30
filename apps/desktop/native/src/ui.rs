use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use drift_core::{
    AppStatus, FileKind, FiledFile, HistoryEntry, InboxItem, Rule, RuleDraft, RuleInput,
    RuleMatchers, RuleSet, RulesState, TemplateContext, ThemeMode, TrashedFile, WatchedFolder,
    format_size, parse_size_text, validate_rule_draft,
};
use drift_service::Change;
use eframe::egui::{
    self, Align, Color32, CornerRadius, Key, Layout, Margin, Response, RichText, Sense, Stroke,
    Vec2,
};

use crate::backend::Backend;
use crate::events::{AppEvent, NotifyAction, NotifyActionKind};
use crate::notify::{self, NotificationStatus, Toast};
use crate::theme::{self, Palette};
use crate::tray::NativeRuntime;
use crate::updates::{
    self, AvailableUpdate, Update, UpdateEvent, UpdateExit, UpdateExitHandle, UpdateState,
};

const AUTO_CHECK_STARTUP_DELAY: Duration = Duration::from_secs(8);
const AUTO_CHECK_ENABLE_DELAY: Duration = Duration::from_secs(1);
const AUTO_CHECK_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

type AccentRgb = (u8, u8, u8);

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

#[derive(Clone, Copy, PartialEq, Eq)]
enum RuleFileType {
    Any,
    Kind,
    Extensions,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RuleEditorAction {
    None,
    Cancel,
    Save,
}

struct RuleEditor {
    id: Option<i64>,
    name: String,
    enabled: bool,
    file_type: RuleFileType,
    kinds: Vec<FileKind>,
    extensions: String,
    name_contains: String,
    destination_folder: String,
    raw_destination: String,
    custom_destination: bool,
    destination_year: bool,
    show_advanced: bool,
    name_regex: String,
    name_glob: String,
    size_min: String,
    size_max: String,
    filename: String,
    show_errors: bool,
    error: Option<String>,
}

pub struct DriftApp {
    backend: Backend,
    changes: Receiver<Change>,
    native: NativeRuntime,
    inbox: Vec<InboxItem>,
    folders: Vec<WatchedFolder>,
    rules: RulesState,
    rule_editor: Option<RuleEditor>,
    confirm_delete_rule: Option<i64>,
    history: Vec<HistoryEntry>,
    status: AppStatus,
    palette: Palette,
    accent_cache: Option<(Instant, Option<AccentRgb>)>,
    seen_inbox_ids: HashSet<i64>,
    pending_toast_ids: Vec<i64>,
    toast_batch_ready_at: Option<Instant>,
    pending_actions: Vec<NotifyAction>,
    pending_choose_item: Option<i64>,
    notification_status: NotificationStatus,
    notification_status_checked_at: Option<Instant>,
    loaded: bool,
    view: View,
    selected: usize,
    notice: Option<Notice>,
    undo: Vec<UndoEntry>,
    was_visible: bool,
    pending_refocus: bool,
    quit_requested: bool,
    update_state: UpdateState,
    update_tx: Sender<UpdateEvent>,
    update_rx: Receiver<UpdateEvent>,
    pending_update: Option<Update>,
    ready_bytes: Option<Vec<u8>>,
    confirm_update_install: bool,
    update_banner_dismissed: bool,
    next_auto_check_at: Option<Instant>,
    update_exit: UpdateExitHandle,
}

impl RuleEditor {
    fn new() -> Self {
        Self {
            id: None,
            name: String::new(),
            enabled: true,
            file_type: RuleFileType::Any,
            kinds: Vec::new(),
            extensions: String::new(),
            name_contains: String::new(),
            destination_folder: String::new(),
            raw_destination: String::new(),
            custom_destination: false,
            destination_year: false,
            show_advanced: false,
            name_regex: String::new(),
            name_glob: String::new(),
            size_min: String::new(),
            size_max: String::new(),
            filename: String::new(),
            show_errors: false,
            error: None,
        }
    }

    fn from_rule(rule: &Rule, home: &Path) -> Self {
        let file_type = if !rule.matchers.ext.is_empty() {
            RuleFileType::Extensions
        } else if !rule.matchers.kind.is_empty() {
            RuleFileType::Kind
        } else {
            RuleFileType::Any
        };
        let (folder, simple, year) = parse_destination_for_editor(&rule.destination, home);
        Self {
            id: Some(rule.id),
            name: rule.name.clone(),
            enabled: rule.enabled,
            file_type,
            kinds: rule.matchers.kind.clone(),
            extensions: rule.matchers.ext.join(", "),
            name_contains: rule.matchers.name_contains.clone().unwrap_or_default(),
            destination_folder: folder,
            raw_destination: rule.destination.clone(),
            custom_destination: !simple,
            destination_year: year,
            show_advanced: false,
            name_regex: rule.matchers.name_regex.clone().unwrap_or_default(),
            name_glob: rule.matchers.name_glob.clone().unwrap_or_default(),
            size_min: rule.matchers.size_min.map(format_size).unwrap_or_default(),
            size_max: rule.matchers.size_max.map(format_size).unwrap_or_default(),
            filename: rule.filename.clone().unwrap_or_default(),
            show_errors: false,
            error: None,
        }
    }

    fn advanced_count(&self) -> usize {
        let mut count = 0;
        if !self.name_regex.trim().is_empty() {
            count += 1;
        }
        if !self.name_glob.trim().is_empty() {
            count += 1;
        }
        if !self.size_min.trim().is_empty() {
            count += 1;
        }
        if !self.size_max.trim().is_empty() {
            count += 1;
        }
        if !self.filename.trim().is_empty() {
            count += 1;
        }
        if self.custom_destination {
            count += 1;
        }
        count
    }

    fn destination_problem(&self) -> Option<&'static str> {
        if self.custom_destination {
            if self.raw_destination.trim().is_empty() {
                Some("Enter a destination template, or choose a folder.")
            } else {
                None
            }
        } else if self.destination_folder.trim().is_empty() {
            Some("Choose a destination folder.")
        } else {
            None
        }
    }

    fn file_type_problem(&self) -> Option<&'static str> {
        match self.file_type {
            RuleFileType::Kind if self.kinds.is_empty() => Some("Choose at least one file kind."),
            RuleFileType::Extensions if parse_extensions(&self.extensions).is_empty() => {
                Some("Add at least one file extension, such as pdf.")
            }
            _ => None,
        }
    }

    fn build_draft(&self, home: &Path) -> Result<RuleDraft, String> {
        let destination = if self.custom_destination {
            let raw = self.raw_destination.trim();
            if raw.is_empty() {
                return Err("Enter a destination template, or choose a folder.".to_owned());
            }
            raw.to_owned()
        } else {
            let folder = self.destination_folder.trim();
            if folder.is_empty() {
                return Err("Choose a destination folder.".to_owned());
            }
            encode_folder_destination(folder, home, self.destination_year)
        };

        let (ext, kind) = match self.file_type {
            RuleFileType::Any => (Vec::new(), Vec::new()),
            RuleFileType::Kind => {
                if self.kinds.is_empty() {
                    return Err("Choose at least one file kind.".to_owned());
                }
                (Vec::new(), self.kinds.clone())
            }
            RuleFileType::Extensions => {
                let exts = parse_extensions(&self.extensions);
                if exts.is_empty() {
                    return Err("Add at least one file extension, such as pdf.".to_owned());
                }
                (exts, Vec::new())
            }
        };

        let size_min = parse_optional_size(&self.size_min, "Minimum size")?;
        let size_max = parse_optional_size(&self.size_max, "Maximum size")?;
        let matchers = RuleMatchers {
            ext,
            kind,
            name_contains: non_empty_trimmed(&self.name_contains),
            name_regex: non_empty_trimmed(&self.name_regex),
            name_glob: non_empty_trimmed(&self.name_glob),
            size_min,
            size_max,
        };
        if matches!(self.file_type, RuleFileType::Any)
            && matchers.name_contains.is_none()
            && matchers.name_regex.is_none()
            && matchers.name_glob.is_none()
            && matchers.size_min.is_none()
            && matchers.size_max.is_none()
        {
            return Err(
                "Add a condition: choose a file type, enter part of the file name, or open Advanced options."
                    .to_owned(),
            );
        }

        let requested_name = self.name.trim().to_owned();
        let mut draft = RuleDraft {
            name: if requested_name.is_empty() {
                "Rule".to_owned()
            } else {
                requested_name.clone()
            },
            enabled: self.enabled,
            destination,
            filename: non_empty_trimmed(&self.filename),
            matchers,
        };
        draft = validate_rule_draft(draft, home).map_err(|err| err.to_string())?;
        draft.name = requested_name;
        Ok(draft)
    }
}

fn non_empty_trimmed(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn parse_optional_size(text: &str, label: &str) -> Result<Option<u64>, String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    parse_size_text(trimmed)
        .map(Some)
        .map_err(|err| format!("{label}: {err}"))
}

fn parse_extensions(text: &str) -> Vec<String> {
    text.split(|ch: char| ch == ',' || ch == ';' || ch.is_whitespace())
        .map(|part| part.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|part| !part.is_empty())
        .collect()
}

fn parse_destination_for_editor(template: &str, home: &Path) -> (String, bool, bool) {
    let trimmed = template.trim();
    let (base, year) = if let Some(rest) = trimmed.strip_suffix("/{{year}}") {
        (rest.to_owned(), true)
    } else if let Some(rest) = trimmed.strip_suffix("\\{{year}}") {
        (rest.to_owned(), true)
    } else {
        (trimmed.to_owned(), false)
    };
    let expanded = if base == "{{home}}" {
        Some(home.to_path_buf())
    } else if let Some(rest) = base
        .strip_prefix("{{home}}/")
        .or_else(|| base.strip_prefix("{{home}}\\"))
    {
        Some(home.join(rest.replace('/', std::path::MAIN_SEPARATOR_STR)))
    } else if !base.contains("{{") && Path::new(&base).is_absolute() {
        Some(PathBuf::from(
            base.replace('/', std::path::MAIN_SEPARATOR_STR),
        ))
    } else {
        None
    };
    match expanded {
        Some(path) => (path.display().to_string(), true, year),
        None => (String::new(), false, year),
    }
}

fn encode_folder_destination(folder: &str, home: &Path, year: bool) -> String {
    let path = Path::new(folder);
    let mut encoded = match path.strip_prefix(home) {
        Ok(rest) if rest.as_os_str().is_empty() => "{{home}}".to_owned(),
        Ok(rest) => format!("{{{{home}}}}/{}", rest.to_string_lossy().replace('\\', "/")),
        Err(_) => folder.replace('\\', "/"),
    };
    if year {
        if encoded.ends_with('/') {
            encoded.push_str("{{year}}");
        } else {
            encoded.push_str("/{{year}}");
        }
    }
    encoded
}

fn friendly_destination(template: &str) -> String {
    template
        .replace("{{home}}", "~")
        .replace("{{year}}", "<year>")
        .replace("{{month}}", "<month>")
        .replace("{{day}}", "<day>")
}

fn kind_plural(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Image => "Images",
        FileKind::Document => "Documents",
        FileKind::Archive => "Archives",
        FileKind::Installer => "Installers",
        FileKind::Audio => "Audio files",
        FileKind::Video => "Videos",
        FileKind::Code => "Code files",
        FileKind::Other => "Other files",
    }
}

fn describe_matchers(matchers: &RuleMatchers) -> String {
    let mut parts: Vec<String> = Vec::new();
    if !matchers.ext.is_empty() {
        let exts = matchers
            .ext
            .iter()
            .map(|ext| ext.to_ascii_uppercase())
            .collect::<Vec<_>>()
            .join(" or ");
        parts.push(format!("{exts} files"));
    }
    if !matchers.kind.is_empty() {
        let kinds = matchers
            .kind
            .iter()
            .map(|kind| kind_plural(*kind))
            .collect::<Vec<_>>()
            .join(" or ");
        parts.push(kinds);
    }
    if let Some(contains) = &matchers.name_contains {
        parts.push(format!("name contains \"{contains}\""));
    }
    if let Some(regex) = &matchers.name_regex {
        parts.push(format!("name matches /{regex}/"));
    }
    if let Some(glob) = &matchers.name_glob {
        parts.push(format!("name matches \"{glob}\""));
    }
    match (matchers.size_min, matchers.size_max) {
        (Some(min), Some(max)) => {
            parts.push(format!("size {} to {}", format_size(min), format_size(max)))
        }
        (Some(min), None) => parts.push(format!("at least {}", format_size(min))),
        (None, Some(max)) => parts.push(format!("at most {}", format_size(max))),
        (None, None) => {}
    }
    if parts.is_empty() {
        "Any file".to_owned()
    } else {
        parts.join(" · ")
    }
}

fn preview_match_count(draft: &RuleDraft, home: &Path, inbox: &[InboxItem]) -> Option<usize> {
    let rule = Rule {
        id: 0,
        name: if draft.name.is_empty() {
            "Rule".to_owned()
        } else {
            draft.name.clone()
        },
        enabled: true,
        destination: draft.destination.clone(),
        filename: draft.filename.clone(),
        matchers: draft.matchers.clone(),
    };
    let rules = RuleSet::from_rules(&[rule]).ok()?;
    let context = TemplateContext {
        home,
        year: 2026,
        month: 1,
        day: 1,
    };
    let count = inbox
        .iter()
        .filter(|item| {
            rules
                .evaluate(
                    &RuleInput {
                        name: &item.name,
                        ext: &item.ext,
                        kind: item.kind,
                        size_bytes: item.size_bytes,
                    },
                    &context,
                )
                .is_some()
        })
        .count();
    Some(count)
}

impl DriftApp {
    pub fn new(
        backend: Backend,
        changes: Receiver<Change>,
        mut native: NativeRuntime,
        ctx: egui::Context,
        show_at_start: bool,
        initial_action: Option<NotifyAction>,
        update_exit: UpdateExitHandle,
    ) -> Self {
        theme::install_fonts(&ctx);
        native.start_event_pump(ctx.clone());
        let initial_status = backend.status();
        native.set_paused(initial_status.paused);
        native.set_status(&initial_status);
        let (update_tx, update_rx) = mpsc::channel();
        let mut app = Self {
            status: initial_status,
            palette: theme::palette(false, None),
            accent_cache: None,
            seen_inbox_ids: HashSet::new(),
            pending_toast_ids: Vec::new(),
            toast_batch_ready_at: None,
            pending_actions: initial_action.into_iter().collect(),
            pending_choose_item: None,
            notification_status: notify::system_status(),
            notification_status_checked_at: Some(Instant::now()),
            backend,
            changes,
            native,
            inbox: Vec::new(),
            folders: Vec::new(),
            rules: RulesState {
                rules: Vec::new(),
                error: None,
            },
            rule_editor: None,
            confirm_delete_rule: None,
            history: Vec::new(),
            loaded: false,
            view: View::Inbox,
            selected: 0,
            notice: None,
            undo: Vec::new(),
            was_visible: show_at_start,
            pending_refocus: false,
            quit_requested: false,
            update_state: UpdateState::Idle,
            update_tx,
            update_rx,
            pending_update: None,
            ready_bytes: None,
            confirm_update_install: false,
            update_banner_dismissed: false,
            next_auto_check_at: updates::automatic_checks_supported()
                .then(|| Instant::now() + AUTO_CHECK_STARTUP_DELAY),
            update_exit,
        };
        app.refresh_all();
        if !show_at_start
            && app
                .pending_actions
                .iter()
                .any(|action| action.opens_window())
        {
            app.was_visible = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        }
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

    fn refresh_changed(&mut self, change: Change, ctx: &egui::Context) {
        self.backend.accept_change(change.clone());
        if let Some(inbox) = change.inbox {
            let fresh: Vec<i64> = inbox
                .iter()
                .filter(|item| !self.seen_inbox_ids.contains(&item.id))
                .map(|item| item.id)
                .collect();
            if !fresh.is_empty() {
                self.queue_arrivals(ctx, &fresh);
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

    /// True when the user is not looking at Drift right now. A hidden window
    /// always counts as away, even if egui still reports a stale focus flag.
    fn should_alert(&self, ctx: &egui::Context) -> bool {
        if !self.was_visible {
            return true;
        }
        let (focused, minimized) = ctx.input(|input| {
            let viewport = input.viewport();
            (
                viewport.focused == Some(true),
                viewport.minimized == Some(true),
            )
        });
        !focused || minimized
    }

    /// Queues genuinely new arrivals for one debounced notification batch.
    /// Arrivals while the window is visibly focused are already on screen, so
    /// they are not turned into stale toasts later.
    fn queue_arrivals(&mut self, ctx: &egui::Context, fresh: &[i64]) {
        if !self.backend.notifications() || !self.should_alert(ctx) {
            return;
        }
        for id in fresh {
            if !self.pending_toast_ids.contains(id) {
                self.pending_toast_ids.push(*id);
            }
        }
        if !self.pending_toast_ids.is_empty() && self.toast_batch_ready_at.is_none() {
            self.toast_batch_ready_at = Some(Instant::now() + Duration::from_millis(700));
        }
    }

    fn clear_queued_toasts(&mut self) {
        self.pending_toast_ids.clear();
        self.toast_batch_ready_at = None;
    }

    fn send_toast(&self, toast: Toast) {
        if self.backend.notifications() {
            notify::show(toast, self.native.sender.clone());
        }
    }

    /// Flushes the debounced batch once the user is away and the collection
    /// window has passed. Nothing is dropped except batches the user came back
    /// to review in the window.
    fn maybe_notify(&mut self, ctx: &egui::Context) {
        if !self.backend.notifications() {
            self.clear_queued_toasts();
            return;
        }
        if self.was_visible && !self.should_alert(ctx) {
            self.clear_queued_toasts();
            return;
        }
        let Some(ready_at) = self.toast_batch_ready_at else {
            return;
        };
        if Instant::now() < ready_at {
            return;
        }
        let ids = std::mem::take(&mut self.pending_toast_ids);
        self.toast_batch_ready_at = None;
        let items: Vec<InboxItem> = self
            .inbox
            .iter()
            .filter(|item| ids.contains(&item.id))
            .cloned()
            .collect();
        for toast in notify::build_arrival_toasts(&items) {
            self.send_toast(toast);
        }
    }

    fn resolved_palette(&mut self, ctx: &egui::Context) -> Palette {
        let dark = match self.backend.theme() {
            Some(ThemeMode::Dark) => true,
            Some(ThemeMode::Light) => false,
            None => ctx.system_theme() == Some(egui::Theme::Dark),
        };
        let accent = if self.backend.system_accent() {
            let fresh = self
                .accent_cache
                .is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(1));
            if !fresh {
                let accent = crate::accent::system_accent();
                self.accent_cache = Some((Instant::now(), accent));
            }
            self.accent_cache.and_then(|(_, accent)| accent)
        } else {
            None
        };
        // The raw desktop accent is only an input: `theme::palette` derives
        // contrast-safe text, edges, fills and foregrounds for either mode.
        theme::palette(dark, accent)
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
        self.show_item(ctx, None);
    }

    /// Shows Drift on the Inbox, optionally selecting one file by id.
    fn show_item(&mut self, ctx: &egui::Context, item_id: Option<i64>) {
        self.refresh_all();
        self.clear_queued_toasts();
        self.view = View::Inbox;
        self.notice = None;
        self.selected = match item_id {
            Some(id) => match self.inbox.iter().position(|item| item.id == id) {
                Some(index) => index,
                None => {
                    self.notice = Some(Notice {
                        tone: NoticeTone::Info,
                        text: "That file is no longer waiting in the Inbox.".to_owned(),
                        learn_from: None,
                    });
                    0
                }
            },
            None => 0,
        };
        self.clamp_selection();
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
        self.rule_editor = None;
        self.confirm_delete_rule = None;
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
        if let Some(item) = self.selected_item() {
            self.choose_destination_for(item.id);
        }
    }

    fn choose_destination_for(&mut self, item_id: i64) {
        if !self.inbox.iter().any(|item| item.id == item_id) {
            self.set_error("That file is no longer waiting in the Inbox.".to_owned());
            return;
        }
        let Some(destination) = self.pick_folder("Choose a destination folder") else {
            return;
        };
        match self.backend.file_to_folder(item_id, &destination) {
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

    /// Applies an action coming from a notification (Windows protocol URI or a
    /// callback from another platform's notification backend).
    fn handle_notify_action(&mut self, ctx: &egui::Context, action: NotifyAction) {
        tracing::debug!(
            kind = action.kind.as_str(),
            id = action.id,
            "notification action"
        );
        match action.kind {
            NotifyActionKind::Review => {
                if action.id > 0 {
                    self.show_item(ctx, Some(action.id));
                } else {
                    self.show(ctx);
                }
            }
            NotifyActionKind::Choose => {
                self.show_item(ctx, Some(action.id));
                if self.inbox.iter().any(|item| item.id == action.id) {
                    self.pending_choose_item = Some(action.id);
                }
            }
            NotifyActionKind::File => self.notify_file_item(action.id),
            NotifyActionKind::Trash => self.notify_trash_item(action.id),
            NotifyActionKind::Ignore => self.notify_ignore_item(action.id),
            NotifyActionKind::Open => self.notify_open_item(action.id, false),
            NotifyActionKind::Reveal => self.notify_open_item(action.id, true),
            NotifyActionKind::Undo => self.notify_undo(action.id),
        }
    }

    fn notify_file_item(&mut self, item_id: i64) {
        match self.backend.approve_file(item_id) {
            Ok(filed) => {
                self.undo.push(UndoEntry {
                    operation_id: filed.operation_id,
                    name: filed.original_name.clone(),
                    kind: "move",
                });
                if self.was_visible {
                    let message = filed_message(&filed, &filed.target_name);
                    self.success(message, None);
                }
                self.refresh_all();
                let toast = notify::filed_toast(&filed, &filed.target_name);
                self.send_toast(toast);
            }
            Err(error) => {
                if self.was_visible {
                    self.set_error(error.clone());
                }
                self.refresh_all();
                self.send_toast(notify::error_toast("Could not file the file", error));
            }
        }
    }

    fn notify_trash_item(&mut self, item_id: i64) {
        match self.backend.trash_file(item_id) {
            Ok(trashed) => {
                let toast = notify::trashed_toast(&trashed);
                self.remember_trash(trashed);
                self.refresh_all();
                self.send_toast(toast);
            }
            Err(error) => {
                if self.was_visible {
                    self.set_error(error.clone());
                }
                self.refresh_all();
                self.send_toast(notify::error_toast(
                    "Could not move the file to Trash",
                    error,
                ));
            }
        }
    }

    fn notify_ignore_item(&mut self, item_id: i64) {
        let name = self
            .inbox
            .iter()
            .find(|item| item.id == item_id)
            .map(|item| item.name.clone());
        match self.backend.ignore_file(item_id) {
            Ok(()) => {
                if self.was_visible {
                    self.info(format!(
                        "Ignored “{}”. The file stays where it is.",
                        name.as_deref().unwrap_or("file")
                    ));
                }
                self.refresh_all();
            }
            Err(error) => {
                if self.was_visible {
                    self.set_error(error.clone());
                }
                self.refresh_all();
                self.send_toast(notify::error_toast("Could not ignore the file", error));
            }
        }
    }

    fn notify_open_item(&mut self, item_id: i64, reveal: bool) {
        let result = self.backend.file_path(item_id).and_then(|path| {
            if reveal {
                self.backend.reveal_path(&path)
            } else {
                self.backend.open_path(&path)
            }
        });
        if let Err(error) = result {
            if self.was_visible {
                self.set_error(error.clone());
            }
            self.refresh_all();
            let title = if reveal {
                "Could not reveal the file"
            } else {
                "Could not open the file"
            };
            self.send_toast(notify::error_toast(title, error));
        }
    }

    fn notify_undo(&mut self, operation_id: i64) {
        match self.backend.undo_operation(operation_id) {
            Ok(()) => {
                self.undo.retain(|entry| entry.operation_id != operation_id);
                self.refresh_all();
                let name = self
                    .history
                    .iter()
                    .find(|entry| entry.id == operation_id)
                    .map(|entry| entry.file_name.clone())
                    .unwrap_or_else(|| "file".to_owned());
                if self.was_visible {
                    self.success(format!("Restored “{name}”."), None);
                }
                self.send_toast(notify::restored_toast(&name));
            }
            Err(error) => {
                if self.was_visible {
                    self.set_error(error.clone());
                }
                self.refresh_all();
                self.send_toast(notify::error_toast("Could not undo", error));
            }
        }
    }

    fn handle_keys(&mut self, ctx: &egui::Context) {
        if self.rule_editor.is_some() {
            if ctx.input(|input| input.key_pressed(Key::Escape)) {
                self.rule_editor = None;
            }
            return;
        }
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
            if self.confirm_delete_rule.take().is_some() {
                return;
            }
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
        let palette = self.palette;
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("Drift")
                    .font(theme::semibold(22.0))
                    .color(palette.ink),
            );
            ui.add_space(2.0);
            ui.label(
                RichText::new("File inbox")
                    .font(theme::regular(13.5))
                    .color(palette.muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let pause_label = if self.status.paused {
                    "Resume"
                } else {
                    "Pause"
                };
                let pause_description = if self.status.paused {
                    "Resume watching folders"
                } else {
                    "Pause watching folders"
                };
                if plain_button(ui, pause_label, pause_description).clicked() {
                    let _ = self.native.sender.send(AppEvent::TogglePause);
                }

                let (label, fill, stroke, text_color, tip) = if self.status.paused {
                    (
                        "Paused",
                        palette.pale_amber,
                        palette.amber,
                        palette.amber,
                        "Folder watching is paused.",
                    )
                } else if !self.status.hotkey_registered {
                    (
                        "No hotkey",
                        palette.pale_rose,
                        palette.rose,
                        palette.rose,
                        self.status
                            .hotkey_hint
                            .as_deref()
                            .unwrap_or("The global shortcut could not be registered."),
                    )
                } else if self.status.inbox_count > 0 {
                    (
                        "To review",
                        palette.pale_blue,
                        palette.blue,
                        palette.blue,
                        "New files are waiting in the Inbox.",
                    )
                } else if self.status.watched_folder_count == 0 {
                    (
                        "No folders",
                        palette.faint,
                        palette.line,
                        palette.muted,
                        "Add a folder for Drift to watch.",
                    )
                } else {
                    (
                        "Watching",
                        palette.pale_sage,
                        palette.sage,
                        palette.sage,
                        "Drift is watching your selected folders.",
                    )
                };
                badge(ui, fill, stroke, text_color, label).on_hover_text(tip);
            });
        });
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            for (view, title, key, count) in [
                (View::Inbox, "Inbox", "1", Some(self.inbox.len())),
                (View::Folders, "Folders", "2", Some(self.folders.len())),
                (
                    View::Rules,
                    "Rules",
                    "3",
                    self.loaded.then_some(self.rules.rules.len()),
                ),
                (View::History, "History", "4", None),
            ] {
                let label = match count {
                    Some(count) => format!("{title}  {count}"),
                    None => title.to_owned(),
                };
                let hint = format!("{title} view · press {key}");
                let access = format!("{title} view. Press {key} to open.");
                if nav_tab(ui, &palette, &label, self.view == view, &hint, &access).clicked() {
                    self.set_view(view);
                }
            }
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if nav_tab(
                    ui,
                    &palette,
                    "Settings",
                    self.view == View::Settings,
                    "Settings · press 5",
                    "Settings view. Press 5 to open.",
                )
                .clicked()
                {
                    self.set_view(View::Settings);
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
        let palette = self.palette;
        let (color, fill, label) = match tone {
            NoticeTone::Info => (palette.blue, palette.pale_blue, "Info"),
            NoticeTone::Success => (palette.sage, palette.pale_sage, "Done"),
            NoticeTone::Error => (palette.rose, palette.pale_rose, "Error"),
        };
        let mut learn_clicked = false;
        let mut dismiss_clicked = false;
        egui::Frame::new()
            .fill(fill)
            .stroke(Stroke::new(1.5, color))
            .corner_radius(8)
            .inner_margin(12)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(
                        RichText::new(label)
                            .font(theme::semibold(14.0))
                            .color(color),
                    );
                    ui.label(
                        RichText::new(&text)
                            .font(theme::regular(14.0))
                            .color(palette.ink),
                    );
                    if learn_from.is_some()
                        && plain_button(ui, "Always", "Create a rule for similar files").clicked()
                    {
                        learn_clicked = true;
                    }
                    if plain_button(ui, "Dismiss", "Close this message").clicked() {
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
        let palette = self.palette;
        if !self.loaded {
            ui.centered_and_justified(|ui| {
                ui.label(
                    RichText::new("Starting Drift…")
                        .font(theme::regular(15.0))
                        .color(palette.muted),
                );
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
        page_heading(ui, &palette, "Inbox", &subtitle);
        ui.add_space(12.0);

        if self.inbox.is_empty() {
            let (title, body) = if self.folders.is_empty() {
                (
                    "No folders yet",
                    "Add a folder to start watching for new files.",
                )
            } else if self.folders.iter().all(|folder| folder.missing) {
                ("Folder not found", "Check your watched folders.")
            } else {
                ("Inbox is clear", "New files will appear here.")
            };
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.add_space(22.0);
                    ui.label(
                        RichText::new(title)
                            .font(theme::semibold(24.0))
                            .color(palette.ink),
                    );
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(body)
                            .font(theme::regular(15.0))
                            .color(palette.muted),
                    );
                    ui.add_space(16.0);
                    if self.folders.is_empty() {
                        if primary_button(
                            ui,
                            &palette,
                            "Add folder…",
                            "",
                            "Choose a folder for Drift to watch",
                        )
                        .clicked()
                        {
                            self.add_folder();
                        }
                    } else if self.folders.iter().all(|folder| folder.missing)
                        && plain_button(ui, "Open Folders", "Review watched folders").clicked()
                    {
                        self.set_view(View::Folders);
                    }
                });
            return;
        }

        ui.horizontal(|ui| {
            ui.label(
                RichText::new("FILE")
                    .font(theme::mono(12.5))
                    .color(palette.muted),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(
                    RichText::new("SIZE")
                        .font(theme::mono(12.5))
                        .color(palette.muted),
                );
            });
        });
        ui.add_space(2.0);
        ui.separator();

        // Reserve the action bar below the list so a full-height scroll area
        // can never push the primary controls outside the content panel.
        let list_height = (ui.available_height() - 54.0).max(40.0);
        egui::ScrollArea::vertical()
            .max_height(list_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (index, item) in self.inbox.clone().iter().enumerate() {
                    let selected = self.selected == index;
                    let row = egui::Frame::new()
                        .fill(if selected {
                            palette.selected
                        } else {
                            palette.faint
                        })
                        .stroke(Stroke::new(
                            if selected { 2.0 } else { 1.0 },
                            if selected {
                                palette.accent_edge
                            } else {
                                palette.line
                            },
                        ))
                        .corner_radius(8)
                        .inner_margin(10)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(kind_mark(item))
                                        .font(theme::mono(12.5))
                                        .color(palette.accent_text),
                                );
                                let name = ui.add(
                                    egui::Label::new(
                                        RichText::new(&item.name)
                                            .font(if selected {
                                                theme::semibold(15.5)
                                            } else {
                                                theme::medium(15.0)
                                            })
                                            .color(palette.ink),
                                    )
                                    .sense(Sense::click()),
                                );
                                name.widget_info(|| {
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
                                if name.hovered() {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if name.clicked() {
                                    self.selected = index;
                                    name.surrender_focus();
                                }
                                name.on_hover_text(format!(
                                    "Select file. Full path: {}",
                                    item.path
                                ));
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    ui.label(
                                        RichText::new(format_bytes(item.size_bytes))
                                            .font(theme::mono(13.0))
                                            .color(palette.muted),
                                    )
                                    .on_hover_text("File size");
                                });
                            });
                            ui.add_space(2.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(format!(
                                        "{} · {} · {}",
                                        item.folder_name,
                                        file_caption(item),
                                        relative_time(item.detected_at_ms)
                                    ))
                                    .font(theme::mono(12.5))
                                    .color(palette.muted),
                                );
                                if let Some(duplicate) = &item.duplicate {
                                    badge(
                                        ui,
                                        palette.pale_blue,
                                        palette.blue,
                                        palette.blue,
                                        &format!("Duplicate of {}", duplicate.of_name),
                                    )
                                    .on_hover_text(format!(
                                        "Same file contents as {} at {}",
                                        duplicate.of_name, duplicate.of_path
                                    ));
                                }
                            });
                            ui.add_space(3.0);
                            if let Some(suggestion) = &item.suggestion {
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(
                                        RichText::new("→")
                                            .font(theme::semibold(15.0))
                                            .color(palette.accent_text),
                                    );
                                    ui.label(
                                        RichText::new(&suggestion.destination_display)
                                            .font(theme::mono(13.5))
                                            .color(palette.ink),
                                    );
                                    ui.label(
                                        RichText::new(format!("via {}", suggestion.rule_name))
                                            .font(theme::regular(13.0))
                                            .color(palette.muted),
                                    );
                                    if suggestion.renamed {
                                        ui.label(
                                            RichText::new(format!(
                                                "renamed to {}",
                                                suggestion.suggested_name
                                            ))
                                            .font(theme::regular(13.0))
                                            .color(palette.muted),
                                        );
                                    }
                                });
                            } else {
                                ui.horizontal_wrapped(|ui| {
                                    badge(
                                        ui,
                                        palette.pale_amber,
                                        palette.amber,
                                        palette.amber,
                                        "No matching rule",
                                    )
                                    .on_hover_text("Choose a destination folder or add a rule.");
                                    ui.label(
                                        RichText::new("Press E to choose a folder")
                                            .font(theme::regular(13.0))
                                            .color(palette.muted),
                                    );
                                });
                            }
                        });
                    if selected {
                        let rect = row.response.rect;
                        ui.painter().rect_filled(
                            egui::Rect::from_min_size(
                                egui::pos2(rect.min.x + 1.0, rect.min.y + 10.0),
                                egui::vec2(4.0, (rect.height() - 20.0).max(0.0)),
                            ),
                            CornerRadius::same(2),
                            palette.accent_edge,
                        );
                    }
                    ui.add_space(8.0);
                }
            });

        ui.separator();
        ui.add_space(2.0);
        ui.horizontal_wrapped(|ui| {
            if primary_button(
                ui,
                &palette,
                "File",
                "Enter",
                "File using the suggested folder",
            )
            .clicked()
            {
                self.approve_selected();
            }
            if action_button(ui, "Choose", "E", "Choose a destination folder").clicked() {
                self.choose_destination();
            }
            if trash_button(
                ui,
                &palette,
                "Trash",
                "Del",
                "Move this file to the system Trash",
            )
            .clicked()
            {
                self.trash_selected();
            }
            if action_button(
                ui,
                "Ignore",
                "I",
                "Remove from the inbox without moving the file",
            )
            .clicked()
            {
                self.ignore_selected();
            }
            if action_button(ui, "Open", "O", "Open with the default application").clicked() {
                self.open_selected(false);
            }
            if action_button(ui, "Reveal", "R", "Show in the file manager").clicked() {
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
        let palette = self.palette;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                page_heading(ui, &palette, "Watched folders", "");
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if primary_button(
                    ui,
                    &palette,
                    "Add folder…",
                    "",
                    "Choose a folder for Drift to watch",
                )
                .clicked()
                {
                    self.add_folder();
                }
            });
        });
        ui.add_space(12.0);

        let scroll_height = ui.available_height().max(100.0);
        egui::ScrollArea::vertical()
            .max_height(scroll_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.folders.is_empty() {
                    ui.label(
                        RichText::new("No folders yet.")
                            .font(theme::regular(14.5))
                            .color(palette.muted),
                    );
                }
                for (index, folder) in self.folders.clone().iter().enumerate() {
                    egui::Frame::new()
                        .fill(palette.faint)
                        .stroke(Stroke::new(1.0, palette.line))
                        .corner_radius(8)
                        .inner_margin(12)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(format!("{:02}", index + 1))
                                        .font(theme::mono(13.0))
                                        .color(palette.accent_text),
                                );
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(&folder.name)
                                            .font(theme::semibold(15.0))
                                            .color(palette.ink),
                                    );
                                    ui.label(
                                        RichText::new(&folder.path)
                                            .font(theme::mono(12.5))
                                            .color(palette.muted),
                                    );
                                    if folder.missing {
                                        badge(
                                            ui,
                                            palette.pale_amber,
                                            palette.amber,
                                            palette.amber,
                                            "Folder not found",
                                        );
                                    }
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if plain_button(
                                        ui,
                                        "Remove",
                                        &format!("Stop watching {}", folder.name),
                                    )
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
                    ui.add_space(8.0);
                }
            });
    }

    fn draw_rules(&mut self, ui: &mut egui::Ui) {
        if self.rule_editor.is_some() {
            self.draw_rule_editor(ui);
        } else {
            self.draw_rules_list(ui);
        }
    }

    fn start_new_rule(&mut self) {
        self.confirm_delete_rule = None;
        self.rule_editor = Some(RuleEditor::new());
    }

    fn start_edit_rule(&mut self, rule: &Rule) {
        let home = drift_platform::home_dir().unwrap_or_default();
        self.confirm_delete_rule = None;
        self.rule_editor = Some(RuleEditor::from_rule(rule, &home));
    }

    fn draw_rules_list(&mut self, ui: &mut egui::Ui) {
        let palette = self.palette;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                page_heading(ui, &palette, "Rules", "");
                ui.add_space(2.0);
                ui.label(
                    RichText::new("Checked from top to bottom - the first matching rule wins.")
                        .font(theme::regular(13.5))
                        .color(palette.muted),
                );
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if primary_button(
                    ui,
                    &palette,
                    "New rule",
                    "",
                    "Create a rule for incoming files",
                )
                .clicked()
                {
                    self.start_new_rule();
                }
            });
        });
        ui.add_space(12.0);

        let scroll_height = ui.available_height().max(100.0);
        egui::ScrollArea::vertical()
            .max_height(scroll_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if let Some(error) = &self.rules.error {
                    egui::Frame::new()
                        .fill(palette.pale_amber)
                        .stroke(Stroke::new(1.5, palette.amber))
                        .inner_margin(12)
                        .corner_radius(8)
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("Rules warning")
                                    .font(theme::semibold(15.0))
                                    .color(palette.amber),
                            );
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(error)
                                    .font(theme::regular(14.0))
                                    .color(palette.ink),
                            );
                        });
                    ui.add_space(10.0);
                }
                if self.rules.rules.is_empty() {
                    egui::Frame::new()
                        .fill(palette.faint)
                        .stroke(Stroke::new(1.0, palette.line))
                        .corner_radius(8)
                        .inner_margin(20)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("No rules yet")
                                        .font(theme::semibold(18.0))
                                        .color(palette.ink),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(
                                        "Add a rule and Drift will suggest where matching files should go. Nothing moves without your approval.",
                                    )
                                    .font(theme::regular(14.0))
                                    .color(palette.muted),
                                );
                                ui.add_space(12.0);
                                if primary_button(
                                    ui,
                                    &palette,
                                    "Add rule",
                                    "",
                                    "Create your first rule",
                                )
                                .clicked()
                                {
                                    self.start_new_rule();
                                }
                            });
                        });
                    return;
                }

                let rule_count = self.rules.rules.len();
                for (index, rule) in self.rules.rules.clone().into_iter().enumerate() {
                    let disabled = !rule.enabled;
                    let title_color = if disabled {
                        palette.muted
                    } else {
                        palette.ink
                    };
                    egui::Frame::new()
                        .fill(palette.faint)
                        .stroke(Stroke::new(1.0, palette.line))
                        .corner_radius(8)
                        .inner_margin(12)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.add_space(2.0);
                                    if switch(
                                        ui,
                                        &palette,
                                        rule.enabled,
                                        &format!("Rule {} enabled", rule.name),
                                    )
                                    .on_hover_text(if rule.enabled {
                                        "Enabled - click to pause this rule"
                                    } else {
                                        "Paused - click to enable this rule"
                                    })
                                    .clicked()
                                    {
                                        if let Err(error) =
                                            self.backend.set_rule_enabled(rule.id, !rule.enabled)
                                        {
                                            self.set_error(error);
                                        } else {
                                            self.refresh_all();
                                        }
                                    }
                                    ui.label(
                                        RichText::new(if rule.enabled {
                                            "Enabled"
                                        } else {
                                            "Paused"
                                        })
                                        .font(theme::regular(12.0))
                                        .color(palette.muted),
                                    );
                                });
                                let controls_width = 270.0_f32;
                                let content_width =
                                    (ui.available_width() - controls_width - 10.0).max(140.0);
                                ui.allocate_ui_with_layout(
                                    Vec2::new(content_width, 0.0),
                                    Layout::top_down(Align::Min),
                                    |ui| {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(format!("{}", index + 1))
                                                    .font(theme::mono(13.0))
                                                    .color(palette.accent_text),
                                            );
                                            ui.label(
                                                RichText::new(&rule.name)
                                                    .font(theme::semibold(15.5))
                                                    .color(title_color),
                                            );
                                            if disabled {
                                                badge(
                                                    ui,
                                                    palette.pale_amber,
                                                    palette.amber,
                                                    palette.amber,
                                                    "Paused",
                                                );
                                            }
                                        });
                                        ui.label(
                                            RichText::new(describe_matchers(&rule.matchers))
                                                .font(theme::regular(13.5))
                                                .color(palette.muted),
                                        );
                                        ui.add_space(2.0);
                                        ui.label(
                                            RichText::new(format!(
                                                "-> {}",
                                                friendly_destination(&rule.destination)
                                            ))
                                            .font(theme::mono(13.0))
                                            .color(if disabled {
                                                palette.muted
                                            } else {
                                                palette.ink
                                            }),
                                        );
                                        if let Some(filename) = &rule.filename {
                                            ui.label(
                                                RichText::new(format!("Renames to: {filename}"))
                                                    .font(theme::regular(13.0))
                                                    .color(palette.muted),
                                            );
                                        }
                                    },
                                );
                                ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                                    if plain_button(
                                        ui,
                                        "Delete",
                                        &format!("Delete rule {}", rule.name),
                                    )
                                    .clicked()
                                    {
                                        self.confirm_delete_rule = Some(rule.id);
                                    }
                                    if plain_button(
                                        ui,
                                        "Edit",
                                        &format!("Edit rule {}", rule.name),
                                    )
                                    .clicked()
                                    {
                                        self.start_edit_rule(&rule);
                                    }
                                    ui.add_enabled_ui(index + 1 < rule_count, |ui| {
                                        if plain_button(
                                            ui,
                                            "Down",
                                            "Move this rule later in the list",
                                        )
                                        .clicked()
                                        {
                                            if let Err(error) = self.backend.move_rule(rule.id, 1)
                                            {
                                                self.set_error(error);
                                            } else {
                                                self.refresh_all();
                                            }
                                        }
                                    });
                                    ui.add_enabled_ui(index > 0, |ui| {
                                        if plain_button(
                                            ui,
                                            "Up",
                                            "Move this rule earlier in the list",
                                        )
                                        .clicked()
                                        {
                                            if let Err(error) = self.backend.move_rule(rule.id, -1)
                                            {
                                                self.set_error(error);
                                            } else {
                                                self.refresh_all();
                                            }
                                        }
                                    });
                                });
                            });
                            if self.confirm_delete_rule == Some(rule.id) {
                                ui.add_space(8.0);
                                egui::Frame::new()
                                    .fill(palette.pale_rose)
                                    .stroke(Stroke::new(1.5, palette.rose))
                                    .corner_radius(6)
                                    .inner_margin(10)
                                    .show(ui, |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                RichText::new(format!(
                                                    "Delete \"{}\"?",
                                                    rule.name
                                                ))
                                                .font(theme::semibold(14.0))
                                                .color(palette.rose),
                                            );
                                            ui.label(
                                                RichText::new(
                                                    "Existing files will not be moved.",
                                                )
                                                .font(theme::regular(13.5))
                                                .color(palette.ink),
                                            );
                                        });
                                        ui.add_space(4.0);
                                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                            if plain_button(
                                                ui,
                                                "Delete rule",
                                                "Confirm deleting this rule",
                                            )
                                            .clicked()
                                            {
                                                match self.backend.delete_rule(rule.id) {
                                                    Ok(()) => {
                                                        self.confirm_delete_rule = None;
                                                        self.info(format!(
                                                            "Deleted rule \"{}\".",
                                                            rule.name
                                                        ));
                                                        self.refresh_all();
                                                    }
                                                    Err(error) => self.set_error(error),
                                                }
                                            }
                                            if plain_button(ui, "Cancel", "Keep this rule")
                                                .clicked()
                                            {
                                                self.confirm_delete_rule = None;
                                            }
                                        });
                                    });
                            }
                        });
                    ui.add_space(8.0);
                }
            });
    }

    fn draw_rule_editor(&mut self, ui: &mut egui::Ui) {
        let Some(mut editor) = self.rule_editor.take() else {
            return;
        };
        let palette = self.palette;
        let home = drift_platform::home_dir().unwrap_or_default();
        let editing = editor.id.is_some();
        let mut action = RuleEditorAction::None;
        let mut dirty = false;

        page_heading(
            ui,
            &palette,
            if editing { "Edit rule" } else { "New rule" },
            "",
        );
        ui.add_space(2.0);
        ui.label(
            RichText::new(
                "Rules are checked from top to bottom. Leave the name blank to generate one.",
            )
            .font(theme::regular(13.5))
            .color(palette.muted),
        );
        ui.add_space(10.0);

        let scroll_height = (ui.available_height() - 54.0).max(120.0);
        egui::ScrollArea::vertical()
            .max_height(scroll_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                field_label(ui, &palette, "Name");
                let name_resp = rule_text_field(
                    ui,
                    &palette,
                    &mut editor.name,
                    "Automatic (from the destination or conditions)",
                    ui.available_width(),
                );
                dirty |= name_resp.changed();
                ui.label(
                    RichText::new("Optional. Must be unique; a number is added if needed.")
                        .font(theme::regular(12.5))
                        .color(palette.muted),
                );
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if switch(ui, &palette, editor.enabled, "Rule enabled").clicked() {
                        editor.enabled = !editor.enabled;
                        dirty = true;
                    }
                    ui.label(
                        RichText::new(if editor.enabled { "Enabled" } else { "Paused" })
                            .font(theme::medium(14.0))
                            .color(palette.ink),
                    );
                });
                ui.add_space(10.0);

                field_label(ui, &palette, "File type");
                ui.horizontal(|ui| {
                    if segment_button(
                        ui,
                        &palette,
                        "Any",
                        editor.file_type == RuleFileType::Any,
                        "Match any file type",
                    )
                    .clicked()
                    {
                        editor.file_type = RuleFileType::Any;
                        dirty = true;
                    }
                    if segment_button(
                        ui,
                        &palette,
                        "Kinds",
                        editor.file_type == RuleFileType::Kind,
                        "Match broad file kinds",
                    )
                    .clicked()
                    {
                        editor.file_type = RuleFileType::Kind;
                        dirty = true;
                    }
                    if segment_button(
                        ui,
                        &palette,
                        "Extensions",
                        editor.file_type == RuleFileType::Extensions,
                        "Match specific file extensions",
                    )
                    .clicked()
                    {
                        editor.file_type = RuleFileType::Extensions;
                        dirty = true;
                    }
                });
                match editor.file_type {
                    RuleFileType::Any => {
                        ui.label(
                            RichText::new(
                                "Matches any file type. Narrow it with a name or advanced condition.",
                            )
                            .font(theme::regular(12.5))
                            .color(palette.muted),
                        );
                    }
                    RuleFileType::Kind => {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            for kind in [
                                FileKind::Image,
                                FileKind::Document,
                                FileKind::Archive,
                                FileKind::Installer,
                                FileKind::Audio,
                                FileKind::Video,
                                FileKind::Code,
                                FileKind::Other,
                            ] {
                                let selected = editor.kinds.contains(&kind);
                                let label = match kind {
                                    FileKind::Other => "Other",
                                    other => file_kind(&other),
                                };
                                if segment_button(
                                    ui,
                                    &palette,
                                    label,
                                    selected,
                                    &format!("Match {}", kind_plural(kind)),
                                )
                                .clicked()
                                {
                                    if selected {
                                        editor.kinds.retain(|k| *k != kind);
                                    } else {
                                        editor.kinds.push(kind);
                                    }
                                    dirty = true;
                                }
                            }
                        });
                    }
                    RuleFileType::Extensions => {
                        ui.add_space(4.0);
                        let resp = rule_text_field(
                            ui,
                            &palette,
                            &mut editor.extensions,
                            "pdf, docx, txt",
                            ui.available_width(),
                        );
                        dirty |= resp.changed();
                        ui.label(
                            RichText::new(
                                "Separate extensions with commas or spaces. Case does not matter.",
                            )
                            .font(theme::regular(12.5))
                            .color(palette.muted),
                        );
                    }
                }
                if editor.show_errors
                    && let Some(problem) = editor.file_type_problem()
                {
                    field_error(ui, &palette, problem);
                }
                ui.add_space(10.0);

                field_label(ui, &palette, "Name contains");
                let contains_resp = rule_text_field(
                    ui,
                    &palette,
                    &mut editor.name_contains,
                    "Optional - part of the filename, e.g. invoice",
                    ui.available_width(),
                );
                dirty |= contains_resp.changed();
                ui.label(
                    RichText::new(
                        "Simple text match on the whole filename; ignores capitalization.",
                    )
                    .font(theme::regular(12.5))
                    .color(palette.muted),
                );
                ui.add_space(10.0);

                field_label(ui, &palette, "Save files to");
                if editor.custom_destination {
                    egui::Frame::new()
                        .fill(palette.faint)
                        .stroke(Stroke::new(1.0, palette.control_border))
                        .corner_radius(6)
                        .inner_margin(Margin::symmetric(8, 7))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.label(
                                RichText::new(
                                    "Custom destination template (edit in Advanced options)",
                                )
                                .font(theme::regular(13.5))
                                .color(palette.muted),
                            );
                        });
                } else {
                    let folder_text = if editor.destination_folder.is_empty() {
                        "No folder chosen".to_owned()
                    } else {
                        editor.destination_folder.clone()
                    };
                    egui::Frame::new()
                        .fill(palette.faint)
                        .stroke(Stroke::new(1.0, palette.control_border))
                        .corner_radius(6)
                        .inner_margin(Margin::symmetric(8, 7))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            let color = if editor.destination_folder.is_empty() {
                                palette.muted
                            } else {
                                palette.ink
                            };
                            ui.label(
                                RichText::new(folder_text)
                                    .font(theme::regular(13.5))
                                    .color(color),
                            );
                        });
                }
                ui.horizontal(|ui| {
                    if plain_button(ui, "Choose folder...", "Pick the destination folder").clicked()
                        && let Some(path) = self.pick_folder("Choose a destination folder")
                    {
                        editor.destination_folder = path.display().to_string();
                        editor.custom_destination = false;
                        editor.raw_destination = encode_folder_destination(
                            &editor.destination_folder,
                            &home,
                            editor.destination_year,
                        );
                        dirty = true;
                    }
                    if !editor.custom_destination {
                        let year_resp = ui.checkbox(
                            &mut editor.destination_year,
                            "Add a year subfolder ({{year}})",
                        );
                        if year_resp.changed() {
                            editor.raw_destination = encode_folder_destination(
                                &editor.destination_folder,
                                &home,
                                editor.destination_year,
                            );
                            dirty = true;
                        }
                    }
                });
                if !editor.custom_destination && !editor.destination_folder.is_empty() {
                    ui.label(
                        RichText::new(format!(
                            "Saved as {}",
                            friendly_destination(&editor.raw_destination)
                        ))
                        .font(theme::mono(12.5))
                        .color(palette.muted),
                    );
                }
                if editor.show_errors
                    && let Some(problem) = editor.destination_problem()
                {
                    field_error(ui, &palette, problem);
                }
                ui.add_space(10.0);

                let adv_label = if editor.show_advanced {
                    "Hide advanced options".to_owned()
                } else {
                    let count = editor.advanced_count();
                    if count > 0 {
                        format!("Show advanced options ({count} set)")
                    } else {
                        "Show advanced options".to_owned()
                    }
                };
                if plain_button(
                    ui,
                    &adv_label,
                    "Regex, glob, size limits, renaming and destination template",
                )
                .clicked()
                {
                    editor.show_advanced = !editor.show_advanced;
                }
                if editor.show_advanced {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(palette.faint)
                        .stroke(Stroke::new(1.0, palette.line))
                        .corner_radius(8)
                        .inner_margin(12)
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("Advanced options")
                                    .font(theme::semibold(14.5))
                                    .color(palette.ink),
                            );
                            ui.add_space(6.0);
                            field_label(ui, &palette, "Name matches regex");
                            let resp = rule_text_field(
                                ui,
                                &palette,
                                &mut editor.name_regex,
                                "e.g. (?i)invoice|receipt",
                                ui.available_width(),
                            );
                            dirty |= resp.changed();
                            ui.add_space(8.0);
                            field_label(ui, &palette, "Name matches glob");
                            let resp = rule_text_field(
                                ui,
                                &palette,
                                &mut editor.name_glob,
                                "e.g. Screen*shot*",
                                ui.available_width(),
                            );
                            dirty |= resp.changed();
                            ui.add_space(8.0);
                            let half = ((ui.available_width() - 12.0) / 2.0).max(120.0);
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    field_label(ui, &palette, "Minimum size");
                                    let resp = rule_text_field(
                                        ui,
                                        &palette,
                                        &mut editor.size_min,
                                        "e.g. 500 KB",
                                        half,
                                    );
                                    dirty |= resp.changed();
                                });
                                ui.vertical(|ui| {
                                    field_label(ui, &palette, "Maximum size");
                                    let resp = rule_text_field(
                                        ui,
                                        &palette,
                                        &mut editor.size_max,
                                        "e.g. 2 GB",
                                        half,
                                    );
                                    dirty |= resp.changed();
                                });
                            });
                            ui.label(
                                RichText::new("Sizes use B, KB, MB, GB, or TB.")
                                    .font(theme::regular(12.5))
                                    .color(palette.muted),
                            );
                            ui.add_space(8.0);
                            field_label(ui, &palette, "Rename files (filename template)");
                            let resp = rule_text_field(
                                ui,
                                &palette,
                                &mut editor.filename,
                                "Leave blank to keep the original name",
                                ui.available_width(),
                            );
                            dirty |= resp.changed();
                            ui.label(
                                RichText::new(
                                    "Variables: {{stem}}, {{ext}}, {{rule}}, {{year}}, {{month}}, {{day}}",
                                )
                                .font(theme::mono(12.5))
                                .color(palette.muted),
                            );
                            ui.add_space(8.0);
                            field_label(ui, &palette, "Destination template");
                            let resp = rule_text_field(
                                ui,
                                &palette,
                                &mut editor.raw_destination,
                                "{{home}}/Documents/{{year}}",
                                ui.available_width(),
                            );
                            if resp.changed() {
                                editor.custom_destination = true;
                                dirty = true;
                            }
                            ui.label(
                                RichText::new(
                                    "Use {{home}}, {{year}}, {{month}}, {{day}}. Choosing a folder above switches back to the folder picker.",
                                )
                                .font(theme::regular(12.5))
                                .color(palette.muted),
                            );
                        });
                }
                ui.add_space(10.0);

                match editor.build_draft(&home) {
                    Ok(draft) => {
                        let summary = describe_matchers(&draft.matchers);
                        let destination = friendly_destination(&draft.destination);
                        let count = preview_match_count(&draft, &home, &self.inbox);
                        egui::Frame::new()
                            .fill(palette.pale_blue)
                            .stroke(Stroke::new(1.0, palette.blue))
                            .corner_radius(8)
                            .inner_margin(12)
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.label(
                                    RichText::new("Preview")
                                        .font(theme::semibold(14.0))
                                        .color(palette.blue),
                                );
                                ui.add_space(2.0);
                                let name_line = if draft.name.is_empty() {
                                    "Name: automatic".to_owned()
                                } else {
                                    format!("Name: {}", draft.name)
                                };
                                ui.label(
                                    RichText::new(format!("{name_line} · {summary}"))
                                        .font(theme::regular(13.5))
                                        .color(palette.ink),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "Sends matching files to {destination}"
                                    ))
                                    .font(theme::regular(13.5))
                                    .color(palette.ink),
                                );
                                if let Some(filename) = &draft.filename {
                                    ui.label(
                                        RichText::new(format!(
                                            "Renames files using: {filename}"
                                        ))
                                        .font(theme::regular(13.5))
                                        .color(palette.ink),
                                    );
                                }
                                if let Some(count) = count {
                                    let line = match count {
                                        0 => {
                                            "Matches no files waiting in the Inbox right now."
                                                .to_owned()
                                        }
                                        1 => {
                                            "Matches 1 file waiting in the Inbox right now."
                                                .to_owned()
                                        }
                                        n => format!(
                                            "Matches {n} files waiting in the Inbox right now."
                                        ),
                                    };
                                    ui.label(
                                        RichText::new(line)
                                            .font(theme::medium(13.5))
                                            .color(palette.blue),
                                    );
                                }
                            });
                    }
                    Err(message) => {
                        if editor.show_errors {
                            egui::Frame::new()
                                .fill(palette.pale_rose)
                                .stroke(Stroke::new(1.5, palette.rose))
                                .corner_radius(8)
                                .inner_margin(12)
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("Check this rule")
                                            .font(theme::semibold(14.0))
                                            .color(palette.rose),
                                    );
                                    ui.add_space(2.0);
                                    ui.label(
                                        RichText::new(&message)
                                            .font(theme::regular(13.5))
                                            .color(palette.ink),
                                    );
                                });
                        } else {
                            ui.label(
                                RichText::new(
                                    "Complete the rule to see a preview and matched Inbox count.",
                                )
                                .font(theme::regular(13.0))
                                .color(palette.muted),
                            );
                        }
                    }
                }
                if let Some(error) = &editor.error {
                    ui.add_space(8.0);
                    egui::Frame::new()
                        .fill(palette.pale_rose)
                        .stroke(Stroke::new(1.5, palette.rose))
                        .corner_radius(8)
                        .inner_margin(12)
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new("Could not save rule")
                                    .font(theme::semibold(14.0))
                                    .color(palette.rose),
                            );
                            ui.add_space(2.0);
                            ui.label(
                                RichText::new(error)
                                    .font(theme::regular(13.5))
                                    .color(palette.ink),
                            );
                        });
                }
            });

        if dirty {
            editor.error = None;
        }
        ui.add_space(8.0);
        ui.separator();
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let save_label = if editing {
                    "Save changes"
                } else {
                    "Create rule"
                };
                if primary_button(ui, &palette, save_label, "", "Save this rule").clicked() {
                    action = RuleEditorAction::Save;
                }
                if plain_button(ui, "Cancel", "Discard changes and return to rules").clicked() {
                    action = RuleEditorAction::Cancel;
                }
            });
        });

        match action {
            RuleEditorAction::Cancel => {}
            RuleEditorAction::None => {
                self.rule_editor = Some(editor);
            }
            RuleEditorAction::Save => {
                editor.show_errors = true;
                match editor.build_draft(&home) {
                    Err(_) => {
                        self.rule_editor = Some(editor);
                    }
                    Ok(draft) => {
                        let result = match editor.id {
                            Some(id) => self.backend.update_rule(id, draft),
                            None => self.backend.create_rule(draft),
                        };
                        match result {
                            Ok(rule) => {
                                self.rule_editor = None;
                                self.success(format!("Saved rule \"{}\".", rule.name), None);
                                self.refresh_all();
                            }
                            Err(error) => {
                                editor.error = Some(error);
                                self.rule_editor = Some(editor);
                            }
                        }
                    }
                }
            }
        }
    }

    fn draw_history(&mut self, ui: &mut egui::Ui) {
        let palette = self.palette;
        page_heading(ui, &palette, "History", "");
        ui.add_space(12.0);
        let scroll_height = ui.available_height().max(100.0);
        egui::ScrollArea::vertical()
            .max_height(scroll_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.history.is_empty() {
                    ui.label(
                        RichText::new("Nothing filed or trashed yet.")
                            .font(theme::regular(14.5))
                            .color(palette.muted),
                    );
                    return;
                }
                for entry in self.history.clone() {
                    egui::Frame::new()
                        .fill(palette.faint)
                        .stroke(Stroke::new(1.0, palette.line))
                        .corner_radius(8)
                        .inner_margin(12)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(&entry.file_name)
                                            .font(theme::semibold(15.0))
                                            .color(palette.ink),
                                    );
                                    ui.label(
                                        RichText::new(history_action(&entry))
                                            .font(theme::regular(13.5))
                                            .color(palette.muted),
                                    );
                                    ui.label(
                                        RichText::new(relative_time(
                                            entry.completed_at_ms.unwrap_or(entry.created_at_ms),
                                        ))
                                        .font(theme::mono(12.5))
                                        .color(palette.muted),
                                    );
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if entry.can_undo
                                        && plain_button(
                                            ui,
                                            "Undo",
                                            &format!("Restore {}", entry.file_name),
                                        )
                                        .clicked()
                                    {
                                        self.undo_history(&entry);
                                    }
                                });
                            });
                        });
                    ui.add_space(8.0);
                }
            });
    }

    fn start_update_check(&mut self, automatic: bool) {
        if self.pending_update.is_some()
            || !matches!(
                self.update_state,
                UpdateState::Idle | UpdateState::UpToDate | UpdateState::Failed { .. }
            )
        {
            return;
        }
        self.update_state = UpdateState::Checking;
        let tx = self.update_tx.clone();
        let spawned = std::thread::Builder::new()
            .name("drift-update-check".to_owned())
            .spawn(move || {
                let result = updates::check_for_update();
                let _ = tx.send(UpdateEvent::Checked { automatic, result });
            });
        if let Err(error) = spawned {
            let detail = format!("could not start update check: {error}");
            if automatic {
                tracing::warn!(%detail, "automatic update check could not start");
                self.update_state = UpdateState::Idle;
                self.schedule_next_auto_check();
            } else {
                self.update_state = UpdateState::Failed {
                    summary: "Couldn't check for updates".to_owned(),
                    detail,
                };
            }
        }
    }

    fn start_update_download(&mut self, update: Update) {
        let version = updates::version_label(&update.version);
        self.update_state = UpdateState::Downloading {
            version: version.clone(),
            downloaded: 0,
            total: None,
        };
        self.ready_bytes = None;
        self.confirm_update_install = false;

        let tx = self.update_tx.clone();
        let progress_tx = tx.clone();
        let progress_version = version.clone();
        let thread_version = version.clone();
        let spawned = std::thread::Builder::new()
            .name("drift-update-download".to_owned())
            .spawn(move || {
                let downloaded = updates::download_update(&update, move |downloaded, total| {
                    let _ = progress_tx.send(UpdateEvent::Progress {
                        version: progress_version.clone(),
                        downloaded,
                        total,
                    });
                });
                match downloaded {
                    Ok(bytes) => {
                        let _ = tx.send(UpdateEvent::Downloaded {
                            update: Box::new(update),
                            bytes,
                        });
                    }
                    Err(error) => {
                        let _ = tx.send(UpdateEvent::DownloadFailed {
                            version: thread_version,
                            error,
                        });
                    }
                }
            });
        if let Err(error) = spawned {
            self.update_state = UpdateState::Failed {
                summary: format!("Couldn't download update {version}"),
                detail: format!("could not start the download: {error}"),
            };
        }
    }

    fn schedule_next_auto_check(&mut self) {
        self.next_auto_check_at =
            updates::automatic_checks_supported().then(|| Instant::now() + AUTO_CHECK_INTERVAL);
    }

    fn maybe_start_auto_update_check(&mut self) {
        if !updates::automatic_checks_supported()
            || !self.backend.auto_update()
            || self.pending_update.is_some()
            || !matches!(
                self.update_state,
                UpdateState::Idle | UpdateState::UpToDate | UpdateState::Failed { .. }
            )
        {
            return;
        }
        let Some(due) = self.next_auto_check_at else {
            return;
        };
        if Instant::now() >= due {
            self.start_update_check(true);
        }
    }

    fn handle_update_event(&mut self, ctx: &egui::Context, event: UpdateEvent) {
        match event {
            UpdateEvent::Checked { automatic, result } => {
                if !matches!(self.update_state, UpdateState::Checking) {
                    return;
                }
                self.schedule_next_auto_check();
                match result {
                    Ok(Some(AvailableUpdate::Updatable(update))) => {
                        let update = *update;
                        let version = updates::version_label(&update.version);
                        self.pending_update = Some(update.clone());
                        self.ready_bytes = None;
                        self.update_banner_dismissed = false;
                        if automatic && self.backend.auto_update() {
                            self.start_update_download(update);
                        } else {
                            self.update_state = UpdateState::Available { version };
                        }
                    }
                    Ok(Some(AvailableUpdate::Manual {
                        version, reason, ..
                    })) => {
                        self.pending_update = None;
                        self.ready_bytes = None;
                        self.update_state = UpdateState::Manual { version, reason };
                    }
                    Ok(None) => {
                        self.pending_update = None;
                        self.ready_bytes = None;
                        self.update_state = UpdateState::UpToDate;
                    }
                    Err(error) => {
                        if automatic {
                            tracing::warn!(%error, "automatic update check failed");
                            self.update_state = UpdateState::Idle;
                        } else {
                            self.update_state = UpdateState::Failed {
                                summary: "Couldn't check for updates".to_owned(),
                                detail: error,
                            };
                        }
                    }
                }
            }
            UpdateEvent::Progress {
                version,
                downloaded,
                total,
            } => {
                let current = matches!(
                    &self.update_state,
                    UpdateState::Downloading { version: current, .. } if current == &version
                );
                if current {
                    self.update_state = UpdateState::Downloading {
                        version,
                        downloaded,
                        total,
                    };
                }
            }
            UpdateEvent::Downloaded { update, bytes } => {
                let update = *update;
                let version = updates::version_label(&update.version);
                let current = matches!(
                    &self.update_state,
                    UpdateState::Downloading { version: current, .. } if current == &version
                );
                if current {
                    self.pending_update = Some(update);
                    self.ready_bytes = Some(bytes);
                    self.confirm_update_install = false;
                    self.update_banner_dismissed = false;
                    self.update_state = UpdateState::Ready {
                        version: version.clone(),
                    };
                    tracing::info!(%version, "update downloaded and verified");
                    ctx.request_repaint();
                }
            }
            UpdateEvent::DownloadFailed { version, error } => {
                let current = matches!(
                    &self.update_state,
                    UpdateState::Downloading { version: current, .. } if current == &version
                );
                if current {
                    self.update_state = UpdateState::Failed {
                        summary: format!("Couldn't download update {version}"),
                        detail: error,
                    };
                }
            }
            UpdateEvent::Installed { version } => {
                self.update_state = UpdateState::Installed { version };
                self.quit_requested = true;
                ctx.request_repaint();
            }
            UpdateEvent::InstallFailed { version, error } => {
                self.update_state = UpdateState::Failed {
                    summary: format!("Couldn't install update {version}"),
                    detail: error,
                };
            }
        }
    }

    fn begin_install(&mut self, ctx: &egui::Context) {
        let _ = ctx;
        self.confirm_update_install = false;
        let Some(update) = self.pending_update.clone() else {
            return;
        };
        let version = updates::version_label(&update.version);
        match updates::install_support() {
            updates::InstallSupport::Supported => {}
            updates::InstallSupport::Unsupported(reason) => {
                self.update_state = UpdateState::Manual { version, reason };
                return;
            }
        }
        let Some(bytes) = self.ready_bytes.take() else {
            self.start_update_download(update);
            return;
        };
        self.update_state = UpdateState::Installing {
            version: version.clone(),
        };

        #[cfg(windows)]
        {
            record_update_exit(
                &self.update_exit,
                UpdateExit::Install {
                    update: Box::new(update),
                    bytes,
                },
            );
            self.quit_requested = true;
            ctx.request_repaint();
        }

        #[cfg(not(windows))]
        {
            let tx = self.update_tx.clone();
            let exit = self.update_exit.clone();
            let thread_version = version.clone();
            let spawned = std::thread::Builder::new()
                .name("drift-update-install".to_owned())
                .spawn(move || match updates::install_update(&update, bytes) {
                    Ok(()) => {
                        record_update_exit(&exit, UpdateExit::Relaunch);
                        let _ = tx.send(UpdateEvent::Installed {
                            version: thread_version,
                        });
                    }
                    Err(error) => {
                        let _ = tx.send(UpdateEvent::InstallFailed {
                            version: thread_version,
                            error,
                        });
                    }
                });
            if let Err(error) = spawned {
                self.update_state = UpdateState::Failed {
                    summary: format!("Couldn't start installing update {version}"),
                    detail: error.to_string(),
                };
            }
        }
    }

    fn should_draw_update_banner(&self) -> bool {
        if self.confirm_update_install {
            return true;
        }
        self.view != View::Settings
            && matches!(
                self.update_state,
                UpdateState::Ready { .. } | UpdateState::Installing { .. }
            )
    }

    fn draw_update_banner(&mut self, ui: &mut egui::Ui) {
        let palette = self.palette;
        let state = self.update_state.clone();
        let confirming = self.confirm_update_install;
        let has_draft = self.rule_editor.is_some();
        let mut start_confirm = false;
        let mut cancel_confirm = false;
        let mut dismiss = false;
        let mut install_now = false;

        egui::Frame::new()
            .fill(palette.pale_blue)
            .stroke(Stroke::new(1.5, palette.blue))
            .corner_radius(8)
            .inner_margin(12)
            .show(ui, |ui| match &state {
                UpdateState::Ready { version } if confirming => {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!("Install Drift {version} and restart?"))
                                .font(theme::semibold(14.0))
                                .color(palette.blue),
                        );
                        let mut detail = "Drift will close, install the update, and reopen. Your rules, folders, and inbox stay as they are.".to_owned();
                        if has_draft {
                            detail.push_str(" Any unsaved rule changes will be discarded.");
                        }
                        ui.label(
                            RichText::new(detail)
                                .font(theme::regular(13.5))
                                .color(palette.ink),
                        );
                        ui.add_space(4.0);
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if primary_button(
                                ui,
                                &palette,
                                "Install and restart",
                                "",
                                "Confirm installing the update now",
                            )
                            .clicked()
                            {
                                install_now = true;
                            }
                            if plain_button(
                                ui,
                                "Cancel",
                                "Keep Drift open without installing",
                            )
                            .clicked()
                            {
                                cancel_confirm = true;
                            }
                        });
                    });
                }
                UpdateState::Ready { version } => {
                    ui.horizontal(|ui| {
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("Update ready")
                                    .font(theme::semibold(14.0))
                                    .color(palette.blue),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "Drift {version} is downloaded and verified."
                                ))
                                .font(theme::regular(13.5))
                                .color(palette.ink),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if primary_button(
                                ui,
                                &palette,
                                "Install and restart",
                                "",
                                "Install the update and reopen Drift",
                            )
                            .clicked()
                            {
                                start_confirm = true;
                            }
                            if plain_button(
                                ui,
                                "Later",
                                "Remind me from Settings → About",
                            )
                            .clicked()
                            {
                                dismiss = true;
                            }
                        });
                    });
                }
                UpdateState::Installing { version } => {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(format!("Installing Drift {version}…"))
                                .font(theme::semibold(14.0))
                                .color(palette.blue),
                        );
                        ui.label(
                            RichText::new(
                                "Follow any system prompt to finish; Drift reopens when it's done.",
                            )
                            .font(theme::regular(13.5))
                            .color(palette.ink),
                        );
                    });
                }
                _ => {}
            });

        if start_confirm {
            self.confirm_update_install = true;
        }
        if cancel_confirm {
            self.confirm_update_install = false;
        }
        if dismiss {
            self.update_banner_dismissed = true;
        }
        if install_now {
            let ctx = ui.ctx().clone();
            self.begin_install(&ctx);
        }
    }

    fn draw_settings(&mut self, ui: &mut egui::Ui) {
        let palette = self.palette;
        page_heading(ui, &palette, "Settings", "");
        ui.add_space(12.0);

        let scroll_height = ui.available_height().max(100.0);
        egui::ScrollArea::vertical()
            .max_height(scroll_height)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                // Appearance: System follows the OS; Light/Dark are explicit overrides.
                settings_row(ui, &palette, "Appearance", |ui| {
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
                        let access = format!("Appearance: {label}. {desc}");
                        if segment_button(ui, &palette, label, selected, &access)
                            .on_hover_text(desc)
                            .clicked()
                            && let Err(error) = self.backend.set_theme(value)
                        {
                            self.set_error(error);
                        }
                    }
                });
                settings_divider(ui);

                // Accent color.
                let system_accent = self.backend.system_accent();
                settings_row(ui, &palette, "Accent color", |ui| {
                    let access = format!(
                        "System accent. Currently {}.",
                        if system_accent { "on" } else { "off" }
                    );
                    let response = switch(ui, &palette, system_accent, &access).on_hover_text(
                        if system_accent {
                            "Use Drift's accent instead"
                        } else {
                            "Use your desktop accent color"
                        },
                    );
                    if widget_activated(ui, &response)
                        && let Err(error) = self.backend.set_system_accent(!system_accent)
                    {
                        self.set_error(error);
                    }
                });
                settings_divider(ui);

                // Notifications.
                settings_row(ui, &palette, "Notifications", |ui| {
                    let enabled = self.backend.notifications();
                    let access = format!(
                        "Notifications. Currently {}.",
                        if enabled { "on" } else { "off" }
                    );
                    let response =
                        switch(ui, &palette, enabled, &access).on_hover_text(if enabled {
                            "Stay silent when new files arrive"
                        } else {
                            "Notify me when new files arrive"
                        });
                    if widget_activated(ui, &response)
                        && let Err(error) = self.backend.set_notifications(!enabled)
                    {
                        self.set_error(error);
                    }
                });
                ui.add_space(8.0);
                if !self.notification_status.available {
                    let message = self.notification_status.message.clone().unwrap_or_else(|| {
                        "Desktop notifications are blocked by the operating system.".to_owned()
                    });
                    egui::Frame::new()
                        .fill(palette.pale_amber)
                        .stroke(Stroke::new(1.5, palette.amber))
                        .corner_radius(8)
                        .inner_margin(10)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(message)
                                        .font(theme::regular(13.5))
                                        .color(palette.ink),
                                );
                                if plain_button(
                                    ui,
                                    "Notification settings",
                                    "Open your operating system's notification settings",
                                )
                                .clicked()
                                    && let Err(error) = notify::open_system_settings()
                                {
                                    self.set_error(error);
                                }
                            });
                        });
                } else {
                    ui.horizontal_wrapped(|ui| {
                        if plain_button(ui, "Test notification", "Show a sample notification")
                            .clicked()
                        {
                            notify::show(notify::test_toast(), self.native.sender.clone());
                        }
                        if plain_button(
                            ui,
                            "Notification settings",
                            "Open your operating system's notification settings",
                        )
                        .clicked()
                            && let Err(error) = notify::open_system_settings()
                        {
                            self.set_error(error);
                        }
                    });
                }
                settings_divider(ui);

                // Startup.
                settings_row(ui, &palette, "Launch at login", |ui| {
                    let enabled = self.status.autostart_enabled;
                    let access = format!(
                        "Launch at login. Currently {}.",
                        if enabled { "on" } else { "off" }
                    );
                    let response =
                        switch(ui, &palette, enabled, &access).on_hover_text(if enabled {
                            "Turn off launching Drift when you sign in"
                        } else {
                            "Launch Drift when you sign in"
                        });
                    if widget_activated(ui, &response) {
                        if let Err(error) = self.backend.set_autostart(!enabled) {
                            self.set_error(error);
                        } else {
                            self.native.set_autostart(!enabled);
                            self.refresh_all();
                        }
                    }
                });
                settings_divider(ui);

                // Watching.
                settings_row(ui, &palette, "Watching", |ui| {
                    let pause_label = if self.status.paused {
                        "Resume"
                    } else {
                        "Pause"
                    };
                    if plain_button(
                        ui,
                        pause_label,
                        if self.status.paused {
                            "Resume watching folders"
                        } else {
                            "Pause watching folders"
                        },
                    )
                    .clicked()
                    {
                        let _ = self.native.sender.send(AppEvent::TogglePause);
                    }
                });
                settings_divider(ui);

                // Automatic updates.
                settings_row(ui, &palette, "Automatic updates", |ui| {
                    let enabled = self.backend.auto_update();
                    let access = format!(
                        "Automatic updates. Currently {}.",
                        if enabled { "on" } else { "off" }
                    );
                    let response =
                        switch(ui, &palette, enabled, &access).on_hover_text(if enabled {
                            "Stop checking GitHub and downloading updates in the background"
                        } else {
                            "Check GitHub and download updates in the background"
                        });
                    if widget_activated(ui, &response) {
                        match self.backend.set_auto_update(!enabled) {
                            Ok(()) => {
                                if !enabled
                                    && updates::automatic_checks_supported()
                                    && self.pending_update.is_none()
                                    && matches!(
                                        self.update_state,
                                        UpdateState::Idle
                                            | UpdateState::UpToDate
                                            | UpdateState::Failed { .. }
                                    )
                                {
                                    self.next_auto_check_at =
                                        Some(Instant::now() + AUTO_CHECK_ENABLE_DELAY);
                                }
                            }
                            Err(error) => self.set_error(error),
                        }
                    }
                });
                settings_divider(ui);

                // Shortcut (display-only: editable in settings.json, applied on restart).
                settings_row(ui, &palette, "Global shortcut", |ui| {
                    ui.label(
                        RichText::new(&self.status.hotkey_label)
                            .font(theme::mono(13.5))
                            .color(palette.ink),
                    )
                    .on_hover_text("Shortcut that shows or hides Drift");
                });
                settings_divider(ui);

                // About.
                let update_state = self.update_state.clone();
                let has_pending_update = self.pending_update.is_some();
                let mut check_for_update = false;
                let mut download_update = false;
                let mut request_install = false;
                let mut open_url: Option<String> = None;
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new("About")
                                .font(theme::semibold(15.5))
                                .color(palette.ink),
                        );
                        ui.add_space(2.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 4.0;
                            ui.label(
                                RichText::new(format!("Drift {}", updates::CURRENT_VERSION))
                                    .font(theme::regular(13.5))
                                    .color(palette.muted),
                            );
                            ui.label(
                                RichText::new("·")
                                    .font(theme::regular(13.5))
                                    .color(palette.muted),
                            );
                            let author = ui
                                .add(
                                    egui::Label::new(
                                        RichText::new(updates::AUTHOR)
                                            .font(theme::regular(13.5))
                                            .color(palette.accent_text)
                                            .underline(),
                                    )
                                    .sense(Sense::click()),
                                )
                                .on_hover_text("Open GitHub profile");
                            if author.clicked() {
                                open_url = Some(updates::AUTHOR_URL.to_owned());
                            }
                        });
                    });
                    ui.with_layout(
                        Layout::right_to_left(Align::Center),
                        |ui| match &update_state {
                            UpdateState::Idle => {
                                if plain_button(
                                    ui,
                                    "Check for updates",
                                    "Check GitHub for the latest release",
                                )
                                .clicked()
                                {
                                    check_for_update = true;
                                }
                            }
                            UpdateState::Checking => {
                                ui.label(
                                    RichText::new("Checking…")
                                        .font(theme::regular(13.5))
                                        .color(palette.muted),
                                );
                            }
                            UpdateState::UpToDate => {
                                if plain_button(ui, "Check for updates", "Check GitHub again")
                                    .clicked()
                                {
                                    check_for_update = true;
                                }
                                ui.label(
                                    RichText::new("Up to date")
                                        .font(theme::regular(13.5))
                                        .color(palette.sage),
                                );
                            }
                            UpdateState::Available { version } => {
                                if primary_button(
                                    ui,
                                    &palette,
                                    "Download update",
                                    "",
                                    "Download and verify this update",
                                )
                                .clicked()
                                {
                                    download_update = true;
                                }
                                ui.label(
                                    RichText::new(format!("Update {version} available"))
                                        .font(theme::regular(13.5))
                                        .color(palette.accent_text),
                                );
                            }
                            UpdateState::Downloading { version, .. } => {
                                ui.label(
                                    RichText::new(format!("Downloading {version}…"))
                                        .font(theme::regular(13.5))
                                        .color(palette.muted),
                                );
                            }
                            UpdateState::Ready { version } => {
                                if primary_button(
                                    ui,
                                    &palette,
                                    "Install and restart",
                                    "",
                                    "Install the update and reopen Drift",
                                )
                                .clicked()
                                {
                                    request_install = true;
                                }
                                ui.label(
                                    RichText::new(format!("Update {version} ready"))
                                        .font(theme::regular(13.5))
                                        .color(palette.accent_text),
                                );
                            }
                            UpdateState::Manual { version, .. } => {
                                if primary_button(
                                    ui,
                                    &palette,
                                    "View release",
                                    "",
                                    "Open the latest release on GitHub",
                                )
                                .clicked()
                                {
                                    open_url = Some(updates::release_url(version));
                                }
                                ui.label(
                                    RichText::new(format!("Update {version} available"))
                                        .font(theme::regular(13.5))
                                        .color(palette.accent_text),
                                );
                            }
                            UpdateState::Installing { version } => {
                                ui.label(
                                    RichText::new(format!("Installing {version}…"))
                                        .font(theme::regular(13.5))
                                        .color(palette.muted),
                                );
                            }
                            UpdateState::Installed { .. } => {
                                ui.label(
                                    RichText::new("Restarting…")
                                        .font(theme::regular(13.5))
                                        .color(palette.muted),
                                );
                            }
                            UpdateState::Failed { summary, detail } => {
                                let retry_label = if has_pending_update {
                                    "Try download again"
                                } else {
                                    "Try again"
                                };
                                if plain_button(ui, retry_label, "Retry the update").clicked() {
                                    if has_pending_update {
                                        download_update = true;
                                    } else {
                                        check_for_update = true;
                                    }
                                }
                                ui.label(
                                    RichText::new(summary.as_str())
                                        .font(theme::regular(13.5))
                                        .color(palette.muted),
                                )
                                .on_hover_text(detail.as_str());
                            }
                        },
                    );
                });
                match &update_state {
                    UpdateState::Downloading {
                        version,
                        downloaded,
                        total,
                    } => {
                        ui.add_space(6.0);
                        match total.filter(|total| *total > 0) {
                            Some(total) => {
                                let fraction = (*downloaded as f32 / total as f32).clamp(0.0, 1.0);
                                let percent = (fraction * 100.0).round() as u32;
                                ui.add(
                                    egui::ProgressBar::new(fraction)
                                        .desired_width(ui.available_width())
                                        .fill(palette.accent_fill),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "{} of {} · {percent}%",
                                        format_size(*downloaded),
                                        format_size(total)
                                    ))
                                    .font(theme::regular(13.0))
                                    .color(palette.muted),
                                );
                            }
                            None => {
                                ui.label(
                                    RichText::new(format!(
                                        "Downloading {version} · {}",
                                        format_size(*downloaded)
                                    ))
                                    .font(theme::regular(13.0))
                                    .color(palette.muted),
                                );
                            }
                        }
                        ui.add_space(2.0);
                        if plain_button(ui, "Release notes", "Open this release on GitHub")
                            .clicked()
                        {
                            open_url = Some(updates::release_url(version));
                        }
                    }
                    UpdateState::Available { version } | UpdateState::Ready { version } => {
                        ui.add_space(2.0);
                        if plain_button(ui, "Release notes", "Open this release on GitHub")
                            .clicked()
                        {
                            open_url = Some(updates::release_url(version));
                        }
                    }
                    UpdateState::Manual { version, reason } => {
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(reason.as_str())
                                .font(theme::regular(13.0))
                                .color(palette.muted),
                        );
                        ui.add_space(2.0);
                        if plain_button(ui, "Release notes", "Open this release on GitHub")
                            .clicked()
                        {
                            open_url = Some(updates::release_url(version));
                        }
                    }
                    UpdateState::Failed { detail, .. } => {
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(detail.as_str())
                                    .font(theme::regular(13.0))
                                    .color(palette.muted),
                            );
                            if plain_button(ui, "GitHub releases", "Open the Drift releases page")
                                .clicked()
                            {
                                open_url = Some(updates::RELEASES_URL.to_owned());
                            }
                        });
                    }
                    _ => {}
                }
                if check_for_update {
                    self.start_update_check(false);
                }
                if download_update && let Some(update) = self.pending_update.clone() {
                    self.start_update_download(update);
                }
                if request_install {
                    self.confirm_update_install = true;
                }
                if let Some(url) = open_url {
                    let _ = opener::open(&url);
                }
            });
    }

    fn draw_footer(&mut self, ui: &mut egui::Ui) {
        let palette = self.palette;
        ui.horizontal(|ui| {
            if self.view == View::Inbox && !self.inbox.is_empty() {
                footer_hint(ui, &palette, "↑↓", "Select", "Move with ↑ or ↓");
                footer_hint(ui, &palette, "Enter", "File", "Use the suggested folder");
            }
            footer_hint(ui, &palette, "Ctrl+Z", "Undo", "Undo the last action");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let close = plain_button(
                    ui,
                    "Close",
                    "Hide Drift and keep it running in the tray · press Esc",
                );
                if close.clicked() {
                    let _ = self.native.sender.send(AppEvent::Hide);
                }
                keycap(ui, &palette, "Esc").on_hover_text("Hide Drift");
            });
        });
    }
}

impl eframe::App for DriftApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(change) = self.changes.try_recv() {
            self.refresh_changed(change, ctx);
        }
        while let Ok(event) = self.update_rx.try_recv() {
            self.handle_update_event(ctx, event);
        }
        for action in std::mem::take(&mut self.pending_actions) {
            self.handle_notify_action(ctx, action);
        }
        while let Ok(event) = self.native.events.try_recv() {
            match event {
                AppEvent::Toggle => {
                    if self.was_visible {
                        self.hide(ctx);
                    } else {
                        self.show(ctx);
                    }
                }
                AppEvent::Show => self.show(ctx),
                AppEvent::Hide => self.hide(ctx),
                AppEvent::TogglePause => {
                    if let Err(error) = self.backend.set_paused(!self.status.paused) {
                        self.set_error(error);
                    } else {
                        self.native.set_paused(!self.status.paused);
                        self.refresh_all();
                    }
                }
                AppEvent::ToggleAutostart => {
                    if let Err(error) = self.backend.set_autostart(!self.status.autostart_enabled) {
                        self.set_error(error);
                    } else {
                        self.native.set_autostart(!self.status.autostart_enabled);
                        self.refresh_all();
                    }
                }
                AppEvent::Quit => self.quit_requested = true,
                AppEvent::Action(action) => self.handle_notify_action(ctx, action),
            }
        }

        if !self.quit_requested {
            self.maybe_start_auto_update_check();
        }

        if self
            .notification_status_checked_at
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(2))
        {
            self.notification_status = notify::system_status();
            self.notification_status_checked_at = Some(Instant::now());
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
        theme::apply_theme(&ctx, &self.palette);
        let palette = self.palette;

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(palette.bg)
                    .inner_margin(Margin::same(18)),
            )
            .show(ui, |ui| {
                // Keep the working column readable on very wide/maximized
                // windows instead of stretching rows across the whole screen.
                let total_width = ui.available_width();
                let column_width = total_width.min(1180.0);
                let left_pad = ((total_width - column_width) / 2.0).max(0.0);
                let full_height = ui.available_height();
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    ui.add_space(left_pad);
                    ui.allocate_ui_with_layout(
                        Vec2::new(column_width, full_height),
                        Layout::top_down(Align::Min),
                        |ui| {
                            // The centering row zeroes horizontal spacing so its
                            // padding is exact; restore the normal rhythm inside.
                            ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                            self.draw_header(ui);
                            ui.add_space(8.0);
                            if self.should_draw_update_banner() {
                                self.draw_update_banner(ui);
                                ui.add_space(8.0);
                            }
                            if self.notice.is_some() {
                                self.draw_notice(ui);
                                ui.add_space(8.0);
                            }
                            ui.separator();
                            ui.add_space(10.0);

                            // Pin the footer to the bottom of the remaining area and
                            // give the content panel exactly the space above it. This
                            // keeps the footer visible at the minimum window size even
                            // when a view's list overflows.
                            let area = ui.available_rect_before_wrap();
                            let footer_height = 56.0_f32.min(area.height());
                            let footer_top = area.max.y - footer_height;
                            let footer_rect = egui::Rect::from_min_max(
                                egui::pos2(area.min.x, footer_top),
                                area.max,
                            );
                            let content_rect = egui::Rect::from_min_max(
                                area.min,
                                egui::pos2(area.max.x, (footer_top - 8.0).max(area.min.y)),
                            );
                            let content_height = content_rect.height().max(120.0);
                            ui.scope_builder(
                                egui::UiBuilder::new()
                                    .max_rect(content_rect)
                                    .layout(Layout::top_down(Align::Min)),
                                |ui| {
                                    egui::Frame::new()
                                        .fill(palette.surface)
                                        .stroke(Stroke::new(1.0, palette.line))
                                        .corner_radius(10)
                                        .inner_margin(14)
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            ui.set_min_height((content_height - 28.0).max(0.0));
                                            match self.view {
                                                View::Inbox => self.draw_inbox(ui),
                                                View::Folders => self.draw_folders(ui),
                                                View::Rules => self.draw_rules(ui),
                                                View::History => self.draw_history(ui),
                                                View::Settings => self.draw_settings(ui),
                                            }
                                        });
                                },
                            );
                            ui.scope_builder(
                                egui::UiBuilder::new()
                                    .max_rect(footer_rect)
                                    .layout(Layout::top_down(Align::Min)),
                                |ui| {
                                    ui.separator();
                                    ui.add_space(4.0);
                                    self.draw_footer(ui);
                                },
                            );
                        },
                    );
                });
            });

        if let Some(item_id) = self.pending_choose_item.take() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            self.choose_destination_for(item_id);
        }
        ctx.request_repaint_after(Duration::from_millis(250));
    }
}

fn record_update_exit(handle: &UpdateExitHandle, exit: UpdateExit) {
    *handle
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(exit);
}

fn field_label(ui: &mut egui::Ui, palette: &Palette, label: &str) {
    ui.label(
        RichText::new(label)
            .font(theme::semibold(14.0))
            .color(palette.ink),
    );
}

fn field_error(ui: &mut egui::Ui, palette: &Palette, message: &str) {
    ui.label(
        RichText::new(message)
            .font(theme::regular(12.5))
            .color(palette.rose),
    );
}

fn rule_text_field(
    ui: &mut egui::Ui,
    palette: &Palette,
    value: &mut String,
    hint: &str,
    width: f32,
) -> Response {
    let inner_width = (width - 18.0).max(60.0);
    egui::Frame::new()
        .fill(palette.faint)
        .stroke(Stroke::new(1.0, palette.control_border))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            ui.add(
                egui::TextEdit::singleline(value)
                    .frame(egui::Frame::NONE)
                    .font(theme::regular(14.0))
                    .text_color(palette.ink)
                    .hint_text(RichText::new(hint.to_owned()).color(palette.muted))
                    .margin(Margin::same(0))
                    .desired_width(inner_width),
            )
        })
        .inner
}

fn page_heading(ui: &mut egui::Ui, palette: &Palette, title: &str, subtitle: &str) {
    ui.label(
        RichText::new(title)
            .font(theme::semibold(23.0))
            .color(palette.ink),
    );
    if !subtitle.is_empty() {
        ui.add_space(2.0);
        ui.label(
            RichText::new(subtitle)
                .font(theme::regular(14.0))
                .color(palette.muted),
        );
    }
}

fn settings_row(
    ui: &mut egui::Ui,
    palette: &Palette,
    title: &str,
    controls: impl FnOnce(&mut egui::Ui),
) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new(title)
                .font(theme::semibold(15.0))
                .color(palette.ink),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            controls(ui);
        });
    });
}

fn settings_divider(ui: &mut egui::Ui) {
    ui.add_space(6.0);
    ui.separator();
    ui.add_space(6.0);
}

fn badge(
    ui: &mut egui::Ui,
    fill: Color32,
    stroke: Color32,
    text_color: Color32,
    text: &str,
) -> Response {
    egui::Frame::new()
        .fill(fill)
        .stroke(Stroke::new(1.0, stroke))
        .corner_radius(11)
        .inner_margin(Margin::symmetric(9, 4))
        .show(ui, |ui| {
            ui.label(
                RichText::new(text)
                    .font(theme::medium(12.5))
                    .color(text_color),
            );
        })
        .response
}

fn keycap(ui: &mut egui::Ui, palette: &Palette, text: &str) -> Response {
    egui::Frame::new()
        .fill(palette.faint)
        .stroke(Stroke::new(1.0, palette.control_border))
        .corner_radius(4)
        .inner_margin(Margin::symmetric(6, 3))
        .show(ui, |ui| {
            ui.label(
                RichText::new(text)
                    .font(theme::mono(12.0))
                    .color(palette.ink),
            );
        })
        .response
}

fn footer_hint(
    ui: &mut egui::Ui,
    palette: &Palette,
    key: &str,
    label: &str,
    tooltip: &str,
) -> Response {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        keycap(ui, palette, key);
        ui.label(
            RichText::new(label)
                .font(theme::regular(13.0))
                .color(palette.muted),
        );
    })
    .response
    .on_hover_text(tooltip)
}

fn scoped_button_text(label: &str, key: &str) -> String {
    if key.is_empty() {
        label.to_owned()
    } else {
        format!("{label}   {key}")
    }
}

fn plain_button(ui: &mut egui::Ui, label: &str, description: &str) -> Response {
    let response = ui.add(
        egui::Button::new(RichText::new(label).font(theme::medium(14.0)))
            .min_size(Vec2::new(0.0, 34.0)),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::accesskit::Role::Button,
            true,
            format!("{label}. {description}."),
        )
    });
    response.on_hover_text(description)
}

fn action_button(ui: &mut egui::Ui, label: &str, key: &str, description: &str) -> Response {
    let text = scoped_button_text(label, key);
    let response = ui.add(
        egui::Button::new(RichText::new(text).font(theme::medium(14.0)))
            .min_size(Vec2::new(0.0, 36.0)),
    );
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::accesskit::Role::Button,
            true,
            format!("{label}. {description}. Shortcut: {key}."),
        )
    });
    response.on_hover_text(format!("{description} · {key}"))
}

fn primary_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    key: &str,
    description: &str,
) -> Response {
    let text = scoped_button_text(label, key);
    let response = ui
        .scope(|ui| {
            let visuals = ui.visuals_mut();
            let widgets = &mut visuals.widgets;
            for (widget, fill, stroke) in [
                (&mut widgets.inactive, palette.accent_fill, 1.0_f32),
                (&mut widgets.hovered, palette.accent_hover, 1.5),
                (&mut widgets.active, palette.accent_pressed, 1.5),
                (&mut widgets.open, palette.accent_fill, 1.5),
            ] {
                widget.bg_fill = fill;
                widget.weak_bg_fill = fill;
                widget.bg_stroke = Stroke::new(stroke, palette.accent_edge);
                widget.fg_stroke = Stroke::new(1.0, palette.on_accent);
            }
            ui.add(
                egui::Button::new(RichText::new(text).font(theme::medium(14.5)))
                    .min_size(Vec2::new(0.0, 36.0)),
            )
        })
        .inner;
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::accesskit::Role::Button,
            true,
            format!("{label}. {description}. Shortcut: {key}."),
        )
    });
    if key.is_empty() {
        response.on_hover_text(description)
    } else {
        response.on_hover_text(format!("{description} · {key}"))
    }
}

fn trash_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    key: &str,
    description: &str,
) -> Response {
    let text = scoped_button_text(label, key);
    let active_text = theme::readable_on(palette.rose);
    let response = ui
        .scope(|ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            widgets.inactive.weak_bg_fill = palette.surface;
            widgets.inactive.bg_fill = palette.surface;
            widgets.inactive.bg_stroke = Stroke::new(1.0, palette.control_border);
            widgets.inactive.fg_stroke = Stroke::new(1.0, palette.rose);
            widgets.hovered.weak_bg_fill = palette.pale_rose;
            widgets.hovered.bg_fill = palette.pale_rose;
            widgets.hovered.bg_stroke = Stroke::new(1.5, palette.rose);
            widgets.hovered.fg_stroke = Stroke::new(1.0, palette.rose);
            widgets.active.weak_bg_fill = palette.rose;
            widgets.active.bg_fill = palette.rose;
            widgets.active.bg_stroke = Stroke::new(1.5, palette.rose);
            widgets.active.fg_stroke = Stroke::new(1.0, active_text);
            widgets.open.weak_bg_fill = palette.pale_rose;
            widgets.open.bg_fill = palette.pale_rose;
            widgets.open.bg_stroke = Stroke::new(1.0, palette.rose);
            widgets.open.fg_stroke = Stroke::new(1.0, palette.rose);
            ui.add(
                egui::Button::new(RichText::new(text).font(theme::medium(14.0)))
                    .min_size(Vec2::new(0.0, 36.0)),
            )
        })
        .inner;
    response.widget_info(|| {
        egui::WidgetInfo::labeled(
            egui::accesskit::Role::Button,
            true,
            format!("{label}. {description}. Shortcut: {key}."),
        )
    });
    response.on_hover_text(format!("{description} · {key}"))
}

fn nav_tab(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    selected: bool,
    hint: &str,
    accessible: &str,
) -> Response {
    let response = ui
        .scope(|ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            if selected {
                for (widget, fill, stroke) in [
                    (&mut widgets.inactive, palette.accent_fill, 1.0_f32),
                    (&mut widgets.hovered, palette.accent_hover, 1.5),
                    (&mut widgets.active, palette.accent_pressed, 1.5),
                    (&mut widgets.open, palette.accent_fill, 1.5),
                ] {
                    widget.bg_fill = fill;
                    widget.weak_bg_fill = fill;
                    widget.bg_stroke = Stroke::new(stroke, palette.accent_edge);
                    widget.fg_stroke = Stroke::new(1.0, palette.on_accent);
                }
            } else {
                widgets.inactive.bg_fill = palette.faint;
                widgets.inactive.weak_bg_fill = palette.faint;
                widgets.inactive.bg_stroke = Stroke::new(1.0, palette.line);
                widgets.inactive.fg_stroke = Stroke::new(1.0, palette.ink);
                widgets.hovered.bg_fill = palette.selected;
                widgets.hovered.weak_bg_fill = palette.selected;
                widgets.hovered.bg_stroke = Stroke::new(1.5, palette.accent_edge);
                widgets.hovered.fg_stroke = Stroke::new(1.0, palette.ink);
                widgets.active.bg_fill = palette.accent_fill;
                widgets.active.weak_bg_fill = palette.accent_fill;
                widgets.active.bg_stroke = Stroke::new(1.5, palette.accent_edge);
                widgets.active.fg_stroke = Stroke::new(1.0, palette.on_accent);
                widgets.open.bg_fill = palette.selected;
                widgets.open.weak_bg_fill = palette.selected;
                widgets.open.bg_stroke = Stroke::new(1.0, palette.accent_edge);
                widgets.open.fg_stroke = Stroke::new(1.0, palette.ink);
            }
            ui.add(
                egui::Button::new(RichText::new(label).font(theme::medium(14.5)))
                    .min_size(Vec2::new(0.0, 38.0)),
            )
        })
        .inner;
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::accesskit::Role::Button,
            true,
            selected,
            accessible.to_owned(),
        )
    });
    response.on_hover_text(hint)
}

fn segment_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    label: &str,
    selected: bool,
    accessible: &str,
) -> Response {
    let response = ui
        .scope(|ui| {
            let widgets = &mut ui.visuals_mut().widgets;
            if selected {
                for (widget, fill, stroke) in [
                    (&mut widgets.inactive, palette.accent_fill, 1.0_f32),
                    (&mut widgets.hovered, palette.accent_hover, 1.5),
                    (&mut widgets.active, palette.accent_pressed, 1.5),
                    (&mut widgets.open, palette.accent_fill, 1.5),
                ] {
                    widget.bg_fill = fill;
                    widget.weak_bg_fill = fill;
                    widget.bg_stroke = Stroke::new(stroke, palette.accent_edge);
                    widget.fg_stroke = Stroke::new(1.0, palette.on_accent);
                }
            } else {
                widgets.inactive.bg_fill = palette.faint;
                widgets.inactive.weak_bg_fill = palette.faint;
                widgets.inactive.bg_stroke = Stroke::new(1.0, palette.control_border);
                widgets.inactive.fg_stroke = Stroke::new(1.0, palette.ink);
                widgets.hovered.bg_fill = palette.selected;
                widgets.hovered.weak_bg_fill = palette.selected;
                widgets.hovered.bg_stroke = Stroke::new(1.5, palette.accent_edge);
                widgets.hovered.fg_stroke = Stroke::new(1.0, palette.ink);
                widgets.active.bg_fill = palette.accent_fill;
                widgets.active.weak_bg_fill = palette.accent_fill;
                widgets.active.bg_stroke = Stroke::new(1.5, palette.accent_edge);
                widgets.active.fg_stroke = Stroke::new(1.0, palette.on_accent);
                widgets.open.bg_fill = palette.selected;
                widgets.open.weak_bg_fill = palette.selected;
                widgets.open.bg_stroke = Stroke::new(1.0, palette.accent_edge);
                widgets.open.fg_stroke = Stroke::new(1.0, palette.ink);
            }
            ui.add(
                egui::Button::new(RichText::new(label).font(theme::medium(14.0)))
                    .min_size(Vec2::new(74.0, 36.0)),
            )
        })
        .inner;
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::accesskit::Role::Button,
            true,
            selected,
            accessible.to_owned(),
        )
    });
    response
}

fn widget_activated(ui: &egui::Ui, response: &Response) -> bool {
    response.clicked()
        || (response.has_focus()
            && ui.input(|input| input.key_pressed(Key::Space) || input.key_pressed(Key::Enter)))
}

fn switch(ui: &mut egui::Ui, palette: &Palette, on: bool, accessible: &str) -> Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(54.0, 32.0), Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::selected(
            egui::accesskit::Role::CheckBox,
            true,
            on,
            accessible.to_owned(),
        )
    });
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if ui.is_rect_visible(rect) {
        let painter = ui.painter();
        let track = if on {
            palette.accent_fill
        } else {
            palette.faint
        };
        painter.rect_filled(rect, CornerRadius::same(16), track);
        let stroke = if response.has_focus() {
            Stroke::new(2.5, palette.focus)
        } else if on {
            Stroke::new(1.5, palette.accent_edge)
        } else if response.hovered() {
            Stroke::new(2.0, palette.accent_edge)
        } else {
            Stroke::new(1.0, palette.control_border)
        };
        painter.rect_stroke(
            rect,
            CornerRadius::same(16),
            stroke,
            egui::StrokeKind::Inside,
        );
        let knob_center = if on {
            egui::pos2(rect.max.x - 16.0, rect.center().y)
        } else {
            egui::pos2(rect.min.x + 16.0, rect.center().y)
        };
        painter.circle_filled(
            knob_center,
            11.0,
            if on { palette.on_accent } else { palette.ink },
        );
    }
    response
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
