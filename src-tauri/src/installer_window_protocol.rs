//! State machine for the installer-owned SELinux window. Transport integration
//! must abort in-flight writes when this state becomes failed.

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum WindowState {
    AwaitingReady,
    Open,
    Closing,
    Enforcing,
    Failed,
}

#[derive(Debug)]
pub(crate) struct WindowProtocol {
    state: WindowState,
}

impl WindowProtocol {
    pub(crate) fn new() -> Self {
        Self { state: WindowState::AwaitingReady }
    }

    pub(crate) fn state(&self) -> WindowState {
        self.state
    }

    pub(crate) fn begin_close(&mut self) -> Result<(), &'static str> {
        if self.state != WindowState::Open {
            self.state = WindowState::Failed;
            return Err("installer window cannot close from this state");
        }
        self.state = WindowState::Closing;
        Ok(())
    }

    pub(crate) fn line(&mut self, line: &[u8]) -> Result<(), &'static str> {
        match (self.state, line) {
            (WindowState::AwaitingReady, b"VOBOOST_INSTALLER_WINDOW_READY\n") => self.state = WindowState::Open,
            (WindowState::Closing, b"VOBOOST_INSTALLER_WINDOW_ENFORCING\n") => self.state = WindowState::Enforcing,
            (_, b"VOBOOST_INSTALLER_WINDOW_EXPIRED\n") => {
                self.state = WindowState::Failed;
                return Err("installer window expired");
            }
            (_, b"VOBOOST_INSTALLER_WINDOW_RESTORE_FAILED\n") => {
                self.state = WindowState::Failed;
                return Err("installer window restore failed");
            }
            _ => {
                self.state = WindowState::Failed;
                return Err("unexpected installer window response");
            }
        }
        Ok(())
    }

    pub(crate) fn finish(&mut self, exit_success: bool) -> Result<(), &'static str> {
        if self.state != WindowState::Enforcing || !exit_success {
            self.state = WindowState::Failed;
            return Err("installer window did not confirm Enforcing and successful exit");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn success_requires_ready_close_enforcing_and_successful_exit() {
        let mut window = WindowProtocol::new();
        assert_eq!(window.state(), WindowState::AwaitingReady);
        window.line(b"VOBOOST_INSTALLER_WINDOW_READY\n").unwrap();
        assert_eq!(window.state(), WindowState::Open);
        window.begin_close().unwrap();
        window.line(b"VOBOOST_INSTALLER_WINDOW_ENFORCING\n").unwrap();
        window.finish(true).unwrap();
    }

    #[test]
    fn expiry_or_restore_failure_never_authorizes_write_or_success() {
        for signal in [b"VOBOOST_INSTALLER_WINDOW_EXPIRED\n".as_slice(), b"VOBOOST_INSTALLER_WINDOW_RESTORE_FAILED\n".as_slice()] {
            for closing in [false, true] {
                let mut window = WindowProtocol::new();
                window.line(b"VOBOOST_INSTALLER_WINDOW_READY\n").unwrap();
                if closing { window.begin_close().unwrap(); }
                assert!(window.line(signal).is_err());
                assert_eq!(window.state(), WindowState::Failed);
                assert!(window.finish(true).is_err());
            }
        }
    }

    #[test]
    fn malformed_or_out_of_order_response_and_failed_exit_are_rejected() {
        for line in [b"VOBOOST_INSTALLER_WINDOW_READY".as_slice(), b"VOBOOST_INSTALLER_WINDOW_ENFORCING\n".as_slice(), b"garbage\n".as_slice()] {
            let mut window = WindowProtocol::new();
            assert!(window.line(line).is_err());
            assert_eq!(window.state(), WindowState::Failed);
        }
        let mut window = WindowProtocol::new();
        window.line(b"VOBOOST_INSTALLER_WINDOW_READY\n").unwrap();
        assert!(window.finish(true).is_err());
        let mut window = WindowProtocol::new();
        window.line(b"VOBOOST_INSTALLER_WINDOW_READY\n").unwrap();
        window.begin_close().unwrap();
        window.line(b"VOBOOST_INSTALLER_WINDOW_ENFORCING\n").unwrap();
        assert!(window.finish(false).is_err());
    }
}
