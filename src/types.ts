// Mirrors src-tauri/src/engine/model.rs. Units: bytes, bytes/s, percent 0–100.

export interface Snapshot {
  timestamp: number;
  cpu: CpuStats;
  memory: MemoryStats;
  disks: DiskStats[];
  diskIo: IoRate;
  diskActive: number | null;
  network: NetworkStats;
  gpu: GpuStats | null;
  processes: ProcessRow[];
  history: History;
  physicalDisks: PhysicalDisk[];
  /** Rolling series: "disk{n}.read|write|active", "net:{adapter}.rx|tx". */
  series: Record<string, number[]>;
  foregroundPid: number | null;
}

export interface PhysicalDisk {
  index: number;
  model: string;
  kind: string;
  bus: string;
  size: number;
  volumes: string[];
  readPerSec: number;
  writePerSec: number;
  active: number;
  avgResponseMs: number;
}

export interface CpuStats {
  usage: number;
  perCore: number[];
  frequencyMhz: number;
  processCount: number;
}

export interface MemoryStats {
  total: number;
  used: number;
  available: number;
  swapTotal: number;
  swapUsed: number;
}

export interface DiskStats {
  name: string;
  mountPoint: string;
  fileSystem: string;
  kind: string;
  total: number;
  available: number;
  removable: boolean;
}

export interface IoRate {
  readPerSec: number;
  writePerSec: number;
}

export interface NetworkStats {
  rxPerSec: number;
  txPerSec: number;
  interfaces: InterfaceStats[];
}

export interface InterfaceStats {
  name: string;
  rxPerSec: number;
  txPerSec: number;
  totalRx: number;
  totalTx: number;
  mac: string;
}

export interface GpuStats {
  name: string;
  usage: number;
  engines: { name: string; usage: number }[];
  dedicatedUsed: number;
  dedicatedTotal: number | null;
  sharedUsed: number;
}

export interface ProcessRow {
  pid: number;
  parentPid: number | null;
  name: string;
  cpu: number;
  memory: number;
  diskPerSec: number;
  gpu: number | null;
  status: string;
  startTime: number;
  protected: boolean;
  exe: string | null;
  windowTitle: string | null;
  session: number | null;
  user: string | null;
  threads: number | null;
}

export interface ProcessDetails {
  pid: number;
  parentPid: number | null;
  parentName: string | null;
  name: string;
  exe: string | null;
  cwd: string | null;
  commandLine: string[];
  user: string | null;
  status: string;
  startTime: number;
  runTime: number;
  cpu: number;
  memory: number;
  virtualMemory: number;
  diskReadTotal: number;
  diskWriteTotal: number;
  children: number;
  protected: boolean;
  protectedReason: string | null;
}

export interface SystemInfo {
  hostName: string;
  osName: string;
  osVersion: string;
  kernelVersion: string;
  cpuBrand: string;
  logicalCores: number;
  physicalCores: number | null;
  bootTime: number;
}

export interface History {
  cpu: number[];
  memory: number[];
  diskRead: number[];
  diskWrite: number[];
  netRx: number[];
  netTx: number[];
  gpu: number[];
}

export type Priority = "realtime" | "high" | "aboveNormal" | "normal" | "belowNormal" | "low";

export interface ProcessFlags {
  priority: Priority | null;
  efficiency: boolean;
  suspended: boolean;
}

// ---- Sensors and fans (src-tauri/src/hw.rs) ----

export interface ControlInfo {
  mode: string;
  software: number | null;
  minValue: number | null;
  maxValue: number | null;
}

export interface Sensor {
  id: string;
  name: string;
  type: string;
  value: number | null;
  min: number | null;
  max: number | null;
  control: ControlInfo | null;
}

export interface Hardware {
  id: string;
  name: string;
  type: string;
  sensors: Sensor[];
}

export type FanMode =
  | { mode: "auto" }
  | { mode: "fixed"; percent: number }
  | { mode: "curve"; sensor: string; points: [number, number][] };

export interface HwStatus {
  state: "starting" | "running" | "error" | "missing" | "";
  error: string | null;
  elevated: boolean;
  pawnioInstalled: boolean;
}

export interface SensorsPayload {
  status: HwStatus;
  hardware: Hardware[];
  fans: Record<string, FanMode>;
}

// ---- Services, startup, users ----

export interface Service {
  name: string;
  displayName: string;
  state: string;
  pid: number;
  startType: string;
}

export interface StartupItem {
  id: string;
  name: string;
  command: string;
  path: string | null;
  publisher: string;
  enabled: boolean;
  source: string;
}

export interface UserRow {
  session: { id: number; user: string; station: string; state: string };
  cpu: number;
  memory: number;
  diskPerSec: number;
  processes: number;
}

// ---- Network limits ----

export interface Limit {
  down: number | null;
  up: number | null;
}

export interface LimitStatus {
  app: string;
  limit: Limit;
  downRate: number;
  upRate: number;
  dropped: number;
}

// ---- Settings and overlay ----

export type OverlayMetric = "fps" | "cpu" | "cpuTemp" | "gpu" | "gpuTemp" | "vram" | "ram" | "net";

export interface OverlaySettings {
  visible: boolean;
  hotkey: string;
  position: "topLeft" | "topRight" | "bottomLeft" | "bottomRight";
  metrics: OverlayMetric[];
  opacity: number;
  scale: number;
}

export interface Settings {
  overlay: OverlaySettings;
  fans: Record<string, FanMode>;
  alwaysOnTop: boolean;
  updateMs: number;
}

export interface OverlayPayload {
  fps: number | null;
  fpsApp: string | null;
  fpsError: string | null;
  cpu: number;
  gpu: number | null;
  ram: number;
  ramUsed: number;
  cpuTemp: number | null;
  gpuTemp: number | null;
  vramUsed: number | null;
  netRx: number;
  netTx: number;
  settings: OverlaySettings;
}

/** Windows' light/dark app mode and accent color. */
export interface SystemTheme {
  dark: boolean;
  /** Accent as Windows shows it on this background ("#rrggbb"). */
  accent: string;
  accentBase: string;
}
