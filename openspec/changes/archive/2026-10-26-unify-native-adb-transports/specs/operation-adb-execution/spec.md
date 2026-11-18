## REMOVED Requirements

### Requirement: CLI target selection is explicit and retained for diagnostic SDK operations

**Reason**: The SDK split is superseded by the native target contract.

**Migration**: Use the same binary and `--device emulator-N`; raw transport uses N+1.

## ADDED Requirements

### Requirement: CLI target selection is explicit and retained for native ADB operations

The installer CLI SHALL accept only `--device ID` as its validated device selector and reject missing, invalid or duplicate values, `--device-serial` and `--adb-server-port`. The same macOS binary SHALL use its embedded ADB host for physical USB and explicitly selected canonical `emulator-N` devices. N SHALL be an even canonical decimal u16 at least 1024, with raw endpoint derived by checked addition of one. The invocation SHALL retain one immutable target, connect only to numeric IPv4 loopback 127.0.0.1, disable USB discovery for an emulator and expose no arbitrary host, port, scanner, fallback or ADB server lifecycle. Native text, binary, upload, control and fixed QNX duplex operations SHALL share existing CNXN/AUTH, generation, shell-v2, cancellation and bounds. Reconnect SHALL contact only the retained target and issue a new generation; stale generations SHALL fail. Socket connect, partial packet reads, writes and shutdown SHALL be bounded, and cancellation SHALL preserve unrelated streams. No diagnostic SDK feature or SDK executable SHALL be required. Offline `--adb-backend` SHALL report `direct` without device selection or ADB contact. Help and package verification SHALL remain target-free. Existing macOS gui-test startup SHALL retain its validated canonical emulator-N configuration before native initialization and SHALL reject raw socket aliases; ordinary GUI startup SHALL retain USB enumeration without a new --device grammar. Windows and Linux SHALL retain their external backend behavior.

#### Scenario: A caller selects one exact device identifier

- **WHEN** the parser receives a valid physical identifier or canonical emulator selection
- **THEN** it retains the exact identifier, rejects duplicate and obsolete options and leaves offline operations target-free

#### Scenario: One native binary selects USB or one emulator

- **WHEN** separate invocations select physical USB or one of two canonical emulator identifiers
- **THEN** the target parser retains USB or derives exactly N+1 and rejects malformed or changed emulator targets

#### Scenario: Existing GUI tests retain their configured emulator

- **WHEN** macOS gui-test startup receives its configured canonical emulator serial
- **THEN** it retains that target before native initialization, rejects raw socket aliases and leaves ordinary GUI grammar unchanged

#### Scenario: Raw loopback operations share native ADB semantics

- **WHEN** an owned host peer exchanges raw ADB packets with the selected native attachment
- **THEN** discovery, shell-v2 stdout/stderr/exit, input EOF, cancellation, authentication, feature rejection, reconnect and stale generations follow the native contracts
- **AND** malformed or incomplete packets fail closed and bounded shutdown releases owned sockets

# Gate: npm run test:rust -- command_boundary_tests::device_option_selects_the_exact_identifier_and_rejects_duplicates -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `A caller selects one exact device identifier`. Preconditions: The production CLI parser receives canonical, malformed, duplicate and obsolete arguments. Observable result: Exact identifiers survive while invalid options fail. Evidence boundary: Host parsing only.

# Gate: npm run test:rust -- adb::tests::target_selection_is_closed_and_uses_raw_loopback_port -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `One native binary selects USB or one emulator`. Preconditions: The production target parser receives physical and two emulator identifiers plus port boundaries and malformed variants. Observable result: USB is retained, emulator ports use N+1 and other serials are rejected for an immutable target. Evidence boundary: Host target construction only; no device contact.

# Gate: npm run test:rust -- command_boundary_tests::gui_test_target_is_retained_before_native_initialization_without_a_cli_alias -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for native ADB operations`; Scenario `Existing GUI tests retain their configured emulator`. Preconditions: The actual startup target selector receives ordinary GUI, configured GUI and explicit headless selections. Observable result: GUI test configuration is retained, normal GUI remains target-free and CLI device without action remains rejected. Evidence boundary: Host selection and validation; no GUI or device starts.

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

### Unverified: Unified native transport on Android QNX and physical USB

Affected Requirement: `CLI target selection is explicit and retained for native ADB operations`; Scenarios: `One native binary selects USB or one emulator` and `Raw loopback operations share native ADB semantics`. Unavailable observation: The same candidate bytes using real IOKit and pinned Voyemu, including its independent server, authentication trust, ordinary and QNX streams, cancellation, root and reboot. Why unavailable: The host task owns no VM, ADB or physical session. Closure evidence: Coordinator executes the reviewed candidate in both environments and retains transport identity and independent observer continuity.

