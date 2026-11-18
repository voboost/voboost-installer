# release-catalog-freshness Specification

## Purpose

Define that release selection and freshness are resolved before packaging rather than by the end-user installer at runtime.

## Requirements

### Requirement: Production installers have no runtime release catalog

Every production installer SHALL be bound to exactly one release identity and one signed `voboost.json` closure during release packaging. Its npm package version, Rust `CARGO_PKG_VERSION` and Tauri bundle version SHALL equal that exact product release identity, including prerelease identifiers, so same-release management cannot be misclassified as Upgrade. The GUI and CLI SHALL use only that packaged manifest and its closed artifact inventory. They SHALL NOT fetch, refresh, select, import, or persist `releases.json`, SHALL NOT offer a release channel or version selector, and SHALL NOT replace the packaged product with a downloaded or user-selected kit.

The production source and executable SHALL contain no release-catalog fetch, product download, local release-selection service, Download screen, release card, release-selection state, or associated network dependency. Download logs SHALL remain a separate fixed device diagnostic operation. The normal new-install GUI wizard SHALL display the packaged release identity as read-only information and after license acceptance SHALL proceed directly to device connection, then installation and completion. Device-first startup routing MAY bypass the normal wizard only to show an existing operation, installed-product health, Restore, Uninstall, or diagnostics. Before new-install device mutation, the backend SHALL verify the packaged manifest signature, exact flat inventory, every declared size and SHA-256, release identity, and canonical transaction staging document.

#### Scenario: A packaged installer starts without network access

- **WHEN** a production GUI or CLI installer starts while all network access is unavailable
- **THEN** it verifies its packaged release kit and reaches the device-connection workflow without a catalog request, release selection, or artifact download

#### Scenario: Packaged release verification fails

- **WHEN** the packaged descriptor, signature, release identity, artifact inventory, size, or digest differs
- **THEN** the installer fails closed before starting ADB or mutating a device and does not try to repair the package from the network or a local catalog

# Unverified: Packaged offline release runtime

# Gate: npm test -- --run tests/offline-runtime-surface.test.ts -t "does not expose catalog, local import, or download commands to the GUI"

Gate contract: Maps Requirement `Production installers have no runtime release catalog` and Scenario `A packaged installer starts without network access`. Preconditions: current frontend/Rust source and Cargo manifest are available. Observable result: the obsolete screen, component, service, types, Rust module, reqwest and futures dependencies are physically absent, while fixed device log export uses system tar/XZ without embedded archive dependencies. Evidence boundary: source/runtime graph evidence only; denied-network packaged execution remains unverified.

# Gate: npm test -- --run tests/installer-repository-layout.test.ts -t "binds every installer identity surface to the beta1 product release"

Gate contract: Maps Requirement `Production installers have no runtime release catalog` and Scenario `A packaged installer starts without network access`. Preconditions: npm, Cargo and Tauri package metadata are read from the current release source. Observable result: all three expose the exact `1.0.0-beta1` product identity rather than a stable `1.0.0` component version. Evidence boundary: Source metadata consistency; final package naming and embedded closure are separate package gates.

## Unverified

### Unverified: Packaged offline release runtime

Affected requirement and scenarios: Requirement `Production installers have no runtime release catalog`; Scenarios `A packaged installer starts without network access` and `Packaged release verification fails`. Obsolete download source and dependencies are removed, product closure parsing/staging and tamper fixtures exist, and the macOS runtime uses one bundle-relative ADB. Denied-network execution of final signed Windows/macOS packages and the not-yet-eligible Linux operational CLI remain required.
