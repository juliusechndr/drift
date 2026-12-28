use std::io::{self, Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::events::{AppEvent, InstanceCommand};
use drift_core::AppStatus;
use global_hotkey::GlobalHotKeyManager;
use global_hotkey::hotkey::HotKey;
use image::ImageReader;
use interprocess::local_socket::{
    GenericNamespaced, Listener, ListenerNonblockingMode, ListenerOptions, Stream, ToNsName,
    traits::{Listener as _, Stream as _},
};
use muda::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub struct NativeRuntime {
    pub events: Receiver<AppEvent>,
    pub sender: Sender<AppEvent>,
    tray: TrayIcon,
    instance_listener: Option<Listener>,
    _hotkey_manager: Option<GlobalHotKeyManager>,
    hotkey_id: Option<u32>,
    pause_item: CheckMenuItem,
    autostart_item: CheckMenuItem,
    pump: Option<EventPump>,
}

impl NativeRuntime {
    pub fn create(
        hotkey: &str,
        paused: bool,
        autostart: bool,
        instance_listener: Listener,
    ) -> (Self, bool) {
        let (sender, events) = mpsc::channel();
        let pause_item =
            CheckMenuItem::with_id("toggle-pause", "Pause watching", true, paused, None);
        let autostart_item =
            CheckMenuItem::with_id("toggle-autostart", "Launch at login", true, autostart, None);
        let open_item = MenuItem::with_id("open", "Open Drift", true, None);
        let quit_item = MenuItem::with_id("quit", "Quit Drift", true, None);
        let menu = Menu::new();
        let _ = menu.append(&open_item);
        let _ = menu.append(&pause_item);
        let _ = menu.append(&autostart_item);
        let _ = menu.append(&PredefinedMenuItem::separator());
        let _ = menu.append(&quit_item);

        let icon = tray_icon();
        let tray = TrayIconBuilder::new()
            .with_id("drift")
            .with_menu(Box::new(menu))
            .with_icon(icon)
            .with_tooltip("Drift")
            .with_menu_on_left_click(false)
            .build()
            .expect("could not create Drift tray icon");

        let hotkey = hotkey.parse::<HotKey>();
        let hotkey_manager = match GlobalHotKeyManager::new() {
            Ok(manager) => match hotkey {
                Ok(hotkey) => match manager.register(hotkey) {
                    Ok(()) => Some((manager, hotkey.id())),
                    Err(error) => {
                        tracing::warn!(%error, "could not register global hotkey");
                        None
                    }
                },
                Err(error) => {
                    tracing::warn!(%error, "configured global hotkey is invalid");
                    None
                }
            },
            Err(error) => {
                tracing::warn!(%error, "could not initialize global hotkeys");
                None
            }
        };
        let (hotkey_manager, hotkey_id) = match hotkey_manager {
            Some((manager, id)) => (Some(manager), Some(id)),
            None => (None, None),
        };

        (
            Self {
                events,
                sender,
                tray,
                instance_listener: Some(instance_listener),
                _hotkey_manager: hotkey_manager,
                hotkey_id,
                pause_item,
                autostart_item,
                pump: None,
            },
            hotkey_id.is_some(),
        )
    }

    pub fn start_event_pump(&mut self, ctx: eframe::egui::Context) {
        if self.pump.is_some() {
            return;
        }
        let keep_running = Arc::new(AtomicBool::new(true));
        let running = keep_running.clone();
        let sender = self.sender.clone();
        let repaint = ctx.clone();
        let hotkey_id = self.hotkey_id;
        let hotkeys = global_hotkey::GlobalHotKeyEvent::receiver().clone();
        let menus = MenuEvent::receiver().clone();
        let tray_events = TrayIconEvent::receiver().clone();
        let Some(listener) = self.instance_listener.take() else {
            return;
        };
        let join = thread::Builder::new()
            .name("drift-native-events".to_owned())
            .spawn(move || {
                while running.load(Ordering::Relaxed) {
                    while let Ok(stream) = listener.accept() {
                        let mut line = String::new();
                        let mut limited = stream.take(256);
                        if limited.read_to_string(&mut line).is_ok()
                            && let Some(command) = InstanceCommand::decode(&line)
                        {
                            let _ = sender.send(command.into());
                            repaint.request_repaint();
                        }
                    }
                    while let Ok(event) = hotkeys.try_recv() {
                        if Some(event.id) == hotkey_id
                            && event.state == global_hotkey::HotKeyState::Pressed
                        {
                            let _ = sender.send(AppEvent::Toggle);
                            repaint.request_repaint();
                        }
                    }
                    while let Ok(event) = menus.try_recv() {
                        let event = match event.id().as_ref() {
                            "open" => Some(AppEvent::Show),
                            "toggle-pause" => Some(AppEvent::TogglePause),
                            "toggle-autostart" => Some(AppEvent::ToggleAutostart),
                            "quit" => Some(AppEvent::Quit),
                            _ => None,
                        };
                        if let Some(event) = event {
                            let _ = sender.send(event);
                            repaint.request_repaint();
                        }
                    }
                    while let Ok(event) = tray_events.try_recv() {
                        if let TrayIconEvent::Click {
                            button: tray_icon::MouseButton::Left,
                            button_state: tray_icon::MouseButtonState::Up,
                            ..
                        } = event
                        {
                            let _ = sender.send(AppEvent::Toggle);
                            repaint.request_repaint();
                        }
                    }
                    // Wake the UI loop even while hidden so inbox changes are
                    // drained (and notifications sent) without reopening Drift.
                    repaint.request_repaint();
                    thread::sleep(Duration::from_millis(25));
                }
            })
            .expect("could not start native event pump");
        self.pump = Some(EventPump {
            keep_running,
            join: Some(join),
        });
    }

    pub fn set_paused(&self, paused: bool) {
        self.pause_item.set_checked(paused);
        self.pause_item.set_text(if paused {
            "Resume watching"
        } else {
            "Pause watching"
        });
    }

    pub fn set_autostart(&self, enabled: bool) {
        self.autostart_item.set_checked(enabled);
    }

    pub fn set_status(&self, status: &AppStatus) {
        self.set_paused(status.paused);
        self.set_autostart(status.autostart_enabled);
        let tooltip = if status.paused {
            if status.inbox_count > 0 {
                format!("Drift — paused · {} to review", status.inbox_count)
            } else {
                "Drift — paused".to_owned()
            }
        } else if status.inbox_count > 0 {
            format!("Drift · {} to review", status.inbox_count)
        } else {
            "Drift".to_owned()
        };
        let _ = self.tray.set_tooltip(Some(tooltip));
    }
}

pub fn acquire_instance(
    name: &str,
    command: Option<&InstanceCommand>,
) -> io::Result<Option<Listener>> {
    let socket_name = name.to_ns_name::<GenericNamespaced>()?;
    match ListenerOptions::new()
        .name(socket_name)
        .nonblocking(ListenerNonblockingMode::Accept)
        .create_sync()
    {
        Ok(listener) => Ok(Some(listener)),
        Err(bind_error) => {
            let socket_name = name.to_ns_name::<GenericNamespaced>()?;
            if let Ok(mut stream) = Stream::connect(socket_name) {
                if let Some(command) = command {
                    stream.write_all(command.encode().as_bytes())?;
                }
                Ok(None)
            } else {
                Err(bind_error)
            }
        }
    }
}

struct EventPump {
    keep_running: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
}

impl Drop for EventPump {
    fn drop(&mut self) {
        self.keep_running.store(false, Ordering::Relaxed);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn tray_icon() -> Icon {
    let bytes = include_bytes!("../icons/icon32.png");
    let image = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .expect("invalid tray icon")
        .decode()
        .expect("could not decode tray icon")
        .into_rgba8();
    let (width, height) = image.dimensions();
    Icon::from_rgba(image.into_raw(), width, height).expect("invalid tray icon pixels")
}
