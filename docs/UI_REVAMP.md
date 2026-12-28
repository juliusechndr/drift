# Drift UI revamp — “paper ledger”

Status: complete

## Goal

Make the native egui interface feel like a purposeful desktop utility: warm, ordered, and
characterful without looking like a generic generated dashboard. No web UI, browser runtime,
JavaScript, gradients, glass effects, decorative blobs, emojis, or illustration-led empty states.

## Design direction

- **Palette:** warm paper background, near-white work surface, dark ink text, hairline rules.
  Oxide/terracotta is the single accent for selection and the primary action; sage, ochre, and
  brick are reserved for watching/done, caution, and error states.
- **Type:** proportional text for names and prose; monospace for paths, sizes, ages, counts,
  priorities, and history status.
- **Shape:** square corners (2–3px maximum), 1px borders, hairline-separated rows instead of
  nested rounded cards.
- **Navigation:** numbered ledger tabs — `01 Inbox`, `02 Folders`, `03 Rules`, `04 History` —
  with plain-language status text at the right.
- **Inbox:** column-ruled ledger rows; selected row uses a 3px ink/oxide bar plus pale wash;
  destination shown as filename → folder with rule name; fixed action row below the list.
- **Other views:** Folders, Rules, and History use the same ruled-row language and mono data.
- **Footer:** one-word helpers only (Select, File, Undo, Toggle/Open, Close), with shortcut
  explanations on hover and descriptive AccessKit labels.

## Progress

- [x] Plan approved: paper-ledger direction, native egui only.
- [x] Theme tokens and typography in `apps/desktop/native/src/ui.rs`.
- [x] Header/navigation and notice redesign.
- [x] Inbox ledger rows, empty state, and action row.
- [x] Folders, Rules, and History row redesign.
- [x] Footer/status-strip redesign.
- [x] Format once, single release build, launch `--toggle`, verify window/navigation/views,
      then package once.

Verified on Windows: release build succeeded; `--toggle` opened the window, focused it, and
kept it visible; keyboard navigation (1–4) reached Inbox/Folders/Rules/History with the new
ledger headings; accessibility names remained present; at the minimum window size the footer
Close/Undo controls were still exposed. Packaged installer:
`target/release/bundle/drift-desktop_0.1.0_x64-setup.exe`.

## Verification notes

- Preserve existing keyboard shortcuts, focus behavior, modal-dialog handling, reserved
  action-row height, tray/hotkey/single-instance behavior, and user data locations.
- Verify at the default 900×660 window and the 700×520 minimum: header, list, action row,
  and footer must all remain visible.

## Phase 2 — unified icon and dark mode

Audit findings: the tray still used the legacy teal-gradient icon from `icons/source.svg`;
the egui window had no `with_icon` configured; packager icon metadata pointed at the same
legacy assets; the theme was hardcoded to light with no persisted preference.

- [x] New flat master icon (paper tile, ruled lines, oxide arrow into tray; no gradient),
      generated once into PNG/ICO/ICNS sizes; obsolete Square*/StoreLogo sizes removed.
- [x] Same artwork wired to tray icon, egui window icon, and packager bundle metadata.
- [x] `Palette` struct with Light/Dark variants used by all draw code (no light-only constants).
- [x] Persisted theme preference (`Settings.theme`: unset = follow OS, explicit Light/Dark
      after toggling) with a one-word header toggle and descriptive accessible label.
- [x] Single release build, launch both modes, verify views/footer at minimum size, package once.

Verified on Windows: release build succeeded; `--toggle` opened the window following the OS
appearance (dark); the header toggle switched pixel-sampled background dark → light → dark
and persisted `"theme"` in `settings.json` (restored to follow-system afterwards); tray,
window, and installer now share the new ledger icon; packaged installer:
`target/release/bundle/drift-desktop_0.1.0_x64-setup.exe`.

## Phase 3 — consistent menus, Settings tab, OS theme by default

Audit findings: Inbox lacked the numbered section heading the other views use and had a
one-off 36px empty-state offset; nav labels had inconsistent widths (counts only on some
tabs); row gaps differed (4px vs 5px); settings were scattered (theme toggle and Pause in
the header, Launch at login inside Folders, hotkey only in `settings.json`).

- [x] Shared spacing: every view gets the same heading block (number + title + subtitle +
      actions), 12px section gap, 6px row gap, and aligned empty states.
- [x] Nav tabs normalized to equal minimum size/composition; Settings separated from the
      workspace tabs by a divider, bound to key `5`.
- [x] New Settings view: Appearance (System/Light/Dark), Launch at login (moved from
      Folders), Watching (Pause/Resume), Shortcut (current hotkey, display-only).
- [x] Appearance defaults to System (follows OS light/dark live); header theme toggle removed.
- [x] Single release build, verify tab/heading geometry across views and both themes, package once.

Verified on Windows: all five nav tabs measure identical Y/height/width (74/30/104) and all
five view headings align at the same Y; Settings shows Appearance System/Light/Dark, Launch
at login, Watching, and the current shortcut; clicking Light produced the exact light
background and persisted `"theme": "light"`, clicking System restored the OS-resolved dark
background with `"theme": null`; minimum-size layout keeps the footer Close control exposed.
Packaged installer: `target/release/bundle/drift-desktop_0.1.0_x64-setup.exe`.

## Phase 4 — follow the OS accent color

Accent was hardcoded oxide in both palettes, so Drift ignored the user's system accent
(Windows `AccentColorMenu`, macOS Accent color) even while light/dark followed the OS.

- [x] Read OS accent natively: Windows registry `AccentColorMenu`, macOS `AppleAccentColor`
      defaults key; Linux keeps the brand accent (no standard accent API).
- [x] Resolve accent into `Palette` with contrast adjustment per mode and a derived
      selection wash; primary-button text chooses ink/white by accent luminance.
- [x] Settings → Appearance gains a “System accent” On/Off row with swatch + hex;
      persisted as `system_accent` (default on, oxide fallback when off/unavailable).
- [x] Single release build, verify by temporarily changing the Windows accent and
      pixel-checking the selected tab, restore the original accent, then package once.

Verified on Windows: selected-tab wash pixel moved (71,60,34) → (37,60,68) → (71,60,34) as
`AccentColorMenu` went orange → blue → restored orange, all without restarting the app;
Settings shows the accent swatch row with `#D47800` and “System accent. Currently on.”;
registry value restored to `0xFFD47800`. Packaged installer:
`target/release/bundle/drift-desktop_0.1.0_x64-setup.exe`.

## Phase 5 — accent-tinted surfaces

The system accent drove controls but not the window surfaces, so it could look inverted
against the untinted background.

- [x] Derive bg/surface/faint/selected washes from the resolved system accent
      (light: subtle warm wash; dark: stronger tint), oxide fallback when off/unavailable.
- [x] Soften luminance adjustment thresholds so hues are not muddied.
- [x] Single release build, pixel-verify background + selected wash shift, restore, package once.

Verified on Windows: with the OS accent orange, the selected-tab wash sampled (82,64,31) and
the background shifted warm; switching `AccentColorMenu` to blue moved them to (34,64,78) and
a cooler background; restoring the original registry value returned both exactly. Packaged
installer: `target/release/bundle/drift-desktop_0.1.0_x64-setup.exe`.

## Phase 6 — stay-open window and true system accent

The window hid itself when another app gained focus, and the accent was luminance-adjusted
before use, so it could read as inverted/muddied against the surfaces.

- [x] Remove focus-loss auto-hide and always-on-top: the window stays open like a normal
      window; Esc, Close, tray, and hotkey still hide it.
- [x] Use the raw OS accent (no adjustment) and stronger surface tints derived from it.
- [x] Single release build, verify focus-switch keeps the window open and accent pixels
      follow the registry raw values, restore, package once.

Verified on Windows: after launching with `--toggle`, switching foreground to another app
left the Drift window visible (previously it auto-hid); selected-tab pixels matched the raw
registry accent exactly — orange (102,72,26), blue (29,72,98), restored orange — with no
luminance adjustment; Esc still hides intentionally. Registry restored to its original value.
Packaged installer: `target/release/bundle/drift-desktop_0.1.0_x64-setup.exe`.

## Phase 7 — read the accent Windows actually uses

`AccentColorMenu` held a stale orange (`#D77800`) while the user's chosen accent is blue:
DWM `ColorizationColor` = `#0078D7` and `AccentPalette[3]` = `#0078D4`. The app tinted the
whole window orange from the wrong registry value.

- [x] Windows accent source: DWM `ColorizationColor` first, `AccentColorMenu` fallback.
- [x] Single release build, verify Settings hex + pixels show blue, package once.

Verified on Windows: Settings accent hex now reads `#0078D7`; selected-tab pixel sampled
(29,72,100) and the background corner cooled from the orange-era (59,57,54) to (44,51,54).
Packaged installer: `target/release/bundle/drift-desktop_0.1.0_x64-setup.exe`.

## Phase 8 — new-file notifications

New inbox arrivals should announce themselves while Drift's window is hidden or unfocused.

- [x] Native `notify-rust` module (`apps/desktop/native/src/notify.rs`): background thread,
      one coalesced toast per batch, click activates Drift (`NativeEvent::Show`).
- [x] Detection in the UI change-drain: seed seen inbox IDs silently, toast only for
      genuinely new IDs, 30s minimum interval, never while the window is focused.
- [x] Settings → Appearance “Notifications” On/Off row; persisted `notifications`
      preference (default on).
- [x] Single release build, drop a temp file into a watched folder while hidden (toast +
      log), click activates, toggle off stays silent, cleanup, package once.

Verified on Windows: dropping a file into a temp watched folder while hidden logged
`notification shown` (unpackaged build included); toggling Notifications off persisted
`"notifications": false` and a further file produced no toast; toggling back on persisted
`true` and, after the 30s cooldown, fired again. Test folder row and temp files removed.
Packaged installer: `target/release/bundle/drift-desktop_0.1.0_x64-setup.exe`.

## Phase 9 — reliable actionable notifications and legible UI

Status: complete

The Phase 8 toast was unreliable on Windows (PowerShell fallback identity, no activation
registration, focus/cooldown suppression) and the Phase 5–7 accent tinting made text hard to
read with real desktop accents.

- [x] **Notification delivery**
  - [x] Register a per-user Windows AppUserModelID (Start Menu shortcut + `AppUserModelId`
        metadata) and a `drift://` / `drift-dev://` protocol handler on startup; debug builds
        use a separate identity (`com.slipperydrunk.drift.dev`, “Drift Dev”).
  - [x] Show Windows toasts under Drift's AUMID with protocol activation through a native
        `windows` crate implementation (`notify/windows.rs`), replacing the PowerShell fallback.
  - [x] Extend the single-instance socket to carry `show` / `action <kind>:<id>` so clicks work
        from Action Center after timeout and after Drift is relaunched. A cold launch opened by
        a protocol URI handles the action hidden or visible as appropriate.
  - [x] Replace the viewport-focus heuristic and 30-second cooldown with tracked visibility and
        a debounced (700 ms) queue. Files seen while the window is visibly focused are marked
        seen without queuing stale toasts; hidden windows always count as away.
  - [x] Settings probes authoritative Windows policy blocks instead of the legacy
        `ToastEnabled` registry value (Windows 11 left that value at `0` while notifications
        were actually enabled). Settings always offers **Send test notification** and
        **Open notification settings**; Drift never changes OS notification settings.
- [x] **Actionable notifications**
  - [x] Single-file toasts show filename, watched folder, size, and suggestion/rule (plus
        duplicate information); clicking the body/review opens Drift with that item selected.
  - [x] Buttons mirror Inbox decisions. Windows shows the four core actions inline —
        **File** (when suggested), **Choose**, **Ignore**, **Trash** — so labels stay on one
        line. Five-button labels were tested and wrapped mid-word, so Windows caps at four;
        macOS/Linux toasts carry up to five (including **Open** / **Reveal**).
  - [x] File and Trash run without opening the window and send a confirmation toast with
        **Undo**; Undo restores and confirms. Stale/already-handled ids fail safely with an
        error toast and UI refresh.
  - [x] **Choose** opens Drift on that item and starts the native folder picker; Ignore,
        Open and Reveal call the same backend actions as the Inbox.
  - [x] Batches of 1–3 files produce individual toasts; larger batches produce one
        “N new files arrived” summary toast with **Review in Drift**.
- [x] **Legible UI while keeping desktop-following theme and accent**
  - [x] Preserved the `theme` (System/Light/Dark), `systemAccent` and `notifications` settings,
        their JSON keys, live OS following, and existing user values. No migration or reset.
  - [x] Moved palette derivation into `theme.rs`: neutral surfaces for either mode, accent
        kept on primary/active controls, separate contrast-safe `accent_text`, `accent_edge`,
        `accent_fill/hover/pressed` and `on_accent` tokens, and fixed semantic pairs. Text is
        ≥ 4.5:1 and control/focus edges ≥ 3:1 across representative accents (brand, Windows
        blue, yellow, magenta, green, red, gray, near-white, near-black).
  - [x] Bundled OFL Inter (Regular/Medium/SemiBold) and JetBrains Mono Medium fonts; raised
        body copy to 15px, metadata to 12.5–13.5px, and headings to 23px, with clearer spacing,
        card borders, selected-row bar, buttons, status badges, keycap footer hints and solid
        ink-coloured scroll bars.
  - [x] Reworked the header/nav (brand row + roomy tab row with count-bearing Inbox/Folders
        tabs, selected tab accent-filled), every view's headings/cards/empty state, segmented
        Appearance controls, real switch controls (mouse + keyboard activation), and Settings
        scrolling inside its panel. Wide/maximized windows centre the working column at 1180px.
  - [x] Pinned the footer with exact content/footer rectangles so the minimum 700×520 window
        keeps the full footer visible even when the Inbox list overflows; scrolling lists no
        longer expand their parent frame.

- [x] **Verification and docs**
  - [x] Fixed stale `Settings` test literals in `drift-core` and `drift-platform`.
  - [x] `cargo fmt --check`, `cargo clippy --workspace --all-targets --locked -- -D warnings`,
        and `cargo test --workspace --locked` pass.
  - [x] Added palette/contrast tests, toast-plan/burst/limit tests, Windows toast XML/escaping
        tests, URI/key/instance-command tests and launch argument tests (23 desktop unit
        tests, plus the existing workspace suites).
  - [x] Windows 11 manual verification: notified hidden window via debug build, saw the real
        “Drift Dev” toast with Drift icon, filename, metadata, suggestion and four inline
        buttons; clicked the real **File** button and verified protocol activation moved the
        file and produced the “Filed … / Undo” confirmation; verified direct protocol actions
        for Review, Choose (native folder picker appeared and cancelled cleanly), Ignore,
        Trash, Undo (move and Trash), stale-id error toast, hidden-batch summary (“4 new files
        arrived”), and cold-launch protocol action with no running instance. Verified release
        build registration: `com.slipperydrunk.drift` shortcut, AppUserModelId metadata and
        `drift://` command all point at `target/release/drift-desktop.exe`.
  - [x] UI manual verification: Light/Dark/System in separate launches, System accent
        #0078D7 and Drift brand accent, Settings guidance row, default 916×699 and minimum
        716×559 outer windows, scrolling Settings, multiple Inbox rows and empty state.
  - [x] Restored the original user database/settings, removed test files and debug
        “Drift Dev” registration, and restored Windows Notifications to its original Off
        state after toast testing. Note: enabling Windows notifications is required for
        toasts; Drift now guides users there safely without reading stale toggle values.
  - [x] Updated README, docs/DEVELOPMENT.md notification/theme architecture notes, and this
        document.
