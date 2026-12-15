// Executable icons, fetched from Rust in batches and cached for the session.
import { useSyncExternalStore } from "react";
import { backend } from "./backend";

const cache = new Map<string, string | null>();
const wanted = new Set<string>();
const subs = new Set<() => void>();
let version = 0;
let scheduled = false;
let fallback: string | null | undefined;

function flush() {
  scheduled = false;
  const batch = [...wanted].filter((p) => !cache.has(p));
  wanted.clear();
  if (!batch.length) return;
  batch.forEach((p) => cache.set(p, null)); // in flight
  backend()
    .then(async (b) => {
      if (fallback === undefined) fallback = await b.getDefaultIcon().catch(() => null);
      return b.getIcons(batch);
    })
    .then((icons) => {
      for (const p of batch) cache.set(p, icons[p] ?? fallback ?? null);
      version++;
      subs.forEach((s) => s());
    })
    .catch(() => {});
}

function request(path: string) {
  if (cache.has(path)) return;
  wanted.add(path);
  if (!scheduled) {
    scheduled = true;
    setTimeout(flush, 30);
  }
}

const subscribe = (cb: () => void) => {
  subs.add(cb);
  return () => subs.delete(cb);
};

export function useIcon(path: string | null): string | null {
  useSyncExternalStore(subscribe, () => version);
  if (!path) return fallback ?? null;
  request(path);
  return cache.get(path) ?? null;
}
