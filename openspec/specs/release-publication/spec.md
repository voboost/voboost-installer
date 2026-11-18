# release-publication Specification

## Purpose

Define the closed three-package offline installer release and its exact user-facing distribution layouts.

## Requirements

### Requirement: Installer Rust commands use one release profile

Local Tauri startup, Rust tests, Clippy, CI target checks, and package builds SHALL use the Cargo release profile. Supported project commands SHALL NOT create or depend on a separate `target/debug` build tree.

#### Scenario: A supported Rust command is inspected

- **WHEN** repository scripts and CI workflows select a Rust build or check
- **THEN** every executable Cargo invocation uses the release profile and Tauri packaging never requests a debug build

# Gate: npm test -- --run tests/rust-release-profile.test.ts -t "uses one release profile for development, tests, Clippy, CI, and packages"

Gate contract: Maps: Requirement `Installer Rust commands use one release profile`; Scenario `A supported Rust command is inspected`. Preconditions: The package scripts, guarded Rust wrapper, build workflow, and installer builder are available. Observable result: The named test accepts only release-profile Rust invocations and rejects an explicit debug package build. Evidence boundary: Host source configuration only; compiler optimization, cross-platform execution, package publication, and disk use on another host are not observed.

### Requirement: Every product release has one closed offline installer set

After the final APK, native executables, native libraries, manifests, authorizations, and signatures exist, the product release workflow SHALL assemble one verified product closure and package that same exact closure into four release-specific installer artifacts whose names match the user documentation exactly: `voboost-installer-<version>.exe` for Windows x86_64, `voboost-installer-<version>-arm64.dmg` and `voboost-installer-<version>-x86_64.dmg` for macOS, and `voboost-installer-<version>.tar.bz2` for Linux x86_64. For beta1 the exact names SHALL be `voboost-installer-1.0.0-beta1.exe`, `voboost-installer-1.0.0-beta1-arm64.dmg`, `voboost-installer-1.0.0-beta1-x86_64.dmg`, and `voboost-installer-1.0.0-beta1.tar.bz2`. The workflow SHALL NOT append a channel, platform, additional architecture, or internal release identifier to these public file names and SHALL NOT publish an evergreen installer whose runtime selects or downloads a release.

Every platform installer runtime SHALL contain the exact signed `voboost.json` and `voboost.json.sig` plus the complete manifest-bound product artifacts in one flat namespace. The closure SHALL include `voboost-app.apk`, `voboost-daemon`, `voboost-install`, `voboost-restore`, `voboost-uninstall`, `voboost-selinux`, `voboost.rc`, `restore.json`, `restore.json.sig`, the required native libraries, `agents.json`, `agents.json.sig`, `agent-common.dex`, and every declared `agent-*.dex`. No product payload member SHALL be placed below `platform-tools/`, `install-kit/`, `payload/`, an ABI directory, or another nested resource directory. Windows SHALL additionally contain its external platform-specific ADB runtime. macOS SHALL link its native USB ADB runtime without an external ADB executable; Linux SHALL contain no ADB file. Package admission SHALL reject a missing, extra, duplicated, substituted, nested, architecture-mixed, or digest-mismatched member. Packaging SHALL happen after product signing and SHALL NOT rebuild or change any product artifact.

#### Scenario: Complete desktop release inventory

- **WHEN** the publisher validates the desktop package set
- **THEN** it requires the exact documented Windows EXE, both architecture-specific macOS DMGs, and Linux CLI tar.bz2, each bound to the same release identity and product-closure digests

# Unverified: Closed offline installer package set

### Requirement: Windows publishes one self-contained portable executable

The Windows x86_64 artifact `voboost-installer-<version>.exe` SHALL itself be the dual GUI and CLI Voboost Installer. It SHALL contain the frontend, signed product-manifest pair, complete manifest-bound product closure, `adb.exe`, `AdbWinApi.dll`, and `AdbWinUsbApi.dll` inside the executable and SHALL require no adjacent resource, archive, directory, bootstrapper, MSI, NSIS wrapper, or second installer.

Launching the EXE SHALL NOT install Voboost Installer on the Windows host, create an uninstall registration, copy itself into an application directory, add a service or startup entry, or create Start menu or desktop shortcuts. Product artifacts SHALL remain embedded and SHALL be streamed directly from the executable to fixed device-side upload authorities without a host payload file. Only `adb.exe`, `AdbWinApi.dll`, and `AdbWinUsbApi.dll` MAY be materialized into a new private unpredictable temporary directory for the lifetime of the process because the official ADB runtime requires filesystem paths. That materialization SHALL use create-new no-follow authority, verify the exact embedded size and SHA-256 of every member before execution, expose no user-selected extraction path, and remove only its own retained directory authority after the operation or on the next safe cleanup pass.

#### Scenario: Windows installation starts from the release EXE

- **WHEN** a user launches the release-specific Windows artifact on a supported x86_64 host without network access
- **THEN** that same EXE directly opens the graphical installer with the embedded release already verified and selected and leaves no installed desktop application

# Unverified: Windows self-contained portable EXE

### Requirement: macOS publishes architecture-specific DMGs with one GUI app plus one CLI link

The release SHALL contain separate `voboost-installer-<version>-arm64.dmg` and `voboost-installer-<version>-x86_64.dmg` artifacts. Each DMG SHALL contain a genuine `Voboost Installer.app` and a root `voboost-installer` symbolic link to `Voboost Installer.app/Contents/MacOS/voboost-installer`. `Voboost Installer.app` SHALL NOT be a symbolic link and SHALL run directly from the mounted DMG without requiring a copy to Applications. The root CLI link SHALL execute the same signed application binary in headless mode while the DMG is mounted. The signed product-manifest pair and complete manifest-bound product closure SHALL share one flat `Contents/Resources` directory. Product payload files SHALL be stored once in Resources.

Each application executable SHALL contain only its selected native architecture. macOS SHALL use linked native USB ADB without an external ADB executable. The release workflow SHALL derive each architecture-specific application from the universal application input without changing that input. Package verification SHALL require the selected executable architecture and reject bundled external ADB before device mutation.

Before creating the DMG and again from its read-only mounted root, the macOS package verifier SHALL run `--verify-package` through both `Voboost Installer.app/Contents/MacOS/voboost-installer` and the root `voboost-installer` link. Every invocation SHALL return the exact canonical release-identity success line, empty stderr and exit zero; any mismatch SHALL fail packaging.

The application bundle SHALL set `CFBundleDisplayName` and `CFBundleName` to `Voboost Installer`, so Finder, the menu bar beside the Apple menu, Dock, and system dialogs use the human-readable name. It SHALL set `CFBundleExecutable` to `voboost-installer`, and the exact file `Contents/MacOS/voboost-installer` SHALL remain the shared GUI and CLI executable. Tauri configuration SHALL keep `productName=Voboost Installer`, `bundle.macOS.bundleName=Voboost Installer`, and `mainBinaryName=voboost-installer` as distinct identities.

#### Scenario: An architecture-specific macOS DMG is mounted

- **WHEN** a user opens the release DMG on Apple Silicon or Intel
- **THEN** Finder and the macOS application menu show `Voboost Installer`, while `voboost-installer` remains available beside the app for terminal use without a second executable or product-closure copy

# Unverified: Architecture-specific macOS offline DMG layout

### Requirement: macOS installer images exclude corresponding source

The package constructor SHALL NOT create or require a source archive or companion source artifact. The staged and mounted image root SHALL contain exactly `Voboost Installer.app` and the root `voboost-installer` CLI symlink. The constructor and package verifier SHALL reject `corresponding-source.tar.gz`, `corresponding-source.json`, and `BUILD-MODIFIED.md` at any depth in macOS application inputs, signed product closures, staging, and mounted images. DMG construction SHALL NOT copy the source delivery into the image or count its bytes toward image size.

#### Scenario: Source delivery files enter macOS package inputs

- **WHEN** an application input or otherwise valid signed product closure contains any corresponding-source delivery file
- **THEN** staging rejects it before creating the output directory

#### Scenario: A source delivery file is added to a package root or bundle

- **WHEN** any corresponding-source delivery file is added at the image root or inside the application bundle
- **THEN** package verification rejects it while accepting the same package without those files

# Gate: npm test -- --run tests/offline-package.test.ts -t "rejects source delivery files in macOS application and signed-closure inputs"

Gate contract: Maps: Requirement `macOS installer images exclude corresponding source`; Scenario `Source delivery files enter macOS package inputs`. Preconditions: Each of the three delivery filenames is added to an application input and to an otherwise valid signed closure. Observable result: Staging rejects every input before creating its output directory. Evidence boundary: Host filesystem and cryptographic closure verification; no real DMG or publication is exercised.

# Gate: npm test -- --run tests/offline-package.test.ts -t "rejects source payloads, altered assets, and nondistributable modes from the remounted macOS image"

Gate contract: Maps: Requirement `macOS installer images exclude corresponding source`; Scenario `A source delivery file is added to a package root or bundle`. Preconditions: A staged signed-closure application has valid signature fixtures, assets, modes, and an injected command runner. Observable result: The verifier accepts the source-free root, rejects all three source filenames at the root and every application directory, and retains asset and mode checks. Evidence boundary: Host package-directory verification; mounted-image commands and application execution are injected fixtures.

# Unverified: Source-free macOS image delivery

### Requirement: Linux publishes a dependency-minimal CLI tar.bz2

The primary Linux x86_64 artifact `voboost-installer-<version>.tar.bz2` SHALL contain the regular executable entry `voboost-installer` and the exact target-specific readable license entries declared by `LINUX_LICENSE_NAMES`. That executable SHALL contain the signed product-manifest pair and complete manifest-bound product closure in its flat embedded resource table. The archive SHALL contain no ADB executable, library, directory, symbolic link, wrapper, README, checksum sidecar, extended header, or undeclared entry. Its canonical constructor SHALL author deterministic USTAR bytes with executable mode `0755` and license mode `0644`, owner and group `0`, timestamp `0`, an exact header checksum, zero padding and exactly two terminal zero blocks, compress them with bzip2 level 9, bound decompression, and verify the decompressed executable bytes against the source ELF before retaining the archive. Package authenticity and SHA-256 SHALL be published beside the archive in release metadata.

The CLI SHALL resolve a compatible system `adb` through a bounded `PATH` search followed by the fixed locations `/usr/bin/adb`, `/usr/local/bin/adb`, and `/opt/android-platform-tools/adb`. `PATH` SHALL be valid UTF-8, at most 8192 bytes and 32 absolute directories, with no relative or parent components. Every accepted parent and executable SHALL be root-owned and non-writable by group/other; the executable SHALL be regular, single-link, executable and opened no-follow. The retained descriptor SHALL be executed through `/proc/self/fd`, so pathname substitution cannot change the launched bytes. No safe candidate SHALL fail before device mutation with an actionable distribution-specific installation message. The CLI SHALL stream embedded product artifacts directly through system ADB without materializing product payload files on the Linux host. The CLI executable SHALL NOT link to or initialize Tauri, GTK, or WebKit. The closed release SHALL NOT include a Linux GUI artifact.

#### Scenario: Linux installation starts from an extracted tar.bz2

- **WHEN** a user extracts the release-specific tar.bz2 on a supported x86_64 host without network access and with a compatible `adb` available through a protected bounded PATH or fixed location
- **THEN** `./voboost-installer --install` uses its embedded product artifacts and system ADB without extracting another host file or loading a GUI runtime

# Gate: npm run test:rust -- device_core::tests::serial_and_path_candidate_surfaces_are_closed_and_bounded -- --exact

Gate contract: Maps Requirement `Linux publishes a dependency-minimal CLI tar.bz2`; Scenario `Linux installation starts from an extracted tar.bz2`. Preconditions: representative valid, relative, parent-containing and oversized PATH/serial values are supplied. Observable result: only the closed serial grammar and bounded absolute candidate sequence are admitted. Evidence boundary: pure host parser/planner; Linux ownership and `/proc` execution remain separate.

# Gate: npm run test:rust -- device_core::tests::bounded_supervisor_reaps_timeout_and_rejects_output_overflow -- --exact

Gate contract: Maps Requirement `Linux publishes a dependency-minimal CLI tar.bz2`; Scenario `Linux installation starts from an extracted tar.bz2`. Preconditions: disposable children exceed a short deadline or output bound. Observable result: the owned process group is killed/reaped and N+1 output is rejected. Evidence boundary: host subprocess test; real Linux ADB remains unverified.

# Gate: npm run test:rust -- device_core::tests::typed_transport_routes_inspection_management_restore_logs_and_uninstall -- --exact

Gate contract: Maps Requirement `Linux publishes a dependency-minimal CLI tar.bz2`; Scenario `Linux installation starts from an extracted tar.bz2`. Preconditions: a fake transport implements the Tauri-independent trait. Observable result: inspection, startup mode, Restore, logs and Uninstall map only to closed typed operations and absent operation falls through to installed inspection. Evidence boundary: core routing only; install staging, observation and uninstall absence receipt remain incomplete.

# Gate: npm run test:rust -- device_core::tests::shared_stage_plan_adds_only_staging_json_to_the_signed_closure -- --exact

Gate contract: Maps Requirement `Linux publishes a dependency-minimal CLI tar.bz2`; Scenario `Linux installation starts from an extracted tar.bz2`. Preconditions: the shared planner receives a signed fixture containing 69 files. Observable result: upload order adds only `staging.json` first and sealed inventory contains exactly 70 names. Evidence boundary: shared planning only; DeviceTransport streaming and native execution remain incomplete.

# Gate: npm run test:rust -- device_core::tests::c19_new_install_recovers_from_admission_and_inspection_errors_once -- --exact

Gate contract: Maps Requirement `Linux publishes a dependency-minimal CLI tar.bz2`; Scenario `Linux installation starts from an extracted tar.bz2`. Preconditions: a verified expanded 69-file product fixture and a fake transport expose one selected device and a new Install. Observable result: the core uploads `staging.json` first, streams all 69 signed files in chunks no larger than 64 KiB, seals exactly 70 names, invokes Install once, preserves one transaction through observation, and binds terminal APK evidence to `voboost.json`. Evidence boundary: host fake transport and signed fixture; Linux ADB and a physical device remain unverified.

# Gate: npm run test:rust -- device_core::tests::existing_restore_recovers_from_absence_and_inspection_error_without_admission -- --exact

Gate contract: Maps Requirement `Linux publishes a dependency-minimal CLI tar.bz2`; Scenario `Linux installation starts from an extracted tar.bz2`. Preconditions: canonical active Update and Restore reports include a reconnect with a changed boot ID. Observable result: Update retry remains unavailable and Restore adopts the existing transaction through reconnect without another admission. Evidence boundary: host parser and fake transport; Android init continuation remains unverified.

# Gate: npm run test:rust -- device_core::tests::uninstall_requires_new_boot_and_exact_external_absence_receipt -- --exact

Gate contract: Maps Requirement `Linux publishes a dependency-minimal CLI tar.bz2`; Scenario `Linux installation starts from an extracted tar.bz2`. Preconditions: a fake daemon request reaches `uninstall-absence-verify` and supplies a post-disconnect observation. Observable result: completion requires a changed boot ID and the exact ordered nine-check all-absent receipt; same-boot evidence is rejected. Evidence boundary: host fake transport; an actual reboot and vehicle absence remain unverified.

# Gate: npm run test:rust -- device_core::tests::fake_adb_process_binds_enumeration_and_logs_to_the_selected_serial -- --exact

Gate contract: Maps Requirement `Linux publishes a dependency-minimal CLI tar.bz2`; Scenario `Linux installation starts from an extracted tar.bz2`. Preconditions: a disposable fake ADB process reports one authorized serial and one valid VBOOSTLOG1 stream. Observable result: the retained runner enumerates that device and invokes the fixed log endpoint with exactly `-s`, that serial, and no caller-controlled device path. Evidence boundary: host subprocess argv and bytes; protected Linux PATH ownership and system ADB remain unverified.

# Unverified: Linux offline CLI tar.bz2

### Requirement: Beta1 desktop packages require no publisher signing secret

The beta1 workflow SHALL build ad-hoc-signed macOS packages and unsigned Windows and Linux packages without Apple Developer ID, Windows Authenticode, Linux GPG, or RPM signing identities. Publication SHALL bind every package through exact SHA-256 values, release evidence, and GitHub artifact attestations. No `.asc` sidecar SHALL enter the closed release inventory.

#### Scenario: Secret inventory has no desktop publisher key

- **WHEN** the beta1 publication workflow and final artifact inventory are validated
- **THEN** no desktop publisher-signing secret or Linux signature sidecar is accepted

# Gate: npm test -- --run tests/installer-repository-layout.test.ts -t "uses only beta1 ad-hoc macOS signing and no desktop publisher signing path"

Gate contract: Maps: Requirement `Beta1 desktop packages require no publisher signing secret`; Scenario `Secret inventory has no desktop publisher key`. Preconditions: The current installer package constructor and verification-only repository workflow are available. Observable result: The named test requires macOS ad-hoc signing and rejects Developer ID, Authenticode, GPG, RPM, signature sidecar, package publication, and signing-secret paths in the installer repository. Evidence boundary: Host source reachability only; the product beta1 workflow separately controls protected product roles, and no hosted package job or operating-system trust dialog is executed.

### Requirement: Packaged CLI platform boundaries are verified without a device

The common shipping CLI SHALL expose install, restore, uninstall, status, mode, logs, help and package verification. Desktop SHALL additionally expose dry-run, diagnostics and emulator-check and SHALL reject update during parsing. Linux standalone SHALL reject those desktop-only flags during parsing and SHALL retain its existing Linux-only offline update entrypoint. Windows alone SHALL expose license export. Linux update device acceptance SHALL remain unverified until measured on Linux; it SHALL NOT imply desktop update support.

#### Scenario: CI checks the actual shipping executable

- **WHEN** each platform package is constructed from its final executable
- **THEN** CI runs help and signed package verification against those exact executable bytes rather than substituting the standalone unit-test binary; parser rejection and dry-run semantics remain entrypoint unit tests because executing a regressed mutating command is not a safe no-device probe

# Gate: node --test src/build/packaged-cli-contract.test.ts
Gate contract: Maps Requirement `Packaged CLI platform boundaries are verified without a device`; Scenario `CI checks the actual shipping executable`. Preconditions: bounded injected process results represent the declared matrix. Observable result: missing commands and failed package verification are rejected, and the only executable invocations are help and package verification; no device action is requested. Evidence boundary: Host gate logic only; product package CI executes the actual shipping binary, and physical device workflows remain separate.

## Unverified

### Unverified: Closed offline installer package set

Affected requirement and scenario: Requirement `Every product release has one closed offline installer set`; Scenario `Complete desktop release inventory`. Host constructors now verify the signed product closure and exercise the three exact structural layouts with disposable fixtures. Protected workflow integration, final exact public names, cross-platform binaries, package signing and published byte evidence remain required.

### Unverified: Windows self-contained portable EXE

Affected requirement and scenario: Requirement `Windows publishes one self-contained portable executable`; Scenario `Windows installation starts from the release EXE`. The portable executable table, exact ADB trio, ADB-only temporary extraction source, WebView2 preflight, and absence of NSIS configuration have host tests. Windows compilation, runtime extraction tests, host-noninstallation observation, CLI console behavior and a real network-denied Windows VM remain required.

### Unverified: Architecture-specific macOS offline DMG layout

Affected requirement and scenario: Requirement `macOS publishes architecture-specific DMGs with one GUI app plus one CLI link`; Scenario `An architecture-specific macOS DMG is mounted`. Host constructor and CI-plan tests prove selected-architecture staging, the unchanged universal input, flat signed closure, canonical CLI link and absence of external ADB. Real mounted execution of both architecture-specific DMGs, physical-vehicle behavior, exact CI-built bytes and publication need separate platform evidence; host fixtures do not establish those observations.

### Unverified: Linux offline CLI tar.bz2

Affected requirement and scenario: Requirement `Linux publishes a dependency-minimal CLI tar.bz2`; Scenario `Linux installation starts from an extracted tar.bz2`. The standalone core host-tests exact device selection, verified 69-to-70 staging, Install adoption, installed management and startup mode, Restore reconnect adoption, bounded logs, and Uninstall with an external post-reboot absence receipt. A real Rust 1.98 x86_64 ELF built in an isolated Linux VM passed PIE, RELRO, NX stack, DT_NEEDED/ldd no-GUI, zero-network help/package-verification, and exact embedded-closure verification. The production constructor accepts only an x86-64 PIE with an exact manifest-derived Linux table, successful embedded package verification, the full operational help surface, release-matched output name, and a tar.bz2 with a byte-identical mode-0755 executable and pinned readable license and notice entries. System ADB against a physical device and the physical-device workflow remain unverified.

### Unverified: Source-free macOS image delivery

Maps: Requirement `macOS installer images exclude corresponding source` and its two scenarios. Host fixtures verify rejected source payloads and the exact package layout. A real mounted candidate requires its own complete inventory and executable verification; a companion source archive is not a prerequisite.

