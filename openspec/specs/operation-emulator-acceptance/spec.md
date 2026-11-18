# operation-emulator-acceptance Specification

## Purpose

Define the packaged CLI boundary used to exercise beta1 in a prepared Voyemu machine.

## Requirements

### Requirement: Emulator diagnostics preserve a live bounded owner

The closed `fault-window` action SHALL accept only its three fixed diagnostic kinds, expected boot, manifest, generation and catalog identities, target PID and canonical decimal starttime. It SHALL require an existing root QEMU connection under Enforcing without root provisioning, then execute only the installed signed daemon diagnostic entrypoint. The backend SHALL preserve the caller stdin lifetime through packaged ADB, stream the bounded validated armed receipt before waiting for terminal completion, and require a matching closed cleanup receipt. It SHALL retain executable authority, bounded output, cancellation and process reaping. The action SHALL NOT hold the ordinary device writer lock while the product runner performs the related ordinary UI actions, and native admission SHALL independently reject an active destructive operation. Supplied shell, paths, processes, durations, malformed identities and unknown fields SHALL be rejected.

#### Scenario: A caller supplies expanded diagnostic authority

- **WHEN** the request has an unknown kind, malformed identity or an additional command, source, path, process or duration
- **THEN** parsing or validation rejects the request before any device execution

# Gate: npm run test:rust -- commands::emulator_check::tests::fault_window_is_closed_and_uses_only_fixed_daemon_arguments -- --exact

Gate contract: Maps: Requirement `Emulator diagnostics preserve a live bounded owner`; Scenario `A caller supplies expanded diagnostic authority`. Preconditions: Production request parsing and argv construction receive valid and hostile host fixtures. Observable result: Only the declared action and exact scalar identities produce the fixed installed daemon argv. Evidence boundary: Host admission and argv only; signed native QEMU authority requires Android evidence.

#### Scenario: The armed process remains live until stdin closes

- **WHEN** the native producer emits armed and the caller retains then closes stdin
- **THEN** armed is observable while the process is still alive and terminal completion follows EOF without losing bounded stderr or process ownership

# Gate: npm run test:rust -- commands::adb::tests::fault_window_streams_armed_before_eof_and_reaps_terminal -- --exact

Gate contract: Maps: Requirement `Emulator diagnostics preserve a live bounded owner`; Scenario `The armed process remains live until stdin closes`. Preconditions: The production bounded streaming reader and supervisor execute a real host child with a retained stdin pipe. Observable result: Armed is delivered before EOF and terminal output and process reaping follow the explicit close. Evidence boundary: Host child lifecycle; actual ADB disconnect and Android marker cleanup require a packaged runtime cycle.

### Requirement: Emulator acceptance uses closed backend actions

CLI `--emulator-check /absolute/request.json --device emulator-PORT` SHALL accept only declared UI, diagnostic, reboot and approved fixture actions. It SHALL reject unknown fields, arbitrary shell commands, physical serials, noncanonical odd emulator ports, oversized inputs and coordinates outside the bounded display. Except for mandatory boot-observation, it SHALL verify QEMU and Enforcing before requesting root, then verify root and Enforcing before an action. Closed inspect, resident-status, screenshot and UI snapshot observations SHALL retain an active writer lease and use only an already-rooted, Enforcing connection, without root provisioning; UI mutations SHALL retain exclusive writer ownership. Inspect SHALL report the fixed system boot-completed property so each intermediate installation boot can be verified before its UI is captured. Fixture install SHALL verify the fixed acceptance SHA-256 and freeze the bytes in a private host snapshot before invoking packaged ADB. Screenshots SHALL publish a new private PNG without replacing another file. The declared `sleep` and `wake` keys SHALL send only Android KEYCODE_SLEEP (223) and KEYCODE_WAKEUP (224), respectively, allowing acceptance to exercise the emulator power transition and resume the display without a reboot or an arbitrary keycode. This emulator transition SHALL NOT be treated as proof of physical vehicle ACC behavior.

#### Scenario: An input attempts to expand target authority

- **WHEN** a request adds a command field, arbitrary package removal, shell text, invalid coordinates or a physical serial
- **THEN** the backend rejects it before executing the requested action

# Gate: npm run test:rust -- commands::emulator_check::tests::request_rejects_shell_overrides_and_unbounded_ui_inputs -- --exact

Gate contract: Maps Requirement `Emulator acceptance uses closed backend actions`; Scenario `An input attempts to expand target authority`. Preconditions: closed request deserialization and validation receive shell overrides and out-of-range values. Observable result: all supplied authority expansions are rejected. Evidence boundary: host validation; QEMU, UID and Enforcing probes remain emulator evidence.

# Gate: npm run test:rust -- commands::emulator_check::tests::every_action_uses_closed_arguments_and_requires_an_emulator -- --exact

Gate contract: Maps Requirement `Emulator acceptance uses closed backend actions`; Scenario `An input attempts to expand target authority`. Preconditions: canonical and invalid serials plus declared UI actions are supplied. Observable result: only canonical even emulator ports pass and UI actions resolve to fixed arguments. Evidence boundary: host operation construction; physical devices are not exercised.

### Requirement: Generated UI observation scripts use bounded stdin

API28 snapshots and closed gestures SHALL transfer their complete backend-generated script through stdin to fixed `adb shell -T sh -s` argv. Script input SHALL be limited to128KiB and retain helper provenance, root/QEMU/Enforcing checks, fresh owner and target fingerprints, private staging and cleanup. Helper children SHALL receive null stdin so they cannot consume script bytes. The executable and fixed argv SHALL remain below the32767-character Windows transport bound. No caller-supplied script or transport selector SHALL be admitted. Other ADB operations SHALL retain their existing transports. The existing operation deadline SHALL cover blocked writes; cancellation and premature stdin closure SHALL close or abort the writer, terminate and reap the child when needed, and retain bounded stdout/stderr drainage and device supervision.

#### Scenario: A normal launcher gesture and maximum selector values fit transport

- **WHEN** the retained launcher all-apps tap or a closed request with maximum admitted selector fields is generated
- **THEN** its complete script fits the separate stdin bound and the same constant argv remains below the Windows bound without truncating any fingerprint

# Gate: npm run test:rust -- commands::emulator_check::tests::retained_launcher_gesture_and_maximum_selectors_use_bounded_stdin -- --exact

Gate contract: Maps: Requirement `Generated UI observation scripts use bounded stdin`; Scenario `A normal launcher gesture and maximum selector values fit transport`. Preconditions: The real embedded helper and retained launcher request plus maximum-length legal selectors are used. Observable result: Validation and generation preserve complete input within128KiB. Evidence boundary: Host generation; actual Android execution requires the packaged emulator cycle.

# Gate: npm run test:rust -- commands::adb::tests::observation_argv_is_constant_and_below_windows_bound -- --exact

Gate contract: Maps: Requirement `Generated UI observation scripts use bounded stdin`; Scenario `A normal launcher gesture and maximum selector values fit transport`. Preconditions: A validated emulator serial enters the production argv constructor. Observable result: Only the fixed shell stdin argv is returned below32767 including conservative reserve. Evidence boundary: Host argv construction; this is not Windows runtime evidence.

#### Scenario: Script input finishes or is interrupted

- **WHEN** a real child consumes stdin to EOF, closes its input early, blocks its input beyond the original deadline, or its caller is cancelled
- **THEN** complete successful bytes and separate output are preserved, while incomplete input fails and interrupted owned children are reaped

# Gate: npm run test:rust -- commands::adb::tests::observation_stdin_preserves_bytes_closes_eof_and_drains_both_outputs -- --exact

Gate contract: Maps: Requirement `Generated UI observation scripts use bounded stdin`; Scenario `Script input finishes or is interrupted`. Preconditions: Real host children read the maximum bounded input and execute a shell script from stdin. Observable result: Exact bytes, EOF and separate stdout/stderr are retained. Evidence boundary: Host process lifecycle; Android shell execution remains runtime evidence.

# Gate: npm run test:rust -- commands::adb::tests::observation_stdin_rejects_oversize_and_early_close_without_hanging -- --exact

Gate contract: Maps: Requirement `Generated UI observation scripts use bounded stdin`; Scenario `Script input finishes or is interrupted`. Preconditions: Oversized input and a real child closing stdin are supplied. Observable result: Input is rejected without a hang or successful partial delivery. Evidence boundary: Host input supervision.

# Gate: npm run test:rust -- commands::adb::tests::observation_blocked_stdin_deadline_and_cancellation_reap_owned_child -- --exact

Gate contract: Maps: Requirement `Generated UI observation scripts use bounded stdin`; Scenario `Script input finishes or is interrupted`. Preconditions: A real child publishes its PID and does not read a pipe-filling input. Observable result: Original deadline or caller cancellation aborts input and the published PID is no longer live after reaping. Evidence boundary: Host process lifecycle; Windows descendant Job Object coverage is not claimed.

### Requirement: Binary capture and product upload preserve distinct transports

The installer SHALL retain each complete fixed script across the device-shell reparse for shell-based uploads and SHALL preserve raw argv for exec-out capture. A transport exit code alone SHALL NOT establish a complete UI or diagnostic body.

#### Scenario: Both transports contain shell metacharacters

- **WHEN** a product stream script or exec-out diagnostic script contains spaces and shell metacharacters
- **THEN** shell transport reconstructs exactly the original script and exec-out receives original argv without extra quoting

# Gate: npm run test:rust -- commands::adb::tests::product_stream_preserves_the_complete_script_through_adb_shell_joining -- --exact

Gate contract: Maps Requirement `Binary capture and product upload preserve distinct transports`; Scenario `Both transports contain shell metacharacters`. Preconditions: the real stream builder and a host shell parser model adb shell joining. Observable result: the parsed argument is byte-identical to the fixed script. Evidence boundary: host shell parsing; signed target staging remains emulator evidence.

# Gate: npm run test:rust -- commands::adb::tests::exec_out_preserves_its_script_argument_without_shell_double_quoting -- --exact

Gate contract: Maps Requirement `Binary capture and product upload preserve distinct transports`; Scenario `Both transports contain shell metacharacters`. Preconditions: the real inspect operation uses exec-out. Observable result: argv remains unchanged apart from the validated serial prefix. Evidence boundary: host argv construction; complete body attestation remains emulator evidence.

### Requirement: Settings uninstall observation does not admit a host uninstall

The argument-free emulator action `observe-settings-uninstall` SHALL capture validated committed pristine policy metadata and the fixed stock-CIL inventory before emitting its armed marker. It SHALL hold no device writer lease while awaiting the OEM Settings button. It SHALL wait for a different completed boot and validate the same normal nine-check absence proof under Enforcing. It SHALL NOT request uninstall, accept a supplied proof or device path, change SELinux mode, modify stock su rights or invoke emergency recovery. Direct device-argv construction for this coordinator-only action SHALL be rejected.

#### Scenario: The observer receives an old boot or supplied evidence

- **WHEN** the caller supplies proof or path fields, or the absence observation belongs to the pre-removal boot
- **THEN** the action fails without accepting removal

# Gate: npm run test:rust -- commands::emulator_check::tests::settings_observer_rejects_supplied_proof_and_requires_a_new_boot -- --exact

Gate contract: Maps Requirement `Settings uninstall observation does not admit a host uninstall`; Scenario `The observer receives an old boot or supplied evidence`. Preconditions: strict request parsing, coordinator-only argv guard and fixed canonical absence fixture. Observable result: supplied evidence and direct argv fail, old boot fails and a complete new-boot receipt succeeds. Evidence boundary: Host validation; armed-before-button target teardown requires emulator evidence.

### Requirement: Mandatory boot observation is independent of optional diagnostics

The argument-free `boot-observation` action SHALL read only the fixed boot-completed property, kernel boot UUID, Enforcing state and current durable operation. The capture SHALL have a 20-second device-command deadline and a 16640-byte output limit; a present operation SHALL pass the existing canonical operation parser with its 16384-byte limit, strict fields and identity/digest/lifecycle validation. The fixed boot-completed property SHALL preserve its raw empty, `0` or `1` value; empty and `0` SHALL NOT attest completion. Missing mandatory fields, other boot-completed values, malformed or oversized operation data and command failures SHALL fail closed. Only this action SHALL use a read-only QEMU and existing UID-zero guard without requiring Enforcing before capture. Identity and root guard failures SHALL report distinct fixed diagnostic stages without private device bytes. The body SHALL preserve the actual enforcement mode. A canonical Permissive observation SHALL remain pending in the product consumer and SHALL NOT satisfy successful boot evidence. All other action guards SHALL remain unchanged. This action SHALL NOT invoke optional service, process-stack or binder forensics, provision root, accept supplied boot identity or expand stock su rights. Full Inspect SHALL remain available for diagnostics and process authority consumers; the closed resident-status observation supplies bounded status bytes for product-owned authority validation.

#### Scenario: Bootstrap temporarily reports Permissive

- **WHEN** the fixed observation runs on QEMU with existing UID zero during a legitimate Permissive bootstrap
- **THEN** it preserves the real Permissive body without provisioning root or changing enforcement, and the product consumer retains pending status

#### Scenario: The observation lacks emulator identity or existing root

- **WHEN** QEMU identity is absent or the connected UID is not zero
- **THEN** the action rejects capture before reading mandatory evidence and reports the fixed identity or root stage

# Gate: npm run test:rust -- commands::emulator_check::tests::boot_observation_reads_real_enforcement_only_on_an_existing_root_emulator -- --exact

Gate contract: Maps Requirement `Mandatory boot observation is independent of optional diagnostics`; Scenarios `Bootstrap temporarily reports Permissive` and `The observation lacks emulator identity or existing root`. Preconditions: The exact closed request argv executes through a host shell with fixed Android command stubs for QEMU, UID and enforcement. Observable result: Enforcing and Permissive bodies preserve their actual modes; non-QEMU and non-root fail before body capture with distinct fixed stages. Evidence boundary: Host shell and schema validation; the existing product parser owns pending status, and real Android boot acceptance still requires the full independent runtime capture.

#### Scenario: A caller substitutes mandatory evidence or an invalid operation

- **WHEN** the caller supplies extra fields or the bounded body lacks a valid boot UUID, Enforcing or canonical operation
- **THEN** the closed request or mandatory body is rejected

#### Scenario: Android has not set its boot-completed property

- **WHEN** the fixed property is empty and the mandatory UUID, mode and durable operation are valid
- **THEN** the bounded capture preserves the raw empty value without claiming completed boot evidence

# Gate: npm run test:rust -- commands::emulator_check::tests::boot_observation_is_closed_bounded_and_validates_mandatory_durable_state -- --exact

Gate contract: Maps: Requirement `Mandatory boot observation is independent of optional diagnostics`; Scenario `A caller substitutes mandatory evidence or an invalid operation`. Preconditions: Production request parser, argv builder, deadlines and body validator receive valid and malformed host fixtures. Observable result: Fixed mandatory argv, deadline and output validation accept the canonical fixture and reject supplied authority and malformed mandatory data. Evidence boundary: Host construction and parsing only; actual Android reads require a packaged runtime cycle.

# Gate: npm run test:rust -- commands::emulator_check::tests::boot_observation_preserves_unset_completion_without_accepting_malformed_state -- --exact

Gate contract: Maps: Requirement `Mandatory boot observation is independent of optional diagnostics`; Scenarios `Android has not set its boot-completed property` and `A caller substitutes mandatory evidence or an invalid operation`. Preconditions: The production body validator receives an empty boot-completed property with valid UUID and canonical durable operation, plus malformed variants. Observable result: The raw empty value is accepted while invalid values, duplicate fields, truncated envelope, Disabled mode and duplicate or unknown operation fields are rejected. Evidence boundary: Host body validation; completion admission remains a product consumer decision and actual early Android reads require a packaged cycle.
### Requirement: UI snapshot failures retain bounded producer evidence

UI snapshots SHALL retain fixed producer stage, producer exit status, XML file type and byte count, and bounded sanitized helper or legacy UiAutomator diagnostic output, including a successful legacy dump without XML. Invalid UTF-8, incomplete envelopes and binary overflow SHALL fail closed with bounded byte and SHA-256 metadata through existing error or DEBUG reporting. Diagnostic output SHALL NOT expose XML hierarchy content. Snapshot SHALL use only fixed `shell -T sh -c` arguments through canonical shell quoting, preserving separate stderr and remote exit status. Successful capture SHALL require the exact producer terminal metadata on separate host stderr with matching XML byte count; legacy merged-stream fallback SHALL fail closed. Complete UTF-8 XML with the existing canonical envelope SHALL retain its exact body and successful receipt schema. Capture authority, deadline and byte limits SHALL remain unchanged; diagnostics SHALL NOT repeat UI mutations. The exact exit-zero null-root failure with missing XML MAY trigger one additional read-only acquisition only for the observed focused Settings MainActivity window, with unchanged boot UUID, window identity and Settings PID/starttime verified before the first attempt, after failure and after recovery. Each check SHALL require emulator identity, existing uid0 and actual Enforcing. Unknown context, identity drift, any other failure and a second failure SHALL fail closed within the existing total timeout, retaining both attempt diagnostics.

#### Scenario: UiAutomator produces no usable hierarchy

- **WHEN** the fixed producer encounters idle, null-root, exit-zero without XML, incomplete UTF-8 or oversized output fixtures
- **THEN** capture fails with bounded diagnostic evidence while complete XML retains its exact bytes

# Gate: npm run test:rust -- commands::emulator_check::tests::snapshot_producer_retains_bounded_failure_evidence -- --exact

Gate contract: Maps: Requirement `UI snapshot failures retain bounded producer evidence`; Scenario `UiAutomator produces no usable hierarchy`. Preconditions: The actual fixed producer executes with private host fixture tools and the production snapshot validator. Observable result: Idle, null-root, missing XML and partial UTF-8 failures preserve status and metadata; complete XML is unchanged and hierarchy text is excluded from diagnostics; merged legacy output is rejected. Evidence boundary: Host producer and validation; Android failure causes remain runtime evidence.

# Gate: npm run test:rust -- commands::adb::tests::snapshot_binary_overflow_retains_metadata -- --exact

Gate contract: Maps: Requirement `UI snapshot failures retain bounded producer evidence`; Scenario `UiAutomator produces no usable hierarchy`. Preconditions: The production binary reader receives oversized snapshot fixture bytes. Observable result: Overflow fails closed with bounded byte/hash metadata without hierarchy content. Evidence boundary: Host bounded reader; no Android capture is performed.

# Gate: npm run test:rust -- commands::adb::tests::snapshot_shell_transport_preserves_fixed_script_and_separated_streams -- --exact

Gate contract: Maps: Requirement `UI snapshot failures retain bounded producer evidence`; Scenario `UiAutomator produces no usable hierarchy`. Preconditions: The production binary argv builder supplies the fixed snapshot to a host shell reparse and actual supervised process. Observable result: Only fixed shell flags are present, the script is byte-identical after reparse, stdout and stderr remain separate and process exit status is retained. Evidence boundary: Host shell and process supervision; Android shell_v2 availability is checked by separate producer stderr admission at runtime.

### Requirement: Stock vehicle settings launch is closed

The `open-vehicle-settings` action SHALL accept no arguments and SHALL invoke only `shell am start -n com.qinggan.app.vehiclesetting/.CarSettingActivity` through packaged ADB under the existing emulator identity, Enforcing and exclusive writer guards. It SHALL NOT accept caller-supplied components, intents, commands or ADB arguments.

#### Scenario: Launch stock vehicle settings

- **WHEN** the zero-argument action is requested for an attested emulator
- **THEN** the backend constructs the fixed stock activity launch and rejects additional fields

# Gate: npm run test:rust -- commands::emulator_check::tests::vehicle_settings_launch_is_fixed_and_rejects_caller_arguments -- --exact

Gate contract: Maps Requirement `Stock vehicle settings launch is closed`; Scenario `Launch stock vehicle settings`. Preconditions: fixed launch request and requests with caller-supplied extra fields. Observable result: exact fixed argv and rejected authority expansion. Evidence boundary: host deserialization and argv construction; stock UI launch requires separate emulator runtime evidence.

### Requirement: Settings null-root recovery is bounded and identity guarded

The retained fixed legacy snapshot producer SHALL perform at most one additional acquisition for the exact observed null-root line with dump exit zero and missing XML. Recovery SHALL require the same observed Settings MainActivity window and its owning Settings process PID and starttime, boot UUID, existing uid0, emulator identity and Enforcing before acquisition, after failure and after successful recovery. Unknown or changed context, a second failure or invalid XML SHALL fail closed. Successful recovery SHALL retain source-owned first-failure and final-attempt metadata plus unchanged-context assertions on CLI stderr independently of the log level. Attempt evidence SHALL remain bounded on stderr; only validated final XML SHALL be admitted as snapshot stdout. No UI mutation SHALL be repeated.

#### Scenario: Recover only the unchanged observed Settings window

- **WHEN** exact null-root occurs with fully attested unchanged Settings context
- **THEN** exactly one additional acquisition is permitted and both attempts retain diagnostic evidence
- **AND** other failures, repeat failure and boot, process, focus or enforcing drift fail closed

# Gate: npm run test:rust -- commands::emulator_check::tests::snapshot_settings_null_root_recovery_is_identity_guarded -- --exact

Gate contract: Maps: Requirement `Settings null-root recovery is bounded and identity guarded`; Scenario `Recover only the unchanged observed Settings window`. Preconditions: Actual fixed producer with controlled host tools and process stat containing spaces and parentheses in comm. Observable result: One eligible recovery with public receipt and bounded CLI stderr proving first-failure and unchanged-context retention independently of DEBUG logging, preserved attempts, no mutation, and failure for repeated null-root, invalid XML, tool failures and identity drift. Evidence boundary: Host shell and snapshot validator; Android execution remains separate runtime evidence.

### Requirement: Stock navigation launch is closed

The `open-navigation` action SHALL accept no arguments and SHALL invoke only `shell am start -n com.pateonavi.naviapp/com.pateo.lightnavi.activity.NaviAutoActivity` through packaged ADB under the existing emulator identity, Enforcing and exclusive writer guards. It SHALL NOT accept caller-supplied components, intents, commands or ADB arguments.

#### Scenario: Launch stock navigation

- **WHEN** the zero-argument action is requested for an attested emulator
- **THEN** the backend constructs the fixed stock activity launch and rejects additional fields

# Gate: npm run test:rust -- commands::emulator_check::tests::navigation_launch_is_fixed_and_rejects_caller_arguments -- --exact

Gate contract: Maps Requirement `Stock navigation launch is closed`; Scenario `Launch stock navigation`. Preconditions: fixed launch request and requests with caller-supplied extra fields. Observable result: exact fixed argv and rejected authority expansion. Evidence boundary: host deserialization and argv construction; stock UI launch requires separate emulator runtime evidence.

### Requirement: Multiwindow observation is an embedded closed compile input

On observed SDK28, the zero-argument Snapshot action SHALL launch only the maintained embedded observation helper through the installed system UiAutomator framework and fixed app_process entrypoint. Its generated DEX JAR SHALL contain only the declared first-party classes, excluding compile-only wrapper declarations. Canonical preparation SHALL verify pinned platform34-extension7-revision3 and D8 inputs, audit Android method references against API28 availability, record actual JDK17 executable hashes and version, and produce identical bytes in two clean builds. Cargo SHALL reject missing, stale, oversized, symlinked or digest-mismatched helper inputs instead of substituting an empty payload. The helper SHALL remain part of the installer executable and SHALL NOT introduce an APK, service, unsigned package resource, hidden-API exemption or permission repair.

#### Scenario: Prepare and admit the real helper

- **WHEN** explicit JDK17 and pinned SDK compiler inputs are available
- **THEN** preparation emits a reproducible bounded JAR and provenance with no declaration-stub class definition
- **AND** missing or mismatched inputs and unsafe paths fail closed

# Gate: npm run test:observation

Gate contract: Maps Requirement `Multiwindow observation is an embedded closed compile input`; Scenario `Prepare and admit the real helper`. Preconditions: Explicit JAVA_HOME and ANDROID_SDK_ROOT reference the actual compiler inputs. Observable result: Clean builds are byte-identical, DEX definitions exclude the wrapper and host fixture emitter, post-28 Android references and symlink inputs are rejected, and the production UTF-8 serializer reproduces the maintained synthetic fixture. Evidence boundary: Real host compilation and serialization; no Android capture or linkage is implied.

#### Scenario: Another SDK retains its existing basic observation

- **WHEN** the closed canonical SDK observation reports a value other than 28
- **THEN** Snapshot selects the exact retained legacy producer without claiming API28 window provenance
- **AND** an SDK28 helper failure never triggers legacy downgrade

# Gate: npm run test:rust -- commands::emulator_check::tests::snapshot_routes_observed_sdk28_and_30_to_multiwindow_without_downgrade -- --exact

Gate contract: Maps Requirement `Multiwindow observation is an embedded closed compile input`; Scenario `Another SDK retains its existing basic observation`. Preconditions: Production routing receives canonical SDK28 and SDK30 observations plus malformed values. Observable result: Only SDK28 selects the helper, SDK30 retains the exact legacy argv, and supplied or malformed SDK evidence is rejected. Evidence boundary: Host routing; both target runtimes require independent packaged CLI evidence.

### Requirement: Snapshot preserves window provenance within one bounded observation

On observed SDK28, Snapshot SHALL produce canonical UTF-8 `voboost-ui-windows-v1` XML within the unchanged JSON receipt. The explicit default-display scope basis SHALL be `aosp28-default-window-observer`; display ID zero SHALL describe that scope rather than a per-window API value. Each real window SHALL retain unique capture-local ID, AccessibilityWindowInfo type, signed 32-bit layer, focus, active state, bounds, title, root availability and actual root package. AOSP9 unclassified type -1 SHALL remain an observed window with its actual roots and nodes; supported classified types SHALL remain 1 through 5. Unclassified type SHALL NOT establish target authority. Unsupported types SHALL fail with bounded actual numeric ID, type and layer diagnostics without titles, packages or user text. Each real descendant node SHALL retain its own package and window ID. Null roots SHALL produce unavailable window metadata without synthetic nodes. Capture SHALL reject changed before/after window metadata, duplicate IDs, node-window disagreement and configured window, node, depth, byte or time bounds. The helper SHALL perform no UI action. The coordinator SHALL retain existing QEMU, UID-zero and Enforcing guards, private exclusive files, fixed arguments, separate stderr admission, owned-child identity and reap, and closed cleanup. Runtime linkage or platform incompatibility SHALL fail closed without legacy downgrade.


The helper SHALL first attempt active-root initialization before enabling interactive-window observation. If that bounded initial probe remains unavailable, it MAY activate the same required public observation flags once within the original helper deadline. Both paths SHALL obtain and recycle one real active-root node with a nonnegative window ID before reading window inventories. A missing, invalid or failed root prerequisite SHALL prevent window reads and publication. Only its ID MAY distinguish an active root outside the default-display inventory. This preparatory node SHALL NOT be serialized or used as window/package authority, complete visibility or application liveness; the full initial/terminal inventory and node checks remain mandatory.

Initial acquisition SHALL require an actual active or input-focused window with an available root, or an available default-display application root when the verified active-root ID lies outside the returned default-display inventory. The latter witness SHALL NOT alter the observed active or focus fields or authorize input. Empty inventories and inventories without either witness SHALL be recycled and reacquired only within the unchanged helper deadline. Terminal acquisition SHALL require the same scoped witness immediately without retry. This conservative readiness witness SHALL NOT imply application liveness, complete platform visibility, package or window-type authority; all observed windows, including unclassified windows, SHALL remain in an admitted inventory. Invalid inventories SHALL fail immediately.

After repeated initial reads without an active or input-focused root, the helper MAY refresh its own interactive-window subscription at most once within the original deadline. It SHALL restore all intrinsic flags and capabilities, require a fresh complete inventory and retain every existing metadata and publication check. Missing or changed service identity SHALL fail. It SHALL NOT refresh terminal acquisition, extend the deadline, synthesize windows, inject input or change external service configuration.

A descendant MAY be acquired through the public cached/prefetched child API. The helper SHALL traverse the complete inventory twice within the same absolute capture deadline, clearing its process-wide accessibility node and window cache through the exact AOSP28 `AccessibilityInteractionClient.getInstance().clearCache()` API before reacquiring the second inventory. Failure to clear the cache SHALL reject capture. The complete serialized bytes of both passes and retained ordered source identities of every node SHALL agree, using node identity equality and matching window IDs. Equal scalar fields or child counts SHALL NOT substitute for ordered membership validation. Each pass retains the full independent node, depth and byte bounds. Every retained clone and temporary child SHALL be recycled on success and failure. Detachment, changed identity or any changed serialized value SHALL reject the entire unpublished snapshot. This sequential validation SHALL NOT claim an atomic whole-screen frame. A selected gesture target SHALL receive a live refresh and repeat every target predicate before input; cached matching alone SHALL NOT authorize input. All initial/terminal window and root checks remain mandatory.

The closed `anr-server-stack` request SHALL accept no target, PID, path or command parameters. It SHALL use the existing guarded observation child and private workspace to capture only fixed Launcher client then `com.pateonavi.naviapp` server, retaining `anr-client` and `anr-server` in distinct exclusive mode0600 trace files. Exact NUL argv0, PID, starttime and boot SHALL be checked before signaling and after each capture, with explicit uptime intervals. Separate pair-identity SHALL bracket both sequential captures and record `simultaneous=false`, without claiming an atomic or simultaneous pair. Missing/restarted processes SHALL remain unavailable-or-changed. Per-process Java/native/SIGQUIT deadlines SHALL be 2/1/1 seconds within the existing 15-second watchdog; historical content SHALL be bounded to 1536KiB, each live trace to 512KiB and total output to 6MiB. Boot SHALL remain checked through archival and publication. Denied capture, native-only output and changed identity SHALL remain explicit diagnostic outcomes rather than successful managed-stack evidence. The helper SHALL NOT connect UiAutomation for this mode, add SU or SELinux grants, or authorize arbitrary platform API calls. Existing writer exclusion, Enforcing, provenance, file and child-reaping guards remain mandatory.

Observation SHALL preserve intrinsic service flags and add only the required public observation bits without changing capabilities. The private output SHALL be exclusively created without following links, fully written, fsynced and closed before helper success; publication SHALL NOT require hard links. Failed writes SHALL remove only their owned incomplete output. The parent SHALL admit bytes only after helper exit zero and its existing guards, cache and file checks; recycle or disconnect failure SHALL suppress output acceptance. Pre-existing regular files and symlinks SHALL remain untouched.

#### Scenario: Root connection precedes the window subscription

- **WHEN** application accessibility connections are initially unavailable and become available during the initial bounded probe after the UiAutomation connection
- **THEN** the helper waits for a real active-root node and recycles it before enabling interactive-window flags, preserving the original deadline, intrinsic flags and capabilities
- **AND** permanent absence, a negative root window ID or an API error prevents window observation and output; a successful prerequisite still requires the complete independently checked inventory

#### Scenario: Await initial foreground-root readiness

- **WHEN** an initial empty or inactive-only inventory precedes an inventory containing an actual focused or active window with an available root
- **THEN** capture waits only within its original deadline and preserves every observed window in the ready inventory
- **AND** a never-ready inventory reaches the deadline and a terminal partial inventory fails without retry or publication

#### Scenario: Active root requires the observation flags

- **WHEN** active-root initialization remains unavailable until the required public window-observation flags are activated
- **THEN** the helper activates those flags once after the bounded probe, obtains and recycles a real root, and reads the complete window inventory within the unchanged deadline
- **AND** intrinsic flags and capabilities remain unchanged and no window or root is synthesized

#### Scenario: Another display owns the active root

- **WHEN** a verified active-root ID is outside the API28 default-display window inventory and that inventory contains an available application root
- **THEN** the helper captures the actual default-display inventory without promoting any active or focus field
- **AND** an inventory containing only unclassified roots still fails readiness

#### Scenario: Refresh only the initial unready observer subscription

- **WHEN** initial window reads remain empty or contain no active or input-focused root and the helper has a valid interactive-window subscription
- **THEN** it refreshes only that subscription once with the same flags and capabilities and accepts only a fresh fully checked inventory within the original deadline
- **AND** persistent emptiness, invalid inventory, changed service or a missing terminal window remains a failure without another refresh or publication

#### Scenario: Paired ANR capture observes changed process authority

- **WHEN** either fixed process has foreign target identity, reused PID or a changed boot
- **THEN** capture rejects that authority without claiming an atomic stack pair


# Gate: node --test --test-name-pattern='^helper reports bounded actual errno and preserves foreign files before ownership$' observation/build.test.ts

Gate contract: Maps Requirement `Snapshot preserves window provenance within one bounded observation`; Scenarios `Await initial foreground-root readiness`, `Refresh only the initial unready observer subscription`, `Root connection precedes the window subscription`, `Active root requires the observation flags`, `Another display owns the active root`. Preconditions: Actual production Main window acquisition executes against controlled host Android boundary with empty, inactive-only, ready, never-ready and terminal-partial inventories. Observable result: Actual initialization waits for and recycles an active root before requesting windows, recovers when root availability requires its existing observation flags, rejects missing/invalid/API-failed prerequisites without window reads, and preserves flags and capabilities. A foreign-display active root permits only an actual default-display application witness with unchanged focus metadata; unclassified-only terminal inventory remains rejected. Initial readiness retries within unchanged deadline, all ready windows retain actual type and layer, every acquired reference is recycled, invalid inventories fail immediately and terminal partial acquisition cannot reach publication. An initially empty or inactive-only observer recovers after exactly one subscription refresh preserving flags; persistent emptiness stays bounded and terminal acquisition cannot refresh. Evidence boundary: Host execution of actual acquisition; Android readiness and application liveness remain runtime evidence.

#### Scenario: Publish without hard-link authority

- **WHEN** the private directory supports exclusive regular-file output but hard-link creation is denied
- **THEN** the actual writer completes without calling link and preserves intrinsic service flags
- **AND** failed or partial child output is never accepted and foreign output remains unchanged

# Gate: npm run test:observation

Gate contract: Maps Requirement `Snapshot preserves window provenance within one bounded observation`; Scenario `Publish without hard-link authority`. Preconditions: Production Java writer with controlled Android Os boundary, real host files and a link implementation denying errno 13; production parent shell with a failed child leaving partial output. Observable result: Complete exact writer bytes without link calls, preserved existing and symlink files, cleaned owned incomplete output, unchanged intrinsic service flags and capabilities, and zero accepted parent stdout on child failure. Evidence boundary: Host filesystem and controlled Android APIs; Android publication acceptance remains a separate runtime gate.

#### Scenario: Observe distinct windows without inventing owners

- **WHEN** editor, input method, navbar and launcher appear in distinct interactive windows
- **THEN** their actual roots retain separate window metadata and node provenance in one accepted capture interval
- **AND** an unavailable root remains unavailable rather than becoming a synthetic node

# Gate: npm run test:rust -- commands::emulator_check::tests::window_snapshot_embeds_only_fixed_verified_inputs -- --exact

Gate contract: Maps Requirement `Snapshot preserves window provenance within one bounded observation`; Scenario `Observe distinct windows without inventing owners`. Preconditions: Production command construction and host serializer fixture. Observable result: Embedded size and digest and fixed command entrypoint are retained, all transport arguments remain closed, new XML requires separate helper terminal evidence and preserves the unchanged receipt. Evidence boundary: Host admission and serialization; actual multiwindow accessibility ownership and metadata stability require Android runtime acceptance.

# Unverified: Android9 multiwindow linkage and cancellation

The installed Java-public hidden UiAutomationShellWrapper ABI, effective OEM default-display semantics, real node metadata stability, explicit disconnect and service teardown after forced process death, and absence of ART cache leaks require root-operated packaged CLI evidence on the selected SDK28 emulator. Fixed no-dex-compilation, no-image-compilation and no-relocation options are retained. Cycle72 startup rejected the optional interpreter flag because AndroidRuntime appends property-derived JIT options after command-line options. The launcher therefore retains the platform JIT default without changing properties or supplying a profile path. AOSP9 profile saving requires an existing nonempty profile filename; the helper does not register app profiling. Successful host checks do not prove accepted Android capture or absence of effective OEM cache writes; those remain packaged runtime gates.

# Gate: node --test --test-name-pattern='^Paired ANR capture rejects target identity changes PID reuse and reboot$' observation/build.test.ts

Gate contract: Maps: Requirement `Snapshot preserves window provenance within one bounded observation`; Scenario `Paired ANR capture observes changed process authority`. Preconditions: The paired-capture candidate is integrated and the actual helper compiles in its owning host harness. Observable result: Cross-target identities, wrong PID/argv, arbitrary targets, PID reuse and reboot fail capture admission. Evidence boundary: Host helper contract only; Rust integration and packaged Android capture remain pending, and sequential observations are not an atomic frame.


### Requirement: Reboot orphan recovery preserves ownership boundaries

Snapshot SHALL scan at most 32 fixed private-directory candidates before reserving its own capture directory. Recovery SHALL require a root-owned private directory, canonical root-owned regular marker with fixed kind, schema, directory name and a validated different boot UUID, and the complete fixed regular-file inventory without symlinks or additional entries. Recovery SHALL preserve every current-boot directory. Unmarked, malformed, foreign, linked or unexpected state SHALL fail visibly without deleting that state. Owned cleanup SHALL validate the complete inventory and remove the marker last; it SHALL NOT use recursive deletion or global ART-cache cleanup.

#### Scenario: A marked capture survived a previous boot

- **WHEN** a valid marker identifies an old boot and only fixed root-owned regular files remain
- **THEN** the closed Snapshot recovery removes only that old owned directory
- **AND** current-boot, unmarked, foreign and unexpected entries remain preserved

# Gate: npm run test:observation

Gate contract: Maps Requirement `Reboot orphan recovery preserves ownership boundaries`; Scenario `A marked capture survived a previous boot`. Preconditions: The production shell executes with private host Android-command fixtures, canonical old and current boot markers, extra or absent markers, symlink output and foreign ownership. Observable result: Only complete old-boot inventories are removed; unsafe state remains intact and capture fails. Cancellation reaps the tracked child within the host test bound; the shell deadline rejects an owned child that ignores TERM. Evidence boundary: Real host shell lifecycle and simulated Android metadata, not an Android reboot or real UiAutomation service teardown.

# Unverified: Reboot during marker creation or final directory removal

A guest reboot can interrupt the small interval between directory reservation and marker publication, or between final marker unlink and rmdir. Such unmarked directories are intentionally preserved and reported as unsupported orphan state; the current implementation cannot authenticate their origin automatically. A root-operated packaged CLI reboot-leak observation and explicit reviewed cleanup policy are still required before a pristine-state claim. Host cancellation tests do not establish cleanup across guest reboot or sudden process death.

### Requirement: Rejected boot observations expose bounded content-free diagnostics

The existing BootObservation validator SHALL keep its exact accepted completion, UUID, enforcement and operation contract. A rejected UTF-8 body SHALL emit only one bounded ASCII diagnostic line describing body and first-line byte lengths, expected prefix presence, newline presence and control/non-ASCII byte counts in at most the first 64 bytes. It SHALL NOT disclose observed content, identifiers or operation data, accept malformed state, retry a mutation or change successful receipts. A diagnostic write failure SHALL remain a failure.

#### Scenario: A malformed boot response is rejected

- **WHEN** the existing validator rejects a boot body
- **THEN** its original error is retained with at most 512 bytes of deterministic content-free metadata, while valid responses produce no rejection diagnostic

# Gate: npm run test:rust -- commands::emulator_check::tests::boot_rejection_diagnostic_is_bounded_content_free_and_fail_closed -- --exact

Gate contract: Maps Requirement `Rejected boot observations expose bounded content-free diagnostics`; Scenario `A malformed boot response is rejected`. Preconditions: Production validator and diagnostic wrapper execute in maintained Rust host tests. Observable result: Valid states remain accepted silently; invalid completion, UUID, enforcement and operation remain rejected, sentinel content never appears, a multibyte sample boundary cannot panic, empty response metadata is exact and failed diagnostic output cannot succeed. Evidence boundary: Host diagnostics and validation only; the cause of the historical malformed Android response and all intermediate boot acceptance require a fresh packaged runtime run.

### Requirement: Boot observation preserves remote guard failures

BootObservation SHALL use non-PTY shell-v2 transport through the existing closed binary runner, preserving separate stdout/stderr and remote exit status. Exact remote exit 73 with empty stdout and exactly the source-owned root-guard stderr SHALL emit a bounded fixed guard-root diagnostic and remain a failed command without a success receipt. The installer SHALL NOT retry, provision root or fabricate boot state. Identity failures, malformed observations and nonmatching failures SHALL remain terminal; existing closed-transport diagnostics SHALL remain available.

#### Scenario: Root guard rejects an observation

- **WHEN** the fixed observation script reports exact root-guard rejection with remote exit 73 and no stdout
- **THEN** the installer exposes only its fixed guard-root reason and returns failure without a JSON receipt
- **AND** foreign stderr, CRLF, contaminated stdout and other exit codes cannot acquire that reason

# Gate: npm run test:rust -- commands::emulator_check::tests::boot_observation_result_keeps_exact_root_rejection_terminal_and_bounded -- --exact

Gate contract: Maps Requirement `Boot observation preserves remote guard failures`; Scenario `Root guard rejects an observation`. Preconditions: Production result handler and final binary argv construction run in maintained desktop Rust host tests. Observable result: Exact root guard remains a failed observation with bounded diagnostic, identity and nonmatching failures stay terminal, closed transport remains recognizable, the final quoted fixed script survives shell joining, separate stderr/exit73 are retained and output overflow rejects. Evidence boundary: Host transport fixtures and result handling only; actual emulator transitions, same-VM ownership and every intermediate boot acceptance require fresh packaged runtime evidence.

### Requirement: Resident status is a closed same-boot observation

The zero-argument `resident-status` action SHALL use the existing non-PTY `shell -T sh -c` binary runner with a 20-second command deadline and 16640-byte stdout limit. It SHALL require QEMU, existing uid0, completed boot and Enforcing, without provisioning root or acquiring a writer lease. It SHALL read only the fixed kernel boot UUID, completion and enforcement properties and `/data/voboost/status.json`, with a nonsymlink root-owned mode 755 parent and a root-owned mode 644 regular nonsymlink single-link status path. Pre-capture and post-capture UUID SHALL be equal canonical lowercase UUIDs, and completion and Enforcing SHALL remain valid. The unchanged JSON receipt SHALL contain `schemaVersion`, `serial` and exact `body`; the body SHALL contain the fixed `bootCompleted=1`, `bootId`, `enforcing=Enforcing`, `bootIdAfter`, `resident-status:` and `/data/voboost/status.json` lines followed by the exact status JSON bytes ending in LF and one section-separating LF. Status SHALL be a complete UTF-8 duplicate-free JSON object of at most 16384 bytes; parsing SHALL preserve native field order and bytes. Product consumers retain status schema, identity, generation, health and injection authority validation. Missing, malformed, truncated or duplicate status, unsafe file metadata, read failure, nonzero exit, stderr contamination, output overflow, timeout and boot or guard drift SHALL fail without a receipt or pending-root mapping. The action SHALL NOT admit caller paths, scripts, commands or optional diagnostics.

#### Scenario: Observe bounded status without expanding authority

- **WHEN** the closed request observes a trusted status file under one completed Enforcing emulator boot
- **THEN** it retains the exact JSON byte order in the unchanged receipt body
- **AND** caller fields, unsafe state, failed reads, malformed status and guard drift are rejected

# Gate: npm run test:rust -- commands::emulator_check::tests::resident_status_request_is_closed -- --exact

Gate contract: Maps Requirement `Resident status is a closed same-boot observation`; Scenario `Observe bounded status without expanding authority`. Preconditions: Production request parser receives the zero-argument action and supplied path, shell, identity, command and output fields. Observable result: Only the closed action passes and resolves to fixed non-PTY shell arguments with read-only writer behavior and required Enforcing. Evidence boundary: Host deserialization and request construction; target execution remains emulator evidence.

# Gate: npm run test:rust -- commands::emulator_check::tests::resident_status_fixed_script_and_result_fail_closed -- --exact

Gate contract: Maps Requirement `Resident status is a closed same-boot observation`; Scenario `Observe bounded status without expanding authority`. Preconditions: The actual fixed script executes with controlled Android-command boundaries, real host files and real root/file symlinks; the production result handler receives captured and malformed envelopes. Observable result: Exact valid body bytes pass while non-QEMU, non-root, pre/post completion or enforcement drift, crossboot, read/stat failure, foreign owner/mode/link count, symlink, missing status, malformed or duplicate JSON, NUL loss, oversized bytes and contaminated results fail; foreign victim bytes remain intact. Evidence boundary: Host shell, filesystem and bounded syntax validation; status authority and freshness admission remain product-owned, and actual Android acceptance requires a packaged runtime cycle.

# Gate: npm run test:rust -- commands::adb::tests::resident_status_transport_is_closed_bounded_and_preserves_failure -- --exact

Gate contract: Maps Requirement `Resident status is a closed same-boot observation`; Scenario `Observe bounded status without expanding authority`. Preconditions: Production final binary argv and bounded process runner execute with a host shell reparsing the exact quoted script. Observable result: The original script survives shell joining, fixed command deadline remains 20 seconds, remote exit 73 remains a failure and overflow or timeout cannot succeed. Evidence boundary: Host argv and subprocess transport; the unchanged product readiness deadline and real emulator acceptance remain separate evidence.

### Requirement: Resident status retains only an authenticated publication inode

Resident capture SHALL independently validate the fixed root parent and single-link regular status path before and after opening it. Both path snapshots SHALL reject symlink, foreign owner, mode or link-count violations. Before reading, the opened descriptor device, inode, size, root owner and mode 644 SHALL match either trusted path snapshot exactly. Atomic publication MAY unlink that authenticated retained inode; its link count SHALL remain zero or one, while type, device, inode, size, owner and mode remain unchanged. Two bounded reads of the retained inode SHALL agree byte-for-byte. An unbound descriptor matching neither trusted snapshot, additional hard links or metadata/content drift SHALL fail. Retaining an old publication SHALL NOT establish current product generation, health or freshness; those remain product-owned validation with a fresh final CLI confirmation.

#### Scenario: Atomic publication replaces the captured status

- **WHEN** trusted native-style atomic publication replaces the status before opening or after retaining the descriptor
- **THEN** the descriptor binds to the fully trusted post-open or pre-open path snapshot, respectively, and returns only its intact bytes even if its link count becomes zero
- **AND** foreign, wrong-mode or symlink path snapshots, a descriptor matching neither snapshot, added hard links and in-place content changes fail

# Gate: npm run test:rust -- commands::emulator_check::tests::resident_status_retains_only_the_trusted_inode_across_atomic_publication -- --exact

Gate contract: Maps Requirement `Resident status retains only an authenticated publication inode`; Scenario `Atomic publication replaces the captured status`. Preconditions: The actual fixed script retains a real host descriptor while a controlled producer performs real rename, chmod, hard-link or in-place-write operations; Android stat format, root ownership and proc-fd access semantics are translated while inode metadata and bytes come from the real retained descriptor. Observable result: Real native-style publication before opening admits only the trusted post-open inode, and publication after retention admits only the trusted pre-open inode and exact old bytes; foreign-owner, wrong-mode and symlink paths, real A-to-B-to-C unbound descriptor, added hard links and in-place content drift fail. Evidence boundary: Real host inode and publication concurrency with controlled Android-command boundaries; this is not evidence of an observed Android failure or actual runtime acceptance.


### Requirement: Inspect preserves HOME resolution evidence and fixed ART identities

The existing argument-free Inspect action SHALL capture only preferred and persistent-preferred sections from the regular nonsymlink user-zero package-restrictions XML before any diagnostic HOME query or resolution, then bounded launcher package and home-process metadata and filtered ActivityManager preference-clearing or launcher death/restart history. It SHALL inventory MAIN plus HOME candidates both without and with DEFAULT, execute the exact MAIN plus HOME verify resolver command, preserve bounded distinct stdout and stderr content with timestamps and command exit status, and capture the selected preferred sections again after resolution. Resolution MAY update PMS bookkeeping; the observation SHALL NOT restore HOME or change preferences. The diagnostic SHALL hash only regular nonsymlink `/system/lib64/libart.so`, `/system/lib/libart.so`, `/data/voboost/liblsplant-arm64-v8a.so` and `/data/voboost/liblsplant-armeabi-v7a.so`; missing or rejected paths and command errors SHALL remain visible without claiming identity or diagnostic success for unavailable evidence. Existing boot, resident-status and helper authority contracts remain unchanged.

#### Scenario: Resolver changes preferred records and returns an error

- **WHEN** the fixed diagnostic executes against preferred records and the resolver updates them while returning stdout, stderr and a nonzero status
- **THEN** the before record precedes candidate inventory and resolution, the after record follows resolution, and resolver content and failure status remain visible
- **AND** compact XML does not expose unrelated package records, noisy output stays bounded, and missing or symlink library paths are not hashed

# Gate: npm run test:rust -- commands::emulator_check::home_art_tests::inspect_home_art_chunk_preserves_order_errors_bounds_and_fixed_identity -- --exact

Gate contract: Maps Requirement `Inspect preserves HOME resolution evidence and fixed ART identities`; Scenario `Resolver changes preferred records and returns an error`. Preconditions: The included production shell chunk executes with controlled Android-command functions, actual host XML and library files, and a real library symlink; a fixed resolver function changes the XML and returns separate streams with exit 42. Observable result: Actual before/query/resolve/after ordering, retained error/status, compact-XML privacy, output bounds, fixed guarded library hashing and preserved symlink victim bytes are asserted. Evidence boundary: Host shell and filesystem validation; actual Android package-manager behavior, guest runtime library identity and HOME/native crash causality require a fresh packaged Inspect capture by the authorized runtime operator.

### Requirement: Secondary screen capture has a fixed target

The screenshot request SHALL select only primary or secondary; omission SHALL retain primary behavior. Without `voyemuCapture`, secondary SHALL retain its fixed built-in display1 screencap argv without primary fallback. The secondary-only optional closed `voyemuCapture` context SHALL identify the explicitly operator-authorized test-only official Voyemu source helper, Node executable, profile, runtime PID/port and Node/CLI SHA256. Hashes SHALL bind authorized inputs, not establish authorization. The backend SHALL execute only the fixed official `src/cli.ts --root ROOT --json screenshot PROFILE --display secondary --output OUTPUT` argument vector. Caller shell and arbitrary arguments SHALL be rejected.

Native capture SHALL compare read-only guest proof before and after host capture: existing uid0, QEMU, completed Enforcing boot, boot UUID, Launcher PID/starttime, logical display1 and exact visible surfaced window token. Proof SHALL perform no navigation. Host execution SHALL retain a 20-second deadline, 64KiB stdout, 4KiB stderr and 8MiB PNG bounds. Private temporary and exclusive final output SHALL retain owner/mode validation, PNG chunk CRC, header, terminal end and geometry checks, plus profile/display/runtime/hash/timestamp receipt identity. Raster validation remains in the official helper and product UI validator. Missing or changed proof SHALL fail without primary fallback.

#### Scenario: A caller requests the secondary display

- **WHEN** the closed secondary request supplies an approved helper identity and matching guest proof
- **THEN** only the fixed official helper argv is admitted and changed authority, receipt identity or malformed PNG is rejected


# Gate: npm run test:rust -- commands::emulator_check::tests::secondary_screenshot_uses_fixed_display -- --exact

Gate contract: Maps: Requirement `Secondary screen capture has a fixed target`; Scenario `A caller requests the secondary display`. Preconditions: Production host validators and controlled fixtures are available. Observable result: Primary default and legacy secondary argv remain fixed. Evidence boundary: Host contract verification only; packaged emulator execution, rendered pixels, actual process restart and vehicle behavior require fresh runtime evidence.

# Gate: npm run test:rust -- commands::emulator_check::tests::voyemu_screenshot_context_is_closed_secondary_only_and_argv_fixed -- --exact

Gate contract: Maps: Requirement `Secondary screen capture has a fixed target`; Scenario `A caller requests the secondary display`. Preconditions: Production host validators and controlled fixtures are available. Observable result: Secondary-only context and exact fixed helper argv pass; malformed context fails. Evidence boundary: Host contract verification only; packaged emulator execution, rendered pixels, actual process restart and vehicle behavior require fresh runtime evidence.

# Gate: npm run test:rust -- commands::emulator_check::tests::secondary_capture_proof_uses_same_window_authority_without_launching -- --exact

Gate contract: Maps: Requirement `Secondary screen capture has a fixed target`; Scenario `A caller requests the secondary display`. Preconditions: Production host validators and controlled fixtures are available. Observable result: Proof retains existing window authority without launch. Evidence boundary: Host contract verification only; packaged emulator execution, rendered pixels, actual process restart and vehicle behavior require fresh runtime evidence.

# Gate: npm run test:rust -- commands::emulator_check::tests::actual_voyemu_receipt_rejects_changed_display_runtime_hash_and_malformed_png -- --exact

Gate contract: Maps: Requirement `Secondary screen capture has a fixed target`; Scenario `A caller requests the secondary display`. Preconditions: Production host validators and controlled fixtures are available. Observable result: Changed display, runtime and hash or malformed PNG fail. Evidence boundary: Host contract verification only; packaged emulator execution, rendered pixels, actual process restart and vehicle behavior require fresh runtime evidence.

# Unverified: Native packaged official secondary capture

### Requirement: Intermediate cache recovery boot requires explicit acceptance

The Unix CLI recovery acceptance option SHALL hold the preparatory emergency boot before Relax and purge, using a closed stderr waiting event and one bounded stdin ACK with exact schema, operation, token and distinct boot UUIDs. Rejection, EOF, deadline and identity mismatch SHALL fail the hold. Ordinary non-opt-in flow SHALL remain unchanged. The single 900-second monotonic hold SHALL cover the shared 600-second readiness budget, separate 180-second UI capture budget and 120-second discovery and correlation margin. It SHALL NOT be renewed by polling, partial progress, a keepalive or another event; exact attempt token, prior boot and current boot checks remain mandatory.

#### Scenario: Exact ACK admits the held boot

- **WHEN** one bounded ACK matches the held identity and accepts it
- **THEN** the ACK succeeds while unknown or duplicate fields, foreign identity and rejection fail

#### Scenario: No valid ACK arrives

- **WHEN** stdin closes, exceeds1024 bytes or the900-second monotonic deadline expires
- **THEN** acceptance fails

# Gate: npm run test:rust -- cache_recovery_acceptance::tests::recovery_ack_exact_identity_only -- --exact

Gate contract: Exact accepted identity and rejection of changed fields. Host protocol evidence only.

# Gate: npm run test:rust -- cache_recovery_acceptance::tests::recovery_ack_bounded_closed_schema -- --exact

Gate contract: Closed bounded acknowledgement schema. Host protocol evidence only.

# Gate: npm run test:rust -- cache_recovery_acceptance::tests::recovery_event_is_stderr_only_waiting_schema -- --exact

Gate contract: Exact waiting event schema and stderr-only protocol. Host protocol evidence only.

# Gate: npm run test:rust -- cache_recovery_acceptance::tests::recovery_requires_distinct_boots -- --exact

Gate contract: Distinct recovery boot identity. Host protocol evidence only.

# Gate: npm run test:rust -- cache_recovery_acceptance::tests::recovery_actual_pipe_eof_timeout_and_bounds -- --exact

Gate contract: Actual pipe EOF, timeout and input bounds. Host protocol evidence only.

#### Requirement: Launcher page observation uses a closed read-only daemon query

The `launcher-page-observe` emulator action SHALL accept only a lowercase64hex `requestId` and invoke fixed `/data/voboost/voboost-daemon --observe-launcher-page <requestId>` arguments through the existing backend ADB resolver. It SHALL use the existing-root observer admission without root provisioning or writer-lock acquisition, require canonical emulator identity and Enforcing root, retain a20second transport deadline and16KiB output limit, and verify unchanged boot identity plus Enforcing after capture. It SHALL return the original validated root JSON string inside the existing `schemaVersion`, `serial`, `body` receipt.

#### Scenario: Closed launcher query dispatch

- **WHEN** a valid nonce is dispatched or an input supplies arbitrary commands, ADB paths, outputs or unknown fields
- **THEN** only the fixed daemon query is admitted and authority expansion fails closed

# Gate: npm run test:rust -- commands::emulator_check::launcher_page_tests::launcher_page_closed_dispatch -- --exact

Gate contract: Maps: Requirement `Launcher page observation uses a closed read-only daemon query`; Scenario `Closed launcher query dispatch`. Preconditions: The actual closed request parser receives valid and invalid nonce requests. Observable result: Valid input selects the existing-root observer path and exact fixed argv; invalid nonce and authority fields fail. Evidence boundary: Host request construction; actual root and boot probes require packaged runtime evidence.

# Gate: npm run test:rust -- commands::adb::anr_binary_authorization_tests::launcher_page_dispatch_reaches_fixed_bounded_daemon_transport -- --exact

Gate contract: Maps: Requirement `Launcher page observation uses a closed read-only daemon query`; Scenario `Closed launcher query dispatch`. Preconditions: The actual ADB operation dispatcher receives the typed action. Observable result: Binary transport is authorized with fixed daemon arguments, no helper script, and20second deadline. Evidence boundary: Host dispatcher; no device execution.

# Unverified: Packaged launcher page observation

### Requirement: Launcher page receipts are closed and bounded

The installer SHALL reject duplicate or unknown receipt keys, wrong request nonce, malformed boot identity, noncanonical decimal-string process/starttime/epoch identities, missing generation/catalog/document bindings, failed subprocess results, reversed or excessive capture intervals, and unknown outcomes or reasons. An observed receipt SHALL contain the closed window, grid and item schemas with primary focused attached shown MainActivity type1, exact OEM grid classes, bounded rectangles, labels and at most48 ordered unique item positions. It SHALL require outer apps page1, idle scroll state, no active layout, positive bounded item count, exact12item page count and page-aligned first position. Direct offset values, including partial offsets and later pages, SHALL remain observation data and SHALL NOT independently assert first-page success. Unavailable receipts SHALL omit observation and retain a declared unavailable reason.

#### Scenario: Malformed or stale receipt fails closed

- **WHEN** a receipt changes nonce, process identity syntax, binding fields, capture ordering, nested keys, window/grid identity or item bounds
- **THEN** validation fails; valid observed, partial-offset, later-page and unavailable receipts retain their distinct meaning

# Gate: npm run test:rust -- commands::emulator_check::launcher_page::tests::receipt_closed_schema_and_bounds -- --exact

Gate contract: Maps: Requirement `Launcher page receipts are closed and bounded`; Scenario `Malformed or stale receipt fails closed`. Preconditions: The production parser receives a complete observed fixture and independently forged nested fields, bindings, duplicate keys and unavailable forms. Observable result: Invalid fields fail; valid observation, partial offset, later page and omitted-observation unavailability pass. Evidence boundary: Host receipt syntax and semantics; signed owner and live process lifetime are daemon authority and require packaged runtime evidence.

# Unverified: Packaged launcher page observation

### Requirement: Secondary launcher navigation retains fixed window authority

The zero-argument `open-secondary-launcher` request SHALL open only the OEM secondary All Apps activity on display1. It SHALL require existing root, QEMU, completed boot and Enforcing before and after navigation, unchanged boot UUID and exact Launcher PID/starttime, and exactly one visible surfaced activity window on display1 owned by that PID. Caller components or displays, missing or duplicate windows and guard drift SHALL fail. Secondary screenshot remains a separate typed request; the API28 Accessibility snapshot retains its default-display scope.

#### Scenario: Closed secondary navigation is admitted

- **WHEN** the fixed request and complete unchanged authority are supplied
- **THEN** its fixed activity and exact window receipt are accepted while caller fields or altered receipt identity are rejected

#### Scenario: The actual navigation script observes foreign authority

- **WHEN** root, boot, process or window authority differs
- **THEN** the production script rejects instead of reporting a successful secondary open

# Gate: npm run test:rust -- commands::emulator_check::tests::secondary_launcher_is_closed_root_guarded_and_boot_fenced -- --exact

Gate contract: Maps: Requirement `Secondary launcher navigation retains fixed window authority`; Scenario `Closed secondary navigation is admitted`. Preconditions: Production parser, fixed script and receipt validator execute in the named Rust host test. Observable result: Exact zero-argument navigation and valid receipt pass; unknown fields and altered receipt identity fail. Evidence boundary: Host request and receipt validation; rendered external-display pixels and actual Android authority remain packaged runtime observations.

# Gate: npm run test:rust -- commands::emulator_check::tests::secondary_launcher_actual_shell_rejects_foreign_authority_and_windows -- --exact

Gate contract: Maps: Requirement `Secondary launcher navigation retains fixed window authority`; Scenario `The actual navigation script observes foreign authority`. Preconditions: The actual fixed shell executes with controlled Android command responses. Observable result: Valid authority succeeds while foreign guard, process and window fixtures fail. Evidence boundary: Host shell behavior with simulated Android commands, not emulator execution.


### Requirement: Inspect process absence requires a complete bounded inventory

Argument-free Inspect SHALL execute full `ps -A -o PID,NAME` without package filtering. Only exit0 and at most 131072 bytes SHALL publish `inventoryStatus=complete` and `inventoryEnd=complete` around the rows. Failed or oversized enumeration SHALL publish unavailable markers and bounded exit/byte metadata without complete rows. Native/kernel names SHALL remain inventory observations, not package targets; consumers SHALL reject duplicate exact requested targets. Legacy positive PID lookup SHALL NOT establish absence.

#### Scenario: OEM process enumeration fails or exceeds its bound

- **WHEN** full enumeration fails or exceeds 131072 bytes
- **THEN** Inspect publishes unavailable metadata and cannot prove target absence


# Gate: npm run test:rust -- commands::emulator_check::tests::inspect_oem_inventory_has_complete_bounded_producer -- --exact

Gate contract: Maps: Requirement `Inspect process absence requires a complete bounded inventory`; Scenario `OEM process enumeration fails or exceeds its bound`. Preconditions: Production host validators and controlled fixtures are available. Observable result: Complete bounded producer retains full rows and rejects failure/overflow. Evidence boundary: Host contract verification only; packaged emulator execution, rendered pixels, actual process restart and vehicle behavior require fresh runtime evidence.


### Requirement: Snapshot capture retains finite nested traversal budgets

Snapshot capture SHALL use a 30000ms Java capture deadline, a separate 5000ms hard-halt grace and a 37000ms shell helper bound within the existing 180000ms host deadline. Fresh scalar readback, attachment, child topology and window authority checks SHALL remain required; a larger traversal budget SHALL NOT imply an atomic frame or completion on every OEM tree.

#### Scenario: A progressing traversal exceeds the former helper bound

- **WHEN** the production helper loop observes a progressing 26-second capture or a stuck helper
- **THEN** the progressing capture succeeds and the stuck helper exits74 at37 seconds

# Gate: node --test --test-name-pattern='^production helper loop admits a progressing 26s capture but expires a stuck helper$' observation/coordinator.test.ts

Gate contract: Maps: Requirement `Snapshot capture retains finite nested traversal budgets`; Scenario `A progressing traversal exceeds the former helper bound`. Preconditions: The production shell loop runs with a controlled monotonic clock. Observable result: A progressing 26-second capture succeeds while a stuck helper reaches its finite 37-second bound. Evidence boundary: Host shell timing policy only; fresh OEM traversal acceptance remains pending.

# Unverified: Current snapshot OEM acceptance

### Requirement: Gesture preflight retries end before input

Before invoking a closed gesture, the helper MAY repeat its complete read-only preflight once only when the independent whole-tree comparison rejects node bytes, count or source identities. Both attempts SHALL share the original helper deadline and unchanged request arguments and capture timestamp. Each attempt SHALL retain all window, owner, complete tree, node identity, metadata and root-refresh checks and attempt to recycle every acquired reference even if another recycle call fails. A cleanup failure SHALL report distinct preflight-recycle stage and reason, fail without retry, and prevent input. The helper SHALL clear its observation cache before retrying. Repeated drift, non-comparison failures and expired observation authority SHALL fail. The retry scope SHALL end before gesture dispatch; target validation, input, publication and disconnect failures SHALL NOT replay input. Read-only snapshots MAY use the same bounded preflight without dispatching a gesture.

#### Scenario: First comparison drifts and the second is stable

- **WHEN** the first complete preflight rejects comparison drift and the second succeeds within the original deadline
- **THEN** the helper dispatches the requested gesture exactly once after its unchanged live target guards

#### Scenario: Preflight or target authority remains invalid

- **WHEN** comparison drift repeats, a non-comparison failure occurs or the original target authority expires or changes
- **THEN** input is not attempted and the helper fails

#### Scenario: Input has already been attempted

- **WHEN** gesture dispatch or a later publication or disconnect operation fails
- **THEN** the helper does not re-enter preflight or replay input

# Gate: npm run test:observation

Gate contract: Maps Requirement `Gesture preflight retries end before input` and its three scenarios. Preconditions: The actual production coordinator runs through maintained callback fixtures, and the actual target and whole-tree comparison methods run with controlled node boundaries. Observable result: Stable-after-anchor/count/identity drift reaches exactly one dispatch; repeated drift, metadata rejection and exhausted original deadline reach no dispatch; changed or expired target reaches no input; an input failure is not retried. Existing whole-tree replacement, target scalar and detached-node branches remain rejected. The actual capture cleanup routine is separately exercised with each of seven retained node references and three window-info references throwing during recycle; every other reference is still attempted exactly once, with one observation invocation and no dispatch after a cleanup failure. Evidence boundary: Host control-flow and node guard execution; actual capture cleanup and coordinator control flow are host-executed, while real Android gesture execution, cleanup after Binder faults and publication/disconnect failure injection require fresh packaged runtime evidence.

# Unverified: Packaged gesture preflight retry acceptance

### Requirement: Explicit primary launcher navigation
The parameterless `open-primary-launcher` request SHALL start only `com.qinggan.app.launcher/.activity.MainActivity` on display0 and wait for Activity Manager startup. It SHALL retain existing emulator and Enforcing admission and SHALL NOT change preferred HOME activities. Caller components, display identifiers and extra fields SHALL fail.

#### Scenario: Fixed primary component
- **WHEN** the closed request is dispatched
- **THEN** only the fixed primary component is started, and launcher interaction still requires the existing fresh focused-primary dock ownership proof

Gate: `primary_launcher_open_is_closed_and_fixed`; product `launcher-grid-target.test.ts` and actual Resolver XML rejection.


### Requirement: System locale observation is a closed read

The parameterless `locale-observation` request SHALL read the current ActivityManager configuration through fixed `am get-config` arguments. It SHALL require root QEMU, completed Android startup and Enforcing before and after the read, preserve the guest boot identity, bound the configuration to 8192 characters and the response to 8448 bytes, and return the existing serial-bound CLI observation envelope. It SHALL NOT provision root, remount, change policy or locale, or accept caller commands, paths, arguments or locale values.

#### Scenario: A ready owned emulator exposes its current configuration

- **WHEN** the fixed read completes within the same ready Enforcing boot
- **THEN** the response contains the boot identity and current ActivityManager configuration, and no configuration mutation is executed

#### Scenario: The environment is not Enforcing or the caller expands authority

- **WHEN** the admission guard fails or the request contains an extra field
- **THEN** the operation fails without returning a usable locale observation or executing a configuration mutation

# Gate: npm run test:rust -- commands::emulator_check::tests::locale_observation_reads_binder_configuration_without_preparation_or_mutation -- --exact

Gate contract: Maps: Requirement `System locale observation is a closed read` and its two Scenarios. Preconditions: Host Rust tests can execute the owning fixed shell with controlled Android command fixtures. Observable result: The parameterless request retains read-only admission, rejects extra fields, emits the expected configuration frame under Enforcing, and emits no usable body under Permissive. Evidence boundary: Closed request and host shell execution; the packaged operation on an actual Android emulator remains a separate runtime gate.

## Unverified

### Unverified: Packaged cache recovery continuation

Maps: Requirement `Intermediate cache recovery boot requires explicit acceptance`. Unavailable observation: Full owning installer compile, reject/cancel retention of checkpoint/helper/policy, actual accepted same-boot QEMU/Enforcing recheck and subsequent purge. Reason: Isolated host stage has no device access. Closure: Owning suites followed by immutable CASE26 with every preparatory and pristine boot independently verified.


### Unverified: Native packaged official secondary capture

Maps: Requirement `Secondary screen capture has a fixed target`; Scenario `A caller requests the secondary display`. Unavailable observation: End-to-end packaged official helper capture over authenticated emulator gRPC with matching native pre/post proof and validated rendered PNG. Why unavailable: Host request, proof and receipt tests do not execute the Android emulator controller. Closure evidence: Run the rebuilt owning CLI against the explicitly approved official Voyemu runtime and retain same-boot paired capture evidence.


### Unverified: Current snapshot OEM acceptance

Maps: Requirement `Snapshot capture retains finite nested traversal budgets` and every Scenario under that requirement. Unavailable observation: Fresh final129 packaged runtime acceptance and all independent timing or freshness branches beyond the named host fixture. Why unavailable: This documentation stage does not run Android, OEM, device or vehicle workflows; a named fixture proves only its stated boundary. Closure evidence: Execute the owning complete host branches and selected immutable final129 runtime workflow, retaining boot and lifetime identity, actual read/completion records and explicit remaining Settings and guest clock limitations.

### Unverified: Packaged gesture preflight retry acceptance

Maps: Requirement `Gesture preflight retries end before input` and its three scenarios. Unavailable observation: Fresh packaged post-reboot launcher acceptance, Android window-resource release under Binder faults and publication/disconnect failure injection. Why unavailable: The maintained host fixtures execute production cleanup, coordinator and node guards, but do not inject Android Binder or publication/disconnect faults. Closure evidence: Run the rebuilt packaged helper through the post-reboot launcher scenario and retain exact boot/target/input evidence; cover remaining fault branches with dedicated injection.

### Unverified: Packaged launcher page observation

Maps: Requirements `Launcher page observation uses a closed read-only daemon query` and `Launcher page receipts are closed and bounded`; Scenarios `Closed launcher query dispatch` and `Malformed or stale receipt fails closed`. Unavailable observation: Fresh packaged daemon owner authentication, actual OEM UI capture, root/Enforcing boot brackets and process lifetime continuity. Why unavailable: This staged source-only change runs host tests without device operations or component/package builds. Closure evidence: Rebuild the approved package and run the bounded query on the explicitly authorized emulator with retained boot, daemon, target, endpoint and document bindings.
