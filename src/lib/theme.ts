/**
 * Colour themes.
 *
 * The palette lives in `src/app.css` as `--tf-*` variables, one block per
 * `data-theme` value. This module only stores the chosen id, so the theme
 * survives a restart without a round trip to the engine.
 */

export interface ThemeOption {
  id: string;
  name: string;
  /** Accent colour, shown in the settings swatch. */
  accent: string;
  /** Secondary colour, shown in the settings swatch. */
  mint: string;
}

export const themes: ThemeOption[] = [
  { id: "midnight", name: "Midnight", accent: "#22D3EE", mint: "#10B981" },
  { id: "steel", name: "Steel", accent: "#7DD3FC", mint: "#5EEAD4" },
  { id: "verdant", name: "Verdant", accent: "#34D399", mint: "#22D3EE" },
  { id: "aurora", name: "Aurora", accent: "#A78BFA", mint: "#22D3EE" },
  { id: "ember", name: "Ember", accent: "#FB923C", mint: "#FBBF24" },
  { id: "rosewood", name: "Rosewood", accent: "#FB7185", mint: "#A78BFA" },
];

export const DEFAULT_THEME = "midnight";

const STORAGE_KEY = "turbofetch.theme";

/** The stored theme id, or the default when nothing valid is stored. */
export function loadTheme(): string {
  try {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (saved && themes.some((theme) => theme.id === saved)) return saved;
  } catch {
    // Storage can be blocked; the default theme still applies.
  }
  return DEFAULT_THEME;
}

/** Paint a theme and remember it for the next start. */
export function applyTheme(id: string): void {
  if (typeof document === "undefined") return;
  const known = themes.some((theme) => theme.id === id) ? id : DEFAULT_THEME;
  document.documentElement.dataset.theme = known;
  try {
    localStorage.setItem(STORAGE_KEY, known);
  } catch {
    // Storage can be blocked; the theme still applies for this session.
  }
}
