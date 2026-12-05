use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::process::Stdio;
use std::time::Duration;
use tauri::{AppHandle, Manager};
#[cfg(any(test, feature = "emulator-driver"))]
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWriteExt};
use tokio::process::Command as TokioCommand;
use tokio::sync::oneshot;

use crate::commands::operations::{AdbOperation, DeviceSerial};
use crate::utils::{logger, platform};

const OUTPUT_LIMIT_BYTES: usize = 64 * 1024;
const TRUNCATION_MARKER: &str = "\n[output truncated]";
const READER_DRAIN_DEADLINE: Duration = Duration::from_secs(3);

#[cfg(all(target_os = "macos", voboost_native_adb))]
struct NativeCancellation(std::sync::Arc<std::sync::atomic::AtomicBool>);

#[cfg(all(target_os = "macos", voboost_native_adb))]
impl Drop for NativeCancellation {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::Release);
    }
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
async fn native_request(
    app: &AppHandle,
    args: Vec<String>,
    deadline: Duration,
    operation: &'static str,
    stdout_limit: Option<usize>,
    input: Option<Box<dyn std::io::Read + Send>>,
) -> Result<BinaryCommandResult, String> {
    let serial = args
        .get(1)
        .filter(|_| args.first().map(String::as_str) == Some("-s"))
        .cloned();
    native_request_with(
        app,
        serial,
        deadline,
        operation,
        move |deadline, cancel| match stdout_limit {
            Some(limit) => crate::adb::execute(args, deadline, limit, input, cancel),
            None => crate::adb::execute_text(args, deadline, input, cancel),
        },
    )
    .await
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
async fn native_request_with(
    app: &AppHandle,
    serial: Option<String>,
    deadline: Duration,
    operation: &'static str,
    execute: impl FnOnce(
            Duration,
            std::sync::Arc<std::sync::atomic::AtomicBool>,
        ) -> Result<crate::adb::Output, String>
        + Send
        + 'static,
) -> Result<BinaryCommandResult, String> {
    let keys = app
        .path()
        .home_dir()
        .map_err(|_| "cannot resolve host ADB key directory")?
        .join(".android");
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _cancellation = NativeCancellation(std::sync::Arc::clone(&cancel));
    let started = std::time::Instant::now();
    logger::log(
        "DEBUG",
        &format!("Starting native ADB operation: {operation}"),
    );
    let worker = tokio::task::spawn_blocking(move || {
        let _supervision = serial
            .as_deref()
            .map(crate::commands::device_lock::retain_serial_supervision);
        crate::adb::initialize(&keys)?;
        let deadline = deadline
            .checked_sub(started.elapsed())
            .filter(|remaining| !remaining.is_zero())
            .ok_or("native ADB operation timed out during initialization")?;
        let result = execute(deadline, cancel);
        if result.as_ref().is_err_and(|error| error == crate::adb::UNCONFIRMED_TERMINATION) {
            logger::log(
                "ERROR",
                &format!("Native ADB operation {operation}: {}", crate::adb::UNCONFIRMED_TERMINATION),
            );
        }
        result
    });
    let result = tokio::time::timeout(deadline, worker)
        .await
        .map_err(|_| format!("Operation '{operation}' timed out"))?
        .map_err(|_| "native ADB supervisor failed")??;
    logger::log("DEBUG", &format!("Native ADB operation completed: {operation} elapsedMs={} success={} exit={:?} stdoutBytes={} stderrBytes={}", started.elapsed().as_millis(), result.success, result.exit_code, result.stdout.len(), result.stderr.len()));
    Ok(BinaryCommandResult {
        success: result.success,
        exit_code: result.exit_code,
        stdout: result.stdout,
        stderr: result.stderr,
    })
}

#[cfg(any(test, all(target_os = "macos", voboost_native_adb)))]
fn native_text(
    result: BinaryCommandResult,
    operation: &AdbOperation,
) -> Result<CommandResult, String> {
    let stdout = if matches!(operation, AdbOperation::InspectOperation) {
        String::from_utf8(result.stdout).map_err(|_| "Operation output is not valid UTF-8")?
    } else {
        String::from_utf8_lossy(&result.stdout).into_owned()
    };
    Ok(CommandResult {
        success: result.success,
        exit_code: result.exit_code,
        stdout,
        stderr: result.stderr,
    })
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
fn native_args(operation: &AdbOperation, serial: Option<&DeviceSerial>) -> Vec<String> {
    let mut args = Vec::new();
    if let Some(serial) = serial {
        args.extend(["-s".into(), serial.as_str().into()]);
    }
    args.extend(operation.adb_args());
    args
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
fn native_backend_enabled() -> bool {
    true
}

#[cfg(any(test, all(target_os = "macos", voboost_native_adb)))]
fn native_observation_text(result: BinaryCommandResult) -> Result<CommandResult, String> {
    Ok(CommandResult {
        success: result.success,
        exit_code: result.exit_code,
        stdout: String::from_utf8(result.stdout).map_err(|_| "passive read is not UTF-8")?,
        stderr: result.stderr,
    })
}

#[cfg(any(test, all(target_os = "macos", voboost_native_adb)))]
fn native_output_limit(operation: &AdbOperation) -> Option<usize> {
    matches!(operation, AdbOperation::Observe).then_some(crate::observe_core::MAX_WIRE_BYTES)
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
async fn execute_native_operation(
    app: AppHandle,
    operation: AdbOperation,
    serial: Option<DeviceSerial>,
    deadline: Duration,
) -> Result<CommandResult, String> {
    let input = observation_input(&operation)?;
    let args = if input.is_some() {
        observation_args(serial.as_ref().ok_or("observation device serial missing")?)
    } else {
        native_args(&operation, serial.as_ref())
    };
    let input =
        input.map(|bytes| Box::new(std::io::Cursor::new(bytes)) as Box<dyn std::io::Read + Send>);
    let output = native_request(
        &app,
        args,
        operation.deadline().min(deadline),
        operation.id(),
        native_output_limit(&operation),
        input,
    )
    .await?;
    let result = if matches!(operation, AdbOperation::Observe) {
        native_observation_text(output)?
    } else {
        native_text(output, &operation)?
    };
    if result.success && matches!(operation, AdbOperation::ObserveDeviceWorkflow) {
        crate::commands::device_workflow::parse_device_report(result.stdout.as_bytes())?;
    }
    Ok(result)
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
struct VerifiedNativeInput {
    reader: Box<dyn std::io::Read + Send>,
    size: u64,
    expected_size: u64,
    sha256: Sha256,
    expected_sha256: String,
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
impl std::io::Read for VerifiedNativeInput {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let read = self.reader.read(buffer)?;
        self.size = self
            .size
            .checked_add(read as u64)
            .ok_or_else(|| std::io::Error::other("packaged artifact size overflow"))?;
        if self.size > self.expected_size {
            return Err(std::io::Error::other(
                "packaged artifact exceeds voboost.json size",
            ));
        }
        self.sha256.update(&buffer[..read]);
        if read == 0
            && (self.size != self.expected_size
                || hex::encode(self.sha256.clone().finalize()) != self.expected_sha256)
        {
            return Err(std::io::Error::other(
                "packaged artifact changed during upload",
            ));
        }
        Ok(read)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdbDevice {
    pub serial: String,
    pub state: String,
    pub model: Option<String>,
    pub product: Option<String>,
}

#[derive(Debug)]
pub struct CommandResult {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

#[derive(Debug)]
pub(crate) struct BinaryCommandResult {
    pub success: bool,
    pub exit_code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

/// Start ADB server
#[tauri::command]
pub async fn start_adb_server(app: AppHandle) -> Result<(), String> {
    start_adb_server_bounded(app, AdbOperation::StartServer.deadline()).await
}

pub(crate) async fn start_adb_server_bounded(
    app: AppHandle,
    deadline: Duration,
) -> Result<(), String> {
    let run_dry = dry_run_enabled(&app);

    if run_dry {
        logger::log("DEBUG", "[DRY-RUN] Would start ADB server");
        return Ok(());
    }

    #[cfg(all(target_os = "macos", voboost_native_adb))]
    if native_backend_enabled() {
        native_request(
            &app,
            vec!["start-server".into()],
            deadline,
            "start-server",
            None,
            None,
        )
        .await?;
        return Ok(());
    }

    let adb = platform::get_adb_executable(&app)?;

    logger::log(
        "DEBUG",
        &format!("Starting ADB server: {:?}", adb.display_path()),
    );

    let result = execute_operation_at_path_bounded(
        adb,
        AdbOperation::StartServer,
        None,
        deadline,
        run_bounded_process,
    )
    .await?;
    if !result.success {
        return Err("ADB start-server operation failed".to_string());
    }

    logger::log("DEBUG", "ADB server started");
    Ok(())
}

pub(crate) fn retained_devices(
    options: &crate::LaunchOptions,
    devices: Vec<AdbDevice>,
) -> Vec<AdbDevice> {
    devices
        .into_iter()
        .filter(|device| options.accepts_device(&device.serial))
        .collect()
}

fn operation_device(
    options: &crate::LaunchOptions,
    operation: &AdbOperation,
    requested: Option<DeviceSerial>,
) -> Result<Option<DeviceSerial>, String> {
    if matches!(
        operation,
        AdbOperation::StartServer | AdbOperation::ListDevices
    ) {
        if requested.is_some() {
            return Err("global ADB operation does not accept a device serial".into());
        }
        return Ok(None);
    }
    options.resolve_device(requested)
}

/// Get list of connected devices
#[tauri::command]
pub async fn get_devices(app: AppHandle) -> Result<Vec<AdbDevice>, String> {
    get_devices_bounded(app, AdbOperation::ListDevices.deadline()).await
}

pub(crate) async fn get_devices_bounded(
    app: AppHandle,
    deadline: Duration,
) -> Result<Vec<AdbDevice>, String> {
    let run_dry = dry_run_enabled(&app);

    if run_dry {
        logger::log("DEBUG", "[DRY-RUN] Returning mock connected device");
        return Ok(vec![AdbDevice {
            serial: "MOCK_DEVICE_123".to_string(),
            state: "device".to_string(),
            model: Some("Voboost Test".to_string()),
            product: Some("voyah".to_string()),
        }]);
    }

    #[cfg(all(target_os = "macos", voboost_native_adb))]
    if native_backend_enabled() {
        let keys = app
            .path()
            .home_dir()
            .map_err(|_| "cannot resolve host ADB key directory")?
            .join(".android");
        let worker = tokio::task::spawn_blocking(move || {
            crate::adb::initialize(&keys)?;
            crate::adb::devices()
        });
        let devices = tokio::time::timeout(deadline, worker)
            .await
            .map_err(|_| "native ADB enumeration timed out")?
            .map_err(|_| "native ADB enumeration supervisor failed")??;
        let devices: Vec<AdbDevice> = devices
            .into_iter()
            .map(|device| AdbDevice {
                serial: device.serial,
                state: device.state,
                model: device.model,
                product: device.product,
            })
            .collect();
        return Ok(retained_devices(
            &app.state::<crate::LaunchOptions>(),
            devices,
        ));
    }

    let adb = platform::get_adb_executable(&app)?;

    let result = execute_operation_at_path_bounded(
        adb,
        AdbOperation::ListDevices,
        None,
        deadline,
        run_bounded_process,
    )
    .await?;
    if !result.success {
        return Err("ADB list-devices operation failed".to_string());
    }
    // `adb devices -l` already prints `model:` and `product:` tokens per
    // device, which `parse_devices_output` extracts. The previous per-device
    // `getprop` enrichment spawned up to 2*N extra ADB subprocesses on every
    // poll (every 2 s in the GUI), so it has been removed: the `-l` output is
    // the single source of model/product, matching the adb-security spec's
    // "Device enumeration" requirement.
    let devices = parse_devices_output(&result.stdout);
    Ok(retained_devices(
        &app.state::<crate::LaunchOptions>(),
        devices,
    ))
}

/// Wrap a shell script argument in single quotes for safe transport through
/// `adb shell`.
///
/// `adb shell` joins all arguments after `shell` with spaces and sends the
/// resulting string to the device's shell, which then re-parses it. This means
/// an argument like `mkdir -p /x && chown root /x` passed as a single argv
/// element arrives on the device as `... sh -c mkdir -p /x && chown root /x`
/// — the `&&` is split by the device shell and `sh -c` only receives `mkdir`
/// (with no argument), producing `mkdir: Needs 1 argument`.
///
/// Wrapping the script in single quotes preserves it as one token through the
/// device shell. Embedded single quotes are escaped with the standard
/// `'\''` idiom.
fn shell_quote_single(script: &str) -> String {
    // Already quoted? Leave as-is to avoid double-quoting.
    if script.starts_with('\'') && script.ends_with('\'') && script.len() >= 2 {
        return script.to_string();
    }
    let escaped = script.replace('\'', "'\\''");
    format!("'{}'", escaped)
}

/// Detect `sh -c <script>` patterns in the argument vector and quote the
/// `<script>` so it survives `adb shell`'s space-join + device-shell re-parse.
///
/// Returns a new argument vector with the script arguments safely quoted.
/// Arguments that do not follow a `-c` flag are left untouched.
fn quote_shell_scripts(args: &[String]) -> Vec<String> {
    let mut out: Vec<String> = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        out.push(args[i].clone());
        // Look for the pattern: current == "-c" AND a script follows.
        if args[i] == "-c" && i + 1 < args.len() {
            let script = &args[i + 1];
            // Only quote when the script contains shell metacharacters that
            // would otherwise be split by the device shell.
            let needs_quote = script.chars().any(|c| {
                matches!(
                    c,
                    ' ' | '\t'
                        | '&'
                        | '|'
                        | ';'
                        | '>'
                        | '<'
                        | '('
                        | ')'
                        | '$'
                        | '`'
                        | '*'
                        | '?'
                        | '"'
                        | '\''
                )
            });
            if needs_quote {
                out.push(shell_quote_single(script));
            } else {
                out.push(script.clone());
            }
            i += 2;
        } else {
            i += 1;
        }
    }
    out
}

fn dry_run_enabled(app: &AppHandle) -> bool {
    app.state::<crate::LaunchOptions>().dry_run()
}

pub(crate) async fn execute_operation(
    app: AppHandle,
    operation: AdbOperation,
    device_serial: Option<DeviceSerial>,
) -> Result<CommandResult, String> {
    let device_serial = operation_device(
        &app.state::<crate::LaunchOptions>(),
        &operation,
        device_serial,
    )?;
    let dry_run = dry_run_enabled(&app);
    #[cfg(all(target_os = "macos", voboost_native_adb))]
    if !dry_run && native_backend_enabled() {
        let deadline = operation.deadline();
        return execute_native_operation(app, operation, device_serial, deadline).await;
    }
    if !dry_run {
        if let Some(input) = observation_input(&operation)? {
            let serial = device_serial.ok_or("observation device serial missing")?;
            let result = run_bounded_binary_process_with_input(
                platform::get_adb_executable(&app)?,
                observation_args(&serial),
                operation.deadline(),
                operation.id(),
                OUTPUT_LIMIT_BYTES,
                false,
                Some(input),
            )
            .await?;
            return Ok(CommandResult {
                success: result.success,
                exit_code: result.exit_code,
                stdout: String::from_utf8(result.stdout)
                    .map_err(|_| "observation output is not UTF-8")?,
                stderr: result.stderr,
            });
        }
    }
    execute_operation_with(
        dry_run,
        operation,
        device_serial,
        || platform::get_adb_executable(&app),
        run_bounded_process,
    )
    .await
}

pub(crate) async fn execute_operation_bounded(
    app: AppHandle,
    operation: AdbOperation,
    device_serial: Option<DeviceSerial>,
    deadline: Duration,
) -> Result<CommandResult, String> {
    let device_serial = operation_device(
        &app.state::<crate::LaunchOptions>(),
        &operation,
        device_serial,
    )?;
    let dry_run = dry_run_enabled(&app);
    if dry_run {
        return execute_operation(app, operation, device_serial).await;
    }
    #[cfg(all(target_os = "macos", voboost_native_adb))]
    if native_backend_enabled() {
        return execute_native_operation(app, operation, device_serial, deadline).await;
    }
    if let Some(input) = observation_input(&operation)? {
        let serial = device_serial.ok_or("observation device serial missing")?;
        let result = run_bounded_binary_process_with_input(
            platform::get_adb_executable(&app)?,
            observation_args(&serial),
            deadline,
            operation.id(),
            OUTPUT_LIMIT_BYTES,
            false,
            Some(input),
        )
        .await?;
        return Ok(CommandResult {
            success: result.success,
            exit_code: result.exit_code,
            stdout: String::from_utf8(result.stdout)
                .map_err(|_| "observation output is not UTF-8")?,
            stderr: result.stderr,
        });
    }
    execute_operation_at_path_bounded(
        platform::get_adb_executable(&app)?,
        operation,
        device_serial,
        deadline,
        run_bounded_process,
    )
    .await
}

fn observation_input(operation: &AdbOperation) -> Result<Option<Vec<u8>>, String> {
    #[cfg(any(test, feature = "emulator-driver"))]
    return super::emulator_check::observation_input(operation);
    #[cfg(not(any(test, feature = "emulator-driver")))]
    {
        let _ = operation;
        Ok(None)
    }
}

fn snapshot_operation(operation: &AdbOperation) -> bool {
    #[cfg(any(test, feature = "emulator-driver"))]
    return matches!(
        operation,
        AdbOperation::EmulatorCheck(super::emulator_check::Request::Snapshot)
            | AdbOperation::EmulatorLegacySnapshot
    );
    #[cfg(not(any(test, feature = "emulator-driver")))]
    {
        let _ = operation;
        false
    }
}

fn binary_output_authorized(operation: &AdbOperation) -> bool {
    #[cfg(test)]
    if matches!(operation, AdbOperation::DownloadLogs) {
        return true;
    }
    #[cfg(feature = "emulator-driver")]
    if matches!(
        operation,
        AdbOperation::EmulatorCheck(super::emulator_check::Request::OwnerLogExport { .. })
    ) {
        return true;
    }
    #[cfg(any(test, feature = "emulator-driver"))]
    if matches!(
        operation,
        AdbOperation::EmulatorLegacySnapshot
            | AdbOperation::EmulatorCheck(
                super::emulator_check::Request::Snapshot
                    | super::emulator_check::Request::AnrServerStack {}
                    | super::emulator_check::Request::BootObservation {}
                    | super::emulator_check::Request::LocaleObservation {}
                    | super::emulator_check::Request::FixtureState
                    | super::emulator_check::Request::FixtureClassification {}
                    | super::emulator_check::Request::PackageInventory {}
                    | super::emulator_check::Request::PackageList {}
                    | super::emulator_check::Request::ResidentStatus {}
                    | super::emulator_check::Request::LauncherPageObserve { .. }
                    | super::emulator_check::Request::Inspect
                    | super::emulator_check::Request::Screenshot { .. }
            )
    ) {
        return true;
    }
    matches!(
        operation,
        AdbOperation::DiagnosticRead(_)
            | AdbOperation::ClusterUninstallProvisionalExport
            | AdbOperation::ReadUpdateManifest
    )
}

pub(crate) async fn execute_binary_operation(
    app: AppHandle,
    operation: AdbOperation,
    device_serial: DeviceSerial,
    stdout_limit: usize,
) -> Result<BinaryCommandResult, String> {
    let deadline = operation.deadline();
    execute_binary_operation_bounded(app, operation, device_serial, stdout_limit, deadline).await
}

pub(crate) async fn execute_binary_operation_bounded(
    app: AppHandle,
    operation: AdbOperation,
    device_serial: DeviceSerial,
    stdout_limit: usize,
    deadline: Duration,
) -> Result<BinaryCommandResult, String> {
    app.state::<crate::LaunchOptions>()
        .validate_device(&device_serial)?;
    if !binary_output_authorized(&operation) {
        return Err("binary ADB output is not authorized for this operation".to_string());
    }
    if dry_run_enabled(&app) {
        return Err("log download is unavailable in dry-run mode".to_string());
    }
    #[cfg(all(target_os = "macos", voboost_native_adb))]
    if native_backend_enabled() {
        if let AdbOperation::DiagnosticRead(source) = operation {
            return native_request_with(
                &app,
                Some(device_serial.as_str().into()),
                deadline,
                source.name(),
                move |remaining, cancel| {
                    crate::adb::execute_diagnostic(device_serial, source, remaining, cancel)
                },
            )
            .await;
        }
        let input = observation_input(&operation)?;
        let args = if input.is_some() {
            observation_args(&device_serial)
        } else {
            native_args(&operation, Some(&device_serial))
        };
        let input = input
            .map(|bytes| Box::new(std::io::Cursor::new(bytes)) as Box<dyn std::io::Read + Send>);
        return native_request(
            &app,
            args,
            deadline,
            operation.id(),
            Some(stdout_limit),
            input,
        )
        .await;
    }
    let operation_id = operation.id();
    let input = observation_input(&operation)?;
    let args = if input.is_some() {
        observation_args(&device_serial)
    } else {
        binary_operation_args(&operation, &device_serial)
    };
    logger::log("DEBUG", &format!("Starting operation: {operation_id}"));
    let result = run_bounded_binary_process_with_input(
        platform::get_adb_executable(&app)?,
        args,
        deadline,
        operation_id,
        stdout_limit,
        snapshot_operation(&operation),
        input,
    )
    .await
    .map_err(|error| {
        if snapshot_operation(&operation) {
            logger::log("DEBUG", &format!("UI capture process failed: {error}"));
        }
        error
    })?;
    if result.success {
        logger::log("DEBUG", &format!("Operation completed: {operation_id}"));
    } else {
        logger::log(
            "DEBUG",
            &format!(
                "Operation failed: {operation_id} (exit status: {:?})",
                result.exit_code
            ),
        );
    }
    Ok(result)
}

#[cfg(any(test, feature = "emulator-driver"))]
struct FaultCancellation(std::sync::Arc<std::sync::Mutex<Option<oneshot::Sender<()>>>>);

#[cfg(any(test, feature = "emulator-driver"))]
impl Drop for FaultCancellation {
    fn drop(&mut self) {
        cancel_fault(&self.0);
    }
}

#[cfg(any(test, feature = "emulator-driver"))]
fn cancel_fault(sender: &std::sync::Mutex<Option<oneshot::Sender<()>>>) {
    if let Ok(mut sender) = sender.lock() {
        if let Some(sender) = sender.take() {
            let _ = sender.send(());
        }
    }
}

#[cfg(any(test, feature = "emulator-driver"))]
async fn read_fault_stdout(
    reader: impl AsyncRead + Unpin,
    on_armed: impl FnOnce(&str) -> Result<(), String>,
) -> Result<String, String> {
    let mut reader = BufReader::new(reader.take(16_385));
    let mut output = Vec::new();
    let mut callback = Some(on_armed);
    let mut lines = 0;
    loop {
        let mut line = Vec::new();
        if reader
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| "diagnostic stream read failed")?
            == 0
        {
            break;
        }
        lines += 1;
        if lines > 2 || output.len() + line.len() > 16_384 || !line.ends_with(b"\n") {
            return Err("diagnostic stream exceeds its closed envelope".into());
        }
        let text = std::str::from_utf8(&line).map_err(|_| "diagnostic stream is not UTF-8")?;
        if let Some(callback) = callback.take() {
            callback(
                text.strip_suffix('\n')
                    .ok_or("diagnostic arm line incomplete")?,
            )?;
        }
        output.extend_from_slice(&line);
    }
    if lines != 2 {
        return Err("diagnostic terminal line missing".into());
    }
    String::from_utf8(output).map_err(|_| "diagnostic output is not UTF-8".into())
}

/// The only interactive ADB child: a CLI-owned stdin pipe is the lifetime of
/// a fixed signed diagnostic. CLI death closes this pipe even if its parent
/// still retains the original request input. The native owner accepts EOF only.
#[cfg(any(test, feature = "emulator-driver"))]
pub(crate) async fn execute_fault_window(
    app: AppHandle,
    request: crate::commands::emulator_check::Request,
    serial: DeviceSerial,
    on_armed: impl FnOnce(&str) -> Result<(), String> + Send + 'static,
) -> Result<CommandResult, String> {
    app.state::<crate::LaunchOptions>()
        .validate_device(&serial)?;
    if !matches!(
        request,
        crate::commands::emulator_check::Request::FaultWindow { .. }
    ) || dry_run_enabled(&app)
    {
        return Err("live diagnostic input is not authorized".into());
    }
    request.validate()?;
    #[cfg(all(target_os = "macos", voboost_native_adb))]
    if native_backend_enabled() {
        return native_fault_window(app, request, serial, on_armed).await;
    }
    let operation = AdbOperation::EmulatorCheck(request);
    let executable = platform::get_adb_executable(&app)?;
    let mut command = executable.command()?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let _authority = executable;
    let child = TokioCommand::from(command)
        .args(binary_operation_args(&operation, &serial))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "diagnostic ADB child could not start")?;
    supervise_fault_child(child, on_armed, tokio::io::stdin()).await
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
#[cfg(any(test, feature = "emulator-driver"))]
async fn fault_input_eof(mut input: impl AsyncRead + Unpin) -> Result<(), String> {
    let mut byte = [0_u8; 1];
    match input.read(&mut byte).await {
        Ok(0) => Ok(()),
        Ok(_) => Err("diagnostic input permits only EOF".into()),
        Err(_) => Err("diagnostic input read failed".into()),
    }
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
#[cfg(any(test, feature = "emulator-driver"))]
fn read_native_fault_stdout(
    reader: impl std::io::Read,
    on_armed: impl FnOnce(&str) -> Result<(), String>,
) -> Result<String, String> {
    use std::io::BufRead;
    let mut reader = std::io::BufReader::new(reader.take(16_385));
    let mut output = Vec::new();
    let mut callback = Some(on_armed);
    let mut lines = 0;
    loop {
        let mut line = Vec::new();
        if reader
            .read_until(b'\n', &mut line)
            .map_err(|_| "diagnostic stream read failed")?
            == 0
        {
            break;
        }
        lines += 1;
        if lines > 2 || output.len() + line.len() > 16_384 || !line.ends_with(b"\n") {
            return Err("diagnostic stream exceeds its closed envelope".into());
        }
        let text = std::str::from_utf8(&line).map_err(|_| "diagnostic stream is not UTF-8")?;
        if let Some(callback) = callback.take() {
            callback(
                text.strip_suffix('\n')
                    .ok_or("diagnostic arm line incomplete")?,
            )?;
        }
        output.extend_from_slice(&line);
    }
    if lines != 2 {
        return Err("diagnostic terminal line missing".into());
    }
    String::from_utf8(output).map_err(|_| "diagnostic output is not UTF-8".into())
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
#[cfg(any(test, feature = "emulator-driver"))]
async fn native_fault_window(
    app: AppHandle,
    request: crate::commands::emulator_check::Request,
    serial: DeviceSerial,
    on_armed: impl FnOnce(&str) -> Result<(), String> + Send + 'static,
) -> Result<CommandResult, String> {
    if !crate::adb::is_emulator() {
        return Err("live diagnostics require the selected emulator device".into());
    }
    let keys = app
        .path()
        .home_dir()
        .map_err(|_| "cannot resolve host ADB key directory")?
        .join(".android");
    let operation = AdbOperation::EmulatorCheck(request);
    let args = binary_operation_args(&operation, &serial);
    let deadline = Duration::from_secs(100);
    let started = std::time::Instant::now();
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _cancellation = NativeCancellation(std::sync::Arc::clone(&cancel));
    let (writer_sender, writer_receiver) = oneshot::channel();
    let mut worker = tokio::task::spawn_blocking(move || -> Result<CommandResult, String> {
        let supervision = crate::commands::device_lock::retain_serial_supervision(serial.as_str());
        crate::adb::initialize(&keys)?;
        let remaining = deadline
            .checked_sub(started.elapsed())
            .filter(|time| !time.is_zero())
            .ok_or("diagnostic deadline expired during initialization")?;
        let (reader, writer, completion) = crate::adb::open_stream(args, remaining, cancel)?;
        writer_sender
            .send(writer)
            .map_err(|_| "diagnostic input owner stopped")?;
        let stdout = read_native_fault_stdout(reader, on_armed);
        let cleaned = completion.wait_terminal(Duration::from_secs(12));
        if !completion.terminal_observed() {
            std::thread::spawn(move || {
                let _retained = supervision;
                while !completion.terminal_observed() {
                    let _ = completion.wait_terminal(Duration::from_secs(12));
                }
            });
            return Err("diagnostic native termination not observed; supervision retained".into());
        }
        let output = completion
            .output()
            .ok_or("diagnostic native output missing")??;
        let stdout = stdout?;
        cleaned?;
        Ok(CommandResult {
            success: output.success,
            exit_code: output.exit_code,
            stdout,
            stderr: output.stderr,
        })
    });
    tokio::time::timeout(deadline, async {
        let mut writer = writer_receiver
            .await
            .map_err(|_| "diagnostic native input unavailable")?;
        tokio::select! {
            result = &mut worker => result.map_err(|_| "diagnostic native supervisor failed")?,
            eof = fault_input_eof(tokio::io::stdin()) => {
                eof?;
                writer.close_stdin()?;
                worker.await.map_err(|_| "diagnostic native supervisor failed")?
            }
        }
    })
    .await
    .map_err(|_| "diagnostic native operation timed out")?
}

#[cfg(any(test, feature = "emulator-driver"))]
async fn supervise_fault_child(
    mut child: tokio::process::Child,
    on_armed: impl FnOnce(&str) -> Result<(), String> + Send + 'static,
    mut input: impl AsyncRead + Unpin + Send + 'static,
) -> Result<CommandResult, String> {
    #[cfg(unix)]
    let process_group = child.id();
    #[cfg(not(unix))]
    let process_group = None;
    let stdout = child.stdout.take().ok_or("diagnostic stdout missing")?;
    let stderr = child.stderr.take().ok_or("diagnostic stderr missing")?;
    let mut stdin = child.stdin.take().ok_or("diagnostic stdin missing")?;
    let (sender, receiver) = oneshot::channel();
    let cancellation = FaultCancellation(std::sync::Arc::new(std::sync::Mutex::new(Some(sender))));
    let input_task = tokio::spawn(async move {
        let result = tokio::io::copy(&mut input, &mut stdin).await;
        drop(stdin);
        result
            .map(|_| ())
            .map_err(|error| format!("diagnostic stdin failed: {error}"))
    });
    let stream_failure = std::sync::Arc::new(std::sync::Mutex::new(None));
    let retained_failure = std::sync::Arc::clone(&stream_failure);
    let stdout_cancellation = std::sync::Arc::clone(&cancellation.0);
    let stdout_task = tokio::spawn(async move {
        let result = read_fault_stdout(stdout, on_armed).await;
        if let Err(error) = &result {
            if let Ok(mut failure) = retained_failure.lock() {
                *failure = Some(error.clone());
            }
            cancel_fault(&stdout_cancellation);
        }
        result
    });
    let diagnostic_stderr = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let retained_stderr = std::sync::Arc::clone(&diagnostic_stderr);
    let stderr_task = tokio::spawn(async move {
        let result = read_bounded(stderr).await;
        if let Ok(output) = &result {
            if let Ok(mut retained) = retained_stderr.lock() {
                *retained = output.chars().take(1024).collect();
            }
        }
        result
    });
    let supervisor = tokio::spawn(supervise_process(
        child,
        stdout_task,
        stderr_task,
        Duration::from_secs(100),
        "emulator-fault-window",
        receiver,
        process_group,
        None,
        Some(ProcessInput::Streaming(input_task)),
    ));
    let result = supervisor
        .await
        .map_err(|_| "diagnostic supervisor failed")?;
    if let Ok(mut sender) = cancellation.0.lock() {
        sender.take();
    }
    let result = result.map_err(|supervision| {
        let failure = stream_failure.lock().ok().and_then(|value| value.clone());
        let stderr = diagnostic_stderr
            .lock()
            .ok()
            .map(|value| value.clone())
            .unwrap_or_default();
        format!(
            "{supervision}; diagnostic stream: {}; stderr: {stderr}",
            failure.as_deref().unwrap_or("unavailable")
        )
    })?;
    Ok(CommandResult {
        success: result.success,
        exit_code: result.exit_code,
        stdout: result.stdout,
        stderr: result.stderr,
    })
}

// The native state diagnostic accepts only fixed S/R control frames and bounded receipts.
#[cfg(any(test, feature = "emulator-driver"))]
async fn next_native_outage_control(
    input: &mut (impl AsyncRead + Unpin),
    count: &mut usize,
    released: &mut bool,
) -> Result<Option<[u8; 2]>, String> {
    let mut first = [0u8; 1];
    match input.read(&mut first).await {
        Ok(0) => return Ok(None),
        Ok(1) => (),
        _ => return Err("native outage control read failed".into()),
    }
    let mut newline = [0u8; 1];
    input
        .read_exact(&mut newline)
        .await
        .map_err(|_| "incomplete native outage control")?;
    *count += 1;
    if *count > 13
        || newline[0] != b'\n'
        || !matches!(first[0], b'S' | b'R')
        || first[0] == b'R' && *released
    {
        return Err("invalid native outage control".into());
    }
    if first[0] == b'R' {
        *released = true;
    }
    Ok(Some([first[0], b'\n']))
}

#[cfg(any(test, feature = "emulator-driver"))]
async fn read_native_outage_stdout(
    reader: impl AsyncRead + Unpin,
    mut on_line: impl FnMut(&str) -> Result<(), String>,
) -> Result<String, String> {
    let mut reader = BufReader::new(reader.take(65_537));
    let mut output = Vec::new();
    let mut count = 0;
    loop {
        let mut line = Vec::new();
        if reader
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| "native outage stream read failed")?
            == 0
        {
            break;
        }
        count += 1;
        if count > 16 || output.len() + line.len() > 65_536 || !line.ends_with(b"\n") {
            return Err("native outage stream exceeds bound".into());
        }
        let text = std::str::from_utf8(&line).map_err(|_| "native outage stream is not UTF-8")?;
        on_line(
            text.strip_suffix('\n')
                .ok_or("native outage line incomplete")?,
        )?;
        output.extend_from_slice(&line);
    }
    if count < 3 {
        return Err("native outage terminal line missing".into());
    }
    String::from_utf8(output).map_err(|_| "native outage output is not UTF-8".into())
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
#[cfg(any(test, feature = "emulator-driver"))]
fn read_native_outage_stdout_sync(
    reader: impl std::io::Read,
    mut on_line: impl FnMut(&str) -> Result<(), String>,
) -> Result<String, String> {
    use std::io::BufRead;
    let mut reader = std::io::BufReader::new(reader.take(65_537));
    let mut output = Vec::new();
    let mut count = 0;
    loop {
        let mut line = Vec::new();
        if reader
            .read_until(b'\n', &mut line)
            .map_err(|_| "native outage stream read failed")?
            == 0
        {
            break;
        }
        count += 1;
        if count > 16 || output.len() + line.len() > 65_536 || !line.ends_with(b"\n") {
            return Err("native outage stream exceeds bound".into());
        }
        let text = std::str::from_utf8(&line).map_err(|_| "native outage stream is not UTF-8")?;
        on_line(
            text.strip_suffix('\n')
                .ok_or("native outage line incomplete")?,
        )?;
        output.extend_from_slice(&line);
    }
    if count < 3 {
        return Err("native outage terminal line missing".into());
    }
    String::from_utf8(output).map_err(|_| "native outage output is not UTF-8".into())
}

#[cfg(any(test, feature = "emulator-driver"))]
pub(crate) async fn execute_native_state_outage(
    app: AppHandle,
    request: crate::commands::emulator_check::Request,
    serial: DeviceSerial,
    on_line: impl FnMut(&str) -> Result<(), String> + Send + 'static,
) -> Result<CommandResult, String> {
    app.state::<crate::LaunchOptions>()
        .validate_device(&serial)?;
    if !request.native_state_outage() || dry_run_enabled(&app) {
        return Err("native outage is not authorized".into());
    }
    request.validate()?;
    #[cfg(all(target_os = "macos", voboost_native_adb))]
    if native_backend_enabled() {
        return native_state_outage(app, request, serial, on_line).await;
    }
    let operation = AdbOperation::EmulatorCheck(request);
    let executable = platform::get_adb_executable(&app)?;
    let mut command = executable.command()?;
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let _authority = executable;
    let child = TokioCommand::from(command)
        .args(binary_operation_args(&operation, &serial))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "native outage ADB child could not start")?;
    supervise_native_outage_child(child, on_line, tokio::io::stdin()).await
}

#[cfg(any(test, feature = "emulator-driver"))]
async fn supervise_native_outage_child(
    mut child: tokio::process::Child,
    on_line: impl FnMut(&str) -> Result<(), String> + Send + 'static,
    mut input: impl AsyncRead + Unpin + Send + 'static,
) -> Result<CommandResult, String> {
    #[cfg(unix)]
    let process_group = child.id();
    #[cfg(not(unix))]
    let process_group = None;
    let stdout = child.stdout.take().ok_or("native outage stdout missing")?;
    let stderr = child.stderr.take().ok_or("native outage stderr missing")?;
    let mut stdin = child.stdin.take().ok_or("native outage stdin missing")?;
    let (sender, receiver) = oneshot::channel();
    let cancellation = FaultCancellation(std::sync::Arc::new(std::sync::Mutex::new(Some(sender))));
    let input_task = tokio::spawn(async move {
        let mut count = 0;
        let mut released = false;
        while let Some(frame) =
            next_native_outage_control(&mut input, &mut count, &mut released).await?
        {
            stdin
                .write_all(&frame)
                .await
                .map_err(|_| "native outage control write failed")?;
            stdin
                .flush()
                .await
                .map_err(|_| "native outage control flush failed")?;
        }
        drop(stdin);
        Ok(())
    });
    let failure = std::sync::Arc::new(std::sync::Mutex::new(None));
    let retained = std::sync::Arc::clone(&failure);
    let cancel = std::sync::Arc::clone(&cancellation.0);
    let stdout_task = tokio::spawn(async move {
        let result = read_native_outage_stdout(stdout, on_line).await;
        if let Err(error) = &result {
            if let Ok(mut f) = retained.lock() {
                *f = Some(error.clone());
            }
            cancel_fault(&cancel);
        }
        result
    });
    let stderr_task = tokio::spawn(read_bounded(stderr));
    let result = tokio::spawn(supervise_process(
        child,
        stdout_task,
        stderr_task,
        Duration::from_secs(100),
        "native-state-outage",
        receiver,
        process_group,
        None,
        Some(ProcessInput::Streaming(input_task)),
    ))
    .await
    .map_err(|_| "native outage supervisor failed")?;
    if let Ok(mut sender) = cancellation.0.lock() {
        sender.take();
    }
    let result = result.map_err(|error| {
        format!(
            "{error}; native outage stream: {}",
            failure
                .lock()
                .ok()
                .and_then(|v| v.clone())
                .unwrap_or_else(|| "unavailable".into())
        )
    })?;
    Ok(CommandResult {
        success: result.success,
        exit_code: result.exit_code,
        stdout: result.stdout,
        stderr: result.stderr,
    })
}

#[cfg(all(target_os = "macos", voboost_native_adb))]
#[cfg(any(test, feature = "emulator-driver"))]
async fn native_state_outage(
    app: AppHandle,
    request: crate::commands::emulator_check::Request,
    serial: DeviceSerial,
    on_line: impl FnMut(&str) -> Result<(), String> + Send + 'static,
) -> Result<CommandResult, String> {
    use std::io::Write;
    if !crate::adb::is_emulator() {
        return Err("native outage requires emulator".into());
    }
    let keys = app
        .path()
        .home_dir()
        .map_err(|_| "cannot resolve host ADB key directory")?
        .join(".android");
    let args = binary_operation_args(&AdbOperation::EmulatorCheck(request), &serial);
    let deadline = Duration::from_secs(100);
    let started = std::time::Instant::now();
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let _cancellation = NativeCancellation(std::sync::Arc::clone(&cancel));
    let (writer_sender, writer_receiver) = oneshot::channel();
    let mut worker = tokio::task::spawn_blocking(move || -> Result<CommandResult, String> {
        let supervision = crate::commands::device_lock::retain_serial_supervision(serial.as_str());
        crate::adb::initialize(&keys)?;
        let remaining = deadline
            .checked_sub(started.elapsed())
            .filter(|time| !time.is_zero())
            .ok_or("native outage deadline expired")?;
        let (reader, writer, completion) = crate::adb::open_stream(args, remaining, cancel)?;
        writer_sender
            .send(writer)
            .map_err(|_| "native outage input owner stopped")?;
        let stdout = read_native_outage_stdout_sync(reader, on_line);
        let cleaned = completion.wait_terminal(Duration::from_secs(12));
        if !completion.terminal_observed() {
            std::thread::spawn(move || {
                let _retained = supervision;
                while !completion.terminal_observed() {
                    let _ = completion.wait_terminal(Duration::from_secs(12));
                }
            });
            return Err("native outage termination not observed; supervision retained".into());
        }
        let output = completion
            .output()
            .ok_or("native outage output missing")??;
        let stdout = stdout?;
        cleaned?;
        Ok(CommandResult {
            success: output.success,
            exit_code: output.exit_code,
            stdout,
            stderr: output.stderr,
        })
    });
    tokio::time::timeout(deadline, async {
        let mut writer = writer_receiver.await.map_err(|_| "native outage input unavailable")?;
        let mut input = tokio::io::stdin(); let mut count = 0; let mut released = false;
        loop {
            tokio::select! {
                result = &mut worker => return result.map_err(|_| "native outage supervisor failed")?,
                frame = next_native_outage_control(&mut input, &mut count, &mut released) => match frame? {
                    Some(bytes) => writer.write_all(&bytes).map_err(|_| "native outage control write failed")?,
                    None => { writer.close_stdin()?; return worker.await.map_err(|_| "native outage supervisor failed")?; }
                }
            }
        }
    }).await.map_err(|_| "native outage operation timed out")?
}

pub(crate) async fn stage_cluster_install(
    app: &AppHandle,
    serial: &DeviceSerial,
    transaction: &str,
    bytes: Vec<u8>,
) -> Result<(), String> {
    use voboost_contract_core::qnx_pairing::MAX_INSTALL_SETUP;
    app.state::<crate::LaunchOptions>().validate_device(serial)?;
    if dry_run_enabled(app) || !voboost_contract_core::digest(transaction)
        || !(1..=MAX_INSTALL_SETUP).contains(&bytes.len())
    {
        return Err("Cluster install staging is not authorized".into());
    }
    let operation = AdbOperation::StageClusterInstall {
        transaction: transaction.into(),
        size: bytes.len(),
    };
    #[cfg(all(target_os = "macos", voboost_native_adb))]
    let result = {
        struct Input(std::io::Cursor<Vec<u8>>);
        impl std::io::Read for Input {
            fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
                std::io::Read::read(&mut self.0, buffer)
            }
        }
        impl Drop for Input {
            fn drop(&mut self) {
                self.0.get_mut().fill(0);
            }
        }
        native_request(app, native_args(&operation, Some(serial)), operation.deadline(), operation.id(), Some(64), Some(Box::new(Input(std::io::Cursor::new(bytes))))).await?
    };
    #[cfg(not(all(target_os = "macos", voboost_native_adb)))]
    let result = run_bounded_binary_process_with_input(
        platform::get_adb_executable(app)?, binary_operation_args(&operation, serial),
        operation.deadline(), operation.id(), 64, false, Some(bytes),
    ).await?;
    if result.success && result.stderr.is_empty()
        && matches!(result.stdout.as_slice(), b"staged\n" | b"retained\n")
    {
        Ok(())
    } else {
        Err(format!("The head unit did not seal the Cluster installation setup (exit {:?})", result.exit_code))
    }
}

#[cfg(any(test, feature = "emulator-driver"))]
pub(crate) async fn install_emulator_fixture(
    app: &AppHandle,
    serial: &DeviceSerial,
    fixture: super::emulator_check::FixtureInstall,
) -> Result<BinaryCommandResult, String> {
    const DEADLINE: Duration = Duration::from_secs(120);
    const OUTPUT_LIMIT: usize = 4096;
    const OPERATION: &str = "install-emulator-fixture";

    app.state::<crate::LaunchOptions>().validate_device(serial)?;
    if dry_run_enabled(app) {
        return Err("fixture installation is unavailable in dry-run mode".into());
    }
    let (args, bytes) = fixture.into_command(serial);
    #[cfg(all(target_os = "macos", voboost_native_adb))]
    return native_request(
        app,
        args,
        DEADLINE,
        OPERATION,
        Some(OUTPUT_LIMIT),
        Some(Box::new(std::io::Cursor::new(bytes))),
    )
    .await;
    #[cfg(not(all(target_os = "macos", voboost_native_adb)))]
    run_binary_process(
        platform::get_adb_executable(app)?,
        args,
        DEADLINE,
        OPERATION,
        OUTPUT_LIMIT,
        false,
        Some(bytes),
    )
    .await
}

pub(crate) async fn execute_stream_operation(
    app: AppHandle,
    operation: AdbOperation,
    device_serial: DeviceSerial,
    mut reader: Box<dyn std::io::Read + Send>,
    expected_size: u64,
    expected_sha256: &str,
) -> Result<CommandResult, String> {
    app.state::<crate::LaunchOptions>()
        .validate_device(&device_serial)?;
    if !matches!(
        operation,
        AdbOperation::StreamProductFile { .. }
            | AdbOperation::ClusterUninstallFinalize
            | AdbOperation::ClusterUninstallProvisional
            | AdbOperation::OfflineStage(super::operations::OfflineStage::StreamFile { .. })
    ) {
        return Err("stream input is not authorized for this operation".to_string());
    }
    if dry_run_enabled(&app) {
        return Err("product upload is unavailable in dry-run mode".to_string());
    }
    #[cfg(all(target_os = "macos", voboost_native_adb))]
    if native_backend_enabled() {
        let input = VerifiedNativeInput {
            reader,
            size: 0,
            expected_size,
            sha256: Sha256::new(),
            expected_sha256: expected_sha256.into(),
        };
        return native_request(
            &app,
            native_args(&operation, Some(&device_serial)),
            operation.deadline(),
            operation.id(),
            None,
            Some(Box::new(input)),
        )
        .await
        .and_then(|output| native_text(output, &operation));
    }
    let operation_id = operation.id();
    let args = binary_operation_args(&operation, &device_serial);
    let executable = platform::get_adb_executable(&app)?;
    let command = executable.command()?;
    #[cfg(unix)]
    let command = {
        use std::os::unix::process::CommandExt;
        let mut command = command;
        command.process_group(0);
        command
    };
    #[cfg(not(unix))]
    let command = command;
    let _authority = executable;
    let mut child = TokioCommand::from(command)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| format!("Operation '{operation_id}' could not start"))?;
    #[cfg(unix)]
    let process_group = child.id();
    #[cfg(not(unix))]
    let process_group = None;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| format!("Operation '{operation_id}' stdin unavailable"))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("Operation '{operation_id}' stdout unavailable"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| format!("Operation '{operation_id}' stderr unavailable"))?;
    let stdout_task = tokio::spawn(read_bounded(stdout));
    let stderr_task = tokio::spawn(read_bounded(stderr));
    let (cancel_tx, cancel_rx) = oneshot::channel();
    let mut cancellation = ProcessCancellation::new(cancel_tx);
    let supervision = Some(crate::commands::device_lock::retain_serial_supervision(
        device_serial.as_str(),
    ));
    let supervisor = tokio::spawn(supervise_process(
        child,
        stdout_task,
        stderr_task,
        operation.deadline(),
        operation_id,
        cancel_rx,
        process_group,
        supervision,
        None,
    ));
    let mut buffer = [0_u8; 64 * 1024];
    let mut size = 0_u64;
    let mut hasher = Sha256::new();
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|_| "packaged artifact read failed during upload".to_string())?;
        if read == 0 {
            break;
        }
        size = size
            .checked_add(read as u64)
            .ok_or_else(|| "packaged artifact size overflow".to_string())?;
        if size > expected_size {
            return Err("packaged artifact exceeds voboost.json size".to_string());
        }
        hasher.update(&buffer[..read]);
        stdin
            .write_all(&buffer[..read])
            .await
            .map_err(|_| "ADB product stream closed before completion".to_string())?;
    }
    finalize_product_stream(stdin).await?;
    if size != expected_size || hex::encode(hasher.finalize()) != expected_sha256 {
        return Err("packaged artifact changed during upload".to_string());
    }
    let result = supervisor
        .await
        .map_err(|_| format!("Operation '{operation_id}' supervisor failed"))?;
    cancellation.disarm();
    let result = result?;
    Ok(CommandResult {
        success: result.success,
        exit_code: result.exit_code,
        stdout: result.stdout,
        stderr: result.stderr,
    })
}

async fn finalize_product_stream(mut stdin: tokio::process::ChildStdin) -> Result<(), String> {
    stdin
        .shutdown()
        .await
        .map_err(|_| "ADB product stream could not be finalized".to_string())?;
    // `shutdown` flushes the async writer but does not make ownership of the
    // OS pipe obvious. Consume and drop the handle before awaiting adb so the
    // device-side `cat` always observes EOF.
    drop(stdin);
    Ok(())
}

fn binary_operation_args(operation: &AdbOperation, serial: &DeviceSerial) -> Vec<String> {
    let mut args = vec!["-s".to_string(), serial.as_str().to_string()];
    let operation_args = operation.adb_args();
    // adb shell joins argv for a device-shell reparse; exec-out escapes its
    // argv itself. The product stream uses shell even though its stdin is binary.
    if operation_args.first().map(String::as_str) == Some("shell") {
        args.extend(quote_shell_scripts(&operation_args));
    } else {
        args.extend(operation_args);
    }
    args
}

async fn execute_operation_with<Resolve, Run, RunFuture>(
    dry_run: bool,
    operation: AdbOperation,
    device_serial: Option<DeviceSerial>,
    resolve_adb_path: Resolve,
    run: Run,
) -> Result<CommandResult, String>
where
    Resolve: FnOnce() -> Result<platform::AdbExecutable, String>,
    Run: FnOnce(platform::AdbExecutable, Vec<String>, Duration, &'static str) -> RunFuture,
    RunFuture: std::future::Future<Output = Result<CommandResult, String>>,
{
    if dry_run {
        logger::log(
            "DEBUG",
            &format!("[DRY-RUN] Operation {} skipped", operation.id()),
        );
        return Ok(CommandResult {
            success: true,
            exit_code: Some(0),
            stdout: String::new(),
            stderr: String::new(),
        });
    }

    execute_operation_at_path(resolve_adb_path()?, operation, device_serial, run).await
}

async fn execute_operation_at_path<Run, RunFuture>(
    adb: platform::AdbExecutable,
    operation: AdbOperation,
    device_serial: Option<DeviceSerial>,
    run: Run,
) -> Result<CommandResult, String>
where
    Run: FnOnce(platform::AdbExecutable, Vec<String>, Duration, &'static str) -> RunFuture,
    RunFuture: std::future::Future<Output = Result<CommandResult, String>>,
{
    let deadline = operation.deadline();
    execute_operation_at_path_bounded(adb, operation, device_serial, deadline, run).await
}

async fn execute_operation_at_path_bounded<Run, RunFuture>(
    adb: platform::AdbExecutable,
    operation: AdbOperation,
    device_serial: Option<DeviceSerial>,
    deadline: Duration,
    run: Run,
) -> Result<CommandResult, String>
where
    Run: FnOnce(platform::AdbExecutable, Vec<String>, Duration, &'static str) -> RunFuture,
    RunFuture: std::future::Future<Output = Result<CommandResult, String>>,
{
    let operation_id = operation.id();
    let mut args = Vec::new();
    if let Some(serial) = device_serial {
        args.extend(["-s".to_string(), serial.as_str().to_string()]);
    }
    args.extend(quote_shell_scripts(&operation.adb_args()));

    logger::log("DEBUG", &format!("Starting operation: {}", operation_id));
    let result = run(adb, args, operation.deadline().min(deadline), operation_id).await?;
    if result.success && matches!(&operation, AdbOperation::ObserveDeviceWorkflow) {
        crate::commands::device_workflow::parse_device_report(result.stdout.as_bytes())?;
    }
    if result.success {
        logger::log("DEBUG", &format!("Operation completed: {}", operation_id));
    } else {
        logger::log(
            "DEBUG",
            &format!(
                "Operation failed: {} (exit status: {:?})",
                operation_id, result.exit_code
            ),
        );
    }
    Ok(result)
}

async fn run_bounded_process(
    executable: platform::AdbExecutable,
    args: Vec<String>,
    deadline: Duration,
    operation_id: &'static str,
) -> Result<CommandResult, String> {
    let command = executable.command()?;
    #[cfg(unix)]
    let command = {
        use std::os::unix::process::CommandExt;
        let mut command = command;
        command.process_group(0);
        command
    };
    #[cfg(not(unix))]
    let command = command;
    // Keep the verified file/directory authority alive through process
    // creation. On macOS the command path names the private re-verified stage;
    // on Windows the retained handles deny write/delete sharing for the EXE,
    // dependency directory and both required DLLs.
    let _authority = executable;
    let mut child = TokioCommand::from(command)
        .args(&args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| format!("Operation '{}' could not start", operation_id))?;
    #[cfg(unix)]
    let process_group = child.id();
    #[cfg(not(unix))]
    let process_group = None;

    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("Operation '{}' stdout unavailable", operation_id))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| format!("Operation '{}' stderr unavailable", operation_id))?;
    let stdout_limit = OUTPUT_LIMIT_BYTES;
    let strict_stdout_utf8 = matches!(
        operation_id,
        "device-install" | "device-restore" | "device-uninstall" | "inspect-operation"
    );
    let stdout_task = tokio::spawn(read_bounded_with_limit(
        stdout,
        stdout_limit,
        strict_stdout_utf8,
    ));
    let stderr_task = tokio::spawn(read_bounded(stderr));

    let (cancel_tx, cancel_rx) = oneshot::channel();
    let mut cancellation = ProcessCancellation::new(cancel_tx);
    let supervision = args
        .first()
        .filter(|flag| flag.as_str() == "-s")
        .and_then(|_| args.get(1))
        .map(|serial| crate::commands::device_lock::retain_serial_supervision(serial));
    // The supervisor, rather than this caller future, owns the process and its
    // pipe readers. If Tauri cancels/drops the command future, the guard sends
    // cancellation and the detached supervisor retains lifecycle ownership
    // until the child has been killed/reaped and both readers have terminated.
    let supervisor = tokio::spawn(supervise_process(
        child,
        stdout_task,
        stderr_task,
        deadline,
        operation_id,
        cancel_rx,
        process_group,
        supervision,
        None,
    ));
    let result = supervisor
        .await
        .map_err(|_| format!("Operation '{}' supervisor failed", operation_id))?;
    cancellation.disarm();
    let result = result?;
    Ok(CommandResult {
        success: result.success,
        exit_code: result.exit_code,
        stdout: result.stdout,
        stderr: result.stderr,
    })
}

#[cfg(test)]
async fn run_bounded_binary_process(
    executable: platform::AdbExecutable,
    args: Vec<String>,
    deadline: Duration,
    operation_id: &'static str,
    stdout_limit: usize,
    snapshot_diagnostics: bool,
) -> Result<BinaryCommandResult, String> {
    run_bounded_binary_process_with_input(
        executable,
        args,
        deadline,
        operation_id,
        stdout_limit,
        snapshot_diagnostics,
        None,
    )
    .await
}

fn observation_args(serial: &DeviceSerial) -> Vec<String> {
    ["-s", serial.as_str(), "shell", "-T", "sh", "-s"]
        .into_iter()
        .map(str::to_owned)
        .collect()
}

#[allow(clippy::too_many_arguments)]
async fn run_bounded_binary_process_with_input(
    executable: platform::AdbExecutable,
    args: Vec<String>,
    deadline: Duration,
    operation_id: &'static str,
    stdout_limit: usize,
    snapshot_diagnostics: bool,
    input: Option<Vec<u8>>,
) -> Result<BinaryCommandResult, String> {
    if input.as_ref().is_some_and(|bytes| bytes.len() > 128 * 1024) {
        return Err("observation stdin exceeds bound".into());
    }
    run_binary_process(
        executable, args, deadline, operation_id, stdout_limit, snapshot_diagnostics, input,
    )
    .await
}

#[allow(clippy::too_many_arguments)]
async fn run_binary_process(
    executable: platform::AdbExecutable,
    args: Vec<String>,
    deadline: Duration,
    operation_id: &'static str,
    stdout_limit: usize,
    snapshot_diagnostics: bool,
    input: Option<Vec<u8>>,
) -> Result<BinaryCommandResult, String> {
    #[cfg(not(any(test, feature = "emulator-driver")))]
    let _ = snapshot_diagnostics;
    let command = executable.command()?;
    #[cfg(unix)]
    let command = {
        use std::os::unix::process::CommandExt;
        let mut command = command;
        command.process_group(0);
        command
    };
    #[cfg(not(unix))]
    let command = command;
    let _authority = executable;
    let mut child = TokioCommand::from(command)
        .args(&args)
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| format!("Operation '{}' could not start", operation_id))?;
    #[cfg(unix)]
    let process_group = child.id();
    #[cfg(not(unix))]
    let process_group = None;
    let input_task = input.map(|mut bytes| {
        let mut stdin = child.stdin.take().expect("piped observation stdin");
        tokio::spawn(async move {
            let sent = stdin.write_all(&bytes).await;
            bytes.fill(0);
            sent.map_err(|_| "observation stdin write failed".to_string())?;
            stdin
                .shutdown()
                .await
                .map_err(|_| "observation stdin close failed".to_string())?;
            drop(stdin);
            Ok(())
        })
    });
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("Operation '{}' stdout unavailable", operation_id))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| format!("Operation '{}' stderr unavailable", operation_id))?;
    let stdout_task = tokio::spawn(async move {
        let output = read_bounded_binary(stdout, stdout_limit).await;
        #[cfg(any(test, feature = "emulator-driver"))]
        if snapshot_diagnostics {
            let metadata = match &output {
                Ok(bytes) => crate::commands::emulator_check::snapshot_metadata(bytes),
                Err(error) => error.clone(),
            };
            logger::log("DEBUG", &format!("UI capture stdout: {metadata}"));
        }
        output
    });
    let stderr_task = tokio::spawn(async move {
        let output = read_bounded(stderr).await;
        #[cfg(any(test, feature = "emulator-driver"))]
        if snapshot_diagnostics {
            let diagnostic = match &output {
                Ok(text) => crate::commands::emulator_check::snapshot_diagnostic(text),
                Err(error) => error.clone(),
            };
            logger::log("DEBUG", &format!("UI capture stderr: {diagnostic}"));
        }
        output
    });
    let (cancel_tx, cancel_rx) = oneshot::channel();
    let mut cancellation = ProcessCancellation::new(cancel_tx);
    let supervision = args
        .first()
        .filter(|flag| flag.as_str() == "-s")
        .and_then(|_| args.get(1))
        .map(|serial| crate::commands::device_lock::retain_serial_supervision(serial));
    let supervisor = tokio::spawn(supervise_process(
        child,
        stdout_task,
        stderr_task,
        deadline,
        operation_id,
        cancel_rx,
        process_group,
        supervision,
        input_task.map(ProcessInput::Finite),
    ));
    let result = supervisor
        .await
        .map_err(|_| format!("Operation '{}' supervisor failed", operation_id))?;
    cancellation.disarm();
    let result = result?;
    Ok(BinaryCommandResult {
        success: result.success,
        exit_code: result.exit_code,
        stdout: result.stdout,
        stderr: result.stderr,
    })
}

struct ProcessCancellation(Option<oneshot::Sender<()>>);

impl ProcessCancellation {
    fn new(sender: oneshot::Sender<()>) -> Self {
        Self(Some(sender))
    }

    fn disarm(&mut self) {
        self.0.take();
    }
}

impl Drop for ProcessCancellation {
    fn drop(&mut self) {
        if let Some(sender) = self.0.take() {
            let _ = sender.send(());
        }
    }
}

fn terminate_process_group(process_group: Option<u32>) {
    #[cfg(unix)]
    if let Some(process_group) = process_group {
        unsafe {
            libc::kill(-(process_group as i32), libc::SIGKILL);
        }
    }
    #[cfg(not(unix))]
    let _ = process_group;
}

async fn terminate_and_reap(child: &mut tokio::process::Child, process_group: Option<u32>) {
    terminate_process_group(process_group);
    // Windows currently has no descendant process tree: adb.exe is the owned
    // child, and its retained executable/DLL handles remain alive until this
    // child is reaped. Do not infer Windows Job Object coverage from this path.
    let _ = child.kill().await;
    let _ = child.wait().await;
}

async fn finish_readers<Stdout, Stderr>(
    stdout_task: tokio::task::JoinHandle<Result<Stdout, String>>,
    stderr_task: tokio::task::JoinHandle<Result<Stderr, String>>,
    operation_id: &'static str,
) where
    Stdout: Send + 'static,
    Stderr: Send + 'static,
{
    let _ = await_reader_task(stdout_task, operation_id, "stdout").await;
    let _ = await_reader_task(stderr_task, operation_id, "stderr").await;
}

struct SupervisedOutput<Stdout, Stderr> {
    success: bool,
    exit_code: Option<i32>,
    stdout: Stdout,
    stderr: Stderr,
}

enum ProcessInput {
    // A bounded product payload must finish before a successful result.
    Finite(tokio::task::JoinHandle<Result<(), String>>),
    // Caller EOF controls the live diagnostic, but its producer ends with the child.
    #[cfg(any(test, feature = "emulator-driver"))]
    Streaming(tokio::task::JoinHandle<Result<(), String>>),
}

impl ProcessInput {
    fn task_mut(&mut self) -> &mut tokio::task::JoinHandle<Result<(), String>> {
        match self {
            Self::Finite(task) => task,
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::Streaming(task) => task,
        }
    }
    fn into_task(self) -> tokio::task::JoinHandle<Result<(), String>> {
        match self {
            Self::Finite(task) => task,
            #[cfg(any(test, feature = "emulator-driver"))]
            Self::Streaming(task) => task,
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn supervise_process<Stdout, Stderr>(
    mut child: tokio::process::Child,
    stdout_task: tokio::task::JoinHandle<Result<Stdout, String>>,
    stderr_task: tokio::task::JoinHandle<Result<Stderr, String>>,
    deadline: Duration,
    operation_id: &'static str,
    mut cancellation: oneshot::Receiver<()>,
    process_group: Option<u32>,
    // Lock-to-reap: the guard may outlive the command future that minted it.
    // Holding it for the whole body defers a parked device-lock release to the
    // end of this supervision on every exit path below, including panics
    // (guard drop runs during unwind).
    supervision: Option<crate::commands::device_lock::SerialSupervisionGuard>,
    mut input_task: Option<ProcessInput>,
) -> Result<SupervisedOutput<Stdout, Stderr>, String>
where
    Stdout: Send + 'static,
    Stderr: Send + 'static,
{
    let expires = tokio::time::Instant::now() + deadline;
    let status = loop {
        tokio::select! {
            input = async {
                match input_task.as_mut() {
                    Some(task) => task.task_mut().await,
                    None => std::future::pending().await,
                }
            } => {
                input_task = None;
                if !matches!(input, Ok(Ok(()))) {
                    terminate_and_reap(&mut child, process_group).await;
                    finish_readers(stdout_task, stderr_task, operation_id).await;
                    return Err(format!("Operation '{}' stdin failed", operation_id));
                }
            }
            result = child.wait() => {
                break result.map_err(|_| format!("Operation '{}' wait failed", operation_id))?
            }
            _ = tokio::time::sleep_until(expires) => {
                if let Some(input) = input_task.take() { let task=input.into_task(); task.abort(); let _ = task.await; }
                terminate_and_reap(&mut child, process_group).await;
                finish_readers(stdout_task, stderr_task, operation_id).await;
                drop(supervision);
                return Err(format!("Operation '{}' timed out", operation_id));
            }
            _ = &mut cancellation => {
                if let Some(input) = input_task.take() { let task=input.into_task(); task.abort(); let _ = task.await; }
                terminate_and_reap(&mut child, process_group).await;
                finish_readers(stdout_task, stderr_task, operation_id).await;
                drop(supervision);
                return Err(format!("Operation '{}' cancelled", operation_id));
            }
        }
    };
    let input_result = if let Some(input) = input_task.take() {
        #[cfg(any(test, feature = "emulator-driver"))]
        let streaming = matches!(&input, ProcessInput::Streaming(_));
        #[cfg(not(any(test, feature = "emulator-driver")))]
        let streaming = false;
        let mut task = input.into_task();
        if streaming {
            // Join before draining: a retained caller must not keep child stdin alive
            // while an owned descendant still holds stdout/stderr.
            let pending = !task.is_finished();
            if pending {
                task.abort();
            }
            match task.await {
                Ok(Ok(())) => Ok(()),
                Err(error) if pending && error.is_cancelled() => Ok(()),
                _ => Err(format!("Operation '{}' stdin failed", operation_id)),
            }
        } else {
            match tokio::time::timeout_at(expires, &mut task).await {
                Ok(Ok(Ok(()))) => Ok(()),
                _ => {
                    task.abort();
                    let _ = task.await;
                    Err(format!("Operation '{}' stdin incomplete", operation_id))
                }
            }
        }
    } else {
        Ok(())
    };

    if operation_id == "emulator-check" {
        logger::log(
            "DEBUG",
            &format!("Operation process terminal: {operation_id} {status}"),
        );
    }
    let (stdout, stderr) = tokio::join!(
        await_reader_task(stdout_task, operation_id, "stdout"),
        await_reader_task(stderr_task, operation_id, "stderr")
    );
    if stdout
        .as_ref()
        .err()
        .is_some_and(ReaderTaskFailure::requires_process_group_cleanup)
        || stderr
            .as_ref()
            .err()
            .is_some_and(ReaderTaskFailure::requires_process_group_cleanup)
    {
        // The direct child has already exited, but an inherited pipe that is
        // still open at the drain deadline proves that the original process
        // group may retain a descendant. An ordinary reader failure after EOF
        // is not enough: after reap, a reused numeric PGID could be unrelated.
        // Use the PGID captured at spawn; child.id() is no longer available.
        terminate_process_group(process_group);
    }
    let stdout = stdout.map_err(ReaderTaskFailure::into_message)?;
    let stderr = stderr.map_err(ReaderTaskFailure::into_message)?;
    drop(supervision);
    input_result?;
    Ok(SupervisedOutput {
        success: status.success(),
        exit_code: status.code(),
        stdout,
        stderr,
    })
}

enum ReaderTaskFailure {
    Failed(String),
    DrainTimedOut(String),
}

impl ReaderTaskFailure {
    fn requires_process_group_cleanup(&self) -> bool {
        matches!(self, Self::DrainTimedOut(_))
    }

    fn into_message(self) -> String {
        match self {
            Self::Failed(message) | Self::DrainTimedOut(message) => message,
        }
    }
}

async fn await_reader_task<Output>(
    mut task: tokio::task::JoinHandle<Result<Output, String>>,
    operation_id: &'static str,
    stream: &'static str,
) -> Result<Output, ReaderTaskFailure>
where
    Output: Send + 'static,
{
    match tokio::time::timeout(READER_DRAIN_DEADLINE, &mut task).await {
        Ok(result) => result
            .map_err(|_| {
                ReaderTaskFailure::Failed(format!(
                    "Operation '{operation_id}' {stream} task failed"
                ))
            })?
            .map_err(ReaderTaskFailure::Failed),
        Err(_) => {
            task.abort();
            let _ = task.await;
            Err(ReaderTaskFailure::DrainTimedOut(format!(
                "Operation '{operation_id}' {stream} drain timed out"
            )))
        }
    }
}

async fn read_bounded<R>(mut reader: R) -> Result<String, String>
where
    R: AsyncRead + Unpin,
{
    read_bounded_with_limit(&mut reader, OUTPUT_LIMIT_BYTES, false).await
}

pub(super) async fn read_bounded_binary<R>(mut reader: R, limit: usize) -> Result<Vec<u8>, String>
where
    R: AsyncRead + Unpin,
{
    let mut retained = Vec::with_capacity(limit.min(64 * 1024));
    let mut buffer = [0_u8; 8192];
    let mut exceeded = false;
    let mut total = 0usize;
    let mut digest = Sha256::new();
    loop {
        let count = reader
            .read(&mut buffer)
            .await
            .map_err(|_| "Failed to read operation output".to_string())?;
        if count == 0 {
            break;
        }
        total = total.saturating_add(count);
        digest.update(&buffer[..count]);
        let remaining = limit.saturating_sub(retained.len());
        let copy_count = remaining.min(count);
        retained.extend_from_slice(&buffer[..copy_count]);
        exceeded |= copy_count < count;
    }
    if exceeded {
        return Err(format!(
            "Operation binary output exceeds its bound: bytes={total} limit={limit} sha256={}",
            hex::encode(digest.finalize())
        ));
    }
    Ok(retained)
}

async fn read_bounded_with_limit<R>(
    mut reader: R,
    limit: usize,
    strict_utf8: bool,
) -> Result<String, String>
where
    R: AsyncRead + Unpin,
{
    let mut retained = Vec::with_capacity(limit);
    let mut buffer = [0_u8; 8192];
    let mut truncated = false;
    loop {
        let count = reader
            .read(&mut buffer)
            .await
            .map_err(|_| "Failed to read operation output".to_string())?;
        if count == 0 {
            break;
        }
        let remaining = limit.saturating_sub(retained.len());
        let copy_count = remaining.min(count);
        retained.extend_from_slice(&buffer[..copy_count]);
        truncated |= copy_count < count;
    }

    let mut output = if strict_utf8 {
        String::from_utf8(retained)
            .map_err(|_| "Operation output is not valid UTF-8".to_string())?
    } else {
        String::from_utf8_lossy(&retained).into_owned()
    };
    if truncated {
        let mut boundary = (limit - TRUNCATION_MARKER.len()).min(output.len());
        while boundary > 0 && !output.is_char_boundary(boundary) {
            boundary -= 1;
        }
        output.truncate(boundary);
        output.push_str(TRUNCATION_MARKER);
    }
    Ok(output)
}

/// Parse `adb devices -l` output
fn parse_devices_output(output: &str) -> Vec<AdbDevice> {
    let mut devices = Vec::new();

    for line in output.lines().skip(1) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }

        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() >= 2 {
            let serial = parts[0].to_string();
            let state = parts[1].to_string();

            let mut model = None;
            let mut product = None;

            for part in &parts[2..] {
                if let Some(m) = part.strip_prefix("model:") {
                    model = Some(m.to_string());
                }
                if let Some(p) = part.strip_prefix("product:") {
                    product = Some(p.to_string());
                }
            }

            devices.push(AdbDevice {
                serial,
                state,
                model,
                product,
            });
        }
    }

    devices
}

#[cfg(test)]
mod tests {
    #[cfg(all(target_os = "macos", voboost_native_adb))]
    #[tokio::test]
    async fn native_fault_input_accepts_only_eof_and_preserves_closed_output() {
        assert!(super::fault_input_eof(tokio::io::empty()).await.is_ok());
        assert!(super::fault_input_eof(&b"x"[..])
            .await
            .unwrap_err()
            .contains("only EOF"));
        let armed = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let retained = std::sync::Arc::clone(&armed);
        let output = super::read_native_fault_stdout(&b"armed\nclosed\n"[..], move |line| {
            assert_eq!(line, "armed");
            retained.store(true, std::sync::atomic::Ordering::Release);
            Ok(())
        })
        .unwrap();
        assert!(armed.load(std::sync::atomic::Ordering::Acquire));
        assert_eq!(output, "armed\nclosed\n");
        for bytes in [
            &b"armed\n"[..],
            &b"armed\nclosed\nextra\n"[..],
            &b"armed\npartial"[..],
            &b"\xff\nclosed\n"[..],
        ] {
            assert!(super::read_native_fault_stdout(bytes, |_| Ok(())).is_err());
        }
    }
    use super::*;

    #[tokio::test]
    async fn native_outage_controls_are_closed_bounded_and_release_is_single_use() {
        let mut input = &b"S\nR\nS\n"[..];
        let mut count = 0;
        let mut released = false;
        assert_eq!(
            next_native_outage_control(&mut input, &mut count, &mut released)
                .await
                .unwrap(),
            Some(*b"S\n")
        );
        assert_eq!(
            next_native_outage_control(&mut input, &mut count, &mut released)
                .await
                .unwrap(),
            Some(*b"R\n")
        );
        assert_eq!(
            next_native_outage_control(&mut input, &mut count, &mut released)
                .await
                .unwrap(),
            Some(*b"S\n")
        );
        assert_eq!(
            next_native_outage_control(&mut input, &mut count, &mut released)
                .await
                .unwrap(),
            None
        );
        for bad in [&b"R\n"[..], &b"Sx"[..], &b"S"[..], &b"x\n"[..]] {
            let mut input = bad;
            let mut count = 0;
            let mut already_released = true;
            assert!(
                next_native_outage_control(&mut input, &mut count, &mut already_released)
                    .await
                    .is_err()
            );
        }
        let mut input = &b"S\n"[..];
        let mut count = 13;
        let mut released = false;
        assert!(
            next_native_outage_control(&mut input, &mut count, &mut released)
                .await
                .is_err()
        );
    }
    #[tokio::test]
    async fn native_outage_stream_delivers_each_bounded_line_and_rejects_partial() {
        let mut seen = Vec::new();
        let text =
            read_native_outage_stdout(&b"armed\nsnapshot\nnative-closed\nclosed\n"[..], |line| {
                seen.push(line.to_owned());
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(seen, ["armed", "snapshot", "native-closed", "closed"]);
        assert!(text.ends_with("closed\n"));
        assert!(
            read_native_outage_stdout(&b"armed\npartial"[..], |_| Ok(()))
                .await
                .is_err()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn native_outage_supervisor_forwards_only_fixed_controls_and_reaps_terminal() {
        use std::os::unix::process::CommandExt;
        let mut command = std::process::Command::new("/bin/sh");
        command.args(["-c", "printf 'armed\\n'; read a; test \"$a\" = S || exit 9; printf 'snapshot\\n'; read b; test \"$b\" = R || exit 10; printf 'released\\n'; if read c; then exit 11; fi; printf 'native-closed\\nclosed\\n'"]);
        command.process_group(0);
        let child = TokioCommand::from(command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let (input, mut writer) = tokio::io::duplex(64);
        let (sender, mut lines) = tokio::sync::mpsc::unbounded_channel();
        let task = tokio::spawn(supervise_native_outage_child(
            child,
            move |line| {
                sender
                    .send(line.to_owned())
                    .map_err(|_| "receiver lost".to_string())
            },
            input,
        ));
        assert_eq!(lines.recv().await.as_deref(), Some("armed"));
        writer.write_all(b"S\n").await.unwrap();
        assert_eq!(lines.recv().await.as_deref(), Some("snapshot"));
        writer.write_all(b"R\n").await.unwrap();
        assert_eq!(lines.recv().await.as_deref(), Some("released"));
        drop(writer);
        let result = tokio::time::timeout(Duration::from_secs(5), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(result.success);
        assert_eq!(result.exit_code, Some(0));
        assert!(result.stdout.ends_with("native-closed\nclosed\n"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn gui_device_target_reaches_actual_child_argv_and_rejects_foreign_dispatch() {
        use std::os::unix::fs::PermissionsExt;
        let root = std::env::temp_dir().join(format!(
            "gui-device-argv-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let helper = root.join("adb-fixture");
        std::fs::write(&helper, "#!/bin/sh\nprintf '%s\\n' \"$@\"\n").unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let launch = crate::parse_process_launch(["--device=emulator-5588".into()]).unwrap();
        assert_eq!(launch.mode, crate::LaunchMode::Gui);
        let options = launch.options(None).unwrap();
        for operation in [
            AdbOperation::WaitForDevice,
            AdbOperation::Root,
            AdbOperation::Reboot,
            AdbOperation::ReadBootId,
        ] {
            let serial = operation_device(&options, &operation, None).unwrap();
            let result = execute_operation_at_path_bounded(
                platform::AdbExecutable::unverified_for_test(helper.clone()),
                operation.clone(),
                serial.clone(),
                Duration::from_secs(3),
                run_bounded_process,
            )
            .await
            .unwrap();
            assert!(result.success);
            assert_eq!(
                result.stdout.lines().take(2).collect::<Vec<_>>(),
                ["-s", "emulator-5588"]
            );
            #[cfg(all(target_os = "macos", voboost_native_adb))]
            assert_eq!(
                &native_args(&operation, serial.as_ref())[..2],
                ["-s", "emulator-5588"]
            );
        }
        let retained = options.resolve_device(None).unwrap().unwrap();
        let binary = binary_operation_args(&AdbOperation::DownloadLogs, &retained);
        assert_eq!(&binary[..2], ["-s", "emulator-5588"]);
        let result = run_bounded_binary_process(
            platform::AdbExecutable::unverified_for_test(helper),
            binary,
            Duration::from_secs(3),
            "gui-device-binary",
            4096,
            false,
        )
        .await
        .unwrap();
        assert!(result.success);
        assert!(result.stdout.starts_with(b"-s\nemulator-5588\n"));
        let foreign = DeviceSerial::parse("USB-foreign".into()).unwrap();
        assert!(operation_device(&options, &AdbOperation::Reboot, Some(foreign.clone())).is_err());
        assert!(options.validate_device(&foreign).is_err());
        assert!(operation_device(&options, &AdbOperation::ListDevices, None)
            .unwrap()
            .is_none());
        assert!(operation_device(&options, &AdbOperation::StartServer, Some(retained)).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    const STRICT_OUTPUT_LIMIT_BYTES: usize = 1024 * 1024;

    #[test]
    fn test_parse_devices_output_empty() {
        let output = "List of devices attached\n\n";
        let devices = parse_devices_output(output);
        assert!(devices.is_empty());
    }

    #[test]
    fn test_parse_devices_output_single_device() {
        let output = "List of devices attached\nABC123\tdevice product:voyah model:Free\n";
        let devices = parse_devices_output(output);

        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].serial, "ABC123");
        assert_eq!(devices[0].state, "device");
        assert_eq!(devices[0].model, Some("Free".to_string()));
        assert_eq!(devices[0].product, Some("voyah".to_string()));
    }

    #[test]
    fn test_parse_devices_output_unauthorized() {
        let output = "List of devices attached\nABC123\tunauthorized\n";
        let devices = parse_devices_output(output);

        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].state, "unauthorized");
    }

    #[test]
    fn test_parse_devices_output_multiple() {
        let output = "List of devices attached\nABC123\tdevice\nDEF456\toffline\n";
        let devices = parse_devices_output(output);

        assert_eq!(devices.len(), 2);
    }

    #[test]
    fn test_shell_quote_single_plain() {
        assert_eq!(
            shell_quote_single("mkdir -p /data/voboost"),
            "'mkdir -p /data/voboost'"
        );
    }

    #[test]
    fn test_shell_quote_single_with_embedded_quote() {
        // Embedded single quote must be escaped with '\''.
        assert_eq!(
            shell_quote_single("grep -qF '# >>> voboost' /x"),
            "'grep -qF '\\''# >>> voboost'\\'' /x'"
        );
    }

    #[test]
    fn test_shell_quote_single_already_quoted() {
        // Already-quoted scripts must not be double-wrapped.
        assert_eq!(shell_quote_single("'already'"), "'already'");
    }

    #[test]
    fn test_quote_shell_scripts_su_sh_c() {
        let args: Vec<String> = vec![
            "shell".to_string(),
            "su".to_string(),
            "0".to_string(),
            "sh".to_string(),
            "-c".to_string(),
            "mkdir -p /data/voboost && chown root:root /data/voboost".to_string(),
        ];
        let out = quote_shell_scripts(&args);
        assert_eq!(out[0], "shell");
        assert_eq!(out[4], "-c");
        assert_eq!(
            out[5],
            "'mkdir -p /data/voboost && chown root:root /data/voboost'"
        );
    }

    #[test]
    fn test_quote_shell_scripts_no_c_flag() {
        // Commands without `-c` must be unchanged.
        let args: Vec<String> = vec![
            "shell".to_string(),
            "setenforce".to_string(),
            "0".to_string(),
        ];
        let out = quote_shell_scripts(&args);
        assert_eq!(out, args);
    }

    #[test]
    fn test_quote_shell_scripts_simple_script() {
        // A `-c` script with no shell metacharacters should not be quoted.
        let args: Vec<String> = vec![
            "shell".to_string(),
            "sh".to_string(),
            "-c".to_string(),
            "true".to_string(),
        ];
        let out = quote_shell_scripts(&args);
        assert_eq!(out[3], "true");
    }

    #[test]
    fn test_quote_shell_scripts_c_as_first_arg() {
        // `-c` as the very first argument (no preceding `sh`) must still be
        // detected and quoted so the script survives the device shell.
        let args: Vec<String> = vec!["-c".to_string(), "mkdir -p /data/voboost".to_string()];
        let out = quote_shell_scripts(&args);
        assert_eq!(out[0], "-c");
        assert_eq!(out[1], "'mkdir -p /data/voboost'");
    }

    #[test]
    fn test_quote_shell_scripts_trailing_c_without_script() {
        // A trailing `-c` with no following script must not panic and must
        // leave the vector unchanged.
        let args: Vec<String> = vec!["shell".to_string(), "sh".to_string(), "-c".to_string()];
        let out = quote_shell_scripts(&args);
        assert_eq!(out, args);
    }

    #[tokio::test]
    async fn dry_run_resolves_no_binary_and_spawns_no_process() {
        use std::cell::Cell;
        use std::rc::Rc;

        let resolutions = Rc::new(Cell::new(0));
        let observed_resolutions = Rc::clone(&resolutions);
        let spawns = Rc::new(Cell::new(0));
        let observed_spawns = Rc::clone(&spawns);

        let result = execute_operation_with(
            true,
            AdbOperation::Root,
            Some(DeviceSerial::parse("SERIAL-1".to_string()).unwrap()),
            move || {
                observed_resolutions.set(observed_resolutions.get() + 1);
                Ok(platform::AdbExecutable::unverified_for_test(
                    std::path::PathBuf::from("/unused/adb"),
                ))
            },
            move |_, _, _, _| {
                observed_spawns.set(observed_spawns.get() + 1);
                std::future::ready(Err("must not spawn".to_string()))
            },
        )
        .await
        .unwrap();

        assert!(result.success);
        assert_eq!(resolutions.get(), 0);
        assert_eq!(spawns.get(), 0);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn product_stream_finalization_delivers_eof_before_waiting_for_the_child() {
        let mut child = TokioCommand::new("/bin/sh")
            .args(["-c", "cat >/dev/null"])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        stdin.write_all(b"complete product bytes").await.unwrap();
        finalize_product_stream(stdin).await.unwrap();
        let status = tokio::time::timeout(Duration::from_secs(1), child.wait())
            .await
            .expect("child did not observe EOF")
            .unwrap();
        assert!(status.success());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fault_window_streams_armed_before_eof_and_reaps_terminal() {
        use std::os::unix::process::CommandExt;
        let mut command = std::process::Command::new("/bin/sh");
        command.args(["-c", "printf 'armed\\n'; cat >/dev/null; printf 'closed\\n'; printf 'retained diagnostic' >&2"]);
        command.process_group(0);
        let child = TokioCommand::from(command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let (input, retained) = tokio::io::duplex(16);
        let (armed_tx, armed_rx) = oneshot::channel();
        let task = tokio::spawn(supervise_fault_child(
            child,
            move |line| {
                assert_eq!(line, "armed");
                armed_tx.send(()).unwrap();
                Ok(())
            },
            input,
        ));
        tokio::time::timeout(Duration::from_secs(3), armed_rx)
            .await
            .unwrap()
            .unwrap();
        assert!(
            !task.is_finished(),
            "producer must remain alive while stdin is retained"
        );
        drop(retained);
        let result = tokio::time::timeout(Duration::from_secs(3), task)
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert!(result.success);
        assert_eq!(result.stdout, "armed\nclosed\n");
        assert_eq!(result.stderr, "retained diagnostic");

        let mut command = std::process::Command::new("/bin/sh");
        command.args(["-c", "printf 'foreign\\n'; cat >/dev/null"]);
        command.process_group(0);
        let child = TokioCommand::from(command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let (input, _retained) = tokio::io::duplex(16);
        let failure = tokio::time::timeout(
            Duration::from_secs(3),
            supervise_fault_child(child, |_| Err("foreign armed receipt".into()), input),
        )
        .await
        .unwrap();
        let error =
            failure.expect_err("invalid arm must cancel and reap while caller stdin stays open");
        assert!(error.contains("foreign armed receipt"), "{error}");

        let mut command = std::process::Command::new("/bin/sh");
        command.args([
            "-c",
            "printf 'emulator diagnostic rejected: target lifetime differs' >&2; exit 1",
        ]);
        command.process_group(0);
        let child = TokioCommand::from(command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let (input, _retained) = tokio::io::duplex(16);
        let error = tokio::time::timeout(
            Duration::from_secs(3),
            supervise_fault_child(child, |_| Ok(()), input),
        )
        .await
        .unwrap()
        .expect_err("rejected diagnostic must fail");
        assert!(
            error.contains("diagnostic terminal line missing"),
            "{error}"
        );
        assert!(error.contains("target lifetime differs"), "{error}");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn fault_window_cancellation_joins_stdin_and_reaps_owned_group() {
        use std::os::unix::process::CommandExt;
        struct PendingInput(std::sync::Arc<std::sync::atomic::AtomicBool>);
        impl tokio::io::AsyncRead for PendingInput {
            fn poll_read(
                self: std::pin::Pin<&mut Self>,
                _: &mut std::task::Context<'_>,
                _: &mut tokio::io::ReadBuf<'_>,
            ) -> std::task::Poll<std::io::Result<()>> {
                std::task::Poll::Pending
            }
        }
        impl Drop for PendingInput {
            fn drop(&mut self) {
                self.0.store(true, std::sync::atomic::Ordering::SeqCst);
            }
        }
        let root = std::env::temp_dir().join(format!(
            "voboost-fault-reap-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let path = root.join("pids");
        let mut command = std::process::Command::new("/bin/sh");
        command.args(["-c",&format!(r#"sleep 30 & worker=$!; printf '%s %s' "$$" "$worker" > '{}'; printf 'foreign\n'; wait"#,path.display())]);
        command.process_group(0);
        let child = TokioCommand::from(command)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        let dropped = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let result = tokio::time::timeout(
            READER_DRAIN_DEADLINE,
            supervise_fault_child(
                child,
                |_| Err("foreign armed receipt".into()),
                PendingInput(std::sync::Arc::clone(&dropped)),
            ),
        )
        .await
        .expect("rejected arm reached the reader drain deadline");
        assert!(result.unwrap_err().contains("foreign armed receipt"));
        assert!(
            dropped.load(std::sync::atomic::Ordering::SeqCst),
            "stdin producer must be aborted AND joined before supervisor returns"
        );
        let pids = std::fs::read_to_string(&path)
            .unwrap()
            .split_whitespace()
            .map(|value| value.parse::<i32>().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(pids.len(), 2);
        tokio::time::timeout(READER_DRAIN_DEADLINE, async {
            while pids.iter().any(|pid| unsafe { libc::kill(*pid, 0) } == 0) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("owned producer or descendant survived cancellation");
        assert_eq!(
            unsafe { libc::waitpid(pids[0], std::ptr::null_mut(), libc::WNOHANG) },
            -1,
            "direct producer was not reaped"
        );
        assert_eq!(
            std::io::Error::last_os_error().raw_os_error(),
            Some(libc::ECHILD)
        );
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn binary_log_export_is_bound_to_the_validated_selected_serial() {
        let serial = DeviceSerial::parse("vehicle-1".to_string()).unwrap();
        assert_eq!(
            binary_operation_args(&AdbOperation::DownloadLogs, &serial),
            [
                "-s",
                "vehicle-1",
                "shell",
                "-T",
                "sh",
                "-c",
                "'exec /data/voboost/voboost-daemon --logs'"
            ]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn log_export_shell_transport_preserves_binary_bytes_and_remote_failure() {
        let serial = DeviceSerial::parse("vehicle-1".into()).unwrap();
        let operation = AdbOperation::DownloadLogs;
        let raw = operation.adb_args();
        let args = binary_operation_args(&operation, &serial);
        assert_eq!(args.len(), 7);
        assert_eq!(&args[..6], ["-s", "vehicle-1", "shell", "-T", "sh", "-c"]);
        let decoded = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("printf '%s' {}", args.last().unwrap())])
            .output()
            .unwrap();
        assert!(decoded.status.success());
        assert_eq!(decoded.stdout, raw.last().unwrap().as_bytes());
        assert_eq!(decoded.stdout, b"exec /data/voboost/voboost-daemon --logs");
        for code in [0, 126] {
            let script = format!("printf 'VBOOSTLOG1\\000\\377'; if test {code} != 0; then printf 'log-export test-terminal\\n' >&2; fi; exit {code}");
            let result = run_bounded_binary_process(
                platform::AdbExecutable::unverified_for_test(std::path::PathBuf::from("/bin/sh")),
                vec!["-c".into(), script],
                Duration::from_secs(5),
                "log-transport-test",
                1024,
                false,
            )
            .await
            .unwrap();
            assert_eq!(result.success, code == 0);
            assert_eq!(result.exit_code, Some(code));
            assert_eq!(result.stdout, b"VBOOSTLOG1\0\xff");
            assert_eq!(
                result.stderr,
                if code == 0 {
                    ""
                } else {
                    "log-export test-terminal\n"
                }
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn snapshot_shell_transport_preserves_fixed_script_and_separated_streams() {
        let serial = DeviceSerial::parse("emulator-5562".into()).unwrap();
        let operation =
            AdbOperation::EmulatorCheck(crate::commands::emulator_check::Request::Snapshot);
        let raw = operation.adb_args();
        let transported = binary_operation_args(&operation, &serial);
        assert_eq!(
            &transported[..6],
            ["-s", "emulator-5562", "shell", "-T", "sh", "-c"]
        );
        assert_eq!(transported.len(), 7);
        let output = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                &format!("printf '%s' {}", transported.last().unwrap()),
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, raw.last().unwrap().as_bytes());
        let result = run_bounded_binary_process(
            platform::AdbExecutable::unverified_for_test(std::path::PathBuf::from("/bin/sh")),
            vec!["-c".into(), "printf '<?xml?><hierarchy></hierarchy>'; printf 'ui-capture test-terminal\\n' >&2; exit 23".into()],
            Duration::from_secs(5), "snapshot-transport-test", 1024, true,
        ).await.unwrap();
        assert!(!result.success);
        assert_eq!(result.exit_code, Some(23));
        assert_eq!(result.stdout, b"<?xml?><hierarchy></hierarchy>");
        assert_eq!(result.stderr, "ui-capture test-terminal\n");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn boot_observation_shell_transport_preserves_guards_and_remote_failure() {
        let serial = DeviceSerial::parse("emulator-5562".into()).unwrap();
        let operation = AdbOperation::EmulatorCheck(
            crate::commands::emulator_check::Request::BootObservation {},
        );
        let raw = operation.adb_args();
        let transported = binary_operation_args(&operation, &serial);
        assert_eq!(
            &transported[..6],
            ["-s", "emulator-5562", "shell", "-T", "sh", "-c"]
        );
        assert_eq!(transported.len(), 7);
        let script = raw.last().unwrap();
        let quoted = transported.last().unwrap();
        let output = std::process::Command::new("/bin/sh")
            .args(["-c", &format!("printf '%s' {quoted}")])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, script.as_bytes());
        // The shim follows adb shell's space-join and remote-shell reparse.
        // Override only the nested sh executable, keeping the final transported script exact.
        let fixture = "sh() { command sh -c 'getprop() { printf \"1\\n\"; }; id() { printf \"2000\\n\"; }; eval \"$1\"' fixture \"$2\"; }; ";
        let joined = format!("{fixture}{}", transported[4..].join(" "));
        let result = run_bounded_binary_process(
            platform::AdbExecutable::unverified_for_test(std::path::PathBuf::from("/bin/sh")),
            vec!["-c".into(), joined],
            Duration::from_secs(5),
            "boot-observation-transport-test",
            16640,
            false,
        )
        .await
        .unwrap();
        assert!(!result.success);
        assert_eq!(result.exit_code, Some(73));
        assert!(result.stdout.is_empty());
        assert_eq!(result.stderr, "boot-observation guard failed: root\n");
        assert!(run_bounded_binary_process(
            platform::AdbExecutable::unverified_for_test(std::path::PathBuf::from("/bin/sh")),
            vec!["-c".into(), "printf '12345'".into()],
            Duration::from_secs(5),
            "boot-observation-overflow-test",
            4,
            false
        )
        .await
        .is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn resident_status_transport_is_closed_bounded_and_preserves_failure() {
        let serial = DeviceSerial::parse("emulator-5562".into()).unwrap();
        let operation = AdbOperation::EmulatorCheck(
            crate::commands::emulator_check::Request::ResidentStatus {},
        );
        let raw = operation.adb_args();
        let transported = binary_operation_args(&operation, &serial);
        assert_eq!(
            &transported[..6],
            ["-s", "emulator-5562", "shell", "-T", "sh", "-c"]
        );
        assert_eq!(transported.len(), 7);
        let output = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                &format!("printf '%s' {}", transported.last().unwrap()),
            ])
            .output()
            .unwrap();
        assert!(output.status.success());
        assert_eq!(output.stdout, raw.last().unwrap().as_bytes());
        assert_eq!(operation.deadline(), Duration::from_secs(20));
        let fixture = "sh() { command sh -c 'getprop() { printf \"1\\n\"; }; id() { printf \"2000\\n\"; }; eval \"$1\"' fixture \"$2\"; }; ";
        let result = run_bounded_binary_process(
            platform::AdbExecutable::unverified_for_test(std::path::PathBuf::from("/bin/sh")),
            vec![
                "-c".into(),
                format!("{fixture}{}", transported[4..].join(" ")),
            ],
            Duration::from_secs(5),
            "resident-status-transport-test",
            16640,
            false,
        )
        .await
        .unwrap();
        assert!(!result.success);
        assert_eq!(result.exit_code, Some(73));
        assert!(result.stdout.is_empty());
        for (script, deadline, limit) in [
            ("printf '12345'", Duration::from_secs(5), 4),
            ("sleep 2", Duration::from_millis(20), 16640),
        ] {
            assert!(run_bounded_binary_process(
                platform::AdbExecutable::unverified_for_test(std::path::PathBuf::from("/bin/sh")),
                vec!["-c".into(), script.into()],
                deadline,
                "resident-status-bound-test",
                limit,
                false,
            )
            .await
            .is_err());
        }
    }

    #[test]
    fn exec_out_preserves_its_script_argument_without_shell_double_quoting() {
        let serial = DeviceSerial::parse("emulator-5562".into()).unwrap();
        let operation =
            AdbOperation::EmulatorCheck(crate::commands::emulator_check::Request::Inspect);
        let raw = operation.adb_args();
        let transported = binary_operation_args(&operation, &serial);
        assert_eq!(&transported[..2], ["-s", "emulator-5562"]);
        assert_eq!(&transported[2..], raw);
    }

    #[cfg(unix)]
    #[test]
    fn product_stream_preserves_the_complete_script_through_adb_shell_joining() {
        let serial = DeviceSerial::parse("emulator-5562".into()).unwrap();
        let operation = AdbOperation::StreamProductFile {
            transaction: "a".repeat(64),
            file: "voboost.json".into(),
        };
        let raw = operation.adb_args();
        let transported = binary_operation_args(&operation, &serial);
        let output = std::process::Command::new("/bin/sh")
            .args([
                "-c",
                &format!("printf '%s' {}", transported.last().unwrap()),
            ])
            .output()
            .unwrap();
        assert!(output.status.success(), "{:?}", output);
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            *raw.last().unwrap()
        );
    }

    #[tokio::test]
    async fn passive_observation_keeps_encoded_files_beyond_the_default_text_budget() {
        let boot = "11111111-1111-1111-1111-111111111111";
        let config = serde_json::to_vec(&serde_json::json!({"padding":"c".repeat(2000)})).unwrap();
        let runtime =
            serde_json::to_vec(&serde_json::json!({"padding":"r".repeat(31000)})).unwrap();
        assert!(config.len() <= 32768 && runtime.len() <= 32768);
        let wire = format!(
            "boot\t{boot}\nroot\tpresent\nfile\tconfig\t{}\nfile\truntime\t{}\nafter\t{boot}\n",
            hex::encode(config),
            hex::encode(runtime)
        );
        assert!(wire.len() > OUTPUT_LIMIT_BYTES);
        assert!(wire.len() < crate::observe_core::MAX_WIRE_BYTES);
        let limit = native_output_limit(&AdbOperation::Observe).unwrap_or(OUTPUT_LIMIT_BYTES);
        let retained = read_bounded_binary(wire.as_bytes(), limit).await.unwrap();
        assert_eq!(retained, wire.as_bytes());
        assert_eq!(
            crate::observe_core::parse(std::str::from_utf8(&retained).unwrap()).unwrap()["status"],
            "ready"
        );
        for operation in [
            AdbOperation::ListDevices,
            AdbOperation::InspectInstalled,
            AdbOperation::ObserveNativeCan(0),
        ] {
            assert_eq!(native_output_limit(&operation), None);
        }
    }

    #[test]
    fn passive_observation_conversion_reuses_the_owned_buffer_and_rejects_invalid_utf8() {
        let bytes = b"boot\towner\n".to_vec();
        let allocation = bytes.as_ptr();
        let converted = native_observation_text(BinaryCommandResult {
            success: true,
            exit_code: Some(0),
            stdout: bytes,
            stderr: String::new(),
        })
        .unwrap();
        assert_eq!(converted.stdout.as_ptr(), allocation);
        assert!(native_observation_text(BinaryCommandResult {
            success: true,
            exit_code: Some(0),
            stdout: vec![0xff],
            stderr: String::new(),
        })
        .is_err());
    }

    #[tokio::test]
    async fn passive_observation_wire_overflow_stays_unavailable() {
        use tokio::io::AsyncReadExt;
        let limit = native_output_limit(&AdbOperation::Observe).unwrap();
        assert_eq!(limit, 100 * 1024 * 1024);
        assert_eq!(limit, crate::observe_core::MAX_WIRE_BYTES);
        // Generate input incrementally; only the bounded response owns a large allocation.
        let stream = tokio::io::repeat(b'x').take(limit as u64);
        let retained = read_bounded_binary(stream, limit).await.unwrap();
        assert_eq!(retained.len(), limit);
        let allocation = retained.as_ptr();
        let mut text = native_observation_text(BinaryCommandResult {
            success: true,
            exit_code: Some(0),
            stdout: retained,
            stderr: String::new(),
        })
        .unwrap()
        .stdout;
        assert_eq!(text.as_ptr(), allocation);
        let at_limit = crate::observe_core::parse(&text).unwrap_err();
        assert_ne!(
            crate::observe_core::unavailable(&at_limit)["errors"][0]["check"],
            "limit"
        );
        text.push('x');
        let error = crate::observe_core::parse(&text).unwrap_err();
        assert_eq!(
            crate::observe_core::unavailable(&error)["errors"][0]["check"],
            "limit"
        );
        drop(text);
        let stream = tokio::io::repeat(b'x').take(limit.checked_add(1).unwrap() as u64);
        let error = read_bounded_binary(stream, limit).await.unwrap_err();
        assert!(error.contains("exceeds its bound"));
        assert_eq!(
            crate::observe_core::unavailable(&error)["status"],
            "unavailable"
        );
    }

    #[tokio::test]
    async fn bounded_output_keeps_marker_within_limit() {
        use tokio::io::AsyncWriteExt;

        let (mut writer, reader) = tokio::io::duplex(4096);
        let writer_task = tokio::spawn(async move {
            writer
                .write_all(&vec![b'x'; OUTPUT_LIMIT_BYTES + 8192])
                .await
                .unwrap();
        });
        let output = read_bounded(reader).await.unwrap();
        writer_task.await.unwrap();

        assert_eq!(output.len(), OUTPUT_LIMIT_BYTES);
        assert!(output.ends_with(TRUNCATION_MARKER));
    }

    #[tokio::test]
    async fn strict_output_accepts_bytes_below_its_bound() {
        use tokio::io::AsyncWriteExt;

        let payload = vec![b'x'; 80 * 1024];
        let (mut writer, reader) = tokio::io::duplex(4096);
        let expected = payload.clone();
        let writer_task = tokio::spawn(async move {
            writer.write_all(&payload).await.unwrap();
        });
        let output = read_bounded_with_limit(reader, STRICT_OUTPUT_LIMIT_BYTES, true)
            .await
            .unwrap();
        writer_task.await.unwrap();

        assert_eq!(output.as_bytes(), expected);
        assert!(!output.ends_with(TRUNCATION_MARKER));
    }

    #[test]
    fn inspect_operation_native_requires_utf8_stdout() {
        let output = || BinaryCommandResult {
            success: true,
            exit_code: Some(0),
            stdout: b"{\"error\":\"\xff\"}".to_vec(),
            stderr: String::new(),
        };
        assert_eq!(
            native_text(output(), &AdbOperation::InspectOperation).unwrap_err(),
            "Operation output is not valid UTF-8"
        );
        assert_eq!(
            native_text(output(), &AdbOperation::ListDevices)
                .unwrap()
                .stdout,
            "{\"error\":\"\u{fffd}\"}"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn inspect_operation_subprocess_requires_utf8_stdout() {
        let result = run_bounded_process(
            platform::AdbExecutable::unverified_for_test("/bin/sh".into()),
            vec!["-c".into(), r#"printf '\377'"#.into()],
            Duration::from_secs(5),
            AdbOperation::InspectOperation.id(),
        )
        .await;
        assert_eq!(result.unwrap_err(), "Operation output is not valid UTF-8");
    }

    #[tokio::test]
    async fn strict_output_rejects_invalid_utf8_without_lossy_normalization() {
        use tokio::io::AsyncWriteExt;

        let (mut writer, reader) = tokio::io::duplex(4096);
        let writer_task = tokio::spawn(async move {
            writer
                .write_all(b"{\"schemaVersion\":1,\"agents\":[{\"status\":\"\xff\"}]}")
                .await
                .unwrap();
        });
        let result = read_bounded_with_limit(reader, STRICT_OUTPUT_LIMIT_BYTES, true).await;
        writer_task.await.unwrap();

        assert_eq!(result.unwrap_err(), "Operation output is not valid UTF-8");
    }

    #[tokio::test]
    async fn bounded_output_is_unicode_safe_at_the_limit() {
        use tokio::io::AsyncWriteExt;

        let marker_room = OUTPUT_LIMIT_BYTES - TRUNCATION_MARKER.len();
        let mut bytes = vec![b'x'; marker_room - 1];
        bytes.extend_from_slice("€".as_bytes());
        bytes.extend_from_slice(&vec![b'y'; TRUNCATION_MARKER.len() + 32]);

        let (mut writer, reader) = tokio::io::duplex(4096);
        let writer_task = tokio::spawn(async move {
            writer.write_all(&bytes).await.unwrap();
        });
        let output = read_bounded(reader).await.unwrap();
        writer_task.await.unwrap();

        assert!(output.len() <= OUTPUT_LIMIT_BYTES);
        assert!(output.ends_with(TRUNCATION_MARKER));
        assert!(std::str::from_utf8(output.as_bytes()).is_ok());
    }

    #[tokio::test]
    async fn snapshot_binary_overflow_retains_metadata() {
        let bytes = b"<?xml?><hierarchy><node text=\"PRIVATE\"/></hierarchy>";
        let error = read_bounded_binary(bytes.as_slice(), 16).await.unwrap_err();
        assert!(error.contains(&format!("bytes={} limit=16", bytes.len())));
        assert!(error.contains(&hex::encode(Sha256::digest(bytes))));
        assert!(!error.contains("PRIVATE"));
        assert!(!error.contains("<hierarchy>"));
        assert!(error.len() < 256);
        assert_eq!(
            read_bounded_binary(bytes.as_slice(), bytes.len())
                .await
                .unwrap(),
            bytes
        );
    }

    #[tokio::test]
    async fn binary_output_rejects_n_plus_one_after_draining() {
        use tokio::io::AsyncWriteExt;

        let (mut writer, reader) = tokio::io::duplex(64);
        let writer_task = tokio::spawn(async move {
            writer.write_all(&vec![b'x'; 257]).await.unwrap();
        });
        let result = read_bounded_binary(reader, 256).await;
        writer_task.await.unwrap();
        assert!(result
            .unwrap_err()
            .starts_with("Operation binary output exceeds its bound: bytes=257 limit=256 sha256="));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn operation_timeout_kills_and_reaps_child() {
        let error = run_bounded_process(
            platform::AdbExecutable::unverified_for_test(std::path::PathBuf::from("/bin/sh")),
            vec!["-c".to_string(), "sleep 5".to_string()],
            Duration::from_millis(10),
            "timeout-test",
        )
        .await
        .unwrap_err();

        assert_eq!(error, "Operation 'timeout-test' timed out");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn device_lock_release_waits_for_a_live_serial_supervision() {
        use crate::commands::device_lock;

        #[cfg(target_os = "macos")]
        let temporary_root = std::path::Path::new("/private/tmp");
        #[cfg(not(target_os = "macos"))]
        let temporary_root = std::path::Path::new("/tmp");
        let root = temporary_root.join(format!(
            "voboost-lock-to-reap-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let serial = "lock-to-reap-device";

        let lock = device_lock::acquire(&root, serial).unwrap();
        // A live parentless descendant of a serial-bound adb child keeps the
        // supervisor busy for the full reader drain deadline: the leader exits
        // immediately, but the descendant holds the stdout pipe open.
        let script = "sleep 30 & exit 0".to_string();
        let supervision = device_lock::retain_serial_supervision(serial);
        let operation_child = tokio::spawn(run_bounded_process(
            platform::AdbExecutable::unverified_for_test(std::path::PathBuf::from("/bin/sh")),
            vec![
                "-s".to_string(),
                serial.to_string(),
                "-c".to_string(),
                script,
            ],
            Duration::from_secs(60),
            "lock-to-reap-test",
        ));
        // Simulate the Tauri command future dying while its detached adb
        // supervision is still running: the command's device lock drops.
        drop(lock);
        // The command future's own supervisor task is cancelled like Tauri
        // would; the detached supervision from run_bounded_process remains.
        operation_child.abort();
        let _ = operation_child.await;

        // Lock-to-reap contract: while the serial supervision is live, the
        // flock authority must not pass to a second holder in this process
        // or any other.
        in_process_badge_err(device_lock::acquire, &root, serial);

        // The same must hold for a native second acquirer (the actual
        // cross-process authority).
        let conflicting = cross_process_acquire_blocked(&root, serial);

        // End the live supervision: the parked lock is physically released
        // here and the entry leaves both registries.
        drop(supervision);

        let resumed = device_lock::acquire(&root, serial);
        assert!(
            resumed.is_ok(),
            "device lock was not released after the last live supervision ended"
        );
        conflicting.expect(
            "a second process took the device lock while a live serial supervision held it",
        );
        std::fs::remove_dir_all(root).unwrap();

        fn in_process_badge_err<F>(acquire: F, root: &std::path::Path, serial: &str)
        where
            F: Fn(
                &std::path::Path,
                &str,
            )
                -> Result<crate::commands::device_lock::DeviceTransactionLock, String>,
        {
            let error = acquire(root, serial).unwrap_err();
            assert!(
                error.contains("already held in this process"),
                "in-process re-acquire during live supervision was allowed: {error}"
            );
        }

        fn cross_process_acquire_blocked(
            root: &std::path::Path,
            serial: &str,
        ) -> Result<(), String> {
            use std::process::{Command, Stdio};
            // A separate process attempts the same flock while the parked
            // authority is held. The lock file path mirrors the production
            // layout: <app-data>/device-transaction-locks/<64-hex>.lock.
            let mut hasher = sha2::Sha256::new();
            hasher.update(serial.as_bytes());
            let key = hex::encode(hasher.finalize());
            let lock_path = root
                .join("device-transaction-locks")
                .join(format!("{key}.lock"));
            let script = format!(
                "exec 9>\"{}\"; if flock -n 9; then exit 10; else exit 0; fi",
                lock_path.display()
            );
            let attempt = Command::new("/bin/sh")
                .arg("-c")
                .arg(&script)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            match attempt {
                Ok(status) if status.success() => Ok(()),
                Ok(_) => {
                    Err("a second process took the device lock during live supervision".into())
                }
                Err(_) => Err("cross-process lock probe could not run".into()),
            }
        }
    }

    #[test]
    fn observation_argv_is_constant_and_below_windows_bound() {
        let serial = DeviceSerial::parse("emulator-5562".into()).unwrap();
        let args = observation_args(&serial);
        assert_eq!(args, ["-s", "emulator-5562", "shell", "-T", "sh", "-s"]);
        let budget: usize = args
            .iter()
            .map(|arg| {
                arg.len() + 1 + arg.bytes().filter(|byte| b"'\"\\".contains(byte)).count() * 4
            })
            .sum::<usize>()
            + 4096;
        assert!(budget < 32767);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn observation_stdin_preserves_bytes_closes_eof_and_drains_both_outputs() {
        let bytes = vec![b'x'; 128 * 1024];
        let result = run_bounded_binary_process_with_input(
            platform::AdbExecutable::unverified_for_test("/bin/sh".into()),
            vec!["-c".into(), "cat; printf 'eof-observed' >&2".into()],
            Duration::from_secs(5),
            "observation-stdin-test",
            bytes.len(),
            false,
            Some(bytes.clone()),
        )
        .await
        .unwrap();
        assert!(result.success);
        assert_eq!(result.stdout, bytes);
        assert_eq!(result.stderr, "eof-observed");
        let result = run_bounded_binary_process_with_input(
            platform::AdbExecutable::unverified_for_test("/bin/sh".into()),
            vec!["-s".into()],
            Duration::from_secs(5),
            "observation-script-test",
            1024,
            false,
            Some(b"printf 'script-input'; printf 'script-stderr' >&2\n".to_vec()),
        )
        .await
        .unwrap();
        assert_eq!(result.stdout, b"script-input");
        assert_eq!(result.stderr, "script-stderr");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn observation_stdin_rejects_oversize_and_early_close_without_hanging() {
        let run = |bytes, args| {
            run_bounded_binary_process_with_input(
                platform::AdbExecutable::unverified_for_test("/bin/sh".into()),
                args,
                Duration::from_secs(2),
                "observation-closed-test",
                1024,
                false,
                Some(bytes),
            )
        };
        assert!(run(
            vec![b'x'; 128 * 1024 + 1],
            vec!["-c".into(), "exit 0".into()]
        )
        .await
        .unwrap_err()
        .contains("exceeds bound"));
        assert!(run(
            vec![b'x'; 128 * 1024],
            vec!["-c".into(), "exec 0<&-; sleep 0.05; exit 0".into()]
        )
        .await
        .unwrap_err()
        .contains("stdin"));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn observation_blocked_stdin_deadline_and_cancellation_reap_owned_child() {
        for cancel in [false, true] {
            let path = std::env::temp_dir().join(format!(
                "observation-stdin-pid-{}-{cancel}",
                std::process::id()
            ));
            let _ = std::fs::remove_file(&path);
            let script = format!("printf '%s' \"$$\" > '{}'; exec sleep 30", path.display());
            let task = tokio::spawn(run_bounded_binary_process_with_input(
                platform::AdbExecutable::unverified_for_test("/bin/sh".into()),
                vec!["-c".into(), script],
                if cancel {
                    Duration::from_secs(30)
                } else {
                    Duration::from_millis(200)
                },
                "observation-blocked-test",
                1024,
                false,
                Some(vec![b'x'; 128 * 1024]),
            ));
            let pid = loop {
                if let Ok(pid) = std::fs::read_to_string(&path) {
                    if let Ok(pid) = pid.parse::<i32>() {
                        break pid;
                    }
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            };
            if cancel {
                task.abort();
                assert!(task.await.unwrap_err().is_cancelled());
            } else {
                assert!(task.await.unwrap().unwrap_err().contains("timed out"));
            }
            for _ in 0..100 {
                if unsafe { libc::kill(pid, 0) } != 0 {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            assert_ne!(
                unsafe { libc::kill(pid, 0) },
                0,
                "owned child must be reaped"
            );
            std::fs::remove_file(path).unwrap();
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn binary_operation_timeout_kills_and_reaps_child() {
        let error = run_bounded_binary_process(
            platform::AdbExecutable::unverified_for_test(std::path::PathBuf::from("/bin/sh")),
            vec!["-c".to_string(), "sleep 5".to_string()],
            Duration::from_millis(10),
            "binary-timeout-test",
            1024,
            false,
        )
        .await
        .unwrap_err();

        assert_eq!(error, "Operation 'binary-timeout-test' timed out");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn operation_cancellation_kills_process_group_and_reaps_owner() {
        let root = std::env::temp_dir().join(format!(
            "voboost-adb-cancel-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let pids = root.join("pids");
        let script = format!(
            "sleep 30 & child=$!; printf '%s %s' \"$$\" \"$child\" > '{}'; wait",
            pids.display()
        );
        let task = tokio::spawn(run_bounded_process(
            platform::AdbExecutable::unverified_for_test(std::path::PathBuf::from("/bin/sh")),
            vec!["-c".to_string(), script],
            Duration::from_secs(60),
            "cancellation-test",
        ));

        let mut published_pids = None;
        for _ in 0..100 {
            if let Ok(values) = std::fs::read_to_string(&pids) {
                let parsed = values
                    .split_whitespace()
                    .map(str::parse::<i32>)
                    .collect::<Result<Vec<_>, _>>();
                if let Ok(parsed) = parsed {
                    if parsed.len() == 2 {
                        published_pids = Some(parsed);
                        break;
                    }
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let pids = published_pids.expect("test process did not publish two complete pids");
        task.abort();
        assert!(task.await.unwrap_err().is_cancelled());

        for _ in 0..100 {
            if pids.iter().all(|pid| unsafe { libc::kill(*pid, 0) } != 0) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            pids.iter().all(|pid| unsafe { libc::kill(*pid, 0) } != 0),
            "cancelled operation left a process-group member alive"
        );
        std::fs::remove_file(root.join("pids")).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn normal_leader_exit_cannot_strand_a_pipe_owning_descendant() {
        let root = std::env::temp_dir().join(format!(
            "voboost-adb-descendant-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let pid_path = root.join("pid");
        let script = format!(
            "sleep 30 & child=$!; printf '%s' \"$child\" > '{}'; exit 0",
            pid_path.display()
        );

        let result = run_bounded_process(
            platform::AdbExecutable::unverified_for_test(std::path::PathBuf::from("/bin/sh")),
            vec!["-c".to_string(), script],
            Duration::from_secs(60),
            "descendant-test",
        )
        .await;
        assert!(matches!(result, Err(error) if error.contains("drain timed out")));

        let pid = std::fs::read_to_string(&pid_path)
            .unwrap()
            .parse::<i32>()
            .unwrap();
        for _ in 0..100 {
            if unsafe { libc::kill(pid, 0) } != 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            unsafe { libc::kill(pid, 0) } != 0,
            "normal leader exit left a process-group descendant alive"
        );
        std::fs::remove_file(pid_path).unwrap();
        std::fs::remove_dir(root).unwrap();
    }

    #[test]
    fn only_an_open_pipe_timeout_authorizes_post_reap_group_cleanup() {
        assert!(!ReaderTaskFailure::Failed("reader failed".to_string())
            .requires_process_group_cleanup());
        assert!(
            ReaderTaskFailure::DrainTimedOut("reader timed out".to_string())
                .requires_process_group_cleanup()
        );
    }

    #[test]
    fn windows_cancellation_contract_does_not_claim_unimplemented_job_tree_support() {
        let source = include_str!("adb.rs");
        assert!(source.contains("Do not infer Windows Job Object coverage"));
        assert!(source.contains("let _ = child.kill().await"));
        assert!(source.contains("let _ = child.wait().await"));
    }
}

#[cfg(test)]
mod anr_binary_authorization_tests {
    use super::*;
    use crate::commands::emulator_check::{self, Request};
    #[test]
    fn launcher_page_dispatch_reaches_fixed_bounded_daemon_transport() {
        let nonce = "a".repeat(64);
        let request: Request = serde_json::from_value(
            serde_json::json!({"action":"launcher-page-observe","requestId":nonce}),
        )
        .unwrap();
        request.validate().unwrap();
        let operation = AdbOperation::EmulatorCheck(request);
        assert!(binary_output_authorized(&operation));
        assert!(emulator_check::observation_input(&operation)
            .unwrap()
            .is_none());
        assert_eq!(operation.deadline(), std::time::Duration::from_secs(20));
        assert_eq!(
            operation.adb_args(),
            [
                "shell",
                "-T",
                "/data/voboost/voboost-inject",
                "--observe-launcher-page",
                &nonce
            ]
        );
    }

    #[test]
    fn closed_cli_anr_request_reaches_only_authorized_fixed_stdin_transport() {
        let request: Request = serde_json::from_str(r#"{"action":"anr-server-stack"}"#).unwrap();
        request.validate().unwrap();
        let operation = AdbOperation::EmulatorCheck(request);
        assert!(binary_output_authorized(&operation));
        let input = emulator_check::observation_input(&operation)
            .unwrap()
            .unwrap();
        assert!(input.len() <= emulator_check::OBSERVATION_INPUT_LIMIT);
        let script = std::str::from_utf8(&input).unwrap();
        assert!(script.contains("$(pidof com.pateonavi.naviapp)"));
        assert!(script.contains("Main anr-server-stack;;"));
        assert!(script.contains("guard || exit 70"));
        assert!(script.contains("end=$((start+37000))"));
        let serial = DeviceSerial::parse("emulator-5562".into()).unwrap();
        assert_eq!(
            observation_args(&serial),
            vec!["-s", "emulator-5562", "shell", "-T", "sh", "-s"]
        );
        for extra in [
            r#"{"action":"anr-server-stack","pid":2451}"#,
            r#"{"action":"anr-server-stack","path":"/data/anr/traces.txt"}"#,
        ] {
            assert!(serde_json::from_str::<Request>(extra).is_err());
        }
    }
    #[test]
    fn binary_transport_remains_closed_for_mutating_and_unrelated_operations() {
        for operation in [
            AdbOperation::Root,
            AdbOperation::Reboot,
            AdbOperation::EmulatorGuard,
            AdbOperation::EmulatorCheck(Request::Reboot),
            AdbOperation::EmulatorCheck(Request::OpenNavigation {}),
            AdbOperation::EmulatorCheck(Request::Text {
                value: "test".into(),
            }),
        ] {
            assert!(!binary_output_authorized(&operation));
        }
        for request in [
            Request::Snapshot,
            Request::Inspect,
            Request::BootObservation {},
            Request::ResidentStatus {},
            Request::LauncherPageObserve {
                request_id: "a".repeat(64),
            },
        ] {
            assert!(binary_output_authorized(&AdbOperation::EmulatorCheck(
                request
            )));
        }
    }
}
