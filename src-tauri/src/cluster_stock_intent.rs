//! Per-device recovery intent for the exact stock observer upload.
use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::MetadataExt;

const INVALID: &str = "QNX stock observer pending intent is unavailable or unsafe";

pub(super) struct Intent {
    directory: File,
    pending: CString,
    temporary: CString,
}

impl Intent {
    pub(super) fn open(app_data: &File, key: &str) -> Result<Self, String> {
        if !valid_nonce(key) {
            return Err(INVALID.into());
        }
        let name = c"qnx-stock-observer";
        let made = unsafe { libc::mkdirat(app_data.as_raw_fd(), name.as_ptr(), 0o700) };
        if made != 0 && io::Error::last_os_error().kind() != io::ErrorKind::AlreadyExists {
            return Err(INVALID.into());
        }
        let directory =
            open_at(app_data, name, libc::O_RDONLY | libc::O_DIRECTORY).map_err(|_| INVALID)?;
        let metadata = directory.metadata().map_err(|_| INVALID)?;
        if metadata.uid() != unsafe { libc::geteuid() } || metadata.mode() & 0o7777 != 0o700 {
            return Err(INVALID.into());
        }
        app_data.sync_all().map_err(|_| INVALID)?;
        Ok(Self {
            directory,
            pending: CString::new(format!("{key}.pending")).map_err(|_| INVALID)?,
            temporary: CString::new(format!("{key}.new")).map_err(|_| INVALID)?,
        })
    }

    pub(super) fn load(&self) -> Result<Option<String>, String> {
        let Some(file) = self.open_private(&self.pending)? else {
            return Ok(None);
        };
        let mut nonce = String::new();
        file.take(65)
            .read_to_string(&mut nonce)
            .map_err(|_| INVALID)?;
        if !valid_nonce(&nonce) {
            return Err(INVALID.into());
        }
        Ok(Some(nonce))
    }

    /// The caller owns the cross-process device transaction lock. Only the
    /// fixed pending name authorizes remote recovery. An interrupted local
    /// write can leave a scratch file, but no upload preceded publication.
    pub(super) fn store(&self, nonce: &str) -> Result<(), String> {
        if !valid_nonce(nonce) || self.load()?.is_some() {
            return Err(INVALID.into());
        }
        if self.open_private(&self.temporary)?.is_some() {
            self.unlink(&self.temporary)?;
        }
        let mut file = open_at(
            &self.directory,
            &self.temporary,
            libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL,
        )
        .map_err(|_| INVALID)?;
        private_file(&file)?;
        file.write_all(nonce.as_bytes()).map_err(|_| INVALID)?;
        file.sync_all().map_err(|_| INVALID)?;
        let fd = self.directory.as_raw_fd();
        if unsafe { libc::renameat(fd, self.temporary.as_ptr(), fd, self.pending.as_ptr()) } != 0 {
            return Err(INVALID.into());
        }
        self.directory.sync_all().map_err(|_| INVALID.into())
    }

    pub(super) fn clear(&self, nonce: &str) -> Result<(), String> {
        if self.load()?.as_deref() != Some(nonce) {
            return Err(INVALID.into());
        }
        self.unlink(&self.pending)?;
        self.directory.sync_all().map_err(|_| INVALID.into())
    }

    fn open_private(&self, name: &CStr) -> Result<Option<File>, String> {
        match open_at(&self.directory, name, libc::O_RDONLY) {
            Ok(file) => {
                private_file(&file)?;
                Ok(Some(file))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(_) => Err(INVALID.into()),
        }
    }

    fn unlink(&self, name: &CStr) -> Result<(), String> {
        if unsafe { libc::unlinkat(self.directory.as_raw_fd(), name.as_ptr(), 0) } != 0 {
            return Err(INVALID.into());
        }
        Ok(())
    }
}

fn open_at(parent: &File, name: &CStr, flags: libc::c_int) -> io::Result<File> {
    let fd = unsafe {
        libc::openat(
            parent.as_raw_fd(),
            name.as_ptr(),
            flags | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
            0o600,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn private_file(file: &File) -> Result<(), String> {
    let metadata = file.metadata().map_err(|_| INVALID)?;
    if !metadata.is_file()
        || metadata.uid() != unsafe { libc::geteuid() }
        || metadata.mode() & 0o7777 != 0o600
        || metadata.nlink() != 1
    {
        return Err(INVALID.into());
    }
    Ok(())
}

fn valid_nonce(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
