## ADDED Requirements

### Requirement: Normal removal checks missing Cluster pairing before admission

On macOS, when no retained pairing exists for the selected endpoint, the installer SHALL check the bounded Cluster export before publishing an Android removal request. A successful export that identifies a present Cluster SHALL prevent admission. An absent Cluster SHALL allow normal Android removal.

#### Scenario: A cloned installation lacks its desktop pairing

- **WHEN** the desktop has no pairing for the selected endpoint and the installed system exports a present Cluster
- **THEN** uninstall reports missing pairing and no new Android removal request is published

# Unverified: Packaged removal with and without matching pairing

## Unverified

### Unverified: Packaged removal with and without matching pairing

Requirement `Normal removal checks missing Cluster pairing before admission`, scenario `A cloned installation lacks its desktop pairing`. Host tests check export classification. A packaged run on the retained clone and a fresh installation on the new installer machine are required to observe the admission and terminal removal boundaries.

### Requirement: Retain the device pairing until verified removal

On macOS, after a successful Cluster installation, the installer SHALL retain the same endpoint's protected host pairing for future removal. Completion of the native bootstrap staging transaction does not authorize removing that pairing.

#### Scenario: Successfully install and later remove a paired Cluster

- **WHEN** the installer verifies completion of a fresh native Cluster installation
- **THEN** the original pairing remains readable by the same local installer through the protected pairing store
- **AND** only verified uninstall absence authorizes retirement of that pairing
