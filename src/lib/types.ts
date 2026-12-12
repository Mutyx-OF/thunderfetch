/**
 * Shared IPC types. These mirror the Rust structs in
 * `crates/engine/src/telemetry.rs` and `src-tauri/src/commands.rs`.
 */

export type DownloadStatus =
  | "queued"
  | "downloading"
  | "paused"
  | "completed"
  | "error";

export type FileCategory = "video" | "iso" | "archive" | "software" | "other";

/** One worker's in-flight byte range, as rendered by the segmented bar. */
export interface Segment {
  /** Absolute byte offset where this segment starts. */
  start: number;
  /** Absolute byte offset where this segment ends (exclusive). */
  end: number;
  /** Bytes already written for this segment. */
  written: number;
  /** Extra segments came from work-stealing rather than initial allocation. */
  stolen: boolean;
  /** Worker id currently bound to this segment. */
  worker: number;
}

export interface Download {
  id: string;
  filename: string;
  url: string;
  category: FileCategory;
  status: DownloadStatus;
  /** Total bytes, or 0 when the server did not send Content-Length. */
  total: number;
  /** Bytes committed to disk so far. */
  downloaded: number;
  /** Instantaneous aggregate speed in bytes per second. */
  speed: number;
  /** Estimated seconds remaining. */
  eta: number | null;
  protocol: "HTTP/3 QUIC" | "HTTP/2" | "HTTP/1.1" | "BitTorrent";
  connections: number;
  segments: Segment[];
  /** Connected peers, for torrents only. */
  peers?: number;
  /** Peers that already hold the whole torrent. */
  seeders?: number;
  /** Bytes sent back to the swarm. */
  uploaded?: number;
  /** Upload rate in bytes per second. */
  uploadSpeed?: number;
  /** Uploaded divided by downloaded. */
  ratio?: number;
  /** True while the finished torrent serves other peers. */
  seeding?: boolean;
  /** Checksum state after completion. */
  checksum?: { algorithm: "sha256" | "md5"; value: string; ok: boolean } | null;
  finishedInSeconds?: number;
  completedAt?: number;
  error?: string | null;
}

/** Compact frame pushed at 30 Hz over `tauri::ipc::Channel`. */
export interface TelemetryFrame {
  totalSpeed: number;
  activeWorkers: number;
  maxWorkers: number;
  diskWrite: number;
  ramBytes: number;
  cpuPercent: number;
  connectionsPerFile: number;
  engineStatus: string;
  throttle: string;
  /** Bandwidth history, oldest first. Newest sample is the last element. */
  history: number[];
  downloads: DownloadTelemetry[];
  /** BitTorrent jobs, running on their own engine. */
  torrents: TorrentTelemetry[];
}

/** One file inside a torrent. */
export interface TorrentFile {
  index: number;
  path: string;
  length: number;
}

/** File list shown before a torrent starts. */
export interface TorrentPreview {
  name: string;
  total: number;
  files: TorrentFile[];
}

export interface TorrentTelemetry {
  id: string;
  name: string;
  url: string;
  path: string;
  status: DownloadStatus;
  total: number;
  downloaded: number;
  speed: number;
  eta: number | null;
  peers: number;
  seeders: number;
  uploaded: number;
  uploadSpeed: number;
  ratio: number;
  seeding: boolean;
  error: string | null;
}

export interface DownloadTelemetry {
  id: string;
  filename: string;
  url: string;
  category: FileCategory;
  total: number;
  protocol: Download["protocol"];
  downloaded: number;
  speed: number;
  eta: number | null;
  status: DownloadStatus;
  connections: number;
  segments: Segment[];
}

/** A browser capture that waits for the user to confirm it in the app. */
export interface PendingCapture {
  id: string;
  url: string;
  filename: string;
  quality: string | null;
  folder: string;
}

export interface SidebarCounts {
  all: number;
  downloading: number;
  completed: number;
  paused: number;
  queued: number;
}

export interface AppSettings {
  maxConnections: number;
  bandwidthLimitMbps: number | null;
  downloadDirectory: string;
  verifyChecksums: boolean;
  categoryFolders: boolean;
}
