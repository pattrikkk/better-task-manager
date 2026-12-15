// Process commands shared by the context menu, the details panel and the
// Details page. All checks that matter happen again in Rust.
import { createContext, useContext } from "react";
import { errorText, type Backend } from "./backend";
import { rate } from "./format";
import type { LimitStatus, Priority, ProcessFlags, ProcessRow } from "./types";
import type { MenuItem } from "./components/ContextMenu";
import { LeafIcon, LimitIcon, PauseIcon } from "./components/Icons";

export interface ConfirmOptions {
  title: string;
  body: string;
  confirmLabel: string;
  danger?: boolean;
  run: () => Promise<void>;
}

export interface AppCtx {
  api: Backend;
  toast: (text: string, error?: boolean) => void;
  confirm: (o: ConfirmOptions) => void;
  openLimit: (app: string) => void;
  goToDetails: (pid: number) => void;
  showProcessMenu: (rows: ProcessRow[], x: number, y: number, label?: string) => void;
  limits: Record<string, LimitStatus>;
  /** Suspended / efficiency state set from this app, keyed "pid-start". */
  marks: { suspended: Set<string>; efficiency: Set<string> };
  setMark: (kind: "suspended" | "efficiency", key: string, on: boolean) => void;
}

export const Ctx = createContext<AppCtx | null>(null);
export const useApp = () => {
  const c = useContext(Ctx);
  if (!c) throw new Error("App context missing");
  return c;
};

export const procKey = (p: { pid: number; startTime: number }) => `${p.pid}-${p.startTime}`;

export const PRIORITIES: { id: Priority; label: string }[] = [
  { id: "realtime", label: "Realtime" },
  { id: "high", label: "High" },
  { id: "aboveNormal", label: "Above normal" },
  { id: "normal", label: "Normal" },
  { id: "belowNormal", label: "Below normal" },
  { id: "low", label: "Low" },
];

export function limitText(l: LimitStatus | undefined): string | undefined {
  if (!l) return undefined;
  const parts = [];
  if (l.limit.down) parts.push(`↓ ${rate(l.limit.down)}`);
  if (l.limit.up) parts.push(`↑ ${rate(l.limit.up)}`);
  return parts.join("  ");
}

async function each(rows: ProcessRow[], f: (p: ProcessRow) => Promise<unknown>) {
  const errors: string[] = [];
  let ok = 0;
  for (const p of rows) {
    try {
      await f(p);
      ok++;
    } catch (e) {
      errors.push(errorText(e));
    }
  }
  if (ok === 0 && errors.length) throw errors[0];
  return { ok, failed: errors.length };
}

/** Menu for one process, or for every instance of an app (rows.length > 1). */
export function processMenu(ctx: AppCtx, rows: ProcessRow[], flags: ProcessFlags | null, label: string): MenuItem[] {
  const { api, toast, confirm } = ctx;
  const primary = rows[0];
  const many = rows.length > 1;
  const killable = rows.filter((r) => !r.protected);
  const allProtected = killable.length === 0;
  const app = primary.name.toLowerCase();
  const suspended = flags?.suspended || ctx.marks.suspended.has(procKey(primary));
  const efficiency = flags?.efficiency || ctx.marks.efficiency.has(procKey(primary));
  const run = (what: string, f: (p: ProcessRow) => Promise<unknown>, after?: () => void) => async () => {
    try {
      const r = await each(killable, f);
      after?.();
      toast(r.failed ? `${what}: ${r.ok} done, ${r.failed} refused by Windows` : `${what}: ${label}`);
    } catch (e) {
      toast(errorText(e), true);
    }
  };
  const lim = ctx.limits[app];

  return [
    {
      label: many ? `End task (${rows.length} processes)` : "End task",
      danger: true,
      disabled: allProtected,
      hint: "Del",
      onSelect: () =>
        confirm({
          title: `End ${label}?`,
          body: many
            ? `${killable.length} processes will stop immediately. Unsaved work in them will be lost.`
            : `Process ${primary.pid} will stop immediately. Unsaved work in it will be lost.`,
          confirmLabel: "End task",
          danger: true,
          run: run("Ended", (p) => api.endProcess(p.pid, p.startTime)),
        }),
    },
    {
      label: "End process tree",
      disabled: allProtected || many,
      onSelect: () =>
        confirm({
          title: `End ${label} and everything it started?`,
          body: "The process and all of its child processes will stop immediately. Protected Windows processes are skipped.",
          confirmLabel: "End process tree",
          danger: true,
          run: async () => {
            try {
              const n = await api.endProcessTree(primary.pid, primary.startTime);
              toast(`Ended ${n} process${n === 1 ? "" : "es"}`);
            } catch (e) {
              toast(errorText(e), true);
            }
          },
        }),
    },
    { label: "", separator: true },
    {
      label: "Set priority",
      disabled: allProtected,
      submenu: PRIORITIES.map((p) => ({
        label: p.label,
        checked: flags?.priority === p.id,
        onSelect: () => {
          const apply = run(`Priority ${p.label}`, (x) => api.setPriority(x.pid, x.startTime, p.id));
          if (p.id === "realtime")
            confirm({
              title: "Set realtime priority?",
              body: "A realtime process can starve Windows itself of CPU time, making the mouse and keyboard stop responding. Use High unless you are sure.",
              confirmLabel: "Set realtime",
              danger: true,
              run: apply,
            });
          else apply();
        },
      })),
    },
    {
      label: "Efficiency mode",
      icon: <LeafIcon className="menu-ico" />,
      checked: efficiency,
      disabled: allProtected,
      onSelect: run(efficiency ? "Efficiency mode off" : "Efficiency mode on", (p) => api.setEfficiency(p.pid, p.startTime, !efficiency), () =>
        rows.forEach((p) => ctx.setMark("efficiency", procKey(p), !efficiency)),
      ),
    },
    {
      label: suspended ? "Resume" : "Suspend",
      icon: <PauseIcon className="menu-ico" />,
      disabled: allProtected,
      onSelect: () => {
        const apply = run(suspended ? "Resumed" : "Suspended", (p) => api.setSuspended(p.pid, p.startTime, !suspended), () =>
          rows.forEach((p) => ctx.setMark("suspended", procKey(p), !suspended)),
        );
        if (suspended) return apply();
        confirm({
          title: `Suspend ${label}?`,
          body: "The app freezes until you resume it from this menu. Windows may show it as not responding.",
          confirmLabel: "Suspend",
          run: apply,
        });
      },
    },
    {
      label: lim ? "Change network limit…" : "Limit network speed…",
      icon: <LimitIcon className="menu-ico" />,
      hint: limitText(lim),
      onSelect: () => ctx.openLimit(primary.name),
    },
    { label: "", separator: true },
    { label: "Open file location", disabled: !primary.exe, onSelect: () => primary.exe && api.openFileLocation(primary.exe).catch((e) => toast(errorText(e), true)) },
    { label: "Search online", onSelect: () => api.searchOnline(primary.name).catch((e) => toast(errorText(e), true)) },
    { label: "Properties", disabled: !primary.exe, onSelect: () => primary.exe && api.showProperties(primary.exe).catch((e) => toast(errorText(e), true)) },
    { label: "Go to details", onSelect: () => ctx.goToDetails(primary.pid) },
  ];
}
