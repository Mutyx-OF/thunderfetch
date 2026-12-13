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
    try {
      const { getCurrentWindow } = await import("@tauri-apps/api/window");
      const window = getCurrentWindow();
      if (action === "close") await window.close();
      else if (action === "minimize") await window.minimize();
      else await window.toggleMaximize();
    } catch (error) {
      console.warn("turbofetch: window action failed", error);
    }
  }

  /** Double-clicking the title bar maximizes, as a native window does. */
  function dragDoubleClick(event: MouseEvent) {
    if (event.detail === 2) void windowAction("maximize");
  }

  const lights: { action: "close" | "minimize" | "maximize"; label: string; color: string; glyph: string }[] =
    [
      { action: "close", label: "Close window", color: "#FF5F57", glyph: "✕" },
      { action: "minimize", label: "Minimize window", color: "#FEBC2E", glyph: "–" },
      { action: "maximize", label: "Maximize window", color: "#28C840", glyph: "+" },
    ];
</script>

<!-- The header is a drag region, not a control: the double-click handler
     mirrors what a native title bar does. -->
<!-- svelte-ignore a11y_no_static_element_interactions -->
<header
  data-tauri-drag-region
  ondblclick={dragDoubleClick}
  class="sheen flex h-[58px] shrink-0 items-center gap-4 border-b border-hairline/70 bg-surface/40 px-4 select-none"
>
  <!-- Traffic lights: the window has no native title bar, so these are the
       only window controls. The glyphs appear on hover, like macOS. -->
  <div class="group/lights flex w-[86px] shrink-0 items-center gap-2 no-drag">
    {#each lights as light (light.action)}
      <button
        type="button"
        aria-label={light.label}
        title={light.label}
        onclick={() => windowAction(light.action)}
        class="flex h-[12px] w-[12px] items-center justify-center rounded-full text-[8px] leading-none font-bold text-black/55 shadow-[inset_0_0_0_0.5px_rgba(0,0,0,0.25)] transition-transform active:scale-90"
        style={`background:${light.color}`}
      >
        <span class="opacity-0 transition-opacity group-hover/lights:opacity-100">
          {light.glyph}
        </span>
      </button>
    {/each}
  </div>

  <!-- Brand lockup. Every part carries the drag attribute, because Tauri
       checks the clicked element itself, not its parent. -->
  <div data-tauri-drag-region class="flex shrink-0 items-center gap-2.5">
    <span
      data-tauri-drag-region
      class="flex h-7 w-7 items-center justify-center rounded-control border border-accent/30 bg-accent/10 text-accent-soft"
    >
      <Icon name="bolt" size={15} />
    </span>
    <div data-tauri-drag-region class="leading-none">
      <h1 data-tauri-drag-region class="text-[14px] font-semibold tracking-[-0.015em] text-white">
        Turbofetch
      </h1>
      <span
        data-tauri-drag-region
        class="mt-[3px] inline-block font-mono text-[8.5px] tracking-[0.16em] text-faint uppercase"
      >
        Rust • Tauri v2 • HTTP/3
      </span>
    </div>
  </div>

  <!-- Grab space between the brand and the buttons. -->
  <div data-tauri-drag-region class="h-full min-w-6 flex-1"></div>

  <div class="flex items-center justify-end gap-1 no-drag">
    <button
      type="button"
      onclick={onNew}
      class="flex items-center gap-1.5 rounded-control border border-accent/35 bg-accent/10 px-2.5 py-1.5 text-[12px] font-medium text-accent-soft transition-colors hover:bg-accent/20"
    >
      <Icon name="plus" size={14} /> New Download
    </button>
    <span class="mx-1.5 h-4 w-px bg-hairline"></span>
    <button
      type="button"
      onclick={onPauseAll}
      class="flex items-center gap-1.5 rounded-control px-2.5 py-1.5 text-[12px] text-muted transition-colors hover:bg-white/[0.06] hover:text-ink"
    >
      <Icon name="pause" size={13} /> Pause All
    </button>
    <button
      type="button"
      onclick={onResumeAll}
      class="flex items-center gap-1.5 rounded-control px-2.5 py-1.5 text-[12px] text-muted transition-colors hover:bg-white/[0.06] hover:text-ink"
    >
      <Icon name="play" size={13} /> Resume All
    </button>
    <button
      type="button"
      onclick={onSettings}
      class="flex items-center gap-1.5 rounded-control px-2.5 py-1.5 text-[12px] text-muted transition-colors hover:bg-white/[0.06] hover:text-ink"
    >
      <Icon name="settings" size={13} /> Settings
    </button>

    <label
      class="ml-2 flex h-[30px] w-[230px] items-center gap-2 rounded-control border border-hairline bg-inset px-2.5 transition-colors focus-within:border-accent/45"
    >
      <Icon name="search" size={13} class="text-faint" />
      <input
        bind:value={query}
        type="search"
        placeholder="Search downloads…"
        class="w-full bg-transparent font-mono text-[11px] text-ink outline-none placeholder:text-faint"
        spellcheck="false"
      />
    </label>
  </div>
</header>
