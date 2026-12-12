<script lang="ts">
  import * as fmt from "../lib/format";
  import Icon from "./Icon.svelte";
  import type { TorrentPreview } from "../lib/types";

  let {
    open = $bindable(false),
    preview = null,
    loading = false,
    error = null,
    onAdd,
  }: {
    open?: boolean;
    /** File list read from the torrent, or null while it resolves. */
    preview?: TorrentPreview | null;
    loading?: boolean;
    error?: string | null;
    onAdd: (files: number[], name: string) => Promise<string | null>;
  } = $props();

  let skipped = $state<Set<number>>(new Set());
  let busy = $state(false);
  let submitError = $state<string | null>(null);
  let name = $state("");
  let seeded = $state<string | null>(null);

  // Reset the selection whenever a new torrent is shown.
  $effect(() => {
    const key = preview?.name ?? null;
    if (key === seeded) return;
    seeded = key;
    skipped = new Set();
    submitError = null;
    busy = false;
    if (preview) name = preview.name;
  });

  const selected = $derived(
    (preview?.files ?? []).filter((file) => !skipped.has(file.index)),
  );
  const selectedBytes = $derived(
    selected.reduce((sum, file) => sum + file.length, 0),
  );

  function toggle(index: number) {
    const next = new Set(skipped);
    if (next.has(index)) next.delete(index);
    else next.add(index);
    skipped = next;
  }

  function selectAll() {
    skipped = new Set();
  }

  function selectNone() {
    skipped = new Set((preview?.files ?? []).map((file) => file.index));
  }

  function close() {
    open = false;
  }

  async function submit() {
    if (busy || selected.length === 0) return;
    busy = true;
    submitError = null;
    const message = await onAdd(
      selected.map((file) => file.index),
      name,
    );
    busy = false;
    if (message) {
      submitError = message;
      return;
    }
    open = false;
  }
</script>

{#if open}
  <div class="fixed inset-0 z-50 flex items-center justify-center p-4">
    <button
      type="button"
      class="absolute inset-0 cursor-default bg-black/55 backdrop-blur-[2px]"
      aria-label="Close dialog"
      onclick={close}
    ></button>

    <div
      class="animate-rise relative flex max-h-[85vh] w-full max-w-[620px] flex-col rounded-panel border border-white/10 bg-[#1B2027] p-5 shadow-[0_30px_80px_-20px_rgba(0,0,0,0.9)]"
    >
      <div class="mb-4 flex items-center justify-between">
        <div class="flex items-center gap-2">
          <span
            class="flex h-7 w-7 items-center justify-center rounded-control border border-[#22D3EE]/35 bg-[#22D3EE]/10 text-[#4FE3F6]"
          >
            <Icon name="download" size={14} />
          </span>
          <div class="min-w-0">
            <h2 class="truncate text-[14px] font-semibold text-white">
              Files in this torrent
            </h2>
            <p class="font-mono text-[9.5px] text-[#7C8694]">
              Pick what to download. Nothing starts until you press Download.
            </p>
          </div>
        </div>
        <button
          type="button"
          onclick={close}
          class="rounded-chip p-1 text-[#7C8694] hover:bg-white/5 hover:text-white"
          aria-label="Close"
        >
          <Icon name="x" size={14} />
        </button>
      </div>

      {#if loading}
        <div
          class="mb-4 rounded-control border border-white/[0.06] bg-white/[0.02] px-3 py-3 font-mono text-[11px] text-[#AEB7C4]"
        >
          Reading the file list from the network. A magnet link has no file list
          of its own, so this can take a few seconds.
        </div>
      {:else if error}
        <div
          class="mb-4 rounded-control border border-[#EF4444]/30 bg-[#EF4444]/10 px-3 py-2 text-[11px] leading-relaxed text-[#FCA5A5]"
        >
          {error}
        </div>
      {:else if preview}
        <label
          for="tf-torrent-name"
          class="mb-1 block font-mono text-[9.5px] tracking-[0.1em] text-[#7C8694] uppercase"
          >Name</label
        >
        <input
          id="tf-torrent-name"
          bind:value={name}
          type="text"
          class="mb-3 w-full rounded-control border border-white/[0.08] bg-[#14181E] px-3 py-2 font-mono text-[11.5px] text-ink outline-none focus:border-[#22D3EE]/45"
        />

        <div class="mb-2 flex items-center justify-between">
          <span class="font-mono text-[9.5px] tracking-[0.1em] text-[#7C8694] uppercase">
            {preview.files.length} files
          </span>
          <div class="flex items-center gap-2">
            <button
              type="button"
              onclick={selectAll}
              class="rounded-chip border border-white/[0.10] px-2 py-[2px] font-mono text-[9.5px] text-[#AEB7C3] hover:bg-white/5"
            >
              All
            </button>
            <button
              type="button"
              onclick={selectNone}
              class="rounded-chip border border-white/[0.10] px-2 py-[2px] font-mono text-[9.5px] text-[#AEB7C3] hover:bg-white/5"
            >
              None
            </button>
          </div>
        </div>

        <div
          class="mb-3 min-h-0 flex-1 overflow-y-auto rounded-control border border-white/[0.06] bg-[#14181E]"
        >
          {#each preview.files as file (file.index)}
            <label
              class="flex cursor-pointer items-center gap-2 border-b border-white/[0.04] px-3 py-1.5 last:border-b-0 hover:bg-white/[0.03]"
            >
              <input
                type="checkbox"
                checked={!skipped.has(file.index)}
                onchange={() => toggle(file.index)}
                class="h-3.5 w-3.5 accent-[#22D3EE]"
              />
              <span class="min-w-0 flex-1 truncate font-mono text-[11px] text-[#DDE3EA]" title={file.path}>
                {file.path}
              </span>
              <span class="shrink-0 font-mono text-[10px] text-[#7C8694]">
                {fmt.size(file.length, 2)}
              </span>
            </label>
          {/each}
        </div>

        <div
          class="mb-3 flex items-center justify-between rounded-control border border-white/[0.06] bg-white/[0.02] px-3 py-2 font-mono text-[10px] text-[#AEB7C4]"
        >
          <span>{selected.length} of {preview.files.length} selected</span>
          <span>
            {fmt.size(selectedBytes, 2)}
            <span class="text-[#6C7683]">of {fmt.size(preview.total, 2)}</span>
          </span>
        </div>
      {/if}

      {#if submitError}
        <div
          class="mb-3 rounded-control border border-[#EF4444]/30 bg-[#EF4444]/10 px-3 py-2 text-[11px] leading-relaxed text-[#FCA5A5]"
        >
          {submitError}
        </div>
      {/if}

      <div class="flex items-center justify-end gap-2">
        <button
          type="button"
          onclick={close}
          class="rounded-control px-3 py-1.5 text-[12px] text-[#9AA3AF] hover:bg-white/5 hover:text-white"
        >
          Cancel
        </button>
        <button
          type="button"
          onclick={submit}
          class="flex items-center gap-1.5 rounded-control border border-[#22D3EE]/45 bg-[#22D3EE]/15 px-3 py-1.5 text-[12px] font-medium text-[#7DEBF9] transition-colors hover:bg-[#22D3EE]/25 disabled:opacity-40"
          disabled={loading || !!error || busy || selected.length === 0}
        >
          <Icon name="download" size={13} />
          {busy ? "Starting…" : `Download ${selected.length || ""} files`}
        </button>
      </div>
    </div>
  </div>
{/if}
