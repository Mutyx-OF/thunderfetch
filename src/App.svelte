<script lang="ts">
  import { onMount } from "svelte";
  import { app } from "./lib/store.svelte";
  import { bridge } from "./lib/bridge";
  import { unlockSound } from "./lib/sound";
  import Icon from "./components/Icon.svelte";
  import Toolbar from "./components/Toolbar.svelte";
  import Sidebar from "./components/Sidebar.svelte";
  import DownloadCard from "./components/DownloadCard.svelte";
  import CompletedCard from "./components/CompletedCard.svelte";
  import TelemetryFooter from "./components/TelemetryFooter.svelte";
  import NewDownloadDialog from "./components/NewDownloadDialog.svelte";
  import TorrentFilesDialog from "./components/TorrentFilesDialog.svelte";
  import SettingsDialog from "./components/SettingsDialog.svelte";
  import type { AppSettings } from "./lib/types";

  onMount(() => {
    void app.connect();
    // Audio stays blocked until the first gesture, so arm it here.
    const unlock = () => unlockSound();
    window.addEventListener("pointerdown", unlock, { once: true });
    window.addEventListener("keydown", unlock, { once: true });
  });

  function saveSettings(next: AppSettings) {
    app.settings = next;
    void bridge.updateSettings(next);
  }

  const showEmpty = $derived(app.active.length === 0 && app.completed.length === 0);
</script>

<!-- The window itself is the app, with soft corners drawn by the shell. -->
<div
  class="flex h-full w-full flex-col overflow-hidden rounded-panel border border-white/[0.07] bg-canvas text-ink"
>
  <Toolbar
    bind:query={app.query}
    onNew={() => app.openNew()}
    onPauseAll={() => app.pauseAll()}
    onResumeAll={() => app.resumeAll()}
    onSettings={() => (app.showSettings = true)}
  />

  <div class="flex min-h-0 flex-1">
    <Sidebar
      counts={app.counts}
      telemetry={app.telemetry}
      engineOnline={app.connected}
      status={app.status}
      category={app.category}
      onStatus={(status) => app.setStatus(status)}
      onCategory={(category) => app.setCategory(category)}
    />

    <main class="flex min-w-0 flex-1 flex-col bg-canvas">
      <div class="min-h-0 flex-1 overflow-y-auto px-4 pt-3.5 pb-4">
        {#if app.pending.length > 0}
          <div
            class="mb-3 flex items-center gap-2 rounded-card border border-[#22D3EE]/30 bg-[#22D3EE]/[0.07] px-3 py-2"
          >
            <Icon name="download" size={13} class="text-[#4FE3F6]" />
            <span class="flex-1 text-[11.5px] text-[#C8EFF7]">
              {app.pending.length === 1
                ? "1 link from the browser is waiting."
                : `${app.pending.length} links from the browser are waiting.`}
            </span>
            <button
              type="button"
              onclick={() => app.openCapture(app.pending[0])}
              class="rounded-control border border-[#22D3EE]/40 bg-[#22D3EE]/10 px-2.5 py-1 text-[11px] font-medium text-[#7DEBF9] hover:bg-[#22D3EE]/20"
            >
              Review
            </button>
          </div>
        {/if}

        <section>
          <div class="mb-2 flex items-baseline justify-between">
            <h2 class="text-[12.5px] font-semibold text-[#DDE3EA]">Active Downloads</h2>
            <span class="font-mono text-[9.5px] text-[#5D6672]">
              {app.counts.downloading} downloading • {app.counts.queued} queued
            </span>
          </div>

          <div class="flex flex-col gap-2">
            {#each app.active as download, index (download.id)}
              <DownloadCard
                {download}
                highlight={index === 0 && download.status === "downloading"}
                onToggle={(id) => app.togglePause(id)}
                onRemove={(id) => app.remove(id)}
              />
            {:else}
              {#if !showEmpty}
                <div
                  class="flex items-center gap-2 rounded-card border border-dashed border-white/[0.08] px-3 py-4 text-[11.5px] text-[#6C7683]"
                >
                  <Icon name="check" size={14} class="text-[#10B981]" />
                  No active downloads. Add a link to start a new transfer.
                </div>
              {/if}
            {/each}
          </div>
        </section>

        {#if app.completed.length > 0}
          <section class="mt-4">
            <div class="mb-2 flex items-baseline justify-between">
              <h2 class="text-[12.5px] font-semibold text-[#DDE3EA]">Recently Completed</h2>
              <span class="font-mono text-[9.5px] text-[#5D6672]">
                {app.counts.completed} total
              </span>
            </div>
            <div class="flex flex-col gap-2">
              {#each app.completed.slice(0, 6) as download (download.id)}
                <CompletedCard {download} onRemove={(id) => app.remove(id)} />
              {/each}
            </div>
          </section>
        {/if}

        {#if showEmpty}
          <div class="mt-10 flex flex-col items-center gap-3 text-center text-[12px] text-[#6C7683]">
            <Icon name="download" size={22} class="text-[#5D6672]" />
            {#if app.downloads.length === 0}
              <p>No downloads yet.</p>
              <button
                type="button"
                onclick={() => app.openNew()}
                class="rounded-control border border-[#22D3EE]/40 bg-[#22D3EE]/10 px-3 py-1.5 text-[11.5px] font-medium text-[#7DEBF9] hover:bg-[#22D3EE]/20"
              >
                Start a download
              </button>
              {#if !app.connected}
                <p class="font-mono text-[10px] text-[#4E5763]">Desktop engine is not connected.</p>
              {/if}
            {:else}
              <p>No downloads match this filter.</p>
            {/if}
          </div>
        {/if}
      </div>

      <TelemetryFooter telemetry={app.telemetry} history={app.history} />
    </main>

    {#if app.toast}
      <div
        class="animate-rise pointer-events-none fixed right-4 bottom-16 z-40 flex max-w-[420px] items-center gap-2 rounded-card border border-[#10B981]/35 bg-[#16211D]/95 px-3 py-2 shadow-[0_18px_40px_-16px_rgba(0,0,0,0.8)]"
      >
        <Icon name="check" size={14} class="shrink-0 text-[#34D8A4]" />
        <span class="truncate font-mono text-[11px] text-[#CDEBE0]" title={app.toast}>{app.toast}</span>
      </div>
    {/if}
  </div>
</div>

<NewDownloadDialog
  bind:open={app.showNew}
  capture={app.capture}
  folder={app.settings.downloadDirectory}
  onDiscard={(id) => app.discardCapture(id)}
  onAdd={(url, filename, quality) => app.submitDownload(url, filename, quality)}
/>
<TorrentFilesDialog
  bind:open={app.showTorrents}
  preview={app.torrentPreview}
  loading={app.torrentLoading}
  error={app.torrentError}
  onAdd={(files, name) => app.addTorrent(files, name)}
/>
<SettingsDialog
  bind:open={app.showSettings}
  bind:settings={app.settings}
  onSave={saveSettings}
/>
