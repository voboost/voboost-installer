//! Closed CLI-only acceptance hold. No device commands or paths are accepted here.
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::time::{Duration, Instant};
pub const HOLD_BUDGET: Duration = Duration::from_secs(900);
const MAX_LINE: usize = 1024;
const PREFIX: &str = "VBI_CACHE_RECOVERY_BOOT|";
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Identity {
    pub schema_version: u8,
    pub operation: String,
    pub attempt_token: String,
    pub prior_boot_id: String,
    pub boot_id: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Decision {
    schema_version: u8,
    operation: String,
    attempt_token: String,
    prior_boot_id: String,
    boot_id: String,
    decision: String,
}
fn uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}
impl Identity {
    pub fn new(prior: &str, boot: &str) -> Result<Self, String> {
        if !uuid(prior) || !uuid(boot) || prior == boot {
            return Err("cache recovery boot identity invalid".into());
        }
        let mut nonce = [0u8; 32];
        getrandom::fill(&mut nonce).map_err(|_| "cannot allocate recovery acceptance identity")?;
        Ok(Self {
            schema_version: 1,
            operation: "cache-recovery-boot".into(),
            attempt_token: hex::encode(nonce),
            prior_boot_id: prior.into(),
            boot_id: boot.into(),
        })
    }
    pub fn event(&self) -> Result<String, String> {
        let mut row = serde_json::to_value(self).map_err(|_| "cannot encode recovery identity")?;
        row["state"] = "waiting".into();
        Ok(format!("{PREFIX}{row}\n"))
    }
    pub fn accept(&self, line: &[u8]) -> Result<(), String> {
        if line.len() > MAX_LINE || line.last() != Some(&b'\n') {
            return Err("cache recovery ACK is not one bounded line".into());
        }
        let d: Decision =
            serde_json::from_slice(line).map_err(|_| "cache recovery ACK schema invalid")?;
        if d.schema_version != self.schema_version
            || d.operation != self.operation
            || d.attempt_token != self.attempt_token
            || d.prior_boot_id != self.prior_boot_id
            || d.boot_id != self.boot_id
        {
            return Err("cache recovery ACK identity differs".into());
        }
        if d.decision != "accept" {
            return Err("cache recovery boot rejected".into());
        }
        Ok(())
    }
}
#[cfg(unix)]
fn read_fd(fd_number: i32, deadline: Instant) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    loop {
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or("cache recovery acceptance deadline expired")?;
        let mut fd = libc::pollfd {
            fd: fd_number,
            events: libc::POLLIN,
            revents: 0,
        };
        let result = unsafe {
            libc::poll(
                &mut fd,
                1,
                remaining.as_millis().max(1).min(i32::MAX as u128) as i32,
            )
        };
        if result < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return Err("cache recovery ACK poll failed".into());
        }
        if result == 0 {
            return Err("cache recovery acceptance deadline expired".into());
        }
        let mut byte = 0u8;
        let count = unsafe { libc::read(fd_number, (&mut byte as *mut u8).cast(), 1) };
        if count != 1 {
            return Err("cache recovery ACK stream closed".into());
        }
        bytes.push(byte);
        if bytes.len() > MAX_LINE {
            return Err("cache recovery ACK exceeds bound".into());
        }
        if byte == b'\n' {
            return Ok(bytes);
        }
    }
}
#[cfg(unix)]
fn read_line(deadline: Instant) -> Result<Vec<u8>, String> {
    read_fd(libc::STDIN_FILENO, deadline)
}
#[cfg(not(unix))]
fn read_line(_deadline: Instant) -> Result<Vec<u8>, String> {
    Err("recovery acceptance requires Unix gate host".into())
}
pub fn hold(identity: &Identity) -> Result<(), String> {
    let deadline = Instant::now() + HOLD_BUDGET;
    let event = identity.event()?;
    let mut stderr = std::io::stderr().lock();
    stderr
        .write_all(event.as_bytes())
        .and_then(|_| stderr.flush())
        .map_err(|_| "cannot publish recovery acceptance event")?;
    drop(stderr);
    identity.accept(&read_line(deadline)?)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn id() -> Identity {
        Identity {
            schema_version: 1,
            operation: "cache-recovery-boot".into(),
            attempt_token: "a".repeat(64),
            prior_boot_id: "12345678-1234-1234-1234-123456789abc".into(),
            boot_id: "22345678-1234-1234-1234-123456789abc".into(),
        }
    }
    fn ack(i: &Identity) -> serde_json::Value {
        let mut v = serde_json::to_value(i).unwrap();
        v["decision"] = "accept".into();
        v
    }
    fn line(v: serde_json::Value) -> Vec<u8> {
        format!("{v}\n").into_bytes()
    }
    #[test]
    fn recovery_ack_exact_identity_only() {
        let i = id();
        assert!(i.accept(&line(ack(&i))).is_ok());
        for field in [
            "schemaVersion",
            "operation",
            "attemptToken",
            "priorBootId",
            "bootId",
            "decision",
        ] {
            let mut v = ack(&i);
            v[field] = "wrong".into();
            assert!(i.accept(&line(v)).is_err(), "{field}");
        }
    }
    #[test]
    fn recovery_ack_bounded_closed_schema() {
        let i = id();
        let mut v = ack(&i);
        v["serial"] = "emulator-5562".into();
        assert!(i.accept(&line(v)).is_err());
        assert!(i.accept(b"").is_err());
        assert!(i.accept(&vec![b'x'; 1025]).is_err());
        let s = String::from_utf8(line(ack(&i)))
            .unwrap()
            .replace("{", "{\"decision\":\"accept\",");
        assert!(i.accept(s.as_bytes()).is_err());
    }
    #[test]
    fn recovery_event_is_stderr_only_waiting_schema() {
        let i = id();
        let s = i.event().unwrap();
        assert!(s.starts_with(PREFIX));
        let v: serde_json::Value =
            serde_json::from_str(s.trim().strip_prefix(PREFIX).unwrap()).unwrap();
        assert_eq!(v["state"], "waiting");
        assert_eq!(v.as_object().unwrap().len(), 6);
    }
    #[test]
    fn recovery_requires_distinct_boots() {
        assert!(Identity::new("bad", "bad").is_err());
        let i = id();
        assert!(Identity::new(&i.boot_id, &i.boot_id).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn recovery_actual_pipe_eof_timeout_and_bounds() {
        fn pipe() -> [i32; 2] {
            let mut f = [0; 2];
            assert_eq!(unsafe { libc::pipe(f.as_mut_ptr()) }, 0);
            f
        }
        let f = pipe();
        unsafe {
            libc::close(f[1]);
        }
        assert!(read_fd(f[0], Instant::now() + Duration::from_millis(50))
            .unwrap_err()
            .contains("closed"));
        unsafe {
            libc::close(f[0]);
        }
        let f = pipe();
        let start = Instant::now();
        assert!(read_fd(f[0], start + Duration::from_millis(20))
            .unwrap_err()
            .contains("deadline"));
        assert!(start.elapsed() < Duration::from_secs(1));
        unsafe {
            libc::close(f[0]);
            libc::close(f[1]);
        }
        let f = pipe();
        let b = vec![b'x'; 1025];
        assert_eq!(
            unsafe { libc::write(f[1], b.as_ptr().cast(), b.len()) },
            1025
        );
        assert!(read_fd(f[0], Instant::now() + Duration::from_millis(50))
            .unwrap_err()
            .contains("bound"));
        unsafe {
            libc::close(f[0]);
            libc::close(f[1]);
        }
    }
}
