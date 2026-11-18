#[cfg(any(target_os = "macos", target_os = "windows", test))]
use sha2::{Digest, Sha256};
#[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux", test))]
use std::fs::{File, OpenOptions};
#[cfg(any(target_os = "macos", target_os = "windows", test))]
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use tauri::AppHandle;

#[cfg(all(test, target_os = "macos"))]
use super::logger;

#[cfg(any(target_os = "macos", target_os = "windows", test))]
include!(concat!(env!("OUT_DIR"), "/adb_resources.rs"));

/// Retained authority for one ADB process launch.
///
/// Packaged resources are verified through the same handles retained here.
/// macOS copies only the verified source handle into a private exact-byte
/// execution stage; Windows keeps the EXE and both required DLLs open without
/// write/delete sharing until process creation has completed. Linux retains a
/// no-follow descriptor for one fixed safe system path and executes that descriptor.
pub struct AdbExecutable {
    source_path: PathBuf,
    execution_path: PathBuf,
    #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
    _retained_files: Vec<File>,
    #[cfg(target_os = "windows")]
    dependency_directory: PathBuf,
    #[cfg(target_os = "windows")]
    windows_runtime_stage: Option<WindowsRuntimeStage>,
    #[cfg(target_os = "macos")]
    packaged_authority: Option<MacPackagedAuthority>,
    #[cfg(all(test, target_os = "macos"))]
    execution_stage: Option<MacExecutionStage>,
}

#[cfg(target_os = "macos")]
struct MacPackagedAuthority {
    directory: PathBuf,
    file: PathBuf,
    directory_device: u64,
    directory_inode: u64,
    file_device: u64,
    file_inode: u64,
    file_uid: u32,
    file_mode: u32,
}

#[cfg(target_os = "macos")]
struct MacExecutionIdentity {
    directory: PathBuf,
    directory_device: u64,
    directory_inode: u64,
    file: PathBuf,
    file_device: u64,
    file_inode: u64,
    file_uid: u32,
    file_mode: u32,
}

#[cfg(all(test, target_os = "macos"))]
struct MacExecutionStage {
    directory: PathBuf,
    file: PathBuf,
    directory_device: u64,
    directory_inode: u64,
    file_device: u64,
    file_inode: u64,
}

#[cfg(all(test, target_os = "macos"))]
impl Drop for MacExecutionStage {
    fn drop(&mut self) {
        use std::os::unix::fs::MetadataExt;

        let mut clean = true;
        if let Ok(metadata) = std::fs::symlink_metadata(&self.file) {
            if metadata.is_file()
                && metadata.dev() == self.file_device
                && metadata.ino() == self.file_inode
            {
                clean &= std::fs::remove_file(&self.file).is_ok();
            } else {
                clean = false;
            }
        }
        if let Ok(metadata) = std::fs::symlink_metadata(&self.directory) {
            if metadata.is_dir()
                && metadata.dev() == self.directory_device
                && metadata.ino() == self.directory_inode
            {
                clean &= std::fs::remove_dir(&self.directory).is_ok();
            } else {
                clean = false;
            }
        }
        if !clean {
            logger::log(
                "ERROR",
                "Private macOS ADB execution stage cleanup failed closed",
            );
        }
    }
}

impl AdbExecutable {
    #[cfg(test)]
    pub(crate) fn unverified_for_test(path: PathBuf) -> Self {
        Self {
            source_path: path.clone(),
            execution_path: path,
            #[cfg(any(target_os = "macos", target_os = "windows", target_os = "linux"))]
            _retained_files: Vec::new(),
            #[cfg(target_os = "windows")]
            dependency_directory: PathBuf::new(),
            #[cfg(target_os = "windows")]
            windows_runtime_stage: None,
            #[cfg(target_os = "macos")]
            packaged_authority: None,
            #[cfg(all(test, target_os = "macos"))]
            execution_stage: None,
        }
    }

    pub fn display_path(&self) -> &Path {
        &self.source_path
    }

    #[cfg(target_os = "macos")]
    fn mac_execution_identity(&self) -> Result<MacExecutionIdentity, String> {
        if let Some(authority) = &self.packaged_authority {
            let directory = std::fs::symlink_metadata(&authority.directory)
                .map_err(|_| "Packaged macOS Resources directory is unavailable".to_string())?;
            let file = std::fs::symlink_metadata(&authority.file)
                .map_err(|_| "Packaged macOS ADB is unavailable".to_string())?;
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            if !directory.is_dir()
                || directory.file_type().is_symlink()
                || directory.dev() != authority.directory_device
                || directory.ino() != authority.directory_inode
                || !file.is_file()
                || file.file_type().is_symlink()
                || file.dev() != authority.file_device
                || file.ino() != authority.file_inode
                || file.uid() != authority.file_uid
                || file.permissions().mode() & 0o777 != authority.file_mode
                || file.nlink() != 1
            {
                return Err("Packaged macOS ADB authority was substituted".to_string());
            }
            return Ok(MacExecutionIdentity {
                directory: authority.directory.clone(),
                directory_device: authority.directory_device,
                directory_inode: authority.directory_inode,
                file: authority.file.clone(),
                file_device: authority.file_device,
                file_inode: authority.file_inode,
                file_uid: authority.file_uid,
                file_mode: authority.file_mode,
            });
        }
        #[cfg(test)]
        if let Some(stage) = &self.execution_stage {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            let directory = std::fs::symlink_metadata(&stage.directory)
                .map_err(|_| "Verified macOS ADB execution directory is unavailable".to_string())?;
            let file = std::fs::symlink_metadata(&stage.file)
                .map_err(|_| "Verified macOS ADB execution file is unavailable".to_string())?;
            if !directory.is_dir()
                || directory.dev() != stage.directory_device
                || directory.ino() != stage.directory_inode
                || !file.is_file()
                || file.dev() != stage.file_device
                || file.ino() != stage.file_inode
                || file.permissions().mode() & 0o777 != 0o500
            {
                return Err("Verified macOS ADB execution stage was substituted".to_string());
            }
            return Ok(MacExecutionIdentity {
                directory: stage.directory.clone(),
                directory_device: stage.directory_device,
                directory_inode: stage.directory_inode,
                file: stage.file.clone(),
                file_device: stage.file_device,
                file_inode: stage.file_inode,
                file_uid: unsafe { libc::geteuid() },
                file_mode: 0o500,
            });
        }
        #[cfg(test)]
        {
            use std::os::unix::fs::{MetadataExt, PermissionsExt};
            let directory = self
                .execution_path
                .parent()
                .ok_or_else(|| "test executable has no parent".to_string())?;
            let directory_metadata = std::fs::symlink_metadata(directory)
                .map_err(|_| "test executable directory is unavailable".to_string())?;
            let file_metadata = std::fs::symlink_metadata(&self.execution_path)
                .map_err(|_| "test executable is unavailable".to_string())?;
            Ok(MacExecutionIdentity {
                directory: directory.to_path_buf(),
                directory_device: directory_metadata.dev(),
                directory_inode: directory_metadata.ino(),
                file: self.execution_path.clone(),
                file_device: file_metadata.dev(),
                file_inode: file_metadata.ino(),
                file_uid: file_metadata.uid(),
                file_mode: file_metadata.permissions().mode() & 0o777,
            })
        }
        #[cfg(not(test))]
        Err("Verified macOS ADB authority is unavailable".to_string())
    }

    pub fn command(&self) -> Result<Command, String> {
        #[cfg(target_os = "macos")]
        let mac_identity = self.mac_execution_identity()?;
        #[cfg(target_os = "windows")]
        {
            let mut command = Command::new(&self.execution_path);
            command.current_dir(&self.dependency_directory);
            command.env("NoDefaultCurrentDirectoryInExePath", "1");
            if let Some(system_root) = std::env::var_os("SystemRoot") {
                command.env("PATH", PathBuf::from(system_root).join("System32"));
            } else {
                command.env_remove("PATH");
            }
            Ok(command)
        }
        #[cfg(any(target_os = "macos", target_os = "linux"))]
        {
            let mut command = Command::new(&self.execution_path);
            #[cfg(target_os = "linux")]
            command.env_remove("PATH");
            #[cfg(target_os = "macos")]
            {
                use std::ffi::CString;
                use std::os::unix::ffi::OsStrExt;
                use std::os::unix::process::CommandExt;

                let directory = CString::new(mac_identity.directory.as_os_str().as_bytes())
                    .map_err(|_| "Invalid macOS ADB execution directory".to_string())?;
                let file = CString::new(mac_identity.file.as_os_str().as_bytes())
                    .map_err(|_| "Invalid macOS ADB execution file".to_string())?;
                let directory_device = mac_identity.directory_device;
                let directory_inode = mac_identity.directory_inode;
                let file_device = mac_identity.file_device;
                let file_inode = mac_identity.file_inode;
                let file_uid = mac_identity.file_uid;
                let file_mode = mac_identity.file_mode;
                unsafe {
                    command.pre_exec(move || {
                        let mut directory_stat = std::mem::MaybeUninit::<libc::stat>::uninit();
                        let mut file_stat = std::mem::MaybeUninit::<libc::stat>::uninit();
                        if libc::lstat(directory.as_ptr(), directory_stat.as_mut_ptr()) != 0
                            || libc::lstat(file.as_ptr(), file_stat.as_mut_ptr()) != 0
                        {
                            return Err(std::io::Error::last_os_error());
                        }
                        let directory_stat = directory_stat.assume_init();
                        let file_stat = file_stat.assume_init();
                        let valid = directory_stat.st_dev as u64 == directory_device
                            && directory_stat.st_ino == directory_inode
                            && directory_stat.st_mode & libc::S_IFMT == libc::S_IFDIR
                            && file_stat.st_dev as u64 == file_device
                            && file_stat.st_ino == file_inode
                            && file_stat.st_mode & libc::S_IFMT == libc::S_IFREG
                            && file_stat.st_nlink == 1
                            && file_stat.st_uid == file_uid
                            && file_stat.st_mode as u32 & 0o777 == file_mode;
                        if valid {
                            Ok(())
                        } else {
                            Err(std::io::Error::from_raw_os_error(libc::EPERM))
                        }
                    });
                }
            }
            Ok(command)
        }
    }
}

#[cfg(target_os = "windows")]
struct WindowsRuntimeStage {
    directory: PathBuf,
}

#[cfg(target_os = "windows")]
impl Drop for WindowsRuntimeStage {
    fn drop(&mut self) {
        for name in ["AdbWinApi.dll", "AdbWinUsbApi.dll", "adb.exe"] {
            let _ = std::fs::remove_file(self.directory.join(name));
        }
        let _ = std::fs::remove_dir(&self.directory);
    }
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
#[derive(Clone, Copy)]
struct ExpectedResource {
    relative_path: &'static str,
    size: u64,
    sha256: [u8; 32],
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
fn expected_resource(relative_path: &str) -> Result<ExpectedResource, String> {
    if PACKAGED_ADB_TARGET != std::env::consts::OS {
        return Err(
            "Packaged ADB manifest target does not match this operating system".to_string(),
        );
    }
    PACKAGED_ADB_FILES
        .iter()
        .find(|(path, _, _)| *path == relative_path)
        .map(|(path, size, sha256)| ExpectedResource {
            relative_path: path,
            size: *size,
            sha256: *sha256,
        })
        .ok_or_else(|| format!("Packaged ADB manifest has no entry for {relative_path}"))
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
fn verify_opened_file(
    file: &mut File,
    expected: ExpectedResource,
    require_executable: bool,
) -> Result<(), String> {
    verify_opened_file_with_hook(file, expected, require_executable, || {})
}

#[cfg(any(target_os = "macos", target_os = "windows", test))]
fn verify_opened_file_with_hook<AfterRead>(
    file: &mut File,
    expected: ExpectedResource,
    require_executable: bool,
    after_read: AfterRead,
) -> Result<(), String>
where
    AfterRead: FnOnce(),
{
    let before = file.metadata().map_err(|_| {
        format!(
            "Cannot inspect packaged ADB resource {}",
            expected.relative_path
        )
    })?;
    if !before.is_file() || before.len() != expected.size {
        return Err(format!(
            "Packaged ADB resource identity mismatch: {}",
            expected.relative_path
        ));
    }
    #[cfg(unix)]
    if require_executable {
        use std::os::unix::fs::PermissionsExt;
        if before.permissions().mode() & 0o111 == 0 {
            return Err(format!(
                "Packaged ADB resource is not executable: {}",
                expected.relative_path
            ));
        }
    }
    #[cfg(not(unix))]
    let _ = require_executable;

    file.seek(SeekFrom::Start(0)).map_err(|_| {
        format!(
            "Cannot read packaged ADB resource {}",
            expected.relative_path
        )
    })?;
    let mut digest = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|_| {
            format!(
                "Cannot read packaged ADB resource {}",
                expected.relative_path
            )
        })?;
        if count == 0 {
            break;
        }
        digest.update(&buffer[..count]);
    }
    let actual: [u8; 32] = digest.finalize().into();
    after_read();
    let after = file.metadata().map_err(|_| {
        format!(
            "Cannot re-inspect packaged ADB resource {}",
            expected.relative_path
        )
    })?;
    if actual != expected.sha256 || before.len() != after.len() {
        return Err(format!(
            "Packaged ADB resource digest mismatch: {}",
            expected.relative_path
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if before.dev() != after.dev()
            || before.ino() != after.ino()
            || before.mtime() != after.mtime()
            || before.mtime_nsec() != after.mtime_nsec()
            || before.ctime() != after.ctime()
            || before.ctime_nsec() != after.ctime_nsec()
        {
            return Err(format!(
                "Packaged ADB resource changed while being verified: {}",
                expected.relative_path
            ));
        }
    }
    file.seek(SeekFrom::Start(0)).map_err(|_| {
        format!(
            "Cannot reset packaged ADB resource {}",
            expected.relative_path
        )
    })?;
    Ok(())
}

#[cfg(all(unix, test))]
fn open_packaged_file(path: &Path, expected: ExpectedResource) -> Result<File, String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(path)
        .map_err(|_| {
            format!(
                "Packaged ADB resource is missing or unsafe: {}",
                expected.relative_path
            )
        })?;
    verify_opened_file(&mut file, expected, true)?;
    Ok(file)
}

#[cfg(all(test, target_os = "macos"))]
fn stage_mac_executable(
    source: &mut File,
    expected: ExpectedResource,
) -> Result<(File, File, MacExecutionStage), String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};

    let temporary_root = std::fs::canonicalize(std::env::temp_dir())
        .map_err(|_| "Cannot resolve the private macOS temporary directory".to_string())?;
    let temporary_metadata = std::fs::metadata(&temporary_root)
        .map_err(|_| "Cannot inspect the private macOS temporary directory".to_string())?;
    let temporary_mode = temporary_metadata.permissions().mode();
    let private_user_root =
        temporary_metadata.uid() == unsafe { libc::geteuid() } && temporary_mode & 0o022 == 0;
    let protected_shared_root = temporary_metadata.uid() == 0 && temporary_mode & 0o1000 != 0;
    if !temporary_root.is_absolute()
        || !temporary_metadata.is_dir()
        || (!private_user_root && !protected_shared_root)
    {
        return Err("The macOS temporary directory is not private to this user".to_string());
    }
    let mut random = [0_u8; 24];
    let directory = (0..32)
        .find_map(|_| {
            getrandom::fill(&mut random).ok()?;
            let name = format!("voboost-adb-{}", hex::encode(random));
            let candidate = temporary_root.join(name);
            match std::fs::create_dir(&candidate) {
                Ok(()) => Some(candidate),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => None,
                Err(_) => None,
            }
        })
        .ok_or_else(|| "Cannot create a private macOS ADB execution stage".to_string())?;
    if std::fs::set_permissions(&directory, std::fs::Permissions::from_mode(0o700)).is_err() {
        let _ = std::fs::remove_dir(&directory);
        return Err("Cannot protect the macOS ADB execution stage".to_string());
    }
    let path = directory.join("adb");
    let result = (|| {
        let directory_handle = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(&directory)
            .map_err(|_| "Cannot retain the macOS ADB execution directory".to_string())?;
        let directory_metadata = directory_handle
            .metadata()
            .map_err(|_| "Cannot inspect the macOS ADB execution directory".to_string())?;
        if !directory_metadata.is_dir()
            || directory_metadata.uid() != unsafe { libc::geteuid() }
            || directory_metadata.permissions().mode() & 0o777 != 0o700
        {
            return Err("The macOS ADB execution directory is unsafe".to_string());
        }
        let mut staged = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .mode(0o500)
            .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
            .open(&path)
            .map_err(|_| "Cannot create the macOS ADB execution file".to_string())?;
        source
            .seek(SeekFrom::Start(0))
            .map_err(|_| "Cannot reset the verified macOS ADB source".to_string())?;
        let copied = std::io::copy(source, &mut staged)
            .map_err(|_| "Cannot copy verified macOS ADB bytes".to_string())?;
        if copied != expected.size {
            return Err("Verified macOS ADB bytes changed while staging".to_string());
        }
        staged
            .set_permissions(std::fs::Permissions::from_mode(0o500))
            .map_err(|_| "Cannot make the macOS ADB execution file read-only".to_string())?;
        verify_opened_file(&mut staged, expected, true)?;
        let metadata = staged
            .metadata()
            .map_err(|_| "Cannot inspect the macOS ADB execution file".to_string())?;
        if metadata.uid() != unsafe { libc::geteuid() }
            || metadata.nlink() != 1
            || metadata.permissions().mode() & 0o777 != 0o500
        {
            return Err("The macOS ADB execution file is unsafe".to_string());
        }
        let retained = open_packaged_file(&path, expected)?;
        let retained_metadata = retained
            .metadata()
            .map_err(|_| "Cannot retain the macOS ADB execution file".to_string())?;
        if retained_metadata.dev() != metadata.dev() || retained_metadata.ino() != metadata.ino() {
            return Err("The macOS ADB execution file was substituted".to_string());
        }
        drop(staged);
        Ok((
            directory_handle,
            retained,
            MacExecutionStage {
                directory: directory.clone(),
                file: path.clone(),
                directory_device: directory_metadata.dev(),
                directory_inode: directory_metadata.ino(),
                file_device: metadata.dev(),
                file_inode: metadata.ino(),
            },
        ))
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir(&directory);
    }
    result
}

#[cfg(target_os = "windows")]
fn open_packaged_file(path: &Path, expected: ExpectedResource) -> Result<File, String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;

    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN)
        .open(path)
        .map_err(|_| {
            format!(
                "Packaged ADB resource is missing or locked: {}",
                expected.relative_path
            )
        })?;
    let metadata = file.metadata().map_err(|_| {
        format!(
            "Cannot inspect packaged ADB resource {}",
            expected.relative_path
        )
    })?;
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(format!(
            "Packaged ADB resource is a reparse point: {}",
            expected.relative_path
        ));
    }
    verify_opened_file(&mut file, expected, false)?;
    Ok(file)
}

#[cfg(target_os = "windows")]
fn open_packaged_directory(path: &Path) -> Result<File, String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;

    let directory = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| "Packaged Windows ADB directory is missing or locked".to_string())?;
    let metadata = directory
        .metadata()
        .map_err(|_| "Cannot inspect packaged Windows ADB directory".to_string())?;
    if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("Packaged Windows ADB directory is unsafe".to_string());
    }
    Ok(directory)
}

#[cfg(target_os = "windows")]
fn open_extracted_windows_file(path: &Path) -> Result<File, String> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_SEQUENTIAL_SCAN: u32 = 0x0800_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;

    let mut file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_SEQUENTIAL_SCAN)
        .open(path)
        .map_err(|_| "Extracted Windows ADB file is unavailable".to_string())?;
    let metadata = file
        .metadata()
        .map_err(|_| "Cannot inspect extracted Windows ADB file".to_string())?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err("Extracted Windows ADB file is unsafe".to_string());
    }
    Ok(file)
}

/// Pick the macOS ADB binary that matches the running host architecture.
///
/// Each macOS package contains only the ADB binary for its own architecture.
#[cfg(test)]
fn mac_adb_filename_for_arch(architecture: &str) -> Result<&'static str, String> {
    match architecture {
        "aarch64" => Ok("adb_arm"),
        "x86_64" => Ok("adb_x86"),
        _ => Err(format!(
            "Unsupported macOS architecture for packaged ADB: {architecture}"
        )),
    }
}

#[cfg(test)]
fn select_mac_adb(staged: &Path, primary_name: &'static str) -> Result<PathBuf, String> {
    let primary = staged.join(primary_name);
    match std::fs::symlink_metadata(&primary) {
        Ok(_) => Ok(primary),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("ADB not found at: {primary:?}"))
        }
        Err(_) => Err(format!("Cannot inspect packaged ADB at: {:?}", primary)),
    }
}

#[cfg(any(target_os = "macos", test))]
fn mac_bundle_resources_from_executable(executable: &Path) -> Result<PathBuf, String> {
    let macos = executable
        .parent()
        .ok_or_else(|| "macOS executable has no parent directory".to_string())?;
    if macos.file_name().and_then(|name| name.to_str()) != Some("MacOS") {
        return Err("macOS executable is outside Contents/MacOS".to_string());
    }
    let contents = macos
        .parent()
        .ok_or_else(|| "macOS executable has no Contents directory".to_string())?;
    if contents.file_name().and_then(|name| name.to_str()) != Some("Contents") {
        return Err("macOS executable is outside an application Contents directory".to_string());
    }
    Ok(contents.join("Resources"))
}

#[cfg(any(target_os = "macos", test))]
pub(crate) fn mac_bundle_resources_from_invocation(executable: &Path) -> Result<PathBuf, String> {
    if let Ok(resources) = mac_bundle_resources_from_executable(executable) {
        return Ok(resources);
    }
    const CLI_TARGET: &str = "Voboost Installer.app/Contents/MacOS/voboost-installer";
    if executable.file_name().and_then(|name| name.to_str()) != Some("voboost-installer") {
        return Err("macOS executable is outside the Voboost Installer bundle".to_string());
    }
    let link = std::fs::symlink_metadata(executable)
        .map_err(|_| "Cannot inspect the macOS CLI invocation path".to_string())?;
    if !link.file_type().is_symlink()
        || std::fs::read_link(executable).ok().as_deref() != Some(Path::new(CLI_TARGET))
    {
        return Err("macOS CLI link target differs".to_string());
    }
    let root = executable
        .parent()
        .ok_or_else(|| "macOS CLI link has no image root".to_string())?;
    let target = root.join(CLI_TARGET);
    let target_metadata = std::fs::symlink_metadata(&target)
        .map_err(|_| "macOS CLI target is missing".to_string())?;
    if !target_metadata.is_file() || target_metadata.file_type().is_symlink() {
        return Err("macOS CLI target is not a regular executable".to_string());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let invocation_metadata = std::fs::metadata(executable)
            .map_err(|_| "Cannot inspect the macOS CLI target identity".to_string())?;
        if invocation_metadata.dev() != target_metadata.dev()
            || invocation_metadata.ino() != target_metadata.ino()
        {
            return Err("macOS CLI invocation and target identities differ".to_string());
        }
    }
    mac_bundle_resources_from_executable(&target)
}

#[cfg(target_os = "macos")]
fn open_macos_packaged_adb(resources: &Path) -> Result<(File, File, MacPackagedAuthority), String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};

    let directory_path = resources.to_path_buf();
    let directory = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_DIRECTORY | libc::O_NOFOLLOW)
        .open(&directory_path)
        .map_err(|_| "Packaged macOS Resources directory is missing or unsafe".to_string())?;
    let directory_metadata = directory
        .metadata()
        .map_err(|_| "Cannot inspect packaged macOS Resources directory".to_string())?;
    let effective_uid = unsafe { libc::geteuid() };
    if !directory_metadata.is_dir()
        || (directory_metadata.uid() != 0 && directory_metadata.uid() != effective_uid)
        || directory_metadata.permissions().mode() & 0o022 != 0
    {
        return Err("Packaged macOS Resources directory authority is unsafe".to_string());
    }

    let file_path = resources.join("adb");
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_CLOEXEC | libc::O_NOFOLLOW)
        .open(&file_path)
        .map_err(|_| "Packaged Contents/Resources/adb is missing or unsafe".to_string())?;
    verify_opened_file(&mut file, expected_resource("adb")?, true)?;
    let metadata = file
        .metadata()
        .map_err(|_| "Cannot inspect packaged Contents/Resources/adb".to_string())?;
    let mode = metadata.permissions().mode() & 0o777;
    if !metadata.is_file()
        || (metadata.uid() != 0 && metadata.uid() != effective_uid)
        || metadata.nlink() != 1
        || mode & 0o022 != 0
        || mode & 0o111 == 0
    {
        return Err("Packaged Contents/Resources/adb authority is unsafe".to_string());
    }
    let authority = MacPackagedAuthority {
        directory: directory_path,
        file: file_path,
        directory_device: directory_metadata.dev(),
        directory_inode: directory_metadata.ino(),
        file_device: metadata.dev(),
        file_inode: metadata.ino(),
        file_uid: metadata.uid(),
        file_mode: mode,
    };
    Ok((directory, file, authority))
}

#[cfg(target_os = "macos")]
pub(crate) fn resolve_macos_bundle_resources_from_current_executable() -> Result<PathBuf, String> {
    let executable = std::env::current_exe()
        .map_err(|_| "Cannot resolve the running macOS installer executable".to_string())?;
    mac_bundle_resources_from_invocation(&executable)
}

#[cfg(target_os = "macos")]
pub(crate) fn resolve_macos_bundle_resources(app: &AppHandle) -> Result<PathBuf, String> {
    let _ = app;
    resolve_macos_bundle_resources_from_current_executable()
}

pub fn get_adb_executable(app: &AppHandle) -> Result<AdbExecutable, String> {
    #[cfg(target_os = "linux")]
    {
        use std::os::fd::AsRawFd;
        let _ = app;
        let (adb_path, adb_file) = open_linux_system_adb()?;
        return Ok(AdbExecutable {
            source_path: adb_path,
            execution_path: PathBuf::from(format!("/proc/self/fd/{}", adb_file.as_raw_fd())),
            _retained_files: vec![adb_file],
        });
    }

    #[cfg(target_os = "windows")]
    {
        let _ = app;
        let package = crate::product_core::ExecutableArtifactSource::open_current()?;
        let dependency_directory = (0..32)
            .find_map(|_| {
                let mut random = [0_u8; 16];
                getrandom::fill(&mut random).ok()?;
                let directory =
                    std::env::temp_dir().join(format!("voboost-adb-{}", hex::encode(random)));
                match package.extract_windows_runtime(&directory) {
                    Ok(()) => Some(directory),
                    Err(_) if directory.exists() => {
                        for name in ["AdbWinApi.dll", "AdbWinUsbApi.dll", "adb.exe"] {
                            let _ = std::fs::remove_file(directory.join(name));
                        }
                        let _ = std::fs::remove_dir(&directory);
                        None
                    }
                    Err(_) => None,
                }
            })
            .ok_or_else(|| "Cannot allocate private Windows ADB runtime".to_string())?;
        let runtime_stage = WindowsRuntimeStage {
            directory: dependency_directory.clone(),
        };
        let directory_handle = open_packaged_directory(&dependency_directory)?;
        let mut retained_files = vec![directory_handle];
        for name in ["AdbWinApi.dll", "AdbWinUsbApi.dll", "adb.exe"] {
            retained_files.push(open_extracted_windows_file(
                &dependency_directory.join(name),
            )?);
        }
        let dependency_directory = std::fs::canonicalize(&dependency_directory)
            .map_err(|_| "Cannot canonicalize packaged Windows ADB directory".to_string())?;
        return Ok(AdbExecutable {
            source_path: dependency_directory.join("adb.exe"),
            execution_path: dependency_directory.join("adb.exe"),
            _retained_files: retained_files,
            dependency_directory,
            windows_runtime_stage: Some(runtime_stage),
        });
    }

    #[cfg(target_os = "macos")]
    {
        {
            let resources = resolve_macos_bundle_resources(app)?;
            let (directory, executable, packaged_authority) = open_macos_packaged_adb(&resources)?;
            let adb_path = packaged_authority.file.clone();
            Ok(AdbExecutable {
                source_path: adb_path.clone(),
                execution_path: adb_path,
                _retained_files: vec![directory, executable],
                packaged_authority: Some(packaged_authority),
                #[cfg(test)]
                execution_stage: None,
            })
        }
    }
}

/// Resolve the system `adb` on Linux.
///
/// Only fixed root-owned, non-writable system locations are accepted. The
/// retained no-follow descriptor is executed through `/proc/self/fd`, so a
/// pathname replacement cannot change the launched bytes.
///
/// On miss, returns an error whose text names the install command for the
/// major distribution families so the GUI/CLI can show an actionable message.
#[cfg(target_os = "linux")]
fn open_linux_system_adb() -> Result<(PathBuf, File), String> {
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
    for candidate in [
        "/usr/bin/adb",
        "/usr/local/bin/adb",
        "/opt/android-platform-tools/adb",
    ] {
        let p = PathBuf::from(candidate);
        let Some(parent) = p.parent() else { continue };
        let Ok(parent_metadata) = std::fs::symlink_metadata(parent) else {
            continue;
        };
        if !parent_metadata.is_dir()
            || parent_metadata.uid() != 0
            || parent_metadata.permissions().mode() & 0o022 != 0
        {
            continue;
        }
        let Ok(file) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&p)
        else {
            continue;
        };
        let metadata = file
            .metadata()
            .map_err(|_| "Cannot inspect retained Linux ADB descriptor".to_string())?;
        let mode = metadata.permissions().mode();
        if metadata.is_file()
            && metadata.uid() == 0
            && metadata.nlink() == 1
            && mode & 0o022 == 0
            && mode & 0o111 != 0
        {
            return Ok((p, file));
        }
    }

    Err(adb_install_hint())
}

/// Actionable "adb not found" message for Linux, naming the install command
/// for the major distribution families. Pure (no I/O) so it is unit-testable.
#[cfg(target_os = "linux")]
fn adb_install_hint() -> String {
    "ADB (adb) was not found on this system. Install it with your package manager:\n\
     - Debian/Ubuntu: sudo apt install android-tools-adb\n\
     - Fedora/RHEL:  sudo dnf install android-tools\n\
     - Arch:         sudo pacman -S android-tools"
        .to_string()
}

#[cfg(test)]
#[cfg(target_os = "linux")]
mod linux_tests {
    use super::*;

    #[test]
    fn test_adb_install_hint_names_distros() {
        let hint = adb_install_hint();
        assert!(hint.contains("apt install android-tools-adb"));
        assert!(hint.contains("dnf install android-tools"));
        assert!(hint.contains("pacman -S android-tools"));
    }

    #[test]
    fn linux_system_adb_resolution_precedes_fallible_resource_discovery() {
        let source = include_str!("platform.rs");
        let function = source
            .split("pub fn get_adb_executable")
            .nth(1)
            .and_then(|tail| tail.split("/// Resolve the system `adb` on Linux.").next())
            .expect("get_adb_executable source");
        let system_lookup = function.find("open_linux_system_adb()?").unwrap();
        let resource_lookup = function
            .find("let resources = resolve_macos_bundle_resources(app)?")
            .unwrap();
        assert!(system_lookup < resource_lookup);
        assert!(function[..resource_lookup].contains("#[cfg(target_os = \"linux\")]"));
        let resolver = source.split("fn open_linux_system_adb").nth(1).unwrap();
        assert!(!resolver.contains("var_os(\"PATH\")"));
        assert!(resolver.contains("O_NOFOLLOW"));
        assert!(source.contains("/proc/self/fd/"));
    }
}

#[cfg(test)]
#[cfg(unix)]
mod packaged_resource_tests {
    use super::*;
    use std::io::Write;
    use std::os::unix::fs::{symlink, PermissionsExt};
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn fixture() -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "voboost-adb-authority-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&directory).unwrap();
        directory
    }

    fn expected(relative_path: &'static str, bytes: &[u8]) -> ExpectedResource {
        ExpectedResource {
            relative_path,
            size: bytes.len() as u64,
            sha256: Sha256::digest(bytes).into(),
        }
    }

    fn executable_file(path: &Path, bytes: &[u8]) {
        std::fs::write(path, bytes).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    #[test]
    fn mac_bundle_resource_resolution_is_relocation_and_cwd_independent() {
        for root in ["/Volumes/Voboost Installer", "/private/tmp/relocated"] {
            let executable =
                PathBuf::from(root).join("Voboost Installer.app/Contents/MacOS/voboost-installer");
            assert_eq!(
                mac_bundle_resources_from_executable(&executable).unwrap(),
                PathBuf::from(root).join("Voboost Installer.app/Contents/Resources")
            );
        }
        assert!(mac_bundle_resources_from_executable(Path::new("voboost-installer")).is_err());

        let root = fixture();
        let target = root.join("Voboost Installer.app/Contents/MacOS/voboost-installer");
        std::fs::create_dir_all(target.parent().unwrap()).unwrap();
        executable_file(&target, b"installer");
        let cli = root.join("voboost-installer");
        symlink(
            "Voboost Installer.app/Contents/MacOS/voboost-installer",
            &cli,
        )
        .unwrap();
        assert_eq!(
            mac_bundle_resources_from_invocation(&cli).unwrap(),
            root.join("Voboost Installer.app/Contents/Resources")
        );
        std::fs::remove_file(&cli).unwrap();
        symlink("Voboost Installer.app/Contents/MacOS/other", &cli).unwrap();
        assert!(mac_bundle_resources_from_invocation(&cli).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn mac_production_resolver_has_one_flat_bundle_authority() {
        let source = include_str!("platform.rs");
        let resolver = source
            .split("pub fn get_adb_executable")
            .nth(1)
            .and_then(|tail| tail.split("/// Resolve the system `adb` on Linux.").next())
            .unwrap();
        assert!(resolver.contains("resolve_macos_bundle_resources(app)?"));
        assert!(resolver.contains("open_macos_packaged_adb(&resources)?"));
        assert!(!resolver.contains("resources-staged"));
        assert!(!resolver.contains("adb_arm"));
        assert!(!resolver.contains("adb_x86"));
        assert!(!resolver.contains("stage_mac_executable"));
        let mac = resolver
            .rsplit("#[cfg(target_os = \"macos\")]")
            .next()
            .unwrap();
        assert!(!mac.contains("temp_dir"));
    }

    #[cfg(all(target_os = "macos", voboost_native_adb))]
    #[test]
    fn native_mac_backend_rejects_external_adb_resources() {
        assert!(expected_resource("adb").is_err());
        let legacy = fixture();
        let resources = legacy.join("Voboost Installer.app/Contents/Resources");
        std::fs::create_dir_all(resources.join("resources-staged/mac")).unwrap();
        executable_file(&resources.join("resources-staged/mac/adb_arm"), b"legacy");
        assert!(open_macos_packaged_adb(&resources).is_err());
        std::fs::remove_dir_all(legacy).unwrap();

        let tampered = fixture();
        let resources = tampered.join("Voboost Installer.app/Contents/Resources");
        std::fs::create_dir_all(&resources).unwrap();
        executable_file(&resources.join("adb"), b"tampered");
        assert!(open_macos_packaged_adb(&resources).is_err());
        std::fs::remove_dir_all(tampered).unwrap();

        let linked = fixture();
        let resources = linked.join("Voboost Installer.app/Contents/Resources");
        std::fs::create_dir_all(&resources).unwrap();
        let target = linked.join("target");
        executable_file(&target, b"target");
        symlink(&target, resources.join("adb")).unwrap();
        assert!(open_macos_packaged_adb(&resources).is_err());
        std::fs::remove_dir_all(linked).unwrap();
    }

    #[test]
    fn mac_architecture_mapping_rejects_unsupported_hosts() {
        assert_eq!(mac_adb_filename_for_arch("aarch64").unwrap(), "adb_arm");
        assert_eq!(mac_adb_filename_for_arch("x86_64").unwrap(), "adb_x86");
        assert!(mac_adb_filename_for_arch("riscv64").is_err());
    }

    #[test]
    fn mac_selection_rejects_a_foreign_architecture_fallback() {
        let directory = fixture();
        let fallback = directory.join("adb_x86");
        executable_file(&fallback, b"attacker");

        assert!(select_mac_adb(&directory, "adb_arm").is_err());

        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn packaged_resource_rejects_symlink() {
        let directory = fixture();
        let target = directory.join("target");
        let link = directory.join("adb");
        executable_file(&target, b"trusted");
        symlink(&target, &link).unwrap();

        let error = open_packaged_file(&link, expected("mac/adb_arm", b"trusted")).unwrap_err();
        assert!(error.contains("missing or unsafe"));

        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn packaged_resource_rejects_digest_mismatch() {
        let directory = fixture();
        let path = directory.join("adb");
        executable_file(&path, b"attacker");

        let error = open_packaged_file(&path, expected("mac/adb_arm", b"trusted")).unwrap_err();
        assert!(error.contains("identity mismatch") || error.contains("digest mismatch"));

        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn retained_handle_survives_path_substitution() {
        let directory = fixture();
        let path = directory.join("adb");
        let displaced = directory.join("verified-adb");
        executable_file(&path, b"trusted");
        let mut authority = open_packaged_file(&path, expected("mac/adb_arm", b"trusted")).unwrap();

        std::fs::rename(&path, &displaced).unwrap();
        executable_file(&path, b"attacker");
        let mut retained_bytes = Vec::new();
        authority.read_to_end(&mut retained_bytes).unwrap();
        assert_eq!(retained_bytes, b"trusted");

        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn packaged_resource_detects_change_during_verification() {
        let directory = fixture();
        let path = directory.join("adb");
        executable_file(&path, b"trusted");
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .unwrap();

        let error = verify_opened_file_with_hook(
            &mut file,
            expected("mac/adb_arm", b"trusted"),
            true,
            || {
                let mut writer = OpenOptions::new().append(true).open(&path).unwrap();
                writer.write_all(b" changed").unwrap();
            },
        )
        .unwrap_err();
        assert!(error.contains("digest mismatch") || error.contains("changed while"));

        std::fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn secure_stage_remains_exact_after_bundle_path_substitution() {
        let directory = fixture();
        let path = directory.join("adb");
        let displaced = directory.join("verified-adb");
        let trusted_bytes = std::fs::read("/bin/echo").unwrap();
        executable_file(&path, &trusted_bytes);
        let mut executable =
            open_packaged_file(&path, expected("mac/adb_arm", &trusted_bytes)).unwrap();
        let (stage_directory, staged_executable, execution_stage) =
            stage_mac_executable(&mut executable, expected("mac/adb_arm", &trusted_bytes)).unwrap();
        let authority = AdbExecutable {
            source_path: path.clone(),
            execution_path: execution_stage.file.clone(),
            _retained_files: vec![executable, stage_directory, staged_executable],
            packaged_authority: None,
            execution_stage: Some(execution_stage),
        };

        std::fs::rename(&path, &displaced).unwrap();
        executable_file(&path, b"#!/bin/sh\necho attacker\n");
        let command = authority.command().unwrap();
        assert_ne!(command.get_program(), path.as_os_str());
        assert_eq!(
            Sha256::digest(std::fs::read(command.get_program()).unwrap()),
            Sha256::digest(&trusted_bytes)
        );
        assert_eq!(std::fs::read(&path).unwrap(), b"#!/bin/sh\necho attacker\n");

        std::fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn secure_stage_substitution_fails_before_process_creation() {
        let directory = fixture();
        let path = directory.join("adb");
        let trusted_bytes = std::fs::read("/bin/echo").unwrap();
        executable_file(&path, &trusted_bytes);
        let mut executable =
            open_packaged_file(&path, expected("mac/adb_arm", &trusted_bytes)).unwrap();
        let (stage_directory, staged_executable, execution_stage) =
            stage_mac_executable(&mut executable, expected("mac/adb_arm", &trusted_bytes)).unwrap();
        let staged_path = execution_stage.file.clone();
        let displaced = execution_stage.directory.join("verified-adb");
        let authority = AdbExecutable {
            source_path: path,
            execution_path: staged_path.clone(),
            _retained_files: vec![executable, stage_directory, staged_executable],
            packaged_authority: None,
            execution_stage: Some(execution_stage),
        };

        std::fs::rename(&staged_path, &displaced).unwrap();
        executable_file(&staged_path, b"#!/bin/sh\necho attacker\n");
        assert!(authority.command().is_err());

        std::fs::remove_file(&staged_path).unwrap();
        std::fs::rename(&displaced, &staged_path).unwrap();
        drop(authority);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(all(target_os = "macos", voboost_native_adb))]
    #[test]
    fn native_mac_build_has_no_packaged_adb_payload() {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources-staged");
        assert!(!root.join("adb").exists());
        assert_eq!(
            std::fs::read_to_string(root.join("adb-resources-v1.txt")).unwrap(),
            "voboost-adb-resources-v1\nplatform\tdarwin\n"
        );
    }
}

#[cfg(test)]
#[cfg(target_os = "windows")]
mod windows_packaged_resource_tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn fixture() -> PathBuf {
        let directory = std::env::temp_dir().join(format!(
            "voboost-adb-authority-{}-{}",
            std::process::id(),
            TEMP_COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&directory).unwrap();
        directory
    }

    fn expected(relative_path: &'static str, bytes: &[u8]) -> ExpectedResource {
        ExpectedResource {
            relative_path,
            size: bytes.len() as u64,
            sha256: Sha256::digest(bytes).into(),
        }
    }

    #[test]
    fn retained_windows_file_rejects_write_and_substitution() {
        let directory = fixture();
        let path = directory.join("adb.exe");
        std::fs::write(&path, b"trusted").unwrap();
        let authority = open_packaged_file(&path, expected("win/adb.exe", b"trusted")).unwrap();

        assert!(OpenOptions::new().write(true).open(&path).is_err());
        assert!(std::fs::rename(&path, directory.join("attacker.exe")).is_err());

        drop(authority);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn retained_windows_directory_rejects_path_substitution() {
        let directory = fixture();
        let authority = open_packaged_directory(&directory).unwrap();

        assert!(std::fs::rename(&directory, directory.with_extension("attacker")).is_err());

        drop(authority);
        std::fs::remove_dir_all(directory).unwrap();
    }
}
