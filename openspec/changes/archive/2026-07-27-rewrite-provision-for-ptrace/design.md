## Context

`voboost-install` drives device provisioning through JSON scenario files
(`config-provision.json` etc.) resolved into an ordered step list by
`install.rs`/`cli_runner.rs`, with a handful of named step kinds
(`mkdir-remote`, `push-file`, `chmod-remote`, `start-daemon`,
`verify-daemon`, ...) implemented once and parameterized by the JSON. The
frida→ptrace migration already rewrote `config-provision.json` itself
(prior, uncommitted session) but missed that two OTHER places encode the
same `/data/voboost-inject/` zone path independently:
`config-commands.json` (the named step *implementations* for `start-daemon`/
`stop-daemon`, shared across scenarios) and `cli_runner.rs::INIT_HOOK_BODY`
(the literal production init-hook body, plus a small pgrep helper used by
`--restore`). Both still hardcoded the pre-migration `/data/voboost/` zone.

This is a spec-and-code reconciliation for the current uncommitted diff, not
a new design — there is no new mechanism here, only fixing every place that
independently hardcodes the daemon's root zone to agree with each other and
with `config-provision.json`.

## Goals / Non-Goals

**Goals:**
- Make every hardcoded `/data/voboost` reference in the CLI path agree on
  `/data/voboost-inject/`.
- Bring `install-scenario`'s spec text up to date with the actual current
  provision step order, so the spec is a usable reference again instead of
  describing a flow that no longer runs.

**Non-Goals:**
- Not touching `config-install.json` (GUI default scenario) or
  `config-uninstall.json` — not part of this session's uncommitted diff.
- Not implementing the release-manifest provisioning gap (native payload
  sha256 verification manifest is not currently generated/pushed by
  provisioning at all) — tracked as a separate, not-yet-implemented
  follow-up in `voboost-inject`'s handoff plan, out of scope here.
- Not deduplicating the zone path into a single shared constant across
  `config-commands.json` (JSON, no shared-constant mechanism) and
  `cli_runner.rs` (Rust) — that would be a larger refactor; this change only
  fixes the drift that exists today.

## Decisions

- **Fix the zone path at each of its independent occurrences** rather than
  introduce a new templating/constant mechanism spanning JSON and Rust. The
  existing convention in this codebase is literal hardcoded paths (see
  `config-provision.json`'s own `mkdir-remote` steps, all literal), so this
  keeps the fix minimal and consistent with how the rest of the zone path is
  already written everywhere else.
- **Rewrite `install-scenario`'s stale requirements wholesale** rather than
  patch them piecemeal — the current spec text describes a fundamentally
  different flow (disable-verity/reboot/remount/setenforce, per-agent
  directory push, no manifest); a piecemeal edit would leave contradictory
  fragments. The `## MODIFIED Requirements` delta replaces the full
  requirement bodies.

## Risks / Trade-offs

- [Risk] `pgrep -f voboost-inject` matches both `/data/voboost/voboost-inject`
  and `/data/voboost-inject/voboost-inject` by substring, so a stray leftover
  process in the old zone (e.g. on a device that was provisioned before this
  fix) can still mask whether the NEW zone's daemon actually started. →
  Mitigation: this is a pre-existing property of substring `pgrep` matching,
  not introduced by this change; on a device that has never run the old
  `/data/voboost/` zone (any new provision, and any device after this fix
  ships), there is nothing to collide with.
- [Risk] `config-install.json`/`config-uninstall.json` were not audited for
  the same drift in this change (explicitly out of scope). → Mitigation:
  noted here and in the parent handoff plan as a follow-up to check before
  relying on the GUI installer's daemon start/stop paths.
