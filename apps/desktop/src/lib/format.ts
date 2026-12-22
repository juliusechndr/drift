import type { FileKind, HistoryEntry, InboxItem } from "./types";

export const KIND_LABELS: Record<FileKind, string> = {
  image: "Image",
  document: "Document",
  archive: "Archive",
  installer: "Installer",
  audio: "Audio",
  video: "Video",
  code: "Code",
  other: "File",
};

/** Compact binary size: `350 B`, `1.5 KB`, `12.4 MB`, `128 MB`. */
export function formatBytes(bytes: number): string {
  if (!Number.isFinite(bytes) || bytes < 0) return "—";
  if (bytes < 1024) return `${Math.round(bytes)} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024;
    unit += 1;
  }
  const text = value >= 100 ? `${Math.round(value)}` : value.toFixed(1).replace(/\.0$/, "");
  return `${text} ${units[unit]}`;
}

/** Friendly age such as `just now`, `4 min ago`, `2 hrs ago`, or a short date after a week. */
export function formatRelativeTime(timestampMs: number, nowMs: number): string {
  const seconds = Math.max(0, Math.floor((nowMs - timestampMs) / 1000));
  if (seconds < 45) return "just now";
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return `${Math.max(1, minutes)} min ago`;
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return `${hours} hr${hours === 1 ? "" : "s"} ago`;
  const days = Math.floor(hours / 24);
  if (days < 7) return `${days} day${days === 1 ? "" : "s"} ago`;
  return new Date(timestampMs).toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

/** What precedes size and age in a file row: `PDF`, or the kind label when there is no extension. */
export function fileCaption(item: Pick<InboxItem, "ext" | "kind">): string {
  return item.ext ? item.ext.toUpperCase() : KIND_LABELS[item.kind];
}

/** One-line description of a history row, in the past tense for finished work. */
export function historyAction(entry: HistoryEntry): string {
  if (entry.kind === "trash") {
    switch (entry.status) {
      case "done":
        return "Moved to the Trash";
      case "undone":
        return "Restored from the Trash";
      case "failed":
        return "Could not be moved to the Trash";
      default:
        return "Moving to the Trash…";
    }
  }
  switch (entry.status) {
    case "done":
      return entry.destinationDisplay ? `Filed to ${entry.destinationDisplay}` : "Filed";
    case "undone":
      return "Restored to its folder";
    case "failed":
      return "Could not be filed";
    default:
      return "Filing…";
  }
}
