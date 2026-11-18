## ADDED Requirements

### Requirement: CLI target selection is explicit and retained for diagnostic SDK operations

The installer CLI SHALL accept only `--device ID` as its exact validated device selector and SHALL reject missing, invalid or duplicate values, the former `--device-serial` option and the unaccepted `--adb-server-port` option. The macOS diagnostic SDK backend SHALL require one explicit canonical even-port emulator serial before device execution and SHALL derive its private ADB server port by checked u16 addition of 20000 to that emulator console port. It SHALL retain the immutable derived target for one invocation and use it for discovery, ordinary, binary, streaming and the closed QNX bridge operations. It SHALL address only fixed loopback 127.0.0.1, clear inherited ADB endpoint overrides, reject overflow, physical or unselected targets and provide no fallback. SDK executable path and integrity authority SHALL remain build inputs. Production native USB SHALL retain its existing physical-device behavior through `--device`. Existing help, backend identification and package verification SHALL remain independent of device selection and SHALL not contact ADB.

#### Scenario: A caller selects one exact device identifier

- **WHEN** a caller uses the device option with a separate or equals value
- **THEN** the exact validated identifier is retained and missing, invalid, duplicate, former or unaccepted transport options are rejected

#### Scenario: One diagnostic binary selects two emulator devices

- **WHEN** one compiled diagnostic adapter receives two different canonical emulator serials in separate invocations
- **THEN** each authority derives and retains its own private loopback server, rejects overflow and cannot target a physical or other emulator device

# Gate: npm run test:rust -- command_boundary_tests::device_option_selects_the_exact_identifier_and_rejects_duplicates -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for diagnostic SDK operations`; Scenario `A caller selects one exact device identifier`. Preconditions: The production desktop parser receives the sole selector spelling and malformed, duplicate or obsolete options. Observable result: Exact identifiers survive and invalid combinations fail. Evidence boundary: Host CLI parsing; connected device behavior remains separate evidence.

# Gate: npm run test:rust -- utils::platform::emulator_test_config_tests::one_binary_retains_two_devices_and_derives_private_servers -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for diagnostic SDK operations`; Scenario `One diagnostic binary selects two emulator devices`. Preconditions: The host test supplies two immutable parsed emulator targets to the real retained executable command configurator. Observable result: Each command contains its derived loopback port, inherited overrides are removed and other serials fail. Evidence boundary: Host authority and argv construction; actual SDK, Android and QNX connections remain unverified here.

# Gate: npm run test:rust -- command_boundary_tests::diagnostic_device_selection_requires_one_emulator_and_has_no_port_option -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for diagnostic SDK operations`; Scenario `One diagnostic binary selects two emulator devices`. Preconditions: The real parser receives device, no-device, physical and obsolete transport selections. Observable result: Diagnostic target construction accepts only a canonical nonoverflowing emulator, existing offline modes remain target-free and arbitrary port selection is rejected. Evidence boundary: Host parser and invocation target construction; no ADB process runs.

# Gate: npm run test:rust -- commands::adb::emulator_test_operation_tests::runtime_target_reaches_discovery_text_binary_and_stream_commands -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for diagnostic SDK operations`; Scenario `One diagnostic binary selects two emulator devices`. Preconditions: Two immutable derived targets enter the real discovery filter, text operation runner and binary runner using a host echo executable. Observable result: Each retained argv contains its selected serial and derived loopback port for discovery, root, binary logs and the fixed product stream command. Evidence boundary: Real host subprocess forwarding; stream input transfer, SDK ADB, Android and QNX require separate runtime evidence.

# Gate: npm run test:rust -- commands::adb::emulator_test_operation_tests::selected_operations_cannot_reach_physical_or_unselected_devices -- --exact

Gate contract: Maps: Requirement `CLI target selection is explicit and retained for diagnostic SDK operations`; Scenario `One diagnostic binary selects two emulator devices`. Preconditions: Typed text, binary, stream and diagnostic operations receive the selected emulator, no serial, a physical serial or another emulator. Observable result: Device operations accept only the selected serial, discovery omits other devices and server/discovery operations reject an explicit unselected serial. Evidence boundary: Host closed-operation validation; no device command executes.

# Unverified: Diagnostic runtime target transport on Android and QNX

## Unverified

### Unverified: Diagnostic runtime target transport on Android and QNX

Affected Requirement: `CLI target selection is explicit and retained for diagnostic SDK operations`; Scenario: `One diagnostic binary selects two emulator devices`. Unavailable observation: Real discovery, ordinary, binary, streaming and QNX bridge execution through two runtime-selected SDK servers. Why unavailable: This source and host-test task does not own a guest or ADB session. Closure evidence: Coordinator runs the rebuilt diagnostic binary against two explicit emulator devices and retains actual Android and QNX observations.
