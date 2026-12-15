import { useEffect, useState } from "react";
import { errorText } from "../backend";
import { useApp } from "../actions";
import type { OverlayMetric, OverlaySettings, Settings } from "../types";
import { InfoIcon } from "./Icons";

export const METRICS: { id: OverlayMetric; label: string }[] = [
  { id: "fps", label: "Frames per second" },
  { id: "cpu", label: "CPU usage" },
  { id: "cpuTemp", label: "CPU temperature" },
  { id: "gpu", label: "GPU usage" },
  { id: "gpuTemp", label: "GPU temperature" },
  { id: "vram", label: "GPU memory" },
  { id: "ram", label: "Memory" },
  { id: "net", label: "Network" },
];

function keyName(e: React.KeyboardEvent): string | null {
  if (["Control", "Shift", "Alt", "Meta"].includes(e.key)) return null;
  const mods = [e.ctrlKey && "Ctrl", e.altKey && "Alt", e.shiftKey && "Shift"].filter(Boolean);
  if (!mods.length) return null;
  const code = e.code.startsWith("Key") ? e.code.slice(3) : e.code.startsWith("Digit") ? e.code.slice(5) : e.code;
  return [...mods, code].join("+");
}

export function OverlayView({ settings, setSettings, visible }: { settings: Settings; setSettings: (s: Settings) => void; visible: boolean }) {
  const { api, toast } = useApp();
  const [recording, setRecording] = useState(false);
  const o = settings.overlay;
  useEffect(() => setRecording(false), [o.hotkey]);
  const save = async (next: OverlaySettings) => {
    try {
      await api.setOverlaySettings(next);
      setSettings({ ...settings, overlay: next });
    } catch (e) {
      toast(errorText(e), true);
    }
  };
  const toggleMetric = (m: OverlayMetric) =>
    save({ ...o, metrics: o.metrics.includes(m) ? o.metrics.filter((x) => x !== m) : METRICS.map((x) => x.id).filter((x) => x === m || o.metrics.includes(x)) });

  return (
    <>
      <header className="page-header" data-tauri-drag-region>
        <h1>Game overlay</h1>
        <span className="spacer" />
        <button className={`btn ${visible ? "" : "btn-primary"}`} onClick={() => api.toggleOverlay().then((v) => setSettings({ ...settings, overlay: { ...o, visible: v } }))}>
          {visible ? "Hide overlay" : "Show overlay"}
        </button>
      </header>
      <div className="page-body scroll">
        <div className="two-col">
          <section className="card">
            <h2 className="card-title">Show</h2>
            <div className="check-list">
              {METRICS.map((m) => (
                <label key={m.id} className="check">
                  <input type="checkbox" checked={o.metrics.includes(m.id)} onChange={() => toggleMetric(m.id)} />
                  {m.label}
                </label>
              ))}
            </div>
          </section>
          <section className="card">
            <h2 className="card-title">Look</h2>
            <div className="form">
              <label>
                <span>Position</span>
                <select value={o.position} onChange={(e) => save({ ...o, position: e.target.value as OverlaySettings["position"] })}>
                  <option value="topLeft">Top left</option>
                  <option value="topRight">Top right</option>
                  <option value="bottomLeft">Bottom left</option>
                  <option value="bottomRight">Bottom right</option>
                </select>
              </label>
              <label>
                <span>Size</span>
                <input type="range" min={0.75} max={1.75} step={0.25} value={o.scale} onChange={(e) => save({ ...o, scale: Number(e.target.value) })} />
                <span className="num">{Math.round(o.scale * 100)}%</span>
              </label>
              <label>
                <span>Background</span>
                <input type="range" min={0} max={1} step={0.05} value={o.opacity} onChange={(e) => save({ ...o, opacity: Number(e.target.value) })} />
                <span className="num">{Math.round(o.opacity * 100)}%</span>
              </label>
              <label>
                <span>Shortcut</span>
                <button
                  className={`btn hotkey${recording ? " recording" : ""}`}
                  onClick={() => setRecording(true)}
                  onBlur={() => setRecording(false)}
                  onKeyDown={(e) => {
                    if (!recording) return;
                    e.preventDefault();
                    if (e.key === "Escape") return setRecording(false);
                    const k = keyName(e);
                    if (k) save({ ...o, hotkey: k });
                  }}
                  aria-label={`Overlay shortcut ${o.hotkey}. Activate to change.`}
                >
                  {recording ? "Press keys…" : o.hotkey}
                </button>
              </label>
            </div>
          </section>
        </div>
        <p className="note"><InfoIcon />The overlay works over games in windowed or borderless mode. Exclusive fullscreen games draw over every other window, so switch them to borderless. FPS is counted for DirectX games (9 to 12) and needs administrator rights.</p>
      </div>
    </>
  );
}

export function SettingsView({ settings, setSettings, intervalMs, onInterval, elevated }: {
  settings: Settings; setSettings: (s: Settings) => void; intervalMs: number; onInterval: (ms: number) => void; elevated: boolean | null;
}) {
  const { api, toast } = useApp();
  return (
    <>
      <header className="page-header" data-tauri-drag-region><h1>Settings</h1></header>
      <div className="page-body scroll">
        <section className="card form">
          <label>
            <span>Update speed</span>
            <select value={intervalMs} onChange={(e) => onInterval(Number(e.target.value))}>
              <option value={500}>High (0.5 s)</option>
              <option value={1000}>Normal (1 s)</option>
              <option value={2000}>Low (2 s)</option>
              <option value={5000}>Very low (5 s)</option>
            </select>
          </label>
          <label>
            <span>Always on top</span>
            <input
              type="checkbox"
              checked={settings.alwaysOnTop}
              onChange={(e) => {
                const on = e.target.checked;
                api.setAlwaysOnTop(on).then(() => setSettings({ ...settings, alwaysOnTop: on }), (err) => toast(errorText(err), true));
              }}
            />
          </label>
          <label>
            <span>Administrator</span>
            <span className="muted">{elevated === null ? "…" : elevated ? "Running as administrator" : "Not running as administrator"}</span>
          </label>
        </section>
      </div>
    </>
  );
}
