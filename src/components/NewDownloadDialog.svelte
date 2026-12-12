<script lang="ts">
  import Icon from "./Icon.svelte";
  import type { PendingCapture } from "../lib/types";

  let {
    open = $bindable(false),
    onAdd,
    onDiscard,
    capture = null,
    folder = "",
  }: {
    open?: boolean;
    onAdd: (url: string, filename: string, quality: string) => Promise<string | null>;
    onDiscard?: (id: string) => void;
    /** Set when the extension sent this link and nothing starts without a click. */
    capture?: PendingCapture | null;
    /** Folder the file will be saved in. */
    folder?: string;
  } = $props();

  let url = $state("");
  let filename = $state("");
  let quality = $state("best");
  let error = $state<string | null>(null);
  let busy = $state(false);

  // Seed the fields once per capture so the user sees the name the browser
  // proposed and can change it before the transfer starts.
  let seeded = $state<string | null>(null);
  $effect(() => {
    const id = capture?.id ?? null;
    if (id === seeded) return;
    seeded = id;
    if (capture) {
      url = capture.url;
      filename = capture.filename;
      quality = capture.quality ?? "best";
      error = null;
    }
  });

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!url.trim() || busy) return;
    busy = true;
    error = null;
    const message = await onAdd(url, filename, quality);
    busy = false;
    if (message) {
      error = message;
      return;
    }
    if (!capture) {
      url = "";
      filename = "";
    }
    open = false;
  }

  function close() {
    if (capture && onDiscard) onDiscard(capture.id);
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

    <form
      onsubmit={submit}
      class="animate-rise relative w-full max-w-[520px] rounded-panel border border-white/10 bg-[#1B2027] p-5 shadow-[0_30px_80px_-20px_rgba(0,0,0,0.9)]"
    >
      <div class="mb-4 flex items-center justify-between">
        <div class="flex items-center gap-2">
          <span
            class="flex h-7 w-7 items-center justify-center rounded-control border border-[#22D3EE]/35 bg-[#22D3EE]/10 text-[#4FE3F6]"
          >
            <Icon name={capture ? "download" : "plus"} size={14} />
          </span>
          <div>
            <h2 class="text-[14px] font-semibold text-white">
              {capture ? "Download from browser" : "New Download"}
            </h2>
            {#if capture}
              <p class="font-mono text-[9.5px] text-[#7C8694]">
                Sent by the extension. Nothing starts until you press Download.
              </p>
            {/if}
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

      <label
        for="tf-url"
        class="mb-1 block font-mono text-[9.5px] tracking-[0.1em] text-[#7C8694] uppercase"
        >URL</label
      >
      <input
        id="tf-url"
        bind:value={url}
        type="text"
        required
        placeholder="https://… or magnet:?xt=urn:btih:…"
        class="mb-3 w-full rounded-control border border-white/[0.08] bg-[#14181E] px-3 py-2 font-mono text-[11.5px] text-ink outline-none placeholder:text-[#545D69] focus:border-[#22D3EE]/45"
      />

      <div class="mb-3 grid grid-cols-[1fr_150px] gap-3">
        <div>
          <label
            for="tf-filename"
            class="mb-1 block font-mono text-[9.5px] tracking-[0.1em] text-[#7C8694] uppercase"
            >File name</label
          >
          <input
            id="tf-filename"
            bind:value={filename}
            type="text"
            placeholder="Detected from URL"
            class="w-full rounded-control border border-white/[0.08] bg-[#14181E] px-3 py-2 font-mono text-[11.5px] text-ink outline-none placeholder:text-[#545D69] focus:border-[#22D3EE]/45"
          />
        </div>
        <div>
          <label
            for="tf-quality"
            class="mb-1 block font-mono text-[9.5px] tracking-[0.1em] text-[#7C8694] uppercase"
            >Quality</label
          >
          <select
            id="tf-quality"
            bind:value={quality}
            class="w-full rounded-control border border-white/[0.08] bg-[#14181E] px-2 py-2 font-mono text-[11.5px] text-ink outline-none focus:border-[#22D3EE]/45"
          >
            <option value="best">Best</option>
            <option value="1080">1080p</option>
            <option value="720">720p</option>
            <option value="480">480p</option>
            <option value="360">360p</option>
            <option value="audio">Audio only</option>
          </select>
        </div>
      </div>

      <div class="mb-4 flex items-start gap-2 rounded-control border border-white/[0.06] bg-white/[0.02] px-3 py-2">
        <span class="font-mono text-[9.5px] tracking-[0.1em] text-[#7C8694] uppercase">Save to</span>
        <span class="min-w-0 flex-1 truncate font-mono text-[10px] text-[#AEB7C4]" title={folder}>
          {folder || "~/Downloads/Turbofetch"}
        </span>
      </div>

      {#if error}
        <div
          class="mb-4 rounded-control border border-[#EF4444]/30 bg-[#EF4444]/10 px-3 py-2 text-[11px] leading-relaxed text-[#FCA5A5]"
        >
          {error}
        </div>
      {:else}
        <div class="mb-4 rounded-control border border-white/[0.06] bg-white/[0.02] px-3 py-2">
          <p class="font-mono text-[9.5px] leading-relaxed text-[#7C8694]">
            Quality applies to video pages and HLS streams. Direct files keep their own format.
            A magnet link or a .torrent link opens the file picker first.
          </p>
        </div>
      {/if}

      <div class="flex items-center justify-end gap-2">
        <button
          type="button"
          onclick={close}
          class="rounded-control px-3 py-1.5 text-[12px] text-[#9AA3AF] hover:bg-white/5 hover:text-white"
        >
          {capture ? "Discard" : "Cancel"}
        </button>
        <button
          type="submit"
          class="flex items-center gap-1.5 rounded-control border border-[#22D3EE]/45 bg-[#22D3EE]/15 px-3 py-1.5 text-[12px] font-medium text-[#7DEBF9] transition-colors hover:bg-[#22D3EE]/25 disabled:opacity-40"
          disabled={!url.trim() || busy}
        >
          <Icon name="download" size={13} /> {busy ? "Starting…" : "Download"}
        </button>
      </div>
    </form>
  </div>
{/if}
