import { useRef, useState } from "react";

export interface Series {
  name: string;
  color: string;
  values: number[];
}

const W = 1000;
const H = 300;

/** A "nice" axis ceiling: 1, 2 or 5 × 10^n (or 1024-based steps for bytes). */
export function niceMax(v: number, floor: number): number {
  const m = Math.max(v, floor);
  const p = 10 ** Math.floor(Math.log10(m));
  for (const s of [1, 2, 5, 10]) if (m <= s * p) return s * p;
  return 10 * p;
}

function points(values: number[], len: number, max: number, w: number, h: number): [number, number][] {
  const offset = len - values.length;
  return values.map((v, i) => [
    ((offset + i) / (len - 1)) * w,
    h - (Math.min(Math.max(v, 0), max) / max) * h,
  ]);
}

function linePath(pts: [number, number][]): string {
  return pts.map(([x, y], i) => `${i ? "L" : "M"}${x.toFixed(1)},${y.toFixed(1)}`).join("");
}

function areaPath(pts: [number, number][], h: number): string {
  if (!pts.length) return "";
  return `${linePath(pts)}L${pts[pts.length - 1][0].toFixed(1)},${h}L${pts[0][0].toFixed(1)},${h}Z`;
}

/** Tiny chart for the resource list; no axes, no hover. */
export function Sparkline({ series, max, len = 60 }: { series: Series[]; max: number; len?: number }) {
  const w = 100;
  const h = 40;
  const top = Math.max(max, 1e-9);
  return (
    <svg viewBox={`0 0 ${w} ${h}`} preserveAspectRatio="none" aria-hidden="true" style={{ width: "100%", height: "100%" }}>
      {series.map((s) => {
        const pts = points(s.values, len, top, w, h);
        return (
          <g key={s.name}>
            <path d={areaPath(pts, h)} fill={s.color} opacity={0.18} />
            <path d={linePath(pts)} fill="none" stroke={s.color} strokeWidth={1.5} vectorEffect="non-scaling-stroke" />
          </g>
        );
      })}
    </svg>
  );
}

interface AreaChartProps {
  series: Series[];
  max: number;
  format: (v: number) => string;
  len?: number;
  intervalMs: number;
  label: string;
  height?: number;
}

/** Main history chart with recessive grid, crosshair and tooltip. */
export function AreaChart({ series, max, format, len = 60, intervalMs, label, height }: AreaChartProps) {
  const box = useRef<HTMLDivElement>(null);
  const [hover, setHover] = useState<{ i: number; x: number; y: number } | null>(null);
  const n = Math.max(0, ...series.map((s) => s.values.length));
  const offset = len - n;

  const onMove = (e: React.MouseEvent) => {
    const r = box.current!.getBoundingClientRect();
    const fx = (e.clientX - r.left) / r.width;
    const slot = Math.round(fx * (len - 1));
    const i = slot - offset;
    if (i < 0 || i >= n) return setHover(null);
    setHover({ i, x: ((offset + i) / (len - 1)) * r.width, y: e.clientY - r.top });
  };

  const seconds = Math.round(((len - 1) * intervalMs) / 1000);
  return (
    <div className="chart-wrap">
      <div className="chart-meta">
        <span>{label}</span>
        <span className="num">{format(max)}</span>
      </div>
      <div
        className="chart-box"
        style={height ? { height } : undefined}
        ref={box}
        onMouseMove={onMove}
        onMouseLeave={() => setHover(null)}
        role="img"
        aria-label={`${label}, last ${seconds} seconds`}
      >
        <svg viewBox={`0 0 ${W} ${H}`} preserveAspectRatio="none">
          <rect x={0} y={0} width={W} height={H} fill="var(--bg)" rx={0} />
          {[0.25, 0.5, 0.75].map((f) => (
            <line key={f} x1={0} x2={W} y1={H * f} y2={H * f} stroke="var(--separator)" vectorEffect="non-scaling-stroke" />
          ))}
          {series.map((s) => {
            const pts = points(s.values, len, max, W, H);
            return (
              <g key={s.name}>
                <path d={areaPath(pts, H)} fill={s.color} opacity={series.length > 1 ? 0.12 : 0.2} />
                <path d={linePath(pts)} fill="none" stroke={s.color} strokeWidth={2} vectorEffect="non-scaling-stroke" strokeLinejoin="round" />
              </g>
            );
          })}
          <rect x={0} y={0} width={W} height={H} fill="none" stroke="var(--separator-strong)" vectorEffect="non-scaling-stroke" />
          {hover && (
            <line
              x1={((offset + hover.i) / (len - 1)) * W}
              x2={((offset + hover.i) / (len - 1)) * W}
              y1={0}
              y2={H}
              stroke="var(--text-3)"
              vectorEffect="non-scaling-stroke"
            />
          )}
        </svg>
        {hover && (
          <div className="tooltip" style={{ left: hover.x, top: Math.max(hover.y, 40) }}>
            <div className="faint">{Math.round(((n - 1 - hover.i) * intervalMs) / 1000)} s ago</div>
            {series.map((s) => (
              <div className="tt-row" key={s.name}>
                <i style={{ background: s.color }} />
                {series.length > 1 && <span className="muted">{s.name}</span>}
                <strong>{format(s.values[hover.i] ?? 0)}</strong>
              </div>
            ))}
          </div>
        )}
      </div>
      <div className="chart-meta">
        <span>{seconds} seconds</span>
        <span>0</span>
      </div>
      {series.length > 1 && (
        <div className="legend">
          {series.map((s) => (
            <span key={s.name}>
              <i style={{ background: s.color }} />
              {s.name}
            </span>
          ))}
        </div>
      )}
    </div>
  );
}
