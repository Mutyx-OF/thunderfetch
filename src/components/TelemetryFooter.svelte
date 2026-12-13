<script lang="ts">
  import * as fmt from "../lib/format";
  import type { TelemetryFrame } from "../lib/types";
  import Sparkline from "./Sparkline.svelte";
  import Icon from "./Icon.svelte";

  let { telemetry, history }: { telemetry: TelemetryFrame; history: number[] } = $props();

  const GB = 1024 ** 3;
  const MB = 1024 ** 2;
  const peak = $derived(Math.max(...history, 1));
  const gbpsValue = $derived(fmt.gbps(telemetry.totalSpeed));
</script>

<footer class="shrink-0 border-t border-white/[0.06] bg-surface/80 px-4 pt-2.5 pb-2">
  <div class="grid grid-cols-[minmax(0,1fr)_minmax(0,1.12fr)] gap-6">
    <!-- Aggregate throughput -->
    <div class="min-w-0">
      <p class="font-mono text-[9.5px] tracking-[0.1em] text-faint uppercase">Total Speed:</p>
      <div class="mt-0.5 flex flex-wrap items-baseline gap-x-2">
        <span class="font-mono text-[24px] leading-none font-bold tracking-[-0.03em] text-white tnum">
          {fmt.aggregate(telemetry.totalSpeed).replace(/\s\(.+\)$/, "")}
        </span>
        <span class="font-mono text-[11px] text-faint">({gbpsValue} Gbps)</span>
      </div>
      <p class="mt-1.5 flex items-center gap-1.5 font-mono text-[10.5px] text-muted">
        <Icon name="bolt" size={11} class="text-accent" />
        {telemetry.connectionsPerFile} Concurrent Connections per File
      </p>
    </div>

    <!-- Bandwidth sparkline -->
    <div class="min-w-0">
      <div class="mb-[5px] flex items-baseline justify-between gap-3">
        <span class="truncate font-mono text-[9.5px] text-faint">
          Bandwidth Throttle: <span class="text-ink-soft">{telemetry.throttle}</span>
        </span>
        <span class="truncate font-mono text-[9.5px] text-faint">
          Engine Status: <span class="text-accent">{telemetry.engineStatus}</span>
        </span>
      </div>
      <div class="flex items-stretch gap-2">
        <div
          class="flex shrink-0 flex-col justify-between py-[1px] text-right font-mono text-[9px] text-faint"
        >
          <span>{(peak / GB).toFixed(1)} GB/s</span>
          <span>{(peak / 2 / GB).toFixed(1)} GB/s</span>
          <span>0 B/s</span>
        </div>
        <div class="min-w-0 flex-1">
          <Sparkline {history} height={62} />
        </div>
      </div>
    </div>
  </div>

  <div class="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1 border-t border-white/[0.04] pt-1.5">
    <span class="font-mono text-[10px] text-faint">
      Disk Write: <span class="text-ink-soft">{(telemetry.diskWrite / GB).toFixed(2)} GB/s</span>
    </span>
    <span class="font-mono text-[10px] text-faint">
      Allocated RAM: <span class="text-ink-soft">{(telemetry.ramBytes / MB).toFixed(0)} MB</span>
    </span>
    <span class="font-mono text-[10px] text-faint">
      CPU: <span class="text-ink-soft">{telemetry.cpuPercent.toFixed(1)}%</span>
    </span>
    <span class="ml-auto font-mono text-[9px] tracking-[0.12em] text-faint uppercase">
      Work-stealing • Zero-copy I/O
    </span>
  </div>
</footer>
