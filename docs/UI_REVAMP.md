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
