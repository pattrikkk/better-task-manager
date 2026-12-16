# Task Manager

A task manager for Windows 11, written in Rust with a native [Slint](https://slint.dev) interface. No web view: the whole app uses about 20 MB of memory.

- **Processes**: Apps, Background and Windows processes, grouped by app, each with its real icon. Search, sorting, heat-tinted CPU, memory, disk and GPU columns.
- **Right-click menu**: end task, end process tree, set priority, **set affinity** (which CPUs it may use), efficiency mode, suspend or resume, **limit network speed**, open file location, **create memory dump file**, search online, properties, go to details.
- **Performance**: CPU (per core, live clock, temperature), memory, **each physical disk on its own** (active time, read/write, response time, volumes), each network adapter, and GPU (engines, VRAM, temperature, hot spot, fan).
- **Startup apps**: enable or disable them. Windows Settings and Windows Task Manager see the same state.
- **Users**, **Details** (every process, flat) and **Services** (start, stop, restart).
- **App history**: CPU time, GPU time, disk and running time per app. Windows keeps its own history in a locked system database, so Task Manager records its own while it runs (also in the background) and keeps it in `%APPDATA%\local.taskmanager.app\history.json`. Delete it from the page.
- **Fans & temperatures**: all sensors, plus Auto, Fixed or Curve control for every fan the hardware allows. Fans sit in a grid; drag a fan by its grip onto a group (or use its group menu), and the group's Auto, Fixed or Curve setting drives all its fans. Rename fans (the sensor chip only knows "Fan #2"), and hide fans that have not turned since start. The sensor helper (a separate .NET process, about 25 MB) runs only while Fans or Performance is open, a fan is controlled, or the overlay shows a temperature.
- **Network limits**: per-app download and upload limits.
- **Runs in the background**: closing the window leaves Task Manager in the notification area (tray), so fan curves, network limits and the overlay keep working. Starting it again shows the window; exit from the tray icon's menu. Can be turned off in Settings.
- **Languages**: English and Slovak; follows the Windows display language unless you pick one in Settings. Translations live in `translations/<lang>/LC_MESSAGES/task-manager.po` (used by both the .slint files and the Rust code).
- **Updates itself**: Settings → Check for updates → Update now downloads the release zip from GitHub, checks it against the SHA-256 digest GitHub publishes, swaps the changed files and restarts.
- **Run at startup** (Settings): starts in the notification area when you sign in, through a scheduled task, so there is no UAC prompt. **Check for updates** (Settings): looks for a newer release on GitHub at start, or when you press Check now.
- **Game overlay**: FPS, 1% low, frame time and a live frame-time graph, CPU and GPU usage, temperature and clock, VRAM, RAM, network and a clock, drawn over games as a list or a bar. Drag the items into any order; pick colors (background, values, labels, FPS and graph, temperatures) from presets, a color picker or #rrggbb; set size, opacity and line spacing; turn the background down to nothing and keep only the text, with an optional outline. Toggle it with **Ctrl+Shift+O** (configurable).
- **Looks like your Windows**: follows the light or dark app mode and the accent color from Settings > Personalization, and switches live when you change them. No title bar: just the minimize, maximize and close buttons. Motion is short and subtle, and respects "Animation effects" being off.

## Architecture

Rust owns all system access and process operations. The interface only lays out data the Rust side has already formatted and sends commands back.

```
src/
  main.rs             Entry point
  core.rs             Background threads (sampler, sensors, theme) and every command
  ui/                 The interface glue: turns snapshots into Slint models
    processes.rs      Processes page, right-click menu, details panel
    grouping.rs       Apps / Background / Windows sections, helpers grouped under their app
    perf.rs           Performance page and charts
    tables.rs         Startup apps, Users, Details, Services
    tools.rs          Fans, Network limits, Game overlay, Settings, limit dialog, overlay window
    hotkey.rs         Global overlay shortcut (RegisterHotKey)
    icons.rs          Process icons, loaded off the interface thread and cached
  engine/             Sampling: CPU, memory, volumes, network, processes, GPU (PDH counters), safety rules
  win/                Windows APIs: per-disk statistics, icons, process control, services, startup apps, sessions, theme
  hw.rs               Sensor helper client, fan curves
  netlimit.rs         WinDivert-based per-app rate limiter
  fps.rs              Frames per second from Direct3D present events (ETW)
  settings.rs         Saved settings (overlay, fan modes, window)
ui/                   Slint markup: theme tokens, widgets, one file per page
hwhelper/             HwHelper.cs: small .NET Framework process around LibreHardwareMonitorLib
```

The window is drawn by Skia on the CPU (Slint's `skia-software` renderer): hinted, sharp text at about the same memory
as Slint's own software renderer (about 24 MB). The GPU renderers cost 150+ MB, mostly graphics driver memory.
Set `SLINT_BACKEND=winit-software` to use Slint's own renderer instead.

### Safety
- Every action that changes a process (end, priority, efficiency, suspend) is re-checked in Rust against the PID **and** its start time, so a reused PID is never touched.
- Kernel processes, critical Windows processes (csrss, lsass, winlogon, svchost, dwm, …) and Task Manager itself are refused.
- Realtime priority, suspending, stopping services and ending processes ask for confirmation first.
- Fans go back to BIOS control when Task Manager exits, even if it is killed: the helper restores them when its input closes. A curve whose temperature sensor disappears runs its fan at 100%.
- Network limits live only in memory. With no limits set, the packet driver is closed and unloaded, and traffic is untouched.

### Administrator rights
Release builds ask for administrator rights at start, like Windows Task Manager. Fan control, motherboard sensors, the network limiter, the FPS counter and controlling elevated processes need them. Debug builds, and release builds made with `TM_NO_ADMIN=1` set, run unelevated, and those features say so.

### Third-party components (downloaded, not committed)
`scripts/fetch-deps.ps1` puts these in `resources/`, and `scripts/package.ps1` copies them next to the app:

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
| FPS | ETW: Microsoft-Windows-DXGI and -D3D9 present events; Microsoft-Windows-DxgKrnl present events for Vulkan and OpenGL |

## Prerequisites
- Rust (stable, MSVC toolchain): `winget install Rustlang.Rustup`
- Visual Studio 2022 Build Tools with "Desktop development with C++"

If the project sits in a deeply nested folder, the MSVC linker can fail with `LNK1104` (path over 260 characters).
Point Cargo at a short build folder: `$env:CARGO_TARGET_DIR = "C:\build\task-manager"`.

## Build and run
```
powershell -ExecutionPolicy Bypass -File scripts/fetch-deps.ps1   # sensors helper, WinDivert, PawnIO
cargo run                  # the app, unelevated (debug build)
cargo test                 # unit tests (some read this PC's live state)
powershell -ExecutionPolicy Bypass -File scripts/package.ps1      # release build + portable folder and zip in release/
```

The packaged folder holds `task-manager.exe` and its `resources` folder. Run the exe from there; it needs nothing installed.

## Known limits
- The overlay draws over games in windowed or borderless mode. Exclusive fullscreen games draw over every window.
- FPS for Vulkan and OpenGL games comes from the graphics kernel's present events, which count frames handed to Windows; for DirectX games the runtime's own events are used.
- Fan control depends on the motherboard. Some boards or laptops expose no writable fan controls.
- Running Task Manager's fan control and another fan tool (such as FanControl) at the same time makes them fight over the fans.

## Code signing
Releases are not signed yet, so Windows SmartScreen warns on the first start of a downloaded copy. With a code signing certificate in the Windows certificate store, set `TM_SIGN_THUMBPRINT` (and optionally `TM_SIGN_TIMESTAMP`) before `scripts/package.ps1` and it signs `task-manager.exe` and `HwHelper.exe` with `signtool`. Updates installed from Settings are downloaded by Task Manager itself, so SmartScreen does not ask again for them.

## Footprint
Measured on an i5-10400F with about 260 processes, release build, window open on the Processes page:

| | Private memory | CPU |
|---|---|---|
| task-manager.exe | about 20 MB | about 1% |
| HwHelper.exe (sensors) | about 14 MB | |

One full sample takes about 20 ms. Run `cargo test --release sample_cost -- --ignored --nocapture` with `TM_NO_ADMIN=1` set to time each part.

## Building

`cargo build --release` makes the optimized build used for the zip (`scripts/package.ps1`); it optimizes the whole program at once (LTO), so it takes several minutes. For trying changes use `cargo build --profile fast`: same optimizations without LTO, incremental, much quicker after the first build.
