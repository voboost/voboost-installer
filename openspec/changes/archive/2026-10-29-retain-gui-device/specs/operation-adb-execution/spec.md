## MODIFIED Requirements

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

