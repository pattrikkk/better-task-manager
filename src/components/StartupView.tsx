import { useCallback, useEffect, useState } from "react";
import { errorText } from "../backend";
import { useApp } from "../actions";
import type { StartupItem } from "../types";
import type { MenuItem } from "./ContextMenu";
import { ProcIcon } from "./Icons";
import { VirtualTable, type Column, type SortState } from "./VirtualTable";

export function StartupView({ openMenu }: { openMenu: (items: MenuItem[], x: number, y: number, label: string) => void }) {
  const { api, toast } = useApp();
  const [items, setItems] = useState<StartupItem[] | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [selected, setSelected] = useState<string | null>(null);
  const [sort, setSort] = useState<SortState>({ key: "name", desc: false });

  const load = useCallback(() => {
    api.listStartup().then((l) => (setItems(l), setError(null))).catch((e) => setError(errorText(e)));
  }, [api]);
  useEffect(load, [load]);

  const toggle = async (it: StartupItem) => {
    try {
      await api.setStartupEnabled(it.id, !it.enabled);
      toast(`${it.name} ${it.enabled ? "won't" : "will"} start with Windows`);
      load();
    } catch (e) {
      toast(errorText(e), true);
    }
  };
  const menu = (it: StartupItem, x: number, y: number) =>
    openMenu(
      [
        { label: it.enabled ? "Disable" : "Enable", onSelect: () => toggle(it) },
        { label: "", separator: true },
        { label: "Open file location", disabled: !it.path, onSelect: () => it.path && api.openFileLocation(it.path).catch((e) => toast(errorText(e), true)) },
        { label: "Search online", onSelect: () => api.searchOnline(it.name) },
        { label: "Properties", disabled: !it.path, onSelect: () => it.path && api.showProperties(it.path).catch((e) => toast(errorText(e), true)) },
      ],
      x, y, it.name,
    );

  const rows = (items ?? []).slice().sort((a, b) => {
    const k = sort.key as keyof StartupItem;
    const c = String(a[k]).localeCompare(String(b[k]), undefined, { sensitivity: "base" });
    return sort.desc ? -c : c;
  });
  const sel = rows.find((r) => r.id === selected);
  const columns: Column<StartupItem>[] = [
    {
      key: "name", label: "Name",
      render: (it) => (
        <div className="name-cell">
          <ProcIcon name={it.name} exe={it.path} />
          <span className="nm" title={it.command}>{it.name}</span>
        </div>
      ),
    },
    { key: "publisher", label: "Publisher", width: 200, align: "left", render: (it) => <span className="nm">{it.publisher || "—"}</span> },
    {
      key: "enabled", label: "Status", width: 100, align: "left",
      render: (it) => <span className={it.enabled ? "" : "faint"}>{it.enabled ? "Enabled" : "Disabled"}</span>,
    },
    { key: "source", label: "Source", width: 180, align: "left", render: (it) => <span className="nm faint">{it.source}</span> },
  ];

  return (
    <>
      <header className="page-header" data-tauri-drag-region>
        <h1>Startup apps</h1>
        <span className="muted num">{items ? `${items.filter((i) => i.enabled).length} of ${items.length} enabled` : ""}</span>
        <span className="spacer" />
        <button className="btn" disabled={!sel} onClick={() => sel && toggle(sel)}>
          {sel?.enabled === false ? "Enable" : "Disable"}
        </button>
      </header>
      <div className="page-body">
        {error && <div className="banner error">{error} <button className="link-button" onClick={load}>Retry</button></div>}
        <div className="table-card">
          <VirtualTable<StartupItem>
            label="Startup apps"
            columns={columns}
            rows={rows}
            rowKey={(r) => r.id}
            selected={selected}
            onSelect={(r) => setSelected(r.id)}
            onActivate={toggle}
            onContext={(r, x, y) => menu(r, x, y)}
            sort={sort}
            onSort={(key) => setSort((s) => ({ key, desc: s.key === key ? !s.desc : false }))}
            empty={items ? "No startup apps." : "Loading…"}
          />
        </div>
      </div>
    </>
  );
}
