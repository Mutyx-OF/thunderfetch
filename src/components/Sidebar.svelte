<script lang="ts">
  import type { SidebarCounts, TelemetryFrame } from "../lib/types";
  import Icon from "./Icon.svelte";
  import type { CategoryFilter, StatusFilter } from "../lib/store.svelte";

  let {
    counts,
    telemetry,
    engineOnline,
    status,
    category,
    onStatus,
    onCategory,
  }: {
    counts: SidebarCounts;
    telemetry: TelemetryFrame;
    engineOnline: boolean;
    status: StatusFilter;
    category: CategoryFilter;
    onStatus: (status: StatusFilter) => void;
    onCategory: (category: CategoryFilter) => void;
  } = $props();

  const nav: { key: StatusFilter; label: string; icon: string; count: keyof SidebarCounts }[] = [
    { key: "all", label: "All Downloads", icon: "download", count: "all" },
    { key: "downloading", label: "Downloading", icon: "downloading", count: "downloading" },
    { key: "completed", label: "Completed", icon: "completed", count: "completed" },
    { key: "paused", label: "Paused", icon: "paused", count: "paused" },
    { key: "queued", label: "Queued", icon: "queued", count: "queued" },
  ];

  const types: { key: CategoryFilter; label: string; icon: string }[] = [
    { key: "video", label: "Video", icon: "video" },
    { key: "iso", label: "ISOs", icon: "iso" },
    { key: "archive", label: "Archives", icon: "archive" },
    { key: "software", label: "Software", icon: "software" },
  ];

  const GB = 1024 ** 3;
  const MB = 1024 ** 2;
</script>

<!-- The sidebar background also drags the window; the buttons do not, because
     Tauri only checks the clicked element itself. -->
<aside
  data-tauri-drag-region
  class="flex w-[216px] shrink-0 flex-col border-r border-hairline/60 bg-surface"
>
  <div data-tauri-drag-region class="flex-1 overflow-y-auto px-2.5 pt-3.5">
    <p class="px-2 pb-1.5 font-mono text-[9.5px] tracking-[0.14em] text-faint uppercase">
      Library
    </p>
    <nav class="flex flex-col gap-[1px]">
      {#each nav as item (item.key)}
        {@const selected = status === item.key}
        <button
          type="button"
          onclick={() => onStatus(item.key)}
          aria-current={selected ? "page" : undefined}
          class="relative flex items-center gap-2.5 rounded-control px-2 py-[6px] text-left text-[12px] transition-colors {selected
            ? 'bg-white/[0.06] text-ink'
            : 'text-muted hover:bg-white/[0.03]'}"
        >
          {#if selected}
            <span
              class="absolute top-1/2 left-0 h-3.5 w-[2px] -translate-y-1/2 rounded-full bg-accent"
            ></span>
          {/if}
          <Icon
            name={item.icon}
            size={14}
            class={selected ? "text-accent" : "text-faint"}
          />
          <span class="flex-1">{item.label}</span>
          <span class="font-mono text-[10.5px] text-faint">{counts[item.count]}</span>
        </button>
      {/each}
    </nav>

    <p class="mt-4 px-2 pb-1.5 font-mono text-[9.5px] tracking-[0.14em] text-faint uppercase">
      File Types
    </p>
    <nav class="flex flex-col gap-[1px]">
      {#each types as item (item.key)}
        {@const selected = category === item.key}
        <button
          type="button"
          onclick={() => onCategory(selected ? "all" : item.key)}
          class="relative flex items-center gap-2.5 rounded-control px-2 py-[6px] text-left text-[12px] transition-colors {selected
            ? 'bg-white/[0.06] text-ink'
            : 'text-muted hover:bg-white/[0.03]'}"
        >
          {#if selected}
            <span
              class="absolute top-1/2 left-0 h-3.5 w-[2px] -translate-y-1/2 rounded-full bg-accent"
            ></span>
          {/if}
          <Icon name={item.icon} size={14} class={selected ? "text-accent" : "text-faint"} />
          <span>{item.label}</span>
        </button>
      {/each}
    </nav>
  </div>

  <div class="p-2.5">
    <div class="sheen rounded-control border border-hairline bg-elevated px-2.5 py-2.5">
      <p class="mb-2 flex items-center gap-1.5 font-mono text-[9.5px] tracking-[0.1em] text-faint">
        <span
          class="h-1.5 w-1.5 rounded-full {engineOnline ? 'bg-mint' : 'bg-faint'}"
          aria-hidden="true"
        ></span>
        System Status
      </p>
      <dl class="flex flex-col gap-[5px] text-[10.5px]">
        <div class="flex items-center justify-between gap-2">
          <dt class="flex items-center gap-1.5 text-faint">
            <Icon name="bolt" size={11} /> Engine
          </dt>
          <dd class="font-mono {engineOnline ? 'text-mint-soft' : 'text-muted'}">
            {engineOnline ? "Connected" : "Offline"}
          </dd>
        </div>
        <div class="flex items-center justify-between gap-2">
          <dt class="flex items-center gap-1.5 text-faint">
            <Icon name="workers" size={11} /> Workers
          </dt>
          <dd class="font-mono text-ink-soft">
            {telemetry.activeWorkers}/{telemetry.maxWorkers}
          </dd>
        </div>
        <div class="flex items-center justify-between gap-2">
          <dt class="flex items-center gap-1.5 text-faint">
            <Icon name="disk" size={11} /> Disk I/O
          </dt>
          <dd class="font-mono text-ink-soft">{(telemetry.diskWrite / GB).toFixed(2)} GB/s</dd>
        </div>
        <div class="flex items-center justify-between gap-2">
          <dt class="flex items-center gap-1.5 text-faint">
            <Icon name="memory" size={11} /> Memory
          </dt>
          <dd class="font-mono text-ink-soft">
            {(telemetry.ramBytes / MB).toFixed(0)} MB
          </dd>
        </div>
      </dl>
    </div>
  </div>
</aside>
