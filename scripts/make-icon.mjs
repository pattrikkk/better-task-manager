// Renders the Task Manager app icon (rounded tile + rising usage line) to a 1024px PNG
// with no dependencies. Then: npx tauri icon app-icon.png
import { deflateSync } from "node:zlib";
import { writeFileSync } from "node:fs";

const S = 1024;
const px = new Uint8Array(S * S * 4);
const pts = [[220, 700], [420, 470], [600, 600], [804, 320]];
const R = 210, M = 40, LW = 46;

function segDist(x, y, [ax, ay], [bx, by]) {
  const dx = bx - ax, dy = by - ay;
  const t = Math.max(0, Math.min(1, ((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy)));
  return Math.hypot(x - ax - t * dx, y - ay - t * dy);
}
function roundRectDist(x, y) {
  const cx = Math.max(M + R, Math.min(S - M - R, x));
  const cy = Math.max(M + R, Math.min(S - M - R, y));
  return Math.hypot(x - cx, y - cy) - R;
}
for (let y = 0; y < S; y++) {
  for (let x = 0; x < S; x++) {
    const i = (y * S + x) * 4;
    const tile = Math.max(0, Math.min(1, 0.5 - roundRectDist(x + 0.5, y + 0.5)));
    if (!tile) continue;
    // Vertical gradient #1c1c1e -> #0b0b0c
    const g = y / S;
    let r = 28 - 17 * g, gg = 28 - 17 * g, b = 30 - 18 * g;
    let d = Infinity;
    for (let k = 0; k < pts.length - 1; k++) d = Math.min(d, segDist(x + 0.5, y + 0.5, pts[k], pts[k + 1]));
    const line = Math.max(0, Math.min(1, LW / 2 + 0.5 - d));
    const glow = Math.max(0, 1 - d / 140) ** 2 * 0.35;
    const [lr, lg, lb] = [41, 151, 255];
    const a = Math.min(1, line + glow);
    r = r * (1 - a) + lr * a; gg = gg * (1 - a) + lg * a; b = b * (1 - a) + lb * a;
    px[i] = r; px[i + 1] = gg; px[i + 2] = b; px[i + 3] = 255 * tile;
  }
}
const raw = Buffer.alloc((S * 4 + 1) * S);
for (let y = 0; y < S; y++) { raw[y * (S * 4 + 1)] = 0; Buffer.from(px.buffer, y * S * 4, S * 4).copy(raw, y * (S * 4 + 1) + 1); }
const crcTable = Array.from({ length: 256 }, (_, n) => { let c = n; for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1; return c >>> 0; });
const crc = (buf) => { let c = 0xffffffff; for (const v of buf) c = crcTable[(c ^ v) & 255] ^ (c >>> 8); return (c ^ 0xffffffff) >>> 0; };
const chunk = (type, data) => { const len = Buffer.alloc(4); len.writeUInt32BE(data.length); const td = Buffer.concat([Buffer.from(type), data]); const c = Buffer.alloc(4); c.writeUInt32BE(crc(td)); return Buffer.concat([len, td, c]); };
const ihdr = Buffer.alloc(13); ihdr.writeUInt32BE(S, 0); ihdr.writeUInt32BE(S, 4); ihdr[8] = 8; ihdr[9] = 6;
writeFileSync(process.argv[2] ?? "app-icon.png", Buffer.concat([Buffer.from([137, 80, 78, 71, 13, 10, 26, 10]), chunk("IHDR", ihdr), chunk("IDAT", deflateSync(raw)), chunk("IEND", Buffer.alloc(0))]));
