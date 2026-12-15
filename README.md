# Task Manager

A task manager for Windows 11 built with Tauri 2, a Rust back end and a React interface.

- **Processes**: Apps, Background and Windows processes, grouped by app, each with its real icon. Search, sorting, heat-tinted CPU, memory, disk and GPU columns.
- **Right-click menu**: end task, end process tree, set priority, efficiency mode, suspend or resume, **limit network speed**, open file location, search online, properties, go to details.
- **Performance**: CPU (per core, live clock, temperature), memory, **each physical disk on its own** (active time, read/write, response time, volumes), each network adapter, and GPU (engines, VRAM, temperature, hot spot, fan).
- **Startup apps**: enable or disable them. Windows Settings and Windows Task Manager see the same state.
- **Users**, **Details** (every process, flat) and **Services** (start, stop, restart).
- **Fans & temperatures**: all sensors, plus Auto, Fixed or Curve control for every fan the hardware allows.
- **Network limits**: per-app download and upload limits.
- **Game overlay**: FPS, CPU and GPU usage and temperature, VRAM, RAM and network, drawn over games. Toggle it with **Ctrl+Shift+O** (configurable).
- **Looks like your Windows**: follows the light or dark app mode and the accent color from Settings > Personalization, and switches live when you change them. No title bar: just the minimize, maximize and close buttons. Motion is short and subtle, and respects "Animation effects" being off.

## Architecture

Rust owns all system access and process operations. React only displays data and sends commands.

```
src-tauri/src/
  lib.rs              Tauri shell: threads, commands, overlay window, global shortcut
  engine/             Sampling: CPU, memory, volumes, network, processes, GPU (PDH counters), safety rules
  win/disks.rs        Per physical disk statistics (IOCTL_DISK_PERFORMANCE), volume mapping
  win/icons.rs        Executable icons to PNG data URLs
  win/proc.rs         Priority, efficiency mode, suspend/resume, windows, owners, shell actions
  win/services.rs     Service list and control
  win/startup.rs      Run keys + Startup folders, StartupApproved
  win/users.rs        Signed-in sessions
  hw.rs               Sensor helper client, fan curves
  netlimit.rs         WinDivert-based per-app rate limiter
  fps.rs              Frames per second from Direct3D present events (ETW)
  settings.rs         Saved settings (overlay, fan modes, window)
src-tauri/hwhelper/   HwHelper.cs: small .NET Framework process around LibreHardwareMonitorLib
src/
  backend.ts          The only bridge to Rust (invoke + events)
  mock.ts             Sample data for `npm run dev` in a plain browser
  components/         Pages, virtualized table, context menu, charts, overlay
```

Events: `taskmgr://snapshot` (main window), `taskmgr://sensors`, `taskmgr://overlay` (overlay window).

### Safety
- Every action that changes a process (end, priority, efficiency, suspend) is re-checked in Rust against the PID **and** its start time, so a reused PID is never touched.
- Kernel processes, critical Windows processes (csrss, lsass, winlogon, svchost, dwm, …) and Task Manager itself are refused.
- Realtime priority, suspending, stopping services and ending processes ask for confirmation first.
- Fans go back to BIOS control when Task Manager exits, even if it is killed: the helper restores them when its input closes. A curve whose temperature sensor disappears runs its fan at 100%.
- Network limits live only in memory. With no limits set, the packet driver is closed and traffic is untouched.

### Administrator rights
Release builds ask for administrator rights at start, like Windows Task Manager. Fan control, motherboard sensors, the network limiter, the FPS counter and controlling elevated processes need them. `tauri dev` builds run unelevated, and those features say so.

### Third-party components (downloaded, not committed)
`scripts/fetch-deps.ps1` puts these in `src-tauri/resources/`, and the installer bundles them:

| Component | Used for | License |
|---|---|---|
| [LibreHardwareMonitorLib](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor) 0.9.6 + dependencies (NuGet) | Temperatures, fan speeds, fan control | MPL-2.0 |
| [PawnIO](https://github.com/namazso/PawnIO.Setup) 2.2.0 installer | Driver LibreHardwareMonitor uses to reach the motherboard's sensor chip | GPL-2.0 (driver), installed only on request |
| [WinDivert](https://github.com/basil00/WinDivert) 2.2.2 | Packet driver for the network limiter | LGPL-3.0 |

The script also compiles `HwHelper.exe` with the .NET Framework compiler that ships with Windows.

### Metrics sources
| Metric | Source |
|---|---|
| CPU total, per core, live speed | `\Processor Information(*)` counters (fallback: `sysinfo`) |
| Memory, processes, volumes, network | `sysinfo` 0.33 |
| Per-disk throughput, active time, response time | `IOCTL_DISK_PERFORMANCE` on each `\\.\PhysicalDriveN` |
| GPU usage, engines, per-process GPU, VRAM | `\GPU Engine(*)` and `\GPU Adapter Memory(*)` counters |
| Temperatures, fans | LibreHardwareMonitor through `HwHelper.exe` |
| FPS | ETW: Microsoft-Windows-DXGI and -D3D9 present events |

## Prerequisites
- Rust (stable, MSVC toolchain): `winget install Rustlang.Rustup`
- Visual Studio 2022 Build Tools with "Desktop development with C++"
- Node.js 20+, WebView2 (included in Windows 11)

If the project sits in a deeply nested folder, the MSVC linker can fail with `LNK1104` (path over 260 characters).
Point Cargo at a short build folder: `$env:CARGO_TARGET_DIR = "C:\build\task-manager"`.

## Build and run
```
npm install
powershell -ExecutionPolicy Bypass -File scripts/fetch-deps.ps1   # sensors helper, WinDivert, PawnIO
npm run tauri dev          # the desktop app (unelevated)
npm run dev                # interface only, in a browser, with sample data
cd src-tauri && cargo test # unit tests (some read this PC's live state)
npm run tauri build        # installers (NSIS + MSI) in <target>/release/bundle
```

## Known limits
- The overlay draws over games in windowed or borderless mode. Exclusive fullscreen games draw over every window.
- FPS covers DirectX 9 to 12 games. Pure Vulkan and OpenGL games are not counted.
- Fan control depends on the motherboard. Some boards or laptops expose no writable fan controls.
- Running Task Manager's fan control and another fan tool (such as FanControl) at the same time makes them fight over the fans.

## Footprint
On an i5-10400F with about 310 processes, one full sample takes about 20 ms. Run `cargo test --release sample_cost -- --ignored --nocapture`
with `TM_NO_ADMIN=1` set in `src-tauri` to time each part.
