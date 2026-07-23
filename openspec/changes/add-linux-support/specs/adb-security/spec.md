## MODIFIED Requirements

### Requirement: Runtime architecture selection
`get_adb_path` on macOS SHALL select the bundled ADB binary whose name matches the running host architecture (`aarch64` -> `adb_arm`, `x86_64` -> `adb_x86`). If the matching binary is missing, it SHALL fall back to the other architecture's binary (transparently translated by Rosetta 2 on Apple Silicon) and emit a WARN log naming both the missing native binary and the fallback. If neither binary exists, it SHALL return an error naming the primary path and the attempted fallback. The Windows branch SHALL resolve `resources-staged/win/adb.exe`, and the Linux branch SHALL resolve the system adb from `PATH` and standard paths (see "Linux ADB resolution from PATH"); the `Unsupported platform` error path is removed.

#### Scenario: Native binary present
- **WHEN** `get_adb_path` runs on `aarch64` and `adb_arm` exists
- **THEN** the returned path SHALL be `resources-staged/mac/adb_arm`

#### Scenario: Rosetta fallback
- **WHEN** the host architecture's native binary is absent but the other architecture's binary exists
- **THEN** the other binary SHALL be returned and a WARN log mentioning "Rosetta" SHALL be emitted

#### Scenario: Neither binary present
- **WHEN** neither `adb_arm` nor `adb_x86` exists in the staged directory
- **THEN** `get_adb_path` SHALL return an error of the form `ADB not found at: <primary> (also tried fallback '<other>')`

## ADDED Requirements

### Requirement: Linux ADB resolution from PATH
`get_adb_path` compiled for Linux (`target_os = "linux"`) SHALL resolve the system `adb` by searching, in order: the result of `which adb` (user `PATH`), `/usr/bin/adb`, `/usr/local/bin/adb`, `/opt/android-platform-tools/adb`. The first candidate that exists as an executable file SHALL win and SHALL be returned as the adb path. If no candidate exists, `get_adb_path` SHALL return an `Err` whose text states that adb was not found and names the install command for the major distribution families (Debian/Ubuntu `apt install android-tools-adb`, Fedora `dnf install android-tools`, Arch `pacman -S android-tools`). `get_adb_path` SHALL NOT return `Unsupported platform` on Linux.

#### Scenario: adb found on PATH
- **WHEN** `which adb` resolves to an executable file (e.g. `/usr/bin/adb`)
- **THEN** that path SHALL be returned

#### Scenario: adb found in a standard absolute path
- **WHEN** `which adb` finds nothing but `/opt/android-platform-tools/adb` exists and is executable
- **THEN** `/opt/android-platform-tools/adb` SHALL be returned

#### Scenario: adb not found anywhere
- **WHEN** none of `which adb`, `/usr/bin/adb`, `/usr/local/bin/adb`, `/opt/android-platform-tools/adb` yields an executable file
- **THEN** `get_adb_path` SHALL return an error whose text mentions the install command for at least Debian/Ubuntu, Fedora, and Arch

### Requirement: Executable permission on unix adb path
On unix targets (`cfg(unix)`, covering macOS and Linux), `get_adb_path` SHALL ensure the resolved adb path has mode `0755` before returning it. On Linux this is an idempotent operation over an already-executable system binary; on macOS it restores the executable bit on the bundled binary.

#### Scenario: Linux system adb
- **WHEN** `get_adb_path` resolves `/usr/bin/adb` on Linux
- **THEN** it SHALL set mode `0755` on that path (no-op if already executable) and return it

#### Scenario: macOS bundled adb
- **WHEN** `get_adb_path` resolves `resources-staged/mac/adb_arm` on macOS
- **THEN** it SHALL set mode `0755` on that path and return it
