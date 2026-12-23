//! Reads the operating system's accent color, where the platform exposes one.

/// The OS accent color as RGB, or `None` when unavailable (callers fall back
/// to the Drift brand accent).
#[cfg(windows)]
pub fn system_accent() -> Option<(u8, u8, u8)> {
    use winreg::RegKey;
    use winreg::enums::HKEY_CURRENT_USER;

    let split = |argb: u32| {
        (
            ((argb >> 16) & 0xFF) as u8,
            ((argb >> 8) & 0xFF) as u8,
            (argb & 0xFF) as u8,
        )
    };

    // The DWM colorization color is the accent Windows actually paints with;
    // AccentColorMenu can hold a stale value from a previous choice.
    if let Ok(dwm) =
        RegKey::predef(HKEY_CURRENT_USER).open_subkey(r"Software\Microsoft\Windows\DWM")
        && let Ok(colorization) = dwm.get_value::<u32, _>("ColorizationColor")
        && colorization & 0x00FF_FFFF != 0
    {
        return Some(split(colorization));
    }

    let key = RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Accent")
        .ok()?;
    let menu: u32 = key.get_value("AccentColorMenu").ok()?;
    Some(split(menu))
}

/// macOS stores the chosen accent as an index into the standard Apple palette.
#[cfg(target_os = "macos")]
pub fn system_accent() -> Option<(u8, u8, u8)> {
    let output = std::process::Command::new("defaults")
        .args(["read", "-g", "AppleAccentColor"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    match text.trim() {
        "-1" => Some((142, 142, 147)), // Graphite
        "0" => Some((0, 122, 255)),    // Blue
        "1" => Some((175, 82, 222)),   // Purple
        "2" => Some((255, 45, 85)),    // Pink
        "3" => Some((255, 59, 48)),    // Red
        "4" => Some((255, 149, 0)),    // Orange
        "5" => Some((255, 204, 2)),    // Yellow
        "6" => Some((52, 199, 89)),    // Green
        _ => None,
    }
}

/// Linux has no standard accent-color API (the settings portal only reports
/// light/dark), so Drift keeps its brand accent there.
#[cfg(not(any(windows, target_os = "macos")))]
pub fn system_accent() -> Option<(u8, u8, u8)> {
    None
}
