<script lang="ts">
  import type { Segment } from "../lib/types";

  /**
   * Multi-segment worker bar: one block per live range, each block filled to
   * that worker's committed bytes. Stolen ranges glow emerald, the frontier
   * range pulses cyan, untouched ranges stay slate.
   */
  let {
    segments,
    height = 8,
    complete = false,
  }: { segments: Segment[]; height?: number; complete?: boolean } = $props();

  const blocks = $derived(
    complete
      ? Array.from({ length: 16 }, (_, i) => ({
          written: 1,
          stolen: i % 5 === 4,
          worker: i + 1,
        }))
      : segments,
  );
</script>

<div
  class="flex w-full items-stretch gap-[3px]"
  style={`height:${height}px`}
  role="progressbar"
  aria-valuemin={0}
  aria-valuemax={100}
  aria-valuenow={Math.round(
    (blocks.reduce((sum, s) => sum + Math.min(1, s.written), 0) / Math.max(1, blocks.length)) *
      100,
  )}
>
  {#each blocks as segment, i (i)}
    {@const pct = Math.max(0, Math.min(1, segment.written)) * 100}
    <div class="relative h-full flex-1 overflow-hidden rounded-[2px] bg-hairline">
      {#if pct > 0}
        <div
          class="absolute inset-y-0 left-0 rounded-[2px]"
          style={`width:${pct}%;background:${
            complete || segment.stolen
              ? "linear-gradient(90deg,var(--tf-accent),var(--tf-mint))"
              : "linear-gradient(90deg,var(--tf-accent-deep),var(--tf-accent))"
          };box-shadow:0 0 ${
            pct < 100 ? "10px var(--tf-accent-glow)" : "7px color-mix(in srgb, var(--tf-mint) 55%, transparent)"
          }`}
        ></div>
      {/if}
    </div>
  {/each}
</div>
