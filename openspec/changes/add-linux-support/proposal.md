## Why
A user has requested a Linux build of `voboost-install`. Today Linux is explicitly unsupported in three places:

- `get_adb_path` (`src-tauri/src/utils/platform.rs`) compiles a catch-all `#[cfg(not(any(target_os = "windows", target_os = "macos")))]` branch that returns the string error `Unsupported platform: ADB path resolution only supports Windows and macOS`, so every ADB command (`start-server`, `get_devices`, `execute_adb`, the headless provision flow) fails before it spawns a process.
- `src/build/stage-resources.js` only branches on `darwin` vs. everything-else-is-Windows; there is no Linux staging path.
- `tauri.conf.json` declares `bundle.targets: ["nsis", "app"]` and no Linux bundling targets, and the frontend `getConnectionStep1Content` (`src/content/index.ts`) only branches on `macos` vs. Windows, so a detected Linux host is shown the wrong cable instructions.

Linux must become a first-class supported target alongside macOS and Windows.

## What Changes
- **Rust** (`src-tauri/src/utils/platform.rs`): replace the `Unsupported platform` catch-all with a `#[cfg(target_os = "linux")]` branch that resolves the **system** `adb` (search `PATH` via `which`, then the standard absolute paths `/usr/bin/adb`, `/usr/local/bin/adb`, `/opt/android-platform-tools/adb`). On miss, return an actionable error naming the install command for the major families. Generalize the `chmod 0755` block from `cfg(target_os = "macos")` to `cfg(unix)` so it also applies to Linux (idempotent no-op for an already-executable system binary).
- **Build scripts** (`src/build/stage-resources.js`, `src/build/collect-artifacts.js`): add a Linux branch to `stage()` that is a documented no-op (no adb is bundled on Linux — see design); extend `collect-artifacts.js` to copy `.deb`, `.rpm`, and `.AppImage` artifacts with the canonical `voboost-install-<version>` naming.
- **Tauri config** (`src-tauri/tauri.conf.json`): set `bundle.targets` to `"all"` so Tauri emits the platform-appropriate formats on each host (`nsis`/`app` on Windows/macOS; `appimage`/`deb`/`rpm` on Linux, with the already-present `bundle.linux` section); update the `--platform` CLI arg description to list `linux-old` and `linux-new`.
- **Frontend** (`src/hooks/usePlatform.ts`, `src/content/index.ts`, four new `content/4-connection-step1-linux-*.md` files): add `linux-old`/`linux-new` to the `PLATFORM_MAP` override table; add a Linux branch to `getConnectionStep1Content`; ship Linux-specific cable/`adb install` instructions.
- **CI** (`.github/workflows/build.yml`, `release.yml`): add `ubuntu-22.04` to the build and release matrices with Tauri-2-correct system packages (`libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, …); pass `--bundles appimage,deb,rpm` on the Linux release job.
- **Docs** (`README.md`, `README.ru.md`, `src-tauri/resources/adb/README.md`): declare Linux support, add an "Installation on Linux" section with the per-distro `adb` install command, and document the system-adb decision.

## Impact
- **macOS / Windows**: no behavior change. The bundled-adb path, staging, and bundling targets are unchanged on those hosts.
- **Linux**: new supported target. The installer relies on the system `adb` package (which brings correct udev rules), produces `appimage`/`deb`/`rpm` artifacts, and shows correct cable/install instructions. The previous hard `Unsupported platform` error is removed and replaced with real adb resolution.
