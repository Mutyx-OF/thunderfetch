<script lang="ts">
  import type { AppSettings } from "../lib/types";
  import { defaultSettings } from "../lib/defaults";
  import Icon from "./Icon.svelte";

  let {
    open = $bindable(false),
    settings = $bindable(defaultSettings),
    onSave,
  }: {
    open?: boolean;
    settings?: AppSettings;
    onSave: (settings: AppSettings) => void;
  } = $props();

  let draft = $state<AppSettings>({ ...settings });

  $effect(() => {
    if (open) draft = { ...settings };
  });

  function save() {
    onSave(draft);
    open = false;
  }
</script>

{#if open}
  <div class="fixed inset-0 z-50 flex items-center justify-center p-4">
    <button
      type="button"
      class="absolute inset-0 cursor-default bg-black/55 backdrop-blur-[2px]"
      aria-label="Close dialog"
      onclick={() => (open = false)}
    ></button>

    <div
      class="animate-rise relative w-full max-w-[500px] rounded-panel border border-white/10 bg-[#1B2027] p-5 shadow-[0_30px_80px_-20px_rgba(0,0,0,0.9)]"
    >
      <div class="mb-4 flex items-center justify-between">
        <div class="flex items-center gap-2">
          <span
            class="flex h-7 w-7 items-center justify-center rounded-control border border-white/10 bg-white/[0.04] text-[#9AA3AF]"
          >
            <Icon name="settings" size={14} />
          </span>
          <h2 class="text-[14px] font-semibold text-white">Settings</h2>
        </div>
        <button
          type="button"
          onclick={() => (open = false)}
          class="rounded-chip p-1 text-[#7C8694] hover:bg-white/5 hover:text-white"
          aria-label="Close"
        >
          <Icon name="x" size={14} />
        </button>
      </div>

      <div class="space-y-4">
        <div>
          <div class="mb-1 flex items-baseline justify-between">
            <label for="max-conn" class="text-[11.5px] text-[#C3CBD6]">Max connections per file</label>
            <span class="font-mono text-[11px] text-[#22D3EE]">{draft.maxConnections}</span>
          </div>
          <input
            id="max-conn"
            type="range"
            min="4"
            max="64"
            step="2"
            bind:value={draft.maxConnections}
            class="w-full accent-[#22D3EE]"
          />
          <p class="mt-1 font-mono text-[9.5px] text-[#626B78]">
            Hard cap. The adaptive controller stops growing before this limit when throughput flattens.
          </p>
        </div>

        <div>
          <label for="bw" class="mb-1 block text-[11.5px] text-[#C3CBD6]">Bandwidth limit</label>
          <select
            id="bw"
            bind:value={draft.bandwidthLimitMbps}
            class="w-full rounded-control border border-white/[0.08] bg-[#14181E] px-3 py-1.5 text-[11.5px] text-ink outline-none focus:border-[#22D3EE]/45"
          >
            <option value={null}>Unrestricted</option>
            <option value={100}>100 Mbps</option>
            <option value={500}>500 Mbps</option>
            <option value={1000}>1 Gbps</option>
            <option value={2500}>2.5 Gbps</option>
          </select>
        </div>

        <div>
          <label for="dir" class="mb-1 block text-[11.5px] text-[#C3CBD6]">Download directory</label>
          <div class="flex items-center gap-2">
            <Icon name="folder" size={14} class="text-[#7C8694]" />
            <input
              id="dir"
              type="text"
              bind:value={draft.downloadDirectory}
              class="w-full rounded-control border border-white/[0.08] bg-[#14181E] px-3 py-1.5 font-mono text-[11px] text-ink outline-none focus:border-[#22D3EE]/45"
            />
          </div>
        </div>

        <label class="flex items-center justify-between gap-3 rounded-control border border-white/[0.06] px-3 py-2">
          <span class="flex items-center gap-2 text-[11.5px] text-[#C3CBD6]">
            <Icon name="shield" size={13} class="text-[#7C8694]" /> Verify SHA-256 after completion
          </span>
          <input type="checkbox" bind:checked={draft.verifyChecksums} class="accent-[#22D3EE]" />
        </label>

        <label class="flex items-center justify-between gap-3 rounded-control border border-white/[0.06] px-3 py-2">
          <span class="flex items-center gap-2 text-[11.5px] text-[#C3CBD6]">
            <Icon name="archive" size={13} class="text-[#7C8694]" /> Sort files into category folders
          </span>
          <input type="checkbox" bind:checked={draft.categoryFolders} class="accent-[#22D3EE]" />
        </label>
      </div>

      <div class="mt-5 flex items-center justify-end gap-2">
        <button
          type="button"
          onclick={() => (open = false)}
          class="rounded-control px-3 py-1.5 text-[12px] text-[#9AA3AF] hover:bg-white/5 hover:text-white"
        >
          Cancel
        </button>
        <button
          type="button"
          onclick={save}
          class="rounded-control border border-[#22D3EE]/45 bg-[#22D3EE]/15 px-3 py-1.5 text-[12px] font-medium text-[#7DEBF9] hover:bg-[#22D3EE]/25"
        >
          Save Settings
        </button>
      </div>
    </div>
  </div>
{/if}
