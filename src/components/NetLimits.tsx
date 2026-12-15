import { useEffect, useState } from "react";
import { errorText } from "../backend";
import { useApp } from "../actions";
import { rate } from "../format";
import type { LimitStatus, Snapshot } from "../types";
import { InfoIcon, LimitIcon, ProcIcon, WarnIcon } from "./Icons";

const UNITS = { "KB/s": 1024, "MB/s": 1024 * 1024 } as const;
type Unit = keyof typeof UNITS;

function split(v: number | null): { on: boolean; n: string; unit: Unit } {
  if (!v) return { on: false, n: "1", unit: "MB/s" };
  return v >= 1024 * 1024 && v % (1024 * 1024 / 10) === 0
    ? { on: true, n: String(+(v / 1024 / 1024).toFixed(1)), unit: "MB/s" }
    : { on: true, n: String(Math.round(v / 1024)), unit: "KB/s" };
}

type Amount = ReturnType<typeof split>;

function Row({ label, v, set }: { label: string; v: Amount; set: (x: Amount) => void }) {
  return (
    <div className="limit-row">
      <label className="check">
        <input type="checkbox" checked={v.on} onChange={(e) => set({ ...v, on: e.target.checked })} />
        {label}
      </label>
      <input type="number" min={1} step="any" value={v.n} disabled={!v.on} aria-label={`${label} amount`}
        onChange={(e) => set({ ...v, n: e.target.value })} className="num-input" />
      <select value={v.unit} disabled={!v.on} aria-label={`${label} unit`} onChange={(e) => set({ ...v, unit: e.target.value as Unit })}>
        {Object.keys(UNITS).map((u) => <option key={u}>{u}</option>)}
      </select>
    </div>
  );
}

/** Dialog for one app's download/upload limits. */
export function LimitDialog({ app, current, onClose }: { app: string; current?: LimitStatus; onClose: () => void }) {
  const { api, toast } = useApp();
  // A new limit starts with download ticked: that is what people usually want to cap.
  const [down, setDown] = useState(current ? split(current.limit.down) : { ...split(null), on: true });
  const [up, setUp] = useState(split(current?.limit.up ?? null));
  const [busy, setBusy] = useState(false);
  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === "Escape" && !busy && onClose();
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [busy, onClose]);
  const value = (x: Amount) => (x.on && Number(x.n) > 0 ? Math.round(Number(x.n) * UNITS[x.unit]) : null);
  const apply = async (d: number | null, u: number | null) => {
    setBusy(true);
    try {
      await api.setNetLimit(app, d, u);
      toast(d || u ? `Limited ${app}` : `Removed the limit on ${app}`);
      onClose();
    } catch (e) {
      toast(errorText(e), true);
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && !busy && onClose()}>
      <div className="dialog" role="dialog" aria-modal="true" aria-labelledby="lim-title">
        <h3 id="lim-title" className="name-cell"><LimitIcon className="menu-ico" /> Limit network speed</h3>
        <p>Applies to every running and future <b>{app}</b> process. Limits last until Task Manager closes.</p>
        <Row label="Download" v={down} set={setDown} />
        <Row label="Upload" v={up} set={setUp} />
        <div className="actions">
          {current && <button className="btn" style={{ marginRight: "auto" }} disabled={busy} onClick={() => apply(null, null)}>Remove limit</button>}
          <button className="btn" onClick={onClose} disabled={busy}>Cancel</button>
          <button className="btn btn-primary" disabled={busy || (value(down) === null && value(up) === null)} onClick={() => apply(value(down), value(up))} autoFocus>
            Apply
          </button>
        </div>
      </div>
    </div>
  );
}

export function NetLimitsView({ snapshot, error }: { snapshot: Snapshot; error: string | null }) {
  const { limits, openLimit, api, toast } = useApp();
  const list = Object.values(limits);
  const exeOf = (app: string) => snapshot.processes.find((p) => p.name.toLowerCase() === app)?.exe ?? null;
  const running = (app: string) => snapshot.processes.filter((p) => p.name.toLowerCase() === app).length;
  return (
    <>
      <header className="page-header" data-tauri-drag-region><h1>Network limits</h1></header>
      <div className="page-body scroll">
        {error && <div className="banner error"><WarnIcon /><div>{error}</div></div>}
        <section className="card">
          {list.length === 0 ? (
            <div className="empty-state">
              <LimitIcon className="big-ico" />
              <p><b>No limits yet.</b></p>
              <p className="muted">Right-click any app on the Processes page and choose <b>Limit network speed…</b></p>
            </div>
          ) : (
            <table className="mini-table">
              <thead><tr><th>App</th><th>Processes</th><th>Download limit</th><th>Download now</th><th>Upload limit</th><th>Upload now</th><th>Dropped</th><th /></tr></thead>
              <tbody>
                {list.map((l) => (
                  <tr key={l.app}>
                    <td><span className="name-cell"><ProcIcon name={l.app} exe={exeOf(l.app)} />{l.app}</span></td>
                    <td>{running(l.app)}</td>
                    <td>{l.limit.down ? rate(l.limit.down) : "—"}</td>
                    <td>{rate(l.downRate)}</td>
                    <td>{l.limit.up ? rate(l.limit.up) : "—"}</td>
                    <td>{rate(l.upRate)}</td>
                    <td className="faint">{l.dropped}</td>
                    <td>
                      <button className="link-button" onClick={() => openLimit(l.app)}>Edit</button>
                      <button className="link-button" onClick={() => api.setNetLimit(l.app, null, null).then(() => toast(`Removed the limit on ${l.app}`), (e) => toast(errorText(e), true))}>Remove</button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </section>
        <p className="note"><InfoIcon />Limits use the WinDivert packet driver and need administrator rights. Traffic to this PC itself (loopback) is never limited. Dropping packets over the limit is how TCP apps learn to slow down, so short bursts above the limit are normal.</p>
      </div>
    </>
  );
}
