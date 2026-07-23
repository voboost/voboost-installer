# Design: add-linux-support

## Decision: use the system adb on Linux (do not bundle)

### Considered options
1. **Bundle a Linux adb ELF per architecture** (`adb_x86_64`, `adb_aarch64` under `resources-staged/linux/`), mirroring macOS. Rejected:
   - **glibc ABI risk.** A Linux adb is linked against a specific glibc. A binary built on a recent Ubuntu (glibc 2.39) will not run on older Debian/Ubuntu (glibc 2.31). Bundling cannot cover the distro matrix.
   - **udev rules.** On Linux, a non-root `adb` only sees a device when `/etc/udev/rules.d/51-android.rules` is installed. An AppImage/deb/rpm bundle cannot install udev rules itself without root, so a bundled adb would still see "no devices" on a stock system.
   - Duplicates a tool the user's distro already packages.
2. **Require the system adb; resolve from `PATH` + standard paths.** Chosen. The distro's `adb` is built against the distro's glibc (no ABI risk), and the distro's `android-tools-adb` / `android-tools` / `android-udev` packages install the correct udev rules automatically. This matches Linux distribution conventions (do not re-ship system tools).
3. **Hybrid: try bundled adb, fall back to system.** Rejected as the primary strategy. The glibc and udev problems of the bundled binary remain, and the code surface grows. The system-first path already covers every distro that ships adb.

### Trade-off
The user must install `adb` themselves (one command). This is expected on Linux, well documented in the connection-step content and in the `get_adb_path` error message.

## Decision: resolution order on Linux

`get_adb_path` on Linux resolves adb in this order; the first existing executable wins:
1. `which adb` — honors the user's `PATH` (covers manual `android-platform-tools` installs, Homebrew-on-Linux, asdf, etc.).
2. `/usr/bin/adb` — where Debian/Ubuntu/Fedora packages put it.
3. `/usr/local/bin/adb` — common manual-install location.
4. `/opt/android-platform-tools/adb` — Google's documented manual-install location.

If none exists, return an `Err` whose text names the install command for the major distro families so the GUI / CLI shows an actionable message rather than a bare "not found".

## Decision: bundle targets — `targets: "all"`

Setting `bundle.targets` to the string `"all"` lets each host emit only the formats it can produce: `nsis`/`app` on Windows, `app`/`dmg` on macOS, `appimage`/`deb`/`rpm` on Linux. Tauri silently skips formats that are not applicable to the host, so a single config value covers all three platforms without per-host branches. The existing `bundle.linux.appimage` section is retained.

## Decision: artifacts — AppImage + deb + rpm

All three Linux formats are produced to cover the distribution matrix:
- **AppImage** — single portable file, no install, works across most distros (primary recommendation for end users).
- **deb** — Debian/Ubuntu/Mint; lets advanced users integrate with `apt`.
- **rpm** — Fedora/RHEL/openSUSE.

`collect-artifacts.js` is extended to recognize `.deb`, `.rpm`, and `.AppImage` and rename them to `voboost-install-<version><ext>`.

## Decision: `--platform` override keys `linux-old` / `linux-new`

The CLI `--platform` override (used to test cable messages) gains `linux-old` (USB-A) and `linux-new` (USB-C), symmetric with the existing `win-old`/`win-new`/`mac-old`/`mac-new`. The frontend `PLATFORM_MAP` gains the matching entries and `getConnectionStep1Content` gains a Linux branch. Real detection (`getOs()` already returns `'linux'`) is unaffected.

## Decision: generalize `chmod 0755` to `cfg(unix)`

The macOS-only `chmod 0755` block in `get_adb_path` becomes `cfg(unix)` so it also runs on Linux. For a system `adb` the file is already executable, so this is an idempotent no-op; keeping it preserves a single code path and protects against the rare case where an install left the bit unset.
