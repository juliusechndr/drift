//! Linux and macOS notifications through `notify-rust`.
//!
//! Action support depends on the notification server: freedesktop servers show
//! actions in the expanded notification or notification center, while macOS
//! presents them under the notification's Options button.

use std::sync::mpsc::Sender;

use notify_rust::{Notification, NotificationResponse};

use super::Toast;
use crate::events::{AppEvent, NotifyAction};

pub fn show(toast: Toast, events: Sender<AppEvent>) {
    let _ = std::thread::Builder::new()
        .name("drift-notify".to_owned())
        .spawn(move || {
            let mut notification = Notification::new();
            notification.summary(&toast.title);
            notification.body(&toast.lines.join("\n"));
            notification.appname("Drift");

            // Freedesktop servers use the special "default" key for body clicks,
            // and macOS remaps the first dropdown action to its main button.
            if let Some(default) = toast.default_action {
                notification.action("default", "Review in Drift");
                let _ = default;
            }
            for button in &toast.buttons {
                notification.action(&button.action.key(), &button.label);
            }

            match notification.show() {
                Ok(handle) => {
                    tracing::info!(title = %toast.title, "notification shown");
                    let default_action = toast.default_action;
                    let _ = handle.wait_for_response(|response| {
                        let action = match response {
                            NotificationResponse::Default => default_action,
                            NotificationResponse::Action(key) if key == "default" => default_action,
                            NotificationResponse::Action(key) => NotifyAction::parse_key(key),
                            NotificationResponse::Closed(_) | NotificationResponse::Reply(_) => {
                                None
                            }
                        };
                        if let Some(action) = action {
                            let _ = events.send(AppEvent::Action(action));
                        }
                    });
                }
                Err(error) => {
                    tracing::warn!(%error, "could not show notification");
                }
            }
        });
}
