# operation-adb-execution Specification

## Purpose

Define typed, bounded ADB subprocess execution, including operation-specific output limits, deadlines, cancellation, termination, and process reaping.

## Requirements

### Requirement: ADB operations have typed bounds and deadlines

Each ADB operation SHALL select its fixed output bound and deadline from its operation type. Timeout or cancellation SHALL terminate and reap the owned child process; an open descendant pipe SHALL not extend execution beyond the operation deadline. A product upload SHALL hash and bound every input byte, then explicitly shut down and drop the owned ADB stdin pipe before awaiting process completion so the fixed device-side reader observes EOF.

#### Scenario: An ADB operation exceeds its deadline

- **WHEN** an operation-owned ADB child remains active past its typed deadline
- **THEN** the installer terminates and reaps the child and reports failure

#### Scenario: A product upload writes its final byte

- **WHEN** the verified packaged artifact has been written completely to ADB stdin
- **THEN** the installer closes that pipe before waiting so the device reader receives EOF and can commit the file

# Gate: npm run test:rust -- commands::adb::tests::operation_timeout_kills_and_reaps_child -- --exact

Gate contract: Maps: Requirement `ADB operations have typed bounds and deadlines`; Scenario `An ADB operation exceeds its deadline`. Preconditions: a test child exceeds the selected operation deadline. Observable result: the named test observes timeout, termination, and child reaping. Evidence boundary: host Rust subprocess test; it does not prove platform ADB behavior on a target device.

# Gate: npm run test:rust -- commands::adb::tests::product_stream_finalization_delivers_eof_before_waiting_for_the_child -- --exact

Gate contract: Maps: Requirement `ADB operations have typed bounds and deadlines`; Scenario `A product upload writes its final byte`. Preconditions: A child reads stdin until EOF while the production finalizer owns its pipe. Observable result: shutdown consumes and drops stdin before wait, and the child exits within the one-second bound. Evidence boundary: Host pipe lifecycle; packaged ADB and Android shell transport remain target evidence.

### Requirement: Log download uses one fixed bounded endpoint

GUI log download and CLI `--logs <directory>` SHALL execute exactly `adb -s <validated-serial> shell -T sh -c <fixed-exec-script>` through the same typed deadline, cancellation, process-group termination and reaping supervisor as other ADB operations. The GUI SHALL pass only the serial from its backend-owned startup inspection, and the Rust backend SHALL reselect that exact connected authorized device immediately before adding the fixed `-s` arguments. The GUI command SHALL accept no host or device path from the WebView; the Rust backend SHALL open the native folder picker and retain the returned host path. The CLI directory remains a trusted process argument handled only by the headless path, while its optional serial passes the same validation and reselection. The fixed script SHALL be exactly `exec /data/voboost/voboost-daemon --logs`, survive the existing device-shell quoting, preserve binary stdout separately from stderr and retain the remote exit status without a PTY. Nonzero exit or any stderr SHALL reject the export before parsing or archive publication. The export SHALL accept at most 400 MiB of payload plus a header of at most 64 KiB and the fixed 55-byte prefix, validate `VBOOSTLOG1` lengths and SHA-256, and publish a host tar.xz archive containing only `manifest.json`, `records.jsonl`, and `context.json`. The serialized manifest SHALL be at most 64 KiB. Host compression SHALL use system tar/XZ with fixed XZ level 9, fixed executable paths and argument arrays, no shell, and no caller-controlled compression environment. It SHALL terminate and reap an archive process after 120 seconds and return bounded native stderr on failure. The three input files SHALL use 0600 modes inside a 0700 input directory on POSIX hosts, and the same-directory temporary archive SHALL use mode 0600; input files SHALL be removed after compression or failure. The operation SHALL not acquire the device operation lock or accept a device path. archive publication SHALL use an unpredictable same-directory temporary file, durable completed bytes, and a no-replace final transition; failure or a destination collision SHALL leave no partial archive and SHALL never overwrite an existing file.

#### Scenario: The exporter fails before emitting a complete stream

- **WHEN** the fixed exporter exits nonzero or emits stderr, including binary stdout containing NUL or non-UTF8 bytes
- **THEN** transport preserves the exact stdout, separate stderr and remote status and the caller refuses publication without treating a local zero-status wrapper as a successful export

#### Scenario: A retained diagnostic export exceeds the former download limit

- **WHEN** the installer parses a valid stream containing more than 32 MiB of records
- **THEN** the shared 400 MiB payload budget accepts it without changing its records or context

# Gate: npm run test:rust -- commands::adb::tests::log_export_shell_transport_preserves_binary_bytes_and_remote_failure -- --exact

Gate contract: Maps Requirement `Log download uses one fixed bounded endpoint`; Scenario `The exporter fails before emitting a complete stream`. Preconditions: The real closed operation and serial encoder and real bounded host process supervisor execute success and exit126 fixtures. Observable result: Fixed no-PTY shell args decode to the exact exporter command, binary NUL/non-UTF8 bytes survive unchanged, stderr remains separate and nonzero status remains failure. Evidence boundary: Host quoting and process transport only; actual Android export needs the packaged CLI.

#### Scenario: Export bytes are malformed or oversized

- **WHEN** magic, version, lengths, digest, names, or size bounds are invalid
- **THEN** the installer rejects the export and does not publish a partial archive

#### Scenario: Log export hangs or the destination is occupied

- **WHEN** the device endpoint exceeds its deadline or another file occupies the selected final archive name
- **THEN** the installer terminates and reaps the ADB process or rejects the no-replace transition without overwriting the existing file

#### Scenario: Host compression fails or hangs

- **WHEN** the native archive program exits nonzero or exceeds its compression deadline
- **THEN** the installer returns a bounded native diagnostic, terminates and reaps an expired process, removes its owned input staging and publishes no partial archive

#### Scenario: A user downloads diagnostics for an installed product

- **WHEN** the user selects Download logs on the installed-product management screen
- **THEN** the path-free GUI command supplies the inspected serial and invokes the fixed backend operation without refreshing or changing device state
- **AND** the new-install welcome screen does not offer vehicle log download

# Gate: npm test -- --run tests/management-actions.test.tsx -t "downloads logs without refreshing or changing device state"

Gate contract: Maps Requirement `Log download uses one fixed bounded endpoint` and Scenario `A user downloads diagnostics for an installed product`. Preconditions: the management store contains a selected installed device and the typed log service returns a successful archive path. Observable result: the action invokes the log service with that serial without refreshing or changing device state. Evidence boundary: jsdom management wiring only; packaged dialog, ADB, and physical-device output remain unverified.

# Gate: npm test -- --run tests/welcome-logs.test.tsx -t "does not offer vehicle log download before a new installation"

Gate contract: Maps Requirement `Log download uses one fixed bounded endpoint` and Scenario `A user downloads diagnostics for an installed product`. Preconditions: the GUI displays the new-install welcome screen. Observable result: no Download logs action is offered and the log service is not invoked. Evidence boundary: jsdom frontend visibility only; no runtime export occurs.

# Gate: npm run test:rust -- commands::adb::tests::binary_log_export_is_bound_to_the_validated_selected_serial -- --exact

Gate contract: Maps Requirement `Log download uses one fixed bounded endpoint` and Scenario `A user downloads diagnostics before installation`. Preconditions: the fixed binary operation builder receives one validated serial and the Download logs operation. Observable result: its argv starts with exactly `-s`, that serial, and the fixed daemon log endpoint. Evidence boundary: host argv construction only; ADB reselection and physical-device output remain unverified.

# Gate: npm run test:rust -- commands::adb::tests::binary_operation_timeout_kills_and_reaps_child -- --exact

Gate contract: Maps Requirement `Log download uses one fixed bounded endpoint` and Scenario `Log export hangs or the destination is occupied`. Preconditions: the binary-output ADB runner owns a process that exceeds the log deadline. Observable result: the named test observes timeout, termination, and child reaping through the shared supervisor. Evidence boundary: host subprocess behavior; packaged ADB and a physical device remain unverified.

# Gate: npm run test:rust -- log_core::tests::oversized_and_extra_partition_are_rejected -- --exact

Gate contract: Maps Requirement `Log download uses one fixed bounded endpoint`; Scenario `Export bytes are malformed or oversized`. Preconditions: The wrapper materializes disposable role roots and the host fixture supplies oversized and extra-partition streams. Observable result: The parser rejects both before archive publication. Evidence boundary: Host parser only; packaged GUI and physical-device ADB remain separate gates.

# Gate: npm run test:rust -- log_core::tests::parses_digest_and_rejects_tampering -- --exact

Gate contract: Maps Requirement `Log download uses one fixed bounded endpoint`; Scenario `Export bytes are malformed or oversized`. Preconditions: The host fixture supplies a valid stream and byte, length, and digest substitutions. Observable result: Only the exact stream parses. Evidence boundary: Host parser only; device export remains unverified.

# Gate: npm run test:rust -- log_core::tests::archive_has_exact_safe_names -- --exact

Gate contract: Maps Requirement `Log download uses one fixed bounded endpoint`; Scenario `Export bytes are malformed or oversized`. Preconditions: A valid bounded export is available. Observable result: The published archive contains exactly the three fixed safe names and exact content readback in tar.xz. Evidence boundary: Native host archive writer on the tested OS only; user-selected destination behavior in a packaged installer is unverified.

# Gate: npm run test:rust -- log_core::tests::archive_publish_never_replaces_existing_destination -- --exact

Gate contract: Maps Requirement `Log download uses one fixed bounded endpoint` and Scenario `Log export hangs or the destination is occupied`. Preconditions: the host fixture fixes one final archive name and pre-creates a foreign file at that path. Observable result: publication fails, preserves the foreign bytes, and removes its owned temporary file. Evidence boundary: host filesystem behavior; removable and network destinations remain packaged-platform evidence.

# Gate: npm run test:rust -- log_core::tests::compression_timeout_kills_and_reaps_process -- --exact

Gate contract: Maps Requirement `Log download uses one fixed bounded endpoint` and Scenario `Host compression fails or hangs`. Preconditions: A native tar process waits on an open input pipe while the archive waiter applies a short test deadline through the production timeout branch. Observable result: The waiter reports timeout and the child is terminated and reaped. Evidence boundary: Native host subprocess lifecycle only; packaged Windows and Linux execution remains unverified.

# Gate: npm run test:rust -- log_core::tests::compression_failure_cleans_private_inputs_and_preserves_foreign_temporary -- --exact

Gate contract: Maps Requirement `Log download uses one fixed bounded endpoint` and Scenario `Host compression fails or hangs`. Preconditions: A valid stream enters private staging and the compression seam fails before publication, followed by a collided temporary path. Observable result: Input files have POSIX 0600 modes inside a 0700 directory, failure removes all owned files and leaves foreign temporary bytes untouched. Evidence boundary: Host staging and cleanup; real native failure diagnostics use the separate diagnostic gate.

# Gate: npm run test:rust -- log_core::tests::compression_failure_includes_native_diagnostic -- --exact

Gate contract: Maps Requirement `Log download uses one fixed bounded endpoint` and Scenario `Host compression fails or hangs`. Preconditions: Native tar receives an invalid fixed test argument and the production waiter drains stderr. Observable result: The returned failure contains the native diagnostic and elapsed time. Evidence boundary: Native host error propagation only; packaged platform-specific errors remain unverified.

# Gate: npm run test:rust -- log_core::tests::oversized_manifest_is_rejected_and_cleaned -- --exact

Gate contract: Maps Requirement `Log download uses one fixed bounded endpoint` and Scenario `Export bytes are malformed or oversized`. Preconditions: The host envelope would make the serialized manifest exceed 64 KiB. Observable result: Export fails before native compression and leaves no archive or private input directory. Evidence boundary: Host serialization and cleanup only.

# Unverified: Native log archives on packaged Windows and Linux

# Gate: npm run test:rust -- log_core::tests::expanded_retention_export_is_accepted -- --exact

Gate contract: Maps: Requirement `Log download uses one fixed bounded endpoint`; Scenario `A retained diagnostic export exceeds the former download limit`. Preconditions: The host parser receives valid JSON records exceeding 32 MiB and checks the exact stream envelope cap. Observable result: The shared 400 MiB payload budget accepts it without changing its records or context. Evidence boundary: Host parser only; packaged ADB throughput and compression timing require target evidence.

### Requirement: CLI diagnostics reads only fixed bounded device evidence

CLI `--diagnostics` SHALL accept no command or device path and SHALL select one validated device serial through the existing backend. It SHALL use the fixed readonly diagnostic operation with its typed output bound and deadline. The helper error read SHALL reject symlinks and require a root-owned single-link file, returning at most8192 bytes. It SHALL NOT request reboot, admission, SELinux mode changes or rights expansion.

#### Scenario: A caller supplies diagnostic shell or path arguments

- **WHEN** diagnostic arguments contain an additional path, command or inline path override
- **THEN** parsing rejects the request before executing a device action

# Gate: npm run test:rust -- command_boundary_tests::diagnostics_is_argument_free_and_rejects_shell_or_path_overrides -- --exact

Gate contract: Maps Requirement `CLI diagnostics reads only fixed bounded device evidence`; Scenario `A caller supplies diagnostic shell or path arguments`. Preconditions: the actual CLI parser receives the declared action and forbidden argument expansions. Observable result: only the closed argument-free mode passes. Evidence boundary: Host parser; physical helper evidence requires target execution.

### Requirement: Fixed vehicle diagnostics retain a coherent public snapshot upper bound

Ordinary diagnostics SHALL retain private fixed-key access outcomes separately from the closed public persistent vehicle projection. The fixed script SHALL read only bounded root-owned 0644 `/data/voboost/status.json`, reject substituted or untrusted public status, and acquire current boot identity and uptime after retaining the selected atomic status bytes. The printed uptime SHALL therefore be an upper bound for the selected snapshot's observation. Diagnostics SHALL not add utilities, widen stock privilege policy or change private state permissions.

#### Scenario: Status is atomically replaced during diagnostics

- **WHEN** the daemon publishes a newer status after diagnostics starts but before its status read
- **THEN** diagnostics retains those status bytes before sampling its uptime upper bound and the production consumer does not reject the valid observation as future solely because of the earlier diagnostic start

# Gate: node --test --test-name-pattern='^packaged diagnostic retains status before uptime$' observation/persistent-state.test.ts

Gate contract: Maps: Requirement `Fixed vehicle diagnostics retain a coherent public snapshot upper bound`; Scenario `Status is atomically replaced during diagnostics`. Preconditions: The production fixed shell snippet runs against actual host files with host path and owner mapping and a GNU-stat compatibility adapter; the real status read advances the fixture clock from 100.00 to 100.10 with snapshot time 100.05. Observable result: The exact snippet reads status before the upper clock and the production consumer accepts the retained boolean. Evidence boundary: Real host shell ordering and filesystem metadata; mapped host ownership does not prove Android root-domain accessibility.

# Unverified: Ordinary diagnostic public projection on Android

Maps: Requirement `Fixed vehicle diagnostics retain a coherent public snapshot upper bound`; Scenario `Status is atomically replaced during diagnostics`. Unavailable observation: Packaged ADB diagnostics under the post-reboot stock privilege and SELinux domains, including denied private state and readable public status. Why unavailable: This isolated stage does not build or contact a guest. Closure evidence: Exact immutable kit raw diagnostics and independent management readback after reboot with no privilege-policy expansion.

### Requirement: CLI target selection is explicit and retained for native ADB operations

The installer CLI SHALL accept only `--device ID` as its validated device selector and reject missing, invalid or duplicate values, `--device-serial` and `--adb-server-port`. The same macOS binary SHALL use its embedded ADB host for physical USB and explicitly selected canonical `emulator-N` devices. N SHALL be an even canonical decimal u16 at least 1024, with raw endpoint derived by checked addition of one. The invocation SHALL retain one immutable target, connect only to numeric IPv4 loopback 127.0.0.1, disable USB discovery for an emulator and expose no arbitrary host, port, scanner, fallback or ADB server lifecycle. Native text, binary, upload, control and fixed QNX duplex operations SHALL share existing CNXN/AUTH, generation, shell-v2, cancellation and bounds. Reconnect SHALL contact only the retained target and issue a new generation; stale generations SHALL fail. Socket connect, partial packet reads, writes and shutdown SHALL be bounded, and cancellation SHALL preserve unrelated streams. No diagnostic SDK feature or SDK executable SHALL be required. Offline `--adb-backend` SHALL report `direct` without device selection or ADB contact. Help and package verification SHALL remain target-free. Existing macOS gui-test startup SHALL retain its validated canonical emulator-N configuration before native initialization and SHALL reject raw socket aliases; ordinary GUI startup SHALL accept the same device option and shared DeviceSerial grammar as the CLI. The explicit target SHALL be retained before transport initialization, filter GUI device discovery and reconnect, and reject another serial at text, binary, upload, control and child-helper transport boundaries. GUI device selection without a headless action SHALL remain GUI launch. Without the option, existing default discovery SHALL remain unchanged. Windows and Linux SHALL retain their external backends with the same explicit-target fence.

#### Scenario: A caller selects one exact device identifier

- **WHEN** the parser receives a valid physical identifier or canonical emulator selection
- **THEN** it retains the exact identifier, rejects duplicate and obsolete options and leaves offline operations target-free

#### Scenario: One native binary selects USB or one emulator

- **WHEN** separate invocations select physical USB or one of two canonical emulator identifiers
- **THEN** the target parser retains USB or derives exactly N+1 and rejects malformed or changed emulator targets

#### Scenario: Existing GUI tests retain their configured emulator

- **WHEN** macOS gui-test startup receives its configured canonical emulator serial
- **THEN** it retains that target before native initialization, rejects raw socket aliases and rejects a conflicting explicit GUI target

#### Scenario: Raw loopback operations share native ADB semantics

- **WHEN** an owned host peer exchanges raw ADB packets with the selected native attachment
- **THEN** discovery, shell-v2 stdout/stderr/exit, input EOF, cancellation, authentication, feature rejection, reconnect and stale generations follow the native contracts
- **AND** malformed or incomplete packets fail closed and bounded shutdown releases owned sockets

#### Scenario: GUI retains the selected device across reconnect and operations

- **WHEN** GUI startup supplies a valid existing device option and other devices appear or the selected device disconnects
- **THEN** only the selected device is offered, disappearance does not choose another device, and operations and helper argv retain the selected serial
- **AND** another requested operation serial is rejected before transport dispatch

#### Scenario: GUI device arguments fail before launch

- **WHEN** GUI device arguments are missing, invalid, duplicated, obsolete or combined with install-only flags
- **THEN** startup reports an error without launching GUI or an accidental headless install

# Gate: npm run test:rust -- command_boundary_tests::gui_device_option_keeps_gui_mode_and_native_selection -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `GUI retains the selected device across reconnect and operations`, contributing branch `GUI startup`. Preconditions: The actual process parser and launch-options constructor receive the existing device option without a headless action. Observable result: GUI mode and the exact native startup target are retained. Evidence boundary: Host startup state, not a launched packaged GUI.

# Gate: npm run test:rust -- command_boundary_tests::gui_device_startup_retains_discovery_reconnect_and_operation_target -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `GUI retains the selected device across reconnect and operations`, contributing branch `selection and reconnect`. Preconditions: Actual GUI launch state receives physical and emulator identifiers with foreign, missing, unauthorized and reconnected inventories. Observable result: Only the selected device is exposed, another requested serial fails, conflicting GUI fixture configuration fails, and no-selector defaults remain unchanged. Evidence boundary: Host launch state and production selection policy; actual GUI and device behavior remain separate.

# Gate: npm run test:rust -- commands::adb::tests::gui_device_target_reaches_actual_child_argv_and_rejects_foreign_dispatch -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `GUI retains the selected device across reconnect and operations`, contributing branch `transport and child argv`. Preconditions: Actual GUI startup options feed production text and binary transport builders with an owned host child fixture. Observable result: Wait, root, reboot, boot-read and binary child argv retain the selected serial; foreign and malformed global dispatch requests fail before execution. Evidence boundary: Real host subprocess argv and native argument construction, not Android, USB or emulator acceptance.

# Gate: npm run test:rust -- command_boundary_tests::gui_device_arguments_fail_without_accidental_headless_launch -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `GUI device arguments fail before launch`. Preconditions: Actual process parsing receives missing, malformed, duplicated, obsolete or incompatible device arguments. Observable result: Invalid input fails, device-only input remains GUI, and explicit status remains headless. Evidence boundary: Host process routing and validation; no GUI or device starts.

# Unverified: Packaged GUI explicit-target runtime

Host startup state and transport tests do not establish a real packaged GUI connection, operation, disconnect or reconnect on a target. Those coordinated runtime scenarios have not run.

# Gate: npm run test:rust -- command_boundary_tests::device_option_selects_the_exact_identifier_and_rejects_duplicates -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `A caller selects one exact device identifier`. Preconditions: The production CLI parser receives canonical, malformed, duplicate and obsolete arguments. Observable result: Exact identifiers survive while invalid options fail. Evidence boundary: Host parsing only.

# Gate: npm run test:rust -- adb::tests::target_selection_is_closed_and_uses_raw_loopback_port -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `One native binary selects USB or one emulator`. Preconditions: The production target parser receives physical and two emulator identifiers plus port boundaries and malformed variants. Observable result: USB is retained, emulator ports use N+1 and other serials are rejected for an immutable target. Evidence boundary: Host target construction only; no device contact.

# Gate: npm run test:rust -- command_boundary_tests::gui_test_target_is_retained_before_native_initialization_without_a_cli_alias -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Existing GUI tests retain their configured emulator`. Preconditions: The actual startup target selector receives ordinary GUI, configured GUI and explicit headless selections. Observable result: GUI test configuration is retained, normal GUI without a selector remains target-free, and an explicit GUI selector uses the shared parser and startup target. Evidence boundary: Host selection and validation; no GUI or device starts.

# Gate: npm run test:rust -- --features gui-test device_core::gui_target_tests::native_gui_target_is_canonical_and_has_no_raw_socket_alias -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Existing GUI tests retain their configured emulator`. Preconditions: The actual macOS gui-test validator receives canonical boundary ports, malformed ports and a raw alias. Observable result: Only canonical even emulator-N ports1024..65534 pass. Evidence boundary: Host selection and validation; no GUI or device starts.

# Gate: node scripts/test-adb-loopback.mjs --case abi-selection

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `One native binary selects USB or one emulator`. Preconditions: An owned IPv4 raw listener and a host with native USB disabled. Observable result: The ABI rejects invalid ports and target replacement, reaches only the owned N+1 endpoint with raw CNXN and exposes only the exact alias. Evidence boundary: Native C ABI and owned host sockets; physical USB remains separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case shell-stream

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `shell-stream`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Exact shell-v2 A_OPEN; fragmented shell header/body; binary stdout containing NUL/CRLF/0xff; separate binary stderr; explicit empty stdin EOF; remote exit 255 and event ordering. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case upload-eof

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `upload-eof`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Exact 256 KiB + 7 binary upload; partial input admission at the configured 4096-byte bound; CloseStdin follows every byte; peer verifies and echoes exact bytes; exit 7. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case cancel-isolation

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `cancel-isolation`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Cancellation sends CLSE for exactly one held stream and CANCELLED terminal; another stream on the same transport returns its output and successful exit. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case auth-signature

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `auth-signature`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Actual Security.framework RSA signature over a 20-byte token is independently verified; repeated challenge produces exact NUL-terminated owned Android public key; CNXN authorizes and shell succeeds. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case auth-unauthorized

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `auth-unauthorized`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Keyless AUTH reaches unauthorized state; shell is denied and no service/data request is emitted. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case missing-shell-v2

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `missing-shell-v2`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Online peer lacking shell_v2 returns UNSUPPORTED and receives no A_OPEN. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case malformed-magic

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `malformed-magic`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Incorrect packet magic closes the connection within 1.5 s; host remains callable and peer cannot be used. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case malformed-size

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `malformed-size`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: UINT32_MAX payload length closes the connection within 1.5 s; host remains callable and peer cannot be used. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case malformed-checksum

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `malformed-checksum`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Incorrect legacy CNXN checksum closes the connection within 1.5 s. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case truncated-header

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `truncated-header`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: EOF after 9 header bytes closes the native connection within 1.5 s. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case truncated-payload

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `truncated-payload`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: EOF after a complete header plus only 5 payload bytes closes the native connection within 1.5 s. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case stls

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `stls`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: STLS request fails closed without TLS or process abort. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case reconnect-generation

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `reconnect-generation`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Disconnect emits removal for the old generation; retry to the same owned endpoint produces a new generation; old generation is STALE_DEVICE and fresh shell succeeds. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case shutdown-idle

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `shutdown-idle`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Shutdown interrupts an idle native reader; zero-time call returns within 250 ms and retry completes within 2.5 s. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case shutdown-partial

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `shutdown-partial`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: The same bounds hold while the native reader waits for an incomplete header. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case shutdown-write

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `shutdown-write`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: The same bounds hold after withholding peer acknowledgement until stream input remains WOULD_BLOCK for 100 cycles; normal SIGPIPE policy remains in force. This is ABI stream backpressure, distinct from the following native write test. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case legacy-checksum

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `legacy-checksum`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Correct checksummed legacy CNXN and shell data remain usable. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case control-services

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `control-services`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Exact root:/remount:/reboot: destinations, unsupported stdin, unframed binary response and terminal without shell exit; zero checksums accepted after modern CNXN negotiation. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case packet-deadline

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `packet-deadline`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: An incomplete header held open is disconnected within 6.5 s, exercising the 5 s packet assembly deadline. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case transport-close-io

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `transport-close-io`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Direct production BlockingConnection has simultaneous pending Read and blocked Write against an owned non-reading socket; repeated Close interrupts both within 1.5 s. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case transport-write-deadline

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `transport-write-deadline`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Direct production Write blocks on an owned non-reading socket and returns false in 4..7.5 s, exercising its 5 s deadline. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case packet-eintr-deadline

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `packet-eintr-deadline`. Preconditions: The current production closure and an owned numeric-loopback peer run in a separate macOS host process with USB disabled. Observable result: Repeated targeted signals preserve the5second absolute packet deadline; Read completes naturally without forced Close. Evidence boundary: Native C ABI or BlockingConnection and owned host sockets; Android, QNX and IOKit are separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case device-event-budget

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `device-event-budget`. Preconditions: The current native production closure and owned host fixtures run with USB disabled; lifecycle regressions use a narrow white-box translation unit outside the production inventory. Observable result: Reject and disconnect oversized peer metadata, charge owned serial/model/product/payload bytes, and preserve a DEVICE_REMOVED while4096output bytes occupy the ordinary budget. Evidence boundary: Native host behavior only; Android, QNX and IOKit remain separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case malformed-ack-leak

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `malformed-ack-leak`. Preconditions: The current native production closure and owned host fixtures run with USB disabled; lifecycle regressions use a narrow white-box translation unit outside the production inventory. Observable result: Repeated malformed64KiB ACK payloads retain less than1MiB allocator memory after a FIFO processing marker; the former implementation retained over1MiB. Evidence boundary: Native host behavior only; Android, QNX and IOKit remain separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case packet-backlog-bound

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `packet-backlog-bound`. Preconditions: The current native production closure and owned host fixtures run with USB disabled; lifecycle regressions use a narrow white-box translation unit outside the production inventory. Observable result: Pause the real looper and limit pre-looper local transport admission to4MiB payload and64packets; process callbacks and recover admission for a fresh transport. Evidence boundary: Native host behavior only; Android, QNX and IOKit remain separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case socket-backlog-bound

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `socket-backlog-bound`. Preconditions: The current native production closure and owned host fixtures run with USB disabled; lifecycle regressions use a narrow white-box translation unit outside the production inventory. Observable result: Aggregate live and closing socket queued payload stays at most4MiB and256nonempty blocks; offending stream closes and an unrelated stream remains usable. This is a queued payload/block bound, not an RSS claim. Evidence boundary: Native host behavior only; Android, QNX and IOKit remain separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case event-replacement-admission

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `event-replacement-admission`. Preconditions: The current native production closure and owned host fixtures run with USB disabled; lifecycle regressions use a narrow white-box translation unit outside the production inventory. Observable result: A rejected oversized same-serial new generation retains the old truthful queued removal and its accounting until delivery. Evidence boundary: Native host behavior only; Android, QNX and IOKit remain separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case shutdown-device-retry

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `shutdown-device-retry`. Preconditions: The current native production closure and owned host fixtures run with USB disabled; lifecycle regressions use a narrow white-box translation unit outside the production inventory. Observable result: A pending removal retry and event remain safely drainable after successful shutdown and looper disposal. Evidence boundary: Native host behavior only; Android, QNX and IOKit remain separate acceptance.

# Gate: node scripts/test-adb-loopback.mjs --case control-overflow-terminal

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Raw loopback operations share native ADB semantics`, contributing named branch `control-overflow-terminal`. Preconditions: The current native production closure and owned host fixtures run with USB disabled; lifecycle regressions use a narrow white-box translation unit outside the production inventory. Observable result: A real opened ROOT operation reaches the production local socket overflow branch under deterministic test-only queue pressure and returns VAB_TRUNCATED rather than successful EOF. Evidence boundary: Native host behavior only; Android, QNX and IOKit remain separate acceptance.

# Unverified: Unified native transport on Android QNX and physical USB

## Unverified

### Unverified: Native log archives on packaged Windows and Linux

Affected requirement and scenarios: Requirement `Log download uses one fixed bounded endpoint`; Scenarios `Export bytes are malformed or oversized`, `Log export hangs or the destination is occupied`, and `Host compression fails or hangs`. Native macOS host export and independent archive readback are available. Packaged Windows system tar/XZ execution and Linux GNU tar plus fixed /usr/bin/xz execution are unavailable on this macOS host; their real archive, timeout and destination behavior needs each supported packaged platform. Windows security descriptors are inherited from the selected directory and have no POSIX mode claim.

### Unverified: Unified native transport on Android QNX and physical USB

Affected Requirement: `CLI target selection is explicit and retained for native ADB operations`; Scenarios: `One native binary selects USB or one emulator` and `Raw loopback operations share native ADB semantics`. Unavailable observation: The same candidate bytes using real IOKit and pinned Voyemu, including its independent server, authentication trust, ordinary and QNX streams, cancellation, root and reboot. Why unavailable: The host task owns no VM, ADB or physical session. Closure evidence: Coordinator executes the reviewed candidate in both environments and retains transport identity and independent observer continuity.

