# Voboost Installer

## Project overview

`voboost-installer` is the closed offline host boundary for installing and managing one complete Voboost product release.

Every installer package contains one signed `voboost.json`, its detached signature, and the exact flat product closure. It does not select a release, download product artifacts, accept `install.json`, rename `voboost-app.apk` to `base.apk`, or own product publication.

The platform outputs are:

- one portable Windows x86-64 `voboost-installer-<release>.exe` containing GUI, CLI, product closure, and the exact ADB runtime trio;
- one universal macOS `voboost-installer-<release>.dmg` containing `Voboost Installer.app`, a root `voboost-installer` link to the same executable, one universal ADB, its license, and one shared flat Resources closure;
- one Linux x86-64 `voboost-installer-<release>.zip` containing exactly one headless `voboost-installer` executable with the product closure and no bundled ADB.

The host verifies package bytes, selects one exact authorized device, streams the closure to `/data/voboost/install/<transactionId>`, invokes one fixed device program without arguments, and then only observes the device-owned operation. An existing active operation or installed product is routed before Welcome and the license.

Product versioning, source definitions, product manifest composition, role signing, cross-repository CI, vehicle evidence admission, and publication belong to the sibling `voboost` repository.

## OpenSpec workflow

Before the first release, verified current architecture is written directly to `openspec/specs`. Every requirement has a named executable host gate or an explicit Unverified boundary.

Validation:

```bash
npm run lint:openspec
```

Host, emulator, device, vehicle, CI, signing, and publication evidence are not interchangeable.

