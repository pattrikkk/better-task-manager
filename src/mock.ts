// Browser-only preview backend: generated sample data so the interface can be
// developed with `npm run dev` outside Tauri. Never loaded inside the app.
import type { Backend } from "./backend";
import type {
  FanMode, History, LimitStatus, OverlayPayload, OverlaySettings, ProcessDetails, ProcessRow, SensorsPayload,
  Settings, Snapshot, SystemInfo,
} from "./types";

const GB = 1024 ** 3;
const MB = 1024 ** 2;
const CORES = 16;
const LEN = 60;

const NAMES = [
  "System", "Registry", "smss.exe", "csrss.exe", "wininit.exe", "services.exe", "lsass.exe",
  "svchost.exe", "svchost.exe", "svchost.exe", "svchost.exe", "dwm.exe", "explorer.exe",
  "chrome.exe", "chrome.exe", "chrome.exe", "chrome.exe", "Code.exe", "Code.exe", "Spotify.exe",
  "Discord.exe", "Teams.exe", "OneDrive.exe", "SearchHost.exe", "StartMenuExperienceHost.exe",
  "RuntimeBroker.exe", "ShellExperienceHost.exe", "ctfmon.exe", "audiodg.exe", "MsMpEng.exe",
  "steam.exe", "node.exe", "powershell.exe", "WindowsTerminal.exe", "task-manager.exe",
  "msedgewebview2.exe", "msedgewebview2.exe", "nvcontainer.exe", "Widgets.exe", "PhoneExperienceHost.exe",
];
const CRITICAL = new Set([
  "system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "services.exe", "lsass.exe",
  "svchost.exe", "dwm.exe", "audiodg.exe", "msmpeng.exe",
]);

const APPS: Record<string, string> = {
  "explorer.exe": "File Explorer",
  "chrome.exe": "Google Chrome",
  "Code.exe": "Visual Studio Code",
  "Spotify.exe": "Spotify Premium",
  "Discord.exe": "Discord",
  "WindowsTerminal.exe": "Windows Terminal",
  "task-manager.exe": "Task Manager",
};
const seenApp = new Set<string>();

const walk = (v: number, step: number, lo: number, hi: number) =>
  Math.min(hi, Math.max(lo, v + (Math.random() - 0.5) * step));

export function mockBackend(): Backend {
  const now = Math.floor(Date.now() / 1000);
  let procs: ProcessRow[] = NAMES.map((name, i) => ({
    pid: i === 0 ? 4 : 400 + i * 52,
    parentPid: i === 0 ? null : 4,
    name,
    cpu: Math.random() * 3,
    memory: (5 + Math.random() * 400) * MB,
    diskPerSec: 0,
    gpu: 0,
    status: "Run",
    startTime: now - Math.floor(Math.random() * 40000),
    protected: CRITICAL.has(name.toLowerCase()) || name === "task-manager.exe",
    exe: CRITICAL.has(name.toLowerCase()) ? `C:\\Windows\\System32\\${name}` : `C:\\Program Files\\Sample\\${name}`,
    windowTitle: APPS[name] && !seenApp.has(name) && seenApp.add(name) ? APPS[name] : null,
    session: CRITICAL.has(name.toLowerCase()) ? 0 : 1,
    user: CRITICAL.has(name.toLowerCase()) ? "SYSTEM" : "preview",
    threads: 4 + (i % 30),
  }));
  const series: Record<string, number[]> = {};
  const pushS = (k: string, v: number) => push((series[k] ??= []), v);
  let cores = Array.from({ length: CORES }, () => Math.random() * 30);
  let mem = 0.52;
  let rx = 200_000;
  let tx = 40_000;
  let dr = 2 * MB;
  let dw = 1 * MB;
  let gpu = 12;
  const hist: History = { cpu: [], memory: [], diskRead: [], diskWrite: [], netRx: [], netTx: [], gpu: [] };
  const push = <T,>(a: T[], v: T) => { a.push(v); if (a.length > LEN) a.shift(); };
  let paused = false;
  let interval = 1000;
  let latest: Snapshot | null = null;

  function sample(): Snapshot {
    cores = cores.map((c) => walk(c, 18, 1, 100));
    const cpu = cores.reduce((a, b) => a + b, 0) / CORES;
    mem = walk(mem, 0.01, 0.35, 0.9);
    rx = walk(rx, 400_000, 0, 6_000_000);
    tx = walk(tx, 80_000, 0, 900_000);
    dr = walk(dr, 6 * MB, 0, 80 * MB);
    dw = walk(dw, 4 * MB, 0, 60 * MB);
    gpu = walk(gpu, 10, 0, 100);
    procs = procs.map((p) => ({
      ...p,
      cpu: walk(p.cpu, p.name === "chrome.exe" || p.name === "Code.exe" ? 4 : 0.6, 0, 40),
      memory: walk(p.memory, 4 * MB, 2 * MB, 2 * GB),
      diskPerSec: Math.random() < 0.15 ? Math.random() * 3 * MB : 0,
      gpu: p.name === "dwm.exe" || p.name === "chrome.exe" ? walk(p.gpu ?? 0, 6, 0, 60) : 0,
    }));
    push(hist.cpu, cpu);
    push(hist.memory, mem * 100);
    push(hist.diskRead, dr);
    push(hist.diskWrite, dw);
    push(hist.netRx, rx);
    push(hist.netTx, tx);
    push(hist.gpu, gpu);
    const disks = [
      { index: 0, model: "WDC WD10EZEX-00BBHA0", kind: "HDD", bus: "SATA", size: 1000 * GB, volumes: ["D:"], readPerSec: dr * 0.1, writePerSec: dw * 0.05, active: Math.min(100, dr / MB / 4), avgResponseMs: 8.2 },
      { index: 1, model: "Samsung SSD 860 EVO 500GB", kind: "SSD", bus: "SATA", size: 500 * GB, volumes: ["E:"], readPerSec: dr * 0.2, writePerSec: dw * 0.1, active: Math.min(100, dr / MB / 10), avgResponseMs: 0.6 },
      { index: 2, model: "Samsung SSD 970 EVO 1TB", kind: "SSD (NVMe)", bus: "NVMe", size: 1000 * GB, volumes: ["C:"], readPerSec: dr * 0.7, writePerSec: dw * 0.85, active: Math.min(100, (dr + dw) / MB), avgResponseMs: 0.2 },
    ];
    for (const d of disks) {
      pushS(`disk${d.index}.read`, d.readPerSec);
      pushS(`disk${d.index}.write`, d.writePerSec);
      pushS(`disk${d.index}.active`, d.active);
    }
    pushS("net:Ethernet.rx", rx);
    pushS("net:Ethernet.tx", tx);
    pushS("net:Wi-Fi.rx", rx * 0.02);
    pushS("net:Wi-Fi.tx", tx * 0.02);
    const total = 32 * GB;
    return {
      timestamp: Date.now(),
      cpu: { usage: cpu, perCore: cores, frequencyMhz: 3700, processCount: procs.length },
      memory: { total, used: total * mem, available: total * (1 - mem), swapTotal: 8 * GB, swapUsed: 1.2 * GB },
      disks: [
        { name: "Windows", mountPoint: "C:\\", fileSystem: "NTFS", kind: "SSD", total: 1000 * GB, available: 412 * GB, removable: false },
        { name: "Data", mountPoint: "D:\\", fileSystem: "NTFS", kind: "HDD", total: 2000 * GB, available: 1300 * GB, removable: false },
      ],
      diskIo: { readPerSec: dr, writePerSec: dw },
      diskActive: Math.min(100, (dr + dw) / MB),
      network: {
        rxPerSec: rx,
        txPerSec: tx,
        interfaces: [
          { name: "Ethernet", rxPerSec: rx, txPerSec: tx, totalRx: 12 * GB, totalTx: 2 * GB, mac: "00:1A:2B:3C:4D:5E" },
          { name: "Wi-Fi", rxPerSec: 0, txPerSec: 0, totalRx: 300 * MB, totalTx: 40 * MB, mac: "00:1A:2B:3C:4D:5F" },
        ],
      },
      gpu: {
        name: "Sample Graphics Adapter",
        usage: gpu,
        engines: [
          { name: "3D", usage: gpu },
          { name: "Copy", usage: gpu * 0.2 },
          { name: "Video Decode", usage: gpu * 0.1 },
          { name: "Video Encode", usage: 0 },
        ],
        dedicatedUsed: 3.1 * GB,
        dedicatedTotal: 8 * GB,
        sharedUsed: 0.4 * GB,
      },
      processes: procs,
      history: structuredClone(hist),
      physicalDisks: disks,
      series: structuredClone(series),
      foregroundPid: procs.find((p) => p.name === "Code.exe")?.pid ?? null,
    };
  }

  for (let i = 0; i < LEN; i++) latest = sample();
  const listeners = new Set<(s: Snapshot) => void>();
  const tick = () => {
    if (!paused) {
      latest = sample();
      listeners.forEach((l) => l(latest!));
    }
    setTimeout(tick, interval);
  };
  setTimeout(tick, interval);

  const info: SystemInfo = {
    hostName: "PREVIEW-PC",
    osName: "Windows 11 Pro",
    osVersion: "24H2",
    kernelVersion: "26100",
    cpuBrand: "Sample 16-Core Processor",
    logicalCores: CORES,
    physicalCores: 8,
    bootTime: now - 3 * 86400 - 5000,
  };

  const overlay: OverlaySettings = {
    visible: false,
    hotkey: "Ctrl+Shift+O",
    position: "topLeft",
    metrics: ["fps", "cpu", "cpuTemp", "gpu", "gpuTemp", "ram"],
    opacity: 0.85,
    scale: 1,
  };
  const settings: Settings = { overlay, fans: {}, alwaysOnTop: false, updateMs: 1000 };
  const fans: Record<string, FanMode> = {
    "/lpc/nct6798d/0/control/1": { mode: "curve", sensor: "/intelcpu/0/temperature/0", points: [[30, 25], [50, 35], [70, 60], [85, 100]] },
  };
  let cpuT = 48;
  let gpuT = 52;
  const sensors = (): SensorsPayload => {
    cpuT = walk(cpuT, 3, 35, 85);
    gpuT = walk(gpuT, 2, 35, 80);
    const ctl = (i: number, v: number) => ({
      id: `/lpc/nct6798d/0/control/${i}`, name: `Fan #${i + 1}`, type: "Control", value: v, min: 0, max: 100,
      control: { mode: fans[`/lpc/nct6798d/0/control/${i}`] ? "Software" : "Default", software: null, minValue: 0, maxValue: 100 },
    });
    return {
      status: { state: "running", error: null, elevated: true, pawnioInstalled: true },
      fans,
      hardware: [
        { id: "/intelcpu/0", name: "Sample 16-Core Processor", type: "Cpu", sensors: [
          { id: "/intelcpu/0/temperature/0", name: "CPU Package", type: "Temperature", value: cpuT, min: 34, max: 88, control: null },
          { id: "/intelcpu/0/temperature/1", name: "Core Max", type: "Temperature", value: cpuT + 3, min: 35, max: 91, control: null },
          { id: "/intelcpu/0/power/0", name: "CPU Package", type: "Power", value: 42, min: 8, max: 95, control: null },
        ] },
        { id: "/gpu-amd/0", name: "Sample Graphics Adapter", type: "GpuAmd", sensors: [
          { id: "/gpu-amd/0/temperature/0", name: "GPU Core", type: "Temperature", value: gpuT, min: 30, max: 75, control: null },
          { id: "/gpu-amd/0/temperature/1", name: "GPU Hot Spot", type: "Temperature", value: gpuT + 8, min: 33, max: 86, control: null },
          { id: "/gpu-amd/0/fan/0", name: "GPU Fan", type: "Fan", value: 1100, min: 0, max: 2200, control: null },
          { id: "/gpu-amd/0/control/0", name: "GPU Fan", type: "Control", value: 32, min: 0, max: 60, control: { mode: "Default", software: null, minValue: 0, maxValue: 100 } },
        ] },
        { id: "/lpc/nct6798d/0", name: "Nuvoton NCT6798D", type: "SuperIO", sensors: [
          { id: "/lpc/nct6798d/0/temperature/0", name: "Motherboard", type: "Temperature", value: 36, min: 33, max: 40, control: null },
          { id: "/lpc/nct6798d/0/fan/0", name: "CPU Fan", type: "Fan", value: 900 + cpuT * 10, min: 600, max: 1800, control: null },
          { id: "/lpc/nct6798d/0/fan/1", name: "Chassis Fan #1", type: "Fan", value: 820, min: 700, max: 1200, control: null },
          { id: "/lpc/nct6798d/0/fan/2", name: "Chassis Fan #2", type: "Fan", value: 0, min: 0, max: 0, control: null },
          ctl(0, 40), ctl(1, 35), ctl(2, 35),
        ] },
      ],
    };
  };
  const limits: Record<string, LimitStatus> = {};
  const sensorListeners = new Set<(s: SensorsPayload) => void>();
  setInterval(() => { const v = sensors(); sensorListeners.forEach((l) => l(v)); }, 1000);
  const ok = async () => {};

  return {
    preview: true,
    onSnapshot: async (cb) => {
      listeners.add(cb);
      return () => listeners.delete(cb);
    },
    onSensors: async (cb) => {
      sensorListeners.add(cb);
      return () => sensorListeners.delete(cb);
    },
    onOverlay: async (cb) => {
      const t = setInterval(() => {
        const p: OverlayPayload = {
          fps: 140 + Math.random() * 20, fpsApp: "game.exe", fpsError: null, cpu: latest!.cpu.usage, gpu: 88, ram: 52,
          ramUsed: 16 * GB, cpuTemp: cpuT, gpuTemp: gpuT, vramUsed: 6 * GB, netRx: rx, netTx: tx, settings: overlay,
        };
        cb(p);
      }, 1000);
      return () => clearInterval(t);
    },
    onOverlayVisible: async () => () => {},
    endProcessTree: async () => 3,
    getProcessFlags: async (pid) => ({ priority: "normal", efficiency: pid % 3 === 0, suspended: false }),
    setPriority: ok,
    setEfficiency: ok,
    setSuspended: ok,
    openFileLocation: ok,
    showProperties: ok,
    searchOnline: ok,
    getIcons: async (paths) => Object.fromEntries(paths.map((p) => [p, null])),
    getDefaultIcon: async () => null,
    listServices: async () =>
      ["AudioSrv|Windows Audio", "BITS|Background Intelligent Transfer Service", "Dhcp|DHCP Client", "Spooler|Print Spooler", "WSearch|Windows Search", "wuauserv|Windows Update"].map((x, i) => {
        const [name, displayName] = x.split("|");
        return { name, displayName, state: i % 3 === 2 ? "Stopped" : "Running", pid: i % 3 === 2 ? 0 : 1200 + i, startType: i % 2 ? "Manual" : "Automatic" };
      }),
    serviceAction: ok,
    listStartup: async () => [
      { id: "HKCU Run|Discord", name: "Discord", command: "\"C:\\Users\\preview\\AppData\\Local\\Discord\\Update.exe\" --processStart Discord.exe", path: null, publisher: "Discord Inc.", enabled: true, source: "HKCU Run" },
      { id: "HKCU Run|Spotify", name: "Spotify", command: "C:\\Users\\preview\\AppData\\Roaming\\Spotify\\Spotify.exe /minimized", path: null, publisher: "Spotify AB", enabled: false, source: "HKCU Run" },
      { id: "HKLM Run|SecurityHealth", name: "SecurityHealth", command: "%windir%\\system32\\SecurityHealthSystray.exe", path: null, publisher: "Microsoft Corporation", enabled: true, source: "HKLM Run" },
    ],
    setStartupEnabled: ok,
    listUsers: async () => [
      { session: { id: 1, user: "preview", station: "Console", state: "Active" }, cpu: latest!.cpu.usage * 0.7, memory: 9 * GB, diskPerSec: 2 * MB, processes: 180 },
    ],
    isElevated: async () => true,
    getSensors: async () => sensors(),
    setFanMode: async (control, mode) => {
      if (!mode || mode.mode === "auto") delete fans[control];
      else fans[control] = mode;
    },
    restartHardwareHelper: ok,
    installPawnio: async () => true,
    getNetLimits: async () => [Object.values(limits).map((l) => ({ ...l, downRate: l.limit.down ? l.limit.down * 0.9 : 0, upRate: 0 })), null],
    setNetLimit: async (app, down, up) => {
      if (down === null && up === null) delete limits[app];
      else limits[app] = { app, limit: { down, up }, downRate: 0, upRate: 0, dropped: 0 };
    },
    getSettings: async () => settings,
    // Preview: follow the browser's color scheme with the default Windows blue.
    getSystemTheme: async () => previewTheme(),
    onTheme: async (cb) => {
      const mq = window.matchMedia("(prefers-color-scheme: dark)");
      const fn = () => cb(previewTheme());
      mq.addEventListener("change", fn);
      return () => mq.removeEventListener("change", fn);
    },
    setOverlaySettings: async (o) => { settings.overlay = o; Object.assign(overlay, o); },
    toggleOverlay: async () => (overlay.visible = !overlay.visible),
    setAlwaysOnTop: async (on) => { settings.alwaysOnTop = on; },
    getSnapshot: async () => latest,
    getSystemInfo: async () => info,
    getProcessDetails: async (pid): Promise<ProcessDetails> => {
      const p = procs.find((x) => x.pid === pid);
      if (!p) throw "The process has already exited.";
      return {
        pid: p.pid,
        parentPid: p.parentPid,
        parentName: p.parentPid ? "System" : null,
        name: p.name,
        exe: `C:\\Program Files\\Sample\\${p.name}`,
        cwd: "C:\\Users\\preview",
        commandLine: [`C:\\Program Files\\Sample\\${p.name}`, "--type=renderer"],
        user: p.protected ? "SYSTEM" : "preview",
        status: p.status,
        startTime: p.startTime,
        runTime: Math.floor(Date.now() / 1000) - p.startTime,
        cpu: p.cpu,
        memory: p.memory,
        virtualMemory: p.memory * 3,
        diskReadTotal: 120 * MB,
        diskWriteTotal: 40 * MB,
        children: 2,
        protected: p.protected,
        protectedReason: p.protected ? "Critical Windows process. Ending it can crash or sign out the system." : null,
      };
    },
    endProcess: async (pid) => {
      const p = procs.find((x) => x.pid === pid);
      if (!p) throw "The process has already exited.";
      if (p.protected) throw "Task Manager will not touch this process.";
      procs = procs.filter((x) => x.pid !== pid);
    },
    setUpdateInterval: async (ms) => (interval = Math.min(5000, Math.max(500, ms))),
    setPaused: async (v) => { paused = v; },
  };
}

function previewTheme() {
  const dark = window.matchMedia("(prefers-color-scheme: dark)").matches;
  return { dark, accent: dark ? "#4cc2ff" : "#005fb8", accentBase: "#0078d4" };
}
