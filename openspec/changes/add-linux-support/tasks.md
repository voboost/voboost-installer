# Tasks: add-linux-support

- [ ] `src-tauri/src/utils/platform.rs` — replace the `#[cfg(not(any(target_os = "windows", target_os = "macos")))]` catch-all with a `#[cfg(target_os = "linux")]` branch that resolves the system adb (`which adb`, then `/usr/bin/adb`, `/usr/local/bin/adb`, `/opt/android-platform-tools/adb`), returning an actionable install-command error on miss; add `fn linux_adb_path() -> Result<PathBuf, String>` and `fn adb_install_hint() -> String` helpers; generalize the `chmod 0755` block from `cfg(target_os = "macos")` to `cfg(unix)`; add unit tests for the install hint and the standard-path ordering.
- [ ] `src/build/stage-resources.js` — add a `process.platform === 'linux'` branch in `stage()` that is a documented no-op (system adb, nothing to stage); keep darwin/windows branches unchanged.
- [ ] `src/build/collect-artifacts.js` — add `.deb`, `.rpm`, `.AppImage` to `extensionsToCopy` and rename them to `voboost-install-<version><ext>`.
- [ ] `src-tauri/tauri.conf.json` — set `bundle.targets` to `"all"`; update the `--platform` CLI arg description to include `linux-old` and `linux-new`.
- [ ] `src/hooks/usePlatform.ts` — add `linux-old` and `linux-new` entries to `PLATFORM_MAP`.
- [ ] `src/content/index.ts` — import the four new Linux connection-step markdown modules; add `connectionStep1LinuxNew` and `connectionStep1LinuxOld` to `content`; add a Linux branch to `getConnectionStep1Content`.
- [ ] `src/content/4-connection-step1-linux-new-en.md`, `…-new-ru.md`, `…-old-en.md`, `…-old-ru.md` — create the four Linux cable/install instructions.
- [ ] `.github/workflows/build.yml` — add `ubuntu-22.04` to the matrix; update the ubuntu-only system-packages step to Tauri-2 packages (`libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `libgtk-3-dev`, `librsvg2-dev`, `patchelf`, `libssl-dev`).
- [ ] `.github/workflows/release.yml` — add an `ubuntu-22.04` matrix entry with `args: '--bundles appimage,deb,rpm'` and `arch: 'x64'`.
- [ ] `README.md`, `README.ru.md` — declare Linux support; add an "Installation on Linux" section with the per-distro adb install command and the udev note; list `linux-old`/`linux-new` under `--platform`; add Linux build prerequisites.
- [ ] `src-tauri/resources/adb/README.md` — add a Linux section stating that the system adb is used (not bundled) with a link to install instructions.
- [ ] Run `npx @fission-ai/openspec validate add-linux-support --strict` and fix any reported issues.
- [ ] Run `cargo test` in `src-tauri` (new unit tests pass).
- [ ] Run `npm run typecheck` (frontend types stay green).
