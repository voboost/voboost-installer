## Tasks

- [x] Inspect the actual launch, native initialization, enumeration and transport paths.
- [x] Apply the strictly validated target contract and reproduce GUI-option rejection.
- [x] Retain one typed launch target across GUI discovery and all transport entrypoints.
- [x] Verify real startup state, selected-device reconnect, foreign-device rejection and transport argv.
- [x] Synchronize paired documentation, archive and strictly revalidate.

Actual GUI startup regression failed before the fix. Four focused tests passed after the fix; the expanded startup, selection, native target and actual child-argv packet passed 38 tests with no failures or skips. Rust formatting passed for the five touched source files. Paired product documentation passed its nine checks. GUI/VM, packaged runtime and physical acceptance remain unrun.
