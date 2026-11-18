## MODIFIED Requirements

### Requirement: Emulator acceptance uses closed backend actions

CLI `--emulator-check /absolute/request.json --device emulator-PORT` SHALL accept only declared UI, diagnostic, reboot and approved fixture actions. It SHALL reject unknown fields, arbitrary shell commands, physical serials, noncanonical odd emulator ports, oversized inputs and coordinates outside the bounded display. Except for mandatory boot-observation, it SHALL verify QEMU and Enforcing before requesting root, then verify root and Enforcing before an action. Closed inspect, resident-status, screenshot and UI snapshot observations SHALL retain an active writer lease and use only an already-rooted, Enforcing connection, without root provisioning; UI mutations SHALL retain exclusive writer ownership. Inspect SHALL report the fixed system boot-completed property so each intermediate installation boot can be verified before its UI is captured. Fixture install SHALL verify the fixed acceptance SHA-256 and freeze the bytes in a private host snapshot before invoking packaged ADB. Screenshots SHALL publish a new private PNG without replacing another file. The declared `sleep` and `wake` keys SHALL send only Android KEYCODE_SLEEP (223) and KEYCODE_WAKEUP (224), respectively, allowing acceptance to exercise the emulator power transition and resume the display without a reboot or an arbitrary keycode. This emulator transition SHALL NOT be treated as proof of physical vehicle ACC behavior.

#### Scenario: An input attempts to expand target authority

- **WHEN** a request adds a command field, arbitrary package removal, shell text, invalid coordinates or a physical serial
- **THEN** the backend rejects it before executing the requested action

# Gate: npm run test:rust -- commands::emulator_check::tests::request_rejects_shell_overrides_and_unbounded_ui_inputs -- --exact

Gate contract: Maps Requirement `Emulator acceptance uses closed backend actions`; Scenario `An input attempts to expand target authority`. Preconditions: closed request deserialization and validation receive shell overrides and out-of-range values. Observable result: all supplied authority expansions are rejected. Evidence boundary: host validation; QEMU, UID and Enforcing probes remain emulator evidence.

# Gate: npm run test:rust -- commands::emulator_check::tests::every_action_uses_closed_arguments_and_requires_an_emulator -- --exact

Gate contract: Maps Requirement `Emulator acceptance uses closed backend actions`; Scenario `An input attempts to expand target authority`. Preconditions: canonical and invalid serials plus declared UI actions are supplied. Observable result: only canonical even emulator ports pass and UI actions resolve to fixed arguments. Evidence boundary: host operation construction; physical devices are not exercised.

