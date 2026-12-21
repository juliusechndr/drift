<script lang="ts">
  import { onMount } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { listen, type UnlistenFn } from "@tauri-apps/api/event";
  import { open } from "@tauri-apps/plugin-dialog";
  import FileGlyph from "./lib/FileGlyph.svelte";
  import { fileCaption, formatBytes, formatRelativeTime } from "./lib/format";
  import {
    INITIAL_STATUS,
    describeStatus,
    type AppStatus,
    type InboxItem,
    type WatchedFolder,
  } from "./lib/types";

  type View = "inbox" | "folders";

  let status = $state<AppStatus>({ ...INITIAL_STATUS });
  let inbox = $state<InboxItem[]>([]);
  let folders = $state<WatchedFolder[]>([]);
  let loaded = $state(false);
  // Bumped on every `palette-shown`; keying the palette re-mounts it, so the entrance
  // animation replays and per-open view state starts fresh.
  let showCount = $state(0);
  let view = $state<View>("inbox");
  let notice = $state<string | null>(null);
  let busy = $state(false);
  let removingId = $state<number | null>(null);
  let now = $state(Date.now());

  const pill = $derived(describeStatus(status, loaded));
  const allMissing = $derived(folders.length > 0 && folders.every((folder) => folder.missing));
  const singleFolder = $derived(folders.length === 1 ? folders[0] : null);

  function errorText(err: unknown): string {
    if (typeof err === "string") return err;
    if (err instanceof Error) return err.message;
    return String(err);
  }

  async function refreshAll() {
    try {
      const [nextStatus, nextInbox, nextFolders] = await Promise.all([
        invoke<AppStatus>("get_status"),
        invoke<InboxItem[]>("get_inbox"),
        invoke<WatchedFolder[]>("get_watched_folders"),
      ]);
      status = nextStatus;
      inbox = nextInbox;
      folders = nextFolders;
      loaded = true;
      now = Date.now();
    } catch (err) {
      console.error("drift: could not load state", err);
    }
  }

  function close() {
    void invoke("hide_palette").catch((err) => console.error("drift: could not hide the palette", err));
  }

  function toggleView() {
    view = view === "inbox" ? "folders" : "inbox";
    notice = null;
  }

  /**
   * Opens the native folder picker. The backend suppresses click-away hiding while the
   * dialog is open (`set_modal_open`) and refocuses the palette when it closes.
   */
  async function chooseFolder(): Promise<string | null> {
    await invoke("set_modal_open", { open: true });
    try {
      const picked = await open({
        directory: true,
        multiple: false,
        title: "Choose a folder to watch",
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
      const path = await chooseFolder();
      if (path === null) return;
      await invoke<WatchedFolder>("add_watch_folder", { path });
      now = Date.now();
    } catch (err) {
      notice = errorText(err);
    } finally {
      busy = false;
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
      notice = errorText(err);
    } finally {
      removingId = null;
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
            now = Date.now();
          }),
          listen<WatchedFolder[]>("folders-changed", (event) => {
            folders = event.payload;
          }),
          listen("palette-shown", () => {
            showCount += 1;
            view = "inbox";
            notice = null;
            removingId = null;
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
          {#if loaded && (folders.length > 0 || view === "folders")}
            <button
              class="view-toggle"
              type="button"
              onclick={toggleView}
              title={view === "inbox" ? "Manage watched folders" : "Back to the inbox"}
            >
              {#if view === "inbox"}
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
                </svg>
                <span>Folders</span><span class="count">{folders.length}</span>
              {:else}
                <svg viewBox="0 0 24 24" aria-hidden="true">
                  <path d="M22 12h-6l-2 3h-4l-2-3H2" />
                  <path
                    d="M5.45 5.11 2 12v6a2 2 0 0 0 2 2h16a2 2 0 0 0 2-2v-6l-3.45-6.89A2 2 0 0 0 16.76 4H7.24a2 2 0 0 0-1.79 1.11z"
                  />
                </svg>
                <span>Inbox</span><span class="count">{inbox.length}</span>
              {/if}
            </button>
          {/if}

          <div class="status-pill" data-tone={pill.tone} title={pill.title} role="status">
            <span class="status-dot" aria-hidden="true"></span>
            <span>{pill.label}</span>
          </div>
        </div>
      </header>

      <main class="content">
        {#if notice}
          <div class="notice" role="alert">
            <svg viewBox="0 0 24 24" aria-hidden="true">
              <circle cx="12" cy="12" r="9" />
              <path d="M12 7.5v5.5" />
              <path d="M12 16.5h.01" />
            </svg>
            <span>{notice}</span>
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
                {#each inbox as item (item.id)}
                  <li class="file-row" title={item.path}>
                    <span class="file-icon" data-kind={item.kind} aria-hidden="true">
                      <FileGlyph kind={item.kind} />
                    </span>
                    <span class="file-info">
                      <span class="file-name">{item.name}</span>
                      <span class="file-meta">
                        <span>{fileCaption(item)}</span>
                        <span class="sep" aria-hidden="true">·</span>
                        <span>{formatBytes(item.sizeBytes)}</span>
                        <span class="sep" aria-hidden="true">·</span>
                        <span>{formatRelativeTime(item.detectedAtMs, now)}</span>
                      </span>
                    </span>
                    <span class="folder-chip" title={`From ${item.folderName}`}>
                      <svg viewBox="0 0 24 24" aria-hidden="true">
                        <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2z" />
                      </svg>
                      <span class="folder-chip-text">{item.folderName}</span>
                    </span>
                  </li>
                {/each}
              </ul>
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
        {:else}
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
            <div class="tray-note" title="Global hotkeys are unavailable, so use the tray icon">
              Open Drift from the tray icon
            </div>
          {/if}
        {/if}
      </footer>
    </div>
  {/key}
</div>
