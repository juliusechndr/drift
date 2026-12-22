/** Mirrors `drift_core::AppStatus` (serialized as camelCase). */
export interface AppStatus {
  /** True when the user paused watching. */
  paused: boolean;
  /** Accelerator in Tauri syntax, e.g. `CommandOrControl+Shift+Space`. */
  hotkey: string;
  /** Human-readable shortcut, e.g. `Ctrl+Shift+Space`. */
  hotkeyLabel: string;
  /** False when the OS refused the hotkey (already taken, or no global hotkeys on Wayland). */
  hotkeyRegistered: boolean;
  watchedFolderCount: number;
  inboxCount: number;
  /** True when the OS is configured to start Drift at login. */
  autostartEnabled: boolean;
  /** Recovery advice shown when the global hotkey is unavailable; null when it works. */
  hotkeyHint: string | null;
}

export const INITIAL_STATUS: AppStatus = {
  paused: false,
  hotkey: "",
  hotkeyLabel: "",
  hotkeyRegistered: true,
  watchedFolderCount: 0,
  inboxCount: 0,
  autostartEnabled: false,
  hotkeyHint: null,
};

export type FileKind =
  | "image"
  | "document"
  | "archive"
  | "installer"
  | "audio"
  | "video"
  | "code"
  | "other";

/** Mirrors `drift_core::SuggestionView`: the current rule match for a pending file. */
export interface SuggestionView {
  ruleName: string;
  priority: number;
  destinationDir: string;
  /** Destination with the home directory shortened to `~`. */
  destinationDisplay: string;
  /** Final file name at the destination, including any ` (1)` collision suffix. */
  suggestedName: string;
  renamed: boolean;
}

export type DuplicateLocation = "watched" | "filed";

/** Mirrors `drift_core::DuplicateView`: a byte-identical file found via lazy BLAKE3. */
export interface DuplicateView {
  ofName: string;
  ofPath: string;
  /** `watched` for an existing inbox/baseline file, `filed` for a previously filed copy. */
  location: DuplicateLocation;
}

/** Mirrors `drift_core::InboxItem`: a finished file waiting in the inbox. */
export interface InboxItem {
  id: number;
  name: string;
  folderId: number;
  folderName: string;
  path: string;
  kind: FileKind;
  ext: string;
  sizeBytes: number;
  /** When Drift noticed the finished file. */
  detectedAtMs: number;
  /** Last modification time from the filesystem. */
  modifiedAtMs: number;
  /** Current best rule match, or null when no rule applies. */
  suggestion: SuggestionView | null;
  /** Byte-identical file already tracked or filed, found lazily; null while unknown or unique. */
  duplicate: DuplicateView | null;
}

/** Mirrors `drift_core::WatchedFolder`. */
export interface WatchedFolder {
  id: number;
  name: string;
  path: string;
  addedAtMs: number;
  /** True when the folder is no longer reachable on disk. */
  missing: boolean;
}

/** Mirrors `drift_core::FiledFile`: where an approved file went and its undo handle. */
export interface FiledFile {
  operationId: number;
  originalName: string;
  targetName: string;
  destinationDir: string;
  destinationDisplay: string;
  targetPath: string;
  ruleName: string;
}

/** Mirrors `drift_core::TrashedFile`: a file moved to the OS recycle bin. */
export interface TrashedFile {
  operationId: number;
  originalName: string;
}

export type HistoryKind = "move" | "trash";
export type HistoryStatus = "done" | "undone" | "failed" | "pending";

/** Mirrors `drift_core::HistoryEntry`: one journal row in the History view. */
export interface HistoryEntry {
  id: number;
  kind: HistoryKind;
  status: HistoryStatus;
  fileName: string;
  fromPath: string;
  /** Destination file path for moves; null for trashes. */
  toPath: string | null;
  /** Destination with `~` for moves; null for trashes. */
  destinationDisplay: string | null;
  /** Rule that chose the destination; null for manual moves and trashes. */
  ruleName: string | null;
  createdAtMs: number;
  completedAtMs: number | null;
  undoneAtMs: number | null;
  /** True for completed moves and trashes that undo currently supports. */
  canUndo: boolean;
}

/** Mirrors `drift_core::RuleSummary`. */
export interface RuleSummary {
  name: string;
  priority: number;
  description: string;
  destination: string;
  filename: string | null;
}

/** Mirrors `drift_core::RulesState`: active rules plus the last load error, if any. */
export interface RulesState {
  path: string;
  rules: RuleSummary[];
  error: string | null;
}

export const INITIAL_RULES: RulesState = {
  path: "",
  rules: [],
  error: null,
};

export type StatusTone = "idle" | "active" | "paused" | "warn";

export interface StatusPill {
  tone: StatusTone;
  label: string;
  title: string;
}

/** Picks the status pill shown in the palette header. */
export function describeStatus(status: AppStatus, loaded: boolean): StatusPill {
  if (!loaded) {
    return {
      tone: "idle",
      label: "Starting…",
      title: "Waiting for the background service",
    };
  }
  if (status.paused) {
    return {
      tone: "paused",
      label: "Paused",
      title: "New files are not being analyzed. Resume from the tray menu.",
    };
  }
  if (!status.hotkeyRegistered) {
    return {
      tone: "warn",
      label: "No hotkey",
      title:
        status.hotkeyHint ??
        "The global hotkey could not be registered. Open Drift from the tray icon.",
    };
  }
  if (status.watchedFolderCount === 0) {
    return {
      tone: "idle",
      label: "No folders watched",
      title: "Add a folder to start collecting new files.",
    };
  }
  if (status.inboxCount > 0) {
    return {
      tone: "active",
      label: `${status.inboxCount} to review`,
      title: "New files are waiting in your inbox.",
    };
  }
  const folderWord = status.watchedFolderCount === 1 ? "folder" : "folders";
  return {
    tone: "active",
    label: `Watching ${status.watchedFolderCount} ${folderWord}`,
    title: "New files in watched folders appear here.",
  };
}
