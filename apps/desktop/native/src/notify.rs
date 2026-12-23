//! Native desktop notifications for newly arrived inbox files.
//!
//! Sending blocks on some platforms, so each toast runs on its own thread.
//! Clicking the toast asks the running app to show its window.

use std::sync::mpsc::Sender;

use notify_rust::Notification;

use crate::tray::NativeEvent;

/// Shows one coalesced "new files" toast; activates Drift when clicked.
pub fn notify_new_files(summary: String, body: String, sender: Sender<NativeEvent>) {
    std::thread::Builder::new()
        .name("drift-notify".to_owned())
        .spawn(move || {
            let mut notification = Notification::new();
            notification.summary(&summary);
            notification.body(&body);
            notification.appname("Drift");
            notification.action("show", "Open Drift");
            match notification.show() {
                Ok(handle) => {
                    tracing::info!(summary = %summary, "notification shown");
                    let _ = handle.wait_for_action(|clicked| {
                        if clicked == "show" {
                            let _ = sender.send(NativeEvent::Show);
                        }
                    });
                }
                Err(error) => {
                    tracing::warn!(%error, "could not show notification");
                }
            }
        })
        .ok();
}
