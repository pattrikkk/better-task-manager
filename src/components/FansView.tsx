import { useEffect, useRef, useState } from "react";
import { errorText } from "../backend";
import { useApp } from "../actions";
import type { FanMode, Hardware, Sensor, SensorsPayload, Snapshot } from "../types";
import { InfoIcon, WarnIcon } from "./Icons";
import { temp } from "./PerformanceView";

type Point = [number, number];
const PRESETS: Record<string, Point[]> = {
  Silent: [[30, 20], [50, 30], [65, 45], [78, 70], [88, 100]],
  Balanced: [[30, 30], [50, 40], [62, 55], [74, 80], [85, 100]],
  Performance: [[30, 45], [45, 55], [58, 70], [70, 90], [80, 100]],
};
const T_MIN = 20, T_MAX = 100;

const KIND_LABEL: Record<string, string> = {
  Cpu: "Processor", GpuAmd: "Graphics", GpuNvidia: "Graphics", GpuIntel: "Graphics", SuperIO: "Motherboard",
  Motherboard: "Motherboard", Storage: "Storage", Memory: "Memory", Cooler: "Cooler", EmbeddedController: "Embedded controller",
};

/** The RPM sensor that belongs to a control (LHM numbers them alike). */
function fanFor(hw: Hardware, control: Sensor): Sensor | undefined {
  const n = control.id.split("/").pop();
  return hw.sensors.find((s) => s.type === "Fan" && s.id.split("/").pop() === n);
}

export function FansView({ sensors, snapshot }: { sensors: SensorsPayload | null; snapshot: Snapshot }) {
  const { api, toast } = useApp();
  const [installing, setInstalling] = useState(false);
  if (!sensors) return <Page><div className="empty">Starting the sensor helper…</div></Page>;
  const { status, hardware, fans } = sensors;
  const fanControlRunning = snapshot.processes.some((p) => p.name.toLowerCase() === "fancontrol.exe");
  const temps = hardware.flatMap((h) => h.sensors.filter((s) => s.type === "Temperature" && s.value !== null).map((s) => ({ h, s })));
  const controls = hardware.flatMap((h) => h.sensors.filter((s) => s.control).map((s) => ({ h, s })));
  const rpm = hardware.flatMap((h) => h.sensors.filter((s) => s.type === "Fan").map((s) => ({ h, s })));

  const install = async () => {
    setInstalling(true);
    try {
      const ok = await api.installPawnio();
      toast(ok ? "PawnIO installed. Reading the motherboard now." : "PawnIO was not installed.", !ok);
    } catch (e) {
      toast(errorText(e), true);
    } finally {
      setInstalling(false);
    }
  };

  return (
    <Page>
      {!status.elevated && (
        <div className="banner warn"><WarnIcon /><div><b>Not running as administrator.</b> Temperatures and fan control on the motherboard need administrator rights. The installed app always starts as administrator.</div></div>
      )}
      {status.elevated && !status.pawnioInstalled && (
        <div className="banner warn">
          <WarnIcon />
          <div>
            <b>The PawnIO driver is not installed.</b> It lets Task Manager read the motherboard's sensor chip and set fan speeds. It is open source and signed by its author (namazso).
          </div>
          <button className="btn btn-primary" onClick={install} disabled={installing}>{installing ? "Installing…" : "Install PawnIO"}</button>
        </div>
      )}
      {fanControlRunning && Object.keys(fans).length > 0 && (
        <div className="banner warn"><WarnIcon /><div><b>FanControl is running.</b> Two programs setting the same fans will fight over them. Close FanControl, or set every fan here to Auto.</div></div>
      )}
      {status.state === "error" && (
        <div className="banner error"><WarnIcon /><div>{status.error}</div><button className="btn" onClick={() => api.restartHardwareHelper()}>Retry</button></div>
      )}
      {status.state === "missing" && <div className="banner error"><WarnIcon /><div>{status.error}</div></div>}

      <section className="card">
        <h2 className="card-title">Fan control</h2>
        {controls.length === 0 ? (
          <p className="muted">
            {status.state === "running"
              ? "No controllable fans found. On most desktops the motherboard fans appear once Task Manager runs as administrator with PawnIO installed."
              : "Waiting for sensors…"}
          </p>
        ) : (
          <div className="fan-grid">
            {controls.map(({ h, s }) => (
              <FanCard key={s.id} hw={h} control={s} rpm={fanFor(h, s)} mode={fans[s.id] ?? { mode: "auto" }} temps={temps} />
            ))}
          </div>
        )}
        <p className="note"><InfoIcon />Fans return to Auto (BIOS control) whenever Task Manager closes. A curve whose temperature sensor disappears runs its fan at 100%.</p>
      </section>

      <div className="two-col">
        <section className="card">
          <h2 className="card-title">Temperatures</h2>
          <SensorTable rows={temps} unit={(v) => temp(v)} empty="No temperature sensors yet." />
        </section>
        <section className="card">
          <h2 className="card-title">Fan speeds</h2>
          <SensorTable rows={rpm} unit={(v) => (v === null ? "—" : `${Math.round(v)} RPM`)} empty="No fan speed sensors yet." />
        </section>
      </div>
    </Page>
  );
}

function Page({ children }: { children: React.ReactNode }) {
  return (
    <>
      <header className="page-header" data-tauri-drag-region><h1>Fans &amp; temperatures</h1></header>
      <div className="page-body scroll">{children}</div>
    </>
  );
}

function SensorTable({ rows, unit, empty }: { rows: { h: Hardware; s: Sensor }[]; unit: (v: number | null) => string; empty: string }) {
  if (!rows.length) return <p className="muted">{empty}</p>;
  return (
    <table className="mini-table">
      <thead><tr><th>Sensor</th><th>Current</th><th>Min</th><th>Max</th></tr></thead>
      <tbody>
        {rows.map(({ h, s }) => (
          <tr key={s.id}>
            <td><span className="faint">{KIND_LABEL[h.type] ?? h.type} · </span>{s.name}</td>
            <td>{unit(s.value)}</td>
            <td className="faint">{unit(s.min)}</td>
            <td className="faint">{unit(s.max)}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

function FanCard({ hw, control, rpm, mode, temps }: {
  hw: Hardware; control: Sensor; rpm?: Sensor; mode: FanMode; temps: { h: Hardware; s: Sensor }[];
}) {
  const { api, toast } = useApp();
  const [local, setLocal] = useState<FanMode>(mode);
  const editing = useRef(false);
  useEffect(() => {
    if (!editing.current) setLocal(mode);
  }, [mode]);

  const save = async (m: FanMode) => {
    setLocal(m);
    try {
      await api.setFanMode(control.id, m.mode === "auto" ? null : m);
    } catch (e) {
      toast(errorText(e), true);
    }
  };
  const defaultSensor = temps.find((t) => t.h.type === "Cpu" && /package|tctl/i.test(t.s.name))?.s.id ?? temps[0]?.s.id ?? "";
  const setKind = (k: FanMode["mode"]) => {
    if (k === "auto") save({ mode: "auto" });
    else if (k === "fixed") save({ mode: "fixed", percent: Math.round(control.value ?? 50) });
    else save({ mode: "curve", sensor: defaultSensor, points: PRESETS.Balanced });
  };
  const label = `${KIND_LABEL[hw.type] ?? hw.type} · ${control.name}`;
  const curTemp = local.mode === "curve" ? temps.find((t) => t.s.id === local.sensor)?.s.value ?? null : null;

  return (
    <div className="fan-card">
      <div className="fan-head">
        <div style={{ minWidth: 0 }}>
          <div className="t-name ellipsis" title={hw.name}>{label}</div>
          <div className="t-sub num">
            {control.value !== null ? `${Math.round(control.value)}%` : "—"}
            {rpm?.value != null && ` · ${Math.round(rpm.value)} RPM`}
            {local.mode !== "auto" && control.control?.mode !== "Software" && " · applying…"}
          </div>
        </div>
        <div className="segmented" role="radiogroup" aria-label={`${label} mode`}>
          {(["auto", "fixed", "curve"] as const).map((k) => (
            <button key={k} role="radio" aria-checked={local.mode === k} onClick={() => setKind(k)}>
              {k === "auto" ? "Auto" : k === "fixed" ? "Fixed" : "Curve"}
            </button>
          ))}
        </div>
      </div>
      {local.mode === "fixed" && (
        <label className="slider-row">
          <span>Speed</span>
          <input
            type="range" min={0} max={100} step={1} value={local.percent}
            aria-label={`${label} fixed speed`}
            onPointerDown={() => (editing.current = true)}
            onChange={(e) => setLocal({ mode: "fixed", percent: Number(e.target.value) })}
            onPointerUp={() => { editing.current = false; save(local); }}
            onKeyUp={() => save(local)}
          />
          <span className="num">{local.percent}%</span>
        </label>
      )}
      {local.mode === "curve" && (
        <>
          <div className="curve-row">
            <label>
              Follow{" "}
              <select value={local.sensor} onChange={(e) => save({ ...local, sensor: e.target.value })} aria-label="Temperature sensor">
                {temps.map(({ h, s }) => (
                  <option key={s.id} value={s.id}>{KIND_LABEL[h.type] ?? h.type} · {s.name}</option>
                ))}
              </select>
            </label>
            <span className="spacer" />
            {Object.keys(PRESETS).map((p) => (
              <button key={p} className="chip" onClick={() => save({ ...local, points: PRESETS[p] })}>{p}</button>
            ))}
          </div>
          <CurveEditor
            points={local.points}
            current={curTemp}
            onChange={(points) => { editing.current = true; setLocal({ ...local, points }); }}
            onCommit={(points) => { editing.current = false; save({ ...local, points }); }}
          />
        </>
      )}
    </div>
  );
}

/** Drag the points (or focus one and use the arrow keys) to shape the curve. */
function CurveEditor({ points, current, onChange, onCommit }: {
  points: Point[]; current: number | null; onChange: (p: Point[]) => void; onCommit: (p: Point[]) => void;
}) {
  const W = 400, H = 160, pad = 28;
  const svg = useRef<SVGSVGElement>(null);
  const [drag, setDrag] = useState<number | null>(null);
  const latest = useRef(points);
  latest.current = points;
  const x = (t: number) => pad + ((t - T_MIN) / (T_MAX - T_MIN)) * (W - pad - 8);
  const y = (v: number) => 8 + (1 - v / 100) * (H - 8 - 20);
  const sorted = [...points].sort((a, b) => a[0] - b[0]);
  const path = sorted.map(([t, v], i) => `${i ? "L" : "M"}${x(t)},${y(v)}`).join("");
  const move = (i: number, t: number, v: number) => {
    const next = points.map((p, j): Point => (j === i ? [Math.round(Math.min(T_MAX, Math.max(T_MIN, t))), Math.round(Math.min(100, Math.max(0, v)))] : p));
    onChange(next);
    return next;
  };
  const onPointer = (e: React.PointerEvent) => {
    if (drag === null || !svg.current) return;
    const r = svg.current.getBoundingClientRect();
    const sx = ((e.clientX - r.left) / r.width) * W;
    const sy = ((e.clientY - r.top) / r.height) * H;
    move(drag, T_MIN + ((sx - pad) / (W - pad - 8)) * (T_MAX - T_MIN), (1 - (sy - 8) / (H - 28)) * 100);
  };
  const duty = current === null ? null : (() => {
    if (current <= sorted[0][0]) return sorted[0][1];
    for (let i = 1; i < sorted.length; i++) {
      const [t0, v0] = sorted[i - 1], [t1, v1] = sorted[i];
      if (current <= t1) return v0 + ((current - t0) / Math.max(1, t1 - t0)) * (v1 - v0);
    }
    return sorted[sorted.length - 1][1];
  })();
  return (
    <svg
      ref={svg}
      className="curve"
      viewBox={`0 0 ${W} ${H}`}
      onPointerMove={onPointer}
      onPointerUp={() => { if (drag !== null) { setDrag(null); onCommit(latest.current); } }}
      role="group"
      aria-label="Fan curve: temperature to fan speed"
    >
      {[0, 25, 50, 75, 100].map((v) => (
        <g key={v}>
          <line x1={pad} x2={W - 8} y1={y(v)} y2={y(v)} className="grid" />
          <text x={pad - 4} y={y(v) + 4} textAnchor="end" className="axis">{v}%</text>
        </g>
      ))}
      {[20, 40, 60, 80, 100].map((t) => (
        <text key={t} x={x(t)} y={H - 4} textAnchor="middle" className="axis">{t}°</text>
      ))}
      <path d={`${path}L${x(T_MAX)},${y(sorted[sorted.length - 1][1])}`} className="curve-line" />
      {current !== null && duty !== null && (
        <g>
          <line x1={x(current)} x2={x(current)} y1={8} y2={H - 20} className="now" />
          <circle cx={x(current)} cy={y(duty)} r={4} className="now-dot" />
        </g>
      )}
      {points.map(([t, v], i) => (
        <circle
          key={i}
          cx={x(t)} cy={y(v)} r={7}
          className="handle"
          tabIndex={0}
          role="slider"
          aria-label={`Point ${i + 1}: ${t} degrees, ${v} percent`}
          aria-valuenow={v} aria-valuemin={0} aria-valuemax={100}
          onPointerDown={(e) => { (e.target as Element).setPointerCapture?.(e.pointerId); setDrag(i); }}
          onKeyDown={(e) => {
            const d: Record<string, [number, number]> = { ArrowUp: [0, 5], ArrowDown: [0, -5], ArrowLeft: [-1, 0], ArrowRight: [1, 0] };
            const k = d[e.key];
            if (!k) return;
            e.preventDefault();
            onCommit(move(i, t + k[0], v + k[1]));
          }}
        />
      ))}
    </svg>
  );
}
