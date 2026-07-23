use std::path::PathBuf;
use tauri::AppHandle;
use tauri::Manager;

use super::logger;

/// Pick the macOS ADB binary that matches the running host architecture.
///
/// Both `adb_arm` (Apple Silicon) and `adb_x86` (Intel) are bundled into
/// every macOS build (see `src/build/stage-resources.js`), so a single
/// universal binary runs natively on either architecture. The matching
/// binary is selected at runtime via `std::env::consts::ARCH`.
///
/// If the native binary is missing (corrupted install), the other
/// architecture binary is tried as a fallback — macOS transparently
/// translates it via Rosetta 2 on Apple Silicon.
fn mac_adb_filename() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "adb_arm",
        "x86_64" => "adb_x86",
        // Unknown host arch: prefer arm64 (the dominant macOS arch today),
        // Rosetta will translate it on Intel if needed.
        _ => "adb_arm",
    }
}

/// The fallback binary to try when the native one is unavailable.
fn mac_adb_fallback() -> &'static str {
    match mac_adb_filename() {
        "adb_arm" => "adb_x86",
        _ => "adb_arm",
    }
}

/// Resolve the base directory that holds the bundled `resources-staged/` tree.
///
/// Tauri's `app.path().resource_dir()` is the canonical source, but on macOS
/// it returns `unknown path` when the binary is launched directly from
/// `Contents/MacOS/` (i.e. not through LaunchServices/`open`), which is
/// exactly how headless CLI modes are invoked. To stay robust in that case we
/// fall back to deriving the resources directory from `current_exe()`:
///
/// - Raw cargo binary (`target/release/voboost-install`): resources live next
///   to the executable in `./resources-staged/`.
/// - `.app` bundle: the executable lives in `Contents/MacOS/` and resources
///   live in `../Resources/resources-staged/`.
///
/// The first candidate that actually contains a `resources-staged` directory
/// wins; if none do, the Tauri-provided path is returned as-is so the caller
/// gets a meaningful "ADB not found at ..." error.
fn resolve_resources_base(app: &AppHandle) -> Result<PathBuf, String> {
    // 1. Canonical Tauri resource dir.
    let tauri_res = app.path().resource_dir();
    if let Ok(ref p) = tauri_res {
        // Tauri may return a placeholder like "unknown path" on macOS when the
        // bundle URL cannot be resolved (direct binary launch). Detect that
        // and skip to the fallbacks.
        let s = p.to_string_lossy();
        if !s.is_empty() && s != "unknown path" && p.join("resources-staged").exists() {
            return Ok(p.clone());
        }
    }

    // 2. Derive from the current executable location.
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            // Raw binary layout: <exe_dir>/resources-staged
            let raw = exe_dir.join("resources-staged");
            if raw.exists() {
                return Ok(exe_dir.to_path_buf());
            }
            // .app bundle layout: <exe_dir> = Contents/MacOS, resources in
            // Contents/Resources/resources-staged
            if let Some(contents_dir) = exe_dir.parent() {
                let bundle_res = contents_dir.join("Resources");
                if bundle_res.join("resources-staged").exists() {
                    return Ok(bundle_res);
                }
            }
        }
    }

    // 3. Last resort: return whatever Tauri gave us (or an error) so the
    // caller's existence check produces a clear message.
    tauri_res
        .map(|p| p.clone())
        .map_err(|e| format!("Failed to get resource dir: {}", e))
}

pub fn get_adb_path(app: &AppHandle) -> Result<PathBuf, String> {
    let resource_path = resolve_resources_base(app)?;

    #[cfg(target_os = "windows")]
    let adb_path = resource_path.join("resources-staged").join("win").join("adb.exe");

    #[cfg(target_os = "macos")]
    let adb_path = {
        let staged = resource_path.join("resources-staged").join("mac");
        let primary = staged.join(mac_adb_filename());
        if primary.exists() {
            primary
        } else {
            // Fallback: try the other architecture (Rosetta on Apple Silicon).
            let fallback = staged.join(mac_adb_fallback());
            if fallback.exists() {
                logger::log(
                    "WARN",
                    &format!(
                        "Native ADB binary '{}' not found; falling back to '{}' (Rosetta)",
                        mac_adb_filename(),
                        mac_adb_fallback()
                    ),
                );
                fallback
            } else {
                return Err(format!(
                    "ADB not found at: {:?} (also tried fallback '{}')",
                    primary,
                    mac_adb_fallback()
                ));
            }
        }
    };

    #[cfg(target_os = "linux")]
    let adb_path: PathBuf = {
        // Variant B: do NOT bundle adb on Linux. The distro's adb is built
        // against the distro's glibc (no ABI risk) and its package pulls in
        // the correct udev rules so a non-root adb sees the device. Resolve
        // the system adb from PATH + standard absolute paths; the bundled
        // resource dir is not used on Linux.
        let _ = resource_path;
        linux_adb_path()?
    };

    if !adb_path.exists() {
        return Err(format!("ADB not found at: {:?}", adb_path));
    }

    // On unix targets, ensure executable permission. On macOS this restores
    // the bit on the bundled binary; on Linux it is an idempotent no-op over
    // an already-executable system binary.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&adb_path)
            .map_err(|e| e.to_string())?
            .permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&adb_path, perms)
            .map_err(|e| e.to_string())?;
    }

    Ok(adb_path)
}

/// Resolve the system `adb` on Linux.
///
/// Search order (first existing executable wins):
/// 1. `which adb` — honors the user's `PATH` (manual `android-platform-tools`
///    installs, Homebrew-on-Linux, asdf, …).
/// 2. `/usr/bin/adb` — where Debian/Ubuntu/Fedora packages put it.
/// 3. `/usr/local/bin/adb` — common manual-install location.
/// 4. `/opt/android-platform-tools/adb` — Google's documented manual-install
///    location.
///
/// On miss, returns an error whose text names the install command for the
/// major distribution families so the GUI/CLI can show an actionable message.
#[cfg(target_os = "linux")]
fn linux_adb_path() -> Result<PathBuf, String> {
    // 1. `which adb` via the shell's PATH lookup.
    if let Ok(out) = std::process::Command::new("which").arg("adb").output() {
        if out.status.success() {
            let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !s.is_empty() {
                let p = PathBuf::from(s);
                if is_executable(&p) {
                    return Ok(p);
                }
            }
        }
    }

    // 2-4. Standard absolute paths.
    for candidate in [
        "/usr/bin/adb",
        "/usr/local/bin/adb",
        "/opt/android-platform-tools/adb",
    ] {
        let p = PathBuf::from(candidate);
        if is_executable(&p) {
            return Ok(p);
        }
    }

    Err(adb_install_hint())
}

/// Actionable "adb not found" message for Linux, naming the install command
/// for the major distribution families. Pure (no I/O) so it is unit-testable.
#[cfg(target_os = "linux")]
fn adb_install_hint() -> String {
    "ADB (adb) was not found on this system. Install it with your package manager:\n\
     - Debian/Ubuntu: sudo apt install android-tools-adb\n\
     - Fedora/RHEL:  sudo dnf install android-tools\n\
     - Arch:         sudo pacman -S android-tools"
        .to_string()
}

/// True if `path` exists, is a regular file, and has any executable bit set.
#[cfg(target_os = "linux")]
fn is_executable(path: &PathBuf) -> bool {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::metadata(path) {
        Ok(m) => m.is_file() && (m.permissions().mode() & 0o111 != 0),
        Err(_) => false,
    }
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod linux_tests {
    use super::*;

    #[test]
    fn test_adb_install_hint_names_distros() {
        let hint = adb_install_hint();
        assert!(hint.contains("apt install android-tools-adb"));
        assert!(hint.contains("dnf install android-tools"));
        assert!(hint.contains("pacman -S android-tools"));
    }

    #[test]
    fn test_is_executable_missing_path() {
        assert!(!is_executable(&PathBuf::from("/nonexistent/adb-xyz-123")));
    }

    #[test]
    fn test_is_executable_directory_not_executable_file() {
        // `/tmp` exists and is traversable but is a directory, not an
        // executable file, so it must be rejected.
        assert!(!is_executable(&PathBuf::from("/tmp")));
    }
}
