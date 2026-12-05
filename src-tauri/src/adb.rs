//! Direct ADB transport. Only installer-owned typed operations construct argv.
use std::collections::{BTreeMap, VecDeque};
use std::io::{self, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex, OnceLock};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, Eq, PartialEq)]
enum Target {
    Usb(Option<String>),
    Emulator { serial: String, console_port: u16 },
}
impl Target {
    fn from_device(device: Option<&str>) -> Result<Self, String> {
        let Some(serial) = device else {
            return Ok(Self::Usb(None));
        };
        let selected = crate::device_core::DeviceSerial::parse(serial.to_string())?;
        let Some(console_port) = selected.emulator_console_port() else {
            return Ok(Self::Usb(Some(selected.as_str().into())));
        };
        Ok(Self::Emulator {
            serial: serial.into(),
            console_port,
        })
    }
    fn validate_serial(&self, serial: &str) -> Result<(), String> {
        let selected = match self {
            Self::Usb(selected) => selected.as_deref(),
            Self::Emulator { serial, .. } => Some(serial.as_str()),
        };
        if selected.is_some_and(|selected| selected != serial) {
            return Err("native ADB requires the retained --device".into());
        }
        Ok(())
    }
    fn is_emulator(&self) -> bool {
        matches!(self, Self::Emulator { .. })
    }
}
static TARGET: OnceLock<Target> = OnceLock::new();

/// Called once from the validated process launch, before any ADB initialization.
pub(crate) fn select_target(device: Option<&str>) -> Result<(), String> {
    let target = Target::from_device(device)?;
    match TARGET.set(target.clone()) {
        Ok(()) => Ok(()),
        Err(_) if TARGET.get() == Some(&target) => Ok(()),
        Err(_) => Err("native ADB invocation target cannot change".into()),
    }
}
pub(crate) fn is_emulator() -> bool {
    TARGET.get().is_some_and(Target::is_emulator)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Bytes {
    data: *const u8,
    size: usize,
}
impl Bytes {
    fn new(value: &[u8]) -> Self {
        Self {
            data: value.as_ptr(),
            size: value.len(),
        }
    }
}
#[repr(C)]
struct Config {
    struct_size: u32,
    abi_version: u32,
    key_directory: Bytes,
    input: u64,
    output: u64,
    native_usb: u32,
}
#[repr(C)]
struct Event {
    struct_size: u32,
    kind: u32,
    operation: u64,
    generation: u64,
    status: i32,
    exit: i32,
    has_exit: u32,
    state: u32,
    serial: Bytes,
    model: Bytes,
    product: Bytes,
    payload: Bytes,
    private: *mut std::ffi::c_void,
}
unsafe extern "C" {
    fn vab_set_log_callback(
        callback: extern "C" fn(i32, *const std::ffi::c_char, u32, *const std::ffi::c_char),
    );
    fn vab_host_create(config: *const Config, out: *mut *mut std::ffi::c_void) -> i32;
    fn vab_host_scan(host: *mut std::ffi::c_void) -> i32;
    fn vab_host_attach_emulator(host: *mut std::ffi::c_void, console_port: u32) -> i32;
    fn vab_open(
        host: *mut std::ffi::c_void,
        serial: Bytes,
        generation: u64,
        service: u32,
        command: Bytes,
        timeout: u64,
        out: *mut u64,
    ) -> i32;
    fn vab_write(
        host: *mut std::ffi::c_void,
        operation: u64,
        bytes: Bytes,
        accepted: *mut usize,
    ) -> i32;
    fn vab_close_stdin(host: *mut std::ffi::c_void, operation: u64) -> i32;
    fn vab_cancel(host: *mut std::ffi::c_void, operation: u64) -> i32;
    fn vab_next_event(host: *mut std::ffi::c_void, wait: u64, event: *mut Event) -> i32;
    fn vab_event_release(event: *mut Event);
    fn vab_host_shutdown(host: *mut std::ffi::c_void, timeout: u64) -> i32;
    fn vab_host_destroy(host: *mut std::ffi::c_void);
    fn atexit(callback: extern "C" fn()) -> i32;
    fn _Exit(status: i32) -> !;
}

// Expected socket cleanup is diagnostic; all other warnings retain failures.
fn native_log_level(severity: i32, file: &str, message: &str) -> &'static str {
    match severity {
        0..=2 => "DEBUG",
        3 if file == "sockets.cpp"
            && matches!(
                message,
                "timeout expired while reading data after flushing socket, closing"
                    | "timeout expired while flushing socket, closing"
            ) =>
        {
            "DEBUG"
        }
        _ => "ERROR",
    }
}

extern "C" fn native_log(
    severity: i32,
    file: *const std::ffi::c_char,
    line: u32,
    message: *const std::ffi::c_char,
) {
    // The C++ logger owns both strings for this call. Never unwind across FFI.
    let _ = std::panic::catch_unwind(|| {
        let text = |value: *const std::ffi::c_char| {
            if value.is_null() {
                String::new()
            } else {
                unsafe { std::ffi::CStr::from_ptr(value) }
                    .to_string_lossy()
                    .into_owned()
            }
        };
        let file = text(file);
        let file = file.rsplit('/').next().unwrap_or(&file);
        let message = text(message);
        crate::utils::logger::log(
            native_log_level(severity, file, &message),
            &format!("ADB {file}:{line}: {message}"),
        );
    });
}

#[derive(Clone, Debug)]
pub(crate) struct Device {
    pub serial: String,
    pub state: String,
    pub model: Option<String>,
    pub product: Option<String>,
    generation: u64,
}
#[derive(Clone, Debug)]
pub(crate) struct Output {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
}
// The actor must never wait for a qconn peer or for a caller to drain stdout.
const STREAM_CAPACITY: usize = 256 * 1024;
struct StreamState {
    input: VecDeque<u8>,
    input_closed: bool,
    result: Option<Result<Output, String>>,
    output: VecDeque<u8>,
    terminal: Option<Result<(), String>>,
    native_terminal: bool,
}
struct StreamShared {
    state: Mutex<StreamState>,
    changed: Condvar,
    deadline: Instant,
    cancel: Arc<AtomicBool>,
}
impl StreamShared {
    fn finish(&self, result: Result<(), String>) {
        let mut state = self.state.lock().unwrap();
        if state.terminal.is_none() {
            state.terminal = Some(result);
        }
        self.changed.notify_all();
    }
    fn check(&self, state: &StreamState) -> io::Result<()> {
        if let Some(Err(error)) = &state.terminal {
            return Err(io::Error::other(error.clone()));
        }
        if self.cancel.load(Ordering::Acquire) {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "native ADB stream cancelled",
            ));
        }
        if Instant::now() >= self.deadline {
            self.cancel.store(true, Ordering::Release);
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                STREAM_DEADLINE_EXCEEDED,
            ));
        }
        Ok(())
    }
    fn output(&self, bytes: &[u8]) -> Result<(), String> {
        let mut state = self.state.lock().unwrap();
        if bytes.len() > STREAM_CAPACITY.saturating_sub(state.output.len()) {
            return Err("native ADB stream output exceeds bound".into());
        }
        state.output.extend(bytes);
        self.changed.notify_all();
        Ok(())
    }
    fn stop(&self) {
        self.cancel.store(true, Ordering::Release);
        self.changed.notify_all();
    }
}
pub(crate) struct StreamReader(Arc<StreamShared>);
pub(crate) struct StreamWriter(Arc<StreamShared>);
/// Retain serial supervision until the actor has consumed native termination.
pub(crate) struct StreamCompletion(Arc<StreamShared>);
impl StreamCompletion {
    #[cfg(any(test, feature = "emulator-driver"))]
    pub(crate) fn output(&self) -> Option<Result<Output, String>> {
        self.0.state.lock().unwrap().result.clone()
    }
    pub(crate) fn terminal_observed(&self) -> bool {
        self.0.state.lock().unwrap().native_terminal
    }

    pub(crate) fn wait_terminal(&self, timeout: Duration) -> Result<(), String> {
        if timeout.is_zero() || timeout > Duration::from_secs(12) {
            return Err("invalid native ADB terminal wait bound".into());
        }
        let until = Instant::now() + timeout;
        let mut state = self.0.state.lock().unwrap();
        loop {
            if state.native_terminal {
                return state.terminal.clone().unwrap_or(Ok(()));
            }
            let remaining = until.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err(
                    "native ADB stream termination not observed before cleanup deadline".into(),
                );
            }
            state = self.0.changed.wait_timeout(state, remaining).unwrap().0;
        }
    }
}
impl StreamShared {
    fn native_finish(&self, result: Result<(), String>) {
        let mut state = self.state.lock().unwrap();
        if state.terminal.is_none() {
            state.terminal = Some(result);
        }
        state.native_terminal = true;
        self.changed.notify_all();
    }
}
struct StreamInput(Arc<StreamShared>);
impl Read for StreamInput {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let mut state = self.0.state.lock().unwrap();
        self.0.check(&state)?;
        if state.input.is_empty() {
            return if state.input_closed {
                Ok(0)
            } else {
                Err(io::ErrorKind::WouldBlock.into())
            };
        }
        let size = bytes.len().min(state.input.len());
        for byte in &mut bytes[..size] {
            *byte = state.input.pop_front().unwrap();
        }
        self.0.changed.notify_all();
        Ok(size)
    }
}
impl Read for StreamReader {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let mut state = self.0.state.lock().unwrap();
        loop {
            self.0.check(&state)?;
            if !state.output.is_empty() {
                let size = bytes.len().min(state.output.len());
                for byte in &mut bytes[..size] {
                    *byte = state.output.pop_front().unwrap();
                }
                return Ok(size);
            }
            if state.terminal.is_some() {
                return Ok(0);
            }
            state = self
                .0
                .changed
                .wait_timeout(state, Duration::from_millis(10))
                .unwrap()
                .0;
        }
    }
}
impl Write for StreamWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.is_empty() {
            return Ok(0);
        }
        let mut state = self.0.state.lock().unwrap();
        loop {
            self.0.check(&state)?;
            if state.terminal.is_some() || state.input_closed {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            let size = bytes
                .len()
                .min(STREAM_CAPACITY.saturating_sub(state.input.len()));
            if size > 0 {
                state.input.extend(&bytes[..size]);
                self.0.changed.notify_all();
                return Ok(size);
            }
            state = self
                .0
                .changed
                .wait_timeout(state, Duration::from_millis(10))
                .unwrap()
                .0;
        }
    }
    fn flush(&mut self) -> io::Result<()> {
        let mut state = self.0.state.lock().unwrap();
        loop {
            self.0.check(&state)?;
            if state.input.is_empty() {
                return Ok(());
            }
            if state.terminal.is_some() {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            state = self
                .0
                .changed
                .wait_timeout(state, Duration::from_millis(10))
                .unwrap()
                .0;
        }
    }
}
impl Drop for StreamReader {
    fn drop(&mut self) {
        self.0.stop();
    }
}
impl StreamWriter {
    /// End the fixed stream input without cancelling its response.
    #[cfg(any(test, feature = "emulator-driver"))]
    pub(crate) fn close_stdin(&mut self) -> Result<(), String> {
        let mut state = self.0.state.lock().unwrap();
        self.0.check(&state).map_err(|error| error.to_string())?;
        state.input_closed = true;
        self.0.changed.notify_all();
        Ok(())
    }
}
impl Drop for StreamWriter {
    fn drop(&mut self) {
        if !self.0.state.lock().unwrap().input_closed {
            self.0.stop();
        }
    }
}
fn stream_pair(
    deadline: Instant,
    cancel: Arc<AtomicBool>,
) -> (StreamReader, StreamWriter, Arc<StreamShared>) {
    let shared = Arc::new(StreamShared {
        state: Mutex::new(StreamState {
            input: VecDeque::new(),
            input_closed: false,
            result: None,
            output: VecDeque::new(),
            terminal: None,
            native_terminal: false,
        }),
        changed: Condvar::new(),
        deadline,
        cancel,
    });
    (
        StreamReader(Arc::clone(&shared)),
        StreamWriter(Arc::clone(&shared)),
        shared,
    )
}
/// Installer-private duplex shell for the fixed qconn bootstrap command.
/// The caller supplies only backend-owned arguments; this is not a Tauri command.
pub(crate) fn open_stream(
    args: Vec<String>,
    deadline: Duration,
    cancel: Arc<AtomicBool>,
) -> Result<(StreamReader, StreamWriter, StreamCompletion), String> {
    if !valid_operation_bound(deadline, STREAM_CAPACITY) {
        return Err("invalid native ADB stream bound".into());
    }
    let until = Instant::now() + deadline;
    let (reader, writer, shared) = stream_pair(until, Arc::clone(&cancel));
    let completion = StreamCompletion(Arc::clone(&shared));
    let (reply, _) = mpsc::channel();
    sender()?
        .send(Request::Run(Work {
            args,
            deadline: until,
            limit: STREAM_CAPACITY,
            mode: CaptureMode::Strict,
            input: Some(Box::new(StreamInput(Arc::clone(&shared)))),
            cancel,
            reply,
            stream: Some(shared),
            _supervision: None,
        }))
        .map_err(|_| "ADB event owner stopped")?;
    Ok((reader, writer, completion))
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptureMode {
    Strict,
    Truncate,
    DiagnosticRead,
}

type Reply<T> = mpsc::Sender<Result<T, String>>;
struct Work {
    args: Vec<String>,
    deadline: Instant,
    limit: usize,
    mode: CaptureMode,
    input: Option<Box<dyn Read + Send>>,
    cancel: Arc<AtomicBool>,
    reply: Reply<Output>,
    stream: Option<Arc<StreamShared>>,
    _supervision: Option<crate::commands::device_lock::SerialSupervisionGuard>,
}
impl Work {
    fn complete(&self, result: Result<Output, String>) {
        if let Some(stream) = &self.stream {
            stream.state.lock().unwrap().result = Some(result.clone());
            let terminal = match &result {
                Ok(output) if output.success => Ok(()),
                Ok(output) => Err(format!(
                    "native ADB stream exited {:?}: {}",
                    output.exit_code, output.stderr
                )),
                Err(error) => Err(error.clone()),
            };
            stream.native_finish(terminal);
        }
        let _ = self.reply.send(result);
    }
}
impl Drop for Work {
    fn drop(&mut self) {
        if let Some(stream) = &self.stream {
            stream.native_finish(Err("native ADB event owner stopped".into()));
        }
    }
}
enum Request {
    List(Reply<Vec<Device>>),
    Run(Work),
    Shutdown(Reply<()>),
}
struct Actor {
    key_directory: Vec<u8>,
    target: Target,
    sender: mpsc::Sender<Request>,
    worker: Mutex<Option<std::thread::JoinHandle<()>>>,
    stopping: AtomicBool,
}
static ACTOR: OnceLock<Result<Actor, String>> = OnceLock::new();

extern "C" fn process_exit() {
    if let Err(error) = shutdown() {
        crate::utils::logger::error(&format!("ADB cleanup failed: {error}"));
        // Do not continue into C++ global thread destructors after a failed
        // bounded cleanup, and do not report a successful process exit.
        unsafe {
            _Exit(1);
        }
    }
}

pub(crate) fn shutdown() -> Result<(), String> {
    let Some(Ok(actor)) = ACTOR.get() else {
        return Ok(());
    };
    let mut worker = actor
        .worker
        .lock()
        .map_err(|_| "ADB event owner join lock failed")?;
    if worker.is_none() {
        return Ok(());
    }
    actor.stopping.store(true, Ordering::Release);
    let (tx, rx) = mpsc::channel();
    actor
        .sender
        .send(Request::Shutdown(tx))
        .map_err(|_| "ADB event owner stopped before cleanup")?;
    rx.recv_timeout(Duration::from_secs(12))
        .map_err(|_| "ADB shutdown timed out")??;
    worker
        .take()
        .expect("retained ADB owner")
        .join()
        .map_err(|_| "ADB event owner panicked during shutdown")?;
    Ok(())
}

pub(crate) fn initialize(key_directory: &Path) -> Result<(), String> {
    if !key_directory.is_absolute() {
        return Err("ADB key directory must be absolute".into());
    }
    let key = key_directory.as_os_str().as_encoded_bytes().to_vec();
    let target = TARGET.get_or_init(|| Target::Usb(None)).clone();
    let actor = ACTOR.get_or_init(|| {
        let worker_key = key.clone();
        let worker_target = target.clone();
        let (tx, rx) = mpsc::channel();
        let (ready_tx, ready_rx) = mpsc::channel();
        let worker = std::thread::Builder::new()
            .name("adb-events".into())
            .spawn(move || actor(worker_key, worker_target, rx, ready_tx))
            .map_err(|_| "cannot start ADB event owner".to_string())?;
        ready_rx
            .recv_timeout(Duration::from_secs(20))
            .map_err(|_| "ADB host initialization timed out".to_string())??;
        if unsafe { atexit(process_exit) } != 0 {
            let (reply, receiver) = mpsc::channel();
            let _ = tx.send(Request::Shutdown(reply));
            let _ = receiver.recv_timeout(Duration::from_secs(12));
            let _ = worker.join();
            return Err("cannot register ADB process cleanup".into());
        }
        Ok(Actor {
            key_directory: key.clone(),
            target: target.clone(),
            sender: tx,
            worker: Mutex::new(Some(worker)),
            stopping: AtomicBool::new(false),
        })
    });
    let actor = actor.as_ref().map_err(Clone::clone)?;
    if actor.key_directory != key || actor.target != target {
        return Err("native ADB initialization authority cannot change".into());
    }
    Ok(())
}
fn sender() -> Result<&'static mpsc::Sender<Request>, String> {
    let actor = ACTOR
        .get()
        .ok_or("ADB host is not initialized")?
        .as_ref()
        .map_err(Clone::clone)?;
    if actor.stopping.load(Ordering::Acquire) {
        return Err("ADB host is shutting down".into());
    }
    Ok(&actor.sender)
}
pub(crate) fn devices() -> Result<Vec<Device>, String> {
    let (tx, rx) = mpsc::channel();
    sender()?
        .send(Request::List(tx))
        .map_err(|_| "ADB event owner stopped")?;
    rx.recv_timeout(Duration::from_secs(10))
        .map_err(|_| "ADB enumeration timed out".to_string())?
}
/// Observe ADB and the existing OEM compatibility facts without a root or write request.
pub(crate) fn probe_device(serial: &str) -> Result<(bool, serde_json::Value), String> {
    use crate::commands::operations::AdbOperation;
    use crate::device_core::qnx_absence_profile::{inspect, Status};

    select_target(Some(serial))?;
    let home = std::env::home_dir().ok_or("cannot resolve host ADB key directory")?;
    initialize(&home.join(".android"))?;
    let deadline = Instant::now() + Duration::from_secs(3);
    let selected = loop {
        let snapshot = devices()?;
        if snapshot.len() > 1 || snapshot.iter().any(|device| device.serial != serial) {
            return Err("device probe saw a non-retained ADB target".into());
        }
        let selected = snapshot.into_iter().next();
        if selected.as_ref().is_some_and(|device| device.state == "device")
            || Instant::now() >= deadline
        {
            break selected;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut receipt = serde_json::json!({"schemaVersion": 1, "deviceSerial": serial});
    let Some(device) = selected else {
        receipt["status"] = "no-device".into();
        return Ok((false, receipt));
    };
    receipt["adbState"] = device.state.as_str().into();
    if device.state != "device" {
        receipt["status"] = if device.state == "unauthorized" {
            "unauthorized".into()
        } else {
            "unavailable".into()
        };
        return Ok((false, receipt));
    }
    let mut args = vec!["-s".into(), serial.into()];
    args.extend(AdbOperation::InspectDeviceCompatibility.adb_args());
    let output = execute(args, Duration::from_secs(10), 4096, None, Arc::new(AtomicBool::new(false)))?;
    if !output.success || output.exit_code != Some(0) || !output.stderr.is_empty() {
        return Err("OEM property inspection failed".into());
    }
    if !matches!(devices()?.as_slice(), [after]
        if after.serial == serial && after.state == "device" && after.generation == device.generation)
    {
        return Err("selected ADB generation changed during OEM inspection".into());
    }
    let body = std::str::from_utf8(&output.stdout).map_err(|_| "OEM properties are not UTF-8")?;
    let inspection = inspect(serial.into(), body)?;
    let supported = inspection.status == Status::Supported;
    receipt["status"] = serde_json::to_value(inspection.status).map_err(|error| error.to_string())?;
    receipt["compatibility"] = serde_json::to_value(inspection).map_err(|error| error.to_string())?;
    Ok((supported, receipt))
}

pub(crate) fn execute(
    args: Vec<String>,
    deadline: Duration,
    stdout_limit: usize,
    input: Option<Box<dyn Read + Send>>,
    cancel: Arc<AtomicBool>,
) -> Result<Output, String> {
    execute_with(
        args,
        deadline,
        stdout_limit,
        input,
        cancel,
        CaptureMode::Strict,
    )
}
pub(crate) fn execute_text(
    args: Vec<String>,
    deadline: Duration,
    input: Option<Box<dyn Read + Send>>,
    cancel: Arc<AtomicBool>,
) -> Result<Output, String> {
    execute_with(
        args,
        deadline,
        64 * 1024,
        input,
        cancel,
        CaptureMode::Truncate,
    )
}
pub(crate) fn execute_diagnostic(
    serial: crate::device_core::DeviceSerial,
    source: crate::log_core::DiagnosticSource,
    deadline: Duration,
    cancel: Arc<AtomicBool>,
) -> Result<Output, String> {
    let mut args = vec!["-s".into(), serial.as_str().into()];
    args.extend(source.adb_args());
    execute_with(
        args,
        deadline,
        source.maximum(),
        None,
        cancel,
        CaptureMode::DiagnosticRead,
    )
}

fn valid_operation_bound(deadline: Duration, limit: usize) -> bool {
    let maximum = (64 * 1024 * 1024).max(crate::log_core::MAX_STREAM_BYTES);
    !deadline.is_zero() && deadline <= Duration::from_secs(3600) && limit <= maximum
}
const TERMINAL_GRACE: Duration = Duration::from_secs(12);
pub(crate) const OPERATION_CANCELLED_OR_TIMED_OUT: &str =
    "native ADB operation cancelled or timed out";
pub(crate) const STREAM_DEADLINE_EXCEEDED: &str = "native ADB stream deadline exceeded";
pub(crate) const UNCONFIRMED_TERMINATION: &str =
    "native ADB termination unconfirmed after cancellation; device supervision retained";

fn wait_output(
    receive: &mpsc::Receiver<Result<Output, String>>,
    deadline: Instant,
    cancel: &AtomicBool,
    grace: Duration,
) -> Result<Output, String> {
    match receive.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(result) => result,
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("native ADB event owner stopped".into()),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            cancel.store(true, Ordering::Release);
            match receive.recv_timeout(grace) {
                Ok(_) => Err(OPERATION_CANCELLED_OR_TIMED_OUT.into()),
                Err(_) => Err(UNCONFIRMED_TERMINATION.into()),
            }
        }
    }
}

fn execute_with(
    args: Vec<String>,
    deadline: Duration,
    limit: usize,
    input: Option<Box<dyn Read + Send>>,
    cancel: Arc<AtomicBool>,
    mode: CaptureMode,
) -> Result<Output, String> {
    if !valid_operation_bound(deadline, limit) {
        return Err("invalid native ADB operation bound".into());
    }
    let root_serial = if args.len() == 3 && args[0] == "-s" && args[2] == "root" && input.is_none()
    {
        Some(args[1].clone())
    } else {
        None
    };
    let until = Instant::now() + deadline;
    let supervision = args
        .get(1)
        .filter(|_| args.first().map(String::as_str) == Some("-s"))
        .map(|serial| crate::commands::device_lock::retain_serial_supervision(serial));
    let (tx, rx) = mpsc::channel();
    sender()?
        .send(Request::Run(Work {
            args,
            deadline: until,
            limit,
            input,
            cancel: Arc::clone(&cancel),
            reply: tx,
            mode,
            stream: None,
            _supervision: supervision,
        }))
        .map_err(|_| "ADB event owner stopped")?;
    let output = wait_output(&rx, until, &cancel, TERMINAL_GRACE)?;
    if let Some(serial) = root_serial {
        confirm_empty_root(
            output,
            &cancel,
            || until.checked_duration_since(Instant::now()),
            |remaining| {
                // Root can restart adbd before its status text reaches the host.
                // Only a fresh, read-only shell on the current generation may
                // resolve that ambiguity; never submit the root service again.
                execute_with(
                    vec![
                        "-s".into(),
                        serial.clone(),
                        "shell".into(),
                        "id".into(),
                        "-u".into(),
                    ],
                    remaining,
                    128,
                    None,
                    Arc::clone(&cancel),
                    CaptureMode::Strict,
                )
            },
            std::thread::sleep,
        )
    } else {
        Ok(output)
    }
}

fn empty_root_response(output: &Output) -> bool {
    !output.success
        && output.exit_code == Some(1)
        && output.stdout.is_empty()
        && output.stderr.is_empty()
}

fn confirmed_root_uid(output: &Output) -> bool {
    output.success
        && output.exit_code == Some(0)
        && output.stderr.is_empty()
        && matches!(output.stdout.as_slice(), b"0" | b"0\n" | b"0\r\n")
}

fn confirm_empty_root(
    mut root: Output,
    cancel: &AtomicBool,
    mut remaining: impl FnMut() -> Option<Duration>,
    mut probe: impl FnMut(Duration) -> Result<Output, String>,
    mut pause: impl FnMut(Duration),
) -> Result<Output, String> {
    if !empty_root_response(&root) {
        return Ok(root);
    }
    let mut last_reason = "no UID observation".to_string();
    loop {
        if cancel.load(Ordering::Acquire) {
            return Err("native ADB root UID confirmation cancelled".into());
        }
        let Some(budget) = remaining().filter(|value| !value.is_zero()) else {
            return Err(format!("native ADB root returned no status; UID 0 was not confirmed before deadline: {last_reason}"));
        };
        match probe(budget.min(Duration::from_secs(2))) {
            Ok(output) if confirmed_root_uid(&output) => {
                root.success = true;
                root.exit_code = Some(0);
                root.stderr = "ADB root returned no status text; confirmed shell UID 0\n".into();
                return Ok(root);
            }
            Ok(output) => {
                last_reason = format!(
                    "UID probe success={} exit={:?} stdout={:?}",
                    output.success,
                    output.exit_code,
                    String::from_utf8_lossy(&output.stdout)
                )
            }
            Err(error) => last_reason = error,
        }
        if let Some(budget) = remaining().filter(|value| !value.is_zero()) {
            pause(budget.min(Duration::from_millis(100)));
        }
    }
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}
fn shell_args(args: &[String]) -> String {
    let mut quoted = Vec::new();
    for (index, value) in args.iter().enumerate() {
        if index > 0
            && args[index - 1] == "-c"
            && !(value.starts_with('\'') && value.ends_with('\''))
        {
            quoted.push(quote(value));
        } else {
            quoted.push(value.clone());
        }
    }
    quoted.join(" ")
}
struct Prepared {
    serial: String,
    service: u32,
    command: String,
    input: Option<Box<dyn Read + Send>>,
    wait: Option<bool>,
}
fn prepare(args: Vec<String>, input: Option<Box<dyn Read + Send>>) -> Result<Prepared, String> {
    if args.len() < 3 || args[0] != "-s" || args[1].is_empty() || args[1].contains('\0') {
        return Err("native ADB operation requires a selected serial".into());
    }
    let serial = args[1].clone();
    let tail = &args[2..];
    let mut result = Prepared {
        serial,
        service: 1,
        command: String::new(),
        input,
        wait: None,
    };
    match tail[0].as_str() {
        "root" | "remount" | "reboot" if tail.len() == 1 && result.input.is_none() => {
            result.service = match tail[0].as_str() {
                "root" => 2,
                "remount" => 3,
                _ => 4,
            };
        }
        "wait-for-device" | "wait-for-disconnect" if tail.len() == 1 && result.input.is_none() => {
            result.wait = Some(tail[0] == "wait-for-device");
        }
        "shell" => {
            let words = if tail.get(1).map(String::as_str) == Some("-T") {
                &tail[2..]
            } else {
                &tail[1..]
            };
            // Large fixed scripts travel as stdin, not a service name. Binary
            // product uploads retain their separate byte stream.
            if result.input.is_none() && words.len() == 3 && words[0] == "sh" && words[1] == "-c" {
                let mut script = words[2].as_bytes().to_vec();
                script.push(b'\n');
                result.command = "sh -s".into();
                result.input = Some(Box::new(std::io::Cursor::new(script)));
            } else {
                result.command = shell_args(words);
            }
        }
        "exec-out" => {
            result.command = tail[1..]
                .iter()
                .map(|arg| quote(arg))
                .collect::<Vec<_>>()
                .join(" ");
            if result.input.is_none()
                && tail.len() == 4
                && tail[1] == "sh"
                && tail[2] == "-c"
                && !tail[3].contains('\0')
                && result.command.len() > 4096
            {
                let mut script = tail[3].as_bytes().to_vec();
                script.push(b'\n');
                result.command = "sh -s".into();
                result.input = Some(Box::new(std::io::Cursor::new(script)));
            }
        }
        _ => return Err("unsupported native ADB operation".into()),
    }
    if result.command.contains('\0') || result.command.len() > 4096 {
        return Err("native ADB service command exceeds bound".into());
    }
    Ok(result)
}
struct Pending {
    work: Work,
    prepared: Prepared,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    buffered: Vec<u8>,
    offset: usize,
    eof: bool,
    stdout_truncated: bool,
    stderr_truncated: bool,
    failure: Option<String>,
}
impl Pending {
    fn fail(&mut self, error: String) {
        if self.failure.is_none() {
            if let Some(stream) = &self.work.stream {
                stream.finish(Err(error.clone()));
            }
            self.failure = Some(error);
        }
    }
    fn terminal(&mut self, status: i32, exit: Option<i32>) -> Result<Output, String> {
        // Only the typed diagnostic read may retain stdout after the shell-v2
        // exit packet is lost. All other operations keep their existing errors.
        let interrupted_read =
            self.work.mode == CaptureMode::DiagnosticRead && matches!(status, -3 | -8 | -9 | -12);
        if !interrupted_read
            && self.prepared.input.is_some()
            && !self.eof
            && self.work.stream.is_none()
        {
            self.fail("ADB input closed before completion".into());
        }
        if let Some(error) = self.failure.take() {
            return Err(error);
        }
        if status != 0 && !interrupted_read {
            return Err(status_error(status));
        }
        if self.stdout_truncated {
            self.stdout.extend_from_slice(b"\n[output truncated]");
        }
        if self.stderr_truncated {
            self.stderr.extend_from_slice(b"\n[output truncated]");
        }
        let stderr = String::from_utf8_lossy(&self.stderr);
        let mut output = Output {
            success: !interrupted_read && exit.is_none_or(|code| code == 0),
            exit_code: if interrupted_read {
                None
            } else {
                exit.or(Some(0))
            },
            stdout: std::mem::take(&mut self.stdout),
            stderr: if interrupted_read {
                format!("{}\n{stderr}", status_error(status))
            } else {
                stderr.into_owned()
            },
        };
        if !interrupted_read && self.prepared.service != 1 {
            output.success = control_success(self.prepared.service, &output.stdout);
            if !output.success {
                output.exit_code = Some(1);
            }
        }
        Ok(output)
    }
}
fn status_error(status: i32) -> String {
    match status {
        -4 => "USB authorization failed. Check the computer's .android/adbkey and adbkey.pub permissions and approve this computer on the car screen.".into(),
        -5 => "USB is busy. Close other ADB applications and reconnect the cable.".into(),
        _ => format!("native ADB transport failed (status {status})"),
    }
}
unsafe fn bytes(value: Bytes) -> Vec<u8> {
    if value.size == 0 {
        Vec::new()
    } else {
        unsafe { std::slice::from_raw_parts(value.data, value.size) }.to_vec()
    }
}
fn text(value: Bytes) -> String {
    String::from_utf8_lossy(&unsafe { bytes(value) }).into_owned()
}
fn state(value: u32) -> &'static str {
    match value {
        7 => "device",
        9 => "recovery",
        2 | 1 => "unauthorized",
        3 => "no permissions",
        _ => "offline",
    }
}
fn success() -> Output {
    Output {
        success: true,
        exit_code: Some(0),
        stdout: Vec::new(),
        stderr: String::new(),
    }
}
fn control_success(service: u32, bytes: &[u8]) -> bool {
    let output = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    match service {
        2 => {
            output.contains("already running as root") || output.contains("restarting adbd as root")
        }
        3 => output.contains("remount succeeded") && !output.contains("remount failed"),
        4 => true,
        _ => false,
    }
}

fn fill_input(host: *mut std::ffi::c_void, operation: u64, pending: &mut Pending) {
    if pending.offset != pending.buffered.len() || pending.eof {
        return;
    }
    pending.buffered.resize(64 * 1024, 0);
    pending.offset = 0;
    match pending
        .prepared
        .input
        .as_mut()
        .map(|reader| reader.read(&mut pending.buffered))
        .unwrap_or(Ok(0))
    {
        Ok(0) => {
            pending.buffered.clear();
            pending.eof = true;
            // A short command may finish immediately after consuming its final
            // bytes. A terminal event, not a raced close-stdin return, decides
            // whether the shell protocol completed correctly.
            unsafe {
                vab_close_stdin(host, operation);
            }
        }
        Ok(size) => pending.buffered.truncate(size),
        Err(error)
            if error.kind() == io::ErrorKind::WouldBlock && pending.work.stream.is_some() =>
        {
            pending.buffered.clear();
        }
        Err(error) => pending.fail(format!("ADB input read failed: {error}")),
    }
}

fn shutdown_host(host: *mut std::ffi::c_void) -> Result<(), String> {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let status = unsafe { vab_host_shutdown(host, 100) };
        // Shutdown may have queued terminal/device events. Release their ABI
        // allocations before destroy, including those not consumed by callers.
        loop {
            let mut event: Event = unsafe { std::mem::zeroed() };
            if unsafe { vab_next_event(host, 0, &mut event) } != 0 {
                break;
            }
            unsafe {
                vab_event_release(&mut event);
            }
        }
        if status == 0 {
            unsafe {
                vab_host_destroy(host);
            }
            return Ok(());
        }
        if status != -6 {
            return Err(status_error(status));
        }
        if Instant::now() >= deadline {
            return Err("native ADB shutdown exceeded 10 seconds".into());
        }
    }
}

fn actor(key: Vec<u8>, target: Target, requests: mpsc::Receiver<Request>, ready: Reply<()>) {
    let config = Config {
        struct_size: std::mem::size_of::<Config>() as u32,
        abi_version: 1,
        key_directory: Bytes::new(&key),
        input: 256 * 1024,
        output: 4 * 1024 * 1024,
        native_usb: u32::from(!target.is_emulator()),
    };
    let mut host = std::ptr::null_mut();
    let status = unsafe {
        vab_set_log_callback(native_log);
        vab_host_create(&config, &mut host)
    };
    if status != 0 {
        let _ = ready.send(Err(status_error(status)));
        return;
    }
    if let Target::Emulator { console_port, .. } = &target {
        let status = unsafe { vab_host_attach_emulator(host, u32::from(*console_port)) };
        if status != 0 {
            let _ = shutdown_host(host);
            let _ = ready.send(Err(status_error(status)));
            return;
        }
    }
    // One immutable target, key authority and event consumer for the process lifetime.
    let _ = ready.send(Ok(()));
    let mut devices = BTreeMap::<String, Device>::new();
    let mut active = BTreeMap::<u64, Pending>::new();
    let mut waiting = Vec::<Pending>::new();
    loop {
        for wait in std::iter::once(5).chain(std::iter::repeat_n(0, 255)) {
            let mut event: Event = unsafe { std::mem::zeroed() };
            if unsafe { vab_next_event(host, wait, &mut event) } != 0 {
                break;
            }
            match event.kind {
                2 => {
                    let serial = text(event.serial);
                    if target.validate_serial(&serial).is_err() {
                        unsafe {
                            vab_event_release(&mut event);
                        }
                        continue;
                    }
                    if event.state == u32::MAX {
                        if devices
                            .get(&serial)
                            .is_some_and(|device| device.generation == event.generation)
                        {
                            devices.remove(&serial);
                        }
                    } else {
                        let model = text(event.model);
                        let product = text(event.product);
                        devices.insert(
                            serial.clone(),
                            Device {
                                serial,
                                state: state(event.state).into(),
                                model: (!model.is_empty()).then_some(model),
                                product: (!product.is_empty()).then_some(product),
                                generation: event.generation,
                            },
                        );
                    }
                }
                4 | 5 => {
                    if let Some(pending) = active.get_mut(&event.operation) {
                        let payload = unsafe { bytes(event.payload) };
                        if event.kind == 4 {
                            if let Some(stream) = &pending.work.stream {
                                if let Err(error) = stream.output(&payload) {
                                    pending.fail(error);
                                    unsafe {
                                        vab_cancel(host, event.operation);
                                    }
                                }
                                unsafe {
                                    vab_event_release(&mut event);
                                }
                                continue;
                            }
                        }
                        let (target, truncated, limit) = if event.kind == 4 {
                            (
                                &mut pending.stdout,
                                &mut pending.stdout_truncated,
                                pending.work.limit,
                            )
                        } else {
                            (
                                &mut pending.stderr,
                                &mut pending.stderr_truncated,
                                64 * 1024,
                            )
                        };
                        let available = limit.saturating_sub(target.len());
                        if payload.len() > available {
                            *truncated = true;
                            if event.kind == 4 && pending.work.mode != CaptureMode::Truncate {
                                pending.fail("native ADB binary output exceeds bound".into());
                                unsafe {
                                    vab_cancel(host, event.operation);
                                    vab_event_release(&mut event);
                                }
                                continue;
                            }
                        }
                        target.extend_from_slice(&payload[..payload.len().min(available)]);
                    }
                }
                6 => {
                    if let Some(mut pending) = active.remove(&event.operation) {
                        let result = pending
                            .terminal(event.status, (event.has_exit != 0).then_some(event.exit));
                        pending.work.complete(result);
                    }
                }
                _ => {}
            }
            unsafe {
                vab_event_release(&mut event);
            }
        }
        for request in requests.try_iter().take(128) {
            match request {
                Request::Shutdown(reply) => {
                    for operation in active.keys() {
                        unsafe {
                            vab_cancel(host, *operation);
                        }
                    }
                    let result = shutdown_host(host);
                    for (_, pending) in std::mem::take(&mut active) {
                        pending.work.complete(Err("ADB host shut down".into()));
                    }
                    for pending in waiting.drain(..) {
                        pending.work.complete(Err("ADB host shut down".into()));
                    }
                    let _ = reply.send(result);
                    return;
                }
                Request::List(reply) => {
                    unsafe {
                        vab_host_scan(host);
                    }
                    let _ = reply.send(Ok(devices.values().cloned().collect()));
                }
                Request::Run(mut work) => {
                    if work.args == ["start-server"] {
                        work.complete(Ok(success()));
                        continue;
                    }
                    if work.args == ["devices", "-l"] {
                        let mut result = success();
                        let mut output = String::from("List of devices attached\n");
                        for device in devices.values() {
                            output.push_str(&format!(
                                "{} {} model:{} product:{}\n",
                                device.serial,
                                device.state,
                                device.model.as_deref().unwrap_or("unknown"),
                                device.product.as_deref().unwrap_or("unknown")
                            ));
                        }
                        result.stdout = output.into_bytes();
                        work.complete(Ok(result));
                        continue;
                    }
                    match prepare(std::mem::take(&mut work.args), work.input.take()).and_then(
                        |prepared| {
                            target.validate_serial(&prepared.serial)?;
                            Ok(prepared)
                        },
                    ) {
                        Ok(prepared) => waiting.push(Pending {
                            work,
                            prepared,
                            stdout: Vec::new(),
                            stderr: Vec::new(),
                            buffered: Vec::new(),
                            offset: 0,
                            eof: false,
                            stdout_truncated: false,
                            stderr_truncated: false,
                            failure: None,
                        }),
                        Err(error) => {
                            work.complete(Err(error));
                        }
                    }
                }
            }
        }
        let mut index = 0;
        while index < waiting.len() {
            let pending = &waiting[index];
            if pending.work.cancel.load(Ordering::Acquire)
                || Instant::now() >= pending.work.deadline
            {
                let pending = waiting.swap_remove(index);
                pending
                    .work
                    .complete(Err(OPERATION_CANCELLED_OR_TIMED_OUT.into()));
                continue;
            }
            let connected = devices
                .get(&pending.prepared.serial)
                .filter(|device| device.state == "device");
            if let Some(expected) = pending.prepared.wait {
                if connected.is_some() == expected {
                    let pending = waiting.swap_remove(index);
                    pending.work.complete(Ok(success()));
                    continue;
                }
                index += 1;
                continue;
            }
            let Some(device) = connected else {
                let pending = waiting.swap_remove(index);
                pending.work.complete(Err(
                    "Selected device is not connected and authorized.".into()
                ));
                continue;
            };
            let mut operation = 0;
            let status = unsafe {
                vab_open(
                    host,
                    Bytes::new(pending.prepared.serial.as_bytes()),
                    device.generation,
                    pending.prepared.service,
                    Bytes::new(pending.prepared.command.as_bytes()),
                    pending
                        .work
                        .deadline
                        .saturating_duration_since(Instant::now())
                        .as_millis()
                        .max(1) as u64,
                    &mut operation,
                )
            };
            let pending = waiting.swap_remove(index);
            if status == 0 {
                active.insert(operation, pending);
            } else {
                pending.work.complete(Err(status_error(status)));
            }
        }
        for (operation, pending) in &mut active {
            if pending.work.cancel.load(Ordering::Acquire)
                || Instant::now() >= pending.work.deadline
            {
                pending.fail(OPERATION_CANCELLED_OR_TIMED_OUT.into());
            }
            if pending.failure.is_some() {
                unsafe {
                    vab_cancel(host, *operation);
                }
                continue;
            }
            if pending.prepared.service != 1 || pending.eof {
                continue;
            }
            fill_input(host, *operation, pending);
            if pending.eof || pending.failure.is_some() || pending.offset == pending.buffered.len()
            {
                continue;
            }
            let mut accepted = 0;
            let status = unsafe {
                vab_write(
                    host,
                    *operation,
                    Bytes::new(&pending.buffered[pending.offset..]),
                    &mut accepted,
                )
            };
            if status == 0 {
                pending.offset += accepted;
                // Discover EOF and enqueue close in this same turn rather
                // than inserting a polling interval after the final bytes.
                fill_input(host, *operation, pending);
            } else if status != -11 {
                pending.fail(status_error(status));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn absent_terminal_cancels_and_bounds_the_blocking_command() {
        let (send, receive) = std::sync::mpsc::channel();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let error = super::wait_output(
            &receive,
            std::time::Instant::now(),
            &cancel,
            std::time::Duration::ZERO,
        )
        .err()
        .expect("missing terminal must return an error");
        assert_eq!(error, super::UNCONFIRMED_TERMINATION);
        assert!(cancel.load(std::sync::atomic::Ordering::Acquire));
        drop(send);
    }

    #[test]
    fn timed_out_command_keeps_the_device_lock_until_the_work_is_reaped() {
        use crate::commands::device_lock;
        use std::path::Path;
        use std::sync::{atomic::AtomicBool, mpsc, Arc};
        use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

        let output = Path::new(env!("CARGO_MANIFEST_DIR")).join("target");
        std::fs::create_dir_all(&output).unwrap();
        let root = output.join(format!(
            "adb-terminal-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let serial = "adb-terminal-retained-device";
        let guard = device_lock::acquire(&root, serial).unwrap();
        let (reply, receive) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let deadline = Instant::now();
        let work = super::Work {
            args: Vec::new(),
            deadline,
            limit: 0,
            mode: super::CaptureMode::Strict,
            input: None,
            cancel: Arc::clone(&cancel),
            reply,
            stream: None,
            _supervision: Some(device_lock::retain_serial_supervision(serial)),
        };
        drop(guard);

        assert_eq!(
            super::wait_output(&receive, deadline, &cancel, Duration::ZERO).err().as_deref(),
            Some(super::UNCONFIRMED_TERMINATION)
        );
        assert!(device_lock::acquire(&root, serial).is_err());

        work.complete(Err("native cancellation observed".into()));
        drop(work);
        drop(device_lock::acquire(&root, serial).unwrap());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn terminal_output_preserves_the_confirmed_exit() {
        let (send, receive) = std::sync::mpsc::channel();
        send.send(Ok(super::success())).unwrap();
        let cancel = std::sync::atomic::AtomicBool::new(false);
        let output = super::wait_output(
            &receive,
            std::time::Instant::now() + std::time::Duration::from_secs(1),
            &cancel,
            std::time::Duration::ZERO,
        )
        .unwrap();
        assert!(output.success);
        assert!(!cancel.load(std::sync::atomic::Ordering::Acquire));
    }


    #[test]
    fn stream_input_eof_drains_bytes_without_cancelling_response() {
        use std::io::{Read, Write};
        let (mut reader, mut writer, shared) = super::stream_pair(
            std::time::Instant::now() + std::time::Duration::from_secs(2),
            std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
        );
        writer.write_all(b"owned").unwrap();
        writer.close_stdin().unwrap();
        assert!(writer.write(b"unexpected").is_err());
        drop(writer);
        let mut input = super::StreamInput(std::sync::Arc::clone(&shared));
        let mut bytes = [0; 16];
        assert_eq!(input.read(&mut bytes).unwrap(), 5);
        assert_eq!(&bytes[..5], b"owned");
        assert_eq!(input.read(&mut bytes).unwrap(), 0);
        assert!(!shared.cancel.load(std::sync::atomic::Ordering::Acquire));
        shared.output(b"response").unwrap();
        shared.native_finish(Ok(()));
        let mut output = Vec::new();
        reader.read_to_end(&mut output).unwrap();
        assert_eq!(output, b"response");
    }
    #[test]
    fn target_selection_is_closed_and_uses_raw_loopback_port() {
        assert_eq!(
            super::Target::from_device(None).unwrap(),
            super::Target::Usb(None)
        );
        let physical = super::Target::from_device(Some("USB1234567")).unwrap();
        assert!(!physical.is_emulator());
        assert!(physical.validate_serial("USB1234567").is_ok());
        assert!(physical.validate_serial("USB7654321").is_err());
        for (serial, raw) in [
            ("emulator-5588", 5589),
            ("emulator-5590", 5591),
            ("emulator-1024", 1025),
            ("emulator-65534", 65535),
        ] {
            let target = super::Target::from_device(Some(serial)).unwrap();
            let super::Target::Emulator { console_port, .. } = &target else {
                panic!("emulator target")
            };
            assert_eq!(console_port.checked_add(1), Some(raw));
            assert!(target.validate_serial(serial).is_ok());
            assert!(target.validate_serial("USB1234567").is_err());
            assert!(target.validate_serial("emulator-5592").is_err());
        }
        for serial in [
            "emulator-0",
            "emulator-1022",
            "emulator-5589",
            "emulator-05588",
            "emulator-+5588",
            "emulator-65535",
            "emulator-65536",
            "emulator-",
            "emulator- 5588",
            "emulator-5e3",
        ] {
            assert!(
                super::Target::from_device(Some(serial)).is_err(),
                "{serial}"
            );
        }
    }

    #[test]
    fn native_transport_messages_enter_installer_log_with_source() {
        let file = std::ffi::CString::new("adb/client/usb_osx.cpp").unwrap();
        let message =
            std::ffi::CString::new("native bridge regression: device disconnected").unwrap();
        super::native_log(4, file.as_ptr(), 324, message.as_ptr());
        assert!(crate::utils::logger::get_log().iter().any(|entry| {
            entry.level == "error"
                && entry.message
                    == "ADB usb_osx.cpp:324: native bridge regression: device disconnected"
        }));
    }

    #[test]
    fn native_transport_log_levels_preserve_failures_without_info_noise() {
        for severity in 0..=2 {
            assert_eq!(
                super::native_log_level(severity, "transport.cpp", "transport detail"),
                "DEBUG"
            );
        }
        for severity in 3..=6 {
            assert_eq!(
                super::native_log_level(severity, "transport.cpp", "transport failure"),
                "ERROR"
            );
        }
    }

    #[test]
    fn native_socket_cleanup_downgrade_matches_only_known_warnings() {
        for message in [
            "timeout expired while reading data after flushing socket, closing",
            "timeout expired while flushing socket, closing",
        ] {
            assert_eq!(super::native_log_level(3, "sockets.cpp", message), "DEBUG");
            assert_eq!(super::native_log_level(4, "sockets.cpp", message), "ERROR");
            assert_eq!(
                super::native_log_level(3, "auth_security.cpp", message),
                "ERROR"
            );
        }
        assert_eq!(
            super::native_log_level(3, "sockets.cpp", "unexpected socket failure"),
            "ERROR"
        );
    }

    #[test]
    fn native_authentication_warnings_enter_installer_error_retention() {
        let file = std::ffi::CString::new("adb/auth_security.cpp").unwrap();
        for message in [
            "Failed to get user public key",
            "User public key too large 4096 bytes",
            "Error signing the token",
        ] {
            let message = std::ffi::CString::new(message).unwrap();
            super::native_log(3, file.as_ptr(), 208, message.as_ptr());
            let expected = format!("ADB auth_security.cpp:208: {}", message.to_str().unwrap());
            assert!(crate::utils::logger::get_log()
                .iter()
                .any(|entry| entry.level == "error" && entry.message == expected));
        }
    }
    fn pair() -> (StreamReader, StreamWriter, Arc<StreamShared>) {
        stream_pair(
            Instant::now() + Duration::from_secs(1),
            Arc::new(AtomicBool::new(false)),
        )
    }
    #[test]
    fn stream_empty_input_is_would_block_between_interactive_batches() {
        let (_reader, mut writer, shared) = pair();
        let mut input = StreamInput(shared);
        let mut bytes = [0; 8];
        assert_eq!(
            input.read(&mut bytes).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        writer.write_all(b"qconn").unwrap();
        assert_eq!(input.read(&mut bytes).unwrap(), 5);
        assert_eq!(&bytes[..5], b"qconn");
        assert_eq!(
            input.read(&mut bytes).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
        writer.write_all(b"next").unwrap();
        assert_eq!(input.read(&mut bytes).unwrap(), 4);
        assert_eq!(&bytes[..4], b"next");
        assert_eq!(
            input.read(&mut bytes).unwrap_err().kind(),
            io::ErrorKind::WouldBlock
        );
    }
    #[test]
    fn stream_output_queue_is_bounded_and_terminal_is_propagated() {
        let (mut reader, mut writer, shared) = pair();
        shared.output(&vec![7; STREAM_CAPACITY]).unwrap();
        assert!(shared.output(b"x").is_err());
        assert_eq!(shared.state.lock().unwrap().output.len(), STREAM_CAPACITY);
        let mut bytes = vec![0; STREAM_CAPACITY];
        reader.read_exact(&mut bytes).unwrap();
        assert!(bytes.iter().all(|byte| *byte == 7));
        shared.output(b"tail").unwrap();
        shared.finish(Ok(()));
        assert_eq!(
            writer.write(b"x").unwrap_err().kind(),
            io::ErrorKind::BrokenPipe
        );
        reader.read_exact(&mut bytes[..4]).unwrap();
        assert_eq!(&bytes[..4], b"tail");
        assert_eq!(reader.read(&mut bytes).unwrap(), 0);
        shared.finish(Err("must retain first terminal".into()));
        assert_eq!(reader.read(&mut bytes).unwrap(), 0);
    }
    #[test]
    fn stream_failure_cancellation_drop_and_deadline_wake_waiters() {
        let (mut reader, writer, shared) = pair();
        shared.finish(Err("transport failure".into()));
        assert!(reader
            .read(&mut [0])
            .unwrap_err()
            .to_string()
            .contains("transport failure"));
        drop(writer);
        assert!(shared.cancel.load(Ordering::Acquire));
        let (mut reader, _writer, shared) = pair();
        shared.cancel.store(true, Ordering::Release);
        assert_eq!(
            reader.read(&mut [0]).unwrap_err().kind(),
            io::ErrorKind::ConnectionAborted
        );
        let (reader, mut writer, shared) = pair();
        drop(reader);
        assert!(shared.cancel.load(Ordering::Acquire));
        assert_eq!(
            writer.write(b"x").unwrap_err().kind(),
            io::ErrorKind::ConnectionAborted
        );
        let (mut reader, mut writer, shared) = stream_pair(
            Instant::now() + Duration::from_millis(20),
            Arc::new(AtomicBool::new(false)),
        );
        assert_eq!(
            writer.write(&vec![0; STREAM_CAPACITY + 1]).unwrap(),
            STREAM_CAPACITY
        );
        let start = Instant::now();
        assert_eq!(
            writer.write(b"x").unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(shared.state.lock().unwrap().input.len(), STREAM_CAPACITY);
        assert!(reader.read(&mut [0]).is_err());
        let (mut reader, _writer, _) = stream_pair(
            Instant::now() + Duration::from_millis(20),
            Arc::new(AtomicBool::new(false)),
        );
        assert_eq!(
            reader.read(&mut [0]).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
    }
    #[test]
    fn stream_reader_waits_for_interactive_response_and_cancel_unblocks_full_writer() {
        let (mut reader, _writer, shared) = pair();
        let producer = Arc::clone(&shared);
        let thread = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(10));
            producer.output(b"response").unwrap();
        });
        let mut response = [0; 8];
        reader.read_exact(&mut response).unwrap();
        assert_eq!(&response, b"response");
        thread.join().unwrap();
        let (_reader, mut writer, shared) = pair();
        writer.write_all(&vec![0; STREAM_CAPACITY]).unwrap();
        let thread = std::thread::spawn(move || writer.write_all(b"blocked"));
        std::thread::sleep(Duration::from_millis(10));
        shared.stop();
        assert_eq!(
            thread.join().unwrap().unwrap_err().kind(),
            io::ErrorKind::ConnectionAborted
        );
    }
    #[test]
    fn stream_work_completion_propagates_remote_exit_failure() {
        let (mut reader, _writer, shared) = pair();
        let (reply, _) = mpsc::channel();
        let work = Work {
            args: vec![],
            deadline: shared.deadline,
            limit: STREAM_CAPACITY,
            mode: CaptureMode::Strict,
            input: None,
            cancel: Arc::clone(&shared.cancel),
            reply,
            stream: Some(shared),
            _supervision: None,
        };
        let mut output = success();
        output.success = false;
        output.exit_code = Some(9);
        output.stderr = "remote command failed".into();
        work.complete(Ok(output));
        let error = reader.read(&mut [0]).unwrap_err().to_string();
        assert!(error.contains("Some(9)"));
        assert!(error.contains("remote command failed"));
    }
    #[test]
    fn stream_early_failure_and_cancel_do_not_claim_native_terminal() {
        let (_reader, _writer, shared) = pair();
        let completion = StreamCompletion(Arc::clone(&shared));
        shared.finish(Err("early protocol failure".into()));
        shared.stop();
        assert!(completion
            .wait_terminal(Duration::from_millis(5))
            .unwrap_err()
            .contains("termination not observed"));
        assert!(!completion.terminal_observed());
        let (reply, _) = mpsc::channel();
        let work = Work {
            args: vec![],
            deadline: shared.deadline,
            limit: STREAM_CAPACITY,
            mode: CaptureMode::Strict,
            input: None,
            cancel: Arc::clone(&shared.cancel),
            reply,
            stream: Some(shared),
            _supervision: None,
        };
        work.complete(Err("native cancellation terminal".into()));
        assert!(completion.terminal_observed());
        assert_eq!(
            completion.wait_terminal(Duration::from_millis(5)),
            Err("early protocol failure".into())
        );
        assert!(completion.terminal_observed());
    }
    #[test]
    fn stream_work_drop_closes_reader_when_actor_stops() {
        let (mut reader, _writer, shared) = pair();
        let (reply, _) = mpsc::channel();
        let work = Work {
            args: vec![],
            deadline: shared.deadline,
            limit: STREAM_CAPACITY,
            mode: CaptureMode::Strict,
            input: None,
            cancel: Arc::clone(&shared.cancel),
            reply,
            stream: Some(shared),
            _supervision: None,
        };
        drop(work);
        assert!(reader
            .read(&mut [0])
            .unwrap_err()
            .to_string()
            .contains("event owner stopped"));
    }
    #[test]
    fn native_diagnostic_shell_terminal_keeps_stdout_when_exit_packet_is_lost() {
        use crate::log_core::DiagnosticSource;
        let raw = b"BOOT 00000000-0000-0000-0000-000000000001 UID 0\nFILE earlier 3\n{}\n\nFILE-END\nFILE later 90\n{";
        let mut args = vec!["-s".into(), "vehicle-1".into()];
        args.extend(DiagnosticSource::DebugSegments.adb_args());
        let pending = |mode| {
            let (reply, _) = mpsc::channel();
            Pending {
                work: Work {
                    args: args.clone(),
                    deadline: Instant::now() + Duration::from_secs(1),
                    limit: 1024,
                    mode,
                    input: None,
                    cancel: Arc::new(AtomicBool::new(false)),
                    reply,
                    stream: None,
                    _supervision: None,
                },
                prepared: prepare(args.clone(), None).unwrap(),
                stdout: raw.to_vec(),
                stderr: Vec::new(),
                buffered: Vec::new(),
                offset: 0,
                eof: true,
                stdout_truncated: false,
                stderr_truncated: false,
                failure: None,
            }
        };

        let mut read = pending(CaptureMode::DiagnosticRead);
        assert_eq!(read.prepared.serial, "vehicle-1");
        let output = read.terminal(-8, None).unwrap();
        assert!(!output.success);
        assert_eq!(output.exit_code, None);
        assert_eq!(output.stdout, raw);
        let framed = crate::log_core::transport_capture(output.stdout, &output.stderr).unwrap();
        assert_eq!(
            framed.strip_prefix(b"TRANSPORT adb-disconnected\n"),
            Some(raw.as_slice())
        );

        let mut strict = pending(CaptureMode::Strict);
        assert_eq!(
            strict.terminal(-8, None).unwrap_err(),
            "native ADB transport failed (status -8)"
        );
        let mut denied = pending(CaptureMode::DiagnosticRead);
        assert!(denied.terminal(-4, None).is_err());
    }

    #[test]
    fn canonical_log_export_fits_native_transport_bound() {
        assert!(valid_operation_bound(
            Duration::from_secs(60),
            crate::log_core::MAX_STREAM_BYTES
        ));
        assert!(!valid_operation_bound(
            Duration::from_secs(60),
            crate::log_core::MAX_STREAM_BYTES + 1
        ));
        assert!(!valid_operation_bound(Duration::ZERO, 1));
        assert!(!valid_operation_bound(Duration::from_secs(3601), 1));
    }
    use super::*;
    fn empty_root() -> Output {
        Output {
            success: false,
            exit_code: Some(1),
            stdout: Vec::new(),
            stderr: String::new(),
        }
    }
    fn uid_output(value: &[u8]) -> Output {
        Output {
            success: true,
            exit_code: Some(0),
            stdout: value.to_vec(),
            stderr: String::new(),
        }
    }
    #[test]
    fn empty_root_waits_for_positive_uid_proof_across_reconnects() {
        let remaining = std::cell::Cell::new(Duration::from_millis(500));
        let mut observations = std::collections::VecDeque::from([
            Err("selected device disconnected".to_string()),
            Ok(uid_output(b"2000\n")),
            Err("native ADB transport failed (status -8)".to_string()),
            Ok(uid_output(b"0\n")),
        ]);
        let mut calls = 0;
        let result = confirm_empty_root(
            empty_root(),
            &AtomicBool::new(false),
            || Some(remaining.get()),
            |budget| {
                assert!(budget <= Duration::from_secs(2));
                calls += 1;
                observations.pop_front().unwrap()
            },
            |pause| remaining.set(remaining.get().saturating_sub(pause)),
        )
        .unwrap();
        assert_eq!(calls, 4);
        assert!(observations.is_empty());
        assert!(result.success);
        assert_eq!(result.exit_code, Some(0));
        assert!(result.stdout.is_empty());
        assert!(result.stderr.contains("confirmed shell UID 0"));
    }
    #[test]
    fn empty_root_never_accepts_negative_uid_failed_probe_or_false_uid_text() {
        let mut failed = uid_output(b"0\n");
        failed.success = false;
        let mut nonzero = uid_output(b"0\n");
        nonzero.exit_code = Some(1);
        let mut warning = uid_output(b"0\n");
        warning.stderr = "probe failed".into();
        for observation in [
            uid_output(b"2000\n"),
            uid_output(b"uid=0(root)\n"),
            uid_output(b"0\nextra"),
            failed,
            nonzero,
            warning,
        ] {
            let remaining = std::cell::Cell::new(Duration::from_millis(50));
            let mut observation = Some(observation);
            let result = confirm_empty_root(
                empty_root(),
                &AtomicBool::new(false),
                || Some(remaining.get()),
                |_| Ok(observation.take().unwrap()),
                |pause| remaining.set(remaining.get().saturating_sub(pause)),
            );
            assert!(result.unwrap_err().contains("UID 0 was not confirmed"));
        }
    }
    #[test]
    fn explicit_root_denial_is_not_recovered_or_retried() {
        let mut denied = empty_root();
        denied.stdout = b"adbd cannot run as root in production builds\n".to_vec();
        let result = confirm_empty_root(
            denied,
            &AtomicBool::new(false),
            || panic!("denial must not start verification"),
            |_| panic!("denial must not run a probe"),
            |_| panic!("denial must not pause"),
        )
        .unwrap();
        assert!(!result.success);
        assert_eq!(result.exit_code, Some(1));
    }
    #[test]
    fn empty_root_verification_respects_original_deadline_and_cancellation() {
        let expired = confirm_empty_root(
            empty_root(),
            &AtomicBool::new(false),
            || None,
            |_| panic!("expired deadline must not probe"),
            |_| panic!("expired deadline must not pause"),
        );
        assert!(expired.unwrap_err().contains("before deadline"));
        let cancelled = confirm_empty_root(
            empty_root(),
            &AtomicBool::new(true),
            || Some(Duration::from_secs(1)),
            |_| panic!("cancelled operation must not probe"),
            |_| panic!("cancelled operation must not pause"),
        );
        assert!(cancelled.unwrap_err().contains("cancelled"));
    }
    fn argv(tail: &[&str]) -> Vec<String> {
        ["-s", "1234567"]
            .into_iter()
            .chain(tail.iter().copied())
            .map(str::to_string)
            .collect()
    }
    #[test]
    fn controls_have_no_parameters_or_input() {
        for (service, kind) in [("root", 2), ("remount", 3), ("reboot", 4)] {
            assert_eq!(prepare(argv(&[service]), None).unwrap().service, kind);
            assert!(prepare(argv(&[service, "other"]), None).is_err());
            assert!(prepare(argv(&[service]), Some(Box::new(std::io::empty()))).is_err());
        }
        assert!(prepare(vec!["connect".into(), "1.2.3.4".into()], None).is_err());
    }
    #[test]
    fn fixed_scripts_use_exact_stdin_and_no_service_name_limit() {
        let script = format!(
            "printf '%s' 'a b'; echo \"$HOME\"\n#{}",
            "x".repeat(32 * 1024)
        );
        let mut value = prepare(argv(&["shell", "-T", "sh", "-c", &script]), None).unwrap();
        assert_eq!(value.command, "sh -s");
        let mut input = String::new();
        value
            .input
            .as_mut()
            .unwrap()
            .read_to_string(&mut input)
            .unwrap();
        assert_eq!(input, format!("{script}\n"));
    }
    #[test]
    fn oversized_exec_out_fixed_scripts_stream_exact_bytes() {
        let actual = crate::commands::emulator_check::Request::Inspect.args();
        assert!(actual[3].len() > 4096);
        let quoted = format!(
            "printf '%s' 'a b'; echo \"$HOME\"\n#{}",
            "x'".repeat(16 * 1024)
        );
        for words in [
            actual,
            vec!["exec-out".into(), "sh".into(), "-c".into(), quoted],
        ] {
            let script = words[3].clone();
            let mut args = vec!["-s".into(), "emulator-5588".into()];
            args.extend(words);
            let mut value = prepare(args, None).unwrap();
            assert_eq!(value.service, 1);
            assert_eq!(value.command, "sh -s");
            let mut bytes = Vec::new();
            value
                .input
                .as_mut()
                .unwrap()
                .read_to_end(&mut bytes)
                .unwrap();
            assert_eq!(bytes, [script.as_bytes(), b"\n"].concat());
        }
    }
    #[test]
    fn oversized_exec_out_never_reinterprets_binary_input_or_extra_arguments() {
        let script = "x".repeat(5000);
        assert!(prepare(
            argv(&["exec-out", "sh", "-c", &script]),
            Some(Box::new(std::io::Cursor::new(vec![0, 255])))
        )
        .is_err());
        assert!(prepare(argv(&["exec-out", "sh", "-c", &script, "arg"]), None).is_err());
        assert!(prepare(
            argv(&["exec-out", "sh", "-c", &format!("{script}\0")]),
            None
        )
        .is_err());
        let mut value = prepare(
            argv(&["exec-out", "sh", "-c", "printf 'x'"]),
            Some(Box::new(std::io::Cursor::new(vec![0, 255]))),
        )
        .unwrap();
        assert_eq!(value.command, format!("'sh' '-c' {}", quote("printf 'x'")));
        let mut bytes = Vec::new();
        value
            .input
            .as_mut()
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(bytes, [0, 255]);
    }
    #[test]
    fn binary_upload_keeps_binary_input_separate_from_shell_program() {
        let input = Box::new(std::io::Cursor::new(vec![0, 255, b'\n']));
        let mut value = prepare(
            argv(&["shell", "sh", "-c", "exec cat > '/data/fixed'"]),
            Some(input),
        )
        .unwrap();
        assert_eq!(
            value.command,
            format!("sh -c {}", quote("exec cat > '/data/fixed'"))
        );
        let mut bytes = Vec::new();
        value
            .input
            .as_mut()
            .unwrap()
            .read_to_end(&mut bytes)
            .unwrap();
        assert_eq!(bytes, [0, 255, b'\n']);
    }
    #[test]
    fn exec_out_preserves_each_argument_and_binary_shell_v2_transport() {
        let value = prepare(argv(&["exec-out", "sh", "-c", "printf 'a b'"]), None).unwrap();
        assert_eq!(value.service, 1);
        assert_eq!(
            value.command,
            "'sh' '-c' 'printf '\\''a b'\\''' ".trim_end()
        );
    }
    #[test]
    fn terminal_control_eof_does_not_make_denial_successful() {
        assert!(!control_success(2, b""));
        assert!(!control_success(
            2,
            b"adbd cannot run as root in production builds"
        ));
        assert!(control_success(2, b"adbd is already running as root\n"));
        assert!(control_success(2, b"restarting adbd as root\n"));
        assert!(!control_success(3, b"remount failed"));
        assert!(control_success(3, b"remount succeeded\n"));
    }
    #[test]
    fn device_state_mapping_keeps_authentication_failures_distinct() {
        assert_eq!(state(7), "device");
        assert_eq!(state(2), "unauthorized");
        assert_eq!(state(3), "no permissions");
        assert_eq!(state(5), "offline");
    }
}
