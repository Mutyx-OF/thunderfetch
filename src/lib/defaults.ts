import type { AppSettings } from "./types";

/** Settings used before the engine reports its own values. */
export const defaultSettings: AppSettings = {
  maxConnections: 32,
  bandwidthLimitMbps: null,
  downloadDirectory: "~/Downloads/Turbofetch",
  verifyChecksums: true,
  categoryFolders: true,
};
