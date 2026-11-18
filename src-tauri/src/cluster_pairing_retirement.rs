//! Retire only this invocation's acknowledged bootstrap credentials.
//! Preserve unresolved credentials when a new installation starts on a verified stock device.
use std::{
    collections::BTreeSet,
    ffi::{CStr, CString},
    fs::File,
    os::fd::{AsRawFd, FromRawFd},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::Path,
};

const FILES: &[(&str, &[&str])] = &[
    ("", &["config.json"]),
    (
        "android",
        &["device-signing.seed", "provision.json", "transport.p12"],
    ),
    (
        "native",
        &[
            "client-ca.crt",
            "qnx-signing.seed",
            "server.crt",
            "server.key",
        ],
    ),
];
const FAILURE: &str = "Cluster installation acknowledged but private host pairing retirement failed; retained state requires reconciliation";
type Result<T> = std::result::Result<T, String>;
fn fail<T>() -> Result<T> {
    Err(FAILURE.into())
}
fn name(value: &str) -> CString {
    CString::new(value).expect("fixed basename")
}
fn open_at(parent: &File, entry: &str) -> Result<File> {
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name(entry).as_ptr(),
            libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return fail();
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}
fn stat_at(parent: &File, entry: &str) -> Result<libc::stat> {
    let mut value = std::mem::MaybeUninit::uninit();
    if unsafe {
        libc::fstatat(
            parent.as_raw_fd(),
            name(entry).as_ptr(),
            value.as_mut_ptr(),
            libc::AT_SYMLINK_NOFOLLOW,
        )
    } != 0
    {
        return fail();
    }
    Ok(unsafe { value.assume_init() })
}
fn same(a: &libc::stat, b: &libc::stat) -> bool {
    a.st_dev == b.st_dev
        && a.st_ino == b.st_ino
        && a.st_uid == b.st_uid
        && a.st_mode == b.st_mode
        && a.st_nlink == b.st_nlink
}
fn same_directory(a: &libc::stat, b: &libc::stat) -> bool {
    a.st_dev == b.st_dev && a.st_ino == b.st_ino && a.st_uid == b.st_uid && a.st_mode == b.st_mode
}
fn descriptor_matches(file: &File, identity: &libc::stat) -> Result<()> {
    let mut value = std::mem::MaybeUninit::uninit();
    if unsafe { libc::fstat(file.as_raw_fd(), value.as_mut_ptr()) } != 0
        || !same(&unsafe { value.assume_init() }, identity)
    {
        return fail();
    }
    Ok(())
}
fn private(value: &libc::stat, directory: bool) -> bool {
    value.st_uid == unsafe { libc::geteuid() }
        && value.st_mode & libc::S_IFMT
            == if directory {
                libc::S_IFDIR
            } else {
                libc::S_IFREG
            }
        && value.st_mode & 0o7777 == if directory { 0o700 } else { 0o600 }
        && (directory || value.st_nlink == 1)
}
fn entries(dir: &File) -> Result<BTreeSet<Vec<u8>>> {
    let duplicate = unsafe { libc::dup(dir.as_raw_fd()) };
    if duplicate < 0 {
        return fail();
    }
    let stream = unsafe { libc::fdopendir(duplicate) };
    if stream.is_null() {
        unsafe {
            libc::close(duplicate);
        }
        return fail();
    }
    unsafe {
        libc::rewinddir(stream);
    }
    let mut names = BTreeSet::new();
    loop {
        let next = unsafe { libc::readdir(stream) };
        if next.is_null() {
            break;
        }
        let bytes = unsafe { CStr::from_ptr((*next).d_name.as_ptr()) }.to_bytes();
        if bytes != b"." && bytes != b".." {
            names.insert(bytes.to_vec());
        }
    }
    if unsafe { libc::closedir(stream) } != 0 {
        return fail();
    }
    Ok(names)
}
fn expected(values: &[&str]) -> BTreeSet<Vec<u8>> {
    values.iter().map(|v| v.as_bytes().to_vec()).collect()
}

pub(crate) struct Retirement {
    parent: File,
    root: File,
    basename: CString,
    root_identity: libc::stat,
    directories: Vec<(String, File, libc::stat)>,
    files: Vec<(usize, String, libc::stat)>,
}
impl Retirement {
    /// Pin an exclusively generated tree, or a retained tree whose exact
    /// protected pairing has been independently reconciled before uninstall.
    /// Capture itself never removes files; an error/drop retains all credentials.
    pub(crate) fn capture(path: &Path) -> Result<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        let basename =
            CString::new(path.file_name().ok_or(FAILURE)?.as_bytes()).map_err(|_| FAILURE)?;
        let parent = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(path.parent().ok_or(FAILURE)?)
            .map_err(|_| FAILURE)?;
        let parent_meta = parent.metadata().map_err(|_| FAILURE)?;
        if parent_meta.uid() != unsafe { libc::geteuid() } || parent_meta.mode() & 0o7777 != 0o700 {
            return fail();
        }
        let basename_str = basename.to_str().map_err(|_| FAILURE)?;
        let root_identity = stat_at(&parent, basename_str)?;
        if !private(&root_identity, true) {
            return fail();
        }
        let root = open_at(&parent, basename_str)?;
        descriptor_matches(&root, &root_identity)?;
        let mut result = Self {
            parent,
            root,
            basename,
            root_identity,
            directories: Vec::new(),
            files: Vec::new(),
        };
        for (index, (subdir, names)) in FILES.iter().enumerate() {
            let dir = if subdir.is_empty() {
                result.root.try_clone().map_err(|_| FAILURE)?
            } else {
                open_at(&result.root, subdir)?
            };
            let identity = if subdir.is_empty() {
                result.root_identity
            } else {
                stat_at(&result.root, subdir)?
            };
            if !private(&identity, true) {
                return fail();
            }
            descriptor_matches(&dir, &identity)?;
            let wanted = if subdir.is_empty() {
                expected(&["config.json", "android", "native"])
            } else {
                expected(names)
            };
            if entries(&dir)? != wanted {
                return fail();
            }
            for entry in *names {
                let identity = stat_at(&dir, entry)?;
                if !private(&identity, false) {
                    return fail();
                }
                result.files.push((index, (*entry).into(), identity));
            }
            result.directories.push(((*subdir).into(), dir, identity));
        }
        Ok(result)
    }
    fn validate(&self) -> Result<()> {
        if !same(
            &stat_at(&self.parent, self.basename.to_str().map_err(|_| FAILURE)?)?,
            &self.root_identity,
        ) {
            return fail();
        }
        // Validate the complete tree before deleting any byte. All later operations
        // are relative to retained descriptors, not paths that may be redirected.
        for (subdir, dir, identity) in &self.directories {
            if !subdir.is_empty() && !same(&stat_at(&self.root, subdir)?, identity) {
                return fail();
            }
            let names = FILES
                .iter()
                .find(|(name, _)| name == subdir)
                .ok_or(FAILURE)?
                .1;
            let wanted = if subdir.is_empty() {
                expected(&["config.json", "android", "native"])
            } else {
                expected(names)
            };
            if entries(dir)? != wanted {
                return fail();
            }
        }
        for (index, entry, identity) in &self.files {
            if !same(&stat_at(&self.directories[*index].1, entry)?, identity) {
                return fail();
            }
        }
        Ok(())
    }

    /// A stock device admits a fresh installation without claiming that the old
    /// pairing has a signed removal receipt. Keep every prior credential intact.
    pub(crate) fn preserve(self, boot_id: &str) -> Result<()> {
        if boot_id.len() != 36
            || !boot_id.bytes().enumerate().all(|(i, byte)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    byte == b'-'
                } else {
                    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
                }
            })
        {
            return fail();
        }
        self.validate()?;
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(|_| FAILURE)?;
        let target = name(&format!(
            "{}-unconfirmed-{boot_id}-{}",
            self.basename.to_str().map_err(|_| FAILURE)?,
            hex::encode(nonce)
        ));
        if unsafe {
            libc::renameatx_np(
                self.parent.as_raw_fd(),
                self.basename.as_ptr(),
                self.parent.as_raw_fd(),
                target.as_ptr(),
                libc::RENAME_EXCL,
            )
        } != 0
        {
            return fail();
        }
        self.parent.sync_all().map_err(|_| FAILURE)?;
        if !same(
            &stat_at(&self.parent, target.to_str().map_err(|_| FAILURE)?)?,
            &self.root_identity,
        ) {
            return fail();
        }
        Ok(())
    }

    /// Caller must have durable Android authority, verified native Pending and
    /// finish ACK, or a completed verified uninstall with every absence check.
    pub(crate) fn retire(self) -> Result<()> {
        self.validate()?;
        for (index, entry, identity) in &self.files {
            let dir = &self.directories[*index].1;
            if !same(&stat_at(dir, entry)?, identity)
                || unsafe { libc::unlinkat(dir.as_raw_fd(), name(entry).as_ptr(), 0) } != 0
            {
                return fail();
            }
        }
        for (subdir, dir, identity) in self.directories.iter().rev() {
            dir.sync_all().map_err(|_| FAILURE)?;
            if !subdir.is_empty()
                && (!same_directory(&stat_at(&self.root, subdir)?, identity)
                    || unsafe {
                        libc::unlinkat(
                            self.root.as_raw_fd(),
                            name(subdir).as_ptr(),
                            libc::AT_REMOVEDIR,
                        )
                    } != 0)
            {
                return fail();
            }
        }
        self.root.sync_all().map_err(|_| FAILURE)?;
        let final_root = stat_at(&self.parent, self.basename.to_str().map_err(|_| FAILURE)?)?;
        if final_root.st_dev != self.root_identity.st_dev
            || final_root.st_ino != self.root_identity.st_ino
            || !private(&final_root, true)
        {
            return fail();
        }
        if unsafe {
            libc::unlinkat(
                self.parent.as_raw_fd(),
                self.basename.as_ptr(),
                libc::AT_REMOVEDIR,
            )
        } != 0
        {
            return fail();
        }
        self.parent.sync_all().map_err(|_| FAILURE)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::unix::fs::{symlink, DirBuilderExt, OpenOptionsExt, PermissionsExt},
    };
    struct Fixture(std::path::PathBuf);
    impl Fixture {
        fn new() -> Self {
            let base =
                Path::new(env!("CARGO_MANIFEST_DIR")).join("target/pairing-retirement-tests");
            fs::create_dir_all(&base).unwrap();
            let mut random = [0u8; 16];
            getrandom::fill(&mut random).unwrap();
            let root = base.join(hex::encode(random));
            fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
            let pair = root.join("pair");
            fs::DirBuilder::new().mode(0o700).create(&pair).unwrap();
            for (subdir, names) in FILES {
                let dir = pair.join(subdir);
                if !subdir.is_empty() {
                    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
                }
                for entry in *names {
                    fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .mode(0o600)
                        .open(dir.join(entry))
                        .unwrap();
                }
            }
            Self(root)
        }
        fn pair(&self) -> std::path::PathBuf {
            self.0.join("pair")
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).unwrap();
        }
    }
    #[test]
    fn exact_generated_tree_retires_and_allows_new_pairing() {
        let fixture = Fixture::new();
        Retirement::capture(&fixture.pair())
            .unwrap()
            .retire()
            .unwrap();
        assert!(!fixture.pair().exists());
        fs::create_dir(fixture.pair()).unwrap();
    }
    #[test]
    fn dropping_capture_preserves_all_credentials_on_prior_failure() {
        let fixture = Fixture::new();
        drop(Retirement::capture(&fixture.pair()).unwrap());
        assert!(fixture.pair().join("native/server.key").exists());
        assert!(fixture.pair().join("android/device-signing.seed").exists());
    }

    #[test]
    fn verified_stock_reinstall_preserves_credentials_and_frees_only_the_active_slot() {
        let fixture = Fixture::new();
        let original = fs::read(fixture.pair().join("native/server.key")).unwrap();
        let boot = "10000000-0000-0000-0000-000000000001";
        Retirement::capture(&fixture.pair())
            .unwrap()
            .preserve(boot)
            .unwrap();
        let archived = fs::read_dir(&fixture.0)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert!(!fixture.pair().exists());
        assert_eq!(
            fs::read(archived.join("native/server.key")).unwrap(),
            original
        );
        assert!(archived.join("android/device-signing.seed").exists());
        fs::DirBuilder::new()
            .mode(0o700)
            .create(fixture.pair())
            .unwrap();
    }

    #[test]
    fn same_boot_stock_preservation_keeps_prior_archive_and_frees_active_slot() {
        let fixture = Fixture::new();
        let boot = "10000000-0000-0000-0000-000000000001";
        let archived = fixture.0.join(format!(
            "{}-unconfirmed-{boot}",
            fixture.pair().file_name().unwrap().to_str().unwrap()
        ));
        fs::create_dir(&archived).unwrap();
        fs::write(archived.join("previous"), b"keep").unwrap();
        Retirement::capture(&fixture.pair())
            .unwrap()
            .preserve(boot)
            .unwrap();
        assert!(!fixture.pair().exists());
        assert_eq!(fs::read(archived.join("previous")).unwrap(), b"keep");
        assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 2);
    }
    #[test]
    fn foreign_entry_after_capture_preserves_every_known_file() {
        let fixture = Fixture::new();
        let retirement = Retirement::capture(&fixture.pair()).unwrap();
        fs::write(fixture.pair().join("unknown"), b"keep").unwrap();
        assert!(retirement.retire().is_err());
        assert!(fixture.pair().join("config.json").exists());
        assert!(fixture.pair().join("native/server.key").exists());
    }
    #[test]
    fn refuses_symlink_hardlink_and_public_credentials_before_any_deletion() {
        for variant in 0..3 {
            let fixture = Fixture::new();
            let retirement = Retirement::capture(&fixture.pair()).unwrap();
            let target = fixture.pair().join("native/server.key");
            match variant {
                0 => {
                    fs::remove_file(&target).unwrap();
                    symlink("server.crt", &target).unwrap();
                }
                1 => fs::hard_link(&target, fixture.0.join("outside")).unwrap(),
                _ => fs::set_permissions(&target, fs::Permissions::from_mode(0o644)).unwrap(),
            }
            assert!(retirement.retire().is_err());
            assert!(fixture.pair().join("config.json").exists());
        }
    }
    #[test]
    fn replaced_root_is_never_deleted_or_followed() {
        let fixture = Fixture::new();
        let retirement = Retirement::capture(&fixture.pair()).unwrap();
        fs::rename(fixture.pair(), fixture.0.join("original")).unwrap();
        fs::DirBuilder::new()
            .mode(0o700)
            .create(fixture.pair())
            .unwrap();
        assert!(retirement.retire().is_err());
        assert!(fixture.pair().exists());
        assert!(fixture.0.join("original/config.json").exists());
    }
}
