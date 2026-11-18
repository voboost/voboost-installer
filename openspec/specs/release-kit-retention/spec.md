# release-kit-retention Specification

## Purpose

Define immutable embedded product-closure ownership, direct device streaming, and bounded Windows ADB runtime materialization.

## Requirements

### Requirement: The installer retains one immutable packaged product

A production installer SHALL contain exactly one signed `voboost.json` product closure and SHALL treat its packaged bytes as read-only. It SHALL NOT create a downloaded-product cache, retain previously selected releases, or replace the packaged product during its lifetime.

For each install attempt, the backend SHALL verify the embedded manifest signature and all declared artifact bytes and stream that exact flat closure directly to fixed device-side staging authorities. It SHALL NOT create a host product-payload snapshot, adjacent resource tree, downloaded-product cache, or user-selected extraction directory. Repeated install attempts SHALL read the same immutable embedded authority. Windows MAY create only the bounded private temporary ADB runtime described by the release-publication specification; Linux SHALL create no installer-owned host file.

#### Scenario: The same packaged release is installed more than once

- **WHEN** separate install attempts use one valid packaged installer
- **THEN** each attempt streams the same verified embedded product without a host payload snapshot or downloaded or previous-release cache

#### Scenario: Windows ADB-runtime cleanup is unsafe

- **WHEN** a temporary ADB-runtime path or member no longer matches the authority retained by the backend
- **THEN** cleanup refuses the unknown state and never recursively deletes the portable EXE, embedded kit or a foreign path

# Unverified: Packaged-kit snapshot lifecycle

## Unverified

### Unverified: Packaged-kit snapshot lifecycle

Affected requirement and scenarios: Requirement `The installer retains one immutable packaged product`; Scenarios `The same packaged release is installed more than once` and `Windows ADB-runtime cleanup is unsafe`. Host tests and the local macOS DMG prove immutable closure verification and direct streaming without a payload snapshot. A real Windows portable EXE run must still prove that only its retained ADB trio is materialized and that hostile cleanup state fails without deleting a foreign path. A Windows VM with the final portable EXE is required.
