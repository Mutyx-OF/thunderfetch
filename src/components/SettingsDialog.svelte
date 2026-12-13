<script lang="ts">
  import type { AppSettings } from "../lib/types";
  import { defaultSettings } from "../lib/defaults";
  import { applyTheme, loadTheme, themes } from "../lib/theme";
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
  let theme = $state(loadTheme());

  $effect(() => {
    if (open) {
      draft = { ...settings };
      theme = loadTheme();
    }
  });

  function pickTheme(id: string) {
    theme = id;
    applyTheme(id);
  }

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
      class="animate-rise relative flex max-h-[86vh] w-full max-w-[520px] flex-col rounded-panel border border-white/10 bg-elevated shadow-[0_30px_80px_-20px_rgba(0,0,0,0.9)]"
    >
      <div class="flex items-center justify-between border-b border-hairline/70 px-5 py-3.5">
        <div class="flex items-center gap-2.5">
          <span
            class="flex h-7 w-7 items-center justify-center rounded-control border border-hairline bg-white/[0.04] text-muted"
          >
            <Icon name="settings" size={14} />
          </span>
          <div>
            <h2 class="text-[13.5px] font-semibold text-white">Settings</h2>
            <p class="font-mono text-[9.5px] text-faint">Engine, storage and appearance</p>
          </div>
        </div>
        <button
          type="button"
          onclick={() => (open = false)}
          class="rounded-chip p-1 text-faint hover:bg-white/5 hover:text-ink"
          aria-label="Close"
        >
          <Icon name="x" size={14} />
        </button>
      </div>

      <div class="min-h-0 flex-1 overflow-y-auto px-5 py-4">
        <!-- Appearance -->
        <section>
          <h3 class="mb-2 font-mono text-[9.5px] tracking-[0.14em] text-faint uppercase">
            Appearance
          </h3>
          <div class="grid grid-cols-3 gap-2">
            {#each themes as option (option.id)}
              {@const selected = theme === option.id}
              <button
                type="button"
                onclick={() => pickTheme(option.id)}
                aria-pressed={selected}
                class="group flex items-center gap-2 rounded-control border px-2 py-2 text-left transition-colors {selected
                  ? 'border-accent/60 bg-accent/10'
                  : 'border-hairline hover:border-muted/40'}"
              >
                <span
                  class="flex h-6 w-6 shrink-0 items-center justify-center rounded-full"
                  style={`background:linear-gradient(135deg,${option.accent},${option.mint})`}
                >
                  {#if selected}
                    <Icon name="check" size={12} class="text-black/70" />
                  {/if}
                </span>
                <span class="truncate text-[11.5px] {selected ? 'text-ink' : 'text-muted'}">
                  {option.name}
                </span>
              </button>
            {/each}
          </div>
          <p class="mt-1.5 font-mono text-[9.5px] text-faint">
            The theme applies at once and is remembered on the next start.
          </p>
        </section>

        <div class="my-4 h-px bg-hairline/70"></div>

        <!-- Performance -->
        <section>
          <h3 class="mb-2 font-mono text-[9.5px] tracking-[0.14em] text-faint uppercase">
            Performance
          </h3>

          <div class="mb-3">
            <div class="mb-1 flex items-baseline justify-between">
              <label for="max-conn" class="text-[11.5px] text-ink-soft"
                >Max connections per file</label
              >
              <span class="font-mono text-[11px] text-accent">{draft.maxConnections}</span>
            </div>
            <input
              id="max-conn"
              type="range"
              min="4"
              max="64"
              step="2"
              bind:value={draft.maxConnections}
              class="w-full accent-[var(--tf-accent)]"
            />
            <p class="mt-1 font-mono text-[9.5px] text-faint">
              Hard cap. The adaptive controller stops growing before this limit when throughput
              flattens.
            </p>
          </div>

          <div>
            <label for="bw" class="mb-1 block text-[11.5px] text-ink-soft">Bandwidth limit</label>
            <select
              id="bw"
              bind:value={draft.bandwidthLimitMbps}
              class="w-full rounded-control border border-hairline bg-inset px-3 py-1.5 text-[11.5px] text-ink outline-none focus:border-accent/45"
            >
              <option value={null}>Unrestricted</option>
              <option value={100}>100 Mbps</option>
              <option value={500}>500 Mbps</option>
              <option value={1000}>1 Gbps</option>
              <option value={2500}>2.5 Gbps</option>
            </select>
          </div>
        </section>

        <div class="my-4 h-px bg-hairline/70"></div>

        <!-- Storage -->
        <section>
          <h3 class="mb-2 font-mono text-[9.5px] tracking-[0.14em] text-faint uppercase">Storage</h3>

          <label for="dir" class="mb-1 block text-[11.5px] text-ink-soft">Download directory</label>
          <div class="mb-3 flex items-center gap-2">
            <Icon name="folder" size={14} class="text-faint" />
            <input
              id="dir"
              type="text"
              bind:value={draft.downloadDirectory}
              class="w-full rounded-control border border-hairline bg-inset px-3 py-1.5 font-mono text-[11px] text-ink outline-none focus:border-accent/45"
            />
          </div>

          <label
            class="flex items-center justify-between gap-3 rounded-control border border-hairline px-3 py-2"
          >
            <span class="flex items-center gap-2 text-[11.5px] text-ink-soft">
              <Icon name="shield" size={13} class="text-faint" /> Verify SHA-256 after completion
            </span>
            <input
              type="checkbox"
              bind:checked={draft.verifyChecksums}
              class="accent-[var(--tf-accent)]"
            />
          </label>

          <label
            class="mt-2 flex items-center justify-between gap-3 rounded-control border border-hairline px-3 py-2"
          >
            <span class="flex items-center gap-2 text-[11.5px] text-ink-soft">
              <Icon name="archive" size={13} class="text-faint" /> Sort files into category folders
            </span>
            <input
              type="checkbox"
              bind:checked={draft.categoryFolders}
              class="accent-[var(--tf-accent)]"
            />
          </label>
        </section>
      </div>

      <div class="flex items-center justify-end gap-2 border-t border-hairline/70 px-5 py-3">
        <button
          type="button"
          onclick={() => (open = false)}
          class="rounded-control px-3 py-1.5 text-[12px] text-muted hover:bg-white/5 hover:text-ink"
        >
          Cancel
        </button>
        <button
          type="button"
          onclick={save}
          class="rounded-control border border-accent/45 bg-accent/15 px-3 py-1.5 text-[12px] font-medium text-accent-soft hover:bg-accent/25"
        >
          Save Settings
        </button>
      </div>
    </div>
  </div>
{/if}
