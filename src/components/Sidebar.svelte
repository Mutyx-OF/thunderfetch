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

<aside class="flex w-[216px] shrink-0 flex-col border-r border-white/[0.055] bg-[#1A1E25]">
  <div class="flex-1 overflow-y-auto px-2.5 pt-3">
    <p class="px-2 pb-1.5 font-mono text-[9.5px] tracking-[0.14em] text-[#626B78] uppercase">
      Categories
    </p>
    <nav class="flex flex-col gap-[1px]">
      {#each nav as item (item.key)}
        {@const selected = status === item.key}
        <button
          type="button"
          onclick={() => onStatus(item.key)}
          class="flex items-center gap-2.5 rounded-control px-2 py-[6px] text-left text-[12px] transition-colors {selected
            ? 'bg-white/[0.06] text-ink'
            : 'text-[#9AA3AF] hover:bg-white/[0.03]'}"
        >
          <Icon
            name={item.icon}
            size={14}
            class={selected ? "text-[#22D3EE]" : "text-[#7C8694]"}
          />
          <span class="flex-1">{item.label}</span>
          <span class="font-mono text-[10.5px] text-[#6C7683]">{counts[item.count]}</span>
        </button>
      {/each}
    </nav>

    <p class="mt-4 px-2 pb-1.5 font-mono text-[9.5px] tracking-[0.14em] text-[#626B78] uppercase">
      File Types
    </p>
    <nav class="flex flex-col gap-[1px]">
      {#each types as item (item.key)}
        {@const selected = category === item.key}
        <button
          type="button"
          onclick={() => onCategory(selected ? "all" : item.key)}
          class="flex items-center gap-2.5 rounded-control px-2 py-[6px] text-left text-[12px] transition-colors {selected
            ? 'bg-white/[0.06] text-ink'
            : 'text-[#9AA3AF] hover:bg-white/[0.03]'}"
        >
          <Icon name={item.icon} size={14} class={selected ? "text-[#22D3EE]" : "text-[#7C8694]"} />
          <span>{item.label}</span>
        </button>
      {/each}
    </nav>
  </div>

  <div class="p-2.5">
    <div class="rounded-control border border-white/[0.06] bg-[#1E232B] px-2.5 py-2.5">
      <p class="mb-2 font-mono text-[9.5px] tracking-[0.1em] text-[#7C8694]">System Status</p>
      <dl class="flex flex-col gap-[5px] text-[10.5px]">
        <div class="flex items-center justify-between gap-2">
          <dt class="flex items-center gap-1.5 text-[#7C8694]">
            <Icon name="bolt" size={11} /> Engine:
          </dt>
          <dd class="font-mono text-[#34D8A4]">{engineOnline ? "Connected" : "Offline"}</dd>
        </div>
        <div class="flex items-center justify-between gap-2">
          <dt class="flex items-center gap-1.5 text-[#7C8694]">
            <Icon name="workers" size={11} /> Active Workers:
          </dt>
          <dd class="font-mono text-[#C6CDD7]">
            {telemetry.activeWorkers}/{telemetry.maxWorkers}
          </dd>
        </div>
        <div class="flex items-center justify-between gap-2">
          <dt class="flex items-center gap-1.5 text-[#7C8694]">
            <Icon name="disk" size={11} /> Disk I/O:
          </dt>
          <dd class="font-mono text-[#C6CDD7]">{(telemetry.diskWrite / GB).toFixed(2)} GB/s</dd>
        </div>
        <div class="flex items-center justify-between gap-2">
          <dt class="flex items-center gap-1.5 text-[#7C8694]">
            <Icon name="memory" size={11} /> Memory:
          </dt>
          <dd class="font-mono text-[#C6CDD7]">
            {(telemetry.ramBytes / MB).toFixed(0)} MB
          </dd>
        </div>
      </dl>
    </div>
  </div>
</aside>
