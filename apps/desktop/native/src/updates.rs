//! In-app updates from GitHub Releases.
//!
//! Release CI signs each update package with cargo-packager's minisign key and
//! publishes a `latest.json` manifest beside it. This module checks that
//! manifest, downloads and verifies the matching package, and installs it
//! through `cargo-packager-updater`. Builds without `DRIFT_UPDATE_PUBKEY` fall
//! back to linking to the GitHub release.

use std::cell::Cell;
#[cfg(any(target_os = "macos", target_os = "windows", test))]
use std::path::Path;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cargo_packager_updater::semver::Version;
use cargo_packager_updater::{Config, UpdaterBuilder};
use serde::Deserialize;

pub use cargo_packager_updater::Update;

pub const AUTHOR: &str = "juliusechndr";
pub const AUTHOR_URL: &str = "https://github.com/juliusechndr";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

pub const RELEASES_URL: &str = "https://github.com/juliusechndr/drift/releases";

const LATEST_RELEASE_URL: &str = "https://api.github.com/repos/juliusechndr/drift/releases/latest";
const UPDATE_MANIFEST_URL: &str =
    "https://github.com/juliusechndr/drift/releases/latest/download/latest.json";

const CHECK_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);

/// The public minisign key that verifies update packages. It is injected at
/// build time from the repository's `DRIFT_UPDATE_PUBKEY` Actions variable so
/// forks and local development builds can build without a key.
fn update_pubkey() -> Option<&'static str> {
    option_env!("DRIFT_UPDATE_PUBKEY")
        .map(str::trim)
        .filter(|key| !key.is_empty())
}

/// Whether this build was compiled with an update signing key.
pub fn updater_configured() -> bool {
    update_pubkey().is_some()
}

/// Automatic background checks run only in configured release builds.
pub fn automatic_checks_supported() -> bool {
    !cfg!(debug_assertions) && updater_configured()
}

/// User-facing state of the update checker and installer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    /// A verified, compatible update is known but has not been downloaded yet.
    Available {
        version: String,
    },
    Downloading {
        version: String,
        downloaded: u64,
        total: Option<u64>,
    },
    /// The verified package is in memory and ready to install.
    Ready {
        version: String,
    },
    /// A newer release exists, but this installation must be updated manually.
    Manual {
        version: String,
        reason: String,
    },
    Installing {
        version: String,
    },
    Installed {
        version: String,
    },
    Failed {
        summary: String,
        detail: String,
    },
}

/// Result of checking GitHub for a newer version.
#[derive(Debug)]
pub enum AvailableUpdate {
    /// A compatible, signed package can be downloaded and installed in-app.
    Updatable(Box<Update>),
    /// A newer release exists, but the user must download it from GitHub.
    Manual { version: String, reason: String },
}

/// Events sent from update worker threads to the UI thread.
#[derive(Debug)]
#[allow(dead_code)] // The install worker only runs on macOS and Linux.
pub enum UpdateEvent {
    Checked {
        automatic: bool,
        result: Result<Option<AvailableUpdate>, String>,
    },
    Progress {
        version: String,
        downloaded: u64,
        total: Option<u64>,
    },
    Downloaded {
        update: Box<Update>,
        bytes: Vec<u8>,
    },
    DownloadFailed {
        version: String,
        error: String,
    },
    Installed {
        version: String,
    },
    InstallFailed {
        version: String,
        error: String,
    },
}

/// Work the main function performs once the UI and service have shut down.
#[allow(dead_code)] // Each variant is only constructed on its own platform.
pub enum UpdateExit {
    /// Windows: run the verified NSIS installer and let it relaunch Drift.
    Install { update: Box<Update>, bytes: Vec<u8> },
    /// macOS/Linux: the new bundle is already in place; start it again.
    Relaunch,
}

pub type UpdateExitHandle = Arc<Mutex<Option<UpdateExit>>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InstallSupport {
    Supported,
    Unsupported(String),
}

/// Whether this running copy can replace itself with an in-app update.
pub fn install_support() -> InstallSupport {
    if cfg!(debug_assertions) {
        return InstallSupport::Unsupported(
            "This development build can't install updates itself. Download a release from GitHub instead."
                .to_owned(),
        );
    }
    platform_install_support()
}

/// Checks GitHub for a newer release and decides whether it can be installed
/// by this copy of Drift.
pub fn check_for_update() -> Result<Option<AvailableUpdate>, String> {
    let current =
        Version::parse(CURRENT_VERSION).map_err(|error| format!("invalid app version: {error}"))?;
    match update_pubkey() {
        Some(pubkey) => check_manifest(current, pubkey),
        None => check_release_api(current),
    }
}

fn check_manifest(current: Version, pubkey: &str) -> Result<Option<AvailableUpdate>, String> {
    let endpoint = UPDATE_MANIFEST_URL
        .parse()
        .map_err(|error| format!("invalid update manifest URL: {error}"))?;
    let config = Config {
        endpoints: vec![endpoint],
        pubkey: pubkey.to_owned(),
        windows: None,
    };
    let updater = UpdaterBuilder::new(current, config)
        .header("User-Agent", format!("drift-desktop/{CURRENT_VERSION}"))
        .map_err(|error| format!("could not prepare update check: {error}"))?
        .timeout(CHECK_TIMEOUT)
        .build()
        .map_err(|error| format!("could not prepare update check: {error}"))?;
    let update = updater
        .check()
        .map_err(|error| format!("could not check GitHub for updates: {error}"))?;
    let Some(update) = update else {
        return Ok(None);
    };
    if update.download_url.scheme() != "https" {
        return Err("GitHub returned an update package URL that isn't HTTPS".to_owned());
    }

    let version = version_label(&update.version);
    match install_support() {
        InstallSupport::Supported => Ok(Some(AvailableUpdate::Updatable(Box::new(update)))),
        InstallSupport::Unsupported(reason) => {
            Ok(Some(AvailableUpdate::Manual { version, reason }))
        }
    }
}

fn check_release_api(current: Version) -> Result<Option<AvailableUpdate>, String> {
    let agent = ureq::AgentBuilder::new().timeout(CHECK_TIMEOUT).build();
    let response = agent
        .get(LATEST_RELEASE_URL)
        .set("Accept", "application/vnd.github+json")
        .set("User-Agent", &format!("drift-desktop/{CURRENT_VERSION}"))
        .call()
        .map_err(|error| format!("could not check GitHub for updates: {error}"))?;
    let body = response
        .into_string()
        .map_err(|error| format!("could not read GitHub's response: {error}"))?;
    let (tag_name, _) = parse_release(&body)?;
    let current = current.to_string();
    let available = evaluate(&current, &tag_name)?;
    Ok(available.map(|version| AvailableUpdate::Manual {
        version,
        reason: "Automatic updates aren't enabled in this build. Download the latest release from GitHub."
            .to_owned(),
    }))
}

/// Format an update version for display and release-page links.
pub fn version_label(version: &str) -> String {
    let trimmed = version.trim();
    if let Some(stripped) = trimmed.strip_prefix(['v', 'V']) {
        format!("v{stripped}")
    } else {
        format!("v{trimmed}")
    }
}

/// The GitHub release page for an update version.
pub fn release_url(version: &str) -> String {
    format!("{RELEASES_URL}/tag/{}", version_label(version))
}

/// Downloads a package and verifies its signature. The returned bytes are only
/// safe to install after this succeeds.
pub fn download_update(
    update: &Update,
    on_progress: impl Fn(u64, Option<u64>),
) -> Result<Vec<u8>, String> {
    let mut update = update.clone();
    update.timeout = Some(DOWNLOAD_TIMEOUT);
    let downloaded = Cell::new(0_u64);
    update
        .download_extended(
            |chunk, total| {
                downloaded.set(downloaded.get().saturating_add(chunk as u64));
                on_progress(downloaded.get(), total);
            },
            || {},
        )
        .map_err(|error| format!("Could not download or verify the update: {error}"))
}

/// Installs a package returned by [`download_update`]. On Windows this spawns
/// the NSIS installer and exits the current process; on macOS and Linux it
/// replaces the running bundle or AppImage and returns.
pub fn install_update(update: &Update, bytes: Vec<u8>) -> Result<(), String> {
    update
        .install(bytes)
        .map_err(|error| format!("Could not install the update: {error}"))
}

/// Starts the newly installed copy of Drift. The caller must have already
/// dropped the previous app, including its single-instance listener.
pub fn relaunch() {
    let Some(executable) = relaunch_executable() else {
        tracing::error!("could not determine which executable to relaunch after updating");
        return;
    };
    match std::process::Command::new(&executable)
        .arg("--hidden")
        .spawn()
    {
        Ok(_) => tracing::info!(path = %executable.display(), "relaunched updated Drift"),
        Err(error) => {
            tracing::error!(%error, path = %executable.display(), "could not relaunch updated Drift");
        }
    }
}

fn relaunch_executable() -> Option<PathBuf> {
    #[cfg(target_os = "linux")]
    if let Some(appimage) = appimage_path() {
        return Some(appimage);
    }
    std::env::current_exe().ok()
}

#[cfg(target_os = "linux")]
fn platform_install_support() -> InstallSupport {
    if appimage_path().is_some() {
        InstallSupport::Supported
    } else {
        InstallSupport::Unsupported(
            "Automatic updates are available for the AppImage build. If you installed Drift with a package manager, download the latest package from GitHub."
                .to_owned(),
        )
    }
}

#[cfg(target_os = "linux")]
fn appimage_path() -> Option<PathBuf> {
    appimage_from_value(std::env::var_os("APPIMAGE")).filter(|path| path.is_file())
}

#[cfg(any(target_os = "linux", test))]
fn appimage_from_value(value: Option<std::ffi::OsString>) -> Option<PathBuf> {
    let value = value?;
    if value.is_empty() {
        return None;
    }
    let path = PathBuf::from(value);
    path.is_absolute().then_some(path)
}

#[cfg(target_os = "macos")]
fn platform_install_support() -> InstallSupport {
    let Ok(executable) = std::env::current_exe() else {
        return InstallSupport::Unsupported(
            "Couldn't determine where Drift is installed. Download the latest release from GitHub."
                .to_owned(),
        );
    };
    let bundle = match macos_bundle_for_exe(&executable) {
        Ok(bundle) => bundle,
        Err(reason) => return InstallSupport::Unsupported(reason),
    };
    let path = bundle.to_string_lossy();
    if path.contains("/AppTranslocation/") || path.starts_with("/Volumes/") {
        return InstallSupport::Unsupported(
            "Drift is running from a disk image or temporary location. Move Drift to Applications, then try again."
                .to_owned(),
        );
    }
    InstallSupport::Supported
}

#[cfg(any(target_os = "macos", test))]
fn macos_bundle_for_exe(executable: &Path) -> Result<PathBuf, String> {
    executable
        .ancestors()
        .find(|ancestor| ancestor.extension().is_some_and(|extension| extension == "app"))
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            "Automatic updates need Drift to be running from its Drift.app bundle. Download the latest release from GitHub."
                .to_owned()
        })
}

#[cfg(target_os = "windows")]
fn platform_install_support() -> InstallSupport {
    let Ok(executable) = std::env::current_exe() else {
        return InstallSupport::Unsupported(
            "Couldn't determine where Drift is installed. Download the latest installer from GitHub."
                .to_owned(),
        );
    };
    if windows_registered_install_dirs()
        .iter()
        .any(|install_dir| windows_install_matches(&executable, install_dir))
    {
        InstallSupport::Supported
    } else {
        InstallSupport::Unsupported(
            "This copy wasn't installed with the Drift installer. Download the latest installer from GitHub."
                .to_owned(),
        )
    }
}

#[cfg(target_os = "windows")]
fn windows_registered_install_dirs() -> Vec<PathBuf> {
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};

    const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\Drift";
    let mut directories = Vec::new();
    for root in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let Ok(key) = RegKey::predef(root).open_subkey(UNINSTALL_KEY) else {
            continue;
        };
        let Ok(location) = key.get_value::<String, _>("InstallLocation") else {
            continue;
        };
        let location = location.trim().trim_matches('"').trim();
        if !location.is_empty() {
            directories.push(PathBuf::from(location));
        }
    }
    directories
}

#[cfg(target_os = "windows")]
fn windows_install_matches(executable: &Path, install_dir: &Path) -> bool {
    let Some(parent) = executable.parent() else {
        return false;
    };
    match (
        std::fs::canonicalize(parent),
        std::fs::canonicalize(install_dir),
    ) {
        (Ok(actual), Ok(expected)) => actual == expected,
        _ => {
            let actual = parent.to_string_lossy();
            let expected = install_dir.to_string_lossy();
            actual
                .trim_end_matches(['\\', '/'])
                .eq_ignore_ascii_case(expected.trim_end_matches(['\\', '/']))
        }
    }
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn platform_install_support() -> InstallSupport {
    InstallSupport::Unsupported(
        "Automatic updates aren't available on this platform. Download the latest release from GitHub."
            .to_owned(),
    )
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
}

fn parse_release(body: &str) -> Result<(String, String), String> {
    let release: Release =
        serde_json::from_str(body).map_err(|error| format!("invalid GitHub response: {error}"))?;
    Ok((release.tag_name, release.html_url))
}

fn evaluate(current: &str, tag_name: &str) -> Result<Option<String>, String> {
    let current =
        Version::parse(current).map_err(|error| format!("invalid app version: {error}"))?;
    let tag = tag_name.trim();
    let latest = Version::parse(tag.trim_start_matches(['v', 'V']))
        .map_err(|error| format!("invalid release tag: {error}"))?;
    if latest > current {
        Ok(Some(version_label(tag)))
    } else {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_latest_release_response() {
        let body = r#"{
            "tag_name": "v0.1.2",
            "html_url": "https://github.com/juliusechndr/drift/releases/tag/v0.1.2",
            "name": "Drift v0.1.2"
        }"#;
        let (tag, url) = parse_release(body).unwrap();
        assert_eq!(tag, "v0.1.2");
        assert_eq!(
            url,
            "https://github.com/juliusechndr/drift/releases/tag/v0.1.2"
        );
    }

    #[test]
    fn rejects_malformed_release_responses() {
        assert!(parse_release("not json").is_err());
        assert!(parse_release(r#"{"tag_name": "v0.1.2"}"#).is_err());
    }

    #[test]
    fn newer_tag_reports_an_available_update() {
        let state = evaluate("0.1.1", "v0.1.2").unwrap();
        assert_eq!(state, Some("v0.1.2".to_owned()));
    }

    #[test]
    fn same_or_older_tag_is_up_to_date() {
        assert_eq!(evaluate("0.1.1", "v0.1.1").unwrap(), None);
        assert_eq!(evaluate("0.1.1", "v0.1.0").unwrap(), None);
        assert_eq!(evaluate("0.1.1", "0.1.1").unwrap(), None);
    }

    #[test]
    fn invalid_tags_and_versions_fail_cleanly() {
        assert!(evaluate("0.1.1", "nightly").is_err());
        assert!(evaluate("not-a-version", "v0.1.2").is_err());
    }

    #[test]
    fn parses_the_release_manifest_for_this_platform() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let target = cargo_packager_updater::target().expect("supported test platform");
        let format = if target.starts_with("windows-") {
            "nsis"
        } else if target.starts_with("macos-") {
            "app"
        } else {
            "appimage"
        };
        let body = format!(
            r#"{{"version":"9.9.9","platforms":{{"{target}":{{"signature":"c2ln","url":"https://example.test/drift-package","format":"{format}"}}}}}}"#
        );
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0_u8; 2048];
            let _ = stream.read(&mut request);
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(response.as_bytes()).unwrap();
        });

        let config = Config {
            endpoints: vec![format!("http://{address}/latest.json").parse().unwrap()],
            pubkey: "test-pubkey".to_owned(),
            windows: None,
        };
        let update = UpdaterBuilder::new(Version::parse("0.2.1").unwrap(), config)
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap()
            .check()
            .unwrap()
            .expect("newer version offered");
        assert_eq!(update.version, "9.9.9");
        assert_eq!(update.format.to_string(), format);
        assert_eq!(update.signature, "c2ln");
        assert_eq!(
            update.download_url.as_str(),
            "https://example.test/drift-package"
        );
        server.join().unwrap();
    }

    #[test]
    fn version_labels_always_have_one_leading_v() {
        assert_eq!(version_label("0.2.1"), "v0.2.1");
        assert_eq!(version_label("v0.2.1"), "v0.2.1");
        assert_eq!(version_label("V0.2.1"), "v0.2.1");
        assert_eq!(
            release_url("0.2.1"),
            "https://github.com/juliusechndr/drift/releases/tag/v0.2.1"
        );
    }

    #[test]
    fn macos_bundle_is_found_from_the_executable_path() {
        let executable = Path::new("/Applications/Drift.app/Contents/MacOS/drift-desktop");
        assert_eq!(
            macos_bundle_for_exe(executable).unwrap(),
            PathBuf::from("/Applications/Drift.app")
        );
        assert!(macos_bundle_for_exe(Path::new("/usr/local/bin/drift-desktop")).is_err());
    }

    #[test]
    fn appimage_paths_must_be_absolute_and_non_empty() {
        assert_eq!(appimage_from_value(None), None);
        assert_eq!(appimage_from_value(Some(std::ffi::OsString::new())), None);
        assert_eq!(
            appimage_from_value(Some(std::ffi::OsString::from("relative.AppImage"))),
            None
        );
        let absolute = if cfg!(windows) {
            r"C:\Users\user\Applications\Drift.AppImage"
        } else {
            "/home/user/Applications/Drift.AppImage"
        };
        assert_eq!(
            appimage_from_value(Some(std::ffi::OsString::from(absolute))),
            Some(PathBuf::from(absolute))
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_install_location_matches_case_insensitively() {
        let executable = Path::new(r"C:\Users\Test\AppData\Local\Drift\drift-desktop.exe");
        let install_dir = Path::new(r"c:\users\test\appdata\local\drift\");
        assert!(windows_install_matches(executable, install_dir));
        assert!(!windows_install_matches(
            executable,
            Path::new(r"C:\Users\Test\Downloads\Drift")
        ));
    }
}
