//! Cross-process, device-scoped exclusion for privileged device lifecycles.
//!
//! The retained OS lock is the liveness authority: the persistent leaf is not
//! a stale-owner sentinel. A crash or process termination releases the lock,
//! allowing a later installer to classify and adopt strict device journals.

use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

const LOCK_DIRECTORY: &str = "device-transaction-locks";

fn lock_key(serial: &str) -> String {
    hex::encode(Sha256::digest(serial.as_bytes()))
}

#[cfg(unix)]
mod platform {
    use super::{lock_key, LOCK_DIRECTORY};
    use std::ffi::{CString, OsStr};
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Component, Path};

    #[derive(Debug)]
    pub(crate) struct DeviceTransactionLock {
        _directory: File,
        file: File,
    }

    impl Drop for DeviceTransactionLock {
        fn drop(&mut self) {
            unsafe {
                libc::flock(self.file.as_raw_fd(), libc::LOCK_UN);
            }
        }
    }

    fn name(value: &OsStr) -> Result<CString, String> {
        CString::new(value.as_bytes()).map_err(|_| "device lock path contains NUL".to_string())
    }

    fn stat(file: &File) -> Result<libc::stat, String> {
        let mut value: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(file.as_raw_fd(), &mut value) } != 0 {
            return Err("failed to inspect retained device lock authority".to_string());
        }
        Ok(value)
    }

    fn validate_ancestor(file: &File) -> Result<(), String> {
        let value = stat(file)?;
        let mode = value.st_mode as u32;
        let owner = value.st_uid;
        let current = unsafe { libc::geteuid() };
        if mode & libc::S_IFMT as u32 != libc::S_IFDIR as u32
            || (owner != 0 && owner != current)
            || (mode & 0o022 != 0 && !(owner == 0 && mode & libc::S_ISVTX as u32 != 0))
        {
            return Err("device lock app-data ancestor is not trustworthy".to_string());
        }
        Ok(())
    }

    fn open_directory_at(parent: &File, component: &OsStr) -> std::io::Result<File> {
        let component = name(component).map_err(std::io::Error::other)?;
        let fd = unsafe {
            libc::openat(
                parent.as_raw_fd(),
                component.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(unsafe { File::from_raw_fd(fd) })
        }
    }

    fn create_directory_at(parent: &File, component: &OsStr) -> std::io::Result<()> {
        let component = name(component).map_err(std::io::Error::other)?;
        if unsafe { libc::mkdirat(parent.as_raw_fd(), component.as_ptr(), 0o700) } != 0 {
            return Err(std::io::Error::last_os_error());
        }
        parent.sync_all()?;
        Ok(())
    }

    pub(super) fn retain_app_data(path: &Path) -> Result<File, String> {
        if !path.is_absolute() {
            return Err("device lock app-data path is not absolute".to_string());
        }
        let root_name = CString::new("/").expect("static root path");
        let root_fd = unsafe {
            libc::open(
                root_name.as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
            )
        };
        if root_fd < 0 {
            return Err("failed to retain device lock root authority".to_string());
        }
        let mut current = unsafe { File::from_raw_fd(root_fd) };
        validate_ancestor(&current)?;
        for component in path.components() {
            let Component::Normal(component) = component else {
                if matches!(component, Component::RootDir) {
                    continue;
                }
                return Err("device lock app-data path is not canonical".to_string());
            };
            let next = match open_directory_at(&current, component) {
                Ok(directory) => directory,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    match create_directory_at(&current, component) {
                        Ok(()) => {}
                        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                        Err(_) => {
                            return Err(
                                "failed to create retained device lock app-data path".to_string()
                            )
                        }
                    }
                    open_directory_at(&current, component).map_err(|_| {
                        "failed to reopen retained device lock app-data path".to_string()
                    })?
                }
                Err(_) => {
                    return Err("device lock app-data path contains an unsafe node".to_string())
                }
            };
            validate_ancestor(&next)?;
            current = next;
        }
        Ok(current)
    }

    fn retain_lock_directory(app_data: &Path) -> Result<File, String> {
        let parent = retain_app_data(app_data)?;
        let component = OsStr::new(LOCK_DIRECTORY);
        let directory = match open_directory_at(&parent, component) {
            Ok(directory) => directory,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                match create_directory_at(&parent, component) {
                    Ok(()) => {}
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(_) => return Err("failed to create device lock directory".to_string()),
                }
                open_directory_at(&parent, component)
                    .map_err(|_| "failed to retain device lock directory".to_string())?
            }
            Err(_) => return Err("device lock directory is unsafe".to_string()),
        };
        let value = stat(&directory)?;
        if value.st_uid != unsafe { libc::geteuid() } || value.st_mode as u32 & 0o7777 != 0o700 {
            return Err("device lock directory is not private".to_string());
        }
        Ok(directory)
    }

    fn open_lock(directory: &File, serial: &str) -> Result<File, String> {
        let file_name = format!("{}.lock", lock_key(serial));
        let file_name = CString::new(file_name).expect("hex lock name is canonical");
        let create =
            libc::O_RDWR | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
        let mut fd =
            unsafe { libc::openat(directory.as_raw_fd(), file_name.as_ptr(), create, 0o600) };
        let created = if fd >= 0 {
            true
        } else if std::io::Error::last_os_error().kind() == std::io::ErrorKind::AlreadyExists {
            fd = unsafe {
                libc::openat(
                    directory.as_raw_fd(),
                    file_name.as_ptr(),
                    libc::O_RDWR | libc::O_NOFOLLOW | libc::O_CLOEXEC,
                )
            };
            false
        } else {
            return Err("failed to create device transaction lock".to_string());
        };
        if fd < 0 {
            return Err("failed to retain device transaction lock".to_string());
        }
        let file = unsafe { File::from_raw_fd(fd) };
        let value = stat(&file)?;
        if value.st_mode as u32 & libc::S_IFMT as u32 != libc::S_IFREG as u32
            || value.st_uid != unsafe { libc::geteuid() }
            || value.st_mode as u32 & 0o7777 != 0o600
            || value.st_nlink != 1
            || value.st_size != 0
        {
            return Err("device transaction lock has an unsafe identity".to_string());
        }
        if created {
            file.sync_all()
                .map_err(|_| "failed to synchronize device transaction lock".to_string())?;
            directory
                .sync_all()
                .map_err(|_| "failed to synchronize device lock publication".to_string())?;
        }
        Ok(file)
    }

    pub(crate) fn acquire(app_data: &Path, serial: &str) -> Result<DeviceTransactionLock, String> {
        let directory = retain_lock_directory(app_data)?;
        let file = open_lock(&directory, serial)?;
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
            let error = std::io::Error::last_os_error();
            let code = error.raw_os_error();
            if code == Some(libc::EWOULDBLOCK) || code == Some(libc::EAGAIN) {
                return Err(
                    "another installer process owns the selected device transaction".to_string(),
                );
            }
            return Err("failed to lock selected device transaction".to_string());
        }
        Ok(DeviceTransactionLock {
            _directory: directory,
            file,
        })
    }
}

#[cfg(windows)]
mod platform {
    use super::lock_key;
    use std::ffi::{c_void, OsStr};
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::ptr::{null, null_mut};

    type Handle = *mut c_void;

    #[repr(C)]
    struct SecurityAttributes {
        length: u32,
        descriptor: *mut c_void,
        inherit: i32,
    }

    const SDDL_REVISION_1: u32 = 1;
    const ERROR_ALREADY_EXISTS: u32 = 183;
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_ABANDONED_0: u32 = 0x0000_0080;
    const WAIT_TIMEOUT: u32 = 258;

    #[link(name = "advapi32")]
    extern "system" {
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            value: *const u16,
            revision: u32,
            descriptor: *mut *mut c_void,
            size: *mut u32,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateMutexW(
            attributes: *mut SecurityAttributes,
            initial_owner: i32,
            name: *const u16,
        ) -> Handle;
        fn WaitForSingleObject(handle: Handle, milliseconds: u32) -> u32;
        fn ReleaseMutex(handle: Handle) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
        fn GetLastError() -> u32;
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
    }

    pub(crate) struct DeviceTransactionLock {
        handle: Handle,
    }

    unsafe impl Send for DeviceTransactionLock {}

    impl Drop for DeviceTransactionLock {
        fn drop(&mut self) {
            unsafe {
                ReleaseMutex(self.handle);
                CloseHandle(self.handle);
            }
        }
    }

    fn wide(value: &OsStr) -> Vec<u16> {
        value.encode_wide().chain(std::iter::once(0)).collect()
    }

    pub(crate) fn acquire(_app_data: &Path, serial: &str) -> Result<DeviceTransactionLock, String> {
        // Protected DACL grants access only through the object's owner-rights
        // SID. The kernel object name has no filesystem/reparse traversal.
        let sddl = wide(OsStr::new("D:P(A;;GA;;;OW)"));
        let mut descriptor = null_mut();
        if unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                null_mut(),
            )
        } == 0
        {
            return Err("failed to build owner-only device lock DACL".to_string());
        }
        let mut attributes = SecurityAttributes {
            length: std::mem::size_of::<SecurityAttributes>() as u32,
            descriptor,
            inherit: 0,
        };
        let name = wide(OsStr::new(&format!(
            "Local\\Voboost.DeviceTransaction.{}",
            lock_key(serial)
        )));
        let handle = unsafe { CreateMutexW(&mut attributes, 1, name.as_ptr()) };
        let create_error = unsafe { GetLastError() };
        unsafe { LocalFree(descriptor) };
        if handle.is_null() {
            return Err("failed to create owner-only device transaction mutex".to_string());
        }
        let existing = create_error == ERROR_ALREADY_EXISTS;
        if existing {
            match unsafe { WaitForSingleObject(handle, 0) } {
                WAIT_OBJECT_0 | WAIT_ABANDONED_0 => {}
                WAIT_TIMEOUT => {
                    unsafe { CloseHandle(handle) };
                    return Err(
                        "another installer process owns the selected device transaction"
                            .to_string(),
                    );
                }
                _ => {
                    unsafe { CloseHandle(handle) };
                    return Err("failed to lock selected device transaction".to_string());
                }
            }
        }
        Ok(DeviceTransactionLock { handle })
    }
}

static HELD_DEVICE_KEYS: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();

struct SupervisionEntry {
    generations: usize,
    parked_lock: Option<DeviceTransactionLock>,
}

static LIVE_SUPERVISIONS: OnceLock<Mutex<HashMap<String, SupervisionEntry>>> = OnceLock::new();

/// A live adb supervisor for one serial that may outlive the Tauri command
/// future that spawned it. Mints from the process-supervision site before the
/// detached spawn; dropping the last guard of a serial also releases a parked
/// device lock that ended its command future while supervision was still
/// running (see `DeviceTransactionLock::drop`).
pub(crate) struct SerialSupervisionGuard {
    key: String,
}

impl Drop for SerialSupervisionGuard {
    fn drop(&mut self) {
        let mut release_now = None;
        if let Ok(mut live) = LIVE_SUPERVISIONS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
        {
            let Some(entry) = live.get_mut(&self.key) else {
                return;
            };
            entry.generations = entry.generations.saturating_sub(1);
            if entry.generations == 0 {
                release_now = live
                    .remove(&self.key)
                    .and_then(|mut entry| entry.parked_lock.take());
            }
        }
        // Drop outside the registry mutex: a parked lock's Drop takes the same
        // HELD_DEVICE_KEYS mutex, so keeping the registry lock here could
        // deadlock against a concurrent drop of a freshly parked lock.
        drop(release_now);
    }
}

/// Registers one more live supervisor generation for the serial-bound lock
/// key. The command future may die at any time after this returns; the
/// registry ensures the lock release is deferred to the last live supervisor.
pub(crate) fn retain_serial_supervision(serial: &str) -> SerialSupervisionGuard {
    let key = lock_key(serial);
    LIVE_SUPERVISIONS
        .get_or_init(|| Mutex::new(HashMap::new()))
        .lock()
        .map(|mut live| {
            live.entry(key.clone())
                .or_insert(SupervisionEntry {
                    generations: 0,
                    parked_lock: None,
                })
                .generations += 1;
        })
        .expect("device lock supervision registry is unavailable");
    SerialSupervisionGuard { key }
}

#[cfg(all(feature = "desktop", target_os = "macos", voboost_native_adb))]
pub(crate) fn retain_stock_observer_state(
    app_data: &Path,
    serial: &str,
) -> Result<(std::fs::File, String), String> {
    Ok((platform::retain_app_data(app_data)?, lock_key(serial)))
}

pub(crate) struct DeviceTransactionLock {
    platform: Option<platform::DeviceTransactionLock>,
    key: String,
}

impl std::fmt::Debug for DeviceTransactionLock {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("DeviceTransactionLock")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl Drop for DeviceTransactionLock {
    fn drop(&mut self) {
        // Lock-to-reap: a detached adb supervisor may still be killing the
        // process group and joining pipe readers for this serial. The flock/
        // handle authority must not pass to a second process while that
        // supervision is live, so the platform lock is parked in the
        // supervision registry and physically released by the last live
        // supervisor generation instead of right here. Without live
        // supervisors this is exactly the previous immediate release.
        let parked = LIVE_SUPERVISIONS
            .get_or_init(|| Mutex::new(HashMap::new()))
            .lock()
            .map(|mut live| match live.get_mut(&self.key) {
                Some(entry) if entry.generations > 0 => {
                    let parked = DeviceTransactionLock {
                        platform: self.platform.take(),
                        key: self.key.clone(),
                    };
                    // The parked lock carries no HELD_DEVICE_KEYS authority of
                    // its own; that entry remains until the final release.
                    entry.parked_lock = Some(parked);
                    true
                }
                _ => false,
            })
            .unwrap_or(false);
        if parked {
            return;
        }
        drop(self.platform.take());
        if let Ok(mut held) = HELD_DEVICE_KEYS
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
        {
            held.remove(&self.key);
        }
    }
}

pub(crate) fn acquire(app_data: &Path, serial: &str) -> Result<DeviceTransactionLock, String> {
    let key = lock_key(serial);
    {
        let mut held = HELD_DEVICE_KEYS
            .get_or_init(|| Mutex::new(HashSet::new()))
            .lock()
            .map_err(|_| "device transaction lock registry is unavailable".to_string())?;
        if !held.insert(key.clone()) {
            return Err(
                "the selected device transaction is already held in this process".to_string(),
            );
        }
    }
    match platform::acquire(app_data, serial) {
        Ok(platform) => Ok(DeviceTransactionLock {
            platform: Some(platform),
            key,
        }),
        Err(error) => {
            if let Ok(mut held) = HELD_DEVICE_KEYS
                .get_or_init(|| Mutex::new(HashSet::new()))
                .lock()
            {
                held.remove(&key);
            }
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HELPER_APP_DATA: &str = "VOBOOST_DEVICE_LOCK_HELPER_APP_DATA";
    const HELPER_READY: &str = "VOBOOST_DEVICE_LOCK_HELPER_READY";
    const HELPER_SERIAL: &str = "VOBOOST_DEVICE_LOCK_HELPER_SERIAL";

    struct HelperEnvironment {
        app_data: std::path::PathBuf,
        ready: std::path::PathBuf,
        serial: String,
    }

    fn helper_environment() -> Result<Option<HelperEnvironment>, String> {
        let app_data = std::env::var_os(HELPER_APP_DATA);
        let ready = std::env::var_os(HELPER_READY);
        let serial = std::env::var_os(HELPER_SERIAL);
        match (app_data, ready, serial) {
            (None, None, None) => Ok(None),
            (Some(app_data), Some(ready), Some(serial)) => Ok(Some(HelperEnvironment {
                app_data: app_data.into(),
                ready: ready.into(),
                serial: serial
                    .into_string()
                    .map_err(|_| "device lock helper serial is not UTF-8".to_string())?,
            })),
            _ => Err("device lock helper environment is partial".to_string()),
        }
    }

    #[test]
    fn lock_keys_are_device_scoped_and_canonical() {
        let first = lock_key("device-a");
        assert_eq!(first.len(), 64);
        assert!(first.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(first, lock_key("device-a"));
        assert_ne!(first, lock_key("device-b"));
    }

    #[cfg(unix)]
    #[test]
    fn same_device_conflicts_and_different_devices_can_proceed() {
        #[cfg(target_os = "macos")]
        let temporary_root = Path::new("/private/tmp");
        #[cfg(not(target_os = "macos"))]
        let temporary_root = Path::new("/tmp");
        let root = temporary_root.join(format!(
            "voboost-device-lock-test-{}-{}",
            std::process::id(),
            lock_key("test-root")
        ));
        let first = acquire(&root, "same-process-device-a").unwrap();
        let conflict = acquire(&root, "same-process-device-a").unwrap_err();
        assert!(conflict.contains("already held in this process"));
        let second = acquire(&root, "same-process-device-b").unwrap();
        drop(first);
        let resumed = acquire(&root, "same-process-device-a").unwrap();
        drop(resumed);
        drop(second);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn device_lock_child_holds_until_killed() {
        let Some(environment) =
            helper_environment().expect("invalid device lock helper environment")
        else {
            return;
        };
        let _lock = acquire(&environment.app_data, &environment.serial).unwrap();
        std::fs::write(environment.ready, b"ready").unwrap();
        loop {
            std::thread::park();
        }
    }

    #[cfg(unix)]
    #[test]
    fn killed_process_releases_device_lock_for_crash_adoption() {
        use std::process::{Command, Stdio};
        use std::time::{Duration, Instant};

        #[cfg(target_os = "macos")]
        let temporary_root = Path::new("/private/tmp");
        #[cfg(not(target_os = "macos"))]
        let temporary_root = Path::new("/tmp");
        let root = temporary_root.join(format!(
            "voboost-device-lock-process-test-{}-{}",
            std::process::id(),
            lock_key("process-root")
        ));
        std::fs::create_dir(&root).unwrap();
        let app_data = root.join("app-data");
        let ready = root.join("ready");
        // The child-holds helper runs via the test harness of whichever binary
        // includes this module: the shared library names it
        // `commands::device_lock::tests::…`, the standalone CLI bin names it
        // `device_lock::tests::…` (its `module_path!()` still carries a crate
        // name prefix the bin harness does not use in test selectors).
        // Derive the selector from the module path, trimming that prefix so
        // both containers spawn the real helper test.
        let module_path = module_path!();
        let selector = ["voboost_installer_lib::", "voboost_installer_cli::"]
            .iter()
            .find_map(|crate_prefix| module_path.strip_prefix(crate_prefix))
            .unwrap_or(module_path);
        let helper_test = [
            "--exact".to_string(),
            format!("{selector}::device_lock_child_holds_until_killed"),
            "--nocapture".to_string(),
        ];
        let partial = Command::new(std::env::current_exe().unwrap())
            .args(helper_test.clone())
            .env_remove(HELPER_APP_DATA)
            .env_remove(HELPER_READY)
            .env_remove(HELPER_SERIAL)
            .env(HELPER_APP_DATA, &app_data)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap();
        assert!(
            !partial.success(),
            "partial helper environment was accepted"
        );
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(helper_test)
            .env_remove(HELPER_APP_DATA)
            .env_remove(HELPER_READY)
            .env_remove(HELPER_SERIAL)
            .env(HELPER_APP_DATA, &app_data)
            .env(HELPER_READY, &ready)
            .env(HELPER_SERIAL, "killed-process-device-a")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !ready.exists() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(ready.exists(), "child failed to acquire the device lock");
        let conflict = acquire(&app_data, "killed-process-device-a").unwrap_err();
        assert!(conflict.contains("another installer process"));
        child.kill().unwrap();
        child.wait().unwrap();
        let resumed = acquire(&app_data, "killed-process-device-a").unwrap();
        drop(resumed);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn windows_contract_is_pathless_owner_only_and_nonblocking() {
        let source = include_str!("device_lock.rs");
        assert!(source.contains("D:P(A;;GA;;;OW)"));
        assert!(source.contains("CreateMutexW"));
        assert!(source.contains("WaitForSingleObject(handle, 0)"));
        assert!(source.contains("ERROR_ALREADY_EXISTS"));
        assert!(source.contains("WAIT_OBJECT_0 | WAIT_ABANDONED_0"));
        let create = source.find("CreateMutexW(&mut attributes").unwrap();
        let capture = source[create..].find("let create_error =").unwrap();
        let free = source[create..].find("LocalFree(descriptor)").unwrap();
        assert!(capture < free);
    }
}
