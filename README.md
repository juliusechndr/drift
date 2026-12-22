# Drift

A calm inbox for the files that pile up on your desktop.

Drift lives in your tray or menu bar and watches the folders where downloads and screenshots accumulate. When a new file finishes arriving, Drift matches it against your rules and suggests where it should go. Nothing moves without your approval, collisions never overwrite anything, and every move or trash can be undone. When no rule fits, pick a folder once and Drift offers to remember the choice as a rule.

> **Status: M4 complete — platform hardening.** Rules suggest destinations; press `Enter` to file, `e` to choose any folder and optionally **Always do this** to learn a rule, `Delete` to move a file to the Trash, and `Ctrl+Z` or the **History** tab to undo. Byte-identical files are flagged automatically. Windows, macOS, and Linux installers are configured and built by CI (see [Install](#install)). For architecture, packaging internals, and release steps, see [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Install

Installers are produced by the release workflow when a version tag (`v*`) is pushed and are attached to the repository's **Releases** page. Picking the right file:

| Platform | Files | Notes |
| -------- | ----- | ----- |
| Windows 10/11 | `Drift_*_x64-setup.exe` (NSIS) or `Drift_*_x64_en-US.msi` | Installs for all users into `Program Files\Drift` (administrator prompt). Installs the WebView2 runtime if missing. |
| macOS 10.15+ | `Drift_*.dmg` | Built for the runner's architecture. Not signed or notarized: the first launch needs **right-click → Open** (or System Settings → Privacy & Security → Open Anyway). Tray-only: no Dock icon. |
| Linux x86_64 | `drift_*_amd64.deb` or `Drift_*_amd64.AppImage` | `.deb` for Debian/Ubuntu; AppImage for other distributions. |

> Builds are unsigned. Windows may show a SmartScreen warning ("More info → Run anyway"); macOS Gatekeeper needs the right-click → Open step above. Verify you downloaded installers from this repository's Releases page.

### Windows

Run the `.exe` installer and approve the elevation prompt; it installs Drift for all users under `Program Files\Drift`, adds a **Drift** Start Menu folder (the finish page can also add a desktop shortcut), and registers an uninstaller under **Settings → Apps**. The `.msi` does the same through Windows Installer. A per-machine install avoids clashing with Drift's per-user data folder (`%LOCALAPPDATA%\Drift`). Uninstalling removes the program and its autostart entry but leaves your database and rules; delete the data folders yourself if you want a clean slate.

### macOS

Open the `.dmg`, drag **Drift** into **Applications**, then right-click Drift in Applications and choose **Open** the first time. Drift has no Dock icon; after launch look for its tray icon in the menu bar. Because the build is unsigned, macOS may ask you to confirm in **System Settings → Privacy & Security** instead. To remove Drift, quit it from the menu bar and drag it from Applications to the Trash; your data stays in `~/Library/Application Support/Drift`.

### Linux

**.deb (Ubuntu 24.04 / Debian-based):**

```sh
sudo apt install ./drift_*_amd64.deb
```

The package declares its runtime dependencies (`libwebkit2gtk-4.1-0`, `libgtk-3-0`, `libayatana-appindicator3-1`, `librsvg2-2`). Launch **Drift** from your applications menu or run `drift-desktop`.

**AppImage (any glibc distribution):**

```sh
chmod +x Drift_*_amd64.AppImage
./Drift_*_amd64.AppImage
# If FUSE 2 is not installed:
./Drift_*_amd64.AppImage --appimage-extract-and-run
```

- **GNOME tray icon:** GNOME needs the AppIndicator extension (`gnome-shell-extension-appindicator`, often preinstalled on Ubuntu). Install/enable it and log out and back in if the tray icon does not appear. Other desktops (KDE, Xfce, Cinnamon, MATE) support tray icons natively with AppIndicator.
- **Wayland:** there is no global hotkey. See [Wayland and shortcut fallback](#wayland-and-shortcut-fallback); bind a desktop shortcut to `drift-desktop --toggle`.
- Drift's frameless transparent palette needs a compositor; every mainstream desktop has one.

### From source

See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Quick start

1. Launch Drift. It starts quietly in the tray/menu bar with no window.
2. Open the palette:
   - **Windows/Linux X11:** `Ctrl+Shift+Space`
   - **macOS:** `⌘⇧Space`
   - Or left-click the tray icon (Windows/macOS), choose **Open Drift** from the tray menu, or run `drift-desktop --toggle`.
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
| `Esc` | Close the palette |

Double-clicking a row files it under its suggestion, or opens the destination picker when the row says `No rule`.

### Everywhere

| Key | Action |
| --- | ------ |
| `1` | Inbox |
| `2` | Folders |
| `3` | Rules |
| `4` | History |
| `Ctrl+Z` / `⌘Z` | Undo the last session move or trash from any tab |
| `Esc` | Close the palette |

While a button has keyboard focus, `Enter`/`Space` activate that button as usual; press `Esc` or click elsewhere to return to the shortcuts.

## Using Drift

### Inbox and suggestions

Each row shows the file name, watched folder, type, size, and when it arrived. On the right you see:

- a teal destination pill like `~/Documents/Finance/2026` with the matching rule name below it; if the target name changes (filename template or a collision suffix), the note says `as new-name.pdf`;
- or an amber **No rule** pill when nothing matches yet — press `e` to file it manually.

If no rule matches and you press `Enter`, a notice explains that and points you to `e`.

### Duplicate files

When another tracked file (an existing file or pending arrival in a watched folder) or a previously filed copy has the same size, Drift hashes the candidates in the background with BLAKE3. If the bytes match, the newer pending file gets a chip:

- blue **Same as name** — identical to a tracked file (baseline or pending) in a watched folder;
- violet **Same as name** — identical to a previously filed copy.

Hover the chip for the matching file's full path. Duplicate chips are informational: you can still file, ignore, or trash the file. Hashing only happens for same-size candidates, is cached, and zero-byte files are skipped.

### Filing manually and “Always do this”

Press `e` (or double-click a `No rule` row) to open the native folder picker, choose a destination, and Drift moves the file there keeping its name (adding ` (1)` before the extension if something with that name already exists). The success notice shows where it went and offers an **Always do this** button.

Clicking **Always do this** adds a rule to `rules.toml` that sends files with that extension (or kind, for files without an extension) to the chosen folder. For example, filing `notes.txt` into `~/Notes` creates a rule named `TXT files` with destination `{{home}}/Notes` and a priority 10 above every existing rule, so it wins. Similar rules for the same extension are numbered (`TXT files 2`). The new rule is validated, written, and active immediately; it appears in **Rules** and can be edited or removed in `rules.toml`.

Because the learned rule matches every file with that extension or kind, it may offer the destination for more files than the one you filed. Narrow or delete it in `rules.toml` if that is too broad. If `rules.toml` currently contains an error, learning a rule reports the error and leaves the file unchanged; fix the rule file first.

### Trash, undo, and History

- **`Delete`** moves the selected pending file to the system Trash/Recycle Bin. The row leaves the inbox and a notice confirms it. `Ctrl+Z` or History Undo restores the file to its original folder and returns it to the inbox. Works on Windows and freedesktop Linux. **On macOS**, trashing works but programmatic restore is not supported: Undo reports that and you can use Finder's **Put Back** instead.
- **History** (tab `4`) lists the latest 100 moves and trashes, newest first. Each row shows the file name, where it went (or that it was moved to the Trash), the choosing rule if any, relative time, and status chips for **Undone**, **Failed**, or **In progress**. Completed rows have an **Undo** button that works across restarts, not just the current session.
- **Undo refuses safely** when it cannot restore exactly: the original folder is missing or no longer watched, a file already occupies the original name, the filed file is missing from its destination, or the trashed item is no longer in the recycle bin. The notice explains which check failed, and the file is left where it is.
- **Undo is not a backup.** Undoing several moves that created the same new folder can leave that empty folder behind.

### Folders and Launch at login

**Folders** lists each watched folder with its path. Files already there when you add a folder become a silent baseline: they are not queued, but they are used for duplicate detection. Only direct children are watched (subfolders are not scanned). A yellow **Not found** chip marks a folder that is temporarily missing; returning it restores watching. **Remove** stops watching and forgets that folder's pending inbox items without touching files on disk.

The **Launch at login** switch starts Drift quietly in the tray when you sign in. It stays in sync with the checkable _Launch at login_ item in the tray menu and reflects the real OS registration. Drift registers whichever executable is currently running; if you move the app, turn the switch off and on again.

### Rules

**Rules** shows the active rules in evaluation order (highest priority first; ties go to the rule listed first) with their priority, matcher summary, destination template, and optional filename template. **Reload** re-reads the file immediately (saving in an editor already hot-reloads within about a quarter second), **Reveal** shows it in the file manager, and **Edit rules.toml** opens it in your default editor. If the file has a problem, an alert dot appears on the tab, the Rules view explains the error, and Drift keeps using the previous valid rules until the file is fixed. Deleting `rules.toml` leaves Drift with no rules (and a starter file is recreated on the next launch).

### Pause

The tray menu toggles **Pause watching / Resume watching**. While paused, Drift ignores filesystem events and drops queued checks; new files are not lost. Resuming reconciles every folder, so files that arrived during the pause appear in the inbox. The tray tooltip shows `Drift — paused` or `Drift — paused · N to review`. Rules still reload while paused.

## Wayland and shortcut fallback

On Wayland, compositors do not let regular apps register system-wide hotkeys. Drift starts in the tray when possible, and its palette shows a persistent amber note with the status pill **No hotkey**:

> Wayland doesn’t allow global hotkeys. Open Drift from the tray, or bind a desktop shortcut to run drift-desktop --toggle.

`drift-desktop --toggle` opens the palette immediately when Drift is not running, and shows/refocuses the palette of the already-running instance. Bind it to a compositor shortcut:

- **GNOME:** Settings → Keyboard → View and Customize Shortcuts → Custom Shortcuts → **+**. Name it `Drift`, set the command to `drift-desktop --toggle` (use the full path to the AppImage if you use one), and assign your preferred shortcut (for example `Super+Space` if unused).
- **KDE Plasma:** System Settings → Keyboard → Shortcuts → Custom → **Edit → New → Command or Script**, command `drift-desktop --toggle`, then assign a key.
- **Sway/Hyprland/other compositors:** bind your shortcut key to `exec drift-desktop --toggle` (or the AppImage path).

The same banner appears on Windows, macOS, or X11 when the configured hotkey could not be registered because another app already owns it. In that case use the tray icon, choose a different `hotkey` in `settings.json` and restart Drift, or bind a system shortcut to `drift-desktop --toggle`.

If the tray icon is missing on GNOME, install/enable the AppIndicator extension and make sure `libayatana-appindicator3-1` is installed (the `.deb` does this for you), then log out and back in. `--toggle` also works when no tray is visible, as long as Drift is running (for example started via **Launch at login**).

## rules.toml

Stored next to `settings.json` in Drift's config folder (`%APPDATA%\Drift\rules.toml` on Windows, `~/Library/Application Support/Drift/rules.toml` on macOS, `~/.config/drift/rules.toml` on Linux). On first run Drift writes a commented starter with four example rules:

```toml
[[rules]]
name = "Invoices"
priority = 100
match = { ext = ["pdf"], name_regex = "(?i)invoice|receipt" }
destination = "{{home}}/Documents/Finance/{{year}}"

[[rules]]
name = "Screenshots"
priority = 50
match = { kind = ["image"], name_glob = "Screen*shot*" }
# filename = "{{stem}} - {{rule}}.{{ext}}"   # optional rename
destination = "{{home}}/Pictures/Screenshots"
```

### Fields

| Field | Required | Meaning |
| ----- | -------- | ------- |
| `name` | yes | Unique (case-insensitively), non-empty, no path separators or control characters. Shown in the palette. |
| `priority` | no | Integer, default `0`. Higher wins. Ties go to the rule declared first in the file. |
| `match` | yes | Inline table or `[rules.match]` sub-table with at least one matcher; everything listed must apply (AND). |
| `destination` | yes | Absolute path or a template starting with `{{home}}` (or a drive/root prefix). `/` separators are converted for Windows. Missing folders are created when a file is filed there. |
| `filename` | no | Template for the name at the destination. Omit to keep the original name. Must not contain `/` or `\`. If a template renders empty, the original name is kept. |

### Matchers

| Matcher | Example | Semantics |
| ------- | ------- | --------- |
| `ext` | `["pdf", "docx"]` | Any listed extension, case-insensitive, leading dot optional; single extensions only. |
| `kind` | `["image", "archive"]` | Any of `image`, `document`, `archive`, `installer`, `audio`, `video`, `code`, `other`. Determined by extension first, with file-signature detection for extensionless or unknown files. |
| `name_regex` | `"(?i)invoice\|receipt"` | Rust `regex` expression tested against the whole file name (extension included). No lookaround or backreferences. |
| `name_glob` | `"Screen*shot*"` | Case-insensitive glob against the whole file name. |
| `size_min` / `size_max` | `"500 KB"`, `"2 GB"` | Inclusive bounds. Plain integers are bytes; strings accept `B`, `KB`, `MB`, `GB`, `TB` (1024-based, decimals allowed like `"1.5 MB"`). |

### Templates

| Placeholder | `destination` | `filename` | Value |
| ----------- | :-----------: | :--------: | ----- |
| `{{home}}` | yes | no | Current user's home directory. |
| `{{year}}`, `{{month}}`, `{{day}}` | yes | yes | Local date at evaluation time (`2026`, `12`, `21`). |
| `{{stem}}` | no | yes | Original file stem (`archive.tar` for `archive.tar.gz`). |
| `{{ext}}` | no | yes | Lowercased original extension without dot (empty if none). |
| `{{rule}}` | no | yes | The rule's `name`. |

Unknown fields, unknown placeholders or kinds, invalid regex/glob, bad sizes, relative destinations, duplicate names, and empty `match` tables are rejected with an error naming the rule.

### Rules learned with “Always do this”

They are appended as ordinary `[[rules]]` entries. Filing `notes.txt` into `~/Notes` produces:

```toml
[[rules]]
name = "TXT files"
priority = 10
match = { ext = ["txt"] }
destination = "{{home}}/Notes"
```

The destination becomes `{{home}}/...` when the chosen folder is inside your home directory; otherwise it is an absolute path with `/` separators. The rule matches every file with that extension, or every file of that kind when there is no extension (`Image files`), and its priority is 10 above the highest rule in the active set (at least 10). Names get numeric suffixes (`TXT files 2`) on collision.

## settings.json

Stored in the config folder (`%APPDATA%\Drift\settings.json` on Windows):

```json
{
  "hotkey": "CommandOrControl+Shift+Space",
  "paused": false
}
```

| Field | Meaning |
| ----- | ------- |
| `hotkey` | Global shortcut in Tauri accelerator syntax: modifiers (`CommandOrControl`, `Ctrl`, `Alt`, `Shift`, `Super`) joined with `+` to a key name (`Space`, `D`, …), no spaces. **Restart Drift after changing it.** |
| `paused` | Set by the tray menu, preserved across restarts. |

Invalid, blank, or unusable hotkeys fall back to the default. A file that is not valid JSON is renamed to `settings.json.invalid` and defaults are used. Launch-at-login is stored by the OS, not in this file.

## Where data lives

| Kind | Windows | macOS | Linux |
| ---- | ------- | ----- | ----- |
| Config (`settings.json`, `rules.toml`) | `%APPDATA%\Drift` | `~/Library/Application Support/Drift` | `$XDG_CONFIG_HOME/drift` or `~/.config/drift` |
| Data (`drift.db`, `logs/`) | `%LOCALAPPDATA%\Drift` | `~/Library/Application Support/Drift` | `$XDG_DATA_HOME/drift` or `~/.local/share/drift` |
| Cache (regenerable) | `%LOCALAPPDATA%\Drift` | `~/Library/Caches/Drift` | `$XDG_CACHE_HOME/drift` or `~/.cache/drift` |

Logs are daily files named `drift.YYYY-MM-DD.log` in `<data>/logs`; the newest seven are kept. Set `RUST_LOG=debug` for more detail.

**Backup and upgrade:** quit Drift from the tray first, then copy `rules.toml`, `settings.json`, and `drift.db` (if present, also `drift.db-wal` and `drift.db-shm`) to a safe place. Installed versions share the same data folders, so rules, settings, history, and the inbox carry across upgrades. The database schema upgrades automatically when a newer Drift opens it; older Drift versions refuse to open a newer schema rather than damaging it.

## Troubleshooting

| Symptom | What to do |
| ------- | ---------- |
| Palette doesn't open with the hotkey | Check the amber note at the top of the palette. Another app may own the shortcut, or you are on Wayland (no global hotkeys). Use the tray icon or bind a desktop shortcut to `drift-desktop --toggle`. |
| GNOME: no tray icon | Install/enable the AppIndicator extension (`gnome-shell-extension-appindicator`), install `libayatana-appindicator3-1`, then log out and back in. `--toggle` works without a tray while Drift is running. |
| Wayland: want a shortcut | Bind `drift-desktop --toggle` in your desktop's custom shortcuts (see [Wayland](#wayland-and-shortcut-fallback)). |
| Files don't appear in Inbox | Make sure they are direct children of a watched folder (not inside a subfolder), not on the ignored list (partial-download names, dotfiles, `~$` lock files), and that writing has stopped for about a second. Check the folder isn't marked **Not found**. |
| Rules file error | Fix the error shown in the Rules tab; Drift keeps using the previous valid rules and clears the alert when the file is valid again. |
| AppImage won't start | Install FUSE 2 or run it with `--appimage-extract-and-run`. |
| Blank or transparent palette on Linux | Make sure a compositor is running. |
| macOS: "Drift is damaged" or unidentified developer | The build is unsigned: right-click Drift in Applications → **Open** (or allow it under Privacy & Security), not double-click. |
| macOS: Undo says restoring from the Trash isn't supported | Use Finder's **Put Back** for trashed files. Moves still undo normally. |
| Launch at login stopped working after moving the app | Toggle **Launch at login** off and on again. |
| Windows SmartScreen warning | Unsigned build: **More info → Run anyway** if you trust the downloaded file. |

## Known limits

- **Wayland has no global hotkey.** Use the tray or a desktop shortcut running `drift-desktop --toggle`; the palette shows this guidance automatically.
- **macOS cannot restore trashed files through Drift.** Trashing works; use Finder's **Put Back** to undo it. Undo for moves works normally.
- **Builds are unsigned** (no Windows code-signing certificate, no Apple Developer ID or notarization). macOS needs right-click → Open; Windows may show SmartScreen.
- **Duplicate detection is lazy and size-gated.** Files are hashed only when another tracked or filed file has the same size, so chips appear asynchronously; zero-byte files are skipped. A silent content rewrite that keeps both size and modification time can keep a cached hash stale. Duplicate chips never block any action.
- **History keeps the latest 100 moves and trashes** with no search or clear button. `Ctrl+Z` only covers the current session; History Undo works across restarts while the entry is still listed.
- **“Always do this” rules are broad**: every file with that extension or kind goes to the chosen folder and the rule outranks existing rules until edited in `rules.toml`.
- Watching is non-recursive and only new arrivals are queued; files already present when a folder is added stay a silent baseline (but are used for duplicate detection). Editing a baseline file does not queue it. A file that grows forever without a temporary extension stays out of the inbox.
- Undo refuses rather than overwrite when the original name is occupied or files are missing; undoing several moves that shared a newly created folder can leave that empty folder behind.
- On Linux, global hotkeys are X11-only (XWayland sessions may vary); transparency needs a compositor; GNOME needs the AppIndicator extension for a tray icon.
- macOS and Linux builds are compiled, linted, tested headlessly, and bundled in CI; real-hardware tray/hotkey/UI smoke tests are still Windows-first. See [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md).

## Development and license

Build instructions, architecture, IPC contract, testing, packaging, CI, and release steps are in [docs/DEVELOPMENT.md](docs/DEVELOPMENT.md). Release highlights are in [CHANGELOG.md](CHANGELOG.md).

[MIT](LICENSE)
