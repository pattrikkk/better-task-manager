import { useCallback, useDeferredValue, useEffect, useState } from "react";
import { errorText } from "../backend";
import { useApp } from "../actions";
import type { Service } from "../types";
import type { MenuItem } from "./ContextMenu";
import { SearchIcon } from "./Icons";
import { useRowKeys, VirtualTable, type Column, type SortState } from "./VirtualTable";

export function ServicesView({ openMenu }: { openMenu: (items: MenuItem[], x: number, y: number, label: string) => void }) {
  const { api, toast, confirm, goToDetails } = useApp();
  const [list, setList] = useState<Service[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const q = useDeferredValue(query).trim().toLowerCase();
  const [sort, setSort] = useState<SortState>({ key: "name", desc: false });
  const [selected, setSelected] = useState<string | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  const load = useCallback(() => {
    api.listServices().then((l) => (setList(l), setError(null))).catch((e) => setError(errorText(e)));
  }, [api]);
  useEffect(() => {
    load();
    const t = setInterval(load, 5000);
    return () => clearInterval(t);
  }, [load]);

  const act = async (s: Service, action: "start" | "stop" | "restart") => {
    const go = async () => {
      setBusy(s.name);
      try {
        await api.serviceAction(s.name, action);
        toast(`${s.displayName}: ${action === "start" ? "started" : action === "stop" ? "stopped" : "restarted"}`);
      } catch (e) {
        toast(errorText(e), true);
      } finally {
        setBusy(null);
        load();
      }
    };
    if (action === "start") return go();
    confirm({
      title: `${action === "stop" ? "Stop" : "Restart"} ${s.displayName}?`,
      body: "Apps and Windows features that depend on this service may stop working until it runs again.",
      confirmLabel: action === "stop" ? "Stop service" : "Restart service",
      danger: action === "stop",
      run: go,
    });
  };

  const rows = (list ?? [])
    .filter((s) => !q || s.name.toLowerCase().includes(q) || s.displayName.toLowerCase().includes(q) || String(s.pid) === q)
    .sort((a, b) => {
      const k = sort.key as keyof Service;
      const c = typeof a[k] === "number" ? (a[k] as number) - (b[k] as number) : String(a[k]).localeCompare(String(b[k]), undefined, { sensitivity: "base" });
      return sort.desc ? -c : c;
    });
  useRowKeys(rows, (s) => s.name, selected, (s) => setSelected(s.name));
  const sel = rows.find((s) => s.name === selected);
  const running = (s: Service) => s.state === "Running";

  const menu = (s: Service, x: number, y: number) =>
    openMenu(
      [
        { label: "Start", disabled: running(s) || busy !== null, onSelect: () => act(s, "start") },
        { label: "Stop", disabled: !running(s) || busy !== null, onSelect: () => act(s, "stop") },
        { label: "Restart", disabled: !running(s) || busy !== null, onSelect: () => act(s, "restart") },
        { label: "", separator: true },
        { label: "Go to details", disabled: !s.pid, onSelect: () => goToDetails(s.pid) },
        { label: "Search online", onSelect: () => api.searchOnline(`${s.name} service`) },
      ],
      x, y, s.displayName,
    );

  const columns: Column<Service>[] = [
    { key: "name", label: "Name", width: 200, align: "left", render: (s) => <span className="nm">{s.name}</span> },
    { key: "pid", label: "PID", width: 70, render: (s) => (s.pid ? s.pid : "") },
    { key: "displayName", label: "Description", render: (s) => <span className="nm" title={s.displayName}>{s.displayName}</span> },
    {
      key: "state", label: "Status", width: 100, align: "left",
      render: (s) => <span className={running(s) ? "" : "faint"}>{busy === s.name ? "Working…" : s.state}</span>,
    },
    { key: "startType", label: "Startup type", width: 110, align: "left", render: (s) => <span className="faint">{s.startType}</span> },
  ];

  return (
    <>
      <header className="page-header" data-tauri-drag-region>
        <h1>Services</h1>
        <span className="muted num">{list ? `${list.filter(running).length} of ${list.length} running` : ""}</span>
        <span className="spacer" />
        <button className="btn" disabled={!sel || running(sel) || busy !== null} onClick={() => sel && act(sel, "start")}>Start</button>
        <button className="btn" disabled={!sel || !running(sel) || busy !== null} onClick={() => sel && act(sel, "stop")}>Stop</button>
        <button className="btn" disabled={!sel || !running(sel) || busy !== null} onClick={() => sel && act(sel, "restart")}>Restart</button>
        <label className="search">
          <SearchIcon />
          <input type="search" placeholder="Search services" value={query} onChange={(e) => setQuery(e.target.value)} aria-label="Search services" />
        </label>
      </header>
      <div className="page-body">
        {error && <div className="banner error">{error} <button className="link-button" onClick={load}>Retry</button></div>}
        <div className="table-card">
          <VirtualTable<Service>
            label="Services"
            columns={columns}
            rows={rows}
            rowKey={(s) => s.name}
            selected={selected}
            onSelect={(s) => setSelected(s.name)}
            onContext={(s, x, y) => menu(s, x, y)}
            sort={sort}
            onSort={(key) => setSort((s) => ({ key, desc: s.key === key ? !s.desc : false }))}
            empty={list ? <>No services match “{query}”.</> : "Loading…"}
          />
        </div>
      </div>
    </>
  );
}
