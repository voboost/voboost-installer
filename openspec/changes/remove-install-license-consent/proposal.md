# Remove mandatory installation license acknowledgement

## Why

The product owner requested ordinary MIT distribution without a mandatory licence screen or acceptance prompt. Installation is already an explicit user action.

## What changes

Remove the GUI licence step, in-memory acceptance capability and CLI `--eula` option. Preserve packaged MIT and third-party notices, the license menu, device selection, signed package verification and transaction ownership. Update GUI/CLI callers, tests and EN/RU documentation.

## Impact

The GUI proceeds from Welcome to Connection. CLI Install works without terminal input. Removed `--eula` arguments are rejected; callers must omit them. No device protocol, state format, signing authority or release artifact changes belong to this change.
