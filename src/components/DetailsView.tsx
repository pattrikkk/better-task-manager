import { useDeferredValue, useEffect, useMemo, useRef, useState } from "react";
import { procKey, useApp } from "../actions";
import { bytes, pct, rate } from "../format";
import type { ProcessRow, Snapshot } from "../types";
import { LockIcon, ProcIcon, SearchIcon } from "./Icons";
import { useRowKeys, VirtualTable, type Column, type SortState } from "./VirtualTable";

/** Flat list of every process, like the classic Details tab. */
export function DetailsView({ snapshot, focusPid }: { snapshot: Snapshot; focusPid: number | null }) {
  const ctx = useApp();
  const [query, setQuery] = useState("");
  const q = useDeferredValue(query).trim().toLowerCase();
  const [sort, setSort] = useState<SortState>({ key: "name", desc: false });
  const [selected, setSelected] = useState<string | null>(null);
  const [hovering, setHovering] = useState(false);
  const order = useRef<Map<string, number>>(new Map());

  useEffect(() => {
    if (focusPid === null) return;
    const p = snapshot.processes.find((x) => x.pid === focusPid);
    if (p) setSelected(procKey(p));
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [focusPid]);

  const rows = useMemo(() => {
    const list = q
      ? snapshot.processes.filter((p) => p.name.toLowerCase().includes(q) || String(p.pid).startsWith(q) || p.user?.toLowerCase().includes(q))
      : snapshot.processes.slice();
    const dir = sort.desc ? -1 : 1;
    const k = sort.key as keyof ProcessRow;
    list.sort((a, b) => {
      const av = a[k] ?? "", bv = b[k] ?? "";
      const c = typeof av === "string" ? av.localeCompare(String(bv), undefined, { sensitivity: "base" }) : (av as number) - (bv as number);
      return c * dir || a.pid - b.pid;
    });
    if (hovering && order.current.size) {
      const pos = (p: ProcessRow) => order.current.get(procKey(p)) ?? Infinity;
      list.sort((a, b) => pos(a) - pos(b));
    } else order.current = new Map(list.map((p, i) => [procKey(p), i]));
    return list;
  }, [snapshot.processes, q, sort, hovering]);

  useRowKeys(rows, procKey, selected, (r) => setSelected(procKey(r)));
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (document.activeElement?.tagName === "INPUT" || document.querySelector(".scrim, .menu")) return;
      const p = rows.find((r) => procKey(r) === selected);
      if (!p) return;
      if (e.key === "Delete" || e.key === "ContextMenu" || (e.shiftKey && e.key === "F10")) {
        e.preventDefault();
        const r = document.querySelector(`[aria-selected="true"]`)?.getBoundingClientRect();
        ctx.showProcessMenu([p], r ? r.left + 40 : 200, r ? r.bottom : 200);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [rows, selected, ctx]);

  const status = (p: ProcessRow) =>
    ctx.marks.suspended.has(procKey(p)) ? "Suspended" : ctx.marks.efficiency.has(procKey(p)) ? "Efficiency" : "Running";
  const columns: Column<ProcessRow>[] = [
    {
      key: "name", label: "Name",
      render: (p) => (
        <div className="name-cell">
          <ProcIcon name={p.name} exe={p.exe} />
          <span className="nm" title={p.exe ?? p.name}>{p.name}</span>
          {p.protected && <LockIcon className="lock" />}
        </div>
      ),
    },
    { key: "pid", label: "PID", width: 70, render: (p) => p.pid },
    { key: "status", label: "Status", width: 92, align: "left", sortable: false, render: status },
    { key: "user", label: "User name", width: 130, align: "left", render: (p) => <span className="nm">{p.user ?? "—"}</span> },
    { key: "session", label: "Session", width: 72, render: (p) => p.session ?? "—" },
    { key: "cpu", label: "CPU", width: 70, total: pct(snapshot.cpu.usage), render: (p) => pct(p.cpu, 1) },
    { key: "memory", label: "Memory", width: 92, render: (p) => bytes(p.memory) },
    { key: "diskPerSec", label: "Disk", width: 90, render: (p) => rate(p.diskPerSec) },
    ...(snapshot.gpu ? [{ key: "gpu", label: "GPU", width: 64, render: (p: ProcessRow) => pct(p.gpu ?? 0, 1) }] : []),
    { key: "exe", label: "Image path", width: 280, align: "left", render: (p) => <span className="nm faint" title={p.exe ?? ""}>{p.exe ?? "—"}</span> },
  ];

  return (
    <>
      <header className="page-header" data-tauri-drag-region>
        <h1>Details</h1>
        <span className="muted num">{snapshot.processes.length} processes</span>
        <span className="spacer" />
        <label className="search">
          <SearchIcon />
          <input type="search" placeholder="Search name, PID or user" value={query} onChange={(e) => setQuery(e.target.value)} aria-label="Search processes" />
        </label>
      </header>
      <div className="page-body">
        <div className="table-card">
          <VirtualTable<ProcessRow>
            label="All processes"
            columns={columns}
            rows={rows}
            rowKey={procKey}
            selected={selected}
            onSelect={(p) => setSelected(procKey(p))}
            onContext={(p, x, y) => ctx.showProcessMenu([p], x, y)}
            sort={sort}
            onSort={(key) => setSort((s) => (s.key === key ? { key, desc: !s.desc } : { key, desc: ["cpu", "memory", "diskPerSec", "gpu"].includes(key) }))}
            onHover={setHovering}
            empty={<>No processes match “{query}”.</>}
          />
        </div>
      </div>
    </>
  );
}
