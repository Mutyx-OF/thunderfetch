import type {
  AppSettings,
  Download,
  PendingCapture,
  TelemetryFrame,
  TorrentPreview,
  TorrentTelemetry,
} from "./types";

/**
 * Thin wrapper around the Tauri IPC surface.
 *
 * The same UI is served in a plain browser for design review, so every call
 * degrades to a no-op when the Tauri host is absent. Imports are dynamic so a
 * web build never evaluates Tauri-only modules.
 */

export function isTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

type Unlisten = () => void;

class Bridge {
  private unlisten: Unlisten | null = null;

  async connect(): Promise<{
    downloads: Download[];
    settings: AppSettings;
    pending: PendingCapture[];
    torrents: TorrentTelemetry[];
  } | null> {
    if (!isTauri()) return null;
    try {
      const { invoke } = await import("@tauri-apps/api/core");
      const payload = await invoke<{
        downloads: Download[];
        settings: AppSettings;
        pending?: PendingCapture[];
        torrents?: TorrentTelemetry[];
      }>("bootstrap");
      if (!Array.isArray(payload?.downloads)) return null;
      return {
        downloads: payload.downloads,
        settings: payload.settings,
        pending: Array.isArray(payload.pending) ? payload.pending : [],
        torrents: Array.isArray(payload.torrents) ? payload.torrents : [],
      };
    } catch (error) {
      console.warn("turbofetch: IPC unavailable", error);
      return null;
    }
  }

  /** Listen for browser captures. Each capture waits for the user's go-ahead. */
  async onCapture(callback: (capture: PendingCapture) => void): Promise<void> {
    if (!isTauri()) return;
    try {
      const { listen } = await import("@tauri-apps/api/event");
      const unlisten = await listen<PendingCapture>("capture-pending", (event) => {
        callback(event.payload);
      });
      this.unlisten = unlisten;
    } catch (error) {
      console.warn("turbofetch: capture listener failed", error);
    }
  }

  /** Fires once for each file that finishes, with its name. */
  async onDownloadComplete(callback: (name: string) => void): Promise<void> {
    if (!isTauri()) return;
    try {
      const { listen } = await import("@tauri-apps/api/event");
      await listen<string>("download-completed", (event) => {
        callback(event.payload);
      });
    } catch (error) {
      console.warn("turbofetch: completion listener failed", error);
    }
  }

  async subscribe(onFrame: (frame: TelemetryFrame) => void): Promise<void> {
    if (!isTauri()) return;
    try {
      const { Channel } = await import("@tauri-apps/api/core");
      const channel = new Channel<TelemetryFrame>();
      channel.onmessage = onFrame;
      const { invoke } = await import("@tauri-apps/api/core");
      await invoke("stream_telemetry", { channel });
    } catch (error) {
      console.warn("turbofetch: telemetry stream failed", error);
    }
  }

  async updateSettings(settings: AppSettings): Promise<void> {
    if (!isTauri()) return;
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("update_settings", { settings }).catch((error) =>
      console.warn("update_settings", error),
    );
  }

  private unwrap(error: unknown): Error {
    const detail =
      typeof error === "string"
        ? error
        : error instanceof Error
          ? error.message
          : "The engine rejected the download.";
    return new Error(detail);
  }

  async addDownload(url: string, filename: string, quality: string): Promise<Download> {
    if (!isTauri()) throw new Error("The desktop app is not connected.");
    const { invoke } = await import("@tauri-apps/api/core");
    try {
      return await invoke<Download>("add_download", { url, filename, quality, sha256: null });
    } catch (error) {
      throw this.unwrap(error);
    }
  }

  /** Start a capture the user confirmed in the app. */
  async startCapture(
    id: string,
    url: string,
    filename: string,
    quality: string,
  ): Promise<Download> {
    if (!isTauri()) throw new Error("The desktop app is not connected.");
    const { invoke } = await import("@tauri-apps/api/core");
    try {
      return await invoke<Download>("start_capture", {
        id,
        url,
        filename: filename || null,
        quality,
      });
    } catch (error) {
      throw this.unwrap(error);
    }
  }

  /** Read a torrent's file list without starting it. */
  async inspectTorrent(url: string): Promise<TorrentPreview> {
    if (!isTauri()) throw new Error("The desktop app is not connected.");
    const { invoke } = await import("@tauri-apps/api/core");
    try {
      return await invoke<TorrentPreview>("inspect_torrent", { url });
    } catch (error) {
      throw this.unwrap(error);
    }
  }

  /** Start a torrent with only the chosen file indices. */
  async addTorrent(
    url: string,
    files: number[],
    name: string,
  ): Promise<TorrentTelemetry> {
    if (!isTauri()) throw new Error("The desktop app is not connected.");
    const { invoke } = await import("@tauri-apps/api/core");
    try {
      return await invoke<TorrentTelemetry>("add_torrent", {
        url,
        files,
        name: name || null,
      });
    } catch (error) {
      throw this.unwrap(error);
    }
  }

  async discardCapture(id: string): Promise<void> {
    if (!isTauri()) return;
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("discard_capture", { id }).catch((error) =>
      console.warn("discard_capture", error),
    );
  }

  async pauseAll(): Promise<void> {
    if (!isTauri()) return;
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("pause_all").catch((error) => console.warn("pause_all", error));
  }

  async resumeAll(): Promise<void> {
    if (!isTauri()) return;
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("resume_all").catch((error) => console.warn("resume_all", error));
  }

  async pause(id: string): Promise<void> {
    if (!isTauri()) return;
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("pause_download", { id }).catch(() => undefined);
  }

  async resume(id: string): Promise<void> {
    if (!isTauri()) return;
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("resume_download", { id }).catch(() => undefined);
  }

  async remove(id: string): Promise<void> {
    if (!isTauri()) return;
    const { invoke } = await import("@tauri-apps/api/core");
    await invoke("remove_download", { id }).catch(() => undefined);
  }

  dispose(): void {
    this.unlisten?.();
    this.unlisten = null;
  }
}

export const bridge = new Bridge();
