# Drift — a calm inbox for your Downloads folder

![Drift inbox showing rule suggestions for new files in your Downloads folder](docs/assets/screenshot-inbox.png)

**Drift is a local, rule-based file organizer for Windows, macOS, and Linux.** It lives in your tray or menu bar and watches the folders where downloads, screenshots, and documents pile up — Downloads, Desktop, a synced folder. When a new file finishes arriving, Drift matches it against your rules and suggests where it should go. Nothing moves without your approval, collisions never overwrite anything, and every move or trash can be undone. When no rule fits, pick a folder once and Drift offers to remember the choice as a rule.

## Why Drift?

- **Private and local-first.** No account, cloud service, or telemetry - your files, suggestions, and rules stay on your machine. Automatic update checks contact GitHub Releases and can be turned off in Settings.
- **Rules you can edit in the app.** Build rules visually: match by file type, extension, part of the name, size, or a filename pattern, and send matches to a folder (with an optional year subfolder). Advanced options include regex, glob, renaming, and `{{home}}`/`{{year}}` destination templates.
- **Suggest, then approve.** New files wait in an Inbox until you press `Enter`, choose a folder, or ignore them. Manual choices can be remembered with one click as a rule.
- **Safe by design.** Every move and trash is journaled and undoable (including across restarts), name collisions become numbered copies instead of overwriting, and byte-identical duplicates are flagged with BLAKE3.
- **Native and fast.** Built in Rust with egui for Windows, macOS, and Linux (X11 and Wayland), with no Electron, WebView2, or browser runtime.

Looking for a Hazel alternative on Windows or Linux — or a simpler, open-source, rule-based file organizer on macOS? Drift is built for that: rule-based file automation with a keyboard-driven inbox and undo.

> **Status: 0.2.1 — in-app updates.** Rules suggest destinations; press `Enter` to file, `e` to choose any folder and optionally **Always** to learn a rule, `Delete` to move a file to the Trash, and `Ctrl+Z` or the **History** tab to undo. Byte-identical files are flagged automatically. Installed Windows copies, macOS app bundles, and Linux AppImages can download, verify, and install new releases from GitHub; see [Updates](#updates). Windows, macOS, and Linux installers are built by CI (see [Install](#install)). For architecture, packaging internals, and release steps, see [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Install

Installers are produced by the release workflow when a version tag (`v*`) is pushed and are attached to the repository's **Releases** page. Picking the right file:

| Platform | Files | Notes |
| -------- | ----- | ----- |
| Windows 10/11 | Drift NSIS `.exe` installer | Native Rust/egui app; no WebView2 runtime required. |
| macOS 10.15+ | `Drift_*.dmg` | Intel x64 build (runs on Apple Silicon via Rosetta 2). Not signed or notarized: the first launch needs **right-click → Open** (or System Settings → Privacy & Security → Open Anyway). Tray-only: no Dock icon. |
| Linux x86_64 | `.deb`, `.AppImage`, or Pacman archive | `.deb` for Debian/Ubuntu; AppImage for other distributions. |

> Builds are unsigned. Windows may show a SmartScreen warning ("More info → Run anyway"); macOS Gatekeeper needs the right-click → Open step above. Verify you downloaded installers from this repository's Releases page. In-app updates are signed separately by Drift's update key; this does not remove those operating-system warnings.

### Updates

Drift 0.2.1 and newer can update themselves from this repository's GitHub Releases:

- **Automatic updates** are on by default in release builds. Shortly after launch, and then once every 24 hours, Drift checks GitHub for a newer release and downloads the matching signed package in the background. When it is verified, an **Update ready** banner appears; choose **Install and restart** when convenient. Drift never installs or restarts without that confirmation.
- **Manual check:** **Settings → About → Check for updates** works even when automatic updates are off. Automatic checks can be turned off with the **Automatic updates** switch in Settings.
- **Supported installations:** an installed Windows copy, a macOS `Drift.app` in Applications or `~/Applications` (not one running from the DMG), and the Linux AppImage. Installations in `/Applications` may ask for an administrator password.
- **Package-manager installs:** the Linux `.deb` and Pacman archives, development builds, and portable copies are not replaced in place. They show **View release** instead, so updates remain under your package manager or manual control.
- **One-time install:** Drift 0.2.0 and older do not contain the updater. Install 0.2.1 manually once; automatic updates start with the next release after that.

Automatic update checks contact GitHub Releases (`latest.json` and release assets). They are not telemetry and do not upload your files or activity. Downloads are verified against Drift's embedded update signing key before they can be installed. Rules, folders, history, and settings live outside the program files, so an update leaves them untouched.

### Windows

Run the `.exe` installer and follow its prompts. Uninstalling removes the program but leaves your database, settings, and rules; delete the data folders yourself if you want a clean slate.

### macOS

Open the `.dmg`, drag **Drift** into **Applications**, then right-click Drift in Applications and choose **Open** the first time. Drift has no Dock icon; after launch look for its tray icon in the menu bar. Because the build is unsigned, macOS may ask you to confirm in **System Settings → Privacy & Security** instead. To remove Drift, quit it from the menu bar and drag it from Applications to the Trash; your data stays in `~/Library/Application Support/Drift`.

### Linux

**.deb (Ubuntu 24.04 / Debian-based):**

```sh
sudo apt install ./drift_*_amd64.deb
```

The package declares its native GTK, AppIndicator, X11, and Wayland runtime dependencies. Launch **Drift** from your applications menu or run `drift-desktop`.

**AppImage (any glibc distribution):**

```sh
chmod +x Drift_*_amd64.AppImage
./Drift_*_amd64.AppImage
# If FUSE 2 is not installed:
./Drift_*_amd64.AppImage --appimage-extract-and-run
```

- **GNOME tray icon:** GNOME needs the AppIndicator extension (`gnome-shell-extension-appindicator`, often preinstalled on Ubuntu). Install/enable it and log out and back in if the tray icon does not appear. Other desktops (KDE, Xfce, Cinnamon, MATE) support tray icons natively with AppIndicator.
- **Wayland:** there is no global hotkey. See [Wayland and shortcut fallback](#wayland-and-shortcut-fallback); bind a desktop shortcut to `drift-desktop --toggle`.
- Drift's native window follows your desktop light/dark appearance and accent (or an explicit Light/Dark override in **Settings**) and stays open like a normal window.

### From source

See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Quick start

1. Launch Drift. It starts quietly in the tray/menu bar with no window.
2. Open the Drift window:
   - **Windows/Linux X11:** `Ctrl+Shift+Space`
   - **macOS:** `⌘⇧Space`
   - Or left-click the tray icon (Windows/macOS), choose **Open Drift** from the tray menu, or start Drift with `drift-desktop --toggle`.
3. On first run, choose **Add folder…** and pick a folder where files pile up (Downloads, Desktop, a synced folder).
4. Drop or download a new file there. When it finishes writing, it appears in **Inbox** with a suggested destination and rule name.
5. Press `Enter` to file it, or `e` to send it somewhere else.

## Keyboard

### Inbox

| Key | Action |
| --- | ------ |
| `↑` / `k`, `↓` / `j` | Move the selection |
| `Enter` | File the selected item at its suggested destination |
| `e` | Choose any destination folder in the native picker |
| `Delete` | Move the selected item to the OS Trash (undo restores it) |
| `i` | Ignore: remove from the inbox, leaving the file where it is |
| `o` | Open the file with the default application |
| `r` | Reveal the file in the file manager |
| `Ctrl+Z` / `⌘Z` | Undo the last move or trash made in this session |
| `Esc` | Hide the window |

### Everywhere

| Key | Action |
| --- | ------ |
| `1` | Inbox |
| `2` | Folders |
| `3` | Rules |
| `4` | History |
| `5` | Settings (appearance follows your system by default) |
| `Ctrl+Z` / `⌘Z` | Undo the last session move or trash from any tab |
| `Esc` | Hide the window |

### Accessibility

Controls use clear visible text labels instead of icon-only actions. egui's AccessKit support
exposes descriptive names for navigation, files, and actions to screen readers; hover
descriptions add context and show keyboard shortcuts.

## Using Drift

### Inbox and suggestions

Each inbox card shows the file name, type, watched folder, extension, size, and when it arrived. A suggested folder appears underneath when a rule matches:

- the destination path and, when needed, the suggested renamed filename;
- or **No matching rule** when nothing matches — press `e` to choose a destination.

Hover a file name to see its full path. Duplicate details are available on the duplicate label.

### Duplicate files

When another tracked file (an existing file or pending arrival in a watched folder) or a previously filed copy has the same size, Drift hashes the candidates in the background with BLAKE3. If the bytes match, the newer pending file gets a **Duplicate of _name_** label:

Hover the label for the matching file's full path. Duplicate labels are informational: you can still file, ignore, or trash the file. Hashing only happens for same-size candidates, is cached, and zero-byte files are skipped.

### Filing manually and "Always"

Press `e` (or choose **Choose**) to open the native folder picker, choose a destination, and Drift moves the file there keeping its name (adding ` (1)` before the extension if something with that name already exists). The success notice shows where it went and offers an **Always** button.

Clicking **Always** adds a rule at the very top of your Rules list that sends files with that extension (or kind, for files without an extension) to the chosen folder. For example, filing `notes.txt` into `~/Notes` creates a rule named `TXT files` with destination `{{home}}/Notes`; because first match wins, it takes priority over your existing rules. Similar rules for the same extension are numbered (`TXT files 2`). The new rule is active immediately and appears in **Rules**, where you can edit, pause, reorder, or delete it.

Because the learned rule matches every file with that extension or kind, it may offer the destination for more files than the one you filed. Narrow, pause, or delete it in **Rules** if that is too broad.

### Trash, undo, and History

- **`Delete`** moves the selected pending file to the system Trash/Recycle Bin. The row leaves the inbox and a notice confirms it. `Ctrl+Z` or History Undo restores the file to its original folder and returns it to the inbox. Works on Windows and freedesktop Linux. **On macOS**, trashing works but programmatic restore is not supported: Undo reports that and you can use Finder's **Put Back** instead.
- **History** (tab `4`) lists the latest 100 moves and trashes, newest first. Each row shows the file name, destination or Trash action, and relative time. Completed rows have an **Undo** button that works across restarts, not just the current session.
- **Undo refuses safely** when it cannot restore exactly: the original folder is missing or no longer watched, a file already occupies the original name, the filed file is missing from its destination, or the trashed item is no longer in the recycle bin. The notice explains which check failed, and the file is left where it is.
- **Undo is not a backup.** Undoing several moves that created the same new folder can leave that empty folder behind.

### Folders and Launch at login

**Folders** lists each watched folder with its path. Files already there when you add a folder become a silent baseline: they are not queued, but they are used for duplicate detection. Only direct children are watched (subfolders are not scanned). A **Folder not found** message marks a folder that is temporarily missing; returning it restores watching. **Remove** stops watching and forgets that folder's pending inbox items without touching files on disk.

The **Launch at login** control starts Drift quietly in the tray when you sign in. It stays in sync with the checkable _Launch at login_ item in the tray menu and reflects the real OS registration. Drift registers whichever executable is currently running; if you move the app, turn the control off and on again.

### Rules

**Rules** lists your rules in evaluation order: Drift checks from top to bottom and the first matching rule wins. Each card shows a plain-language summary, destination, optional rename template, an enabled switch, and **Up**, **Down**, **Edit**, and **Delete** buttons. Use the switch to pause a rule without deleting it, and move rules up or down to change priority. **Delete** asks for confirmation. **New rule** appends a rule at the bottom of the list; learned **Always** rules are inserted at the top so they win.

![Drift Rules tab showing rule cards with summaries, destinations, and controls](docs/assets/screenshot-rules.png)

The rule editor has:

- **Name** (optional): left blank, Drift generates a unique name from the destination folder or conditions; duplicate names are rejected case-insensitively.
- **File type**: **Any**, one or more **Kinds** (Image, Document, Archive, Installer, Audio, Video, Code, Other), or specific **Extensions** such as `pdf, docx`.
- **Name contains**: a simple case-insensitive substring match on the file name.
- **Save files to**: the folder picker. Folders inside your home directory are stored as `{{home}}/...`; enable **Add a year subfolder** to append `{{year}}`.
- **Advanced options**: regex or glob name matching, minimum/maximum size, a filename rename template, and a raw destination template.

The editor shows a live plain-language preview, the number of files waiting in the Inbox that currently match, and inline validation errors. Saving recompiles the rule set immediately and refreshes pending Inbox suggestions. Rules are stored in Drift's SQLite database, not in a text file; there are no Edit/Reveal/Reload file buttons.

If a legacy `rules.toml` exists from an older Drift version, Drift imports it once on first launch when the rules list is empty, preserving priorities, conditions, and templates, and leaves the old file untouched. Import problems appear as a non-blocking warning in the Rules tab.

### Pause

Use **Pause** or **Resume** in the window, or the tray menu's **Pause watching / Resume watching** item. While paused, Drift ignores filesystem events and drops queued checks; new files are not lost. Resuming reconciles every folder, so files that arrived during the pause appear in the inbox. The tray tooltip shows `Drift — paused` or `Drift — paused · N to review`. Rule edits still update suggestions while paused.

### Notifications

When new files arrive in the Inbox while Drift's window is hidden or not focused, Drift shows a desktop notification after a short debounce:

- **One file:** the toast names the file, its watched folder and size, and the suggested destination or “No matching rule”. Clicking the body opens Drift with that file selected.
- **Actions:** **File** (when a rule matches), **Choose**, **Ignore**, and **Trash** work directly from the notification. On macOS and Linux servers that show more actions, **Open** is included too (and **Reveal** when no File suggestion applies). Clicking **File** or **Trash** performs the action without opening the window and follows up with a confirmation notification that has **Undo**. **Choose** opens Drift on that file and starts the folder picker.
- **Bursts:** up to three new files get individual notifications. Four or more arriving together become one “N new files arrived” notification with **Review in Drift**.

Notifications can be turned off in **Settings → Notifications**. The same screen has **Send test notification** and **Open notification settings**; the test button is useful for checking that your desktop allows alerts. Windows 11's global Notifications switch (and Do Not Disturb) can silence every app; Drift cannot override that. If the system allows notifications, Drift registers itself as **Drift** (development builds use **Drift Dev**) so alerts and buttons are attributed to Drift rather than PowerShell.

On Windows, notifications stay actionable in Action Center and work even after Drift has been restarted. Windows shows four action buttons inline to keep labels readable; Open, Reveal, and undo/history remain available after **Review**. macOS presents actions under the notification's Options menu, and some Linux notification servers hide action buttons until the notification is expanded.

## Wayland and shortcut fallback

On Wayland, compositors do not let regular apps register system-wide hotkeys. Drift starts in the tray when possible, and its window shows a clear note explaining how to open it:

> Wayland doesn’t allow global hotkeys. Open Drift from the tray, or bind a desktop shortcut to run drift-desktop --toggle.

`drift-desktop --toggle` opens the window on startup, or brings the existing window forward
if Drift is already running. Bind it to a compositor shortcut:

- **GNOME:** Settings → Keyboard → View and Customize Shortcuts → Custom Shortcuts → **+**. Name it `Drift`, set the command to `drift-desktop --toggle` (use the full path to the AppImage if you use one), and assign your preferred shortcut (for example `Super+Space` if unused).
- **KDE Plasma:** System Settings → Keyboard → Shortcuts → Custom → **Edit → New → Command or Script**, command `drift-desktop --toggle`, then assign a key.
- **Sway/Hyprland/other compositors:** bind your shortcut key to `exec drift-desktop --toggle` (or the AppImage path).

The same banner appears on Windows, macOS, or X11 when the configured hotkey could not be registered because another app already owns it. In that case use the tray icon, choose a different `hotkey` in `settings.json` and restart Drift, or bind a system shortcut to `drift-desktop --toggle`.

If the tray icon is missing on GNOME, install/enable the AppIndicator extension and make sure `libayatana-appindicator3-1` is installed (the `.deb` does this for you), then log out and back in. `--toggle` also works when no tray is visible, as long as Drift is running (for example started via **Launch at login**).

## Rule reference

Rules are managed in **Rules** and stored in `drift.db` (see [Where data lives](#where-data-lives)). The visual editor covers the common cases; the same fields are available under **Advanced options** when you need more control.

### File matching

All matchers on a rule must apply (AND), and a rule needs at least one matcher. Matching is case-insensitive for extensions, kinds, globs, and **Name contains**.

| Setting | Example | Semantics |
| ------- | ------- | --------- |
| File type: Kinds | Image, Document | Any selected kind: `image`, `document`, `archive`, `installer`, `audio`, `video`, `code`, `other`. Determined by extension first, with file-signature detection for extensionless or unknown files. |
| File type: Extensions | `pdf, docx` | Any listed extension; leading dots are optional and each entry is a single extension. |
| Name contains | `invoice` | Literal case-insensitive substring of the whole file name (extension included). |
| Name matches regex | `(?i)invoice\|receipt` | Rust `regex` expression tested against the whole file name. No lookaround or backreferences. |
| Name matches glob | `Screen*shot*` | Case-insensitive glob against the whole file name. |
| Minimum / maximum size | `500 KB`, `2 GB` | Inclusive bounds. Plain integers are bytes; strings accept `B`, `KB`, `MB`, `GB`, `TB` (1024-based, decimals allowed like `1.5 MB`). |

### Destination, renaming, and templates

Choosing a folder stores an absolute path, or `{{home}}/...` when the folder is inside your home directory. The **Add a year subfolder** option appends `{{year}}`. In the raw destination template you can also use `{{month}}` and `{{day}}`; use `{{home}}` for the current user's home directory. Missing folders are created when a file is filed there.

The optional rename template controls the filename at the destination; leave it blank to keep the original name. It must not contain `/` or `\`, and if a template renders empty the original name is kept.

| Placeholder | Destination template | Filename template | Value |
| ----------- | :------------------: | :---------------: | ----- |
| `{{home}}` | yes | no | Current user's home directory. |
| `{{year}}`, `{{month}}`, `{{day}}` | yes | yes | Local date at evaluation time (`2026`, `12`, `21`). |
| `{{stem}}` | no | yes | Original file stem (`archive.tar` for `archive.tar.gz`). |
| `{{ext}}` | no | yes | Lowercased original extension without dot (empty if none). |
| `{{rule}}` | no | yes | The rule's name. |

Unknown placeholders or kinds, invalid regex/glob, bad sizes, relative destinations, duplicate names, and rules with no matchers are rejected inline before saving.

### Rules learned with "Always"

Learned rules are ordinary rules inserted at the top of the list, so they win. Filing `notes.txt` into `~/Notes` creates **TXT files** matching extension `txt` with destination `{{home}}/Notes`. The destination becomes `{{home}}/...` when the chosen folder is inside your home directory; otherwise it is an absolute path with `/` separators. The rule matches every file with that extension, or every file of that kind when there is no extension (`Image files`), and names get numeric suffixes (`TXT files 2`) on collision. Edit, pause, reorder, or delete it in **Rules** like any other rule.

### Legacy `rules.toml`

Older Drift versions stored rules in `rules.toml` next to `settings.json`. On first launch with 0.2.0 or newer, if the rules list is empty and that file exists, Drift imports its rules once (priority order, matchers, destinations, filename templates) and records a migration marker. The file is left untouched and is never read again. If it is malformed, Drift shows a non-blocking warning in **Rules** and continues with the rules in the database; later rule edits clear the warning. New installations start with no rules; create your first rule in **Rules**.

## settings.json

Stored in the config folder (`%APPDATA%\Drift\settings.json` on Windows):

```json
{
  "hotkey": "CommandOrControl+Shift+Space",
  "paused": false,
  "theme": null,
  "systemAccent": true,
  "notifications": true,
  "autoUpdate": true
}
```

| Field | Meaning |
| ----- | ------- |
| `hotkey` | Global shortcut: modifiers (`CommandOrControl`, `Ctrl`, `Alt`, `Shift`, `Super`) joined with `+` to a key name (`Space`, `D`, …), no spaces. **Restart Drift after changing it.** |
| `paused` | Set by the tray menu, preserved across restarts. |
| `theme` | `null` follows the OS light/dark appearance live; `"light"` or `"dark"` pins an explicit mode. |
| `systemAccent` | `true` follows the desktop accent colour; `false` uses Drift's own accent. Either way Drift derives contrast-safe text and control colours for the active mode. |
| `notifications` | Show desktop notifications for new arrivals while the window is hidden or unfocused. |
| `autoUpdate` | Check GitHub for releases and download updates in the background. When on, Drift still asks before installing and restarting. |

These preferences are also available in **Settings**. Invalid, blank, or unusable hotkeys fall back to the default. A file that is not valid JSON is renamed to `settings.json.invalid` and defaults are used. Launch-at-login is stored by the OS, not in this file.

## Where data lives

| Kind | Windows | macOS | Linux |
| ---- | ------- | ----- | ----- |
| Config (`settings.json`; legacy `rules.toml` if present) | `%APPDATA%\Drift` | `~/Library/Application Support/Drift` | `$XDG_CONFIG_HOME/drift` or `~/.config/drift` |
| Data (`drift.db` including rules, `logs/`) | `%LOCALAPPDATA%\Drift` | `~/Library/Application Support/Drift` | `$XDG_DATA_HOME/drift` or `~/.local/share/drift` |
| Cache (regenerable) | `%LOCALAPPDATA%\Drift` | `~/Library/Caches/Drift` | `$XDG_CACHE_HOME/drift` or `~/.cache/drift` |

Logs are daily files named `drift.YYYY-MM-DD.log` in `<data>/logs`; the newest seven are kept. Set `RUST_LOG=debug` for more detail.

**Backup and upgrade:** quit Drift from the tray first, then copy `settings.json` and `drift.db` (if present, also `drift.db-wal` and `drift.db-shm`) to a safe place. A legacy `rules.toml` can be kept as a backup too; once imported, rules live in `drift.db`. Installed versions share the same data folders, so rules, settings, history, and the inbox carry across upgrades, including in-app updates. The database schema upgrades automatically when a newer Drift opens it; older Drift versions refuse to open a newer schema rather than damaging it.

## Troubleshooting

| Symptom | What to do |
| ------- | ---------- |
| Window doesn't open with the hotkey | Check the guidance at the top of the window. Another app may own the shortcut, or you are on Wayland (no global hotkeys). Use the tray icon or bind a desktop shortcut to `drift-desktop --toggle`. |
| GNOME: no tray icon | Install/enable the AppIndicator extension (`gnome-shell-extension-appindicator`), install `libayatana-appindicator3-1`, then log out and back in. `--toggle` works without a tray while Drift is running. |
| Wayland: want a shortcut | Bind `drift-desktop --toggle` in your desktop's custom shortcuts (see [Wayland](#wayland-and-shortcut-fallback)). |
| Files don't appear in Inbox | Make sure they are direct children of a watched folder (not inside a subfolder), not on the ignored list (partial-download names, dotfiles, `~$` lock files), and that writing has stopped for about a second. Check the folder isn't marked **Not found**. |
| Import warning in Rules | A legacy `rules.toml` could not be imported. Fix or ignore the warning; Drift continues with the rules in the database, and your next rule edit clears it. |
| Rule cannot be saved | Fix the inline validation message in the rule editor; duplicate names are rejected case-insensitively. |
| AppImage won't start | Install FUSE 2 or run it with `--appimage-extract-and-run`. |
| Update shows **View release** instead of installing | In-app installs are limited to installed Windows copies, macOS app bundles outside the DMG, and Linux AppImages. Use your package manager or download the release manually; 0.2.0 and older also need one manual install of 0.2.1. |
| macOS asks for a password while updating | Replacing `Drift.app` in `/Applications` needs an administrator password; moving Drift to `~/Applications` avoids the prompt. |
| Update download or install fails | Open **Settings → About** for the error and **Try again** / **Try download again**, or use **GitHub releases** to install manually. |
| The window does not appear on Wayland | Open Drift from the tray or configure a desktop shortcut to run `drift-desktop --toggle`. |
| macOS: "Drift is damaged" or unidentified developer | The build is unsigned: right-click Drift in Applications → **Open** (or allow it under Privacy & Security), not double-click. |
| macOS: Undo says restoring from the Trash isn't supported | Use Finder's **Put Back** for trashed files. Moves still undo normally. |
| Launch at login stopped working after moving the app | Toggle **Launch at login** off and on again. |
| Windows SmartScreen warning | Unsigned build: **More info → Run anyway** if you trust the downloaded file. |

## Known limits

- **Wayland has no global hotkey.** Use the tray or a desktop shortcut running `drift-desktop --toggle`; the window explains this limitation.
- **macOS cannot restore trashed files through Drift.** Trashing works; use Finder's **Put Back** to undo it. Undo for moves works normally.
- **Builds are unsigned** (no Windows code-signing certificate, no Apple Developer ID or notarization). macOS needs right-click → Open; Windows may show SmartScreen. The minisign key used to verify in-app update packages is separate from operating-system code signing.
- **In-app updates cover installed Windows copies, macOS app bundles, and Linux AppImages only.** Linux `.deb` and Pacman installs, development builds, portable Windows copies, and apps run from a DMG fall back to **View release**. A failed download or install shows the error with retry and **GitHub releases** options. Drift 0.2.0 and older must be updated to 0.2.1 manually once before in-app updates can run.
- **Automatic update checks contact GitHub Releases** shortly after launch and every 24 hours, and download a compatible update in the background when one is available. No files or usage data are sent; turn off **Automatic updates** in Settings to prevent these checks. Installing and restarting still requires confirmation.
- **Duplicate detection is lazy and size-gated.** Files are hashed only when another tracked or filed file has the same size, so chips appear asynchronously; zero-byte files are skipped. A silent content rewrite that keeps both size and modification time can keep a cached hash stale. Duplicate chips never block any action.
- **History keeps the latest 100 moves and trashes** with no search or clear button. `Ctrl+Z` only covers the current session; History Undo works across restarts while the entry is still listed.
- **"Always" rules are broad**: every file with that extension or kind goes to the chosen folder and the rule sits at the top of the list until edited, moved, paused, or deleted in **Rules**.
- Watching is non-recursive and only new arrivals are queued; files already present when a folder is added stay a silent baseline (but are used for duplicate detection). Editing a baseline file does not queue it. A file that grows forever without a temporary extension stays out of the inbox.
- Undo refuses rather than overwrite when the original name is occupied or files are missing; undoing several moves that shared a newly created folder can leave that empty folder behind.
- Desktop notifications depend on the OS allowing alerts. Windows 11's global Notifications toggle and Do Not Disturb can silence every app; Drift shows guidance and a settings shortcut in **Settings → Notifications** but cannot override them. Windows toast buttons are limited to four inline actions; macOS and some Linux notification servers present actions differently.
- The desktop UI is native Rust/egui, with no browser-based frontend or JavaScript runtime.
- On Linux, global hotkeys are X11-only (XWayland sessions may vary); GNOME needs the AppIndicator extension for a tray icon.
- macOS and Linux builds are compiled, linted, tested headlessly, and bundled in CI; real-hardware tray/hotkey/UI smoke tests are still Windows-first. See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Development and license

Build instructions, architecture, testing, packaging, CI, and release steps are in [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md). Release highlights are in [CHANGELOG.md](CHANGELOG.md).

[GPL-3.0](LICENSE)
