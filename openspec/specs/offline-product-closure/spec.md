# offline-product-closure Specification

## Purpose

Define the signed, flat offline product closure and the platform package layouts that expose it through one bounded artifact reader without runtime downloads.

## Requirements

### Requirement: One signed manifest is the product authority

The installer SHALL accept only canonical schema-1 `voboost.json` bytes with a matching raw 64-byte Ed25519 signature. The manifest SHALL declare the exact supported flat device-artifact inventory, including `voboost-app.apk`, `voboost-daemon`, `restore.json`, `restore.json.sig`, both supported ABI variants and at least one `agent-*.dex`. Unknown fields, duplicate keys, unsafe names, missing singleton roles, unsupported protocol values, undeclared files, extra files, and size or SHA-256 mismatches SHALL fail before ADB execution.

#### Scenario: A packaged closure differs from its signed manifest

- **WHEN** the closure has a missing, extra, substituted, renamed, duplicated, out-of-order, or malformed entry
- **THEN** the installer rejects the closure before opening a device operation

# Gate: npm run test:rust -- product_core::tests::product_parser_matches_the_canonical_product_fixture_corpus -- --exact

Gate contract: Maps Requirement `One signed manifest is the product authority` and Scenario `A packaged closure differs from its signed manifest`. Preconditions: the canonical product fixture corpus is available from the product repository. Observable result: the independent installer parser accepts every valid fixture and rejects every invalid fixture. Evidence boundary: host parser evidence only; production signing, package transport, and device admission remain unverified.

The fixture gate SHALL enumerate all twelve current canonical files: both valid boundary cases and all ten invalid filename, key, metadata, size, SemVer, version-code and activation cases. For every accepted artifact it SHALL also assert that filename classification equals the declared role, activation and ABI.

# Gate: npm run test:rust -- product_core::tests::product_signature_is_raw_and_exact_byte_bound -- --exact

Gate contract: Maps Requirement `One signed manifest is the product authority` and Scenario `A packaged closure differs from its signed manifest`. Preconditions: the host test creates an ephemeral Ed25519 identity and signs the exact valid fixture bytes. Observable result: the exact raw signature verifies and a byte substitution fails. Evidence boundary: host cryptographic primitive only; protected signing authority and published signatures remain unverified.

# Gate: npm run test:rust -- product_core::tests::directory_artifact_source_verifies_and_streams_the_exact_flat_closure -- --exact

Gate contract: Maps Requirement `One signed manifest is the product authority` and Scenario `A packaged closure differs from its signed manifest`. Preconditions: a disposable flat directory contains one signed manifest and every declared artifact. Observable result: exact inventory and identities verify, a chunked copy reproduces the bytes, and tampering fails. Evidence boundary: host directory adapter only; mounted DMG permissions and codesign remain unverified.

# Gate: npm run test:rust -- product_core::tests::directory_artifact_source_stops_at_the_manifest_derived_bound -- --exact

Gate contract: Maps Requirement `One signed manifest is the product authority` and Scenario `A packaged closure differs from its signed manifest`. Preconditions: a directory contains more physical entries than the manifest, signature pair and one allowed macOS ADB overlay can authorize. Observable result: enumeration stops at the derived bound and rejects the directory before collecting an unbounded vector. Evidence boundary: host filesystem adapter only; mounted filesystem behavior remains unverified.

### Requirement: Product staging is flat and streamed

The installer SHALL derive signed device filenames and identities only from the verified product source. It SHALL create one transaction-specific flat staging directory without a sibling marker file. Before uploading product bytes it SHALL canonicalize and publish `staging.json` with exact schema-1 `transactionId`, product `releaseIdentity`, and SHA-256 of the exact `voboost.json` bytes, fsync the file and staging directory, and then stream every signed file through a bounded buffer while checking its signed size and SHA-256. `staging.json` SHALL be installer-generated transaction control and SHALL NOT enter the signed package closure. Seal SHALL accept exactly the verified manifest-derived closure plus `staging.json`, with unique filenames and a separate bounded maximum; the number of selected agents SHALL NOT impose a fixed staging cardinality. The frontend SHALL NOT supply a host path, device path, filename, shell command, expected digest, release identity, or staging document.

#### Scenario: A verified product is staged

- **WHEN** install staging starts for one selected device and one verified product identity
- **THEN** the backend publishes the canonical correlated `staging.json` first, then streams the signed closure files and seals the exact manifest-derived set of flat files

# Gate: npm run test:rust -- commands::operations::tests::product_staging_is_flat_manifest_bound_and_streamed_without_host_paths -- --exact

Gate contract: Maps Requirement `Product staging is flat and streamed` and Scenario `A verified product is staged`. Preconditions: the host test supplies fixed typed transaction and artifact identities. Observable result: generated operations contain one flat stage without a sibling marker, stdin-backed upload, durable file/directory sync and exact seal inventory without a caller-controlled host path. Evidence boundary: host operation construction only; the matching native admission exists, while physical-device mutation remains unverified.

# Gate: npm run test:rust -- product_core::tests::staging_descriptor_matches_the_native_canonical_fixture -- --exact

Gate contract: Maps Requirement `Product staging is flat and streamed` and Scenario `A verified product is staged`. Preconditions: the canonical installer fixture contains the transaction, release and manifest digest values used by the native contract test. Observable result: strict parsing succeeds, reserialization is byte-identical, and an extra field is rejected. Evidence boundary: host serializer/parser only; device filesystem publication remains unverified.

# Gate: npm run test:rust -- commands::device_workflow::tests::product_stage_is_exactly_sixty_nine_signed_files_plus_staging_control -- --exact

Gate contract: Maps Requirement `Product staging is flat and streamed` and Scenario `A verified product is staged`. Preconditions: the stage planner receives the current 69-file signed closure inventory. Observable result: upload order contains `staging.json` first, seal contains the exact manifest-derived set of files, and a packaged `staging.json` collision is rejected. Evidence boundary: host planning only; ADB and native execution remain unverified.

# Gate: npm run test:rust -- commands::operations::tests::product_seal_rejects_non_regular_extra_and_wrong_mode_entries -- --exact

Gate contract: Maps Requirement `Product staging is flat and streamed` and Scenario `A verified product is staged`. Preconditions: disposable stages contain the expected regular files and then a foreign directory, symlink, or wrong-mode expected file. Observable result: every hostile variant fails before bootstrap publication. Evidence boundary: host shell fixture only; Android toolbox and physical-device ownership remain unverified.

### Requirement: Platform packages have closed offline layouts

Windows SHALL use one portable executable containing the signed product closure and exactly the fixed ADB trio, without NSIS. Linux SHALL use one CLI-only executable containing the signed product closure inside a tar.bz2 with one executable entry named `voboost-installer` and mode `0755`, followed by the exact pinned original license and notice files with mode `0644`; ADB SHALL be resolved from fixed protected system locations. macOS SHALL deliver separate `arm64` and `x86_64` DMGs, each staging one matching single-architecture `Voboost Installer.app`, one root CLI symlink, the flat product closure exactly once in `Contents/Resources`, and pinned readable canonical Voboost licenses and original notices for its bundled components. No platform package SHALL contain runtime release-catalog selection or artifact download code.

The macOS runtime SHALL derive `Contents/Resources` only from the running application executable, independent of current working directory, mount point, Finder launch, or root CLI symlink invocation. macOS SHALL use the linked native USB ADB backend and contain no external ADB executable. Native macOS builds SHALL reject external flat or legacy ADB resources rather than selecting a subprocess fallback. Both application slices SHALL embed the exact same product/restore/native-executable trust roots before the universal build input is split into architecture-specific packages. The desktop installer SHALL embed no agent-catalog or retired native-manifest root because neither is a desktop verification authority.

The Windows and macOS desktop executable SHALL expose `--verify-package` as an exclusive headless diagnostic. Before Tauri, AppKit, WebView2, any window, or ADB initialization, it SHALL open the current package through the production `PackagedProduct::open_current()` authority and fully verify the signed packaged closure. Success SHALL write exactly `<releaseIdentity>: exact offline closure verified` plus one newline to stdout and exit zero. Failure SHALL write only a bounded diagnostic to stderr and exit one. The verifier SHALL reject combination with every operation or auxiliary option and SHALL NOT change the graphical management surface.

Windows packages SHALL include the exact flat `ADB-LICENSE.txt` copied from the pinned Android SDK Platform Tools notice. Native macOS packages SHALL include the linked native ADB notice and no external ADB executable or full Platform Tools notice. Linux SHALL contain neither bundled ADB nor that host redistribution notice.

The macOS package constructor SHALL assign distributable permissions explicitly and independently of the process umask. The image root, `Voboost Installer.app`, `Contents`, `MacOS`, `Resources`, and the codesign-created `Contents/_CodeSignature` directory SHALL be directories with mode `0755`; `Contents/MacOS/voboost-installer` SHALL be a regular file with mode `0755`; `Info.plist`, the pinned readable licenses and notices, every flat product-closure member, and `Contents/_CodeSignature/CodeResources` SHALL be regular files with mode `0644`. The root `voboost-installer` SHALL remain the single relative symbolic link to the application executable, with no contractual link mode. The package verifier SHALL reject any different type, permission, or inventory before image creation and again from the read-only mounted DMG, while private build inputs, logs, keys, and evidence remain outside this distributable-permission contract.

#### Scenario: Host package constructors receive valid disposable inputs

- **WHEN** the package constructors receive a signed closure and platform-specific executable or ADB fixtures
- **THEN** they produce the exact closed inventories and reject package-byte substitution

#### Scenario: A macOS package is built under a restrictive umask

- **WHEN** the macOS constructor stages a valid application and product closure while the process umask is `077`, then verifies the signed staged root and read-only remounted image
- **THEN** every known directory and regular file has its exact distributable mode, the root CLI remains the relative symbolic link, and a `0700` directory, `0700` executable, or `0600` resource is rejected

# Gate: npm test -- --run tests/offline-package.test.ts -t "appends one exact flat signed product closure and rejects tampering"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: a temporary signed closure and executable fixture exist. Observable result: the executable table covers the exact flat closure and rejects a changed byte. Evidence boundary: host package-format evidence only; a runnable Linux or Windows binary is not produced by this test.

# Gate: npm test -- --run tests/offline-package.test.ts -t "includes only the exact Windows ADB trio in the same portable executable"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: the host fixture provides the three named Windows ADB files. Observable result: the portable table contains exactly that trio beside the closure. Evidence boundary: source-platform structural evidence only; Windows compilation, WebView2 preflight, ADB process launch, and offline VM behavior remain unverified.

# Gate: npm run test:rust -- product_core::tests::executable_overlay_is_exactly_target_specific -- --exact

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: disposable executable tables contain zero, partial, or complete Windows ADB overlays. Observable result: Linux accepts only zero ADB entries, Windows accepts only the exact trio, and neither target silently hides the other layout. Evidence boundary: host Rust table parser only; Windows and Linux binaries remain separate gates.

# Gate: npm test -- --run tests/offline-package.test.ts -t "rejects wrong or missing target-specific executable overlays"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: the TypeScript constructor receives missing, foreign-target, and extra-file ADB inputs. Observable result: construction fails before creating a portable output. Evidence boundary: host constructor only; cross-platform executable behavior remains unverified.

# Gate: npm test -- --run tests/offline-package.test.ts -t "writes an exact Linux tar.bz2 with readable licenses and unchanged executable closure"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: one disposable closure-packed executable and the fixed bzip2 tool exist. Observable result: deterministic USTAR+bzip2 output contains exactly the canonical executable with mode `0755` and the pinned license and notice entries with mode `0644`, and repeated construction produces identical compressed bytes. Evidence boundary: host archive structure only; Linux x86-64 compilation and system ADB behavior remain separate evidence.

# Gate: npm test -- --run tests/offline-package.test.ts -t "rejects raw or incapable Linux executables before creating a tar.bz2"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: the production archive entrypoint receives either a raw x86-64 ELF without a package table or a closure-packed executable whose help omits the operational surface. Observable result: both inputs fail before creating a tar.bz2, while the positive constructor test requires exact runtime package verification, all CLI capabilities, exact declared executable and original-license entries, Unix executable mode and extracted byte equality. Evidence boundary: host constructor with simulated executable output; actual x86-64 runtime verification remains platform evidence.

# Gate: npm test -- --run tests/offline-package.test.ts -t "stages only arm64 without changing the universal input"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: the universal source app and each supported architecture are supplied to the constructor. Observable result: each staged executable contains only the selected architecture, the universal input is unchanged, and no external ADB is staged. Evidence boundary: host fixtures with simulated lipo; real Mach-O and mounted DMG behavior require platform evidence.
# Gate: npm test -- --run tests/offline-package.test.ts -t "stages only x86_64 without changing the universal input"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: the universal source app and each supported architecture are supplied to the constructor. Observable result: each staged executable contains only the selected architecture, the universal input is unchanged, and no external ADB is staged. Evidence boundary: host fixtures with simulated lipo; real Mach-O and mounted DMG behavior require platform evidence.

# Gate: npm test -- --run tests/ci-package.test.ts -t "builds both thin macOS packages and verifies each DMG"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: the macOS CI plan receives signed package inputs. Observable result: it builds both thin architecture packages and schedules verification of each DMG. Evidence boundary: host command planning only; actual DMG execution is separate evidence.

# Gate: npm test -- --run tests/offline-package.test.ts -t "stages the exact universal macOS app, root CLI symlink, and flat closure without external ADB once"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenarios `Host package constructors receive valid disposable inputs` and `A macOS package is built under a restrictive umask`. Preconditions: disposable app fixtures report both required Mach-O slices and staging runs under process umask `077`. Observable result: the staged root contains the app and unchanged relative CLI symlink, Resources contains no external ADB and one exact flat closure, and every known unsigned directory and regular file has its exact distributable mode. Evidence boundary: mocked host staging and filesystem metadata only; codesign, notarization, DMG creation, and mounted offline launch remain separate evidence.

# Gate: npm test -- --run tests/offline-package.test.ts -t "builds the canonical DMG and safely handles detach: nonbusy"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: a signed closure, matching catalog-role fixture, remaining embedded-role fixtures, a universal application input and no external ADB are available. Observable result: the constructor checks exact Info.plist identity, proves the root CLI symlink resolves to the GUI executable, requires the canonical runtime `--verify-package` success from both executable paths, ad-hoc signs and verifies the application, creates the release-named DMG, attaches it read-only, repeats exact closure/architecture/role/inode/runtime-verifier checks from the mounted image, and detaches it. Evidence boundary: orchestration is host-tested with simulated platform commands; an actual DMG requires real universal inputs and hdiutil execution.
# Gate: npm test -- --run tests/offline-package.test.ts -t "builds the canonical DMG and safely handles detach: primary-cleanup-busy"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: a signed closure, matching catalog-role fixture, remaining embedded-role fixtures, a universal application input and no external ADB are available. Observable result: the constructor checks exact Info.plist identity, proves the root CLI symlink resolves to the GUI executable, requires the canonical runtime `--verify-package` success from both executable paths, ad-hoc signs and verifies the application, creates the release-named DMG, attaches it read-only, repeats exact closure/architecture/role/inode/runtime-verifier checks from the mounted image, and detaches it. Evidence boundary: orchestration is host-tested with simulated platform commands; an actual DMG requires real universal inputs and hdiutil execution.
# Gate: npm test -- --run tests/offline-package.test.ts -t "builds the canonical DMG and safely handles detach: readonly-busy"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: a signed closure, matching catalog-role fixture, remaining embedded-role fixtures, a universal application input and no external ADB are available. Observable result: the constructor checks exact Info.plist identity, proves the root CLI symlink resolves to the GUI executable, requires the canonical runtime `--verify-package` success from both executable paths, ad-hoc signs and verifies the application, creates the release-named DMG, attaches it read-only, repeats exact closure/architecture/role/inode/runtime-verifier checks from the mounted image, and detaches it. Evidence boundary: orchestration is host-tested with simulated platform commands; an actual DMG requires real universal inputs and hdiutil execution.

# Gate: npm test -- --run tests/offline-package.test.ts -t "rejects source payloads, altered assets, and nondistributable modes from the remounted macOS image"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `A macOS package is built under a restrictive umask`. Preconditions: a disposable signed-layout fixture has the exact staged inventory, signature nodes, relative CLI link, and distributable modes. Observable result: the shared macOS package-root verifier accepts the correct layout, rejects a directory or executable changed to `0700` and a resource changed to `0600`, then accepts the restored layout. Evidence boundary: host filesystem metadata and simulated platform-command results; a real read-only DMG mount and Apple codesign verification remain release evidence.

# Gate: npm run test:rust -- command_boundary_tests::package_verification_is_an_exclusive_pre_tauri_headless_mode -- --exact

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: the desktop production entrypoint is compiled with its real parser and packaged-product adapter. Observable result: `--verify-package` selects one exclusive headless mode, rejects operation and auxiliary flags, calls `PackagedProduct::open_current()` and chooses only exit zero/stdout or exit one/stderr before Tauri initialization. Evidence boundary: host parser and source-order contract; the package constructor executes the real binary separately.

# Gate: npm run test:rust -- utils::platform::packaged_resource_tests::mac_bundle_resource_resolution_is_relocation_and_cwd_independent -- --exact

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: application executable paths are placed below distinct mounted and relocated app roots. Observable result: both resolve only their sibling `Contents/Resources`, while a bare cwd-relative executable is rejected. Evidence boundary: pure path resolution only; mounted process launch remains separate.

# Gate: npm run test:rust -- utils::platform::packaged_resource_tests::native_mac_backend_rejects_external_adb_resources -- --exact

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: a native macOS build receives disposable bundles containing legacy ADB, a flat substituted ADB, or an ADB symlink. Observable result: the native resource inventory excludes ADB and every external or legacy ADB layout is rejected. Evidence boundary: host macOS filesystem/command construction; physical ADB and vehicle access are not performed.

# Gate: npm run test:rust -- utils::platform::packaged_resource_tests::mac_production_resolver_has_one_flat_bundle_authority -- --exact

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: current production resolver source is available. Observable result: it contains the bundle-relative flat resolver and no legacy name, resources-staged, temporary directory, or staging-copy consumer. Evidence boundary: source reachability contract only.

# Gate: npm test -- --run tests/installer-repository-layout.test.ts -t "builds both pinned thin targets and verifies one lipo application with exact roots"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: the maintained universal application builder source is available. Observable result: the exact two target/slice pairs, three directly consumed public-root inputs, lipo construction and embedded-root verification are required while unused agent-catalog/native-manifest inputs and thin ADB names are rejected. Evidence boundary: source orchestration contract only; the handoff records the separate real host build, mounted DMG and dry-run evidence.

# Gate: npm test -- --run tests/macos-adb-source.test.ts -t "pins one exact binary, redistribution notice, and provenance gate"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: retained repository ADB source and license resources are present. Observable result: exact legacy source and notice hashes, thin-source absence, Apache text and the maintained architecture/version/signature-metadata gate are pinned. Evidence boundary: retained source provenance only; native macOS packages do not redistribute this external ADB executable.

# Gate: npm test -- --run tests/offline-package.test.ts -t "bundles the full Platform Tools notice only on Windows, not native macOS"

Gate contract: Maps Requirement `Platform packages have closed offline layouts` and Scenario `Host package constructors receive valid disposable inputs`. Preconditions: disposable Windows and native macOS packages are constructed. Observable result: Windows carries the flat notice with the repository-pinned Android SDK notice hash; native macOS excludes that notice. Evidence boundary: host constructor evidence; published redistribution remains unverified.

# Gate: npm run test:rust -- device_core::tests::stage_plan_accepts_small_and_large_manifest_sets_and_rejects_duplicates -- --exact

Gate contract: Maps Requirement `Product staging is flat and streamed` and Scenario `A verified product is staged`. Preconditions: signed-closure name sets have 18, 67 and 100 artifact names plus the manifest pair. Observable result: one staging descriptor is added, while empty, duplicate and already-staged inputs are rejected. Evidence boundary: host stage planning, not signature or device installation.
