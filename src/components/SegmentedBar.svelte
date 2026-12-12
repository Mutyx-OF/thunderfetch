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
    <div class="relative h-full flex-1 overflow-hidden rounded-[2px] bg-[#2C333E]">
      {#if pct > 0}
        <div
          class="absolute inset-y-0 left-0 rounded-[2px]"
          style={`width:${pct}%;background:${
            complete || segment.stolen
              ? "linear-gradient(90deg,#22D3EE,#10B981)"
              : "linear-gradient(90deg,#0E7C8C,#22D3EE)"
          };box-shadow:0 0 ${
            pct < 100 ? "10px rgba(34,211,238,.85)" : "7px rgba(16,185,129,.55)"
          }`}
        ></div>
      {/if}
    </div>
  {/each}
</div>
