use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use base64ct::{Base64, Encoding};
use ed25519_dalek::VerifyingKey;
use pkcs8::spki::SubjectPublicKeyInfoRef;
use sha2::{Digest, Sha256};

const MAX_PUBLIC_KEY_BYTES: u64 = 4096;
const ADB_RESOURCE_MANIFEST: &str = "adb-resources-v1.txt";
const ADB_RESOURCE_MANIFEST_HEADER: &str = "voboost-adb-resources-v1";

#[derive(Debug)]
struct AdbResource {
    relative_path: String,
    size: u64,
    sha256: [u8; 32],
}

fn decode_sha256(value: &str) -> [u8; 32] {
    assert!(
        value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "ADB resource manifest contains an invalid SHA-256"
    );
    let mut digest = [0_u8; 32];
    for (index, pair) in value.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        digest[index] = u8::from_str_radix(std::str::from_utf8(pair).expect("ASCII digest"), 16)
            .expect("hex digest");
    }
    digest
}

fn expected_adb_resources(
    target_os: &str,
    target_arch: &str,
) -> (&'static str, &'static [&'static str]) {
    match target_os {
        "macos" if matches!(target_arch, "aarch64" | "x86_64") => ("darwin", &[]),
        "macos" => panic!("unsupported packaged macOS architecture: {target_arch}"),
        "windows" => (
            "win32",
            &["win/AdbWinApi.dll", "win/AdbWinUsbApi.dll", "win/adb.exe"],
        ),
        "linux" => ("linux", &[]),
        other => panic!("unsupported packaged ADB target OS: {other}"),
    }
}

fn open_regular_nofollow(path: &Path) -> std::fs::File {
    assert!(
        !std::fs::symlink_metadata(path)
            .expect("regular build input")
            .file_type()
            .is_symlink(),
        "symlink build input"
    );
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let file = options.open(path).unwrap_or_else(|error| {
        panic!(
            "ADB resource is missing or unsafe at {}: {error}",
            path.display()
        )
    });
    let metadata = file
        .metadata()
        .unwrap_or_else(|error| panic!("cannot inspect ADB resource {}: {error}", path.display()));
    assert!(
        metadata.is_file(),
        "ADB resource is not a regular file: {}",
        path.display()
    );
    file
}

fn collect_staged_files(root: &Path, directory: &Path, files: &mut Vec<String>) {
    for entry in std::fs::read_dir(directory)
        .unwrap_or_else(|error| panic!("cannot enumerate {}: {error}", directory.display()))
    {
        let entry = entry.expect("enumerate staged ADB resources");
        let path = entry.path();
        let metadata = std::fs::symlink_metadata(&path)
            .unwrap_or_else(|error| panic!("cannot inspect {}: {error}", path.display()));
        assert!(
            !metadata.file_type().is_symlink(),
            "staged ADB inventory contains a symlink: {}",
            path.display()
        );
        if metadata.is_dir() {
            collect_staged_files(root, &path, files);
        } else {
            assert!(
                metadata.is_file(),
                "staged ADB inventory contains a special file: {}",
                path.display()
            );
            files.push(
                path.strip_prefix(root)
                    .expect("staged resource below root")
                    .to_string_lossy()
                    .replace('\\', "/"),
            );
        }
    }
}

fn stage_adb_manifest(output_directory: &Path) {
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").expect("CARGO_CFG_TARGET_OS");
    let target_arch = std::env::var("CARGO_CFG_TARGET_ARCH").expect("CARGO_CFG_TARGET_ARCH");
    let (manifest_platform, expected_paths) = expected_adb_resources(&target_os, &target_arch);
    println!("cargo:rerun-if-env-changed=VOBOOST_STAGED_RESOURCES_DIRECTORY");
    let resources_directory = std::env::var_os("VOBOOST_STAGED_RESOURCES_DIRECTORY")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
                .join("resources-staged")
        });
    assert!(
        resources_directory.is_absolute(),
        "VOBOOST_STAGED_RESOURCES_DIRECTORY must be absolute"
    );
    let manifest_path = resources_directory.join(ADB_RESOURCE_MANIFEST);
    println!("cargo:rerun-if-changed={}", manifest_path.display());
    let manifest = std::fs::read_to_string(&manifest_path).unwrap_or_else(|error| {
        panic!(
            "generated ADB resource manifest is missing at {}: {error}; run npm run tauri:prepare",
            manifest_path.display()
        )
    });
    let mut lines = manifest.lines();
    assert_eq!(
        lines.next(),
        Some(ADB_RESOURCE_MANIFEST_HEADER),
        "invalid ADB resource manifest header"
    );
    assert_eq!(
        lines.next(),
        Some(format!("platform\t{manifest_platform}").as_str()),
        "ADB resource manifest platform does not match the Rust target"
    );

    let mut resources = Vec::new();
    for line in lines {
        let fields: Vec<&str> = line.split('\t').collect();
        assert_eq!(fields.len(), 3, "invalid ADB resource manifest entry");
        let relative_path = fields[0];
        assert!(
            !relative_path.is_empty()
                && !relative_path.starts_with('/')
                && !relative_path
                    .split('/')
                    .any(|part| part.is_empty() || part == "." || part == ".."),
            "invalid ADB resource manifest path"
        );
        let size = fields[1].parse::<u64>().expect("invalid ADB resource size");
        resources.push(AdbResource {
            relative_path: relative_path.to_string(),
            size,
            sha256: decode_sha256(fields[2]),
        });
    }

    let actual_paths: Vec<&str> = resources
        .iter()
        .map(|entry| entry.relative_path.as_str())
        .collect();
    assert_eq!(
        actual_paths, expected_paths,
        "ADB resource manifest must contain the exact target inventory in canonical order"
    );

    let mut staged_files = Vec::new();
    collect_staged_files(
        &resources_directory,
        &resources_directory,
        &mut staged_files,
    );
    staged_files.sort();
    let mut expected_staged_files = expected_paths
        .iter()
        .map(|path| (*path).to_string())
        .collect::<Vec<_>>();
    expected_staged_files.push(ADB_RESOURCE_MANIFEST.to_string());
    expected_staged_files.sort();
    assert_eq!(
        staged_files, expected_staged_files,
        "staged ADB directory must contain only the manifest and exact target inventory"
    );

    for resource in &resources {
        let path = resources_directory.join(&resource.relative_path);
        println!("cargo:rerun-if-changed={}", path.display());
        let mut file = open_regular_nofollow(&path);
        let metadata = file.metadata().expect("opened ADB resource metadata");
        assert_eq!(
            metadata.len(),
            resource.size,
            "ADB resource size mismatch: {}",
            resource.relative_path
        );
        if target_os == "macos" {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert!(
                    metadata.permissions().mode() & 0o111 != 0,
                    "packaged macOS ADB is not executable: {}",
                    resource.relative_path
                );
            }
        }
        let mut hasher = Sha256::new();
        std::io::copy(&mut file, &mut hasher).expect("hash staged ADB resource");
        let actual: [u8; 32] = hasher.finalize().into();
        assert_eq!(
            actual, resource.sha256,
            "ADB resource digest mismatch: {}",
            resource.relative_path
        );
    }

    let generated_path = output_directory.join("adb_resources.rs");
    let mut generated =
        std::fs::File::create(&generated_path).expect("create embedded ADB resource table");
    writeln!(
        generated,
        "pub const PACKAGED_ADB_TARGET: &str = {target_os:?};"
    )
    .expect("write target");
    writeln!(
        generated,
        "pub const PACKAGED_ADB_FILES: &[(&str, u64, [u8; 32])] = &["
    )
    .expect("write table");
    for resource in resources {
        write!(
            generated,
            "    ({:?}, {}, [",
            resource.relative_path, resource.size
        )
        .expect("write entry");
        for byte in resource.sha256 {
            write!(generated, "0x{byte:02x},").expect("write digest");
        }
        writeln!(generated, "]),").expect("finish entry");
    }
    writeln!(generated, "];").expect("finish table");
}

fn read_public_key(variable: &str) -> (Vec<u8>, [u8; 32]) {
    println!("cargo:rerun-if-env-changed={variable}");
    let value = std::env::var_os(variable)
        .unwrap_or_else(|| panic!("missing required role trust root: {variable}"));
    assert!(!value.is_empty(), "{variable} must not be empty");
    let path = PathBuf::from(value);
    assert!(path.is_absolute(), "{variable} must name an absolute path");
    println!("cargo:rerun-if-changed={}", path.display());
    let path_metadata = std::fs::symlink_metadata(&path)
        .unwrap_or_else(|error| panic!("{variable} is missing or unsafe: {error}"));
    assert!(
        path_metadata.is_file() && !path_metadata.file_type().is_symlink(),
        "{variable} must name a non-symlink regular public-key file"
    );

    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let mut file = options
        .open(&path)
        .unwrap_or_else(|error| panic!("{variable} is missing or unsafe: {error}"));
    let before = file
        .metadata()
        .unwrap_or_else(|error| panic!("cannot inspect opened {variable}: {error}"));
    assert!(
        before.is_file() && before.len() > 0 && before.len() <= MAX_PUBLIC_KEY_BYTES,
        "{variable} must contain 1..={MAX_PUBLIC_KEY_BYTES} bytes"
    );
    let mut bytes = Vec::with_capacity(before.len() as usize);
    Read::by_ref(&mut file)
        .take(MAX_PUBLIC_KEY_BYTES + 1)
        .read_to_end(&mut bytes)
        .unwrap_or_else(|error| panic!("failed to read opened {variable}: {error}"));
    let after = file
        .metadata()
        .unwrap_or_else(|error| panic!("cannot re-inspect opened {variable}: {error}"));
    assert!(
        bytes.len() as u64 == before.len() && before.len() == after.len(),
        "{variable} changed or exceeded its bound while being read"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        assert!(
            path_metadata.dev() == before.dev()
                && path_metadata.ino() == before.ino()
                && path_metadata.len() == before.len()
                && path_metadata.mtime() == before.mtime()
                && path_metadata.mtime_nsec() == before.mtime_nsec()
                && path_metadata.ctime() == before.ctime()
                && path_metadata.ctime_nsec() == before.ctime_nsec()
                && before.dev() == after.dev()
                && before.ino() == after.ino()
                && before.mtime() == after.mtime()
                && before.mtime_nsec() == after.mtime_nsec()
                && before.ctime() == after.ctime()
                && before.ctime_nsec() == after.ctime_nsec(),
            "{variable} identity or metadata changed while being read"
        );
    }

    let pem = std::str::from_utf8(&bytes)
        .unwrap_or_else(|error| panic!("{variable} is not UTF-8 PEM: {error}"));
    let lines = pem.lines().collect::<Vec<_>>();
    assert!(
        lines.len() >= 3
            && lines.first() == Some(&"-----BEGIN PUBLIC KEY-----")
            && lines.last() == Some(&"-----END PUBLIC KEY-----")
            && lines[1..lines.len() - 1].iter().all(|line| !line.is_empty()
                && line.bytes().all(|byte| byte.is_ascii_alphanumeric()
                    || byte == b'+'
                    || byte == b'/'
                    || byte == b'=')),
        "{variable} must be an exact PUBLIC KEY PEM without surrounding data"
    );
    let der = Base64::decode_vec(&lines[1..lines.len() - 1].concat())
        .unwrap_or_else(|error| panic!("{variable} PEM body is invalid base64: {error}"));
    let spki = SubjectPublicKeyInfoRef::try_from(der.as_slice())
        .unwrap_or_else(|error| panic!("{variable} is not valid SPKI DER: {error}"));
    assert_eq!(
        spki.algorithm.oid.to_string(),
        "1.3.101.112",
        "{variable} SPKI algorithm must be Ed25519"
    );
    assert!(
        spki.algorithm.parameters.is_none(),
        "{variable} Ed25519 SPKI parameters must be absent"
    );
    let raw = spki
        .subject_public_key
        .as_bytes()
        .unwrap_or_else(|| panic!("{variable} SPKI key must be byte-aligned"));
    let identity: [u8; 32] = raw
        .try_into()
        .unwrap_or_else(|_| panic!("{variable} SPKI key must contain exactly 32 bytes"));
    VerifyingKey::from_bytes(&identity)
        .unwrap_or_else(|error| panic!("{variable} is not a valid Ed25519 public key: {error}"));
    (bytes, identity)
}

fn stage_public_keys(output_directory: &Path) {
    let roles = [
        ("RELEASE_CATALOG_PUBLIC_KEY", "release-catalog-public.pem"),
        ("RESTORE_PUBLIC_KEY", "restore-public.pem"),
        (
            "NATIVE_EXECUTABLE_PUBLIC_KEY",
            "native-executable-public.pem",
        ),
    ];
    let validated = roles
        .iter()
        .map(|(variable, output_name)| (*variable, *output_name, read_public_key(variable)))
        .collect::<Vec<_>>();
    for left in 0..validated.len() {
        for right in left + 1..validated.len() {
            assert_ne!(
                (validated[left].2).1,
                (validated[right].2).1,
                "{} and {} must contain distinct Ed25519 identities",
                validated[left].0,
                validated[right].0
            );
        }
    }
    for (variable, output_name, (bytes, _)) in validated {
        std::fs::write(output_directory.join(output_name), bytes)
            .unwrap_or_else(|error| panic!("failed to stage {variable}: {error}"));
    }
}

#[cfg(feature = "desktop")]
fn build_desktop() {
    tauri_build::build();
}

#[cfg(not(feature = "desktop"))]
fn build_desktop() {}

// The product version is an explicit compile-time input owned by the release
// definition (release/version.toml resolved by the TS build chain). The Cargo
// package version stays crate metadata; product-facing code reads
// VOBOOST_PRODUCT_VERSION. A missing or non-canonical input breaks the build
// — there is no hidden fallback to CARGO_PKG_VERSION or a hardcoded default.
// Local development must set an explicit label (e.g. 0.0.0-dev).
fn stage_product_version() {
    println!("cargo:rerun-if-env-changed=VOBOOST_PRODUCT_VERSION");
    let version = std::env::var("VOBOOST_PRODUCT_VERSION").unwrap_or_else(|_| {
        panic!(
            "VOBOOST_PRODUCT_VERSION is required: the product version comes from the \
             resolved release definition (set it from the build chain), or set an \
             explicit dev label such as 0.0.0-dev for local builds"
        )
    });
    assert!(
        is_canonical_semver(&version),
        "VOBOOST_PRODUCT_VERSION must be canonical strict SemVer \
         (X.Y.Z[-prerelease](+build)), got {version:?}"
    );
    println!("cargo:rustc-env=VOBOOST_PRODUCT_VERSION={version}");
}

// Strict canonical SemVer, matching the product authority (release/
// definition.rs canonical_version): no leading zeros in numeric identifiers,
// non-empty dot-separated prerelease identifiers of [0-9A-Za-z-], optional
// build metadata that never participates in precedence.
fn is_canonical_semver(value: &str) -> bool {
    let numeric = |part: &str| {
        !part.is_empty()
            && part.bytes().all(|byte| byte.is_ascii_digit())
            && !(part.len() > 1 && part.starts_with('0'))
    };
    let identifier = |part: &str| {
        !part.is_empty()
            && part
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    };
    let (core_and_pre, build) = match value.split_once('+') {
        Some((left, right)) => {
            if right.is_empty() || !right.split('.').all(identifier) {
                return false;
            }
            (left, true)
        }
        None => (value, false),
    };
    let _ = build;
    let (core, prerelease) = match core_and_pre.split_once('-') {
        Some((left, right)) => {
            if right.is_empty()
                || !right.split('.').all(|id| {
                    identifier(id)
                        && !(id.bytes().all(|b| b.is_ascii_digit())
                            && id.len() > 1
                            && id.starts_with('0'))
                })
            {
                return false;
            }
            (left, true)
        }
        None => (core_and_pre, false),
    };
    let _ = prerelease;
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3 && parts.iter().all(|part| numeric(part))
}

fn stage_observation(output: &Path) {
    println!("cargo:rerun-if-env-changed=VOBOOST_OBSERVATION_DIRECTORY");
    let repository =
        PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("manifest directory"))
            .parent()
            .expect("installer repository")
            .to_owned();
    let directory = std::env::var_os("VOBOOST_OBSERVATION_DIRECTORY")
        .map(PathBuf::from)
        .unwrap_or_else(|| repository.join("build/observation"));
    assert!(
        directory.is_absolute(),
        "observation input directory must be absolute"
    );
    assert!(
        !std::fs::symlink_metadata(&directory)
            .expect("prepare real observation helper before cargo")
            .file_type()
            .is_symlink(),
        "symlink observation input directory"
    );
    let manifest_path = directory.join("helper-manifest.txt");
    println!("cargo:rerun-if-changed={}", manifest_path.display());
    let mut manifest = String::new();
    open_regular_nofollow(&manifest_path)
        .take(8193)
        .read_to_string(&mut manifest)
        .expect("read observation manifest");
    assert!(manifest.len() <= 8192, "oversized observation manifest");
    let lines: Vec<_> = manifest.lines().collect();
    assert_eq!(
        lines.len(),
        14,
        "exact observation input inventory required"
    );
    assert_eq!(lines[0], "voboost-observation-helper-v1");
    for (index, basename) in ["helper.jar", "provenance.json"].iter().enumerate() {
        let fields: Vec<_> = lines[index + 1].split('\t').collect();
        assert_eq!(fields.len(), 3);
        assert_eq!(fields[0], *basename);
        let size: u64 = fields[1].parse().expect("observation input size");
        assert!(
            size > 0 && size <= 1024 * 1024,
            "observation input byte bound"
        );
        let path = directory.join(basename);
        println!("cargo:rerun-if-changed={}", path.display());
        let mut bytes = Vec::new();
        open_regular_nofollow(&path)
            .take(size + 1)
            .read_to_end(&mut bytes)
            .expect("read observation input");
        assert_eq!(bytes.len() as u64, size, "observation input size differs");
        assert_eq!(
            Sha256::digest(&bytes).as_slice(),
            decode_sha256(fields[2]),
            "observation input digest differs"
        );
        if *basename == "helper.jar" {
            println!("cargo:rustc-env=VOBOOST_OBSERVATION_SHA256={}", fields[2]);
        }
        std::fs::write(output.join(basename), bytes).expect("stage embedded observation input");
    }
    for (line, relative) in lines[3..].iter().zip([
        "observation/src/ru/voboost/installer/observation/Main.java",
        "observation/src/ru/voboost/installer/observation/Xml.java",
        "observation/src/ru/voboost/installer/observation/WindowMetadata.java",
        "observation/src/ru/voboost/installer/observation/PackageInventory.java",
        "observation/stubs/com/android/uiautomator/core/UiAutomationShellWrapper.java",
        "observation/stubs/android/os/Debug.java",
        "observation/stubs/android/view/accessibility/AccessibilityInteractionClient.java",
        "observation/stubs/android/app/ActivityThread.java",
        "observation/stubs/android/content/pm/IPackageManager.java",
        "observation/stubs/android/content/pm/ParceledListSlice.java",
        "src/build/observation-helper.ts",
    ]) {
        let fields: Vec<_> = line.split('\t').collect();
        assert_eq!(fields.len(), 2);
        assert_eq!(fields[0], relative);
        let path = repository.join(relative);
        println!("cargo:rerun-if-changed={}", path.display());
        let mut source = Vec::new();
        open_regular_nofollow(&path)
            .take(1024 * 1024)
            .read_to_end(&mut source)
            .expect("read observation source");
        assert_eq!(
            Sha256::digest(&source).as_slice(),
            decode_sha256(fields[1]),
            "stale observation source input"
        );
    }
}

/// Byte-integrity pinned native ADB sources from sources.json. Order-independent
/// minimal scan of the `files` array: every entry keeps "path", "sha256" and
/// "bytes" keys.
struct NativeAdbEntry {
    path: String,
    sha256: String,
    bytes: u64,
}

fn parse_native_adb_manifest(text: &str) -> Vec<NativeAdbEntry> {
    assert!(
        text.contains("\"schema\": 1,"),
        "native ADB manifest schema differs"
    );
    let files = text
        .split("\"files\"")
        .nth(1)
        .expect("native ADB manifest has no files array");
    let mut entries = Vec::new();
    for object in files
        .split_inclusive('}')
        .filter(|chunk| chunk.contains('{'))
    {
        let body = match object.split_once('{') {
            Some((_, body)) => body,
            None => continue,
        };
        let (Some(path), Some(sha256), Some(bytes)) = (
            body.split("\"path\":")
                .nth(1)
                .and_then(|rest| rest.split('"').nth(1).map(str::to_string)),
            body.split("\"sha256\":")
                .nth(1)
                .and_then(|rest| rest.split('"').nth(1).map(str::to_string)),
            body.split("\"bytes\":").nth(1).and_then(|rest| {
                rest.split(&[',', '}'][..])
                    .next()
                    .and_then(|value| value.trim().parse::<u64>().ok())
            }),
        ) else {
            panic!("native ADB manifest entry is incomplete");
        };
        entries.push(NativeAdbEntry {
            path,
            sha256,
            bytes,
        });
    }
    assert!(!entries.is_empty(), "native ADB manifest lists no files");
    entries
}

/// Compiles the pinned, standalone direct ADB closure from byte-verified
/// sources: manifest pinning, xcrun clang++/ar invocation, TMPDIR/env
/// isolation and ZERO_AR_DATE for a reproducible archive.
fn build_native_adb(output: &Path) {
    println!("cargo:rustc-check-cfg=cfg(voboost_native_adb)");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let source = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("manifest directory"))
        .join("adb");
    println!("cargo:rerun-if-changed={}", source.display());
    let arch = match std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() {
        Ok("aarch64") => "arm64",
        Ok("x86_64") => "x86_64",
        _ => panic!("unsupported native ADB architecture"),
    };
    let manifest_text =
        std::fs::read_to_string(source.join("sources.json")).expect("native ADB sources manifest");
    let mut paths: Vec<PathBuf> = Vec::new();
    for entry in parse_native_adb_manifest(&manifest_text) {
        let path = source.join(&entry.path);
        assert!(
            !std::fs::symlink_metadata(&path)
                .expect("native ADB input stat")
                .file_type()
                .is_symlink(),
            "unsafe native ADB input: {}",
            path.display()
        );
        let mut data = Vec::new();
        open_regular_nofollow(&path)
            .read_to_end(&mut data)
            .expect("native ADB input read");
        assert!(
            path.is_file(),
            "missing native ADB input: {}",
            path.display()
        );
        assert_eq!(
            Sha256::digest(&data).as_slice(),
            decode_sha256(&entry.sha256),
            "native ADB input differs from pinned manifest: {}",
            path.display()
        );
        assert_eq!(
            data.len() as u64,
            entry.bytes,
            "native ADB input size differs from pinned manifest: {}",
            path.display()
        );
        if path.extension().is_some_and(|extension| extension == "cpp") {
            paths.push(path);
        }
    }
    assert!(!paths.is_empty(), "native ADB manifest lists no sources");
    let native_output = output.join("native-adb");
    std::fs::create_dir_all(&native_output).expect("native ADB output directory");
    let mut env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
    env.insert("TMPDIR".into(), native_output.display().to_string());
    env.insert("ZERO_AR_DATE".into(), "1".into());
    env.insert("MACOSX_DEPLOYMENT_TARGET".into(), "11.0".into());
    env.remove("CPATH");
    env.remove("CPLUS_INCLUDE_PATH");
    let apply_env = |command: &mut std::process::Command| {
        command
            .env_clear()
            .envs(&env)
            .env("PATH", std::env::var_os("PATH").expect("PATH"));
    };
    let captured = |arguments: &[&str]| -> String {
        let mut command = std::process::Command::new("xcrun");
        apply_env(command.args(arguments));
        let output = command
            .output()
            .expect("Xcode command line tools are required to build native ADB");
        assert!(output.status.success(), "xcrun {:?} failed", arguments);
        String::from_utf8(output.stdout)
            .expect("xcrun output")
            .trim()
            .to_string()
    };
    let compiler = captured(&["--sdk", "macosx", "--find", "clang++"]);
    let sdk = captured(&["--sdk", "macosx", "--show-sdk-path"]);
    let includes = [
        "compat",
        "overlay",
        "upstream/adb",
        "upstream/adb/fdevent",
        "upstream/base/include",
        "upstream/base",
        "upstream/cutils/libcutils/include",
        "upstream/log/liblog/include",
        ".",
    ];
    let mut flags: Vec<String> = vec![
        "-arch".into(),
        arch.into(),
        "-isysroot".into(),
        sdk,
        "-mmacosx-version-min=11.0".into(),
        "-std=c++20".into(),
        "-Oz".into(),
        "-g0".into(),
        "-fvisibility=hidden".into(),
        "-fno-ident".into(),
        format!("-ffile-prefix-map={}=", source.display()),
        "-DADB_HOST=1".into(),
        "-DADB_VERSION=41".into(),
        "-D_FILE_OFFSET_BITS=64".into(),
        "-D_GNU_SOURCE".into(),
        "-Wno-deprecated-declarations".into(),
        "-Wno-deprecated-anon-enum-enum-conversion".into(),
        "-Wno-unused-result".into(),
    ];
    for name in includes {
        flags.push(format!("-I{}", source.join(name).display()));
    }
    let objects: Vec<PathBuf> = paths
        .iter()
        .enumerate()
        .map(|(index, _)| native_output.join(format!("native_adb_{index}.o")))
        .collect();
    let compile_one = |pair: (&PathBuf, &PathBuf)| {
        let (path, object) = pair;
        let mut command = std::process::Command::new(&compiler);
        apply_env(
            command
                .args(&flags)
                .arg("-c")
                .arg(path)
                .arg("-o")
                .arg(object),
        );
        let status = command.status().expect("clang++ invocation");
        assert!(
            status.success(),
            "native ADB compilation failed: {}",
            path.display()
        );
    };
    for (index, path) in paths.iter().enumerate() {
        compile_one((path, &objects[index]));
    }
    let archive = native_output.join("libvoboost_adb_host.a");
    let _ = std::fs::remove_file(&archive);
    let mut command = std::process::Command::new("xcrun");
    apply_env(
        command
            .arg("ar")
            .arg("rcs")
            .arg(&archive)
            .args(objects.iter().map(|object| object.as_os_str())),
    );
    let status = command.status().expect("ar invocation");
    assert!(status.success(), "native ADB archive creation failed");
    for object in &objects {
        let _ = std::fs::remove_file(object);
    }
    println!("cargo:rustc-link-search=native={}", native_output.display());
    println!("cargo:rustc-link-lib=static=voboost_adb_host");
    println!("cargo:rustc-link-lib=c++");
    for framework in ["CoreFoundation", "IOKit", "Security"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
    println!("cargo:rustc-cfg=voboost_native_adb");
}

fn main() {
    println!("cargo:rerun-if-env-changed=VOBOOST_TEST_QNX_RECOVERY_OBSERVER_DIRECTORY");
    println!("cargo:rerun-if-env-changed=VOBOOST_TEST_QNX_RECOVERY_OBSERVER_MANIFEST_SHA256");
    stage_product_version();
    println!("cargo:rerun-if-env-changed=VOBOOST_TEST_ROLE_ROOTS");
    if std::env::var("VOBOOST_TEST_ROLE_ROOTS").as_deref() == Ok("1") {
        println!("cargo:rustc-env=VOBOOST_TEST_ROLE_ROOTS=1");
    }
    let output_directory = PathBuf::from(std::env::var_os("OUT_DIR").expect("OUT_DIR"));
    build_native_adb(&output_directory);
    stage_adb_manifest(&output_directory);
    stage_observation(&output_directory);
    stage_public_keys(&output_directory);
    build_desktop();
}
