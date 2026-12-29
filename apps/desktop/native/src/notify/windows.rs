//! Windows toast notifications with protocol-based actions.
//!
//! Unpackaged desktop apps need a registered AppUserModelID (a Start Menu
//! shortcut carrying the AUMID) before Windows will show their toasts. Buttons
//! and body clicks use `activationType="protocol"` so Windows launches
//! `drift-desktop.exe <uri>`; the single-instance socket then forwards the
//! action to the running app. That also works from Action Center after the
//! original toast timed out, and after Drift was restarted.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::Data::Xml::Dom::XmlDocument;
use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
use windows::Win32::Foundation::{E_OUTOFMEMORY, PROPERTYKEY};
use windows::Win32::System::Com::StructuredStorage::{PROPVARIANT, PropVariantClear};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx,
    CoTaskMemAlloc, CoUninitialize, IPersistFile,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    IShellLinkW, SHCNE_UPDATEITEM, SHCNF_PATHW, SHChangeNotify,
    SetCurrentProcessExplicitAppUserModelID, ShellLink,
};
use windows::core::{GUID, HSTRING, Interface, PCWSTR, PWSTR};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

use super::{NotificationStatus, Toast, WINDOWS_TOAST_BUTTONS};
use crate::events::action_uri;

const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
    fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
    pid: 5,
};

struct Identity {
    aumid: &'static str,
    scheme: &'static str,
    display_name: &'static str,
    folder: &'static str,
}

fn identity() -> Identity {
    if cfg!(debug_assertions) {
        Identity {
            aumid: "com.slipperydrunk.drift.dev",
            scheme: "drift-dev",
            display_name: "Drift Dev",
            folder: "Drift Dev",
        }
    } else {
        Identity {
            aumid: "com.slipperydrunk.drift",
            scheme: "drift",
            display_name: "Drift",
            folder: "Drift",
        }
    }
}

static REGISTERED: OnceLock<Result<(), String>> = OnceLock::new();

/// Registers the per-user shortcut, AppUserModelID metadata and protocol handler.
/// Uses a short-lived STA thread so callers never need to worry about COM state.
pub fn prepare() -> Result<(), String> {
    let identity = identity();
    let aumid = wide(identity.aumid);
    unsafe { SetCurrentProcessExplicitAppUserModelID(PCWSTR(aumid.as_ptr())) }
        .map_err(|error| format!("could not set Drift's app identity: {error}"))?;
    REGISTERED
        .get_or_init(|| {
            std::thread::Builder::new()
                .name("drift-notify-register".to_owned())
                .spawn(register_identity)
                .map_err(|error| format!("could not start notification registration: {error}"))?
                .join()
                .map_err(|_| "notification registration thread panicked".to_owned())?
        })
        .clone()
}

fn register_identity() -> Result<(), String> {
    let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    if com.is_err() {
        return Err(format!(
            "could not initialize COM for notification registration: {com:?}"
        ));
    }
    let result = register_identity_inner();
    unsafe { CoUninitialize() };
    result
}

fn register_identity_inner() -> Result<(), String> {
    let identity = identity();
    let exe = std::env::current_exe()
        .map_err(|error| format!("could not find the Drift executable: {error}"))?;
    let exe = exe.to_string_lossy().into_owned();

    register_protocol(&identity, &exe)?;
    register_app_metadata(&identity, &exe)?;
    register_shortcut(&identity, &exe)?;
    Ok(())
}

fn register_protocol(identity: &Identity, exe: &str) -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (key, _) = hkcu
        .create_subkey(format!(r"Software\Classes\{}", identity.scheme))
        .map_err(|error| format!("could not register Drift's notification protocol: {error}"))?;
    key.set_value("", &format!("URL:Drift {}", identity.display_name))
        .map_err(|error| format!("could not write notification protocol: {error}"))?;
    key.set_value("URL Protocol", &"")
        .map_err(|error| format!("could not write notification protocol: {error}"))?;
    let (command, _) = key
        .create_subkey(r"shell\open\command")
        .map_err(|error| format!("could not register notification command: {error}"))?;
    command
        .set_value("", &format!("\"{exe}\" \"%1\""))
        .map_err(|error| format!("could not write notification command: {error}"))?;
    Ok(())
}

fn register_app_metadata(identity: &Identity, exe: &str) -> Result<(), String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let key_path = format!(r"Software\Classes\AppUserModelId\{}", identity.aumid);
    let (key, _) = hkcu
        .create_subkey(key_path)
        .map_err(|error| format!("could not register Drift's app identity: {error}"))?;
    key.set_value("DisplayName", &identity.display_name)
        .map_err(|error| format!("could not write Drift's app name: {error}"))?;
    if let Some(icon) = notification_icon_path() {
        key.set_value("IconUri", &icon.to_string_lossy().into_owned())
            .map_err(|error| format!("could not write Drift's notification icon: {error}"))?;
    } else {
        key.set_value("IconUri", &exe)
            .map_err(|error| format!("could not write Drift's notification icon: {error}"))?;
    }
    let _ = key.set_value("ShowInSettings", &1u32);
    Ok(())
}

fn notification_icon_path() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let dir = PathBuf::from(local).join("Drift");
    std::fs::create_dir_all(&dir).ok()?;
    let name = if cfg!(debug_assertions) {
        "drift-notify-dev.png"
    } else {
        "drift-notify.png"
    };
    let path = dir.join(name);
    let bytes = include_bytes!("../../icons/icon.png");
    if std::fs::read(&path).ok().as_deref() != Some(bytes.as_slice()) {
        std::fs::write(&path, bytes).ok()?;
    }
    Some(path)
}

fn register_shortcut(identity: &Identity, exe: &str) -> Result<(), String> {
    let appdata = std::env::var_os("APPDATA").ok_or_else(|| {
        "APPDATA is not set, so the Start Menu shortcut cannot be created".to_owned()
    })?;
    let dir = PathBuf::from(appdata)
        .join(r"Microsoft\Windows\Start Menu\Programs")
        .join(identity.folder);
    std::fs::create_dir_all(&dir)
        .map_err(|error| format!("could not create Drift's Start Menu folder: {error}"))?;
    let path = dir.join(format!("{}.lnk", identity.display_name));
    write_shortcut(&path, exe, identity.aumid, identity.display_name)
        .map_err(|error| format!("could not create Drift's notification shortcut: {error}"))
}

fn write_shortcut(
    path: &Path,
    exe: &str,
    aumid: &str,
    display_name: &str,
) -> windows::core::Result<()> {
    let link: IShellLinkW = unsafe { CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)? };
    let exe_w = wide(exe);
    let desc_w = wide(display_name);
    unsafe {
        link.SetPath(PCWSTR(exe_w.as_ptr()))?;
        link.SetDescription(PCWSTR(desc_w.as_ptr()))?;
        link.SetIconLocation(PCWSTR(exe_w.as_ptr()), 0)?;
    }

    let store: IPropertyStore = link.cast()?;
    let mut value = propvariant_string(aumid)?;
    let result = unsafe {
        store
            .SetValue(&PKEY_APP_USER_MODEL_ID, &value)
            .and_then(|()| store.Commit())
    };
    unsafe {
        let _ = PropVariantClear(&mut value);
    }
    result?;

    let persist: IPersistFile = link.cast()?;
    let path_w = wide(&path.to_string_lossy());
    let result = unsafe { persist.Save(PCWSTR(path_w.as_ptr()), true) };
    if result.is_ok() {
        unsafe {
            SHChangeNotify(
                SHCNE_UPDATEITEM,
                SHCNF_PATHW,
                Some(path_w.as_ptr().cast()),
                None,
            );
        }
    }
    result
}

fn propvariant_string(text: &str) -> windows::core::Result<PROPVARIANT> {
    let wide_text: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide_text.len() * std::mem::size_of::<u16>();
    let allocation = unsafe { CoTaskMemAlloc(bytes) } as *mut u16;
    if allocation.is_null() {
        return Err(windows::core::Error::from(E_OUTOFMEMORY));
    }
    unsafe {
        std::ptr::copy_nonoverlapping(wide_text.as_ptr(), allocation, wide_text.len());
    }
    let mut value = PROPVARIANT::default();
    unsafe {
        let inner = &mut *value.Anonymous.Anonymous;
        inner.vt = VT_LPWSTR;
        inner.Anonymous.pwszVal = PWSTR(allocation);
    }
    Ok(value)
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Reads reliable Windows policy blocks for toast notifications.
///
/// The legacy `PushNotifications\ToastEnabled` value is deliberately not used:
/// Windows 11 keeps the real global toggle elsewhere and can leave that value
/// stale (including `0` while notifications are enabled), which produced false
/// "blocked" warnings. Policy blocks are authoritative.
pub fn system_status() -> NotificationStatus {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let hklm = RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE);
    let blocked_by_policy = [&hkcu, &hklm].into_iter().any(|root| {
        root.open_subkey(r"Software\Policies\Microsoft\Windows\CurrentVersion\PushNotifications")
            .ok()
            .and_then(|key| {
                key.get_value::<u32, _>("NoToastApplicationNotification")
                    .ok()
            })
            == Some(1)
    });
    if blocked_by_policy {
        return NotificationStatus {
            available: false,
            message: Some(
                "A Windows policy blocks app notifications. Ask your administrator to allow them."
                    .to_owned(),
            ),
        };
    }
    NotificationStatus::available()
}

pub fn show(toast: &Toast) {
    if let Err(error) = prepare() {
        tracing::warn!(%error, "notification registration failed");
    }
    let identity = identity();
    let xml = build_toast_xml(toast, &identity);
    match show_xml(identity.aumid, &xml) {
        Ok(()) => tracing::info!(title = %toast.title, "notification shown"),
        Err(error) => tracing::warn!(%error, title = %toast.title, "could not show notification"),
    }
}

fn show_xml(aumid: &str, xml: &str) -> windows::core::Result<()> {
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(xml))?;
    let notification = ToastNotification::CreateToastNotification(&document)?;
    let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(aumid))?;
    notifier.Show(&notification)
}

/// Builds the `<toast>` XML. Kept separate so escaping and activation attributes
/// can be unit-tested without touching the Windows notification service.
fn build_toast_xml(toast: &Toast, identity: &Identity) -> String {
    let mut xml = String::from("<toast duration=\"long\"");
    if let Some(action) = toast.default_action {
        xml.push_str(&format!(
            " activationType=\"protocol\" launch=\"{}\"",
            escape_xml(&action_uri(action, identity.scheme))
        ));
    }
    xml.push_str("><visual><binding template=\"ToastGeneric\">");
    push_text(&mut xml, 1, &toast.title);
    for (index, line) in toast.lines.iter().take(2).enumerate() {
        push_text(&mut xml, index + 2, line);
    }
    xml.push_str("</binding></visual>");
    let buttons: Vec<_> = toast.buttons.iter().take(WINDOWS_TOAST_BUTTONS).collect();
    if !buttons.is_empty() {
        xml.push_str("<actions>");
        for button in buttons {
            xml.push_str(&format!(
                "<action content=\"{}\" arguments=\"{}\" activationType=\"protocol\"/>",
                escape_xml(&button.label),
                escape_xml(&action_uri(button.action, identity.scheme))
            ));
        }
        xml.push_str("</actions>");
    }
    xml.push_str("</toast>");
    xml
}

fn push_text(xml: &mut String, id: usize, text: &str) {
    xml.push_str(&format!("<text id=\"{id}\">{}</text>", escape_xml(text)));
}

fn escape_xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            // XML 1.0 does not allow these control characters.
            '\t' | '\n' | '\r' => escaped.push(character),
            c if c.is_control() => {}
            c => escaped.push(c),
        }
    }
    escaped
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::events::{NotifyAction, NotifyActionKind};

    fn toast() -> Toast {
        Toast::new("Report & <draft>.pdf", "New file in Downloads · 2.4 MB")
            .line("Suggested: ~/Documents/Finance · Invoices")
            .default_action(NotifyAction::new(NotifyActionKind::Review, 42))
            .button("File", NotifyAction::new(NotifyActionKind::File, 42))
            .button("Choose", NotifyAction::new(NotifyActionKind::Choose, 42))
            .button("Ignore", NotifyAction::new(NotifyActionKind::Ignore, 42))
            .button("Trash", NotifyAction::new(NotifyActionKind::Trash, 42))
            .button("Open", NotifyAction::new(NotifyActionKind::Open, 42))
    }

    #[test]
    fn xml_uses_protocol_activation_and_escapes_text() {
        let xml = build_toast_xml(&toast(), &identity());
        assert!(xml.starts_with(
            "<toast duration=\"long\" activationType=\"protocol\" launch=\"drift-dev://review/42\">"
        ));
        assert!(xml.contains("<text id=\"1\">Report &amp; &lt;draft&gt;.pdf</text>"));
        assert!(xml.contains("<action content=\"File\" arguments=\"drift-dev://file/42\" activationType=\"protocol\"/>"));
        assert!(xml.contains("<action content=\"Choose\" arguments=\"drift-dev://choose/42\" activationType=\"protocol\"/>"));
        assert!(xml.contains("<actions>"));
        // Four buttons stay readable inline; the fifth stays available on
        // platforms with more space and through Review in Drift.
        assert!(!xml.contains("content=\"Open\""));
        assert_eq!(xml.matches("<action ").count(), WINDOWS_TOAST_BUTTONS);
    }

    #[test]
    fn xml_without_actions_has_no_activation_or_actions_element() {
        let toast = Toast::new("Test", "Line one").line("Line two");
        let xml = build_toast_xml(&toast, &identity());
        assert!(xml.starts_with("<toast duration=\"long\">"));
        assert!(!xml.contains("activationType"));
        assert!(!xml.contains("<actions>"));
        assert!(xml.contains("<text id=\"2\">Line one</text>"));
        assert!(xml.contains("<text id=\"3\">Line two</text>"));
    }

    #[test]
    fn xml_escapes_quotes_in_attributes() {
        let escaped = escape_xml("a\"b'c&d<e>f");
        assert_eq!(escaped, "a&quot;b&apos;c&amp;d&lt;e&gt;f");
    }
}
