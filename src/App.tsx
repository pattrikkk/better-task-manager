import { useCallback, useEffect, useMemo, useRef, useState, type JSX } from "react";
import { backend as loadBackend, errorText, type Backend } from "./backend";
import { Ctx, processMenu, type AppCtx, type ConfirmOptions } from "./actions";
import { pct } from "./format";
import type { LimitStatus, ProcessRow, SensorsPayload, Settings, Snapshot, SystemInfo } from "./types";
import { ContextMenu, type MenuItem } from "./components/ContextMenu";
import { DetailsView } from "./components/DetailsView";
import { FansView } from "./components/FansView";
import {
  AppMark, ChartIcon, DetailsIcon, FanIcon, GamepadIcon, GaugeIcon, ListIcon, RocketIcon, ServicesIcon, SettingsIcon, UsersIcon,
} from "./components/Icons";
import { LimitDialog, NetLimitsView } from "./components/NetLimits";
import { OverlayView, SettingsView } from "./components/OverlayView";
import { findTemp, PerformanceView, temp } from "./components/PerformanceView";
import { ProcessesView } from "./components/ProcessesView";
import { ServicesView } from "./components/ServicesView";
import { StartupView } from "./components/StartupView";
import { UsersView } from "./components/UsersView";
import { WindowControls } from "./components/WindowControls";

type View = "processes" | "performance" | "startup" | "users" | "details" | "services" | "fans" | "limits" | "overlay" | "settings";
interface Toast { id: number; text: string; error: boolean }
interface Menu { x: number; y: number; items: MenuItem[]; label: string }

const NAV: { id: View; label: string; icon: () => JSX.Element; group?: number }[] = [
  { id: "processes", label: "Processes", icon: ListIcon },
  { id: "performance", label: "Performance", icon: ChartIcon },
  { id: "startup", label: "Startup apps", icon: RocketIcon },
  { id: "users", label: "Users", icon: UsersIcon },
  { id: "details", label: "Details", icon: DetailsIcon },
  { id: "services", label: "Services", icon: ServicesIcon },
  { id: "fans", label: "Fans", icon: FanIcon, group: 1 },
  { id: "limits", label: "Network limits", icon: GaugeIcon, group: 1 },
  { id: "overlay", label: "Game overlay", icon: GamepadIcon, group: 1 },
];
const INTERVALS = [500, 1000, 2000, 5000];

/** Browser behaviours that make no sense in a desktop app. */
function useDesktopShell() {
  useEffect(() => {
    const onContext = (e: MouseEvent) => {
      const t = e.target as HTMLElement;
      // Text fields keep their copy/paste menu; everything else is ours.
      if (!t.closest("input[type=text], input[type=search], input[type=number], textarea, [contenteditable=true]")) e.preventDefault();
    };
    const onKey = (e: KeyboardEvent) => {
      const k = e.key.toLowerCase();
      const ctrl = e.ctrlKey || e.metaKey;
      if (
        k === "f5" || k === "f7" || k === "f3" || k === "f12" ||
        (ctrl && ["r", "p", "s", "u", "g", "j", "h", "o", "n", "t", "w", "+", "-", "=", "0"].includes(k)) ||
        (e.altKey && (k === "arrowleft" || k === "arrowright")) ||
        (ctrl && e.shiftKey && ["i", "j", "c"].includes(k))
      ) {
        // Ctrl+F is handled by the pages; let it through.
        e.preventDefault();
      }
    };
    window.addEventListener("contextmenu", onContext);
    window.addEventListener("keydown", onKey);
    return () => {
      window.removeEventListener("contextmenu", onContext);
      window.removeEventListener("keydown", onKey);
    };
  }, []);
}

export default function App() {
  useDesktopShell();
  const [api, setApi] = useState<Backend | null>(null);
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [info, setInfo] = useState<SystemInfo | null>(null);
  const [sensors, setSensors] = useState<SensorsPayload | null>(null);
  const [settings, setSettings] = useState<Settings | null>(null);
  const [view, setView] = useState<View>("processes");
  const [intervalMs, setIntervalMs] = useState(1000);
  const [paused, setPaused] = useState(false);
  const [confirm, setConfirm] = useState<ConfirmOptions | null>(null);
  const [busy, setBusy] = useState(false);
  const [toast, setToast] = useState<Toast | null>(null);
  const [menu, setMenu] = useState<Menu | null>(null);
  const [limitFor, setLimitFor] = useState<string | null>(null);
  const [limits, setLimits] = useState<Record<string, LimitStatus>>({});
  const [limitError, setLimitError] = useState<string | null>(null);
  const [marks, setMarks] = useState({ suspended: new Set<string>(), efficiency: new Set<string>() });
  const [focusPid, setFocusPid] = useState<number | null>(null);
  const [elevated, setElevated] = useState<boolean | null>(null);
  const [overlayVisible, setOverlayVisible] = useState(false);
  const toastTimer = useRef<number | undefined>(undefined);
  const lastFocus = useRef<HTMLElement | null>(null);

  useEffect(() => {
    const un: (() => void)[] = [];
    let alive = true;
    loadBackend().then(async (b) => {
      if (!alive) return;
      setApi(b);
      b.getSystemInfo().then(setInfo).catch(() => {});
      b.isElevated().then(setElevated).catch(() => {});
      b.getSettings().then((s) => {
        setSettings(s);
        setIntervalMs(s.updateMs);
        setOverlayVisible(s.overlay.visible);
      }).catch(() => {});
      b.getSensors().then((s) => s.status.state && setSensors(s)).catch(() => {});
      const first = await b.getSnapshot();
      if (first && alive) setSnapshot(first);
      un.push(await b.onSnapshot((s) => alive && setSnapshot(s)));
      un.push(await b.onSensors((s) => alive && setSensors(s)));
      un.push(await b.onOverlayVisible((v) => alive && setOverlayVisible(v)));
    });
    return () => {
      alive = false;
      un.forEach((u) => u());
    };
  }, []);

  // Network limit status (rates measured through the limiter).
  useEffect(() => {
    if (!api) return;
    const load = () =>
      api.getNetLimits().then(([list, err]) => {
        setLimits(Object.fromEntries(list.map((l) => [l.app, l])));
        setLimitError(err);
      }).catch(() => {});
    load();
    const t = setInterval(load, 2000);
    return () => clearInterval(t);
  }, [api, limitFor]);

  const showToast = useCallback((text: string, error = false) => {
    setToast({ id: Date.now(), text, error });
    window.clearTimeout(toastTimer.current);
    toastTimer.current = window.setTimeout(() => setToast(null), error ? 6000 : 3500);
  }, []);

  const openConfirm = useCallback((o: ConfirmOptions) => {
    lastFocus.current = document.activeElement as HTMLElement | null;
    setConfirm(o);
  }, []);
  const closeConfirm = () => {
    setConfirm(null);
    lastFocus.current?.focus?.();
  };
  const runConfirm = async () => {
    if (!confirm) return;
    setBusy(true);
    try {
      await confirm.run();
    } catch (e) {
      showToast(errorText(e), true);
    } finally {
      setBusy(false);
      closeConfirm();
    }
  };

  const openMenu = useCallback((items: MenuItem[], x: number, y: number, label: string) => setMenu({ items, x, y, label }), []);

  const ctx: AppCtx | null = useMemo(() => {
    if (!api) return null;
    const c: AppCtx = {
      api,
      toast: showToast,
      confirm: openConfirm,
      openLimit: (app) => setLimitFor(app.toLowerCase()),
      goToDetails: (pid) => {
        setFocusPid(pid);
        setView("details");
      },
      showProcessMenu: (rows: ProcessRow[], x, y, label) => {
        const name = label ?? rows[0].windowTitle ?? rows[0].name;
        setMenu({ x, y, label: name, items: processMenu(c, rows, null, name) });
        // Fill in current priority / efficiency / suspended once Windows answers.
        api.getProcessFlags(rows[0].pid, rows[0].startTime)
          .then((f) => setMenu((m) => (m && m.label === name ? { ...m, items: processMenu(c, rows, f, name) } : m)))
          .catch(() => {});
      },
      limits,
      marks,
      setMark: (kind, key, on) =>
        setMarks((m) => {
          const s = new Set(m[kind]);
          if (on) s.add(key);
          else s.delete(key);
          return { ...m, [kind]: s };
        }),
    };
    return c;
  }, [api, showToast, openConfirm, limits, marks]);

  const changeInterval = async (ms: number) => {
    if (!api) return;
    setIntervalMs(await api.setUpdateInterval(ms));
  };
  const togglePause = async () => {
    if (!api) return;
    await api.setPaused(!paused);
    setPaused(!paused);
  };

  if (!snapshot || !api || !ctx) {
    return <div className="loading">Collecting first sample…</div>;
  }

  const memPct = (snapshot.memory.used / snapshot.memory.total) * 100;
  const cpuTemp = sensors ? findTemp(sensors.hardware, "Cpu", ["Package", "Tctl", "Core Average"]) : null;
  const gpuTemp = sensors ? findTemp(sensors.hardware, "Gpu", ["GPU Core", "Core"]) : null;

  let page: JSX.Element;
  switch (view) {
    case "processes": page = <ProcessesView snapshot={snapshot} />; break;
    case "performance": page = <PerformanceView snapshot={snapshot} info={info} intervalMs={intervalMs} sensors={sensors} />; break;
    case "startup": page = <StartupView openMenu={openMenu} />; break;
    case "users": page = <UsersView snapshot={snapshot} />; break;
    case "details": page = <DetailsView snapshot={snapshot} focusPid={focusPid} />; break;
    case "services": page = <ServicesView openMenu={openMenu} />; break;
    case "fans": page = <FansView sensors={sensors} snapshot={snapshot} />; break;
    case "limits": page = <NetLimitsView snapshot={snapshot} error={limitError} />; break;
    case "overlay": page = settings ? <OverlayView settings={settings} setSettings={setSettings} visible={overlayVisible} /> : <div className="loading">Loading…</div>; break;
    case "settings": page = settings ? <SettingsView settings={settings} setSettings={setSettings} intervalMs={intervalMs} onInterval={changeInterval} elevated={elevated} /> : <div className="loading">Loading…</div>; break;
  }

  const navButton = (n: { id: View; label: string; icon: () => JSX.Element }) => (
    <button key={n.id} className="nav-item" aria-current={view === n.id ? "page" : undefined} onClick={() => setView(n.id)} title={n.label}>
      <n.icon /> <span className="nav-label">{n.label}</span>
    </button>
  );

  return (
    <Ctx.Provider value={ctx}>
      <div className="app">
        {/* Invisible strip along the top edge: drag to move, double-click to maximize. */}
        <div className="drag-strip" data-tauri-drag-region />
        <WindowControls />
        <nav className="sidebar" aria-label="Sections">
          <div className="brand" data-tauri-drag-region>
            <AppMark className="brand-mark" />
            <span className="nav-label">Task Manager</span>
          </div>
          {NAV.filter((n) => !n.group).map(navButton)}
          <div className="nav-sep" role="separator" />
          {NAV.filter((n) => n.group).map(navButton)}
          <div className="sidebar-foot">
            {api.preview && <span className="preview-badge">Preview data</span>}
            {navButton({ id: "settings", label: "Settings", icon: SettingsIcon })}
          </div>
        </nav>

        <main className="main" key={view}>{page}</main>

        <footer className="statusbar">
          <span className="num">Processes: {snapshot.processes.length}</span>
          <span className="num">CPU: {pct(snapshot.cpu.usage)}{cpuTemp !== null && ` · ${temp(cpuTemp)}`}</span>
          <span className="num">Memory: {pct(memPct)}</span>
          {snapshot.gpu && <span className="num">GPU: {pct(snapshot.gpu.usage)}{gpuTemp !== null && ` · ${temp(gpuTemp)}`}</span>}
          {Object.keys(limits).length > 0 && <span className="num">Limited apps: {Object.keys(limits).length}</span>}
          <span className="spacer" />
          {elevated === false && !api.preview && <span className="faint">Not administrator</span>}
          <label>
            Update every{" "}
            <select value={intervalMs} onChange={(e) => changeInterval(Number(e.target.value))} aria-label="Update interval">
              {INTERVALS.map((ms) => (
                <option key={ms} value={ms}>{ms < 1000 ? `${ms} ms` : `${ms / 1000} s`}</option>
              ))}
            </select>
          </label>
          <button className="link-button" onClick={togglePause}>{paused ? "Resume" : "Pause"}</button>
        </footer>

        {menu && <ContextMenu x={menu.x} y={menu.y} items={menu.items} label={menu.label} onClose={() => setMenu(null)} />}

        {limitFor && <LimitDialog app={limitFor} current={limits[limitFor]} onClose={() => setLimitFor(null)} />}

        {confirm && (
          <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && !busy && closeConfirm()}>
            <div
              className="dialog"
              role="alertdialog"
              aria-modal="true"
              aria-labelledby="dlg-title"
              aria-describedby="dlg-desc"
              onKeyDown={(e) => {
                if (e.key === "Escape" && !busy) closeConfirm();
                if (e.key === "Tab") {
                  const b = [...e.currentTarget.querySelectorAll<HTMLButtonElement>("button:not(:disabled)")];
                  const i = b.indexOf(document.activeElement as HTMLButtonElement);
                  e.preventDefault();
                  b[(i + (e.shiftKey ? -1 : 1) + b.length) % b.length]?.focus();
                }
              }}
            >
              <h3 id="dlg-title">{confirm.title}</h3>
              <p id="dlg-desc">{confirm.body}</p>
              <div className="actions">
                <button className="btn" onClick={closeConfirm} disabled={busy} autoFocus>Cancel</button>
                <button className={`btn ${confirm.danger ? "btn-danger" : "btn-primary"}`} onClick={runConfirm} disabled={busy}>{confirm.confirmLabel}</button>
              </div>
            </div>
          </div>
        )}

        <div className="toast-region" aria-live="polite">
          {toast && <div key={toast.id} className={`toast${toast.error ? " error" : ""}`} role="status">{toast.text}</div>}
        </div>
      </div>
    </Ctx.Provider>
  );
}
