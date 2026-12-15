import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from "react";

export interface Column<R> {
  key: string;
  label: string;
  /** Pixel width; omit for the flexible column. */
  width?: number;
  align?: "left" | "right";
  /** Summary shown above the label (e.g. total CPU). */
  total?: string;
  sortable?: boolean;
  render: (r: R) => ReactNode;
  cellStyle?: (r: R) => CSSProperties | undefined;
}

export interface SortState {
  key: string;
  desc: boolean;
}

interface Props<R> {
  label: string;
  columns: Column<R>[];
  rows: R[];
  rowKey: (r: R) => string;
  selected?: string | null;
  onSelect?: (r: R) => void;
  onActivate?: (r: R) => void;
  onContext?: (r: R, x: number, y: number) => void;
  rowClass?: (r: R) => string | undefined;
  /** Rows that are section headings span the whole width. */
  isHeading?: (r: R) => boolean;
  renderHeading?: (r: R) => ReactNode;
  sort?: SortState;
  onSort?: (key: string) => void;
  empty?: ReactNode;
  /** Report pointer-over so callers can freeze ordering while the user aims. */
  onHover?: (over: boolean) => void;
  rowHeight?: number;
}

/** A sortable grid that only renders the rows in view. */
export function VirtualTable<R>(p: Props<R>) {
  const rowH = p.rowHeight ?? 32;
  const scroller = useRef<HTMLDivElement>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [height, setHeight] = useState(600);

  useLayoutEffect(() => {
    const el = scroller.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setHeight(el.clientHeight));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);

  // Keep the keyboard-selected row in view.
  useEffect(() => {
    if (!p.selected || !scroller.current) return;
    const i = p.rows.findIndex((r) => p.rowKey(r) === p.selected);
    if (i < 0) return;
    const el = scroller.current;
    const top = i * rowH;
    const header = 52;
    if (top < el.scrollTop) el.scrollTop = top;
    else if (top + rowH > el.scrollTop + el.clientHeight - header) el.scrollTop = top + rowH - el.clientHeight + header;
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [p.selected]);

  const template = p.columns.map((c) => (c.width ? `${c.width}px` : "minmax(200px, 1fr)")).join(" ");
  const overscan = 8;
  const first = Math.max(0, Math.floor(scrollTop / rowH) - overscan);
  const last = Math.min(p.rows.length, Math.ceil((scrollTop + height) / rowH) + overscan);
  const minWidth = p.columns.reduce((a, c) => a + (c.width ?? 200), 0);

  return (
    <div
      className="vt"
      ref={scroller}
      onScroll={(e) => setScrollTop(e.currentTarget.scrollTop)}
      role="grid"
      aria-label={p.label}
      aria-rowcount={p.rows.length + 1}
    >
      <div className="vt-head" role="row" style={{ gridTemplateColumns: template, minWidth }}>
        {p.columns.map((c) => {
          const active = p.sort?.key === c.key;
          const sortable = c.sortable !== false && !!p.onSort;
          return (
            <div
              key={c.key}
              role="columnheader"
              aria-sort={active ? (p.sort!.desc ? "descending" : "ascending") : sortable ? "none" : undefined}
              className={`vt-th ${c.align === "left" || !c.width ? "left" : ""}`}
            >
              {sortable ? (
                <button onClick={() => p.onSort!(c.key)}>
                  <span className="th-total num">{c.total ?? " "}</span>
                  <span className="th-label">
                    {c.label}
                    {active && <span className="arrow">{p.sort!.desc ? "↓" : "↑"}</span>}
                  </span>
                </button>
              ) : (
                <div className="th-static">
                  <span className="th-total num">{c.total ?? " "}</span>
                  <span className="th-label">{c.label}</span>
                </div>
              )}
            </div>
          );
        })}
      </div>
      <div
        className="vt-body"
        style={{ height: p.rows.length * rowH, minWidth }}
        onMouseEnter={() => p.onHover?.(true)}
        onMouseLeave={() => p.onHover?.(false)}
      >
        {p.rows.slice(first, last).map((r, i) => {
          const key = p.rowKey(r);
          const idx = first + i;
          const style: CSSProperties = { transform: `translateY(${idx * rowH}px)`, height: rowH };
          if (p.isHeading?.(r)) {
            return (
              <div key={key} className="vt-row vt-heading" role="row" aria-rowindex={idx + 2} style={{ ...style, minWidth }}>
                <div role="gridcell">{p.renderHeading?.(r)}</div>
              </div>
            );
          }
          const sel = p.selected === key;
          return (
            <div
              key={key}
              role="row"
              aria-rowindex={idx + 2}
              aria-selected={sel}
              className={`vt-row ${p.rowClass?.(r) ?? ""}`}
              style={{ ...style, gridTemplateColumns: template, minWidth }}
              onClick={() => p.onSelect?.(r)}
              onDoubleClick={() => p.onActivate?.(r)}
              onContextMenu={(e) => {
                if (!p.onContext) return;
                e.preventDefault();
                p.onSelect?.(r);
                p.onContext(r, e.clientX, e.clientY);
              }}
            >
              {p.columns.map((c) => (
                <div
                  key={c.key}
                  role="gridcell"
                  className={`vt-td ${c.align === "left" || !c.width ? "left" : ""}`}
                  style={c.cellStyle?.(r)}
                >
                  {c.render(r)}
                </div>
              ))}
            </div>
          );
        })}
      </div>
      {p.rows.length === 0 && p.empty && <div className="empty">{p.empty}</div>}
    </div>
  );
}

/** Arrow-key navigation over selectable rows. */
export function useRowKeys<R>(rows: R[], key: (r: R) => string, selected: string | null, select: (r: R) => void, skip?: (r: R) => boolean) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
      const t = document.activeElement?.tagName;
      if (t === "INPUT" || t === "SELECT" || t === "TEXTAREA" || document.querySelector(".scrim, .menu")) return;
      e.preventDefault();
      const list = skip ? rows.filter((r) => !skip(r)) : rows;
      const i = selected ? list.findIndex((r) => key(r) === selected) : -1;
      const next = list[Math.min(list.length - 1, Math.max(0, i + (e.key === "ArrowDown" ? 1 : -1)))];
      if (next) select(next);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [rows, key, selected, select, skip]);
}
