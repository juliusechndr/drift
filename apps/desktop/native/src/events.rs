//! Events that can reach the running Drift window from outside the egui loop.
//!
//! Tray clicks, hotkeys, protocol activations, the single-instance socket and
//! notification buttons all converge on [`AppEvent`].

/// A button or body click on a desktop notification.
///
/// `id` is the inbox item id for item actions and the operation id for [`Undo`].
/// [`Review`] with id `0` means "open the Inbox without selecting a specific file".
///
/// [`Undo`]: NotifyActionKind::Undo
/// [`Review`]: NotifyActionKind::Review
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NotifyAction {
    pub kind: NotifyActionKind,
    pub id: i64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum NotifyActionKind {
    Review,
    File,
    Choose,
    Trash,
    Ignore,
    Open,
    Reveal,
    Undo,
}

impl NotifyActionKind {
    pub const ALL: [Self; 8] = [
        Self::Review,
        Self::File,
        Self::Choose,
        Self::Trash,
        Self::Ignore,
        Self::Open,
        Self::Reveal,
        Self::Undo,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Review => "review",
            Self::File => "file",
            Self::Choose => "choose",
            Self::Trash => "trash",
            Self::Ignore => "ignore",
            Self::Open => "open",
            Self::Reveal => "reveal",
            Self::Undo => "undo",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == text)
    }
}

impl NotifyAction {
    pub fn new(kind: NotifyActionKind, id: i64) -> Self {
        Self { kind, id }
    }

    pub fn review_inbox() -> Self {
        Self::new(NotifyActionKind::Review, 0)
    }

    /// True when handling this action needs Drift's window on screen.
    pub fn opens_window(self) -> bool {
        matches!(
            self.kind,
            NotifyActionKind::Review | NotifyActionKind::Choose
        )
    }

    /// Compact identifier used by notification backends that return action keys.
    pub fn key(self) -> String {
        format!("{}:{}", self.kind.as_str(), self.id)
    }

    pub fn parse_key(text: &str) -> Option<Self> {
        let (kind, id) = text.split_once(':')?;
        let id = id.parse::<i64>().ok()?;
        if id < 0 {
            return None;
        }
        Some(Self::new(NotifyActionKind::parse(kind)?, id))
    }
}

/// Builds the custom-scheme URI handed to Windows toast buttons and body clicks.
#[cfg(any(windows, test))]
pub fn action_uri(action: NotifyAction, scheme: &str) -> String {
    format!("{scheme}://{}/{}", action.kind.as_str(), action.id)
}

/// Parses both the release (`drift://`) and development (`drift-dev://`) URIs.
pub fn parse_action_uri(input: &str) -> Option<NotifyAction> {
    let rest = input
        .trim()
        .strip_prefix("drift://")
        .or_else(|| input.trim().strip_prefix("drift-dev://"))?;
    let rest = rest.trim_end_matches('/');
    let (kind, id) = rest.split_once('/')?;
    let id = id.parse::<i64>().ok()?;
    if id < 0 {
        return None;
    }
    Some(NotifyAction::new(NotifyActionKind::parse(kind)?, id))
}

/// A request sent to the already-running Drift process through the
/// single-instance socket.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstanceCommand {
    Show,
    Action(NotifyAction),
}

impl InstanceCommand {
    pub fn encode(&self) -> String {
        match self {
            Self::Show => "show\n".to_owned(),
            Self::Action(action) => format!("action {}\n", action.key()),
        }
    }

    pub fn decode(line: &str) -> Option<Self> {
        let line = line.trim();
        if line == "show" {
            return Some(Self::Show);
        }
        let key = line.strip_prefix("action ")?;
        Some(Self::Action(NotifyAction::parse_key(key)?))
    }
}

/// Everything that can wake the UI loop from outside.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AppEvent {
    Toggle,
    Show,
    Hide,
    TogglePause,
    ToggleAutostart,
    Quit,
    Action(NotifyAction),
}

impl From<InstanceCommand> for AppEvent {
    fn from(command: InstanceCommand) -> Self {
        match command {
            InstanceCommand::Show => Self::Show,
            InstanceCommand::Action(action) => Self::Action(action),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notification_actions_round_trip_through_uris() {
        for kind in NotifyActionKind::ALL {
            let action = NotifyAction::new(kind, 42);
            let uri = action_uri(action, "drift");
            assert_eq!(parse_action_uri(&uri), Some(action));
            let dev_uri = action_uri(action, "drift-dev");
            assert_eq!(parse_action_uri(&dev_uri), Some(action));
        }
        assert_eq!(
            parse_action_uri("drift://review/0"),
            Some(NotifyAction::review_inbox())
        );
    }

    #[test]
    fn malformed_uris_and_keys_are_rejected() {
        for bad in [
            "",
            "https://example.com/file/1",
            "drift://file",
            "drift://file/-1",
            "drift://file/abc",
            "drift://explode/1",
            "drift://file/1/extra",
        ] {
            assert_eq!(parse_action_uri(bad), None, "{bad}");
        }
        assert_eq!(NotifyAction::parse_key("file"), None);
        assert_eq!(NotifyAction::parse_key("file:-2"), None);
        assert_eq!(NotifyAction::parse_key("unknown:2"), None);
    }

    #[test]
    fn notification_keys_round_trip() {
        for kind in NotifyActionKind::ALL {
            let action = NotifyAction::new(kind, 7);
            assert_eq!(NotifyAction::parse_key(&action.key()), Some(action));
        }
    }

    #[test]
    fn instance_commands_round_trip() {
        let commands = [
            InstanceCommand::Show,
            InstanceCommand::Action(NotifyAction::new(NotifyActionKind::Trash, 9)),
            InstanceCommand::Action(NotifyAction::new(NotifyActionKind::Undo, 3)),
        ];
        for command in commands {
            assert_eq!(InstanceCommand::decode(&command.encode()), Some(command));
        }
        assert_eq!(InstanceCommand::decode("nonsense"), None);
    }

    #[test]
    fn only_review_and_choose_need_the_window() {
        assert!(NotifyAction::new(NotifyActionKind::Review, 1).opens_window());
        assert!(NotifyAction::new(NotifyActionKind::Choose, 1).opens_window());
        for kind in [
            NotifyActionKind::File,
            NotifyActionKind::Trash,
            NotifyActionKind::Ignore,
            NotifyActionKind::Open,
            NotifyActionKind::Reveal,
            NotifyActionKind::Undo,
        ] {
            assert!(!NotifyAction::new(kind, 1).opens_window());
        }
    }
}
