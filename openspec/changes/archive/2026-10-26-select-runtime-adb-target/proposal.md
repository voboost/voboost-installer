# Runtime device selection

## Why

The diagnostic SDK adapter compiles the emulator serial and private server port into the binary. The user requires a single device option, with the private server derived from the verified Voyemu console-port contract.

## What Changes

Use only `--device`, reject the former selector and arbitrary port options, and retain one immutable diagnostic emulator target whose loopback server is console port plus 20000 with checked addition. Keep the existing compile-bound SDK executable authority, typed operations and production native USB behavior.
