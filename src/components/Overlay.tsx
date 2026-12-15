import { useEffect, useState } from "react";
import { backend } from "../backend";
import { bits, bytes, pct } from "../format";
import type { OverlayPayload } from "../types";
import { temp } from "./PerformanceView";

/** Contents of the transparent, click-through overlay window. */
export function Overlay() {
  const [d, setD] = useState<OverlayPayload | null>(null);
  useEffect(() => {
    document.documentElement.classList.add("overlay-root");
    let un: (() => void) | undefined;
    backend().then(async (b) => (un = await b.onOverlay(setD)));
    return () => un?.();
  }, []);
  if (!d) return null;
  const o = d.settings;
  const rows: Record<string, [string, string, string?]> = {
    fps: ["FPS", d.fps !== null ? String(Math.round(d.fps)) : "—", d.fps === null ? (d.fpsError ? "needs admin" : undefined) : undefined],
    cpu: ["CPU", pct(d.cpu), o.metrics.includes("cpuTemp") ? temp(d.cpuTemp) : undefined],
    cpuTemp: ["CPU", temp(d.cpuTemp)],
    gpu: ["GPU", d.gpu === null ? "—" : pct(d.gpu), o.metrics.includes("gpuTemp") ? temp(d.gpuTemp) : undefined],
    gpuTemp: ["GPU", temp(d.gpuTemp)],
    vram: ["VRAM", d.vramUsed === null ? "—" : bytes(d.vramUsed)],
    ram: ["RAM", `${pct(d.ram)}`, bytes(d.ramUsed)],
    net: ["NET", `↓ ${bits(d.netRx)}`, `↑ ${bits(d.netTx)}`],
  };
  return (
    <div className="ovl" style={{ background: `rgba(10,10,12,${o.opacity})`, fontSize: 14 * o.scale }}>
      {o.metrics
        // A temperature shares its row with the usage when both are shown.
        .filter((m) => !(m === "cpuTemp" && o.metrics.includes("cpu")) && !(m === "gpuTemp" && o.metrics.includes("gpu")))
        .map((m) => {
        const [k, v, extra] = rows[m];
        return (
          <div className={`ovl-row ovl-${m}`} key={m}>
            <span className="ovl-k">{k}</span>
            <span className="ovl-v">{v}</span>
            {extra && <span className="ovl-x">{extra}</span>}
          </div>
        );
      })}
    </div>
  );
}
