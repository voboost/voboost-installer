# Retain GUI device selection

## Why

The packaged GUI rejects the existing device option and ordinary GUI discovery can select another device. Automated and user-launched GUI operations need the same immutable explicit target as the CLI.

## What Changes

- Accept the existing device option for GUI startup through the same DeviceSerial parser.
- Retain the typed target in actual launch state before native transport initialization.
- Restrict discovery, reconnect and every transport entrypoint to the retained target; reject conflicting command targets.
- Preserve default discovery without an explicit target and reject invalid or incompatible arguments before launch.

## Impact

- Capability: operation-adb-execution.
- Owners: process launch, device enumeration/selection and shared ADB transport.
- Verification: host tests of actual startup state and transport argv, not GUI or device acceptance.
