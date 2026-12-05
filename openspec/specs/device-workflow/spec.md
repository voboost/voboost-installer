# device-workflow Specification

## Purpose

Defines the desktop install, restore, and uninstall boundary.

## Requirements

### Requirement: Initial provisioning ends at the first reboot

For new installation the installer SHALL execute adb root, adb remount and setenforce 0 in that order before staging and shall verify Permissive. A failed readiness check SHALL restore Enforcing and preserve the failure. Retry before the first reboot MAY reopen this provisioning window; later install phases and restore SHALL remain Enforcing. The signed init hook SHALL request Enforcing before native relabel and installation continuation, and native post-reboot mutation SHALL reject a non-Enforcing state.

#### Scenario: First installation starts on stock policy

- **WHEN** the verified packaged installer starts new provisioning
- **THEN** root/remount/Permissive precede write readiness and no files are staged after a failed preflight

# Gate: npm run test:rust -- device_core::tests::initial_install_uses_root_remount_permissive_and_restores_enforcing_on_preflight_failure -- --exact
Gate contract: Maps Requirement `Initial provisioning ends at the first reboot`; Scenario `First installation starts on stock policy`. Preconditions: The shared production readiness method uses a transport recording exact ordered operations and injecting each preflight failure. Observable result: root/remount/Permissive precede the probe and failed preparation restores Enforcing without staging. Evidence boundary: Host transport state machine; successful device provisioning and post-reboot MAC behavior require target evidence.

### Requirement: Desktop install preparation retains passive action evidence

The desktop installer SHALL emit an INFO `Install preparation receipt: ` followed by schema-1 JSON for each existing install preparation command it executes. The receipt SHALL bind the selected device serial, an increasing process-local receipt sequence, the closed preparation context and action, the connection attempt, the actual success or failure, the actual exit code when available and a bounded failure diagnostic. It SHALL include the verified transaction and manifest identity or accepted device report correlation only when already available; unknown identity SHALL remain null. It SHALL retain output digests instead of raw command output. Receipts SHALL NOT add ADB commands, change preparation order, enlarge su authority, hide a failed action, claim an unobserved boot or establish device policy or runtime readiness.

#### Scenario: Fresh preparation preserves every successful action

- **WHEN** the existing preparation transport succeeds
- **THEN** the receipts retain WaitForDevice, Root, WaitForDevice, Remount, RelaxFirstPhase and VerifyWriteAccess in their actual order, bind the verified staging transaction and manifest, and leave unavailable boot correlation null

#### Scenario: Preparation rejects an action or loses transport

- **WHEN** an existing preparation command returns a nonzero exit or transport error
- **THEN** its receipt retains the failure and available exit code, no later readiness action is claimed as successful, and the existing Enforcing recovery action retains its own independent result

#### Scenario: Accepted report supplies preparation correlation

- **WHEN** Retry or later Enforcing preparation already has an accepted device report
- **THEN** its receipts retain that report's exact transaction, journal, boot, phase, reboot count, status sequence and journal digest without treating that correlation as a new device observation

# Gate: npm run test:rust -- commands::install_preparation::tests::successful_preparation_receipts_follow_the_production_sequence -- --exact
Gate contract: Maps Requirement `Desktop install preparation retains passive action evidence`; Scenario `Fresh preparation preserves every successful action`. Preconditions: The shared desktop preparation executor receives successful fixed-operation transport results. Observable result: Every real action result is serialized in order with the selected serial, verified staging identity and null unavailable boot fields. Evidence boundary: Host executor and serializer; real adbd privilege, remount, kernel enforcement and device installation are not inferred.

# Gate: npm run test:rust -- commands::install_preparation::tests::failed_preparation_receipts_preserve_exit_transport_and_recovery_results -- --exact
Gate contract: Maps Requirement `Desktop install preparation retains passive action evidence`; Scenario `Preparation rejects an action or loses transport`. Preconditions: The production preparation executor receives an injected exit or transport failure at each readiness step and a failed recovery. Observable result: The failed action and independent Enforcing recovery preserve their actual results; later preparation actions are absent and the original error is returned. Evidence boundary: Host transport orchestration and serializer; real device failure or recovery remains target evidence.

# Gate: npm run test:rust -- commands::install_preparation::tests::accepted_report_correlation_and_bounded_diagnostics_are_passive -- --exact
Gate contract: Maps Requirement `Desktop install preparation retains passive action evidence`; Scenario `Accepted report supplies preparation correlation`. Preconditions: The production serializer receives an accepted install report and fixed action results. Observable result: Exact report fields remain distinct from fresh observations, diagnostics are bounded, outputs are digested and unsupported actions cannot produce receipts. Evidence boundary: Host serialization and closed-action mapping; physical boot and policy authority require independent device evidence.

### Requirement: Emergency removal restores complete policy selectors

Before emergency teardown deletes recovery, the installer SHALL restore the original init SHA-sidecars together with the pristine binary policy, including original absence. It SHALL read only fixed root-owned mode0600 single-link committed schema-v2 policy metadata or the canonical transaction-local selector backup. It SHALL reject unknown or duplicate fields, incomplete Android 9/11 selector sets, substituted paths or owners, malformed contexts, oversized values and byte/digest mismatches. After stopping native services it SHALL recheck the captured backup digest before restoring selectors and deleting authority. Source drift or a symlink SHALL retain recovery and return an error with Enforcing restored.

#### Scenario: Emergency recovery retains an unchanged original selector

- **WHEN** removal starts with a valid captured original selector and a changed live selector
- **THEN** the production emergency shell restores its exact original bytes before removing backup and startup files

#### Scenario: Emergency selector authority was changed or the target substituted

- **WHEN** the captured backup changes or the fixed selector becomes a symlink
- **THEN** emergency removal fails, leaves recovery and the foreign target intact and restores Enforcing

# Gate: npm run test:rust -- emergency_tests::emergency_removal_restores_original_digest_before_deleting_its_authority -- --exact
Gate contract: Maps Requirement `Emergency removal restores complete policy selectors`; Scenario `Emergency recovery retains an unchanged original selector`. Preconditions: The actual emergency shell runs against isolated real files and the canonical selector fixture. Observable result: Original selector bytes are restored before backup/root removal. Evidence boundary: Host shell/filesystem with Android command stubs; successful device install, target init policy selection and Enforcing MAC access are not inferred.

# Gate: npm run test:rust -- emergency_tests::emergency_digest_recovery_restores_absence_and_preserves_foreign_or_changed_authority -- --exact
Gate contract: Maps Requirement `Emergency removal restores complete policy selectors`; Scenario `Emergency selector authority was changed or the target substituted`. Preconditions: The production shell receives original absence, backup drift and a foreign symlink. Observable result: Absence is restored; hostile cases retain root/foreign bytes and return failure with Enforcing requested. Evidence boundary: Host shell/filesystem with Android command stubs; actual kernel MAC decisions and original target boot are not observed.

### Requirement: Uninstall reboots are predicate-driven and externally completed

During normal device-owned removal the installer SHALL never issue an uninstall reboot. The fixed emergency recovery exception is defined by `Desktop uninstall recovers a failed normal workflow`; the separate pre-admission stock-boot proof exception is defined by `Already-absent removal proves stock policy without emergency cleanup`. It SHALL observe the canonical device-owned operation document, wait for every device-requested disconnect and reconnect, and continue observing the same transaction. After the correlated operation document disappears, it SHALL wait for the device-owned terminal reboot, execute one fixed bounded absence observer and issue an external receipt binding the pre-removal transaction ID, last boot ID and all successful checks. Missing `/data/voboost` alone is insufficient. This observer is additional evidence and SHALL NOT be required by an uninstall initiated from Settings.

#### Scenario: The GUI loses the uninstall admission endpoint during removal

- **WHEN** a correlated schema-2 uninstall request was accepted and the device removes the admission endpoint or temporarily loses ADB before the GUI observes its durable operation
- **THEN** the GUI repeats only bounded read-only installed inspections within the existing observation deadline, logs each changed transport failure, and requires canonical absent state before continuing the unchanged fresh-boot and complete nine-check external verification
- **AND** malformed admission or installed envelopes, correlated rollback, a still-installed result, and expired deadlines fail closed without another uninstall request or emergency cleanup
- **AND** a foreign-operation takeover retains its request authority and boot-policy proof captured before admission, transfers them through a typed host-only continuation, and never replays the request

# Gate: npm run test:rust -- commands::device_workflow::tests::gui_uninstall_admission_transport_transition_preserves_correlation -- --exact
Gate contract: Maps Requirement `Uninstall reboots are predicate-driven and externally completed`; Scenario `The GUI loses the uninstall admission endpoint during removal`. Preconditions: The owning desktop GUI async observer receives endpoint-not-found, offline and canonical-absent transport fixtures. Observable result: Only bounded read-only operations occur; the takeover continuation preserves the acknowledged transaction and prior boot, while a pending result does not authorize a new request. Evidence boundary: Host GUI workflow orchestration only; packaged execution, actual ADB transitions and successful target removal require runtime evidence.

# Gate: npm run test:rust -- commands::device_workflow::tests::gui_uninstall_admission_malformed_endpoint_never_falls_back -- --exact
Gate contract: Maps Requirement `Uninstall reboots are predicate-driven and externally completed`; Scenario `The GUI loses the uninstall admission endpoint during removal`. Preconditions: The owning GUI async observer receives its named malformed or correlated rollback fixture. Observable result: Observation rejects without request replay, emergency cleanup or success. Evidence boundary: Host GUI observation only; actual target removal requires runtime evidence.

# Gate: npm run test:rust -- commands::device_workflow::tests::gui_uninstall_admission_correlated_rollback_is_definitive -- --exact
Gate contract: Maps Requirement `Uninstall reboots are predicate-driven and externally completed`; Scenario `The GUI loses the uninstall admission endpoint during removal`. Preconditions: The owning GUI async observer receives its named malformed or correlated rollback fixture. Observable result: Observation rejects without request replay, emergency cleanup or success. Evidence boundary: Host GUI observation only; actual target removal requires runtime evidence.

# Gate: npm run test:rust -- commands::device_workflow::tests::gui_uninstall_admission_rejects_malformed_installed_probe -- --exact
Gate contract: Maps Requirement `Uninstall reboots are predicate-driven and externally completed`; Scenario `The GUI loses the uninstall admission endpoint during removal`. Preconditions: The owning GUI async observer receives its named malformed or correlated rollback fixture. Observable result: Observation rejects without request replay, emergency cleanup or success. Evidence boundary: Host GUI observation only; actual target removal requires runtime evidence.

# Gate: npm run test:rust -- commands::device_workflow::tests::gui_uninstall_admission_expired_budget_never_reads_or_completes -- --exact
Gate contract: Maps Requirement `Uninstall reboots are predicate-driven and externally completed`; Scenario `The GUI loses the uninstall admission endpoint during removal`. Preconditions: The owning desktop async observer receives malformed envelopes, a correlated rollback or an expired deadline. Observable result: Observation rejects without request replay, success or emergency cleanup; malformed endpoint bytes never authorize the installed-state fallback. Evidence boundary: Host GUI observer only; device security enforcement is not inferred.

# Gate: npm run test:rust -- commands::device_workflow::tests::gui_uninstall_completion_requires_new_boot_and_each_external_check -- --exact
Gate contract: Maps Requirement `Uninstall reboots are predicate-driven and externally completed`; Scenario `The GUI loses the uninstall admission endpoint during removal`. Preconditions: The production GUI external-receipt validator receives canonical absence observations. Observable result: A receipt requires a changed boot identity and all nine exact successful checks; the same boot and each independently failing check are rejected. Evidence boundary: Host completion validation only; an observer result alone does not prove a runtime reboot or removal.

#### Scenario: Settings starts uninstall without a host

- **WHEN** the protected in-car request is accepted and no installer is connected
- **THEN** daemon, uninstaller and init-owned terminal services complete all required reboots and exact-zero cleanup autonomously

### Requirement: Rejected install execution fails immediately

Install admission SHALL distinguish a definite shell execution rejection (exit 126 or 127) from an uncertain transport interruption. A definite rejection SHALL return the driver failure immediately without waiting for operation publication or claiming a reboot. An uncertain interruption SHALL continue observing the durable operation without repeating admission.

#### Scenario: SELinux denies bootstrap execution

- **WHEN** the install admission shell returns exit 126 before the driver can start
- **THEN** the installer reports the execution failure immediately and does not wait for an operation that was never admitted

# Unverified: Physical device workflow

#### Scenario: A desktop installer observes uninstall

- **WHEN** the device owns an uninstall transaction while the installer is connected
- **THEN** the host requests no reboot and waits for device-owned progress and final absence

# Gate: npm run test:rust -- commands::device_workflow::tests::desktop_observer_never_owns_uninstall_reboot -- --exact

Gate contract: Maps Requirement `Uninstall reboots are predicate-driven and externally completed`; Scenario `A desktop installer observes uninstall`. Preconditions: The compiled host action policy receives uninstall progress and root-removal states. Observable result: No host reboot operation exists; the action set is observation, reconnect, or final absence verification. Evidence boundary: Host orchestration logic only; Settings-initiated autonomous removal and physical reboots are unverified.

### Requirement: Device programs own every transaction

Before creating a transaction, consuming GUI acceptance or staging bytes, the installer SHALL run one fixed root inspection that returns either exact canonical schema-1 absence or the existing canonical `/data/voboost/operation.json`; a hostile path or malformed document SHALL fail closed. The parser SHALL understand all four observable operations, including app-owned `update`, while the desktop can start only install, restore and uninstall. Absence admits a new transaction. Existing `running`, `reboot-required` or `failed` SHALL belong to the requested operation: running and reboot-required are adopted for observation without staging or another public invocation, while explicit Retry of failed invokes the same no-argument endpoint without new staging and accepts only a monotonic advance of the same operation, transaction and journal. A completed install satisfies another install request. A completed restore satisfies a restore request only while its final boot ID is still the current boot ID; after another boot it is historical and a new restore is admitted. Completed install, restore or update does not block a new restore or uninstall, and native `OperationLease` remains responsible for rejecting terminal residue. For a new transaction the installer SHALL invoke `/data/voboost/voboost-install` or `/data/voboost/voboost-restore` without arguments exactly once for initial admission. After admission Android init SHALL be the sole executor across both reboots. The host SHALL only reconnect and read the root-owned canonical schema-1 `/data/voboost/operation.json`; `operation-status.json` SHALL NOT be an accepted authority. The document SHALL require outcomes exactly `running`, `reboot-required`, `complete`, or `failed`, positive monotonic `statusSequence`, byte-identical repeats at one sequence, a canonical lowercase `journalSha256`, nondecreasing `rebootCount`, and the expected operation and transaction. Once an observer has accepted a report, a later report MAY omit transient `reboot-required` states only when the shared operation matrix proves a reachable phase transition with the exact sequence, outcome, reboot count and completed reboot epoch. The boot ID SHALL remain unchanged within one completed epoch and SHALL change when the completed epoch advances; an unproven boot change or a same-boot epoch advance SHALL fail closed. Repeated `reboot-required` observation before disconnect or after reconnect but before the next durable phase SHALL remain valid, while a same-boot `failed` report SHALL remain observable. Every operation SHALL use its complete closed phase vocabulary; a correctly prefixed unknown phase SHALL be rejected. For one-based phase number `N` of install, update, restore or uninstall, `running` SHALL use sequence `3N-2`, `reboot-required` SHALL use `3N-1`, and `failed` or permitted `complete` SHALL use `3N`, allowing a reboot request to fail without reusing sequence bytes or inventing another phase. Install phases SHALL follow their canonical monotonic sequence. `install-runtime-apply` SHALL precede `install-app`; `install-app`, never `install-app-apply`, SHALL precede policy activation and the first reboot; `install-agents` SHALL observe application preparation and correlated daemon generation acceptance after that reboot and before the second reboot. Install completion SHALL correlate all six exact `installedApk` facts: package name, version code, certificate SHA-256, the bounded canonical dynamic `/data/app/.../base.apk` path, byte size, and byte SHA-256. Normal desktop uninstall SHALL invoke only `/data/voboost/voboost-daemon --request-desktop-uninstall`; it SHALL never execute `voboost-uninstall`.

Desktop and standalone consumers SHALL use one pure phase, sequence, reboot-count, completed-epoch and transition matrix. The observer MAY miss one or more transient `reboot-required` reports only when the later canonical report is reachable through the operation-specific phase trace, carries the exact reboot count and completed epoch, and changes boot ID across every completed reboot epoch; a boot change inside one epoch SHALL fail closed. Update SHALL accept only the current producer vocabulary `update-product-copying` through phase 25 `update-product-complete` or `update-product-rolled-back`, with rollback reboot count 2, and SHALL reject legacy `update-*` phases. Current Operation in both desktop and standalone status SHALL carry the same `transactionId`, `bootId`, `rebootCount`, `statusSequence`, phase, outcome, error and retry correlation fields. Normal observation SHALL neither continue the device transaction nor issue an uninstall reboot; install and restore may relay a device-requested reboot once per sequence, and emergency cleanup owns its cleanup reboot.

For New Install, the packaged product manifest SHA-256 SHALL be its expected transaction ID. Existing Install SHALL bind the transaction already reported by the device. After exactly one Install, Restore, or Uninstall admission, success, nonzero exit, and transport ambiguity SHALL all enter read-only settling. A valid canonical pre-transaction failure returned directly by the device program SHALL fail immediately. Settling SHALL use one monotonic 900-second reconnect-gap budget and only `WaitForDevice`, `Root`, `WaitForDevice`, and `InspectOperation`; it SHALL tolerate transport failure and canonical typed absence until it observes the requested operation with the expected Install transaction or the first valid Restore or Uninstall transaction. It SHALL never stage or invoke admission again. Malformed bytes, another operation, a foreign or changed transaction, a native failed report, and an invalid status transition SHALL fail closed. Every valid correlated forward report SHALL reset the reconnect-gap budget so a multi-reboot operation is not bounded by one global timer. Typed absence after Install or Restore correlation SHALL remain transient within that reset budget. Typed absence after Uninstall correlation SHALL retain the separate boot-bound external completion protocol. A reconnect-gap deadline SHALL preserve its latest cause and distinguish admission settling from correlated operation observation.

#### Scenario: A device transaction requires another boot

- **WHEN** the selected no-argument program returns a canonical `reboot-required` report
- **THEN** the installer waits for the selected device to reconnect and observes correlated durable status without executing a device continuation

#### Scenario: The installer restarts while the same operation is already present

- **WHEN** fixed inspection returns the expected running, reboot-required, failed or complete operation
- **THEN** running and reboot-required are observed, complete is verified, failed is retried through the same no-argument endpoint, and no case creates another transaction or stages another descriptor

#### Scenario: Durable observer crosses matrix-proven reboot epochs

- **WHEN** an observer receives a later reachable report after one or two transient reboot-boundary reports were not observed
- **THEN** it accepts the report only when the shared matrix proves its exact sequence, outcome, reboot count and completed epoch with a changed boot ID, and rejects any changed boot ID within the same completed epoch or unchanged boot ID across an epoch advance

#### Scenario: A completed update or an older-boot restore precedes a restore request

- **WHEN** fixed inspection returns completed update, or completed restore whose boot ID differs from the current fixed boot-ID observation
- **THEN** the installer treats the document as history and admits one new restore without trying to execute update from the desktop

#### Scenario: Admission crosses a reconnect publication race

- **WHEN** the only admission returns success or an ambiguous failure and inspection temporarily reports absence or transport failure
- **THEN** the installer performs no second mutation and settles only the correlated requested transaction within the reconnect-gap deadline

#### Scenario: Correlated observation crosses another reconnect gap

- **WHEN** a valid forward report is followed by temporary absence or transport failure
- **THEN** the installer resets the read-only gap budget and continues the same transaction without another admission

#### Scenario: Settling encounters invalid authority

- **WHEN** settling receives malformed bytes, another operation, a foreign or changed transaction, a native failed report, or an invalid transition
- **THEN** the installer fails closed without repeating mutation

# Gate: npm run test:rust -- device_core::tests::c19_new_install_recovers_from_admission_and_inspection_errors_once -- --exact

Gate contract: Maps Requirement `Device programs own every transaction`; Scenario `Admission crosses a reconnect publication race`. Preconditions: The executable shared `DeviceCore` receives the c19 sequence: initial typed absence, one failing Install admission, one inspection transport failure, another typed absence, and reports for the exact expected transaction through completion. Observable result: The operation succeeds with exactly one admission and only read-only reconnect inspection afterward. Evidence boundary: Rust host orchestration and parser behavior only; physical reconnect timing remains unverified.

# Gate: npm run test:rust -- commands::device_workflow::tests::host_observer_only_reconnects_and_observes_after_admission -- --exact

Gate contract: Maps Requirement `Device programs own every transaction`, Scenario `A device transaction requires another boot`. Preconditions: canonical schema-1 reports are supplied to the host observer. Observable result: after the single admission invocation, the observer selects only observation, reconnect then observation, completion, or uninstall absence verification. Evidence boundary: Rust host unit test; it does not prove execution on a device.

# Gate: npm run test:rust -- commands::device_workflow::tests::durable_observer_accepts_only_matrix_proven_boot_transitions -- --exact

Gate contract: Maps Requirement `Device programs own every transaction`, Scenario `Durable observer crosses matrix-proven reboot epochs`. Preconditions: Install and Restore host observers receive canonical reports whose transitions either stay within one completed epoch or skip one or two producer-defined reboot boundaries. Observable result: matrix-reachable skipped boundaries with exact reboot counts and changed boot IDs are accepted; a changed boot ID inside one epoch and a same-boot completed-epoch advance are rejected. Evidence boundary: Rust host unit traces; device publication and physical reboot are unverified.

# Gate: npm run test:rust -- commands::operations::tests::observer_reads_only_the_canonical_operation_document -- --exact

Gate contract: Maps Requirement `Device programs own every transaction`, Scenario `A device transaction requires another boot`. Preconditions: the compiled fixed ADB observer operation is available. Observable result: its fixed root script reads `/data/voboost/operation.json` and contains no legacy `operation-status.json` path. Evidence boundary: Rust host command-construction test; it does not prove device file ownership or runtime publication.

# Gate: npm run test:rust -- commands::device_workflow::tests::operation_inspection_distinguishes_absence_from_a_canonical_existing_operation -- --exact

Gate contract: Maps Requirement `Device programs own every transaction`, Scenario `The installer restarts while the same operation is already present`. Preconditions: the focused host parser receives exact absence, a canonical existing install and malformed absence. Observable result: only exact absence admits a new transaction, the existing operation is classified for adoption and malformed inspection is rejected. Evidence boundary: Host parser evidence only; ADB root, device file identity and end-to-end restart adoption are unverified.

# Gate: npm run test:rust -- commands::device_workflow::tests::failed_install_adoption_can_only_advance_the_same_transaction -- --exact

Gate contract: Maps Requirement `Device programs own every transaction`, Scenario `The installer restarts while the same operation is already present`. Preconditions: a fresh host observer adopts one canonical failed install report and then receives the next monotonic phase or a foreign transaction. Observable result: the same transaction advances and the foreign transaction is rejected. Evidence boundary: Host observer evidence only; public endpoint reinvocation and device-side retry are unverified.

# Gate: npm run test:rust -- commands::device_workflow::tests::completed_update_and_prior_boot_restore_admit_new_device_work -- --exact

Gate contract: Maps Requirement `Device programs own every transaction`, Scenario `A completed update or an older-boot restore precedes a restore request`. Preconditions: the host classifier receives completed update, same-boot completed restore and older-boot completed restore documents. Observable result: update and older restore admit new restore, while same-boot restore is adopted as the result already being observed. Evidence boundary: Host classification only; ADB boot-ID reading and target restore admission are unverified.

# Gate: npm run test:rust -- commands::device_workflow::tests::install_application_phase_uses_the_canonical_short_name -- --exact

Gate contract: Maps Requirement `Device programs own every transaction`, Scenario `A device transaction requires another boot`. Preconditions: the strict host phase vocabulary is compiled. Observable result: `install-runtime-apply`, `install-app`, and `install-agents` occupy exact monotonic positions 3, 4, and 7, while `install-app-apply` is rejected. Evidence boundary: Rust parser test; it does not prove application preparation, reboot behavior, or daemon generation acceptance on a device.

# Gate: npm run test:rust -- commands::device_workflow::tests::install_status_sequence_matches_device_emitter -- --exact

Gate contract: Maps Requirement `Device programs own every transaction`; Scenario `A device transaction requires another boot`. Preconditions: The exact install phase vocabulary and outcome enum are compiled. Observable result: The named test proves `3N-2`, `3N-1`, and `3N` for running, reboot, and terminal outcomes at representative first, middle, reboot, and terminal phases. Evidence boundary: Host sequence calculation only; device publication and reboot behavior are unverified.

# Gate: npm run test:rust -- commands::device_workflow::tests::restore_and_uninstall_phase_vocabularies_are_closed -- --exact

Gate contract: Maps Requirement `Device programs own every transaction`; Scenario `A device transaction requires another boot`. Preconditions: The exact restore and uninstall phase vocabularies are compiled. Observable result: Known phases are accepted while correctly prefixed unknown, synthetic reboot, and device-local uninstall completion phases are rejected. Evidence boundary: Host phase parsing only; native phase publication is unverified.

### Requirement: Install preparation uses one closed signed product closure

Before invoking the install program, the installer SHALL verify canonical `voboost.json`, its raw detached signature, and all 67 declared artifact identities. Beta1 SHALL therefore stage exactly 69 signed files plus installer-authored `staging.json`, for 70 flat device-stage files. The source APK name SHALL remain `voboost-app.apk`; nested host paths, the former `base.apk` input name, `install.json`, `voboost-inject.json`, command lists, host phases, operation arguments, and a nested `payload/<abi>` tree SHALL be rejected.

Preparation SHALL be retryable under the same per-device lock after a host crash or disconnect. Before operation admission, the Install transaction ID SHALL equal the lowercase SHA-256 of the exact signed `voboost.json` bytes, so reopening the same packaged release selects its same staging authority and a different release cannot adopt it. Its fixed shell programs SHALL use only the Android 9 Toybox-supported command surface; GNU-only options such as `find -quit` are forbidden. Directory inventory SHALL read the complete bounded one-level result and accept only exact expected names. It SHALL create or verify the root-owned `/data/voboost` product root at mode `0755`; `/data/voboost/install`, `/data/voboost/install/<transactionId>`, upload directories, recovery, and other private descendants SHALL remain mode `0700`. No key store or trust directory SHALL be created on the device. It SHALL publish and retain the verified `voboost-install` at `/data/voboost/voboost-install` with mode `0700`. The host SHALL classify the staging root as absent, an exact `staging.json`-bound partial transaction, or hostile. It MAY adopt or clean only closed `.upload/content` state and exact already-committed files belonging to the same transaction, release, and product-manifest digest. Symlinks, another transaction, another manifest, unexpected children, or foreign live bootstrap bytes SHALL fail closed without recursive or foreign deletion. Every file commit and the final bootstrap rename SHALL be idempotent after either side of the atomic rename. The device installer SHALL acquire the global `OperationLease` before it publishes root authority or performs product mutation.

An authenticated install failure SHALL return the canonical `transactionId`. A failure before any transaction is authenticated SHALL instead return the strict schema-1 `pre-transaction` failure variant without a `transactionId`. The host SHALL accept both variants and preserve their bounded original error message; it SHALL reject an empty or malformed transaction identifier rather than replacing it.

#### Scenario: The installer accepts a product closure

- **WHEN** a verified beta1 closure contains exactly 67 manifest artifacts and the signed manifest pair
- **THEN** the installer writes `staging.json` first, streams the 69 signed files, and seals exactly 70 flat regular files

#### Scenario: Staging is interrupted at any publish cut

- **WHEN** the same manifest-bound transaction is retried before or after a file or bootstrap rename
- **THEN** the installer safely resumes to the same closed tree without requiring manual device mutation

# Gate: npm run test:rust -- commands::device_workflow::tests::product_stage_is_exactly_sixty_nine_signed_files_plus_staging_control -- --exact

Gate contract: Maps Requirement `Install preparation uses one closed signed product closure`; Scenario `The installer accepts a product closure`. Preconditions: The stage planner receives the current 69-file signed closure inventory. Observable result: `staging.json` is first, all versionless flat product names are retained, the seal contains exactly 70 files, and a packaged staging control collision is rejected. Evidence boundary: Host planning only; the Android 9 emulator separately exercised the matching stage, while a physical vehicle remains unverified.

# Gate: npm run test:rust -- commands::operations::tests::product_stage_recovery_rejects_hostile_paths -- --exact

Gate contract: Maps Requirement `Install preparation uses one closed signed product closure`; Scenario `Staging is interrupted at any publish cut`. Preconditions: The host fixture supplies exact partial uploads, committed members, manifest-binding mismatches, links, and foreign children. Observable result: Only the same manifest-bound transaction resumes across publish cuts; hostile state is rejected without foreign deletion. Evidence boundary: Host filesystem and command-construction test only; ADB staging on a physical device is unverified.

# Gate: npm run test:rust -- commands::operations::tests::product_file_commit_and_bootstrap_publication_are_verified -- --exact

Gate contract: Maps Requirement `Install preparation uses one closed signed product closure`; Scenarios `The installer accepts a product closure` and `Staging is interrupted at any publish cut`. Preconditions: The compiled desktop transport builds prepare, upload, commit, seal and bootstrap-recovery scripts. Observable result: Complete one-level inventories replace GNU `find -quit`, exact upload content is retained or removed idempotently, and every committed file remains size/SHA-bound. Evidence boundary: Host command construction; the Android 9 emulator is the execution gate for Toybox behavior.

# Gate: npm run test:rust -- product_core::tests::directory_artifact_source_verifies_and_streams_the_exact_flat_closure -- --exact

Gate contract: Maps Requirement `Install preparation uses one closed signed product closure`; Scenario `Staging is interrupted at any publish cut`. Preconditions: A complete signed flat product fixture is opened through the production product authority. Observable result: The Install transaction ID equals the exact manifest SHA-256 and artifact streaming remains size/hash-bound; changed bytes reject the product. Evidence boundary: Host product identity and streaming; process restart and device staging are exercised by the emulator gate.

### Requirement: Uninstall success requires terminal absence

The installer SHALL not report uninstall success from a terminal device report alone. After reconnect it SHALL use one fixed observer to verify absence of `/data/voboost`, `/data/user/0/ru.voboost`, `/data/user_de/0/ru.voboost`, the `/data/data/ru.voboost` alias, package `ru.voboost`, its AppOp, `/system/etc/init/voboost.rc`, Voboost mounts, processes, open mappings and descriptors, init services, and loaded policy identifiers.

#### Scenario: Uninstall reports completion

- **WHEN** exact-zero teardown removes the durable status and product root
- **THEN** the host requires the terminal disconnect/reconnect and performs its fixed absence check before success

# Gate: npm run test:rust -- commands::device_workflow::tests::uninstall_receipt_requires_external_complete_absence_after_root_removal -- --exact

Gate contract: Maps Requirement `Uninstall success requires terminal absence`; Scenario `Uninstall reports completion`. Preconditions: Correlated uninstall status disappears and complete or incomplete fixed absence observations are supplied. Observable result: Only the exact complete observation produces a receipt after reconnect; any remaining check rejects success. Evidence boundary: Rust host parser and decision logic only; physical-device teardown is unverified.

# Gate: npm run test:rust -- commands::operations::tests::uninstall_absence_observer_has_the_exact_zero_surface -- --exact

Gate contract: Maps Requirement `Uninstall success requires terminal absence`; Scenario `Uninstall reports completion`. Preconditions: The compiled fixed ADB observer is available. Observable result: Its command checks every named root, app-data alias, package, AppOp, init, mount, process, service, and policy boundary without accepting a caller-supplied path. Evidence boundary: Rust command-construction test only; command execution on Android is unverified.

### Requirement: Failed normal uninstall exposes passive policy diagnostics

After failed normal uninstall, the existing failure diagnostic SHALL report the current SELinux context and enforcement plus stat, readability and symlink observations for only `/sys/fs/selinux/policy` and `/vendor/etc/selinux/precompiled_sepolicy`. It SHALL retain the status and at most 512 bytes of error output from the same single timed `strings` attempt for each eligible fixed regular policy file, without retaining or printing the policy strings. Symlinks, nonregular files and disk policy sizes beyond 64 MiB SHALL remain unavailable. Marker `present` or `absent` SHALL require a complete successful read and successful marker filtering; partial reads and failed tools SHALL report `unavailable`. This diagnostic SHALL remain read-only and SHALL NOT contribute authority to the canonical nine-check uninstall absence verdict or change enforcement, root provisioning or storage.

#### Scenario: A policy read fails after partial output

- **WHEN** loaded policy returns an error, including permission denial after marker output, or disk policy cannot be read
- **THEN** diagnostics retain each actual command status and bounded error from that same attempt, classify the marker as unavailable and retain the independent absence protocol

#### Scenario: A complete policy read succeeds

- **WHEN** an eligible fixed policy is completely readable with or without Voboost identifiers, including while enforcement is not Enforcing
- **THEN** diagnostics report present or absent markers without emitting policy strings, changing enforcement or accepting those observations as uninstall proof

#### Scenario: A diagnostic target or tool is unavailable

- **WHEN** a fixed target is a symlink, missing, nonregular or oversized, or the strings tool fails
- **THEN** diagnostics report unavailable markers, preserve bounded errors and do not follow the symlink or retry the read

# Gate: npm run test:rust -- emergency_tests::uninstall_policy_diagnostics_preserve_same_attempt_errors_and_complete_read_markers -- --exact

Gate contract: Maps Requirement `Failed normal uninstall exposes passive policy diagnostics`; Scenarios `A policy read fails after partial output`, `A complete policy read succeeds`, `A diagnostic target or tool is unavailable`. Preconditions: The production diagnostic shell executes against isolated host files with Android command stubs for read outcomes and enforcement. Observable result: Each eligible path is attempted exactly once, errors and statuses stay bound to that attempt, only successful complete reads classify markers, output remains bounded and no enforcement mutation occurs. Evidence boundary: Host shell/filesystem control flow only; Android SELinux read permissions and cycle64 runtime remain unverified.

### Requirement: GUI startup routing is device-state first

Before showing the normal Welcome or license flow, the GUI SHALL perform one bounded probe of an already connected, authorized, supported vehicle and SHALL continue the same probe as a background observer when no vehicle is initially available. The startup router SHALL remain outside the normal installation wizard and SHALL derive its route only from backend-owned inspection results for the selected device.

When canonical `/data/voboost/operation.json` contains `running` or `reboot-required`, the GUI SHALL immediately show the actual install, update, restore, or uninstall operation and its latest accepted phase without showing Welcome or the license. A `failed` operation SHALL immediately show its failure and SHALL NOT retry automatically. The GUI SHALL show Retry only when the backend marks that exact operation as retryable; app-owned `update` has no desktop retry authority and SHALL show a precise unavailable diagnostic without a Retry action. A malformed or hostile operation document SHALL block every new action and show a retryable diagnostic state.

When no operation is active but fixed inspection proves that Voboost is installed, the backend SHALL run one closed installation-health observer and return exactly `healthy`, `degraded`, or `unknown` plus startup mode `interface`, `hidden`, or `none`. `healthy`, `degraded` and `unrecoverable` SHALL include the exact installed release identity from the verified signed product manifest. `unknown` MAY omit that identity when the signed manifest itself cannot be authenticated; the host SHALL NOT invent a version merely to satisfy presentation. `healthy` SHALL require the installed `ru.voboost` package, valid root ownership, exact installed native inventory and signatures, init and SELinux identities derived from that signed installed inventory, a running daemon from the installed executable, and strict `/data/voboost/status.json` with `state=ready`, `panic=false`, matching release, manifest, catalog, generation and startup identities, and no `failed`, `degraded`, or `quarantined` selected injection. Status `killed` SHALL be false for `interface` and `hidden`, and true only for intentional startup mode `none`; the latter is healthy disabled intent rather than a fault. `waiting` SHALL be healthy only with the canonical target-not-running reason, and `skipped-coexist` SHALL be healthy only when permitted by the authenticated selected-agent policy. The intentional absence of `settings` under startup mode `hidden` or `none` SHALL NOT by itself make the installation degraded. A completed observer with any missing or mismatching check SHALL return `degraded`; inability to complete a trusted observation because ADB, root, parsing, or filesystem authority is unavailable SHALL return `unknown` rather than guessing. An active-operation route SHALL carry `transactionId`, `bootId`, `rebootCount`, and `statusSequence` from the same canonical operation report alongside its operation, phase, outcome, error, and retry facts.

The installed-product management screen SHALL show the observed device serial, installed release, embedded installer release, health, startup mode, daemon state, active generation, and last completed operation or exact failure. For `healthy`, the GUI SHALL offer the daemon-confirmed `interface`, `hidden`, and `none` startup modes, Restore, logs, and verifiable Uninstall. Beta1 SHALL present no Upgrade action; the GUI upgrade flow is deferred. For `degraded` managed or recoverable state, it SHALL show Restore, logs, and Uninstall, and SHALL expose startup mode only when the daemon endpoint is confirmed; Upgrade SHALL remain unavailable until Restore completes and a repeated inspection is healthy. For `unknown`, it SHALL show Retry inspection and diagnostics, with logs only when their bounded endpoint is confirmed, and SHALL present no mutation as safe. For `unrecoverable`, every mutation SHALL remain disabled with the exact reason. An installed or partially installed state SHALL NOT offer a new Install, Downgrade, online update check, individual-agent control, arbitrary reboot, or manual manifest, configuration, or path editing.

Explicit GUI Reinstall or CLI `--install --force` SHALL accept compatible `healthy` or `degraded` products with verified installed manifest identity and managed or recoverable recovery authority. Agent readiness SHALL NOT be a reinstall prerequisite. Unknown or unrecoverable identity, incompatible protocols, downgrade and an active operation SHALL remain rejected. The daemon compatibility observation SHALL describe verified protocol compatibility independently of agent readiness; ordinary Upgrade SHALL still require healthy state. Reinstall admission and its expected active manifest identity SHALL come from the same canonical inspection snapshot. `--force` SHALL NOT override a running, reboot-required or failed transaction, signature verification or product compatibility. The standalone CLI option and trimmed case-insensitive `yes` acceptance SHALL be host-tested on macOS as well as Linux.

#### Scenario: An active device operation exists at GUI startup

- **WHEN** the startup probe reads a canonical `running` or `reboot-required` operation
- **THEN** the backend returns the canonical transaction, boot, reboot count and status sequence and the GUI opens the current operation view directly without rendering Welcome, license, release selection or a new-operation choice

#### Scenario: The installed product is fully healthy

- **WHEN** fixed inspection proves an installed product in startup mode `interface` and every closed health check succeeds
- **THEN** the GUI shows the complete observed management facts plus startup mode, Restore, logs, and Uninstall, without an Upgrade placeholder

#### Scenario: Android install completed but instrument cluster setup is pending

- **WHEN** startup matches a canonical terminal Android Install to the verified packaged transaction and installed release, and current instrument cluster readiness is pending
- **THEN** the GUI shows Android completion and offers another read-only inspection of the selected device without new-install or management actions
- **AND** confirmed instrument cluster readiness allows management, while invalid evidence continues to surface as an inspection diagnostic

# Gate: npm test -- --run tests/startup-routing.test.tsx -t "checks a pending instrument cluster again without offering a new installation"

Gate contract: Maps Requirement `GUI startup routing is device-state first`; Scenario `Android install completed but instrument cluster setup is pending`. Preconditions: The startup view receives a typed pending route and then a verified management snapshot. Observable result: It shows Android completion and lets the user refresh, then shows management once the backend returns that route. Evidence boundary: React host composition; a packaged GUI reconnect and live instrument cluster readiness are unverified.

#### Scenario: A failed app-owned update has no desktop retry

- **WHEN** startup inspection returns a canonical failed `update` operation
- **THEN** Current Operation shows the exact failure and a retry-unavailable diagnostic without rendering or invoking Retry

#### Scenario: The installed product intentionally hides its interface

- **WHEN** fixed inspection proves a healthy installed product in startup mode `hidden` or `none`
- **THEN** the GUI shows all three startup modes, Restore, logs, and Uninstall without offering a new Install

#### Scenario: The installed product requires repair

- **WHEN** fixed inspection proves an installed product and completes with one or more failed health checks
- **THEN** the GUI shows Restore and Uninstall and does not offer Install

#### Scenario: Installed-product health is unknown

- **WHEN** the backend observer cannot obtain one trusted complete health result
- **THEN** the GUI exposes Retry inspection and diagnostics without classifying the product as healthy or degraded

#### Scenario: Installed recovery authority is unrecoverable

- **WHEN** fixed inspection proves an installed product but its recovery authority is unrecoverable
- **THEN** the GUI shows the exact diagnostic, retains read-only diagnostic export, and disables startup mode, Restore, Uninstall, and Upgrade

# Gate: npm test -- --run tests/startup-routing.test.tsx -t "renders Current Operation without rendering Welcome or the license"

Gate contract: Maps Requirement `GUI startup routing is device-state first`; Scenario `An active device operation exists at GUI startup`. Preconditions: the frontend receives one backend-owned canonical active-operation route. Observable result: Current Operation and the observed phase render without Welcome, license, release selection, or a new-operation choice. Evidence boundary: jsdom frontend composition only; packaged GUI, ADB, device operation progress, and vehicle behavior are unverified.

# Gate: npm run test:rust -- commands::management::tests::installed_probe_is_strict_and_derives_the_management_matrix -- --exact

Gate contract: Maps Requirement `GUI startup routing is device-state first`; Scenarios `The installed product is fully healthy` and `The installed product intentionally hides its interface`. Preconditions: the strict host parser receives one canonical healthy hidden installation fixture plus a hostile unknown-field variant. Observable result: only the canonical fixture reaches management with observed versions, startup mode and the permitted management action matrix. Evidence boundary: Rust host parser and classifier only; the installed daemon endpoint and physical vehicle are unverified.

# Gate: npm run test:rust -- commands::management::tests::startup_inspection_serializes_the_exact_frontend_camel_case_contract -- --exact

Gate contract: Maps Requirement `GUI startup routing is device-state first`; Scenarios `The installed product is fully healthy`, `The installed product intentionally hides its interface`, and `The installed product requires repair`. Preconditions: The production Rust startup enum is populated with one management result. Observable result: Every multiword frontend field serializes as camelCase and no snake_case device field survives the Tauri boundary. Evidence boundary: Rust serialization contract; an actual WebView invocation is exercised only by the packaged GUI gate.

# Gate: npm run test:rust -- commands::management::tests::current_operation_serializes_canonical_report_correlation -- --exact

Gate contract: Maps Requirement `GUI startup routing is device-state first`; Scenario `An active device operation exists at GUI startup`. Preconditions: The production startup classifier receives one canonical active Restore report. Observable result: The nested current-operation object serializes the report's exact `transactionId`, `bootId`, `rebootCount`, and `statusSequence` in camelCase alongside the existing operation facts. Evidence boundary: Rust parsing and serialization only; Tauri IPC, packaged GUI rendering, ADB, and device publication are unverified.

# Gate: npm run test:rust -- commands::management::tests::degraded_and_unrecoverable_probes_expose_only_recovery_authorized_actions -- --exact

Gate contract: Maps Requirement `GUI startup routing is device-state first`; Scenario `The installed product requires repair`. Preconditions: the classifier receives degraded recoverable and unrecoverable installed probes. Observable result: Restore, logs, and Uninstall are enabled only for the recoverable state, while every action is disabled for unrecoverable and Upgrade remains disabled. Evidence boundary: Rust host classification only; installed recovery authorities and physical execution are unverified.

# Gate: npm test -- --run tests/startup-routing.test.tsx -t "keeps an unknown installed state outside the installation wizard"

Gate contract: Maps Requirement `GUI startup routing is device-state first`; Scenario `Installed-product health is unknown`. Preconditions: the frontend receives one backend-owned unknown route with a bounded diagnostic and logs capability. Observable result: Retry inspection and Download logs render while Welcome and Install remain absent. Evidence boundary: jsdom frontend composition only; packaged dialog, ADB, and physical-device diagnostics are unverified.

# Gate: npm run test:rust -- commands::management::tests::failed_app_owned_update_has_no_desktop_retry_authority -- --exact

Gate contract: Maps Requirement `GUI startup routing is device-state first`; Scenario `A failed app-owned update has no desktop retry`. Preconditions: the strict host parser receives one canonical failed update operation. Observable result: Current Operation carries `retryAvailable=false`. Evidence boundary: Rust host parser and classifier only; app-owned update recovery on a physical device is unverified.

# Gate: npm test -- --run tests/startup-routing.test.tsx -t "does not promise Retry for a failed app-owned update"

Gate contract: Maps Requirement `GUI startup routing is device-state first`; Scenario `A failed app-owned update has no desktop retry`. Preconditions: the frontend receives a failed update route with `retryAvailable=false`. Observable result: the exact failure and unavailable diagnostic render without a Retry button. Evidence boundary: jsdom frontend composition only; backend invocation and physical-device recovery are unverified.

# Gate: npm test -- --run tests/startup-routing.test.tsx -t "keeps diagnostics available while disabling product actions for an unrecoverable installation"

Gate contract: Maps Requirement `GUI startup routing is device-state first`; Scenario `Installed recovery authority is unrecoverable`. Preconditions: the frontend receives an unrecoverable management route whose typed action matrix is entirely false. Observable result: diagnostic export remains available, Restore and Uninstall are disabled, and Upgrade is absent. Evidence boundary: jsdom frontend composition only; installed authority and physical-device state are unverified.

### Requirement: Startup mode is a narrow installed-version management action

Startup-mode changes SHALL operate only through the installed stable `/data/voboost/voboost-daemon` authority and SHALL NOT use files from the packaged installer release, invoke Install or Restore, or write `agents.json` directly from the host. The fixed desktop request SHALL accept only the typed target values `interface`, `hidden`, or `none`. The installed daemon SHALL validate its active signed catalog and current canonical plan, commit the selected startup value atomically under its existing mutation fences, reconcile the current generation, and publish a correlated confirmed state before the GUI reports success.

If the installed daemon or its trusted plan authority is unavailable, the mode change SHALL fail without a partial host-side write and the GUI SHALL reclassify the installation through the health observer. When the Settings target process is not running, `interface` success SHALL state that the interface will appear when the target next starts rather than claiming immediate visibility.

#### Scenario: A healthy installation changes startup mode

- **WHEN** the user selects `interface`, `hidden`, or `none` for a healthy installed release
- **THEN** the installed daemon commits and confirms that exact startup value without using the installer payload or starting a Restore transaction

### Requirement: Connection instructions use one closed platform variant

The optional `--platform` override SHALL accept exactly `win-old`, `win-new`, `mac-old`, `mac-new`, `linux-old`, or `linux-new` before Tauri initialization. The backend SHALL expose the accepted override only as the closed object `{family: windows|macos|linux, generation: old|new}`. The frontend SHALL validate the complete object and use both fields to select exactly one corresponding connection-instruction variant. A family-only CLI value, unsupported backend value, extra field, or unknown detected host SHALL fail visibly and SHALL NOT silently select Windows or ignore the generation.

#### Scenario: A user selects an exact platform variant

- **WHEN** the CLI receives any of the six supported `--platform` values
- **THEN** the backend and frontend preserve its exact OS family and old/new generation through instruction selection

#### Scenario: Platform identity is unsupported or malformed

- **WHEN** the CLI, backend response, or detected host does not match the closed platform contract
- **THEN** parsing or connection instruction loading fails visibly without rendering Windows instructions as a fallback

# Gate: npm run test:rust -- command_boundary_tests::typed_launch_options_replace_tauri_cli_state -- --exact

Gate contract: Maps Requirement `Connection instructions use one closed platform variant`; Scenarios `A user selects an exact platform variant` and `Platform identity is unsupported or malformed`. Preconditions: the raw Rust parser receives all six exact variants plus family-only and unknown values. Observable result: every supported value produces the exact typed family/generation pair, while every unsupported value fails. Evidence boundary: host parser only; packaged process arguments are unverified.

# Gate: npm test -- --run tests/platform.test.ts -t "maps every closed backend variant and rejects every unsupported value without fallback"

Gate contract: Maps Requirement `Connection instructions use one closed platform variant`; Scenarios `A user selects an exact platform variant` and `Platform identity is unsupported or malformed`. Preconditions: the frontend parser receives all six backend objects plus malformed, partial, extra-field and unsupported objects, and host detection receives an unknown user agent. Observable result: family and generation map exactly, while every value outside the closed contract throws instead of falling back. Evidence boundary: jsdom service logic only; packaged OS detection is unverified.

# Gate: npm test -- --run tests/content.test.ts -t "rejects an unsupported platform instead of using Windows instructions"

Gate contract: Maps Requirement `Connection instructions use one closed platform variant`; Scenario `Platform identity is unsupported or malformed`. Preconditions: the connection content selector receives an out-of-contract runtime platform. Observable result: it throws the exact unsupported-platform diagnostic without selecting a Windows content key. Evidence boundary: frontend content selection only; rendered packaged instructions are unverified.

### Requirement: CLI operations have stable short aliases

The installer SHALL accept `-i` and `--install` as the same install operation, `-r` and `--restore` as the same restore operation, and `-u` and `--uninstall` as the same uninstall operation. Windows, macOS and Linux SHALL also accept the same `--status` inspection and exact `--mode interface|hidden|none` management surface. Every accepted form SHALL select the existing typed headless operation without expanding its arguments or authority; desktop builds SHALL not initialize a GUI window for those commands. Successful Windows, macOS and Linux Install and Restore SHALL print respectively `Install completed: transaction <transactionId>` and `Restore completed: transaction <transactionId>` on one stdout line. Successful Uninstall SHALL print one canonical camelCase JSON stdout line containing its correlated `transactionId`, terminal `bootId`, and the exact ordered nine-check string inventory `root`, `app-data`, `init-file`, `package`, `app-op`, `mounts`, `processes`, `init-services`, and `policy`. A successful CLI result SHALL select only stdout and exit code zero, while a failed result SHALL select only stderr and exit code one. Dry-run output SHALL remain unchanged.

#### Scenario: A user selects an operation with either flag form

- **WHEN** the user invokes install, restore, or uninstall through its documented short or long flag
- **THEN** both forms select the same typed headless operation

#### Scenario: A desktop user manages an installed release from the console

- **WHEN** the Windows or macOS executable receives `--status` or one of the three exact `--mode` values
- **THEN** it executes the same fixed installed-management backend as the GUI without opening a window

#### Scenario: A desktop workflow reports correlated success

- **WHEN** Windows or macOS completes Install, Restore, or externally verified Uninstall
- **THEN** its stdout and exit code zero expose the same transaction and receipt contract as Linux, while errors remain exclusive to stderr and exit code one

# Gate: npm run test:rust -- command_boundary_tests::short_and_long_operation_flags_select_the_same_headless_modes -- --exact

Gate contract: Maps Requirement `CLI operations have stable short aliases`; Scenario `A user selects an operation with either flag form`. Preconditions: the raw process parser receives each short and long flag before Tauri initialization. Observable result: every pair produces the same canonical typed headless mode without a Tauri CLI plugin. Evidence boundary: host parser behavior only; desktop packaging and device execution are not exercised.

# Gate: npm run test:rust -- command_boundary_tests::packaged_desktop_cli_accepts_status_and_three_typed_startup_modes -- --exact

Gate contract: Maps Requirement `CLI operations have stable short aliases`; Scenario `A desktop user manages an installed release from the console`. Preconditions: The desktop argument parser receives status, split/equal mode forms, every allowed value and hostile values. Observable result: Status and exactly interface, hidden or none select typed headless management while malformed values fail before Tauri initialization. Evidence boundary: Host parser behavior; packaged macOS execution and Android management are separate gates.

# Gate: npm run test:rust -- commands::cli_runner::tests::cli_result_selects_one_mutually_exclusive_output_and_exit_surface -- --exact

Gate contract: Maps Requirement `CLI operations have stable short aliases`. Preconditions: the pure production exit seam receives successful and failed normal and dry-run results. Observable result: each result selects exactly one message surface paired with its fixed exit code path. Evidence boundary: Rust outcome classification only; packaged process spawning is unverified.

# Gate: npm run test:rust -- commands::cli_runner::tests::desktop_cli_success_serializes_linux_equivalent_transaction_receipts -- --exact

Gate contract: Maps Requirement `CLI operations have stable short aliases`; Scenario `A desktop workflow reports correlated success`. Preconditions: The desktop production output seams receive correlated Install, Restore, and Uninstall results. Observable result: Install and Restore serialize the exact transaction lines, while Uninstall serializes one canonical camelCase JSON line with `transactionId`, `bootId`, and the exact ordered nine-check inventory. Evidence boundary: Rust serialization and output-surface classification only; packaged Windows and macOS process execution, ADB, and physical-device workflows are unverified.

### Requirement: Reconnect and post-completion readiness use one bounded contract

Desktop and standalone operations SHALL validate an explicit device serial before waiting and SHALL select only that serial in state `device`; offline, unauthorized, or missing state SHALL remain pending while a different serial SHALL never be substituted. Without an explicit serial, exactly one authorized device MAY be selected and multiple authorized devices SHALL fail. Reconnect and post-completion readiness SHALL each use a separate 60-second monotonic wall-clock budget with pauses no longer than two seconds, no pause after the final attempt, and every ADB subprocess or asynchronous inspection bounded by the remaining budget. Cancellation or timeout SHALL retain supervisor ownership until the subprocess is terminated and reaped. Install and Restore SHALL inspect readiness only after native completion and lease release. Both require installed management with healthy health, running daemon, no diagnostic, and validated authority; Install additionally requires the packaged release version while Restore permits a compatible different installed version. A timeout SHALL preserve native completion, report the last useful reason on stderr for CLI, and cause the GUI to refresh installed-state routing rather than return to Welcome or start another transaction.

#### Scenario: A selected device reconnects within the shared deadline

- **WHEN** the selected serial moves through missing, offline, or unauthorized snapshots while another device is present
- **THEN** both desktop and standalone wait only for the selected serial and bound every attempt by the remaining monotonic budget

#### Scenario: Native completion is not yet user-visible success

- **WHEN** Install or Restore reaches native Complete but installed management does not satisfy its readiness predicate before the deadline
- **THEN** no new transaction or rollback is issued, CLI fails with the last useful reason, and GUI refreshes the installed route and diagnostics

#### Scenario: Observation reconnects after device selection

- **WHEN** the selected device disappears after selection, Root restarts adbd, or one read-only operation observation returns a transport or nonzero failure
- **THEN** desktop and standalone repeat only `WaitForDevice`, Root, `WaitForDevice`, and the read-only inspection within one 60-second monotonic budget, retaining the last operation failure

Successful transport carrying malformed, foreign, cross-linked, or native failed operation state SHALL be passed immediately to the existing strict durable observer and SHALL NOT be retried as a transport failure. A mutating Install, Restore, or Uninstall admission SHALL never be repeated merely because its process result was ambiguous; subsequent bounded inspection MAY adopt only the same canonical transaction. Uninstall transport loss SHALL NOT mean absence. Only a connected read failure after a correlated uninstall transaction MAY continue into the existing device-owned disconnect and external canonical absence-receipt protocol.

### Requirement: Successful Logs stdout is one safe absolute path

Both CLI entrypoints SHALL accept Logs output only as an absolute directory whose textual path contains no control characters. Success SHALL print exactly the created archive path followed by one LF without a label or additional stdout. Spaces and Unicode SHALL remain valid. The GUI SHALL receive the path as a typed result and SHALL NOT parse CLI stdout.

#### Scenario: Logs output path cannot escape the line protocol

- **WHEN** a user supplies a relative directory or a directory containing a newline, tab, DEL, or another control character
- **THEN** argument validation fails before archive creation

### Requirement: Headless dry-run never initializes the GUI runtime or contacts a device

When `--dry-run` is combined with a headless Install, Restore, Uninstall, Status, startup Mode, or Logs operation, the installer SHALL complete the dry-run before initializing Tauri, AppKit, WebView2, or any GUI event loop. It SHALL NOT resolve or execute ADB, inspect a connected device, acquire a device lock, write a log archive, or perform a device operation. Install SHALL verify the complete packaged signed product closure from the current installer executable or macOS application Resources. Restore, Uninstall, Status, Mode, and Logs SHALL validate their process arguments and report that no device operation was performed. The macOS package verifier SHALL execute every dry-run path from the staged root and again from the read-only mounted DMG; it SHALL exercise Install through both the application executable and the root `voboost-installer` link.

#### Scenario: A packaged macOS CLI dry-run is requested

- **WHEN** the package verifier invokes every headless operation with `--dry-run`
- **THEN** every command exits successfully before GUI initialization, Install verifies the embedded closure, both macOS executable paths work, and Logs creates no output

# Gate: npm run test:rust -- command_boundary_tests::headless_dry_run_exits_before_gui_runtime_and_install_verifies_the_product -- --exact

Gate contract: Maps Requirement `Headless dry-run never initializes the GUI runtime or contacts a device`; Scenario `A packaged macOS CLI dry-run is requested`. Preconditions: the desktop Rust entrypoint and CLI implementation are compiled with the production feature set. Observable result: the exact test proves the complete dry-run dispatch precedes Tauri initialization, covers all six headless operation classes, and binds Install to current-package verification without device selection. Evidence boundary: source-order host test; the release builder additionally executes all paths against both the staged application and mounted DMG, while physical device behavior remains outside this dry-run gate.

### Requirement: Installer wire consumers use the product-owned golden corpus

The checked-in `src-tauri/tests/fixtures/wire` directory SHALL be a byte-identical mirror of the product repository's generated schema-1 wire corpus and SHALL contain no independently authored variant. Both the packaged desktop backend and the Tauri-independent shared core SHALL parse the exact canonical Install completion, installed-health, unknown-health, startup-mode and uninstall-absence bytes that their native producers emit. Unknown fields, reordered bytes, a missing final LF, a different operation sequence, an invented installed version, or a different absence-check order SHALL remain rejected by the normal production parsers rather than by test-only adapters. Product release admission SHALL compare the complete mirror inventory and every file byte before building a package.

#### Scenario: Product and installer wire implementations are composed

- **WHEN** the product golden corpus is mirrored into the installer repository
- **THEN** both installer implementations consume the exact producer bytes and the product orchestrator rejects any mirror drift before packaging

# Gate: npm run test:rust -- commands::device_workflow::tests::desktop_workflow_consumes_the_product_wire_golden_bytes -- --exact

Gate contract: Maps Requirement `Installer wire consumers use the product-owned golden corpus`; Scenario `Product and installer wire implementations are composed`. Preconditions: the byte-identical product mirror is present. Observable result: the packaged desktop parser consumes exact complete Install and uninstall-absence producer bytes through its production validators. Evidence boundary: component host interop only; product-to-mirror byte equality is a separate product gate and Android execution remains unverified.

# Gate: npm run test:rust -- commands::management::tests::management_consumes_the_product_wire_golden_bytes -- --exact

Gate contract: Maps Requirement `Installer wire consumers use the product-owned golden corpus`; Scenario `Product and installer wire implementations are composed`. Preconditions: exact healthy, unknown and startup-mode receipt bytes are present. Observable result: the production management parser derives equal-version healthy management, unknown fail-closed routing and a confirmed hidden startup receipt. Evidence boundary: component host parser evidence only; resident daemon execution remains unverified.

# Gate: npm run test:rust -- device_core::tests::shared_core_consumes_the_product_wire_golden_bytes -- --exact

Gate contract: Maps Requirement `Installer wire consumers use the product-owned golden corpus`; Scenario `Product and installer wire implementations are composed`. Preconditions: the Tauri-independent core and exact product mirror are available. Observable result: the shared Linux/desktop core consumes complete Install, healthy/unknown inspection and external uninstall absence through its production parsers. Evidence boundary: host core interop only; platform package execution and device behavior remain separate gates.

### Requirement: Desktop uninstall recovers a failed normal workflow

Explicit uninstall SHALL first attempt the normal device-owned workflow and bounded external absence proof. A failed inspection, admission, operation or absence proof SHALL enter one fixed emergency cleanup through ADB root, remount and temporary SELinux Permissive. Emergency cleanup SHALL stop Voboost workers, restore verified pristine policy before deleting its backups, remove product surfaces, request a cleanup reboot and verify Enforcing and the full absence predicate after a changed boot. It SHALL report failure with the remaining cause when root, writable storage, an authentic pristine policy or complete absence cannot be obtained. These emergency actions are exceptions to normal device-owned execution and reboot ownership.

#### Scenario: A broken installation prevents normal uninstall

- **WHEN** the normal uninstall fails or leaves a startup hook behind
- **THEN** emergency cleanup restores the pristine policy and removes the hook, application and root zone before post-reboot absence verification

#### Scenario: A policy cannot be restored

- **WHEN** the pristine backup is missing, corrupt or cannot be published
- **THEN** cleanup fails with an actionable cause and retains available recovery bytes

# Unverified: Emergency vehicle removal

### Requirement: Installation progress survives reconnection

CLI and GUI SHALL display meaningful installation stages, verified file transfer progress, reboot waits and final readiness. Repeated low-level ADB probes SHALL be DEBUG. CLI SHALL default to INFO. The installer SHALL read the fixed bounded durable install history, replay unseen stages in order after reconnect and suppress repeated observations. History SHALL be diagnostic only; canonical operation observations and final verification remain authoritative. A reconnect gap SHALL allow 900 seconds without forward progress and every accepted forward report SHALL reset that budget; an iteration count SHALL NOT end observation earlier.

#### Scenario: Several reboots hide fast device stages

- **WHEN** the connection returns after the driver advanced several stages
- **THEN** the original console shows every retained unseen stage in order and continues through readiness

#### Scenario: The device repeats its current stage

- **WHEN** several polls return the same history and canonical status
- **THEN** no duplicate stage or low-level INFO pair is emitted and waiting remains bounded

# Unverified: Complete vehicle console progress


### Requirement: Protected write readiness

Before installation staging or failed-install readmission the backend SHALL prepare root access, reconnect, run adb remount and verify write access to the fixed init destination. Read-only operation observation SHALL NOT remount. A failed writable probe SHALL stop admission without changing signed product files.

#### Scenario: Root transport has a read-only system

- **WHEN** installation is requested on a rooted device whose system is read-only
- **THEN** the backend prepares the mount and verifies the init destination before staging or admission

# Unverified: Protected write readiness on vehicles

Emulator and vehicle execution evidence is pending; host tests cover operation sequencing only.

# Gate: npm run test:rust -- device_core::tests::write_readiness_stops_before_staging_on_failed_remount_or_probe -- --exact

Gate contract: Maps Requirement `Protected write readiness` and Scenario `Root transport has a read-only system`. Preconditions: a fake transport rejects remount or the writable probe. Observable result: preparation fails at that operation without starting staging. Evidence boundary: host orchestration only; actual mounts remain an emulator gate.

### Requirement: Emergency removal verifies a protected loaded policy

Only the fixed emergency post-reboot uninstall observer MAY temporarily enter Permissive when an Enforcing loaded-policy read is denied. It SHALL read both loaded and disk policies, restore and verify Enforcing before returning the canonical absence result, and fail when policy read or enforcement restoration cannot be completed. Normal observation SHALL remain read-only and Install SHALL NOT use this access window. Raw operation JSON SHALL be DEBUG diagnostics rather than INFO progress.

#### Scenario: Pristine policy denies loaded-policy read

- **WHEN** emergency cleanup reaches a new boot and root cannot open the loaded policy under Enforcing
- **THEN** the fixed observer reads it within the cleanup-only access window, restores Enforcing and reports full absence only if every mandatory check succeeds

#### Scenario: Enforcement restoration fails

- **WHEN** the access window cannot restore Enforcing
- **THEN** the observer fails and SHALL NOT publish successful absence

# Unverified: Protected policy read on a vehicle

### Requirement: Unobservable process descriptors cannot prove uninstall absence

The external uninstall observer SHALL require both read and search access to a live process descriptor directory before publishing process absence. A readable descriptor that still refers to Voboost SHALL disprove absence. A vanished process SHALL remain an allowed observation race.

#### Scenario: Descriptor names are readable but targets cannot be searched

- **WHEN** a live process has a readable descriptor directory without search permission
- **THEN** the observer SHALL report processes as not absent, including when a descriptor names a deleted Voboost file

# Gate: npm run test:rust -- emergency_tests::observer_rejects_search_denied_descriptors -- --exact

Gate contract:
Maps: `Unobservable process descriptors cannot prove uninstall absence`; `Descriptor names are readable but targets cannot be searched`.
Preconditions: An unprivileged Unix host runs the production shell observer against an isolated process tree with descriptor directory mode 0400 and a Voboost target; the same descriptor with mode 0700 is the presence control.
Observable result: Both observations return processes absent:false; readable empty and vanished-process controls remain covered by the existing observer tests.
Evidence boundary: Host permissions and production shell control flow; this does not attest an Android procfs or SELinux policy.

### Requirement: Desktop uninstall distinguishes live and failed foreign operations

The desktop backend SHALL classify an uninstall request over a foreign running or reboot-required install, update or restore as a takeover. A foreign failed transaction SHALL immediately return a terminal recovery error to the existing emergency-uninstall fallback without publishing a takeover request or waiting for an uninstall transaction. It SHALL publish the fixed request through the stable management command and wait within its bounded observation budget for an uninstall operation before resuming the ordinary workflow. A complete foreign operation or an existing uninstall SHALL retain its ordinary classification. Failure to observe an uninstall before the budget expires SHALL return a convergence error without starting a competing writer. This requirement describes the desktop backend also used by the macOS and Windows headless entry point; it does not establish the separate standalone Linux CLI behavior.

#### Scenario: The requested operation is classified for takeover

- **WHEN** uninstall is requested over the host fixture's running, reboot-required, failed or complete install, update or restore
- **THEN** running and reboot-required select takeover, failed returns the immediate recovery error, and complete, existing uninstall and non-uninstall requests retain ordinary classification

#### Scenario: An Android takeover converges or exhausts its budget

- **WHEN** the desktop CLI requests uninstall during an interrupted install, update or restore
- **THEN** it resumes the observed uninstall operation or returns the bounded convergence failure without admitting a second writer

# Gate: npm run test:rust -- commands::device_workflow::tests::uninstall_takes_over_live_foreign_operations_and_rejects_terminal_failures -- --exact

Gate contract: Maps Requirement `Desktop uninstall distinguishes live and failed foreign operations`; Scenario `The requested operation is classified for takeover`. Preconditions: Host operation reports cover running, reboot-required, failed, complete and same-operation states. Observable result: The production classifier selects takeover only for live foreign workers and returns an immediate error for failed foreign authority; same-uninstall retry remains unchanged. Evidence boundary: Desktop host classification only; real request publication, reconnects, timeout convergence and the standalone Linux CLI are unverified.

# Unverified: Android desktop uninstall takeover

### Requirement: GUI state belongs to one device and operation epoch

Inspection snapshots, diagnostics, drafts and asynchronous operation completions SHALL belong to their current device identity and session epoch. Disconnect, a device switch, reset, remount or a newer operation SHALL revoke earlier results. A return to the same serial SHALL require a fresh inspection. A clean mode draft SHALL follow the current confirmed mode; an explicit user edit SHALL remain within its original device session.

#### Scenario: An old install completes after reset

- **WHEN** the store resets while an install callback is pending
- **THEN** its old completion SHALL NOT replace the reset operation state

#### Scenario: A device returns before a new inspection completes

- **WHEN** serial A disconnects and reconnects while the new inspection is pending
- **THEN** the prior snapshot and diagnostic SHALL remain unavailable and readiness SHALL remain false

#### Scenario: A management screen receives another device

- **WHEN** management changes from serial A to serial B
- **THEN** B SHALL start with its own confirmed mode and SHALL NOT retain A's draft or asynchronous result

# Gate: npm test -- --run tests/review-operation-epoch.test.tsx -t "reset invalidates a held operation even while its hook stays mounted"

Gate contract: Maps Requirement `GUI state belongs to one device and operation epoch`; Scenario `An old install completes after reset`. Preconditions: A mounted hook has a held backend result and the store resets. Observable result: Resolving the old request preserves the reset state. Evidence boundary: React and store host regression; packaged GUI and Android operation execution remain unverified.

# Gate: npm test -- --run tests/review-startup-snapshot.test.tsx -t "does not revive an old snapshot when the same serial reconnects before the new response"

Gate contract: Maps Requirement `GUI state belongs to one device and operation epoch`; Scenario `A device returns before a new inspection completes`. Preconditions: A held inspector spans A, disconnect and A again. Observable result: The old inspection does not reappear while the fresh request is pending. Evidence boundary: React hook host regression; ADB discovery timing remains unverified.

# Gate: npm test -- --run tests/review-management-mode.test.tsx -t "review: synchronizes mode after a new inspection"

Gate contract: Maps Requirement `GUI state belongs to one device and operation epoch`; Scenario `A management screen receives another device`. Preconditions: Management receives two serials with different confirmed modes. Observable result: The displayed mode follows the new device and Apply remains disabled until a new edit. Evidence boundary: React component host regression; visible OEM mode reconciliation remains unverified.

### Requirement: Initial bootstrap preserves Enforcing and stock execution context

The desktop and standalone CLI SHALL use the same publication generator to create the verified initial installer in a private stock temporary directory, verify owner, mode, single-link identity, size, SHA-256 and inherited `shell_data_file` context, then atomically move it to `/data/voboost/voboost-install`. It SHALL NOT enable Permissive or relax the installed policy to start installation. Failure or completion SHALL clean only its own temporary; an occupied destination SHALL remain untouched.

#### Scenario: Bootstrap bytes, context or destination differ

- **WHEN** the staged bytes do not match, the inherited context is not stock shell data, or another file occupies the destination
- **THEN** publication fails without changing that destination and removes its private temporary

# Gate: npm run test:rust -- commands::operations::tests::bootstrap_publication_requires_stock_label_exact_bytes_and_cleans_only_its_private_temporary -- --exact

Gate contract: Maps Requirement `Initial bootstrap preserves Enforcing and stock execution context`; Scenario `Bootstrap bytes, context or destination differ`. Preconditions: the production shared shell generator runs in an isolated host fixture with exact, wrong-context, wrong-digest and occupied-destination cases. Observable result: only exact input publishes private single-link bytes; all failures preserve foreign files and every case cleans its temporary. Evidence boundary: host scripts and mocked context observation; Enforcing OEM execution remains emulator evidence.

### Requirement: Normal uninstall binds a pristine stock boot without relaxing Enforcing

Before admitting normal uninstall, the installer SHALL capture validated committed schema-v2 policy metadata from the fixed root-owned authority. After observing a new boot it SHALL retain all nine absence checks. If loaded policy cannot be read due to an explicit permission denial, only a matching pristine vendor policy size, SHA, metadata, complete original SHA-sidecars and either matching stock CIL selectors or an unchanged fixed Android 9/11 stock-CIL inventory with no preferred ODM cache or debug policy override SHALL authorize the policy check. Any Voboost marker in loaded-policy output SHALL remain a failure even when a partial read also reports explicit permission denial. The fixed CIL reader SHALL verify bounded source bytes, SHA-256, root ownership, regular single-link files, trusted parent directories, SELinux contexts, required and optional source selection, platform version and kernel policy version. It SHALL reject Voboost declarations and revalidate the exact inventory after reboot. Changed inputs, unknown read failures and non-Enforcing state SHALL remain failures. Normal verification SHALL NOT set Permissive or modify stock su rights.

#### Scenario: Stock policy denies the loaded-policy read

- **WHEN** the device has rebooted after native removal and the loaded-policy read reports explicit permission denial
- **THEN** unchanged pre-teardown committed policy and stock selector bindings may satisfy only the policy check while all other absence checks remain required

#### Scenario: Boot-policy evidence differs

- **WHEN** policy, selector or CIL bytes differ, a preferred ODM cache exists, the context is foreign, loaded-policy output contains Voboost even alongside a permission denial, the read failure is unknown or the state is non-Enforcing
- **THEN** the policy witness is rejected without changing SELinux mode

# Gate: npm run test:rust -- emergency_tests::pristine_boot_policy_witness_rejects_changed_inputs_and_never_relaxes_enforcing -- --exact
Gate contract: Maps Requirement `Normal uninstall binds a pristine stock boot without relaxing Enforcing`; Scenarios `Stock policy denies the loaded-policy read`, `Boot-policy evidence differs`. Preconditions: Production readonly witness runs against isolated real policy/selector/CIL files and Android command stubs. Observable result: Explicit permission denial admits only unchanged boot inputs, every modeled substitution fails, and no setenforce call occurs. Evidence boundary: Host shell/filesystem; real supported stock init cache selection requires target evidence.

### Requirement: Emergency cache removal establishes writer quiescence before purge

When normal cache-only acknowledgment is unavailable, emergency removal SHALL preserve policy baseline and recovery bytes, durably record the prior boot, remove the product startup hook and require a different boot with no product daemon before cache purge. Interrupted checkpoint publication SHALL retry safely. Earliest partial installations with an empty owned namespace and no injected writer SHALL not require this extra boot. A present helper SHALL remain authoritative for a nonempty namespace; its failure SHALL not fall back to another deletion implementation. If the helper is absent after the proven recovery boot, the fixed trusted recovery script may unlink only exact owned entries through a retained directory descriptor, preserving unknown files and symlink targets. Stock su permissions SHALL remain unchanged.

#### Scenario: Recovery is interrupted around its preparatory reboot

- **WHEN** interruption occurs during checkpoint publication, after hook removal or after the preparatory reboot
- **THEN** retry retains recovery authority, requires the same prior-boot fence and cannot purge on the original boot

# Gate: npm run test:rust -- emergency_tests::launcher_cache_emergency_checkpoint_and_owned_namespace_recover_after_each_cut -- --exact
Gate contract: Retained emergency checkpoint and exact owned cache namespace across recovery cuts.
Maps: Requirement `Emergency cache removal establishes writer quiescence before purge`; Scenario `Recovery is interrupted around its preparatory reboot`.
Preconditions: Isolated production shell fixtures with modeled Android root identity, service and sync operations and real directory, file, link and descriptor operations.
Observable result: Nineteen cases retain authority at failed cuts, reject the original boot and foreign startup state, preserve stock files and link targets and complete owned-file removal after the admitted recovery boot.
Evidence boundary: Host shell and filesystem checks with a Darwin directory-descriptor adapter; actual Android toolbox, SELinux, cache worker drain and every guest boot require emulator evidence.

### Requirement: Already-absent removal proves stock policy without emergency cleanup

The installer SHALL perform one strict installed-state and absence preflight before admitting ordinary uninstall. If all nine surfaces are absent, it SHALL return AlreadyAbsent without reboot or metadata capture. If the exact canonical observation proves eight non-policy surfaces absent and leaves only policy unproved, it SHALL capture bounded fixed-path stock vendor policy metadata, ordered selector bytes and the existing validated Android 9/11 stock-CIL inventory. Only this positively selected branch MAY request one ordinary host reboot to establish a fresh stock boot. It SHALL require a changed boot ID, boot-completed, Enforcing and all nine final absence checks bound to the captured inputs. It SHALL NOT remount, relax SELinux, rewrite policy, purge launcher caches, expand stock su rights or enter emergency cleanup within this branch. Failure after branch selection SHALL return an error without emergency fallback. Other installed or damaged-product states retain existing ordinary and emergency recovery behavior.

#### Scenario: Absence is already fully observable

- **WHEN** canonical installed inspection reports absence and all nine checks pass
- **THEN** one preboot absence scan returns AlreadyAbsent without witness capture or reboot

#### Scenario: Only loaded policy is unobservable

- **WHEN** canonical installed inspection reports absence and exactly the eight non-policy surfaces pass
- **THEN** one preboot absence scan captures strict stock inputs and one ordinary reboot establishes a new completed Enforcing boot before all nine checks can accept removal

#### Scenario: The selected stock proof is invalid

- **WHEN** stock metadata is malformed, a non-policy surface remains, the final boot is unchanged or the final policy check fails
- **THEN** the policy-only branch never accepts absence or performs destructive recovery

# Gate: npm run test:rust -- device_core::absent_policy_reboot_tests::already_proved_absent_does_not_capture_or_reboot -- --exact

Gate contract: Maps Requirement `Already-absent removal proves stock policy without emergency cleanup`; Scenario `Absence is already fully observable`. Preconditions: The production shared core receives strict installed absence and all nine successful checks. Observable result: Exactly one absence scan returns a receipt without current-stock metadata capture or reboot. Evidence boundary: Host transport orchestration; packaged stock-policy Android acceptance remains unverified.

# Gate: npm run test:rust -- device_core::absent_policy_reboot_tests::stock_witness_requires_fresh_boot_and_all_checks_without_emergency -- --exact

Gate contract: Maps Requirement `Already-absent removal proves stock policy without emergency cleanup`; Scenarios `Only loaded policy is unobservable`, `The selected stock proof is invalid`. Preconditions: Production core receives exact policy-only absence, validated stock inputs and modeled new, old or policy-failing final boots. Observable result: One preboot scan and one ordinary reboot accept only a fresh all-nine receipt; no remount, permissive window or emergency operation appears. Evidence boundary: Host transport fixtures; actual OEM stock init selection and loaded-policy read behavior remain unverified.

# Gate: npm run test:rust -- device_core::absent_policy_reboot_tests::invalid_stock_witness_never_reboots_or_enters_emergency -- --exact

Gate contract: Maps Requirement `Already-absent removal proves stock policy without emergency cleanup`; Scenario `The selected stock proof is invalid`. Preconditions: Exact policy-only absence precedes malformed stock metadata. Observable result: The core returns an error before reboot or destructive operation. Evidence boundary: Host parser and transport fixture; Android metadata access remains unverified.

# Gate: npm run test:rust -- device_core::absent_policy_reboot_tests::only_policy_fence_rejects_residual_and_malformed_observations -- --exact

Gate contract: Maps Requirement `Already-absent removal proves stock policy without emergency cleanup`; Scenario `The selected stock proof is invalid`. Preconditions: Canonical observations vary policy, residual product and envelope validity. Observable result: Only eight non-policy successes and one policy failure select the branch; malformed input fails. Evidence boundary: Host canonical parser; actual absence predicates remain runtime evidence.

# Gate: npm run test:rust -- policy_recovery::current_stock_metadata_tests::current_metadata_rejects_selector_content_order_and_permissions -- --exact

Gate contract: Maps Requirement `Already-absent removal proves stock policy without emergency cleanup`; Scenario `The selected stock proof is invalid`. Preconditions: Fixed schema metadata receives substituted selector path, owner, mode, hash, bytes or cardinality. Observable result: Every substitution is rejected by the production constructor. Evidence boundary: Host constructor fixtures; actual fixed-path reader and stock Enforcing access require packaged runtime acceptance.

# Unverified: Packaged already-absent stock reboot


### Requirement: Correlated requested authority survives a fast uninstall

A successful desktop uninstall request MAY return a bounded canonical schema-1 acknowledgement with operation `uninstall`, state `requested`, the actual committed-inventory-derived transaction ID and current boot ID. The producer SHALL hold the existing global generation exclusion guard while validating committed inventory and publishing the exact request marker. This acknowledgement SHALL remain distinct from a durable prepared-operation report. A legacy or degraded producer MAY return empty output and SHALL NOT fabricate authority.

The CLI and desktop observers SHALL reject malformed nonempty acknowledgements and conflicting later transaction identities. Before the first reboot, the report boot identity SHALL match requested authority; later reports SHALL obey the existing reboot lineage contract. If a successful current request supplied authority and the durable report was removed before the first host poll, completion SHALL still require a new completed boot, Enforcing, original policy and every fixed uninstall absence predicate. Typed operation absence alone SHALL NOT establish completion. A failed request SHALL NOT establish authority from its stdout.

#### Scenario: Fast successful removal precedes the first host poll
- **GIVEN** a successful current request acknowledged actual inventory-derived authority
- **WHEN** the first operation observation is absent because removal already finished
- **THEN** the host verifies the fresh completed boot and all original absence predicates without waiting for a report that was removed
- **AND** the host does not pretend to have observed a durable prepared report

#### Scenario: Legacy producer has no requested authority
- **WHEN** a successful request returns empty output
- **THEN** ordinary durable observation and existing recovery behavior remain required
- **AND** absence is never assigned an invented transaction identity

The producer SHALL persist this same authority in the bounded root-owned mode-0600 `run/desktop-uninstall-authority.json` before exposing the unchanged empty request marker. An existing malformed or conflicting sidecar SHALL be rejected. The producer SHALL retain global generation exclusion through acknowledgement output and flush. Resident preparation SHALL validate the sidecar and committed inventory under its acquired global operation lease before publishing the irreversible prepared marker. A transient busy lease SHALL retain the exact request and sidecar for the existing paced daemon poll, without extending the host deadline; it SHALL NOT be treated as resolved rollback. Request consumption after committed preparation or definitive complete rollback SHALL also remove its sidecar.


# Gate: npm run test:rust -- device_core::tests::uninstall_fast_removal_uses_real_request_authority_without_observed_report -- --exact

Gate contract: Fast completion retains correlated request authority.
Maps: Requirement `Correlated requested authority survives a fast uninstall`; Scenario `Fast successful removal precedes the first host poll`.
Preconditions: A real DeviceCore uninstall flow receives requested admission, typed absent observations, a changed boot and nine successful absence predicates.
Observable result: The actual flow returns the acknowledged transaction with the new boot and nine checks, enforces SELinux and issues only one uninstall request without polling for a removed report.
Evidence boundary: Host transport fixture; the nine actual device predicates and physical policy restoration require packaged runtime acceptance.

# Gate: npm run test:rust -- device_core::tests::uninstall_requested_authority_strict_parser_and_legacy -- --exact

Gate contract: Empty legacy output cannot invent request authority.
Maps: Requirement `Correlated requested authority survives a fast uninstall`; Scenario `Legacy producer has no requested authority`.
Preconditions: The actual admission parser receives empty output, valid requested output, malformed nonempty shapes and substitutions.
Observable result: Empty output yields no authority; valid requested output preserves transaction identity; malformed nonempty output is rejected.
Evidence boundary: Host shared parser; a legacy producer and complete recovery still require installed-runtime acceptance.

# Gate: npm run test:rust -- device_core::tests::uninstall_fast_flow_rejects_nonempty_bad_ack_before_absence_completion -- --exact

Gate contract: Malformed admission cannot select fast completion.
Maps: Requirement `Correlated requested authority survives a fast uninstall`; Scenario `Fast successful removal precedes the first host poll`.
Preconditions: The actual normal uninstall flow receives malformed nonempty acknowledgement.
Observable result: The flow rejects acknowledgement before any absence-completion branch can accept removal.
Evidence boundary: Host DeviceCore flow; desktop GUI execution and Android removal are separate gates.

# Gate: npm run test:rust -- device_core::tests::uninstall_fast_flow_rejects_foreign_report_and_initial_boot -- --exact

Gate contract: Fast completion preserves transaction and boot fences.
Maps: Requirement `Correlated requested authority survives a fast uninstall`; Scenario `Fast successful removal precedes the first host poll`.
Preconditions: Actual flow fixtures substitute a later transaction, initial report boot and final completed boot.
Observable result: Foreign report identity and unchanged final boot are rejected; no completion is fabricated.
Evidence boundary: Host DeviceCore identity checks; real reboot observation remains a packaged-runtime gate.

## Unverified

### Unverified: Physical startup-mode visibility

Affected requirement and scenario: Requirement `Startup mode is a narrow installed-version management action`; Scenario `A healthy installation changes startup mode`. The desktop installer exposes only the fixed typed `/data/voboost/voboost-daemon --request-startup-mode <interface|hidden|none>` request and validates a strict confirmation receipt. The installed daemon counterpart now authenticates the installed executable, retains the shared generation/operation fence and atomically confirms the complete plan replacement. Visible reconciliation in a real OEM Settings process and packaged GUI execution still require the physical vehicle gate.

### Unverified: Physical device workflow

Affected requirements and scenarios: all. The repository has no connected rooted target in this host run, so it cannot observe real staging, reboot, reconnect, SELinux state, APK identity, or terminal absence. A signed correlated kit and supported physical device are required.

### Unverified: Emergency vehicle removal

Maps Requirement `Desktop uninstall recovers a failed normal workflow`, both scenarios. Android ADB root/remount, exact policy restoration, worker shutdown and physical reboot need a vehicle run with the newly built installer; host regressions do not prove those boundaries.

### Unverified: Complete vehicle console progress

Maps Requirement `Installation progress survives reconnection`, both scenarios. End-to-end console delivery across physical reboots requires a new signed driver and installer package and a vehicle installation; host regressions cover the history parser and suppression separately.

### Unverified: Protected write readiness on vehicles

Maps Requirement `Protected write readiness`, Scenario `Root transport has a read-only system`. Host transport sequencing does not prove OEM remount or writable init access. The newly built package must be exercised on the vehicle.

### Unverified: Protected policy read on a vehicle

Maps Requirement `Emergency removal verifies a protected loaded policy`, both scenarios. This path is reproduced and tested in voyemu, but OEM security-class permissions and physical policy reload still require the currently unavailable vehicle.

### Unverified: Initial provisioning and Enforcing continuation

The first installation stage is authorized to use root, remount and a verified Permissive window through native preparation, policy publication and the first reboot. Init requests Enforcing before relabel and continuation. Successful signed-package installation across both reboots, with the post-reboot Enforcing check, remains target evidence to collect.

### Unverified: Android desktop uninstall takeover

Maps: Requirement `Desktop uninstall distinguishes live and failed foreign operations`; Scenario `An Android takeover converges or exhausts its budget`.
Unavailable observation: Fixed request publication, foreign worker yield, correlated uninstall observation and bounded failure through the packaged desktop CLI.
Reason: The current focused host predicate test does not run ADB, the installed daemon or the complete observation loop.
Required environment or artifact: A signed macOS or Windows kit and supported Enforcing Android interrupted-operation lifecycle run; standalone Linux CLI needs separate evidence.

### Unverified: Packaged already-absent stock reboot

Maps Requirement `Already-absent removal proves stock policy without emergency cleanup`; Scenario `Only loaded policy is unobservable`. The packaged installer has not yet demonstrated the current-stock capture, ordinary fresh boot and all-nine receipt under stock Enforcing without emergency cleanup. Host gates do not establish Android init policy selection.
