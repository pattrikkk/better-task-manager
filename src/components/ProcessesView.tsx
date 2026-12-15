import { useCallback, useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import { limitText, procKey, useApp } from "../actions";
import { bytes, pct, rate } from "../format";
import type { ProcessRow, Snapshot } from "../types";
import { Chevron, LeafIcon, LimitIcon, LockIcon, PauseIcon, ProcIcon, SearchIcon } from "./Icons";
import { ProcessPanel } from "./ProcessPanel";
import { useRowKeys, VirtualTable, type Column, type SortState } from "./VirtualTable";

const MB = 1024 ** 2;
type Section = "apps" | "background" | "windows";
const SECTION_LABEL: Record<Section, string> = { apps: "Apps", background: "Background processes", windows: "Windows processes" };

interface Group {
  kind: "group";
  key: string;
  section: Section;
  label: string;
  procs: ProcessRow[];
  cpu: number;
  memory: number;
  diskPerSec: number;
  gpu: number | null;
  exe: string | null;
  protected: boolean;
}
interface Child { kind: "child"; key: string; p: ProcessRow }
interface Heading { kind: "heading"; key: string; section: Section; count: number }
type Row = Group | Child | Heading;

/** Cell tint scaled to a "busy" reference, like Task Manager's heat columns. */
function heat(v: number, ref: number): React.CSSProperties | undefined {
  const a = Math.min(v / ref, 1);
  return a > 0.02 ? { backgroundColor: `rgb(var(--accent-rgb) / ${(0.06 + a * 0.3).toFixed(3)})` } : undefined;
}

/** Parents whose children are separate programs, not parts of one app. */
const TREE_BARRIERS = new Set([
  "explorer.exe", "svchost.exe", "services.exe", "wininit.exe", "winlogon.exe", "userinit.exe",
  "sihost.exe", "runtimebroker.exe", "dllhost.exe", "taskhostw.exe", "system", "smss.exe", "csrss.exe",
]);

/**
 * Like Windows Task Manager: a process without a window of its own belongs to
 * the nearest ancestor that is an app (WebView2, helpers and crash handlers
 * show under the app that started them). Returns that ancestor's exe name.
 */
function appRoots(procs: ProcessRow[], apps: Set<string>): Map<number, string> {
  const byPid = new Map(procs.map((p) => [p.pid, p]));
  const roots = new Map<number, string>();
  for (const p of procs) {
    const own = p.name.toLowerCase();
    if (apps.has(own)) continue; // an app is its own group
    let cur = p;
    for (let depth = 0; depth < 16 && cur.parentPid != null; depth++) {
      const parent = byPid.get(cur.parentPid);
      // A parent that started after its "child" is a recycled PID, not the parent.
      if (!parent || parent.startTime > cur.startTime) break;
      const name = parent.name.toLowerCase();
      if (TREE_BARRIERS.has(name)) break;
      if (apps.has(name)) {
        roots.set(p.pid, name);
        break;
      }
      cur = parent;
    }
  }
  return roots;
}

function sectionOf(p: ProcessRow, apps: Set<string>): Section {
  if (apps.has(p.name.toLowerCase())) return "apps";
  const exe = p.exe?.toLowerCase() ?? "";
  if (p.protected || p.session === 0 || exe.startsWith("c:\\windows\\") || (!p.exe && p.user === null)) return "windows";
  return "background";
}

interface Props {
  snapshot: Snapshot;
  focusPid?: number | null;
}

export function ProcessesView({ snapshot }: Props) {
  const ctx = useApp();
  const [query, setQuery] = useState("");
  const q = useDeferredValue(query).trim().toLowerCase();
  const [sort, setSort] = useState<SortState>({ key: "name", desc: false });
  const [grouped, setGrouped] = useState(true);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [selected, setSelected] = useState<string | null>(null);
  const [panelFor, setPanelFor] = useState<{ pid: number; startTime: number } | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  // While the pointer is over the list, keep the order fixed so a row does
  // not move out from under a click; values keep updating.
  const [hovering, setHovering] = useState(false);
  const order = useRef<Map<string, number>>(new Map());
  const hasGpu = snapshot.gpu !== null;

  const rows = useMemo<Row[]>(() => {
    const procs = q
      ? snapshot.processes.filter(
          (p) => p.name.toLowerCase().includes(q) || String(p.pid).startsWith(q) || p.windowTitle?.toLowerCase().includes(q),
        )
      : snapshot.processes;
    const apps = new Set(snapshot.processes.filter((p) => p.windowTitle).map((p) => p.name.toLowerCase()));
    // explorer.exe has windows too, but never collects other programs (see TREE_BARRIERS).
    const parentApps = new Set([...apps].filter((n) => !TREE_BARRIERS.has(n)));
    const roots = grouped ? appRoots(snapshot.processes, parentApps) : new Map<number, string>();
    const map = new Map<string, Group>();
    for (const p of procs) {
      const root = roots.get(p.pid);
      const section = grouped ? (root ? "apps" : sectionOf(p, apps)) : "apps";
      const groupName = root ?? p.name.toLowerCase();
      const key = `g:${section}:${groupName}`;
      let g = map.get(key);
      if (!g) {
        g = { kind: "group", key, section, label: p.name, procs: [], cpu: 0, memory: 0, diskPerSec: 0, gpu: null, exe: null, protected: true };
        map.set(key, g);
      }
      // The group shows the app's own name and icon, not a helper's.
      if (p.name.toLowerCase() === groupName) {
        g.exe ??= p.exe;
        if (!p.windowTitle && g.label !== p.name && !g.procs.some((x) => x.windowTitle)) g.label = p.name;
      } else if (!g.procs.length) {
        g.label = groupName;
      }
      g.procs.push(p);
      g.cpu += p.cpu;
      g.memory += p.memory;
      g.diskPerSec += p.diskPerSec;
      if (p.gpu !== null) g.gpu = Math.max(g.gpu ?? 0, p.gpu);
      g.protected &&= p.protected;
      if (p.windowTitle) g.label = p.windowTitle;
    }
    const groups = [...map.values()];
    for (const g of groups) g.exe ??= g.procs[0]?.exe ?? null;
    for (const g of groups) g.procs.sort((a, b) => (a.windowTitle ? -1 : 0) - (b.windowTitle ? -1 : 0) || b.memory - a.memory);
    const dir = sort.desc ? -1 : 1;
    const val = (g: Group): number | string =>
      sort.key === "name" ? g.label.toLowerCase() : sort.key === "pid" ? g.procs[0].pid : sort.key === "gpu" ? g.gpu ?? 0 : (g[sort.key as "cpu"] as number);
    groups.sort((a, b) => {
      const av = val(a), bv = val(b);
      const c = typeof av === "string" ? av.localeCompare(bv as string) : (av as number) - (bv as number);
      return c * dir || a.key.localeCompare(b.key);
    });
    if (hovering && order.current.size) {
      const pos = (g: Group) => order.current.get(g.key) ?? Infinity;
      groups.sort((a, b) => pos(a) - pos(b));
    } else {
      order.current = new Map(groups.map((g, i) => [g.key, i]));
    }
    const out: Row[] = [];
    const sections: Section[] = grouped ? ["apps", "background", "windows"] : ["apps"];
    for (const s of sections) {
      const list = groups.filter((g) => g.section === s);
      if (!list.length) continue;
      if (grouped) out.push({ kind: "heading", key: `h:${s}`, section: s, count: list.length });
      for (const g of list) {
        out.push(g);
        if (g.procs.length > 1 && (expanded.has(g.key) || q)) {
          for (const p of g.procs) out.push({ kind: "child", key: `p:${procKey(p)}`, p });
        }
      }
    }
    return out;
  }, [snapshot.processes, q, sort, grouped, expanded, hovering]);

  const toggle = (key: string) =>
    setExpanded((s) => {
      const n = new Set(s);
      if (n.has(key)) n.delete(key);
      else n.add(key);
      return n;
    });

  const procsOf = (r: Row): ProcessRow[] => (r.kind === "group" ? r.procs : r.kind === "child" ? [r.p] : []);
  const labelOf = (r: Row) => (r.kind === "group" ? r.label : r.kind === "child" ? r.p.name : "");

  const select = useCallback((r: Row) => {
    if (r.kind === "heading") return;
    setSelected(r.key);
    const p = r.kind === "group" ? r.procs[0] : r.p;
    setPanelFor((cur) => (cur ? { pid: p.pid, startTime: p.startTime } : cur));
  }, []);
  useRowKeys(rows, (r) => r.key, selected, select, (r) => r.kind === "heading");

  const selRow = rows.find((r) => r.key === selected);
  // Keyboard: Ctrl+F search, Delete end task, Enter details, Right/Left expand, context-menu key.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        searchRef.current?.focus();
        return;
      }
      if (document.activeElement?.tagName === "INPUT" || document.querySelector(".scrim, .menu") || !selRow) return;
      const procs = procsOf(selRow);
      if (e.key === "Delete" && procs.some((p) => !p.protected)) {
        const el = document.querySelector(`[aria-selected="true"]`);
        const r = el?.getBoundingClientRect();
        ctx.showProcessMenu(procs, r ? r.left + 40 : 200, r ? r.bottom : 200, labelOf(selRow));
      } else if (e.key === "Enter") {
        setPanelFor({ pid: procs[0].pid, startTime: procs[0].startTime });
      } else if (e.key === "ArrowRight" && selRow.kind === "group" && selRow.procs.length > 1 && !expanded.has(selRow.key)) {
        toggle(selRow.key);
      } else if (e.key === "ArrowLeft" && selRow.kind === "group" && expanded.has(selRow.key)) {
        toggle(selRow.key);
      } else if (e.key === "ContextMenu" || (e.shiftKey && e.key === "F10")) {
        e.preventDefault();
        const r = document.querySelector(`[aria-selected="true"]`)?.getBoundingClientRect();
        ctx.showProcessMenu(procs, r ? r.left + 40 : 200, r ? r.bottom : 200, labelOf(selRow));
      } else if (e.key === "Escape") {
        setSelected(null);
        setPanelFor(null);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selRow, expanded, ctx]);

  const totalMemPct = (snapshot.memory.used / snapshot.memory.total) * 100;
  const status = (procs: ProcessRow[]) => {
    const keys = procs.map(procKey);
    const susp = keys.some((k) => ctx.marks.suspended.has(k));
    const eff = keys.some((k) => ctx.marks.efficiency.has(k));
    const lim = ctx.limits[procs[0].name.toLowerCase()];
    return (
      <span className="status-icons">
        {susp && <span title="Suspended"><PauseIcon className="st-ico" /></span>}
        {eff && <span title="Efficiency mode"><LeafIcon className="st-ico eco" /></span>}
        {lim && <span title={`Network limited: ${limitText(lim)}`}><LimitIcon className="st-ico lim" /></span>}
        {susp ? "Suspended" : eff ? "Efficiency" : ""}
      </span>
    );
  };

  const columns: Column<Row>[] = [
    {
      key: "name",
      label: "Name",
      render: (r) => {
        if (r.kind === "heading") return null;
        const child = r.kind === "child";
        const procs = procsOf(r);
        const multi = r.kind === "group" && r.procs.length > 1;
        return (
          <div className="name-cell" style={{ paddingLeft: child ? 36 : 0 }}>
            {r.kind === "group" &&
              (multi ? (
                <button
                  className="expander"
                  aria-label={expanded.has(r.key) ? `Collapse ${r.label}` : `Expand ${r.label}`}
                  aria-expanded={expanded.has(r.key)}
                  onClick={(e) => {
                    e.stopPropagation();
                    toggle(r.key);
                  }}
                >
                  <Chevron open={expanded.has(r.key) || !!q} />
                </button>
              ) : (
                <span className="expander-gap" />
              ))}
            <ProcIcon name={procs[0].name} exe={procs[0].exe} />
            <span className="nm" title={child ? `${r.p.name}${r.p.windowTitle ? ` — ${r.p.windowTitle}` : ""}` : r.label}>
              {child ? r.p.windowTitle ?? r.p.name : r.label}
              {multi && <span className="faint num"> ({r.procs.length})</span>}
            </span>
            {procs.every((p) => p.protected) && <LockIcon className="lock" />}
          </div>
        );
      },
    },
    { key: "status", label: "Status", width: 116, align: "left", sortable: false, render: (r) => (r.kind === "heading" ? null : status(procsOf(r))) },
    { key: "pid", label: "PID", width: 70, render: (r) => (r.kind === "child" ? r.p.pid : r.kind === "group" && r.procs.length === 1 ? r.procs[0].pid : ""), cellStyle: () => ({ color: "var(--text-2)" }) },
    {
      key: "cpu", label: "CPU", total: pct(snapshot.cpu.usage), width: 76,
      render: (r) => (r.kind === "heading" ? null : pct(r.kind === "group" ? r.cpu : r.p.cpu, 1)),
      cellStyle: (r) => (r.kind === "heading" ? undefined : heat(r.kind === "group" ? r.cpu : r.p.cpu, 25)),
    },
    {
      key: "memory", label: "Memory", total: pct(totalMemPct), width: 96,
      render: (r) => (r.kind === "heading" ? null : bytes(r.kind === "group" ? r.memory : r.p.memory)),
      cellStyle: (r) => (r.kind === "heading" ? undefined : heat(r.kind === "group" ? r.memory : r.p.memory, 1024 * MB)),
    },
    {
      key: "diskPerSec", label: "Disk", total: rate(snapshot.diskIo.readPerSec + snapshot.diskIo.writePerSec), width: 96,
      render: (r) => (r.kind === "heading" ? null : rate(r.kind === "group" ? r.diskPerSec : r.p.diskPerSec)),
      cellStyle: (r) => (r.kind === "heading" ? undefined : heat(r.kind === "group" ? r.diskPerSec : r.p.diskPerSec, 10 * MB)),
    },
    ...(hasGpu
      ? [{
          key: "gpu", label: "GPU", total: pct(snapshot.gpu!.usage), width: 70,
          render: (r: Row) => (r.kind === "heading" ? null : pct((r.kind === "group" ? r.gpu : r.p.gpu) ?? 0, 1)),
          cellStyle: (r: Row) => (r.kind === "heading" ? undefined : heat((r.kind === "group" ? r.gpu : r.p.gpu) ?? 0, 50)),
        } as Column<Row>]
      : []),
  ];

  const onSort = (key: string) => setSort((s) => (s.key === key ? { key, desc: !s.desc } : { key, desc: key !== "name" && key !== "pid" }));
  const panelRow = panelFor ? snapshot.processes.find((p) => p.pid === panelFor.pid && p.startTime === panelFor.startTime) ?? null : null;
  const counts = { apps: 0, background: 0, windows: 0 };
  rows.forEach((r) => r.kind === "heading" && (counts[r.section] = r.count));

  return (
    <>
      <header className="page-header" data-tauri-drag-region>
        <h1>Processes</h1>
        <span className="muted num">{snapshot.processes.length} running</span>
        <span className="spacer" />
        <label className="toggle-inline">
          <input type="checkbox" checked={grouped} onChange={(e) => setGrouped(e.target.checked)} />
          Group by type
        </label>
        <label className="search">
          <SearchIcon />
          <input
            ref={searchRef}
            type="search"
            placeholder="Search name, window or PID"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            aria-label="Search processes"
          />
        </label>
      </header>
      <div className="processes" style={{ gridTemplateColumns: panelFor ? "1fr auto" : "1fr" }}>
        <div className="table-card">
          <VirtualTable<Row>
            label="Processes"
            columns={columns}
            rows={rows}
            rowKey={(r) => r.key}
            selected={selected}
            onSelect={select}
            onActivate={(r) => {
              const p = procsOf(r)[0];
              if (p) setPanelFor({ pid: p.pid, startTime: p.startTime });
            }}
            onContext={(r, x, y) => r.kind !== "heading" && ctx.showProcessMenu(procsOf(r), x, y, labelOf(r))}
            isHeading={(r) => r.kind === "heading"}
            renderHeading={(r) => r.kind === "heading" && (
              <span className="section-head">{SECTION_LABEL[r.section]} <span className="faint num">({r.count})</span></span>
            )}
            rowClass={(r) => (r.kind === "child" ? "child" : undefined)}
            sort={sort}
            onSort={onSort}
            onHover={setHovering}
            empty={<>No processes match “{query}”.</>}
          />
        </div>
        {panelFor && (
          <ProcessPanel
            key={procKey(panelFor)}
            selection={panelFor}
            row={panelRow}
            onClose={() => setPanelFor(null)}
          />
        )}
      </div>
    </>
  );
}
