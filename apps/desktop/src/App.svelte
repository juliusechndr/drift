<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import FileGlyph from "./lib/FileGlyph.svelte";
  import { fileCaption, formatBytes, formatRelativeTime, historyAction } from "./lib/format";
  import {
    INITIAL_RULES,
    INITIAL_STATUS,
    describeStatus,
    type AppStatus,
    type FiledFile,
    type HistoryEntry,
    type InboxItem,
    type RulesState,
    type TrashedFile,
    type WatchedFolder,
  } from "./lib/types";

  type View = "inbox" | "folders" | "rules" | "history";

  interface NoticeAction {
    label: string;
    title: string;
    run: () => void | Promise<void>;
  }

  interface Notice {
    tone: "error" | "success" | "info";
    text: string;
    /** Optional follow-up button rendered inside the notice (e.g. "Always do this"). */
    action?: NoticeAction;
  }

  /** A filing or trash from this session; Ctrl+Z reverses the newest one first. */
  interface UndoEntry {
    operationId: number;
    originalName: string;
    kind: "move" | "trash";
  }

  let status = $state<AppStatus>({ ...INITIAL_STATUS });
  let inbox = $state<InboxItem[]>([]);
  let folders = $state<WatchedFolder[]>([]);
  let rules = $state<RulesState>({ ...INITIAL_RULES, rules: [] });
  let history = $state<HistoryEntry[]>([]);
  let loaded = $state(false);
  // Bumped on every `palette-shown`; keying the palette re-mounts it, so the entrance
  // animation replays and per-open view state starts fresh.
  let showCount = $state(0);
  let view = $state<View>("inbox");
  let notice = $state<Notice | null>(null);
  let busy = $state(false);
  let removingId = $state<number | null>(null);
  let actionBusy = $state(false);
  let autostartBusy = $state(false);
  // Filings and trashes from this session, newest last; Ctrl+Z undoes them in reverse.
  let undoStack = $state<UndoEntry[]>([]);
  let selectedIndex = $state(0);
  let now = $state(Date.now());

  const pill = $derived(describeStatus(status, loaded));
  const allMissing = $derived(folders.length > 0 && folders.every((folder) => folder.missing));
  const singleFolder = $derived(folders.length === 1 ? folders[0] : null);
  const selected: InboxItem | null = $derived(
    inbox[Math.min(selectedIndex, Math.max(inbox.length - 1, 0))] ?? null,
  );
  const undoKeyLabel = $derived(status.hotkeyLabel.includes("⌘") ? "⌘Z" : "Ctrl+Z");
  const noticeIcon = $derived(
    notice?.tone === "success" ? "success" : notice?.tone === "error" ? "error" : "info",
  );

  // Keep the selected row visible while arrowing through a long inbox.
  $effect(() => {
    const id = selected?.id;
    if (view === "inbox" && id !== undefined) {
      document.querySelector(".file-row.is-selected")?.scrollIntoView({ block: "nearest" });
    }
  });

  function errorText(err: unknown): string {
    if (typeof err === "string") return err;
    if (err instanceof Error) return err.message;
    return String(err);
  }

  function clampSelection() {
    selectedIndex = Math.min(selectedIndex, Math.max(inbox.length - 1, 0));
  }

  function blurActive() {
    if (document.activeElement instanceof HTMLElement) {
      document.activeElement.blur();
    }
  }

  async function refreshAll() {
    try {
      const [nextStatus, nextInbox, nextFolders, nextRules, nextHistory] = await Promise.all([
        invoke<AppStatus>("get_status"),
        invoke<InboxItem[]>("get_inbox"),
        invoke<WatchedFolder[]>("get_watched_folders"),
        invoke<RulesState>("get_rules"),
        invoke<HistoryEntry[]>("get_history"),
      ]);
      status = nextStatus;
      inbox = nextInbox;
      folders = nextFolders;
      rules = nextRules;
      history = nextHistory;
      loaded = true;
      clampSelection();
      now = Date.now();
    } catch (err) {
      console.error("drift: could not load state", err);
    }
  }

  function close() {
    void invoke("hide_palette").catch((err) => console.error("drift: could not hide the palette", err));
  }

  function setView(next: View) {
    view = next;
    notice = null;
    blurActive();
  }

  /**
   * Opens the native folder picker. The backend suppresses click-away hiding while the
   * dialog is open (`set_modal_open`) and refocuses the palette when it closes.
   */
  async function pickFolder(title: string): Promise<string | null> {
    await invoke("set_modal_open", { open: true });
    try {
      const picked = await open({
        directory: true,
        multiple: false,
        title,
      });
      return typeof picked === "string" ? picked : null;
    } finally {
      await invoke("set_modal_open", { open: false });
    }
  }

  async function addFolder() {
    if (busy) return;
    notice = null;
    busy = true;
    try {
      const path = await pickFolder("Choose a folder to watch");
      if (path === null) return;
      await invoke<WatchedFolder>("add_watch_folder", { path });
      now = Date.now();
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    } finally {
      busy = false;
      blurActive();
    }
  }

  async function removeFolder(id: number) {
    if (busy || removingId !== null) return;
    notice = null;
    removingId = id;
    try {
      await invoke("remove_watch_folder", { id });
      now = Date.now();
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    } finally {
      removingId = null;
      blurActive();
    }
  }

  async function reloadRules() {
    if (busy) return;
    notice = null;
    busy = true;
    try {
      await invoke("reload_rules");
      now = Date.now();
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    } finally {
      busy = false;
      blurActive();
    }
  }

  async function editRules() {
    if (busy) return;
    notice = null;
    busy = true;
    try {
      await invoke("open_rules_file");
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    } finally {
      busy = false;
      blurActive();
    }
  }

  async function revealRulesFile() {
    if (busy) return;
    notice = null;
    busy = true;
    try {
      await invoke("reveal_rules_file");
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    } finally {
      busy = false;
      blurActive();
    }
  }

  function selectIndex(index: number) {
    if (index >= 0 && index < inbox.length) {
      selectedIndex = index;
    }
  }

  function moveSelection(delta: number) {
    if (inbox.length === 0) return;
    selectedIndex = Math.min(Math.max(selectedIndex + delta, 0), inbox.length - 1);
  }

  function filedMessage(filed: FiledFile): string {
    const renamed = filed.targetName !== filed.originalName;
    return renamed
      ? `Filed “${filed.originalName}” → ${filed.destinationDisplay} as “${filed.targetName}”`
      : `Filed “${filed.originalName}” → ${filed.destinationDisplay}`;
  }

  function rememberUndo(filed: { operationId: number; originalName: string }, kind: UndoEntry["kind"]) {
    undoStack = [
      ...undoStack,
      { operationId: filed.operationId, originalName: filed.originalName, kind },
    ];
  }

  function undoTarget(entry: UndoEntry): string {
    return entry.kind === "trash"
      ? `Restored “${entry.originalName}” from the Trash.`
      : `Restored “${entry.originalName}” to its folder.`;
  }

  async function approveItem(item: InboxItem | null) {
    if (actionBusy || busy || !item) return;
    if (!item.suggestion) {
      notice = {
        tone: "info",
        text: `No rule matches “${item.name}” yet. Press e to choose a folder, or add a rule in Rules.`,
      };
      return;
    }
    notice = null;
    actionBusy = true;
    try {
      const filed = await invoke<FiledFile>("approve_file", { id: item.id });
      rememberUndo(filed, "move");
      notice = { tone: "success", text: filedMessage(filed) };
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    } finally {
      actionBusy = false;
    }
  }

  /** Manual destination picker: choose a folder, move the file there, offer to learn a rule. */
  async function chooseWhere(item: InboxItem | null) {
    if (actionBusy || busy || !item) return;
    notice = null;
    actionBusy = true;
    try {
      const destination = await pickFolder(`File “${item.name}” to…`);
      if (destination === null) return;
      const filed = await invoke<FiledFile>("file_to_folder", { id: item.id, destination });
      rememberUndo(filed, "move");
      const filter = item.ext ? `a rule for .${item.ext} files` : "a rule for this kind of file";
      notice = {
        tone: "success",
        text: filedMessage(filed),
        action: {
          label: "Always do this",
          title: `Add ${filter} pointing to ${filed.destinationDisplay}`,
          run: () => learnRule(filed),
        },
      };
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    } finally {
      actionBusy = false;
    }
  }

  /** Turns a manual filing into a persistent rule via "Always do this". */
  async function learnRule(filed: FiledFile) {
    if (actionBusy || busy) return;
    actionBusy = true;
    try {
      const ruleName = await invoke<string>("learn_rule_from_operation", {
        operationId: filed.operationId,
      });
      const about = filed.originalName.includes(".")
        ? `new ${filed.originalName.slice(filed.originalName.lastIndexOf("."))} files`
        : "similar files";
      notice = {
        tone: "success",
        text: `Added rule “${ruleName}”. ${about[0].toUpperCase()}${about.slice(1)} will be suggested to ${filed.destinationDisplay}.`,
      };
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    } finally {
      actionBusy = false;
      blurActive();
    }
  }

  /** Moves a pending file to the OS recycle bin; Ctrl+Z or History can bring it back. */
  async function trashItem(item: InboxItem | null) {
    if (actionBusy || busy || !item) return;
    notice = null;
    actionBusy = true;
    try {
      const trashed = await invoke<TrashedFile>("trash_file", { id: item.id });
      rememberUndo(trashed, "trash");
      notice = { tone: "info", text: `Moved “${trashed.originalName}” to the Trash.` };
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    } finally {
      actionBusy = false;
    }
  }

  async function ignoreItem(item: InboxItem | null) {
    if (actionBusy || busy || !item) return;
    notice = null;
    actionBusy = true;
    try {
      await invoke("ignore_file", { id: item.id });
      notice = { tone: "info", text: `Ignored “${item.name}”. The file stays where it is.` };
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    } finally {
      actionBusy = false;
    }
  }

  async function undoLast() {
    if (actionBusy || busy) return;
    const entry = undoStack[undoStack.length - 1];
    if (!entry) {
      notice = { tone: "info", text: "Nothing to undo in this session." };
      return;
    }
    notice = null;
    actionBusy = true;
    try {
      await invoke("undo_operation", { operationId: entry.operationId });
      undoStack = undoStack.slice(0, -1);
      notice = { tone: "success", text: undoTarget(entry) };
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    } finally {
      actionBusy = false;
    }
  }

  /** Undo a completed move or trash straight from the History view. */
  async function undoHistoryEntry(entry: HistoryEntry) {
    if (actionBusy || busy) return;
    notice = null;
    actionBusy = true;
    try {
      await invoke("undo_operation", { operationId: entry.id });
      undoStack = undoStack.filter((item) => item.operationId !== entry.id);
      notice = {
        tone: "success",
        text:
          entry.kind === "trash"
            ? `Restored “${entry.fileName}” from the Trash.`
            : `Restored “${entry.fileName}” to its folder.`,
      };
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    } finally {
      actionBusy = false;
      blurActive();
    }
  }

  /** Double-click: approve when there is a suggestion, otherwise open the folder picker. */
  function activateItem(item: InboxItem) {
    if (item.suggestion) {
      void approveItem(item);
    } else {
      void chooseWhere(item);
    }
  }

  async function toggleAutostart() {
    if (autostartBusy || busy) return;
    notice = null;
    autostartBusy = true;
    try {
      await invoke("set_autostart", { enabled: !status.autostartEnabled });
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    } finally {
      autostartBusy = false;
      blurActive();
    }
  }

  async function openItem(item: InboxItem | null) {
    if (actionBusy || busy || !item) return;
    try {
      await invoke("open_inbox_file", { id: item.id });
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    }
  }

  async function revealItem(item: InboxItem | null) {
    if (actionBusy || busy || !item) return;
    try {
      await invoke("reveal_inbox_file", { id: item.id });
    } catch (err) {
      notice = { tone: "error", text: errorText(err) };
    }
  }

  onMount(() => {
    let disposed = false;
    const unlisten: UnlistenFn[] = [];

    void (async () => {
      try {
        const subscriptions: Array<Promise<UnlistenFn>> = [
          listen<AppStatus>("status-changed", (event) => {
            status = event.payload;
            loaded = true;
          }),
          listen<InboxItem[]>("inbox-changed", (event) => {
            inbox = event.payload;
            clampSelection();
            now = Date.now();
          }),
          listen<WatchedFolder[]>("folders-changed", (event) => {
            folders = event.payload;
          }),
          listen<RulesState>("rules-changed", (event) => {
            rules = event.payload;
          }),
          listen<HistoryEntry[]>("history-changed", (event) => {
            history = event.payload;
          }),
          listen("palette-shown", () => {
            showCount += 1;
            view = "inbox";
            notice = null;
            removingId = null;
            selectedIndex = 0;
            void refreshAll();
          }),
        ];
        const stops = await Promise.all(subscriptions);
        if (disposed) {
          for (const stop of stops) stop();
          return;
        }
        unlisten.push(...stops);
      } catch (err) {
        console.error("drift: could not subscribe to backend events", err);
      }
    })();

    void refreshAll();

    // Keeps "just now" / "N min ago" labels honest while the palette sits open.
    const clock = window.setInterval(() => {
      now = Date.now();
    }, 30_000);

    function onKeydown(event: KeyboardEvent) {
      if (event.key === "Escape") {
        event.preventDefault();
        close();
        return;
      }
      if (!loaded) return;

      // While a real control has focus, let it handle its own activation keys. Rows are
      // the exception: they only select, so inbox shortcuts stay active on them.
      const target = event.target;
      const onOtherControl =
        target instanceof HTMLElement &&
        target.closest("button") !== null &&
        !target.classList.contains("file-row");
      if (onOtherControl) return;

      const mod = event.ctrlKey || event.metaKey;
      if (mod && event.key.toLowerCase() === "z") {
        event.preventDefault();
        if (!event.repeat) void undoLast();
        return;
      }
      // 1–4 switch views from anywhere; the footer/tab titles document them.
      if (!mod && !event.altKey && !event.repeat) {
        const tabs: Record<string, View> = {
          "1": "inbox",
          "2": "folders",
          "3": "rules",
          "4": "history",
        };
        const next = tabs[event.key];
        if (next) {
          event.preventDefault();
          setView(next);
          return;
        }
      }
      if (mod || event.altKey || event.repeat || view !== "inbox") return;

      switch (event.key) {
        case "ArrowDown":
        case "j":
          event.preventDefault();
          moveSelection(1);
          break;
        case "ArrowUp":
        case "k":
          event.preventDefault();
          moveSelection(-1);
          break;
        case "Enter":
          event.preventDefault();
          void approveItem(selected);
          break;
        case "e":
        case "E":
          event.preventDefault();
          void chooseWhere(selected);
          break;
        case "Delete":
          event.preventDefault();
          void trashItem(selected);
          break;
        case "i":
        case "I":
          event.preventDefault();
          void ignoreItem(selected);
          break;
        case "o":
        case "O":
          event.preventDefault();
          void openItem(selected);
          break;
        case "r":
        case "R":
          event.preventDefault();
          void revealItem(selected);
          break;
        default:
          break;
      }
    }
    window.addEventListener("keydown", onKeydown);

    return () => {
      disposed = true;
      window.clearInterval(clock);
      window.removeEventListener("keydown", onKeydown);
      for (const stop of unlisten) {
        stop();
      }
    };
  });
</script>

<div class="stage">
  {#key showCount}
    <div class="palette" role="dialog" aria-label="Drift palette" aria-modal="true" tabindex="-1">
      <header class="topbar">
        <div class="brand">
          <span class="brand-mark" aria-hidden="true">
            <svg viewBox="0 0 24 24">
              <path d="M22 12h-6l-2 3h-4l-2-3H2" />
              <path
                d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"
              />
            </svg>
          </span>
          <span class="brand-name">Drift</span>
        </div>

        <div class="topbar-right">
          {#if loaded}
            <div class="view-tabs" role="group" aria-label="Switch view">
              <button
                class="view-tab{view === 'inbox' ? ' is-active' : ''}"
                type="button"
                aria-pressed={view === "inbox"}
                onclick={() => setView("inbox")}
                title="Files waiting for a decision (1)"
              >
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M22 12h-6l-2 3h-4l-2-3H2" />
                  <path
                    d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"
                  />
                </svg>
                <span>Inbox</span><span class="count">{inbox.length}</span>
              </button>
              <button
                class="view-tab{view === 'folders' ? ' is-active' : ''}"
                type="button"
                aria-pressed={view === "folders"}
                onclick={() => setView("folders")}
                title="Manage watched folders (2)"
              >
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
                </svg>
                <span>Folders</span><span class="count">{folders.length}</span>
              </button>
              <button
                class="view-tab{view === 'rules' ? ' is-active' : ''}"
                type="button"
                aria-pressed={view === "rules"}
                onclick={() => setView("rules")}
                title={rules.error
                  ? "Rules — needs attention (3)"
                  : "Rules for suggesting destinations (3)"}
              >
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M4 7h9" /><path d="M19 7h1" /><circle cx="16" cy="7" r="2.3" />
                  <path d="M4 17h2" /><path d="M12 17h8" /><circle cx="9" cy="17" r="2.3" />
                </svg>
                <span>Rules</span>
                {#if rules.error}<span class="tab-alert" aria-hidden="true"></span>{/if}
              </button>
              <button
                class="view-tab{view === 'history' ? ' is-active' : ''}"
                type="button"
                aria-pressed={view === "history"}
                onclick={() => setView("history")}
                title="Recent moves and trashes you can undo (4)"
              >
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M3 12a9 9 0 1 0 3-6.7" /><path d="M3 4v5h5" /><path d="M12 7v5l3 2" />
                </svg>
                <span>History</span>
              </button>
            </div>
          {/if}

          <div class="status-pill" data-tone={pill.tone} title={pill.title} role="status">
            <span class="status-dot" aria-hidden="true"></span>
            <span>{pill.label}</span>
          </div>
        </div>
      </header>

      <main class="content">
        {#if status.hotkeyHint}
          <div class="platform-hint" role="note">
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <rect x="3" y="6" width="18" height="12" rx="2" />
              <path d="M7 10h.01M11 10h.01M15 10h.01M7 14h10" />
            </svg>
            <span>{status.hotkeyHint}</span>
          </div>
        {/if}

        {#if notice}
          <div
            class="notice"
            data-tone={notice.tone}
            role={notice.tone === "error" ? "alert" : "status"}
          >
            <svg viewBox="0 0 24 24" aria-hidden="true">
              {#if noticeIcon === "success"}
                <circle cx="12" cy="12" r="9" />
                <path d="m8 12.5 2.6 2.6L16 9.7" />
              {:else if noticeIcon === "error"}
                <circle cx="12" cy="12" r="9" />
                <path d="M12 7.5v5.5" />
                <path d="M12 16.5h.01" />
              {:else}
                <circle cx="12" cy="12" r="9" />
                <path d="M12 11v5" />
                <path d="M12 7.5h.01" />
              {/if}
            </svg>
            <span class="notice-text">{notice.text}</span>
            {#if notice.action}
              <button
                class="notice-action"
                type="button"
                onclick={() => notice?.action?.run()}
                title={notice.action.title}
              >
                {notice.action.label}
              </button>
            {/if}
          </div>
        {/if}

        {#if !loaded}
          <div class="empty-area">
            <div class="empty">
              <div class="empty-emblem" aria-hidden="true">
                <svg viewBox="0 0 24 24">
                  <path d="M22 12h-6l-2 3h-4l-2-3H2" />
                  <path
                    d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"
                  />
                </svg>
              </div>
              <h1>Getting things ready…</h1>
            </div>
          </div>
        {:else if view === "inbox"}
          {#if inbox.length > 0}
            <div class="scroll-area">
              <ul class="inbox-list" aria-label="Files waiting in your inbox">
                {#each inbox as item, index (item.id)}
                  <li>
                    <button
                      class="file-row{selected?.id === item.id ? ' is-selected' : ''}"
                      type="button"
                      onclick={() => selectIndex(index)}
                      ondblclick={() => activateItem(item)}
                      title={item.path}
                      aria-current={selected?.id === item.id ? "true" : undefined}
                    >
                      <span class="file-icon" data-kind={item.kind} aria-hidden="true">
                        <FileGlyph kind={item.kind} />
                      </span>
                      <span class="file-info">
                        <span class="file-name">{item.name}</span>
                        <span class="file-meta">
                          <span class="meta-folder" title={`In ${item.folderName}`}
                            >{item.folderName}</span
                          >
                          <span class="sep" aria-hidden="true">·</span>
                          <span>{fileCaption(item)}</span>
                          <span class="sep" aria-hidden="true">·</span>
                          <span>{formatBytes(item.sizeBytes)}</span>
                          <span class="sep" aria-hidden="true">·</span>
                          <span>{formatRelativeTime(item.detectedAtMs, now)}</span>
                        </span>
                      </span>
                      <span class="file-side">
                        {#if item.duplicate}
                          <span
                            class="duplicate-chip"
                            data-location={item.duplicate.location}
                            title={`${item.duplicate.location === "filed"
                              ? "Same bytes as the filed copy"
                              : "Same bytes as the tracked file"} ${item.duplicate.ofName} (${item.duplicate.ofPath})`}
                          >
                            <svg viewBox="0 0 24 24" aria-hidden="true">
                              <rect x="9" y="9" width="11" height="11" rx="2" />
                              <path d="M5 15V6a2 2 0 0 1 2-2h9" />
                            </svg>
                            <span class="duplicate-text">Same as {item.duplicate.ofName}</span>
                          </span>
                        {/if}
                        {#if item.suggestion}
                          <span
                            class="suggestion"
                            title={`${item.suggestion.ruleName} · priority ${item.suggestion.priority} → ${item.suggestion.destinationDir}`}
                          >
                            <span class="target-pill">
                              <svg viewBox="0 0 24 24" aria-hidden="true">
                                <path d="M5 18 19 6" /><path d="M10 6h9v9" />
                              </svg>
                              <span class="target-text">{item.suggestion.destinationDisplay}</span>
                            </span>
                            <span class="suggestion-note">
                              {item.suggestion.renamed
                                ? `${item.suggestion.ruleName} · as ${item.suggestion.suggestedName}`
                                : item.suggestion.ruleName}
                            </span>
                          </span>
                        {:else}
                          <span
                            class="no-rule"
                            title="No rule matches this file yet. Press e to choose where it goes, or add one in Rules."
                            >No rule</span
                          >
                        {/if}
                      </span>
                    </button>
                  </li>
                {/each}
              </ul>
            </div>
            <div class="action-bar" aria-label="Keyboard shortcuts">
              <span class="action-hint"><kbd>↑↓</kbd><span>Select</span></span>
              <span class="action-hint"><kbd>Enter</kbd><span>File</span></span>
              <span class="action-hint"><kbd>e</kbd><span>Where…</span></span>
              <span class="action-hint"><kbd>Del</kbd><span>Trash</span></span>
              <span class="action-hint"><kbd>i</kbd><span>Ignore</span></span>
              <span class="action-hint"><kbd>o</kbd><span>Open</span></span>
              <span class="action-hint"><kbd>r</kbd><span>Reveal</span></span>
              <span class="action-hint"><kbd>{undoKeyLabel}</kbd><span>Undo</span></span>
            </div>
          {:else}
            <div class="empty-area">
              <div class="empty">
                <div class="empty-emblem" aria-hidden="true">
                  <svg viewBox="0 0 24 24">
                    <path d="M22 12h-6l-2 3h-4l-2-3H2" />
                    <path
                      d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"
                    />
                  </svg>
                </div>

                {#if folders.length === 0}
                  <h1>Start with a folder</h1>
                  <p>
                    Pick where files pile up, like Downloads or Desktop. New files that arrive there will
                    show up here.
                  </p>
                  <button class="btn-primary" type="button" onclick={addFolder} disabled={busy}>
                    <svg viewBox="0 0 24 24" aria-hidden="true">
                      <path d="M12 5v14" />
                      <path d="M5 12h14" />
                    </svg>
                    <span>{busy ? "Opening…" : "Add folder…"}</span>
                  </button>
                {:else if allMissing}
                  <h1>Folder not found</h1>
                  <p>
                    The watched folder can’t be reached right now. Open Folders to point Drift at it again.
                  </p>
                {:else}
                  <h1>Inbox is clear</h1>
                  {#if singleFolder}
                    <p>
                      Drop a new file into <strong>{singleFolder.name}</strong> and it will show up here.
                    </p>
                  {:else}
                    <p>Drop a new file into any watched folder and it will show up here.</p>
                  {/if}
                {/if}
              </div>
            </div>
          {/if}
        {:else if view === "folders"}
          <div class="pane folders-view">
            <div class="folders-head">
              <div>
                <h2>Watched folders</h2>
                <p>Only new arrivals are collected. Files already there are left alone.</p>
              </div>
              <button class="btn-primary small" type="button" onclick={addFolder} disabled={busy}>
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M12 5v14" />
                  <path d="M5 12h14" />
                </svg>
                <span>{busy ? "Opening…" : "Add folder…"}</span>
              </button>
            </div>

            {#if folders.length === 0}
              <p class="folders-empty">No folders yet. Add one to start collecting new files.</p>
            {:else}
              <ul class="folder-list" aria-label="Watched folders">
                {#each folders as folder (folder.id)}
                  <li class="folder-row{folder.missing ? ' is-missing' : ''}">
                    <span class="folder-icon" aria-hidden="true">
                      <svg viewBox="0 0 24 24">
                        <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
                      </svg>
                    </span>
                    <span class="folder-info">
                      <span class="folder-name">
                        <span class="folder-name-text">{folder.name}</span>
                        {#if folder.missing}<span class="missing-chip">Not found</span>{/if}
                      </span>
                      <span class="folder-path" title={folder.path}>{folder.path}</span>
                    </span>
                    <button
                      class="btn-ghost danger"
                      type="button"
                      onclick={() => removeFolder(folder.id)}
                      disabled={busy || removingId !== null}
                      title={`Stop watching ${folder.name}`}
                    >
                      {removingId === folder.id ? "Removing…" : "Remove"}
                    </button>
                  </li>
                {/each}
              </ul>
            {/if}

            <div class="setting-card">
              <span class="setting-icon" aria-hidden="true">
                <svg viewBox="0 0 24 24">
                  <path d="M12 3v10" /><path d="m8 9 4 4 4-4" />
                  <path d="M4 15v3a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-3" />
                </svg>
              </span>
              <span class="setting-info">
                <span class="setting-title">Launch at login</span>
                <span class="setting-desc">Start Drift quietly in the tray when you sign in.</span>
              </span>
              <button
                class="switch{status.autostartEnabled ? ' is-on' : ''}"
                type="button"
                role="switch"
                aria-checked={status.autostartEnabled}
                aria-label="Launch at login"
                title={status.autostartEnabled
                  ? "Stop launching Drift at login"
                  : "Launch Drift when you sign in"}
                onclick={toggleAutostart}
                disabled={autostartBusy || busy}
              >
                <span class="switch-knob"></span>
              </button>
            </div>
          </div>
        {:else if view === "rules"}
          <div class="pane rules-view">
            <div class="rules-head">
              <div class="rules-title">
                <h2>Rules</h2>
                <p>Edits apply automatically. Highest priority wins; ties go to the rule listed first.</p>
                <span class="rules-path" title={rules.path}>{rules.path}</span>
              </div>
              <div class="rules-actions">
                <button
                  class="btn-ghost"
                  type="button"
                  onclick={reloadRules}
                  disabled={busy}
                  title="Reload rules.toml now"
                >
                  Reload
                </button>
                <button
                  class="btn-ghost"
                  type="button"
                  onclick={revealRulesFile}
                  disabled={busy}
                  title="Show rules.toml in the file manager"
                >
                  Reveal
                </button>
                <button
                  class="btn-primary small"
                  type="button"
                  onclick={editRules}
                  disabled={busy}
                  title="Open rules.toml in your default editor"
                >
                  Edit rules.toml
                </button>
              </div>
            </div>

            {#if rules.error}
              <div class="rules-error" role="alert">
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <circle cx="12" cy="12" r="9" />
                  <path d="M12 7.5v5.5" />
                  <path d="M12 16.5h.01" />
                </svg>
                <div>
                  <strong>
                    {rules.rules.length > 0
                      ? "Still using the previous rules"
                      : "No rules are active until this is fixed"}
                  </strong>
                  <span>{rules.error}</span>
                </div>
              </div>
            {/if}

            {#if rules.rules.length === 0}
              <div class="rules-empty">
                <p>
                  No rules yet. Add a <code>[[rules]]</code> entry in <code>rules.toml</code> to give new
                  files a suggested home, then save the file.
                </p>
              </div>
            {:else}
              <ul class="rule-list" aria-label="Active rules in evaluation order">
                {#each rules.rules as rule (rule.name)}
                  <li class="rule-row">
                    <span class="rule-priority" title={`Priority ${rule.priority} (higher wins)`}
                      >{rule.priority}</span
                    >
                    <span class="rule-info">
                      <span class="rule-name-text">{rule.name}</span>
                      <span class="rule-description">{rule.description}</span>
                      <span class="rule-target">
                        <svg viewBox="0 0 24 24" aria-hidden="true">
                          <path d="M5 18 19 6" /><path d="M10 6h9v9" />
                        </svg>
                        <span class="rule-destination">{rule.destination}</span>
                        {#if rule.filename}
                          <span class="rule-filename">as {rule.filename}</span>
                        {/if}
                      </span>
                    </span>
                  </li>
                {/each}
              </ul>
            {/if}
          </div>
        {:else}
          <div class="pane history-view">
            <div class="history-head">
              <div>
                <h2>History</h2>
                <p>Recent moves and trashes, newest first. Undo puts a file back where it came from.</p>
              </div>
            </div>

            {#if history.length === 0}
              <p class="history-empty">
                Nothing filed or trashed yet. Files you handle will be listed here.
              </p>
            {:else}
              <ul class="history-list" aria-label="Recent moves and trashes">
                {#each history as entry (entry.id)}
                  <li class="history-row{entry.status === 'undone' ? ' is-undone' : ''}">
                    <span class="history-icon" data-kind={entry.kind} aria-hidden="true">
                      {#if entry.kind === "trash"}
                        <svg viewBox="0 0 24 24">
                          <path d="M4 7h16" /><path d="M9 7V5a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2" />
                          <path d="m6 7 1 12a2 2 0 0 0 2 2h6a2 2 0 0 0 2-2l1-12" />
                          <path d="M10 11v6" /><path d="M14 11v6" />
                        </svg>
                      {:else}
                        <svg viewBox="0 0 24 24">
                          <path
                            d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z"
                          />
                          <path d="M12 10v5" /><path d="m9.5 12.5 2.5 2.5 2.5-2.5" />
                        </svg>
                      {/if}
                    </span>
                    <span class="history-info">
                      <span class="history-name-line">
                        <span class="history-name" title={entry.fromPath}>{entry.fileName}</span>
                        {#if entry.status === "undone"}
                          <span class="status-chip" data-status="undone">Undone</span>
                        {:else if entry.status === "failed"}
                          <span class="status-chip" data-status="failed">Failed</span>
                        {:else if entry.status === "pending"}
                          <span class="status-chip" data-status="pending">In progress</span>
                        {/if}
                      </span>
                      <span class="history-action" title={historyAction(entry)}
                        >{historyAction(entry)}</span
                      >
                      <span class="history-meta">
                        {#if entry.ruleName}
                          <span>{entry.ruleName}</span>
                          <span class="sep" aria-hidden="true">·</span>
                        {/if}
                        <span>{formatRelativeTime(entry.completedAtMs ?? entry.createdAtMs, now)}</span>
                        {#if entry.status === "undone" && entry.undoneAtMs !== null}
                          <span class="sep" aria-hidden="true">·</span>
                          <span>undone {formatRelativeTime(entry.undoneAtMs, now)}</span>
                        {/if}
                      </span>
                    </span>
                    {#if entry.canUndo}
                      <button
                        class="btn-ghost history-undo"
                        type="button"
                        onclick={() => undoHistoryEntry(entry)}
                        disabled={actionBusy || busy}
                        title={entry.kind === "trash"
                          ? `Restore “${entry.fileName}” from the Trash`
                          : `Move “${entry.fileName}” back to where it came from`}
                      >
                        Undo
                      </button>
                    {/if}
                  </li>
                {/each}
              </ul>
            {/if}
          </div>
        {/if}
      </main>

      <footer class="footer">
        <button class="key-hint" type="button" onclick={close} title="Close the palette">
          <kbd>Esc</kbd><span>Close</span>
        </button>

        {#if loaded}
          {#if status.hotkeyRegistered}
            <div class="key-hint as-label" title="Global shortcut that toggles Drift">
              <kbd>{status.hotkeyLabel}</kbd><span>Toggle</span>
            </div>
          {:else}
            <div class="tray-note" title={status.hotkeyHint ?? "Global hotkeys are unavailable"}>
              No global hotkey
            </div>
          {/if}
        {/if}
      </footer>
    </div>
  {/key}
</div>
