<script lang="ts">
  import Icon from "./Icon.svelte";
  import { isTauri } from "../lib/bridge";

  let {
    query = $bindable(""),
    onNew,
    onPauseAll,
    onResumeAll,
    onSettings,
  }: {
    query?: string;
    onNew: () => void;
    onPauseAll: () => void;
    onResumeAll: () => void;
    onSettings: () => void;
  } = $props();

  async function windowAction(action: "close" | "minimize" | "maximize") {
    if (!isTauri()) return;
    const { getCurrentWindow } = await import("@tauri-apps/api/window");
    const window = getCurrentWindow();
    if (action === "close") await window.close();
    else if (action === "minimize") await window.minimize();
    else await window.toggleMaximize();
  }
</script>

<header
  data-tauri-drag-region
  class="flex h-[58px] shrink-0 items-center gap-4 border-b border-white/[0.045] px-4"
>
  <div class="flex w-[92px] shrink-0 items-center gap-2 no-drag">
    <button
      type="button"
      aria-label="Close window"
      onclick={() => windowAction("close")}
      class="h-[11px] w-[11px] rounded-full bg-[#FF5F57] shadow-[inset_0_0_0_0.5px_rgba(0,0,0,0.25)]"
    ></button>
    <button
      type="button"
      aria-label="Minimize window"
      onclick={() => windowAction("minimize")}
      class="h-[11px] w-[11px] rounded-full bg-[#FEBC2E] shadow-[inset_0_0_0_0.5px_rgba(0,0,0,0.25)]"
    ></button>
    <button
      type="button"
      aria-label="Maximize window"
      onclick={() => windowAction("maximize")}
      class="h-[11px] w-[11px] rounded-full bg-[#28C840] shadow-[inset_0_0_0_0.5px_rgba(0,0,0,0.25)]"
    ></button>
  </div>

  <div class="shrink-0">
    <div class="flex items-baseline gap-1.5">
      <h1 class="text-[14.5px] font-semibold tracking-[-0.015em] text-white">Turbofetch</h1>
      <span class="text-[13px]">⚡</span>
    </div>
    <span
      class="mt-[2px] inline-block font-mono text-[8.5px] tracking-[0.16em] text-[#6C7683] uppercase"
    >
      Rust • Tauri v2 • HTTP/3
    </span>
  </div>

  <div class="flex flex-1 items-center justify-end gap-1 no-drag">
    <button
      type="button"
      onclick={onNew}
      class="flex items-center gap-1.5 rounded-control px-2.5 py-1.5 text-[12px] font-medium text-[#C3CBD6] transition-colors hover:bg-white/[0.06] hover:text-white"
    >
      <Icon name="plus" size={14} /> New Download
    </button>
    <button
      type="button"
      onclick={onPauseAll}
      class="flex items-center gap-1.5 rounded-control px-2.5 py-1.5 text-[12px] text-[#9AA3AF] transition-colors hover:bg-white/[0.06] hover:text-white"
    >
      <Icon name="pause" size={13} /> Pause All
    </button>
    <button
      type="button"
      onclick={onResumeAll}
      class="flex items-center gap-1.5 rounded-control px-2.5 py-1.5 text-[12px] text-[#9AA3AF] transition-colors hover:bg-white/[0.06] hover:text-white"
    >
      <Icon name="play" size={13} /> Resume All
    </button>
    <button
      type="button"
      onclick={onSettings}
      class="flex items-center gap-1.5 rounded-control px-2.5 py-1.5 text-[12px] text-[#9AA3AF] transition-colors hover:bg-white/[0.06] hover:text-white"
    >
      <Icon name="settings" size={13} /> Settings
    </button>

    <label
      class="ml-2 flex h-[30px] w-[248px] items-center gap-2 rounded-control border border-white/[0.07] bg-[#171B22] px-2.5 transition-colors focus-within:border-[#22D3EE]/40"
    >
      <Icon name="search" size={13} class="text-[#6C7683]" />
      <input
        bind:value={query}
        type="search"
        placeholder="Search downloads..."
        class="w-full bg-transparent font-mono text-[11px] text-ink outline-none placeholder:text-[#626B78]"
        spellcheck="false"
      />
    </label>
  </div>
</header>
