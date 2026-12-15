import { useState, type ReactNode } from "react";
import { bits, bytes, duration, ghz, pct, rate } from "../format";
import type { Hardware, PhysicalDisk, SensorsPayload, Snapshot, SystemInfo } from "../types";
import { AreaChart, niceMax, Sparkline, type Series } from "./Chart";

const C = {
  cpu: "var(--series-cpu)",
  mem: "var(--series-mem)",
  disk: "var(--series-disk)",
  diskAlt: "var(--series-alt)",
  net: "var(--series-net)",
  netAlt: "var(--series-cpu)",
  gpu: "var(--series-gpu)",
};

const KB = 1024;
const MB = KB * 1024;

function Stat({ label, value, unit }: { label: string; value: ReactNode; unit?: string }) {
  return (
    <div className="stat">
      <div className="label">{label}</div>
      <div className="value">
        {value}
        {unit && <small>{unit}</small>}
      </div>
    </div>
  );
}

function Bar({ label, right, value, color }: { label: ReactNode; right: ReactNode; value: number; color: string }) {
  return (
    <div className="bar-item">
      <div className="row">
        <span>{label}</span>
        <span className="muted num">{right}</span>
      </div>
      <div className="bar-track" role="meter" aria-valuemin={0} aria-valuemax={100} aria-valuenow={Math.round(value)}>
        <div className="bar-fill" style={{ width: `${Math.min(100, Math.max(0, value))}%`, background: color }} />
      </div>
    </div>
  );
}

export const temp = (v: number | null | undefined) => (v === null || v === undefined ? "—" : `${Math.round(v)} °C`);

/** First temperature sensor on hardware of a kind whose name contains one of `prefer`. */
export function findTemp(hw: Hardware[], kind: string, prefer: string[]): number | null {
  const temps = hw.filter((h) => h.type.startsWith(kind)).flatMap((h) => h.sensors.filter((s) => s.type === "Temperature" && s.value !== null));
  for (const p of prefer) {
    const s = temps.find((t) => t.name.includes(p));
    if (s) return s.value;
  }
  return temps[0]?.value ?? null;
}

interface Tile {
  id: string;
  name: string;
  sub: string;
  series: Series[];
  max: number;
}

interface Props {
  snapshot: Snapshot;
  info: SystemInfo | null;
  intervalMs: number;
  sensors: SensorsPayload | null;
}

export function PerformanceView({ snapshot: s, info, intervalMs, sensors }: Props) {
  const [res, setRes] = useState("cpu");
  const h = s.history;
  const hw = sensors?.hardware ?? [];
  const cpuTemp = findTemp(hw, "Cpu", ["Package", "Tctl", "Core Average", "Core Max"]);
  const gpuTemp = findTemp(hw, "Gpu", ["GPU Core", "Core"]);
  const memPct = (s.memory.used / s.memory.total) * 100;
  const ser = (k: string) => s.series[k] ?? [];

  const diskTiles: Tile[] = s.physicalDisks.map((d) => ({
    id: `disk${d.index}`,
    name: `Disk ${d.index}${d.volumes.length ? ` (${d.volumes.join(" ")})` : ""}`,
    sub: `${d.kind}  ${pct(d.active)}`,
    series: [{ name: "Active time", color: C.disk, values: ser(`disk${d.index}.active`) }],
    max: 100,
  }));
  const netTiles: Tile[] = s.network.interfaces.map((i) => {
    const rx = ser(`net:${i.name}.rx`), tx = ser(`net:${i.name}.tx`);
    return {
      id: `net:${i.name}`,
      name: i.name,
      sub: `↓ ${bits(i.rxPerSec)}  ↑ ${bits(i.txPerSec)}`,
      series: [
        { name: "Receive", color: C.net, values: rx },
        { name: "Send", color: C.netAlt, values: tx },
      ],
      max: niceMax(Math.max(0, ...rx, ...tx), 100 * KB),
    };
  });
  const tiles: Tile[] = [
    { id: "cpu", name: "CPU", sub: `${pct(s.cpu.usage)}  ${ghz(s.cpu.frequencyMhz)}${cpuTemp !== null ? `  ${temp(cpuTemp)}` : ""}`, series: [{ name: "CPU", color: C.cpu, values: h.cpu }], max: 100 },
    { id: "memory", name: "Memory", sub: `${bytes(s.memory.used)} / ${bytes(s.memory.total)} (${pct(memPct)})`, series: [{ name: "Memory", color: C.mem, values: h.memory }], max: 100 },
    ...diskTiles,
    ...netTiles,
    ...(s.gpu
      ? [{ id: "gpu", name: "GPU", sub: `${pct(s.gpu.usage)}${gpuTemp !== null ? `  ${temp(gpuTemp)}` : ""}  ${s.gpu.name}`, series: [{ name: "GPU", color: C.gpu, values: h.gpu }], max: 100 }]
      : []),
  ];
  const current = tiles.find((t) => t.id === res) ?? tiles[0];

  let body: ReactNode;
  let title = current.name;
  let subtitle = "";
  if (current.id === "cpu") {
    subtitle = info?.cpuBrand ?? "";
    const uptime = info ? Math.max(0, s.timestamp / 1000 - info.bootTime) : 0;
    body = (
      <>
        <AreaChart label="% Utilization" series={current.series} max={100} format={(v) => pct(v)} intervalMs={intervalMs} />
        <div className="stats-grid">
          <Stat label="Utilization" value={pct(s.cpu.usage)} />
          <Stat label="Speed" value={ghz(s.cpu.frequencyMhz)} />
          {cpuTemp !== null && <Stat label="Temperature" value={temp(cpuTemp)} />}
          <Stat label="Processes" value={s.cpu.processCount} />
          <Stat label="Up time" value={info ? duration(uptime) : "—"} />
          <Stat label="Cores" value={info?.physicalCores ?? "—"} />
          <Stat label="Logical processors" value={s.cpu.perCore.length} />
        </div>
        <section>
          <h3 className="section-title">Logical processors</h3>
          <div className="cores">
            {s.cpu.perCore.map((v, i) => (
              <div className="core" key={i} title={`CPU ${i}: ${pct(v)}`}>
                <div className="fill" style={{ height: `${Math.min(100, v)}%` }} />
                <span className="lbl">{i}</span>
                <span className="val">{pct(v)}</span>
              </div>
            ))}
          </div>
        </section>
      </>
    );
  } else if (current.id === "memory") {
    subtitle = `${bytes(s.memory.total)} installed`;
    const swapPct = s.memory.swapTotal ? (s.memory.swapUsed / s.memory.swapTotal) * 100 : 0;
    body = (
      <>
        <AreaChart label="Memory usage" series={current.series} max={100} format={(v) => pct(v)} intervalMs={intervalMs} />
        <div className="stats-grid">
          <Stat label="In use" value={bytes(s.memory.used)} />
          <Stat label="Available" value={bytes(s.memory.available)} />
          <Stat label="Total" value={bytes(s.memory.total)} />
          <Stat label="Page file in use" value={bytes(s.memory.swapUsed)} />
        </div>
        <div className="bar-list">
          <Bar label="Physical memory" right={`${bytes(s.memory.used)} of ${bytes(s.memory.total)}`} value={memPct} color={C.mem} />
          <Bar label="Page file" right={`${bytes(s.memory.swapUsed)} of ${bytes(s.memory.swapTotal)}`} value={swapPct} color={C.mem} />
        </div>
      </>
    );
  } else if (current.id.startsWith("disk")) {
    const d = s.physicalDisks.find((x) => `disk${x.index}` === current.id) as PhysicalDisk;
    title = `Disk ${d.index}`;
    subtitle = d.model;
    const r = ser(`disk${d.index}.read`), w = ser(`disk${d.index}.write`);
    const max = niceMax(Math.max(0, ...r, ...w), MB);
    const vols = s.disks.filter((v) => d.volumes.some((l) => v.mountPoint.toUpperCase().startsWith(l)));
    const diskTemp = hw.find((x) => x.type === "Storage" && d.model.toLowerCase().includes(x.name.toLowerCase().split(" ").slice(-2).join(" ")))
      ?.sensors.find((x) => x.type === "Temperature")?.value;
    body = (
      <>
        <AreaChart label="Active time" series={current.series} max={100} format={(v) => pct(v)} intervalMs={intervalMs} height={160} />
        <AreaChart
          label="Transfer rate"
          series={[{ name: "Read", color: C.disk, values: r }, { name: "Write", color: C.diskAlt, values: w }]}
          max={max} format={rate} intervalMs={intervalMs} height={160}
        />
        <div className="legend"><span><i style={{ background: C.disk }} />Read</span><span><i style={{ background: C.diskAlt }} />Write</span></div>
        <div className="stats-grid">
          <Stat label="Active time" value={pct(d.active)} />
          <Stat label="Average response" value={d.avgResponseMs.toFixed(1)} unit=" ms" />
          <Stat label="Read speed" value={rate(d.readPerSec)} />
          <Stat label="Write speed" value={rate(d.writePerSec)} />
          <Stat label="Capacity" value={bytes(d.size)} />
          <Stat label="Type" value={d.kind} unit={` · ${d.bus}`} />
          {diskTemp != null && <Stat label="Temperature" value={temp(diskTemp)} />}
        </div>
        {vols.length > 0 && (
          <section>
            <h3 className="section-title">Volumes</h3>
            <div className="bar-list">
              {vols.map((v) => (
                <Bar
                  key={v.mountPoint}
                  label={<>{v.mountPoint} <span className="muted">{v.name || "Local Disk"} · {v.fileSystem}</span></>}
                  right={`${bytes(v.available)} free of ${bytes(v.total)}`}
                  value={v.total ? ((v.total - v.available) / v.total) * 100 : 0}
                  color={C.disk}
                />
              ))}
            </div>
          </section>
        )}
      </>
    );
  } else if (current.id.startsWith("net:")) {
    const i = s.network.interfaces.find((x) => `net:${x.name}` === current.id)!;
    subtitle = i.mac;
    body = (
      <>
        <AreaChart label="Throughput" series={current.series} max={current.max} format={bits} intervalMs={intervalMs} />
        <div className="legend"><span><i style={{ background: C.net }} />Receive</span><span><i style={{ background: C.netAlt }} />Send</span></div>
        <div className="stats-grid">
          <Stat label="Receive" value={bits(i.rxPerSec)} />
          <Stat label="Send" value={bits(i.txPerSec)} />
          <Stat label="Received since boot" value={bytes(i.totalRx)} />
          <Stat label="Sent since boot" value={bytes(i.totalTx)} />
        </div>
      </>
    );
  } else if (current.id === "gpu" && s.gpu) {
    const g = s.gpu;
    subtitle = g.name;
    const gpuHw = hw.filter((x) => x.type.startsWith("Gpu")).flatMap((x) => x.sensors);
    const hot = gpuHw.find((x) => x.type === "Temperature" && /hot ?spot/i.test(x.name))?.value;
    const fan = gpuHw.find((x) => x.type === "Fan")?.value;
    body = (
      <>
        <AreaChart label="Busiest engine utilization" series={current.series} max={100} format={(v) => pct(v)} intervalMs={intervalMs} />
        <div className="stats-grid">
          <Stat label="Utilization" value={pct(g.usage)} />
          {gpuTemp !== null && <Stat label="Temperature" value={temp(gpuTemp)} />}
          {hot != null && <Stat label="Hot spot" value={temp(hot)} />}
          {fan != null && <Stat label="Fan" value={Math.round(fan)} unit=" RPM" />}
          <Stat label="Dedicated memory" value={bytes(g.dedicatedUsed)} unit={g.dedicatedTotal ? ` / ${bytes(g.dedicatedTotal)}` : undefined} />
          <Stat label="Shared memory" value={bytes(g.sharedUsed)} />
        </div>
        <section>
          <h3 className="section-title">Engines</h3>
          <div className="bar-list">
            {g.engines.map((e) => (
              <Bar key={e.name} label={e.name} right={pct(e.usage)} value={e.usage} color={C.gpu} />
            ))}
          </div>
        </section>
      </>
    );
  }

  return (
    <>
      <header className="page-header" data-tauri-drag-region>
        <h1>Performance</h1>
      </header>
      <div className="perf">
        <div className="perf-list" role="tablist" aria-label="Resources" aria-orientation="vertical"
          onKeyDown={(e) => {
            if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return;
            e.preventDefault();
            const i = tiles.findIndex((t) => t.id === current.id);
            const n = tiles[(i + (e.key === "ArrowDown" ? 1 : -1) + tiles.length) % tiles.length];
            setRes(n.id);
            (e.currentTarget.querySelector(`[data-id="${CSS.escape(n.id)}"]`) as HTMLElement | null)?.focus();
          }}
        >
          {tiles.map((t) => (
            <button key={t.id} data-id={t.id} className="perf-tile" role="tab" aria-selected={t.id === current.id}
              tabIndex={t.id === current.id ? 0 : -1} onClick={() => setRes(t.id)}>
              <div className="spark">
                <Sparkline series={t.series} max={t.max} />
              </div>
              <div style={{ minWidth: 0 }}>
                <div className="t-name">{t.name}</div>
                <div className="t-sub ellipsis">{t.sub}</div>
              </div>
            </button>
          ))}
          {!s.gpu && <div className="faint" style={{ padding: "8px 10px", font: "var(--text-caption)" }}>GPU counters are not available on this system.</div>}
        </div>
        <section className="perf-detail" role="tabpanel" aria-label={title}>
          <div className="perf-detail-head">
            <h2>{title}</h2>
            <span className="sub">{subtitle}</span>
          </div>
          {body}
        </section>
      </div>
    </>
  );
}
