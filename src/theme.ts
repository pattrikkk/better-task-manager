// Applies Windows' light/dark mode and accent color to the page. Rust reads them
// from the system; this only turns them into CSS variables.
import { backend } from "./backend";
import type { SystemTheme } from "./types";

function rgb(hex: string): [number, number, number] {
  const n = parseInt(hex.slice(1), 16);
  return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
}

/** Relative luminance, to pick readable text on an accent fill. */
function luminance([r, g, b]: [number, number, number]) {
  const c = (v: number) => {
    const s = v / 255;
    return s <= 0.03928 ? s / 12.92 : ((s + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * c(r) + 0.7152 * c(g) + 0.0722 * c(b);
}

let switchTimer: number | undefined;

export function applyTheme(t: SystemTheme) {
  const root = document.documentElement;
  const mode = t.dark ? "dark" : "light";
  if (root.dataset.theme && root.dataset.theme !== mode) {
    // Cross-fade colors for one moment while Windows switches light/dark.
    root.classList.add("theme-switching");
    window.clearTimeout(switchTimer);
    switchTimer = window.setTimeout(() => root.classList.remove("theme-switching"), 260);
  }
  const [r, g, b] = rgb(t.accent);
  root.dataset.theme = mode;
  root.style.setProperty("--accent", t.accent);
  root.style.setProperty("--accent-rgb", `${r} ${g} ${b}`);
  root.style.setProperty("--on-accent", luminance([r, g, b]) > 0.4 ? "#000" : "#fff");
}

/** Read the theme once before first paint, then follow changes. */
export async function followSystemTheme() {
  const be = await backend();
  try {
    applyTheme(await be.getSystemTheme());
  } catch {
    /* keep the stylesheet defaults */
  }
  await be.onTheme(applyTheme);
}
