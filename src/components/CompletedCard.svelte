<script lang="ts">
  import * as fmt from "../lib/format";
  import type { Download } from "../lib/types";
  import Icon from "./Icon.svelte";

  let {
    download,
    onRemove,
  }: { download: Download; onRemove?: (id: string) => void } = $props();

  const finished = $derived(
    download.finishedInSeconds ? `Finished in ${Math.round(download.finishedInSeconds)}s` : "Verified",
  );
  // A finished torrent keeps serving the swarm until you remove it.
  const seeding = $derived(download.seeding === true);
  const ratio = $derived((download.ratio ?? 0).toFixed(2));
  const average = $derived(
    download.finishedInSeconds && download.total > 0
      ? download.total / download.finishedInSeconds
      : 0,
  );
</script>

<article
  class="relative overflow-hidden rounded-card border border-[#10B981]/25 bg-card/90 px-3 py-2.5"
>
  <div class="pointer-events-none absolute inset-0 bg-[#10B981]/[0.045]"></div>
  <div class="relative flex items-center gap-3">
    <div
      class="flex h-9 w-9 shrink-0 items-center justify-center rounded-control border border-[#10B981]/30 bg-[#10B981]/10 text-[#34D8A4]"
    >
      <Icon name="check" size={17} />
    </div>

    <div class="min-w-0 flex-1">
      <h3 class="truncate font-mono text-[13px] font-semibold tracking-[-0.01em] text-ink">
        {download.filename}
      </h3>
      <p class="mt-0.5 truncate font-mono text-[11px] text-muted">
        {fmt.size(download.total, 1)} <span class="text-faint">•</span> 100%
        {#if seeding}
          <span class="text-faint">•</span>
          <span class="text-[#4FE3F6]">seeding</span>
          <span class="text-faint">•</span>
          <span class="text-[#8E99A7]">↑ {fmt.size(download.uploaded ?? 0, 1)}</span>
          <span class="text-faint">•</span>
          ratio {ratio}
        {/if}
      </p>
    </div>

    <div class="shrink-0 text-right">
      <span
        class="inline-flex items-center gap-1.5 rounded-control border border-[#10B981]/40 bg-[#10B981]/10 px-2 py-[3px] font-mono text-[11px] font-medium text-[#34D8A4]"
      >
        <Icon name="check" size={11} /> {seeding ? "Seeding" : "Completed"}
      </span>
      {#if seeding && onRemove}
        <button
          type="button"
          onclick={() => onRemove(download.id)}
          class="mt-1 rounded-chip border border-white/[0.10] px-1.5 py-[1px] font-mono text-[9px] text-[#AEB7C3] hover:border-rose-400/40 hover:text-rose-200"
          title="Stop serving this torrent. The files stay on disk."
        >
          Stop seeding
        </button>
      {/if}
      <p class="mt-1 font-mono text-[10.5px] text-faint">
        {#if seeding}
          ↑ {fmt.speed(download.uploadSpeed ?? 0)}
          <span class="text-faint">•</span>
          {download.peers ?? 0} peers
        {:else}
          {finished}
          {#if average > 0}
            <span class="text-faint">•</span>
            Avg {fmt.speed(average, 0)}
          {/if}
        {/if}
      </p>
    </div>
  </div>
</article>
