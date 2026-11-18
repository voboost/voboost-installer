# installer-license Specification

## Purpose

Keep distribution license notices available without gating installation on an agreement.

## Requirements

### Requirement: Installation requires no license acknowledgement

The GUI and CLI SHALL NOT display a mandatory license screen, request acceptance, read a terminal answer, or require an acceptance capability. Explicit Install and Reinstall actions SHALL retain their existing device, package, operation and result verification. The removed `--eula` option SHALL be rejected as an unknown argument.

#### Scenario: A user starts installation

- **WHEN** the user selects installation in the GUI or invokes CLI Install
- **THEN** the normal installation workflow runs without a license acceptance step

# Gate: npm test -- --run tests/use-install.test.tsx -t "installs without a consent token"

Gate contract: Maps Requirement `Installation requires no license acknowledgement`, Scenario `A user starts installation`. Preconditions: frontend operation mocks and an inspected device. Observable result: the wizard proceeds from Welcome to Connection and the installation hook calls the closed backend operation without a consent token. Evidence boundary: frontend host tests; packaged and physical installation remain separate gates.

### Requirement: Distribution retains license notices

The installer SHALL retain its MIT license and third-party license notices in the distribution and existing license menu. Removing the acceptance step SHALL NOT remove or change third-party license texts.

#### Scenario: A user opens license information

- **WHEN** the user opens the existing license menu
- **THEN** the complete selected license remains available without requiring installation acceptance

# Gate: npm test -- --run tests/eula.test.ts -t "delivers canonical MIT bytes in both locales without commercial restrictions"

Gate contract: Maps Requirement `Distribution retains license notices`, Scenario `A user opens license information`. Preconditions: maintained distribution documents. Observable result: MIT and upstream notice bytes remain present. Evidence boundary: source documents; platform license windows have their existing separate tests.
