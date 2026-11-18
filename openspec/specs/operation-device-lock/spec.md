# operation-device-lock Specification

## Purpose

Define retained per-device operation exclusion across staging, reconnect, verification, concurrent requests, and host-process recovery.

## Requirements

### Requirement: One retained lock owns a device operation

The installer SHALL acquire a canonical lock scoped to the selected device before mutable preparation and SHALL retain it through staging, reconnects, and terminal verification. A concurrent operation for the same device SHALL fail without waiting, while a different device MAY proceed independently. Process death SHALL release the operating-system lock for safe recovery.

#### Scenario: Two operations target the same device

- **WHEN** one process retains the canonical lock and another process requests the same device
- **THEN** the second request is rejected until the owner exits or is killed

# Gate: npm run test:rust -- commands::device_lock::tests::killed_process_releases_device_lock_for_crash_adoption -- --exact

Gate contract: Maps: Requirement `One retained lock owns a device operation`; Scenario `Two operations target the same device`. Preconditions: the parent test first proves that a partial helper environment fails, then spawns the exact helper without ignored-test selection, observes one real OS-lock conflict, kills the helper, and reacquires the same device lock. Observable result: ordinary helper discovery returns only when all helper variables are absent, partial helper authority fails, and process death releases the real OS lock for adoption. Evidence boundary: host Rust process test; it does not prove recovery during a physical-device reboot.
