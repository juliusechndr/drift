<script lang="ts">
  import type { FileKind } from "./types";

  let { kind }: { kind: FileKind } = $props();
</script>

<svg viewBox="0 0 24 24" aria-hidden="true">
  {#if kind === "image"}
    <rect x="3" y="4" width="18" height="16" rx="3" />
    <circle cx="8.3" cy="9.3" r="1.5" />
    <path d="m4 17 4.6-4.4a1.5 1.5 0 0 1 2.1 0L15 16.6" />
  {:else if kind === "document"}
    <path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z" />
    <path d="M14 3v5h5" />
    <path d="M9 13h6" />
    <path d="M9 17h4" />
  {:else if kind === "archive"}
    <path d="M12 3 4 7v10l8 4 8-4V7z" />
    <path d="m4 7 8 4 8-4" />
    <path d="M12 11v10" />
  {:else if kind === "installer"}
    <path d="M12 3v10" />
    <path d="m8 9 4 4 4-4" />
    <path d="M4 15v3a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-3" />
  {:else if kind === "audio"}
    <path d="M9 18V5l12-2v13" />
    <circle cx="6" cy="18" r="3" />
    <circle cx="18" cy="16" r="3" />
  {:else if kind === "video"}
    <rect x="3" y="5" width="18" height="14" rx="3" />
    <path d="M10 9.5v5l4.5-2.5z" />
  {:else if kind === "code"}
    <path d="m8 7-5 5 5 5" />
    <path d="m16 7 5 5-5 5" />
    <path d="m13.5 5-3 14" />
  {:else}
    <path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z" />
    <path d="M14 3v5h5" />
  {/if}
</svg>
