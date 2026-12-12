<script lang="ts">
  import * as fmt from "../lib/format";
  import type { Download } from "../lib/types";
  import Icon from "./Icon.svelte";
  import SegmentedBar from "./SegmentedBar.svelte";

  let {
    download,
    highlight = false,
    onToggle,
    onRemove,
  }: {
    download: Download;
    highlight?: boolean;
    onToggle: (id: string) => void;
    onRemove: (id: string) => void;
  } = $props();

  const ratio = $derived(fmt.percent(download.downloaded, download.total));
  const active = $derived(download.status === "downloading");
  const fileIcon = $derived(
    download.category === "video"
      ? "video"
      : download.category === "iso"
        ? "iso"
        : download.category === "archive"
          ? "archive"
          : download.category === "software"
            ? "software"
            : "file",
  );
  const workers = $derived(
    download.segments.filter((s) => s.written < s.end - s.start).length,
  );
</script>

<article
  class="group relative overflow-hidden rounded-card border bg-card px-3 py-2.5 transition-colors duration-200 {highlight
    ? 'border-[#22D3EE]/45 shadow-[0_0_40px_-18px_rgba(34,211,238,0.55)]'
    : 'border-[#2B323D]'}"
>
  {#if highlight}
    <div
      class="pointer-events-none absolute inset-0 bg-[radial-gradient(120%_140%_at_0%_0%,rgba(34,211,238,0.10),transparent_58%)]"
    ></div>
  {/if}

  <div class="relative flex items-start gap-3">
    <div
      class="mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-control border border-white/[0.07] bg-[#2A303B] text-[#C4CCD6]"
    >
      <Icon name={fileIcon} size={18} />
    </div>

    <div class="min-w-0 flex-1">
      <div class="flex items-start gap-3">
        <div class="min-w-0 flex-1">
          <h3 class="truncate font-mono text-[13px] font-semibold tracking-[-0.01em] text-ink">
            {download.filename}
          </h3>
          <p class="mt-0.5 truncate font-mono text-[11px] text-muted">
            {fmt.size(download.total, download.total >= 1024 ** 3 ? 1 : 2)}
            <span class="text-faint">•</span>
            {ratio.toFixed(0)}% downloaded
            <span class="text-faint">•</span>
            {fmt.size(download.downloaded)} / {fmt.size(download.total)}
            {#if download.status === "paused"}<span class="text-amber-300/90"> • paused</span>{/if}
          </p>
        </div>

        <div class="flex shrink-0 items-center gap-2">
          {#if active}
            <span
              class="rounded-control border border-[#22D3EE]/40 bg-[#22D3EE]/[0.08] px-2 py-[3px] font-mono text-[12px] font-medium text-[#4FE3F6] shadow-[0_0_18px_-6px_rgba(34,211,238,0.8)]"
            >
              {fmt.speed(download.speed)}
            </span>
          {:else if download.status === "paused"}
            <button
              type="button"
              onclick={() => onToggle(download.id)}
              class="flex items-center gap-1.5 rounded-control border border-white/10 bg-white/[0.04] px-2 py-[3px] font-mono text-[11px] text-muted hover:text-ink"
            >
              <Icon name="play" size={11} /> resume
            </button>
          {:else}
            <span class="font-mono text-[11px] text-faint">queued</span>
          {/if}

          <div class="w-[86px] text-right">
            <span
              class="inline-block rounded-chip border border-white/[0.10] px-1.5 py-[1px] font-mono text-[8.5px] font-medium tracking-[0.06em] text-[#AEB7C3] uppercase"
            >
              {download.protocol}
            </span>
            <p class="mt-1 font-mono text-[10.5px] text-faint">
              ETA: <span class="text-[#C6CDD7]">{fmt.eta(download.eta)}</span>
            </p>
          </div>
        </div>
      </div>

      <div class="mt-2.5">
        <SegmentedBar segments={download.segments} />
      </div>

      <div class="mt-2 flex items-center justify-between gap-3">
        <p class="truncate font-mono text-[9.5px] text-[#6C7683]">
          {#if download.protocol === "BitTorrent"}
            Swarm:
            <span class="text-[#8E99A7]">▸</span>
            {download.peers ?? 0} peers
            <span class="text-[#6C7683]">→</span>
            {download.seeders ?? 0} seeders
          {:else}
            Progress micro-metrics:
            <span class="text-[#8E99A7]">▸</span>
            {download.connections} parallel work-stealing segments active
            <span class="text-[#6C7683]">→</span>
            dynamic worker chunks
          {/if}
        </p>
        <div class="flex shrink-0 items-center gap-2">
          {#if active}
            <span class="font-mono text-[9.5px] text-[#6C7683]">{workers} in flight</span>
          {/if}
          <button
            type="button"
            onclick={() => onToggle(download.id)}
            class="opacity-0 transition-opacity group-hover:opacity-100"
            aria-label="Pause or resume download"
            title={active ? "Pause" : "Resume"}
          >
            <Icon name={active ? "pause" : "play"} size={12} class="text-faint hover:text-ink" />
          </button>
          <button
            type="button"
            onclick={() => onRemove(download.id)}
            class="opacity-0 transition-opacity group-hover:opacity-100"
            aria-label="Remove download"
          >
            <Icon name="x" size={12} class="text-faint hover:text-rose-300" />
          </button>
        </div>
      </div>
    </div>
  </div>
</article>
