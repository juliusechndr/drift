# Launch kit

Drafts for announcing Drift. Everything here is a starting point: adjust the
voice, attach a real screenshot/GIF of the app, and check each community's
self-promotion rules before posting.

## Positioning

- **One line:** Drift is a local, rule-based file organizer that suggests where
  new downloads and screenshots should go — and asks before moving anything.
- **Search-friendly name:** always pair *Drift* with a category phrase such as
  "file organizer", "Downloads organizer", or "Hazel alternative for
  Windows/macOS/Linux". Bare "Drift" is ambiguous.
- **Keywords:** file organizer, auto-organize Downloads folder, desktop file
  automation, Hazel alternative, Rust desktop app, egui, local-first, visual rules,
  Windows, macOS, Linux.

## Before posting

1. Green CI on `main` and a tagged release with working Windows, macOS, and
   Linux installers attached.
2. A demo GIF or short video at the top of the README will land even harder
   than the static screenshot (`docs/assets/screenshot-inbox.png`): download
   arrives → notification/inbox suggestion → press `Enter` → undo.
3. Additional screenshots (e.g. History) with readable text are nice to
   have; the Inbox and Rules screenshots are already in the README.
4. Repository description and topics filled in, and the ready-made social card
   (`docs/assets/social-preview.png`, 1280×640) uploaded under **Settings →
   General → Social preview** (GitHub has no API for that upload).
5. A pinned issue or README line saying how to report bugs and what the known
   unsigned-build warnings mean.
6. Verify install paths on a clean machine/VM if possible.

## Show HN

**Title:** Show HN: Drift – local, rule-based file organizer for Windows, macOS, Linux

**Body:**

> Drift is a tray app that watches the folders where downloads and screenshots
> pile up, matches new files against rules you manage in the app, and suggests
> where each file should go. Nothing moves until you press Enter (or click File
> in the notification). Every move and trash is journaled and undoable, name
> collisions become numbered copies, and identical files are flagged with
> BLAKE3.
>
> I built it in Rust with egui because I wanted Hazel-style organization on
> Windows and Linux as well as macOS, without a cloud account or a browser
> runtime. Rules match on extension, file kind, filename glob/regex, and size,
> and destinations support `{{home}}`/`{{year}}` templates. If you file a file
> manually, Drift can remember that choice as a rule.
>
> Installers for all three platforms are on the Releases page. Builds are
> currently unsigned, so Windows SmartScreen and macOS Gatekeeper will ask for
> the usual confirmation. I would especially value feedback on the rule editor
> workflow, the notification actions, and any platform rough edges.
>
> Source and install notes: https://github.com/juliusechndr/drift

**First comment (optional context):**

> A few details HN tends to ask about:
>
> - Local-only: SQLite database (including rules) and `settings.json` in the
>   platform config/data folders; no cloud, account, or telemetry.
> - Native Rust/egui window and tray app; no Electron or WebView2.
> - macOS is tray-only; Linux Wayland has no global hotkey (use the tray or a
>   `drift-desktop --toggle` shortcut).
> - GPL-3.0 licensed. Happy to answer questions about the rule engine,
>   duplicate detection, or packaging.

## Reddit

Pick one or two subreddits that allow project posts and read their rules first.
Posting the same text to many subs on the same day gets filtered as spam.

### r/rust

**Title:** Drift: a local file organizer built with Rust and egui (Windows/macOS/Linux)

**Body:**

> I have been building Drift, a tray app that watches folders like Downloads
> and Desktop and suggests where new files should go based on rules in
> manage in the app. It is a native Rust/egui app with no browser runtime, and it
> runs on Windows, macOS, and Linux.
>
> Some implementation details that might be interesting here:
>
> - Built-in visual rule editor with file type, extension, name, and size matchers,
>   regex/glob advanced options, and template destinations.
> - BLAKE3 duplicate detection, hashing only same-size candidates on a
>   background worker.
> - Every move/trash is recorded in SQLite and undoable, including across
>   restarts; undo refuses rather than overwrite.
> - Desktop notifications with action buttons (Windows AppUserModelID toasts and
>   notify-rust on macOS/Linux), single-instance socket, tray menu, and a
>   global hotkey.
> - CI builds, lints, tests, and packages all three platforms.
>
> Installers are on the Releases page; the code and docs are in the
> repo: https://github.com/juliusechndr/drift
>
> Feedback on the rule format, Rust architecture, or packaging is welcome.

### r/software / r/coolgithubprojects / r/opensource

**Title:** Drift – open-source, local file organizer for Downloads and Desktop (Windows/macOS/Linux)

**Body:**

> I built Drift because I wanted Hazel-style file rules on Windows and Linux,
> and a simple inbox-style review on macOS.
>
> It sits in the tray, watches folders like Downloads and Desktop, and suggests
> where each new file should go using rules you manage in the app (file type,
> extensions, name, size, and more). Nothing moves until you approve it, every
> move/trash can be undone, duplicate files are flagged, and manual choices can
> be turned into rules.
>
> It is free, open source (GPL-3.0), local-only, and built natively in Rust —
> no account or cloud service. Installers for Windows, macOS, and Linux are on
> the Releases page (builds are unsigned, so expect the usual OS warnings).
>
> Repo and screenshots: https://github.com/juliusechndr/drift

## Product Hunt

**Tagline:** A calm, local inbox that files your Downloads for you.

**Short description:**

> Drift watches your Downloads, Desktop, and screenshot folders and suggests
> where each new file should go using rules you can edit in the app. Approve with
> Enter, undo anything, and keep everything local on Windows, macOS, or Linux.

**First comment:**

> Hi Product Hunt! Drift is a tray app for people whose Downloads folder is a
> mess. Instead of silently moving files, it shows each new arrival with a
> suggested destination from your saved rules; press Enter to file it, `e` to
> pick another folder, or ignore it. Every action is undoable, collisions never
> overwrite, and duplicate files are detected by content hash.
>
> It is open source, local-first, and native Rust/egui across Windows, macOS,
> and Linux. Would love feedback on what rules or integrations would make it
> useful for your workflow!

## X / Mastodon / Bluesky

> Drift is a local, open-source file organizer for Windows, macOS, and Linux. It
> watches Downloads/Desktop, suggests where each new file should go via rules
> you manage in the app, and only moves files when you say so. Undoable, duplicate-aware,
> native Rust/egui. Installers in Releases:
> https://github.com/juliusechndr/drift

## Where else to share (once, with context)

- Rust Weekly / This Week in Rust / AeroRust style newsletters (submit repo or
  project blurb).
- Hacker News *Show HN* (above).
- Relevant Linux/desktop communities (e.g. GNOME/KDE/floss project threads) —
  only where project self-posts are welcome.
- Awesome lists for Rust apps / local-first software / desktop apps (open a PR
  adding Drift where it genuinely fits).
- Short demo video posted to YouTube/peer tube with the repo linked in the
  description.

## What to avoid

- Posting the same link across many subreddits/Discords in one day, or asking
  for stars.
- Claiming a polished v1 if builds are unsigned and CI is red — fix CI and tag a
  release first, since installers are the conversion point.
- Leading with the name "Drift" alone; always include the category phrase so
  people searching "file organizer" can find it.
