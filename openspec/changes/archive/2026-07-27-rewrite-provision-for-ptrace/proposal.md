## Why

The `install-scenario` spec still documents the old frida-era provision flow
in full detail: `disable-verity` → `reboot` → `remount` → `setenforce` →
`/data/voboost/{agents,run,logs}` (mkdir), a dynamic per-agent-directory push,
`INIT_HOOK_BODY` starting `/data/voboost/start.sh`, and a `setenforce 0`
step "required for frida-core on the emulator". None of that matches the
current, already-uncommitted `config-provision.json` (rewritten for the
ptrace/Java-agents architecture): no verity/remount/setenforce steps at all
(SELinux stays Enforcing, per `voboost-inject`'s committed policy), a fixed
zone `/data/voboost-inject/` with a `payload/{arm64-v8a,armeabi-v7a}/`
layout, one `agents.dex` bundle instead of a per-agent directory, and a
`manifest.json`/`manifest.sig` push instead of nothing.

On top of that already-uncommitted rewrite, this session found and fixed a
second, separate bug: two of the config-driven step *templates* in
`config-commands.json` (`start-daemon`, `stop-daemon`) and the real
production init-hook body baked into `cli_runner.rs::INIT_HOOK_BODY` were
never updated to the new `/data/voboost-inject/` zone — they still ran
`/data/voboost/start.sh` / `/data/voboost/stop.sh` and referenced
`/data/voboost/voboost-inject` for the running-daemon pgrep check. Because
`pgrep -f voboost-inject` matches both the old and new zone paths by
substring, this drift was invisible from process listing alone: the daemon
that actually started (and that `verify-daemon` observed) was running from
the stale `/data/voboost/` zone the whole time, not the new
`/data/voboost-inject/` zone the rest of provisioning had just populated.
**This would have broken both `make emulator-run` and the real init-hook
boot-time autostart on a physical device** (the exact path baked into
`/system/etc/init/voboost.rc`).

## What Changes

- Rewrite `install-scenario`'s "Provision scenario (CLI `--install`)"
  requirement (and related scenarios: "daemon starts manually on the
  emulator", "INIT_HOOK_BODY content", "skip start-daemon if running") to
  describe the actual current step order and zone (`/data/voboost-inject/`),
  replacing the stale frida-era description.
- Fix `config-commands.json`'s `start-daemon`/`stop-daemon` command templates
  and `cli_runner.rs::INIT_HOOK_BODY` (+ its `daemon_running_pid` pgrep
  pattern) to use `/data/voboost-inject/` instead of the old `/data/voboost/`.
- No behavior change to `config-install.json` (GUI default) or
  `config-uninstall.json` in this change — they are out of scope (not part
  of the current uncommitted diff this change reconciles).

## Capabilities

### New Capabilities
(none)

### Modified Capabilities
- `install-scenario`: "Provision scenario (CLI `--install`)" rewritten for
  the ptrace/Java-agents zone and step order; "INIT_HOOK_BODY content"
  updated to the `/data/voboost-inject/` path; "daemon starts manually on the
  emulator" and "skip start-daemon if running" scenarios updated to match.

## Impact

- `config/config-commands.json`: `start-daemon`/`stop-daemon` command
  templates.
- `src-tauri/src/commands/cli_runner.rs`: `INIT_HOOK_BODY` constant +
  `daemon_running_pid`'s pgrep pattern.
- `config/config-provision.json` was already rewritten (uncommitted, prior
  session) — this change specs it, it does not re-implement it.
- `include_str!` embeds these JSON configs at compile time — any config edit
  requires rebuilding `voboost-install` before it takes effect on-device
  (verified: the zone-path fix was invisible until the binary was rebuilt).
- Verified end-to-end on `emulator-5554`: `make emulator-run` now starts and
  observes the daemon in the correct `/data/voboost-inject/` zone; before the
  fix, the "Starting daemon"/"Verifying daemon readiness" steps operated on a
  stale `/data/voboost/` daemon process the whole time.
