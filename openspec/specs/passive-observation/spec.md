# Passive observation

## Purpose

Prove fixed-path absence without metadata access to unrelated entries or guest preparation.

## Requirements

### Requirement: Passive fixed-path absence does not inspect unrelated child metadata

The passive observer SHALL prove absence only for its fixed product root, configuration, runtime and validated state paths. It SHALL accept a no-follow stat failure only when LC_ALL=C, the captured diagnostic and status exactly identify ENOENT for that leaf, the parent is an existing directory without a symlink, the complete parent metadata is unchanged before and after, and existing no-entry/no-symlink checks agree. Capture SHALL preserve trailing newlines and reject extra output, unknown errors and other exit statuses. A failure SHALL remain a finite metadata-unavailable result. The observer SHALL NOT prepare a helper, change guest permissions or inspect unrelated child metadata for this absence proof. Existing held-file identity/read bounds and state-directory enumeration SHALL remain unchanged.

#### Scenario: Fixed leaf is absent while unrelated metadata is denied

- **WHEN** the fixed leaf has the supported ENOENT result and its verified parent remains unchanged
- **THEN** absence is admitted without requiring a parent-wide listing

#### Scenario: A diagnostic or filesystem fence disagrees

- **WHEN** stat reports denied access, an unknown error, extra output, a different status, a present or dangling entry, a symlink parent, or changed parent metadata
- **THEN** absence is not admitted

# Gate: npm run test:rust -- observe_core::tests::host_shell_fixed_enoent_does_not_require_unrelated_metadata -- --exact

Gate contract: Maps Requirement `Passive fixed-path absence does not inspect unrelated child metadata`; Scenarios `Fixed leaf is absent while unrelated metadata is denied` and `A diagnostic or filesystem fence disagrees`. Preconditions: The actual production shell functions run on isolated host paths with Node stat-format doubles, denied parent-wide ls and retained A9 diagnostic bytes. Observable result: Exact ENOENT passes, other results and changed identity fail, including an extra trailing newline. Evidence boundary: Host shell, real host lstat and diagnostic framing; this does not establish Android permissions or vendor behavior.

# Unverified: Passive absence on A11 and rebuilt observer

## Unverified

### Unverified: Passive absence on A11 and rebuilt observer

Affected requirement and scenarios: Requirement `Passive fixed-path absence does not inspect unrelated child metadata`, both scenarios. Root-owned A9 read-only probes confirm the supported missing-root, existing-directory and denied-child results. A rebuilt observer has not yet executed this proof on the final owned guest, and no A11 runtime witness exists. These require independently owned device sessions and the rebuilt installer; unknown tool diagnostics remain unavailable meanwhile.
