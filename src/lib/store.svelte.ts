import { defaultSettings } from "./defaults";
import type {
  AppSettings,
  Download,
  FileCategory,
  PendingCapture,
  SidebarCounts,
  TelemetryFrame,
  TorrentPreview,
  TorrentTelemetry,
} from "./types";
import { bridge } from "./bridge";
import { playChime } from "./sound";

export type StatusFilter = "all" | "downloading" | "completed" | "paused" | "queued";
export type CategoryFilter = "all" | FileCategory;

/** A download that waits for its start time. */
export type ScheduledJob = {
  /** Local id, not the engine job id. */
  id: string;
  url: string;
  filename: string;
  quality: string;
  /** Unix milliseconds. */
  startAt: number;
};

const SCHEDULE_KEY = "turbofetch.schedule";

const EMPTY_TELEMETRY: TelemetryFrame = {
  totalSpeed: 0,
  activeWorkers: 0,
  maxWorkers: 32,
  diskWrite: 0,
  ramBytes: 0,
  cpuPercent: 0,
  connectionsPerFile: 0,
  engineStatus: "Idle",
  throttle: "Unrestricted",
  history: [],
  downloads: [],
  torrents: [],
};

/**
 * Application state. Every download, counter and speed shown in the UI comes
 * from the Rust engine; there is no simulated data.
 */
class AppStore {
  downloads = $state<Download[]>([]);
  telemetry = $state<TelemetryFrame>({ ...EMPTY_TELEMETRY });
  settings = $state<AppSettings>({ ...defaultSettings });
  query = $state("");
  status = $state<StatusFilter>("all");
  category = $state<CategoryFilter>("all");
  showNew = $state(false);
  showSettings = $state(false);
  connected = $state(false);
  history = $state<number[]>([]);
  /** Browser captures the extension sent; none of them start by themselves. */
  pending = $state<PendingCapture[]>([]);
  /** Capture currently shown in the confirm dialog, if any. */
  capture = $state<PendingCapture | null>(null);
  /** Torrent file picker, opened after a magnet or .torrent link is read. */
  showTorrents = $state(false);
  torrentPreview = $state<TorrentPreview | null>(null);
  torrentLoading = $state(false);
  torrentError = $state<string | null>(null);
  /** Short in-app banner, shown when a download or torrent finishes. */
  toast = $state<string | null>(null);
  /** Downloads that wait for their start time. */
  scheduled = $state<ScheduledJob[]>([]);
  private scheduleTimer: ReturnType<typeof setInterval> | null = null;
  private toastTimer: ReturnType<typeof setTimeout> | null = null;
  private torrentUrl = $state("");

  get counts(): SidebarCounts {
    let downloading = 0;
    let completed = 0;
    let paused = 0;
    let queued = 0;
    for (const d of this.downloads) {
      if (d.status === "downloading") downloading += 1;
      else if (d.status === "completed") completed += 1;
      else if (d.status === "paused") paused += 1;
      else if (d.status === "queued") queued += 1;
    }
    return { all: this.downloads.length, downloading, completed, paused, queued };
  }

  get filtered(): Download[] {
    const q = this.query.trim().toLowerCase();
    return this.downloads.filter((d) => {
      if (this.status !== "all" && d.status !== this.status) return false;
      if (this.category !== "all" && d.category !== this.category) return false;
      if (q && !d.filename.toLowerCase().includes(q)) return false;
      return true;
    });
  }

  get active(): Download[] {
    return this.filtered.filter(
      (d) => d.status === "downloading" || d.status === "queued" || d.status === "paused",
    );
  }

  get completed(): Download[] {
    return this.filtered.filter((d) => d.status === "completed");
  }

  get totalSpeed(): number {
    return this.downloads.reduce(
      (sum, d) => sum + (d.status === "downloading" ? d.speed : 0),
      0,
    );
  }

  /** Connect to the desktop engine. Failure leaves the app in an empty state. */
  async connect(): Promise<void> {
    const initial = await bridge.connect();
    if (!initial) return;
    this.connected = true;
    this.downloads = initial.downloads;
    this.settings = initial.settings;
    this.telemetry = { ...EMPTY_TELEMETRY, maxWorkers: initial.settings.maxConnections };
    this.pending = initial.pending;
    if (initial.torrents.length > 0) {
      this.downloads = [
        ...this.downloads,
        ...initial.torrents.map((torrent) => torrentRow(torrent)),
      ];
    }
    await bridge.subscribe((frame) => this.applyFrame(frame));
    await bridge.onCapture((capture) => this.receiveCapture(capture));
    await bridge.onDownloadComplete((name) => {
      playChime();
      this.showToast(`Downloaded · ${name}`);
    });
  }

  /** Show the in-app completion banner for six seconds. */
  showToast(text: string): void {
    this.toast = text;
    if (this.toastTimer) clearTimeout(this.toastTimer);
    this.toastTimer = setTimeout(() => {
      this.toast = null;
      this.toastTimer = null;
    }, 6000);
  }

  /** A capture arrived from the browser: queue it and ask the user. */
  receiveCapture(capture: PendingCapture): void {
    this.pending = [capture, ...this.pending.filter((item) => item.id !== capture.id)];
    // A magnet has no file list of its own, so it goes to the picker first.
    if (isTorrentLink(capture.url)) {
      this.capture = capture;
      void this.openTorrent(capture.url);
      return;
    }
    this.openCapture(capture);
  }

  /** Show the confirm dialog for a capture. */
  openCapture(capture: PendingCapture): void {
    this.capture = capture;
    this.showNew = true;
  }

  /** Open the dialog for a link the user typed. */
  openNew(): void {
    this.capture = null;
    this.showNew = true;
  }

  dismissDialog(): void {
    this.showNew = false;
    this.capture = null;
  }

  discardCapture(id: string): void {
    this.pending = this.pending.filter((item) => item.id !== id);
    if (this.capture?.id === id) this.dismissDialog();
    void bridge.discardCapture(id);
  }

  /** Open the file picker for a magnet link or a `.torrent` link. */
  async openTorrent(url: string): Promise<void> {
    this.showNew = false;
    if (this.capture && this.capture.url !== url) this.capture = null;
    this.torrentUrl = url;
    this.torrentPreview = null;
    this.torrentError = null;
    this.torrentLoading = true;
    this.showTorrents = true;
    try {
      this.torrentPreview = await bridge.inspectTorrent(url);
    } catch (error) {
      this.torrentError = error instanceof Error ? error.message : String(error);
    } finally {
      this.torrentLoading = false;
    }
  }

  /** Start the torrent with the chosen files. */
  async addTorrent(files: number[], name: string): Promise<string | null> {
    if (!this.connected) return "The desktop app is not connected.";
    if (files.length === 0) return "Pick at least one file.";
    try {
      const torrent = await bridge.addTorrent(this.torrentUrl, files, name);
      const row = torrentRow(torrent);
      this.downloads = [row, ...this.downloads.filter((item) => item.id !== row.id)];
      this.showTorrents = false;
      this.torrentPreview = null;
      if (this.capture) {
        this.discardCapture(this.capture.id);
      }
      return null;
    } catch (error) {
      return error instanceof Error ? error.message : String(error);
    }
  }

  /** Read the saved start times and watch for due jobs. */
  initSchedule(): void {
    try {
      const raw = localStorage.getItem(SCHEDULE_KEY);
      const saved: unknown = raw ? JSON.parse(raw) : [];
      if (Array.isArray(saved)) {
        this.scheduled = (saved as ScheduledJob[])
          .filter((job) => Boolean(job?.url) && Number.isFinite(job?.startAt))
          .sort((a, b) => a.startAt - b.startAt);
      }
    } catch (error) {
      console.warn("turbofetch: cannot read the schedule", error);
    }
    if (this.scheduleTimer) clearInterval(this.scheduleTimer);
    this.scheduleTimer = setInterval(() => void this.runDue(), 15_000);
    void this.runDue();
  }

  /** Keep the waiting list on this computer, so a reload does not drop it. */
  private saveSchedule(): void {
    try {
      localStorage.setItem(SCHEDULE_KEY, JSON.stringify(this.scheduled));
    } catch (error) {
      console.warn("turbofetch: cannot save the schedule", error);
    }
  }

  /** Start every job whose time has come. */
  private async runDue(): Promise<void> {
    const now = Date.now();
    for (const job of this.scheduled.filter((item) => item.startAt <= now)) {
      // No engine yet: keep the job and try again on the next tick.
      if (!this.connected) return;
      this.scheduled = this.scheduled.filter((item) => item.id !== job.id);
      this.saveSchedule();
      try {
        const download = await bridge.addDownload(job.url, job.filename, job.quality);
        if (!this.downloads.some((item) => item.id === download.id)) {
          this.downloads = [download, ...this.downloads];
        }
        this.showToast(`Scheduled start · ${download.filename}`);
      } catch (error) {
        const message = error instanceof Error ? error.message : String(error);
        this.showToast(`Scheduled download failed · ${message}`);
      }
    }
  }

  /** Drop one waiting job. */
  cancelScheduled(id: string): void {
    this.scheduled = this.scheduled.filter((job) => job.id !== id);
    this.saveSchedule();
  }

  /** Submit the dialog: starts a confirmed capture, or a plain link. */
  async submitDownload(
    url: string,
    filename: string,
    quality: string,
    startAt = 0,
  ): Promise<string | null> {
    if (isTorrentLink(url)) {
      await this.openTorrent(url.trim());
      return null;
    }
    const capture = this.capture;
    // A browser capture starts now; only a typed link can wait.
    if (!capture && startAt > Date.now()) {
      this.scheduled = [
        ...this.scheduled,
        {
          id: `sched-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`,
          url: url.trim(),
          filename: filename.trim(),
          quality,
          startAt,
        },
      ].sort((a, b) => a.startAt - b.startAt);
      this.saveSchedule();
      this.dismissDialog();
      return null;
    }
    if (!capture) return this.addDownload(url, filename, quality);
    if (!this.connected) return "The desktop app is not connected.";
    try {
      const download = await bridge.startCapture(capture.id, url, filename, quality);
      if (!this.downloads.some((item) => item.id === download.id)) {
        this.downloads = [download, ...this.downloads];
      }
      this.pending = this.pending.filter((item) => item.id !== capture.id);
      this.dismissDialog();
      return null;
    } catch (error) {
      return error instanceof Error ? error.message : String(error);
    }
  }

  private applyFrame(frame: TelemetryFrame): void {
    this.telemetry = frame;
    this.history = frame.history;

    const previous = new Map(this.downloads.map((download) => [download.id, download]));
    const next: Download[] = [];

    for (const update of frame.downloads) {
      const existing = previous.get(update.id);
      if (existing) {
        existing.downloaded = update.downloaded;
        existing.speed = update.speed;
        existing.eta = update.eta;
        existing.status = update.status;
        existing.connections = update.connections;
        existing.total = update.total;
        if (update.segments.length > 0) existing.segments = update.segments;
        next.push(existing);
      } else {
        // A job started outside this window, for example from browser capture.
        next.push({
          id: update.id,
          filename: update.filename,
          url: update.url,
          category: update.category,
          status: update.status,
          total: update.total,
          downloaded: update.downloaded,
          speed: update.speed,
          eta: update.eta,
          protocol: update.protocol,
          connections: update.connections,
          segments: update.segments,
          checksum: null,
        });
      }
    }

    // BitTorrent jobs come from the separate torrent engine; they share the
    // same list so search, pause and remove work the same way.
    for (const torrent of frame.torrents) {
      const existing = previous.get(torrent.id);
      if (existing) {
        existing.downloaded = torrent.downloaded;
        existing.speed = torrent.speed;
        existing.eta = torrent.eta;
        existing.status = torrent.status;
        existing.total = torrent.total;
        existing.connections = torrent.peers;
        existing.peers = torrent.peers;
        existing.seeders = torrent.seeders;
        existing.uploaded = torrent.uploaded;
        existing.uploadSpeed = torrent.uploadSpeed;
        existing.ratio = torrent.ratio;
        existing.seeding = torrent.seeding;
        existing.error = torrent.error ?? undefined;
        if (torrent.total > 0) {
          existing.segments = [
            {
              start: 0,
              end: torrent.total,
              written: torrent.downloaded,
              stolen: false,
              worker: 0,
            },
          ];
        }
        if (!next.includes(existing)) next.push(existing);
      } else {
        next.push(torrentRow(torrent));
      }
    }

    this.downloads = next;
  }

  /**
   * Start a real download through the engine; no local placeholders.
   * Returns an error message for the dialog, or null on success.
   */
  async addDownload(
    url: string,
    filename: string,
    quality: string,
  ): Promise<string | null> {
    const clean = url.trim();
    if (!clean) return "Enter a URL.";
    if (!this.connected) return "The desktop app is not connected.";
    try {
      const download = await bridge.addDownload(clean, filename, quality);
      if (!this.downloads.some((item) => item.id === download.id)) {
        this.downloads = [download, ...this.downloads];
      }
      this.showNew = false;
      return null;
    } catch (error) {
      return error instanceof Error ? error.message : String(error);
    }
  }

  pauseAll(): void {
    void bridge.pauseAll();
  }

  resumeAll(): void {
    void bridge.resumeAll();
  }

  togglePause(id: string): void {
    const download = this.downloads.find((item) => item.id === id);
    if (!download) return;
    if (download.status === "downloading") void bridge.pause(id);
    else if (download.status === "paused") void bridge.resume(id);
  }

  remove(id: string): void {
    void bridge.remove(id);
  }

  setStatus(status: StatusFilter): void {
    this.status = status;
  }

  setCategory(category: CategoryFilter): void {
    this.category = category;
  }
}

function isTorrentLink(url: string): boolean {
  const clean = url.trim().toLowerCase();
  if (clean.startsWith("magnet:")) return true;
  const path = clean.split("?")[0]?.split("#")[0] ?? clean;
  return path.endsWith(".torrent");
}

/** One torrent rendered as a normal download row. */
function torrentRow(torrent: TorrentTelemetry): Download {
  return {
    id: torrent.id,
    filename: torrent.name,
    url: torrent.url,
    category: "other",
    status: torrent.status,
    total: torrent.total,
    downloaded: torrent.downloaded,
    speed: torrent.speed,
    eta: torrent.eta,
    protocol: "BitTorrent",
    connections: torrent.peers,
    segments:
      torrent.total > 0
        ? [
            {
              start: 0,
              end: torrent.total,
              written: torrent.downloaded,
              stolen: false,
              worker: 0,
            },
          ]
        : [],
    peers: torrent.peers,
    seeders: torrent.seeders,
    uploaded: torrent.uploaded,
    uploadSpeed: torrent.uploadSpeed,
    ratio: torrent.ratio,
    seeding: torrent.seeding,
    checksum: null,
    error: torrent.error,
  };
}

export const app = new AppStore();
