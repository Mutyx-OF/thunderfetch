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
    app.initSchedule();
    // Audio stays blocked until the first gesture, so arm it here.
    const unlock = () => unlockSound();
    window.addEventListener("pointerdown", unlock, { once: true });
    window.addEventListener("keydown", unlock, { once: true });
  });

  function saveSettings(next: AppSettings) {
    app.settings = next;
    void bridge.updateSettings(next);
  }

  const showEmpty = $derived(
    app.active.length === 0 && app.completed.length === 0 && app.scheduled.length === 0,
  );

  /** Local, short form of a start time. */
  function startLabel(at: number): string {
    return new Date(at).toLocaleString(undefined, {
      weekday: "short",
      day: "numeric",
      month: "short",
      hour: "2-digit",
      minute: "2-digit",
    });
  }
</script>

<!-- The window itself is the app, with soft corners drawn by the shell. -->
<div
  class="sheen flex h-full w-full flex-col overflow-hidden rounded-panel border border-white/[0.07] bg-canvas text-ink"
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
      <div class="min-h-0 flex-1 overflow-y-auto px-4 pt-4 pb-4">
        {#if app.pending.length > 0}
          <div
            class="mb-3 flex items-center gap-2 rounded-card border border-accent/30 bg-accent/[0.07] px-3 py-2"
          >
            <Icon name="download" size={13} class="text-accent-soft" />
            <span class="flex-1 text-[11.5px] text-ink-soft">
              {app.pending.length === 1
                ? "1 link from the browser is waiting."
                : `${app.pending.length} links from the browser are waiting.`}
            </span>
            <button
              type="button"
              onclick={() => app.openCapture(app.pending[0])}
              class="rounded-control border border-accent/40 bg-accent/10 px-2.5 py-1 text-[11px] font-medium text-accent-soft hover:bg-accent/20"
            >
              Review
            </button>
          </div>
        {/if}

        {#if app.scheduled.length > 0}
          <section class="mb-4">
            <div class="mb-2 flex items-baseline justify-between">
              <h2 class="flex items-center gap-2 text-[12.5px] font-semibold text-ink">
                <span class="h-3 w-[2px] rounded-full bg-accent/60"></span>
                Scheduled
              </h2>
              <span class="font-mono text-[9.5px] text-faint">
                {app.scheduled.length} waiting
              </span>
            </div>
            <div class="flex flex-col gap-2">
              {#each app.scheduled as job (job.id)}
                <div
                  class="flex items-center gap-3 rounded-card border border-white/[0.07] bg-card/60 px-3 py-2"
                >
                  <span
                    class="flex h-7 w-7 shrink-0 items-center justify-center rounded-control border border-hairline bg-white/[0.03] text-muted"
                  >
                    <Icon name="clock" size={13} />
                  </span>
                  <div class="min-w-0 flex-1">
                    <p class="truncate text-[12px] text-ink" title={job.filename || job.url}>
                      {job.filename || job.url}
                    </p>
                    <p class="font-mono text-[9.5px] text-faint">
                      Starts {startLabel(job.startAt)}
                    </p>
                  </div>
                  <button
                    type="button"
                    onclick={() => app.cancelScheduled(job.id)}
                    aria-label="Cancel scheduled download"
                    title="Cancel"
                    class="rounded-chip p-1 text-faint transition-colors hover:bg-white/5 hover:text-white"
                  >
                    <Icon name="x" size={13} />
                  </button>
                </div>
              {/each}
            </div>
          </section>
        {/if}

        <section>
          <div class="mb-2 flex items-baseline justify-between">
            <h2 class="flex items-center gap-2 text-[12.5px] font-semibold text-ink">
              <span class="h-3 w-[2px] rounded-full bg-accent"></span>
              Active Downloads
            </h2>
            <span class="font-mono text-[9.5px] text-faint">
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
                  class="flex items-center gap-2 rounded-card border border-dashed border-white/[0.08] px-3 py-4 text-[11.5px] text-faint"
                >
                  <Icon name="check" size={14} class="text-mint" />
                  No active downloads. Add a link to start a new transfer.
                </div>
              {/if}
            {/each}
          </div>
        </section>

        {#if app.completed.length > 0}
          <section class="mt-4">
            <div class="mb-2 flex items-baseline justify-between">
              <h2 class="flex items-center gap-2 text-[12.5px] font-semibold text-ink">
                <span class="h-3 w-[2px] rounded-full bg-mint"></span>
                Recently Completed
              </h2>
              <span class="font-mono text-[9.5px] text-faint">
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
          <div class="mt-12 flex flex-col items-center gap-3 text-center text-[12px] text-faint">
            <span
              class="flex h-11 w-11 items-center justify-center rounded-panel border border-hairline bg-card text-faint"
            >
              <Icon name="download" size={20} />
            </span>
            {#if app.downloads.length === 0}
              <p>No downloads yet.</p>
              <button
                type="button"
                onclick={() => app.openNew()}
                class="rounded-control border border-accent/40 bg-accent/10 px-3 py-1.5 text-[11.5px] font-medium text-accent-soft hover:bg-accent/20"
              >
                Start a download
              </button>
              {#if !app.connected}
                <p class="font-mono text-[10px] text-faint">Desktop engine is not connected.</p>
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
        class="animate-rise pointer-events-none fixed right-4 bottom-16 z-40 flex max-w-[420px] items-center gap-2 rounded-card border border-mint/35 bg-elevated/95 px-3 py-2 shadow-[0_18px_40px_-16px_rgba(0,0,0,0.8)]"
      >
        <Icon name="check" size={14} class="shrink-0 text-mint-soft" />
        <span class="truncate font-mono text-[11px] text-ink-soft" title={app.toast}>{app.toast}</span>
      </div>
    {/if}
  </div>
</div>

<NewDownloadDialog
  bind:open={app.showNew}
  capture={app.capture}
  folder={app.settings.downloadDirectory}
  onDiscard={(id) => app.discardCapture(id)}
  onAdd={(url, filename, quality, startAt) =>
    app.submitDownload(url, filename, quality, startAt)}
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
