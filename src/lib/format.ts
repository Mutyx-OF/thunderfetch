/** Formatting helpers. All numeric output uses the mono face in the UI. */

const UNITS = ["B", "KB", "MB", "GB", "TB"] as const;

/** 421.6 MB/s style. */
export function speed(bytesPerSecond: number, digits = 1): string {
  if (!Number.isFinite(bytesPerSecond) || bytesPerSecond <= 0) return "0 B/s";
  const { value, unit } = scale(bytesPerSecond);
  return `${value.toFixed(digits)} ${unit}/s`;
}

/** 4.80 GB style. */
export function size(bytes: number, digits = 2): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const { value, unit } = scale(bytes);
  return `${value.toFixed(digits)} ${unit}`;
}

function scale(bytes: number): { value: number; unit: string } {
  const exp = Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), UNITS.length - 1);
  return { value: bytes / 1024 ** exp, unit: UNITS[exp] };
}

/** 1,214.2 MB/s (9.71 Gbps) style aggregate readout. */
export function aggregate(bytesPerSecond: number): string {
  const mbps = bytesPerSecond / 1024 / 1024;
  const gbps = (bytesPerSecond * 8) / 1e9;
  const mb = mbps.toLocaleString("en-US", {
    minimumFractionDigits: 1,
    maximumFractionDigits: 1,
  });
  return `${mb} MB/s (${gbps.toFixed(2)} Gbps)`;
}

export function gbps(bytesPerSecond: number): string {
  return ((bytesPerSecond * 8) / 1e9).toFixed(2);
}

export function eta(seconds: number | null): string {
  if (seconds === null || !Number.isFinite(seconds) || seconds < 0) return "—";
  if (seconds < 60) return `${seconds.toFixed(1)}s`;
  const m = Math.floor(seconds / 60);
  const s = Math.round(seconds % 60);
  if (m < 60) return `${m}m ${s.toString().padStart(2, "0")}s`;
  const h = Math.floor(m / 60);
  return `${h}h ${(m % 60).toString().padStart(2, "0")}m`;
}

export function percent(done: number, total: number): number {
  if (total <= 0) return 0;
  return Math.min(100, (done / total) * 100);
}

export function bytes(value: number): string {
  return value.toLocaleString("en-US");
}
