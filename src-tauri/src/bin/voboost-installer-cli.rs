#[cfg(test)]
#[path = "../cache_recovery_acceptance.rs"]
mod cache_recovery_acceptance;
#[path = "../cluster_bootstrap.rs"]
mod cluster_bootstrap;
#[path = "../cluster_pairing.rs"]
mod cluster_pairing;
#[path = "../cluster_qconn.rs"]
mod cluster_qconn;
#[path = "../cluster_uninstall.rs"]
mod cluster_uninstall;
#[path = "../device_core.rs"]
mod device_core;
#[path = "../commands/device_lock.rs"]
mod device_lock;
#[cfg(test)]
#[path = "../emergency_tests.rs"]
mod emergency_tests;
#[path = "../log_core.rs"]
mod log_core;
#[path = "../log_stream.rs"]
mod log_stream;
#[path = "../native_can_observation.rs"]
mod native_can_observation;
#[path = "../observe_core.rs"]
mod observe_core;
#[path = "../operation_lifecycle.rs"]
mod operation_lifecycle;
#[path = "../policy_recovery.rs"]
mod policy_recovery;
#[path = "../product_core.rs"]
mod product_core;
#[path = "../progress.rs"]
mod progress;
#[path = "../runtime_log.rs"]
mod runtime_log;
#[path = "../runtime_provenance.rs"]
mod runtime_provenance;

use base64ct::{Base64, Encoding};
use pkcs8::spki::SubjectPublicKeyInfoRef;
use product_core::{ExecutableArtifactSource, VerifiedProduct};

const PRODUCT_PUBLIC_KEY: &[u8] =
    include_bytes!(concat!(env!("OUT_DIR"), "/release-catalog-public.pem"));

#[derive(Debug, Eq, PartialEq)]
enum CliCommand {
    VerifyPackage,
    ObserveNativeCan {
        serial: Option<String>,
        cursor: u64,
    },
    Observe {
        serial: Option<String>,
    },
    Install {
        serial: Option<String>,

        force: bool,
    },
    Status {
        serial: Option<String>,
    },
    InjectionAdmission {
        serial: Option<String>,
        paused: bool,
    },
    Mode {
        serial: Option<String>,
        mode: device_core::StartupMode,
    },
    Restore {
        serial: Option<String>,
    },
    Update {
        serial: Option<String>,
    },
    Logs {
        serial: Option<String>,
        directory: std::path::PathBuf,
    },
    Uninstall {
        serial: Option<String>,
    },
    Help,
}

fn main() {
    // INFO is the default; VOBOOST_LOG=debug enables the diagnostic trace.
    if let Err(error) = run(std::env::args_os().skip(1)) {
        runtime_log::emit("error", &error);
        std::process::exit(1);
    }
}

/// Action trace print: every CLI step logs at debug on stderr so a long
/// transaction never looks frozen; info marks phase transitions.
fn trace(message: &str) {
    runtime_log::emit("debug", message);
}

fn info(message: &str) {
    runtime_log::emit("info", message);
}

fn run(arguments: impl IntoIterator<Item = std::ffi::OsString>) -> Result<(), String> {
    match parse(arguments)? {
        CliCommand::VerifyPackage => verify_package(),
        CliCommand::Install { serial, force } => run_install(serial, force),
        CliCommand::Status { serial } => run_status(serial),
        CliCommand::Observe { serial } => run_observe(serial),
        CliCommand::ObserveNativeCan { serial, cursor } => run_native_can(serial, cursor),
        CliCommand::Mode { serial, mode } => run_mode(serial, mode),
        CliCommand::InjectionAdmission { serial, paused } => {
            run_injection_admission(serial, paused)
        }
        CliCommand::Restore { serial } => run_restore(serial),
        CliCommand::Update { serial } => run_update(serial),
        CliCommand::Logs { serial, directory } => run_logs(serial, directory),
        CliCommand::Uninstall { serial } => run_uninstall(serial),
        CliCommand::Help => {
            print_help();
            Ok(())
        }
    }
}

fn parse(arguments: impl IntoIterator<Item = std::ffi::OsString>) -> Result<CliCommand, String> {
    let arguments = arguments
        .into_iter()
        .map(|value| {
            value
                .into_string()
                .map_err(|_| "CLI arguments must be valid UTF-8".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut command = None;
    let mut serial = None;
    let mut force = false;
    let mut index = 0;
    while index < arguments.len() {
        let argument = &arguments[index];
        match argument.as_str() {
            "--force" => {
                if force {
                    return Err("--force may be supplied only once".into());
                }
                force = true;
            }
            "--verify-package" => select(&mut command, CliCommand::VerifyPackage)?,
            "-i" | "--install" => select(
                &mut command,
                CliCommand::Install {
                    serial: None,

                    force: false,
                },
            )?,
            "--observe" => select(&mut command, CliCommand::Observe { serial: None })?,
            "--observe-native-can" => {
                index += 1;
                let value = arguments
                    .get(index)
                    .ok_or("--observe-native-can requires a decimal cursor")?;
                select(
                    &mut command,
                    CliCommand::ObserveNativeCan {
                        serial: None,
                        cursor: native_can_observation::cursor(value)?,
                    },
                )?;
            }
            "--status" => select(&mut command, CliCommand::Status { serial: None })?,
            "--pause-injection" => select(
                &mut command,
                CliCommand::InjectionAdmission {
                    serial: None,
                    paused: true,
                },
            )?,
            "--resume-injection" => select(
                &mut command,
                CliCommand::InjectionAdmission {
                    serial: None,
                    paused: false,
                },
            )?,
            "-r" | "--restore" => select(&mut command, CliCommand::Restore { serial: None })?,
            "--update" => select(&mut command, CliCommand::Update { serial: None })?,
            "-u" | "--uninstall" => select(&mut command, CliCommand::Uninstall { serial: None })?,
            "--logs" => {
                index += 1;
                let value = arguments
                    .get(index)
                    .filter(|value| !value.is_empty())
                    .ok_or_else(|| "--logs requires a directory".to_string())?;
                select(
                    &mut command,
                    CliCommand::Logs {
                        serial: None,
                        directory: parse_logs_directory(value)?,
                    },
                )?;
            }
            "--mode" => {
                index += 1;
                let value = arguments
                    .get(index)
                    .ok_or_else(|| "--mode requires interface, hidden, or none".to_string())?;
                select(
                    &mut command,
                    CliCommand::Mode {
                        serial: None,
                        mode: parse_mode(value)?,
                    },
                )?;
            }
            "-h" | "--help" => select(&mut command, CliCommand::Help)?,
            "--device" => {
                index += 1;
                let value = arguments
                    .get(index)
                    .filter(|value| !value.starts_with('-'))
                    .ok_or_else(|| "--device requires a value".to_string())?;
                if serial
                    .replace(
                        device_core::DeviceSerial::parse(value.clone())?
                            .as_str()
                            .to_string(),
                    )
                    .is_some()
                {
                    return Err("--device may be supplied only once".to_string());
                }
            }
            value if value.starts_with("--device=") => {
                let value = value.split_once('=').unwrap().1;
                if serial
                    .replace(
                        device_core::DeviceSerial::parse(value.to_string())?
                            .as_str()
                            .to_string(),
                    )
                    .is_some()
                {
                    return Err("--device may be supplied only once".to_string());
                }
            }
            value if value.starts_with("--mode=") => select(
                &mut command,
                CliCommand::Mode {
                    serial: None,
                    mode: parse_mode(&value["--mode=".len()..])?,
                },
            )?,
            value if value.starts_with("--logs=") => {
                let value = &value["--logs=".len()..];
                if value.is_empty() {
                    return Err("--logs requires a directory".to_string());
                }
                select(
                    &mut command,
                    CliCommand::Logs {
                        serial: None,
                        directory: parse_logs_directory(value)?,
                    },
                )?;
            }
            _ => return Err(format!("unknown argument: {argument}")),
        }
        index += 1;
    }
    let command = command.ok_or_else(|| "A CLI operation is required; use --help".to_string())?;
    if force && !matches!(command, CliCommand::Install { .. }) {
        return Err("--force requires --install".into());
    }
    match command {
        CliCommand::Install { .. } => Ok(CliCommand::Install { serial, force }),
        CliCommand::ObserveNativeCan { cursor, .. } if serial.is_some() => {
            Ok(CliCommand::ObserveNativeCan { serial, cursor })
        }
        CliCommand::ObserveNativeCan { .. } => {
            Err("--observe-native-can requires --device and no startup flags".into())
        }
        CliCommand::Observe { .. } if serial.is_some() => Ok(CliCommand::Observe { serial }),
        CliCommand::Observe { .. } => Err("--observe requires --device".into()),
        CliCommand::Status { .. } => Ok(CliCommand::Status { serial }),
        CliCommand::InjectionAdmission { paused, .. } => {
            Ok(CliCommand::InjectionAdmission { serial, paused })
        }
        CliCommand::Mode { mode, .. } => Ok(CliCommand::Mode { serial, mode }),
        CliCommand::Restore { .. } => Ok(CliCommand::Restore { serial }),
        CliCommand::Update { .. } => Ok(CliCommand::Update { serial }),
        CliCommand::Logs { directory, .. } => Ok(CliCommand::Logs { serial, directory }),
        CliCommand::Uninstall { .. } => Ok(CliCommand::Uninstall { serial }),
        _ if serial.is_some() => Err("--device requires a device operation".to_string()),
        _ => Ok(command),
    }
}

fn parse_logs_directory(value: &str) -> Result<std::path::PathBuf, String> {
    let path = std::path::PathBuf::from(value);
    if !path.is_absolute() || value.chars().any(char::is_control) {
        return Err("--logs requires an absolute directory without control characters".to_string());
    }
    Ok(path)
}

fn parse_mode(value: &str) -> Result<device_core::StartupMode, String> {
    match value {
        "interface" => Ok(device_core::StartupMode::Interface),
        "hidden" => Ok(device_core::StartupMode::Hidden),
        "none" => Ok(device_core::StartupMode::None),
        _ => Err("--mode requires exactly interface, hidden, or none".to_string()),
    }
}

fn select(slot: &mut Option<CliCommand>, command: CliCommand) -> Result<(), String> {
    if slot.replace(command).is_some() {
        Err("conflicting CLI operations".to_string())
    } else {
        Ok(())
    }
}

fn verify_package() -> Result<(), String> {
    info("verifying the embedded signed product closure");
    let product = VerifiedProduct::open(
        ExecutableArtifactSource::open_current()?,
        &product_public_key()?,
    )?;
    info(&format!(
        "closure verified: {}",
        product.manifest.release_identity
    ));
    println!(
        "{}: exact offline closure verified",
        product.manifest.release_identity
    );
    Ok(())
}

#[cfg(target_os = "linux")]
fn run_install(requested: Option<String>, force: bool) -> Result<(), String> {
    info("Verifying the installation package");
    let product = VerifiedProduct::open(
        ExecutableArtifactSource::open_current()?,
        &product_public_key()?,
    )?;
    info(&format!(
        "product verified: {}",
        product.manifest.release_identity
    ));
    let transport = device_core::LinuxAdbAuthority::discover(std::env::var_os("PATH").as_deref())?;
    let mut core = device_core::DeviceCore::new(transport);
    info("Connecting to the head unit over USB");
    let serial = core.select_device(requested)?;
    info(&format!("Connected to the head unit: {}", serial.as_str()));
    trace("acquiring the device transaction lock");
    let _device_lock = acquire_cli_device_lock(&serial)?;
    let transaction_id = product.install_transaction_id();
    if !force {
        core.prepare_clean_install(
            &serial,
            &transaction_id,
            env!("VOBOOST_PRODUCT_VERSION"),
            false,
            || Ok(()),
        )?;
    }
    trace(&format!("running install transaction {transaction_id}"));
    info("Starting Voboost installation; progress will continue through restarts");
    let completed = if force {
        core.update_with_force(&serial, &product, true)
    } else {
        core.install_with_acceptance(&serial, &product, &transaction_id, None)
    }
    .map_err(|error| error.to_string())?;
    info("Device installation finished; waiting for the application to become ready");
    core.wait_until_ready(
        &serial,
        Some(&product.manifest.release_identity),
        env!("VOBOOST_PRODUCT_VERSION"),
    )?;
    trace(&format!("Install completed: transaction {completed}"));
    info("Installation completed");
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn run_install(_requested: Option<String>, _force: bool) -> Result<(), String> {
    Err("standalone install is supported only by the Linux release target".to_string())
}

#[cfg(target_os = "linux")]
fn selected_core(
    requested: Option<String>,
) -> Result<
    (
        device_core::DeviceCore<device_core::LinuxAdbAuthority>,
        device_core::DeviceSerial,
    ),
    String,
> {
    trace("discovering the privileged system adb authority");
    let transport = device_core::LinuxAdbAuthority::discover(std::env::var_os("PATH").as_deref())?;
    let mut core = device_core::DeviceCore::new(transport);
    info("Connecting to the head unit over USB");
    let serial = core.select_device(requested)?;
    info(&format!("Connected to the head unit: {}", serial.as_str()));
    Ok((core, serial))
}

/// Host exclusion for the standalone privileged workflows: the same
/// cross-process device lock the desktop adapters hold, keyed by the shared
/// Tauri app-data namespace (`ru.voboost.installer` under XDG data home on
/// Linux) so a CLI process and a GUI process can never both enter staging on
/// the same device. Read-only commands intentionally take no lock.
#[cfg(target_os = "linux")]
fn cli_app_data() -> Result<std::path::PathBuf, String> {
    let base = std::env::var_os("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| {
                let mut path = std::path::PathBuf::from(home);
                path.push(".local");
                path.push("share");
                path
            })
        })
        .ok_or_else(|| "cannot resolve the device lock app-data location".to_string())?;
    Ok(base.join("ru.voboost.installer"))
}

#[cfg(target_os = "linux")]
fn acquire_cli_device_lock(
    serial: &device_core::DeviceSerial,
) -> Result<device_lock::DeviceTransactionLock, String> {
    device_lock::acquire(&cli_app_data()?, serial.as_str())
}

#[cfg(any(target_os = "linux", test))]
fn read_passive<Run>(
    serial: &device_core::DeviceSerial,
    budget: std::time::Duration,
    mut run: Run,
) -> Result<serde_json::Value, String>
where
    Run: FnMut(
        &device_core::DeviceSerial,
        device_core::TransportOperation,
        std::time::Duration,
    ) -> Result<Vec<u8>, String>,
{
    let deadline = std::time::Instant::now() + budget;
    for operation in [
        device_core::TransportOperation::WaitForDevice,
        device_core::TransportOperation::Observe,
    ] {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err("passive observation timed out".into());
        }
        let reading = operation == device_core::TransportOperation::Observe;
        let bytes = run(serial, operation, remaining).inspect_err(|_| {
            trace(if reading {
                "Passive observation failed: stage=observe cause=transport-error"
            } else {
                "Passive observation failed: stage=wait-device cause=transport-error"
            });
        })?;
        if reading {
            return observe_core::parse(
                std::str::from_utf8(&bytes).map_err(|_| "passive read is not UTF-8")?,
            );
        }
    }
    Err("passive observation missing".into())
}

#[cfg(target_os = "linux")]
fn run_native_can(requested: Option<String>, cursor: u64) -> Result<(), String> {
    use device_core::DeviceTransport;
    let serial = device_core::DeviceSerial::parse(requested.ok_or("explicit serial required")?)?;
    let mut transport =
        device_core::LinuxAdbAuthority::discover(std::env::var_os("PATH").as_deref())?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    for operation in [
        device_core::TransportOperation::WaitForNativeCan,
        device_core::TransportOperation::ObserveNativeCan(cursor),
    ] {
        let remaining = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err("native CAN observation timed out".into());
        }
        let reading = matches!(
            operation,
            device_core::TransportOperation::ObserveNativeCan(_)
        );
        let bytes = transport.execute_bounded(&serial, operation, None, remaining)?;
        if reading {
            let text =
                std::str::from_utf8(&bytes).map_err(|_| "native CAN observation is not UTF-8")?;
            println!("{}", native_can_observation::parse(text, cursor)?);
            return Ok(());
        }
    }
    Err("native CAN observation missing".into())
}
#[cfg(not(target_os = "linux"))]
fn run_native_can(_requested: Option<String>, _cursor: u64) -> Result<(), String> {
    Err("standalone observation is supported only by the Linux release target".into())
}

#[cfg(target_os = "linux")]
fn run_observe(requested: Option<String>) -> Result<(), String> {
    use device_core::DeviceTransport;
    let result = (|| {
        let serial =
            device_core::DeviceSerial::parse(requested.ok_or("explicit serial required")?)?;
        let mut transport =
            device_core::LinuxAdbAuthority::discover(std::env::var_os("PATH").as_deref())?;
        read_passive(
            &serial,
            std::time::Duration::from_secs(10),
            |serial, operation, remaining| {
                transport.execute_bounded(serial, operation, None, remaining)
            },
        )
    })();
    println!(
        "{}",
        result.unwrap_or_else(|error: String| observe_core::unavailable(&error))
    );
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn run_observe(_requested: Option<String>) -> Result<(), String> {
    Err("standalone observation is supported only by the Linux release target".into())
}

#[cfg(target_os = "linux")]
fn run_status(requested: Option<String>) -> Result<(), String> {
    let (mut core, serial) = selected_core(requested)?;
    info("inspecting device status");
    let expected = VerifiedProduct::open(
        ExecutableArtifactSource::open_current()?,
        &product_public_key()?,
    )
    .and_then(|product| {
        product
            .identity(product_core::MANIFEST_NAME)
            .map(|(_, sha256)| sha256)
    })
    .ok();
    let status = core.status(
        &serial,
        env!("VOBOOST_PRODUCT_VERSION"),
        expected.as_deref(),
    )?;
    println!(
        "{}",
        serde_json::to_string(&status).map_err(|_| "cannot serialize device status".to_string())?
    );
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn run_status(_requested: Option<String>) -> Result<(), String> {
    Err("standalone status is supported only by the Linux release target".to_string())
}

#[cfg(target_os = "linux")]
fn run_mode(requested: Option<String>, mode: device_core::StartupMode) -> Result<(), String> {
    let (mut core, serial) = selected_core(requested)?;
    let installed_version = core.set_mode(&serial, mode, env!("VOBOOST_PRODUCT_VERSION"))?;
    println!(
        "Startup mode {} confirmed by installed {}",
        mode.as_str(),
        installed_version
    );
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn run_mode(_requested: Option<String>, _mode: device_core::StartupMode) -> Result<(), String> {
    Err(
        "standalone startup-mode management is supported only by the Linux release target"
            .to_string(),
    )
}

#[cfg(target_os = "linux")]
fn run_injection_admission(requested: Option<String>, paused: bool) -> Result<(), String> {
    let (mut core, serial) = selected_core(requested)?;
    trace("acquiring the device transaction lock");
    let _device_lock = acquire_cli_device_lock(&serial)?;
    let installed_version =
        core.set_injection_admission(&serial, paused, env!("VOBOOST_PRODUCT_VERSION"))?;
    println!(
        "Injection admission {} confirmed by installed {}",
        if paused { "paused" } else { "open" },
        installed_version
    );
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn run_injection_admission(_requested: Option<String>, _paused: bool) -> Result<(), String> {
    Err(
        "standalone injection-admission management is supported only by the Linux release target"
            .to_string(),
    )
}

#[cfg(target_os = "linux")]
fn run_update(requested: Option<String>) -> Result<(), String> {
    info("Verifying the installation package");
    let product = VerifiedProduct::open(
        ExecutableArtifactSource::open_current()?,
        &product_public_key()?,
    )?;
    info(&format!(
        "product verified: {}",
        product.manifest.release_identity
    ));
    let transport = device_core::LinuxAdbAuthority::discover(std::env::var_os("PATH").as_deref())?;
    let mut core = device_core::DeviceCore::new(transport);
    info("Connecting to the head unit over USB");
    let serial = core.select_device(requested)?;
    info(&format!("Connected to the head unit: {}", serial.as_str()));
    trace("acquiring the device transaction lock");
    let _device_lock = acquire_cli_device_lock(&serial)?;
    info("Updating Voboost on the head unit");
    let completed = core
        .update(&serial, &product)
        .map_err(|error| error.to_string())?;
    info("Update finished; waiting for the application to become ready");
    core.wait_until_ready(
        &serial,
        Some(&product.manifest.release_identity),
        env!("VOBOOST_PRODUCT_VERSION"),
    )?;
    trace(&format!(
        "Offline update completed: transaction {completed}"
    ));
    info("Update completed");
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn run_update(_requested: Option<String>) -> Result<(), String> {
    Err("standalone offline update is supported only by the Linux release target".to_string())
}

#[cfg(target_os = "linux")]
fn run_restore(requested: Option<String>) -> Result<(), String> {
    let (mut core, serial) = selected_core(requested)?;
    trace("acquiring the device transaction lock");
    let _device_lock = acquire_cli_device_lock(&serial)?;
    info("Restoring Voboost on the head unit");
    let transaction_id = core.restore(&serial)?;
    info("Recovery finished; waiting for the application to become ready");
    core.wait_until_ready(&serial, None, env!("VOBOOST_PRODUCT_VERSION"))?;
    trace(&format!("Restore completed: transaction {transaction_id}"));
    info("Recovery completed");
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn run_restore(_requested: Option<String>) -> Result<(), String> {
    Err("standalone Restore is supported only by the Linux release target".to_string())
}

#[cfg(target_os = "linux")]
fn run_logs(requested: Option<String>, directory: std::path::PathBuf) -> Result<(), String> {
    info("Collecting diagnostics");
    let session = runtime_log::session();
    let collected = match selected_core(requested) {
        Ok((mut core, serial)) => core.collect_diagnostics(&serial, session),
        Err(error) => log_core::collect(None, session, Some(&error), |_, _| unreachable!()),
    };
    let result = collected.save(&directory)?;
    println!("{}", result.path);
    result.failure().map_or(Ok(()), Err)
}

#[cfg(not(target_os = "linux"))]
fn run_logs(_requested: Option<String>, _directory: std::path::PathBuf) -> Result<(), String> {
    Err("standalone log download is supported only by the Linux release target".to_string())
}

#[cfg(target_os = "linux")]
fn run_uninstall(requested: Option<String>) -> Result<(), String> {
    let (mut core, serial) = selected_core(requested)?;
    trace("acquiring the device transaction lock");
    let _device_lock = acquire_cli_device_lock(&serial)?;
    info("Removing Voboost and restoring the head unit");
    let outcome = core.uninstall_verified(&serial, env!("VOBOOST_PRODUCT_VERSION"))?;
    println!(
        "{}",
        serde_json::to_string(&outcome)
            .map_err(|_| "cannot serialize uninstall result".to_string())?
    );
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn run_uninstall(_requested: Option<String>) -> Result<(), String> {
    Err("standalone Uninstall is supported only by the Linux release target".to_string())
}

fn print_help() {
    println!(
        "Voboost Installer\n\n  -i, --install          Install or resume; clean install removes existing Voboost settings\n  -r, --restore          Restore after a firmware update or resume Restore\n      --update           Apply the embedded verified kit to an installed product without wipe (explicit offline product update)\n  -u, --uninstall        Uninstall and verify post-reboot external absence\n      --observe          Passively read existing product files\n      --observe-native-can CURSOR Read one bounded actual native CAN RX page\n      --status           Inspect active operation or installed management state\n      --mode MODE        Set interface, hidden, or none when health authorizes it\n      --pause-injection  Hold new injection work for the running boot when health authorizes it\n      --resume-injection Release the hold on new injection work\n      --logs DIRECTORY   Save one bounded verified diagnostic tar.xz archive\n      --device ID        Select one exact authorized ADB device\n      --force            Reapply the signed package, preserving settings (with --install)\n      --verify-package   Verify the embedded signed product closure\n  -h, --help             Show this help\n\nLinux requires a protected compatible system adb from bounded PATH or a fixed standard location."
    );
}

fn product_public_key() -> Result<[u8; 32], String> {
    let pem = std::str::from_utf8(PRODUCT_PUBLIC_KEY)
        .map_err(|_| "product public key is not UTF-8 PEM".to_string())?;
    let body = pem
        .lines()
        .filter(|line| !line.starts_with("-----"))
        .collect::<String>();
    let der =
        Base64::decode_vec(&body).map_err(|_| "product public key PEM is invalid".to_string())?;
    let spki = SubjectPublicKeyInfoRef::try_from(der.as_slice())
        .map_err(|_| "product public key is not SPKI".to_string())?;
    spki.subject_public_key
        .as_bytes()
        .ok_or_else(|| "product public key is empty".to_string())?
        .try_into()
        .map_err(|_| "product public key is not Ed25519".to_string())
}

#[cfg(all(test, target_os = "linux"))]
mod device_lock_tests {
    use super::*;

    #[test]
    fn cli_lock_namespace_matches_the_desktop_app_data_layout() {
        // Same shared cross-process exclusion as the desktop adapters: the
        // CLI must derive the identical Tauri app-data path so a GUI process
        // and a CLI process conflict on the same device, not on two locks.
        std::env::set_var("XDG_DATA_HOME", "/opt/test-data-home");
        assert_eq!(
            cli_app_data().unwrap(),
            std::path::PathBuf::from("/opt/test-data-home/ru.voboost.installer")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passive_read_waits_for_the_exact_device_without_preparation() {
        use device_core::TransportOperation;
        let serial = device_core::DeviceSerial::parse("emulator-5588".into()).unwrap();
        let mut connected = false;
        let mut calls = Vec::new();
        let result = read_passive(&serial, std::time::Duration::from_secs(1), |selected, operation, remaining| {
            assert_eq!(selected, &serial);
            assert!(remaining <= std::time::Duration::from_secs(1));
            calls.push(operation.clone());
            if operation == TransportOperation::WaitForDevice {
                connected = true;
                return Ok(Vec::new());
            }
            if !connected { return Err("device has not arrived".into()); }
            Ok(b"boot\t11111111-1111-1111-1111-111111111111\nroot\tabsent\nafter\t11111111-1111-1111-1111-111111111111\n".to_vec())
        }).unwrap();
        assert_eq!(result["data"]["root"], "absent");
        assert_eq!(
            calls,
            vec![
                TransportOperation::WaitForDevice,
                TransportOperation::Observe
            ]
        );
    }

    #[test]
    fn passive_failed_wait_never_reads_or_prepares_the_guest() {
        let serial = device_core::DeviceSerial::parse("emulator-5588".into()).unwrap();
        let mut calls = Vec::new();
        let result = read_passive(
            &serial,
            std::time::Duration::from_secs(1),
            |selected, operation, _| {
                assert_eq!(selected, &serial);
                calls.push(operation);
                Err("device unavailable".into())
            },
        );
        assert!(result.is_err());
        assert_eq!(calls, vec![device_core::TransportOperation::WaitForDevice]);
    }

    #[test]
    fn passive_deadline_never_starts_a_read_after_the_wait_budget() {
        let serial = device_core::DeviceSerial::parse("emulator-5588".into()).unwrap();
        let mut calls = Vec::new();
        let result = read_passive(
            &serial,
            std::time::Duration::from_millis(10),
            |_, operation, _| {
                calls.push(operation);
                std::thread::sleep(std::time::Duration::from_millis(20));
                Ok(Vec::new())
            },
        );
        assert!(result.is_err());
        assert!(calls
            .iter()
            .all(|operation| *operation == device_core::TransportOperation::WaitForDevice));
        assert!(
            read_passive(&serial, std::time::Duration::ZERO, |_, _, _| panic!(
                "expired read must not dispatch"
            ))
            .is_err()
        );
    }

    #[test]
    fn only_device_selects_one_exact_identifier() {
        for serial in ["USB1234567", "emulator-5588"] {
            for arguments in [
                vec!["--status".to_string(), "--device".into(), serial.into()],
                vec!["--status".to_string(), format!("--device={serial}")],
            ] {
                assert_eq!(
                    parse(arguments.into_iter().map(Into::into)).unwrap(),
                    CliCommand::Status {
                        serial: Some(serial.into())
                    }
                );
            }
        }
        for arguments in [
            vec!["--status", "--device"],
            vec!["--status", "--device", "--restore"],
            vec!["--status", "--device="],
            vec!["--status", "--device=bad serial"],
            vec!["--status", "--device=a", "--device=a"],
            vec!["--status", "--device=a", "--device", "b"],
            vec!["--status", "--device-serial=a"],
            vec!["--status", "--device-serial", "a"],
            vec!["--status", "--device=a", "--device-serial=a"],
            vec!["--help", "--device=a"],
            vec!["--verify-package", "--device=a"],
            vec!["--device=a"],
            vec![
                "--status",
                "--device=USB1234567",
                "--adb-server-port",
                "5037",
            ],
            vec![
                "--status",
                "--device=emulator-5588",
                "--adb-server-port=25588",
            ],
        ] {
            assert!(parse(arguments.into_iter().map(Into::into)).is_err());
        }
    }

    #[test]
    fn native_can_read_is_an_explicit_read_only_operation() {
        assert_eq!(
            parse(
                ["--observe-native-can", "41", "--device=emulator-5582"]
                    .map(std::ffi::OsString::from)
            )
            .unwrap(),
            CliCommand::ObserveNativeCan {
                serial: Some("emulator-5582".into()),
                cursor: 41
            }
        );
        for arguments in [
            vec!["--observe-native-can"],
            vec!["--observe-native-can", "0"],
            vec!["--observe-native-can", "01", "--device=emulator-5582"],
            vec!["--observe-native-can", "0;id", "--device=emulator-5582"],
            vec![
                "--observe-native-can",
                "0",
                "--status",
                "--device=emulator-5582",
            ],
            vec![
                "--observe-native-can",
                "0",
                "--device=emulator-5582",
                "--eula=yes",
            ],
            vec![
                "--observe-native-can",
                "0",
                "--force",
                "--device=emulator-5582",
            ],
        ] {
            assert!(parse(arguments.into_iter().map(std::ffi::OsString::from)).is_err());
        }
    }

    #[test]
    fn observe_requires_explicit_serial_and_has_no_startup_options() {
        assert!(parse(["--observe".into()]).is_err());
        assert_eq!(
            parse(["--observe".into(), "--device=emulator-5554".into()]).unwrap(),
            CliCommand::Observe {
                serial: Some("emulator-5554".into())
            }
        );
        assert!(parse([
            "--observe".into(),
            "--device=emulator-5554".into(),
            "--eula=yes".into()
        ])
        .is_err());
    }

    #[test]
    fn ordinary_selected_emulator_install_needs_no_acceptance_flag() {
        assert_eq!(
            parse(["--install".into(), "--device=emulator-5588".into(),]).unwrap(),
            CliCommand::Install {
                serial: Some("emulator-5588".into()),

                force: false,
            }
        );
    }

    #[test]
    fn install_parser_is_closed_and_requires_exact_install_only_options() {
        assert_eq!(
            parse([
                std::ffi::OsString::from("--install"),
                std::ffi::OsString::from("--device=vehicle-1"),
            ])
            .unwrap(),
            CliCommand::Install {
                serial: Some("vehicle-1".to_string()),

                force: false,
            }
        );
        assert_eq!(
            parse([
                std::ffi::OsString::from("--logs=/tmp/output"),
                std::ffi::OsString::from("--device=vehicle-1"),
            ])
            .unwrap(),
            CliCommand::Logs {
                serial: Some("vehicle-1".to_string()),
                directory: std::path::PathBuf::from("/tmp/output"),
            }
        );
        assert!(parse([std::ffi::OsString::from("--logs=")]).is_err());
        assert_eq!(
            parse([
                std::ffi::OsString::from("-u"),
                std::ffi::OsString::from("--device=vehicle-1"),
            ])
            .unwrap(),
            CliCommand::Uninstall {
                serial: Some("vehicle-1".to_string()),
            }
        );
        for rejected in [
            vec!["--unknown"],
            vec!["--install", "--eula=yesgarbage"],
            vec!["--verify-package", "--device=vehicle-1"],
            vec!["--install", "--verify-package"],
        ] {
            assert!(parse(rejected.into_iter().map(std::ffi::OsString::from)).is_err());
        }
        assert_eq!(
            parse([
                std::ffi::OsString::from("--mode"),
                std::ffi::OsString::from("hidden"),
                std::ffi::OsString::from("--device"),
                std::ffi::OsString::from("vehicle-1"),
            ])
            .unwrap(),
            CliCommand::Mode {
                serial: Some("vehicle-1".to_string()),
                mode: device_core::StartupMode::Hidden,
            }
        );
        assert!(parse([
            std::ffi::OsString::from("--status"),
            std::ffi::OsString::from("--eula=yes")
        ])
        .is_err());
        assert_eq!(
            parse([
                std::ffi::OsString::from("-r"),
                std::ffi::OsString::from("--device=vehicle-1"),
            ])
            .unwrap(),
            CliCommand::Restore {
                serial: Some("vehicle-1".to_string()),
            }
        );
        assert_eq!(
            parse([
                std::ffi::OsString::from("--update"),
                std::ffi::OsString::from("--device=vehicle-1"),
            ])
            .unwrap(),
            CliCommand::Update {
                serial: Some("vehicle-1".to_string()),
            }
        );
        assert!(parse([
            std::ffi::OsString::from("--update"),
            std::ffi::OsString::from("--install"),
        ])
        .is_err());
        assert!(parse([
            std::ffi::OsString::from("--update"),
            std::ffi::OsString::from("--eula=yes")
        ])
        .is_err());
    }

    #[test]
    fn injection_admission_is_one_explicit_device_operation() {
        for (option, paused) in [("--pause-injection", true), ("--resume-injection", false)] {
            let expected = |serial: Option<&str>| CliCommand::InjectionAdmission {
                serial: serial.map(str::to_string),
                paused,
            };
            let parse_values = |values: &[String]| {
                parse(
                    values
                        .iter()
                        .map(|value| std::ffi::OsString::from(value.as_str())),
                )
            };
            assert_eq!(parse_values(&[option.to_string()]).unwrap(), expected(None));
            assert_eq!(
                parse_values(&[option.to_string(), "--device=vehicle-1".to_string()]).unwrap(),
                expected(Some("vehicle-1"))
            );
            assert_eq!(
                parse_values(&[option.to_string(), "--device".into(), "vehicle-1".into()]).unwrap(),
                expected(Some("vehicle-1"))
            );
            for invalid in [
                vec![option.to_string(), option.to_string()],
                vec![option.to_string(), "--pause-injection".to_string()],
                vec![option.to_string(), "--status".to_string()],
                vec![option.to_string(), "--mode".into(), "none".into()],
                vec![option.to_string(), "--force".to_string()],
                vec![format!("{option}=true")],
                vec![option.to_string(), "extra".to_string()],
            ] {
                assert!(parse_values(&invalid).is_err(), "{invalid:?}");
            }
        }
    }

    #[test]
    fn standalone_logs_prints_only_the_created_path() {
        let source = include_str!("voboost-installer-cli.rs");
        let body = source
            .split("fn run_logs(requested: Option<String>, directory: std::path::PathBuf)")
            .nth(1)
            .and_then(|tail| tail.split("#[cfg(not(target_os = \"linux\"))]").next())
            .expect("standalone logs implementation");
        assert!(body.contains("println!(\"{}\", result.path)"));
        assert_eq!(body.matches("println!(").count(), 1);
        assert!(body.contains("result.failure().map_or(Ok(()), Err)"));
        assert!(!body.contains("Logs saved:"));
    }

    #[test]
    fn logs_directory_is_absolute_and_single_line() {
        assert_eq!(
            parse_logs_directory("/tmp/Voboost logs/данные").unwrap(),
            std::path::PathBuf::from("/tmp/Voboost logs/данные")
        );
        for invalid in [
            "relative",
            "/tmp/line\nbreak",
            "/tmp/tab\tname",
            "/tmp/del\u{7f}",
        ] {
            assert!(
                parse_logs_directory(invalid).is_err(),
                "accepted {invalid:?}"
            );
        }
    }
}

#[cfg(test)]
mod portable_install_option_tests {
    use super::*;

    #[test]
    fn force_is_an_explicit_install_only_option() {
        assert!(parse(["--install".into(), "--force".into()]).is_ok());
        for arguments in [
            vec!["--force"],
            vec!["--restore", "--force"],
            vec!["--uninstall", "--force"],
            vec!["--status", "--force"],
            vec!["--help", "--force"],
            vec!["--verify-package", "--force"],
            vec!["--install", "--force", "--force"],
            vec![
                "--install",
                "--force",
                "--emulator-install-acceptance",
                "--device=emulator-5582",
            ],
        ] {
            assert!(parse(arguments.into_iter().map(std::ffi::OsString::from)).is_err());
        }
    }
}

#[cfg(test)]
mod license_option_tests {
    use super::*;

    #[test]
    fn removed_license_option_is_unknown() {
        for value in ["yes", "no", "YES", ""] {
            let error = parse(["--install".into(), format!("--eula={value}").into()]).unwrap_err();
            assert!(error.contains("unknown argument"));
        }
    }
}
