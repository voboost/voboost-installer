## 1. Fix the zone-path drift

- [x] 1.1 `config/config-commands.json`: `start-daemon` command template —
  `/data/voboost/start.sh` → `/data/voboost-inject/start.sh`.
- [x] 1.2 `config/config-commands.json`: `stop-daemon` command template —
  `/data/voboost/stop.sh` / `/data/voboost/voboost-inject` →
  `/data/voboost-inject/stop.sh` / `/data/voboost-inject/voboost-inject`.
- [x] 1.3 `src-tauri/src/commands/cli_runner.rs`: `INIT_HOOK_BODY` — the
  `service voboost-inject /system/bin/sh ...` target and its doc comment
  updated to `/data/voboost-inject/start.sh`.
- [x] 1.4 `src-tauri/src/commands/cli_runner.rs`: `daemon_running_pid`'s pgrep
  pattern updated to `/data/voboost-inject/voboost-inject`.

## 2. Rebuild and gate

- [x] 2.1 Rebuild `voboost-install` (`cargo build --release`) — required
  because `include_str!` embeds `config-commands.json` at compile time; the
  fix is invisible on-device without this rebuild (verified: the bug
  reproduced even after editing the JSON, until rebuilding).
- [x] 2.2 `cargo test --lib install` — 22 tests pass, no regression.

## 3. Verify end-to-end on real hardware

- [x] 3.1 Before the fix: `make emulator-run`-equivalent (`voboost-install
  --install`) on `f0506h_for_arm64` (real device) started and observed the
  daemon in the STALE pre-migration `/data/voboost/` zone the whole time
  (confirmed via `ps`/`ls` — a leftover pre-migration daemon build was
  running there), while `/data/voboost-inject/` sat fully provisioned but
  never started.
- [x] 3.2 After the fix (rebuilt binary): `--install` starts and
  `verify-daemon` observes the daemon in the correct `/data/voboost-inject/`
  zone.
- [x] 3.3 Confirmed the real production init-hook path also matters: the
  device's `/system/etc/init/voboost.rc` (pre-migration state) pointed at
  `/data/voboost/start.sh` — the same bug class in the actual boot-time
  autostart path, not just the CLI-driven start/stop.

## 4. Spec sync

- [x] 4.1 Rewrite `install-scenario`'s "Provision scenario (CLI --install)"
  to the current ptrace-era step order and zone (this change's spec delta).
- [x] 4.2 Update "INIT_HOOK_BODY content" to the `/data/voboost-inject/`
  target.
- [x] 4.3 Update "daemon starts manually on the emulator" and "skip
  start-daemon if running" scenarios to match.
- [x] 4.4 Document the two known-but-unfixed gaps found during verification
  (uninstall doesn't wipe `/data/voboost-inject`; `--restore` doesn't cover a
  factory-reset-like data wipe) as explicit spec scenarios, not fixed here.

## 5. Follow-up (explicitly out of scope for this change)

- [ ] 5.1 `config-uninstall.json`: add `rm -rf /data/voboost-inject` so
  `--uninstall` leaves no trace of the current daemon zone (product
  contract: uninstall must restore the pre-install state exactly).
- [ ] 5.2 Design and implement a recovery path for "hook intact, `/data`
  payload missing" (factory reset), distinct from `--restore`'s "hook
  missing, payload intact" (OTA-reverted `/system`).
- [ ] 5.3 Re-introduce a `remount` step in `config-provision.json` before
  `write-init-hook` (non-fatal) — on real hardware `adb remount` succeeds
  (unlike the emulator), but provision itself never attempts it, so the
  init hook currently only gets written if the operator manually remounts
  `/system` first.
