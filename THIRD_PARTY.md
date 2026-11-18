# Third-party materials

The root MIT license applies to original Voboost work. It does not relicense external libraries, their modifications, original copyright notices, or identified OEM materials. Preserve the applicable upstream notices when distributing those components. Build and test dependencies retain their own licenses even when they are absent from a release binary.

ADB binaries and ADB-LICENSE.txt in src-tauri/resources/adb retain their original Android/third-party terms. Rust, frontend and native dependencies retain their individual licenses in src-tauri/resources/licenses/. WebView2 Rust bindings are MIT; the separate Microsoft SDK loader retains its BSD-3-Clause LICENSE and SDK NOTICE in installer-windows-rust-NOTICES.txt. MPL portions retain MPL and their source references; they are not relicensed as Voboost MIT.

LSPlant, nested dex_builder/parallel_hashmap, libsepol, Dobby, yyjson, LLVM and Rust runtime notices travel with the product. See ../voboost-inject/THIRD_PARTY.md for pinned sources, the verified DexBuilder LGPLv3 relicensing history, TweetNaCl public-domain provenance and remaining source/relink/install gates. The exact readable notice bytes are verified by src/build/readable-licenses.ts; provenance is in src/build/license-provenance.json.

Original source-generated instruction drawings are Voboost materials. Screenshots depicting OEM interfaces retain the rights in those depicted third-party interfaces; Voboost MIT does not relicense them. Installation authorization concerns the owner's requested device changes and does not restrict MIT copyright permissions.

Logo assets sourced from voboost-logo are outside this repository’s MIT grant and retain the license supplied with those assets. The logo licensing decision is separate from the current code migration.
