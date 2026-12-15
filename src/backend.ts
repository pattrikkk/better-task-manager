// The only bridge between the interface and the Rust side. Components call
// these functions; they never touch Tauri APIs directly.
import type {
  FanMode, LimitStatus, OverlayPayload, OverlaySettings, Priority, ProcessDetails, ProcessFlags,
  SensorsPayload, Service, Settings, Snapshot, StartupItem, SystemInfo, SystemTheme, UserRow,
} from "./types";

type Unlisten = () => void;

export interface Backend {
  /** True when running in a plain browser with generated sample data. */
  preview: boolean;
  onSnapshot(cb: (s: Snapshot) => void): Promise<Unlisten>;
  onSensors(cb: (s: SensorsPayload) => void): Promise<Unlisten>;
  onOverlay(cb: (s: OverlayPayload) => void): Promise<Unlisten>;
  onOverlayVisible(cb: (visible: boolean) => void): Promise<Unlisten>;
  getSnapshot(): Promise<Snapshot | null>;
  getSystemInfo(): Promise<SystemInfo>;
  getProcessDetails(pid: number): Promise<ProcessDetails>;
  endProcess(pid: number, startTime: number): Promise<void>;
  endProcessTree(pid: number, startTime: number): Promise<number>;
  getProcessFlags(pid: number, startTime: number): Promise<ProcessFlags>;
  setPriority(pid: number, startTime: number, priority: Priority): Promise<void>;
  setEfficiency(pid: number, startTime: number, on: boolean): Promise<void>;
  setSuspended(pid: number, startTime: number, suspend: boolean): Promise<void>;
  openFileLocation(path: string): Promise<void>;
  showProperties(path: string): Promise<void>;
  searchOnline(name: string): Promise<void>;
  getIcons(paths: string[]): Promise<Record<string, string | null>>;
  getDefaultIcon(): Promise<string | null>;
  setUpdateInterval(ms: number): Promise<number>;
  setPaused(paused: boolean): Promise<void>;
  listServices(): Promise<Service[]>;
  serviceAction(name: string, action: "start" | "stop" | "restart"): Promise<void>;
  listStartup(): Promise<StartupItem[]>;
  setStartupEnabled(id: string, enabled: boolean): Promise<void>;
  listUsers(): Promise<UserRow[]>;
  isElevated(): Promise<boolean>;
  getSensors(): Promise<SensorsPayload>;
  setFanMode(control: string, mode: FanMode | null): Promise<void>;
  restartHardwareHelper(): Promise<void>;
  installPawnio(): Promise<boolean>;
  getNetLimits(): Promise<[LimitStatus[], string | null]>;
  setNetLimit(app: string, down: number | null, up: number | null): Promise<void>;
  getSettings(): Promise<Settings>;
  getSystemTheme(): Promise<SystemTheme>;
  onTheme(cb: (t: SystemTheme) => void): Promise<Unlisten>;
  setOverlaySettings(overlay: OverlaySettings): Promise<void>;
  toggleOverlay(): Promise<boolean>;
  setAlwaysOnTop(on: boolean): Promise<void>;
}

const inTauri = typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

async function tauriBackend(): Promise<Backend> {
  const { invoke } = await import("@tauri-apps/api/core");
  const { listen } = await import("@tauri-apps/api/event");
  const on = <T,>(event: string) => (cb: (v: T) => void) => listen<T>(event, (e) => cb(e.payload));
  return {
    preview: false,
    onSnapshot: on<Snapshot>("taskmgr://snapshot"),
    onSensors: on<SensorsPayload>("taskmgr://sensors"),
    onOverlay: on<OverlayPayload>("taskmgr://overlay"),
    onOverlayVisible: on<boolean>("taskmgr://overlay-visible"),
    getSnapshot: () => invoke("get_snapshot"),
    getSystemInfo: () => invoke("get_system_info"),
    getProcessDetails: (pid) => invoke("get_process_details", { pid }),
    endProcess: (pid, startTime) => invoke("end_process", { pid, startTime }),
    endProcessTree: (pid, startTime) => invoke("end_process_tree", { pid, startTime }),
    getProcessFlags: (pid, startTime) => invoke("get_process_flags", { pid, startTime }),
    setPriority: (pid, startTime, priority) => invoke("set_priority", { pid, startTime, priority }),
    setEfficiency: (pid, startTime, on) => invoke("set_efficiency", { pid, startTime, on }),
    setSuspended: (pid, startTime, suspend) => invoke("set_suspended", { pid, startTime, suspend }),
    openFileLocation: (path) => invoke("open_file_location", { path }),
    showProperties: (path) => invoke("show_properties", { path }),
    searchOnline: (name) => invoke("search_online", { name }),
    getIcons: (paths) => invoke("get_icons", { paths }),
    getDefaultIcon: () => invoke("get_default_icon"),
    setUpdateInterval: (ms) => invoke("set_update_interval", { ms }),
    setPaused: (paused) => invoke("set_paused", { paused }),
    listServices: () => invoke("list_services"),
    serviceAction: (name, action) => invoke("service_action", { name, action }),
    listStartup: () => invoke("list_startup"),
    setStartupEnabled: (id, enabled) => invoke("set_startup_enabled", { id, enabled }),
    listUsers: () => invoke("list_users"),
    isElevated: () => invoke("is_elevated"),
    getSensors: () => invoke("get_sensors"),
    setFanMode: (control, mode) => invoke("set_fan_mode", { control, mode }),
    restartHardwareHelper: () => invoke("restart_hardware_helper"),
    installPawnio: () => invoke("install_pawnio"),
    getNetLimits: () => invoke("get_net_limits"),
    setNetLimit: (app, down, up) => invoke("set_net_limit", { app, down, up }),
    getSettings: () => invoke("get_settings"),
    getSystemTheme: () => invoke("get_system_theme"),
    onTheme: on<SystemTheme>("taskmgr://theme"),
    setOverlaySettings: (overlay) => invoke("set_overlay_settings", { overlay }),
    toggleOverlay: () => invoke("toggle_overlay"),
    setAlwaysOnTop: (on) => invoke("set_always_on_top", { on }),
  };
}

let instance: Promise<Backend> | null = null;

export function backend(): Promise<Backend> {
  instance ??= inTauri ? tauriBackend() : import("./mock").then((m) => m.mockBackend());
  return instance;
}

/** Tauri rejects with the Rust error string; normalise it for display. */
export function errorText(e: unknown): string {
  if (typeof e === "string") return e;
  if (e instanceof Error) return e.message;
  return "Something went wrong.";
}
