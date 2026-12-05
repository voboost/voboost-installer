#![cfg(feature = "desktop")]
#[cfg(any(test, feature = "emulator-driver"))]
mod cache_recovery_acceptance;
mod clipboard;
mod cluster_bootstrap;
mod cluster_pairing;
mod cluster_qconn;
mod cluster_uninstall;

#[cfg(all(target_os = "macos", voboost_native_adb))]
mod adb;
mod commands;
mod device_core;
#[cfg(test)]
mod emergency_tests;
#[cfg(all(test, target_os = "macos"))]
mod icon_cache_recovery_tests;
#[cfg(test)]
mod installed_profile;
mod licenses;
mod log_core;
mod log_stream;
mod native_can_observation;
mod observe_core;
mod operation_lifecycle;
mod policy_recovery;
mod product_core;
mod progress;
mod runtime_log;
mod runtime_provenance;
mod utils;

use commands::product::PackagedProduct;
use commands::{cli_runner, logs, management, platform, trust};
use std::sync::atomic::{AtomicU8, Ordering};
use tauri::Manager;

const BACKEND_IDLE: u8 = 0;
const BACKEND_ACTIVE: u8 = 1;
const BACKEND_EXITING: u8 = 2;

#[derive(Default)]
pub(crate) struct BackendTransactionState(AtomicU8);

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) struct LaunchOptions {
    #[cfg(any(test, feature = "emulator-driver"))]
    emulator_cache_recovery_acceptance: bool,
    dry_run: bool,
    platform_override: Option<platform::PlatformOverride>,
    device_serial: Option<device_core::DeviceSerial>,
}

impl LaunchOptions {
    pub(crate) fn resolve_device(
        &self,
        requested: Option<device_core::DeviceSerial>,
    ) -> Result<Option<device_core::DeviceSerial>, String> {
        if let (Some(retained), Some(requested)) = (&self.device_serial, &requested) {
            if retained != requested {
                return Err("operation device differs from retained --device".into());
            }
        }
        Ok(self.device_serial.clone().or(requested))
    }

    pub(crate) fn validate_device(&self, serial: &device_core::DeviceSerial) -> Result<(), String> {
        self.resolve_device(Some(serial.clone())).map(|_| ())
    }

    pub(crate) fn accepts_device(&self, serial: &str) -> bool {
        self.device_serial
            .as_ref()
            .is_none_or(|retained| retained.as_str() == serial)
    }

    pub(crate) const fn dry_run(&self) -> bool {
        self.dry_run
    }

    pub(crate) const fn platform_override(&self) -> Option<platform::PlatformOverride> {
        self.platform_override
    }
}

impl BackendTransactionState {
    pub(crate) fn begin(&self) -> Result<BackendTransactionGuard<'_>, String> {
        self.0
            .compare_exchange(
                BACKEND_IDLE,
                BACKEND_ACTIVE,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map_err(|state| {
                if state == BACKEND_EXITING {
                    "installer is exiting".to_string()
                } else {
                    "another privileged transaction is already active".to_string()
                }
            })?;
        Ok(BackendTransactionGuard(self))
    }

    fn is_active(&self) -> bool {
        self.0.load(Ordering::Acquire) == BACKEND_ACTIVE
    }

    fn prepare_exit(&self) -> Result<(), String> {
        match self.0.compare_exchange(
            BACKEND_IDLE,
            BACKEND_EXITING,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) | Err(BACKEND_EXITING) => Ok(()),
            Err(_) => Err("cannot exit while a privileged transaction is active".to_string()),
        }
    }
}

pub(crate) struct BackendTransactionGuard<'a>(&'a BackendTransactionState);

impl Drop for BackendTransactionGuard<'_> {
    fn drop(&mut self) {
        self.0 .0.store(BACKEND_IDLE, Ordering::Release);
    }
}

#[tauri::command]
async fn request_app_exit(app: tauri::AppHandle) -> Result<(), String> {
    exit_app(&app)
}

fn exit_app(app: &tauri::AppHandle) -> Result<(), String> {
    app.state::<BackendTransactionState>().prepare_exit()?;
    app.exit(0);
    Ok(())
}

#[cfg(test)]
mod app_exit_tests {
    use super::BackendTransactionState;

    #[test]
    fn exit_is_blocked_during_a_privileged_transaction() {
        let transactions = BackendTransactionState::default();
        let transaction = transactions.begin().unwrap();
        assert!(transactions.is_active());
        assert!(transactions.prepare_exit().is_err());
        drop(transaction);
        assert!(!transactions.is_active());
        assert!(transactions.prepare_exit().is_ok());
    }

    #[test]
    fn an_accepted_exit_prevents_new_privileged_transactions() {
        let transactions = BackendTransactionState::default();
        transactions.prepare_exit().unwrap();
        assert!(transactions.begin().is_err());
        assert!(transactions.prepare_exit().is_ok());
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    run_arguments(std::env::args_os().skip(1).collect());
}

#[cfg(feature = "emulator-driver")]
static EMULATOR_CANDIDATE: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// Entry point for the root-owned host test tool, never an installer operation.
#[cfg(all(feature = "emulator-driver", target_os = "macos"))]
pub fn run_emulator_driver(
    candidate: std::path::PathBuf,
    request: std::path::PathBuf,
    device: String,
) {
    if !candidate.is_absolute() || !request.is_absolute() || !device_core::emulator_serial(&device)
    {
        emulator_driver_error(
            "an absolute candidate, request and exact emulator endpoint are required",
        );
    }
    if utils::platform::mac_bundle_resources_from_invocation(&candidate).is_err() {
        emulator_driver_error("the selected installer is not a normal macOS package");
    }
    let verified = std::process::Command::new(&candidate)
        .arg("--verify-package")
        .output();
    if !verified.is_ok_and(|output| output.status.success()) {
        emulator_driver_error("the selected installer did not verify its signed package");
    }
    if EMULATOR_CANDIDATE.set(candidate).is_err() {
        emulator_driver_error("the emulator driver candidate is already selected");
    }
    run_arguments(vec![
        "--emulator-check".into(),
        request.into_os_string(),
        "--device".into(),
        device.into(),
    ]);
}

#[cfg(feature = "emulator-driver")]
pub fn emulator_driver_error(message: &str) -> ! {
    crate::utils::logger::enable_console_echo();
    crate::utils::logger::error(message);
    std::process::exit(2);
}

#[cfg(feature = "emulator-driver")]
pub(crate) async fn driver_uninstall(
    serial: &device_core::DeviceSerial,
) -> Result<commands::device_workflow::UninstallReceipt, String> {
    use std::io::Write;
    let candidate = EMULATOR_CANDIDATE
        .get()
        .ok_or("test driver candidate unavailable")?;
    let mut command = tokio::process::Command::new(candidate);
    command.args(["--uninstall", "--device", serial.as_str()]);
    command.kill_on_drop(true);
    let output = tokio::time::timeout(std::time::Duration::from_secs(1200), command.output())
        .await
        .map_err(|_| "selected installer uninstall timed out")?
        .map_err(|error| error.to_string())?;
    std::io::stderr()
        .write_all(&output.stderr)
        .map_err(|error| error.to_string())?;
    if !output.status.success() {
        return Err("selected installer uninstall failed".into());
    }
    commands::device_workflow::parse_normal_uninstall_receipt(&output.stdout)
}

fn run_arguments(process_arguments: Vec<std::ffi::OsString>) {
    if let Some(signature_paths) = packaged_role_root_verification_arguments() {
        match signature_paths.and_then(|paths| trust::verify_embedded_role_root_fixtures(&paths)) {
            Ok(()) => {
                crate::utils::logger::enable_console_echo();
                crate::utils::logger::log("INFO", "Embedded role trust roots verified");
                std::process::exit(0);
            }
            Err(error) => {
                crate::utils::logger::error(&format!(
                    "Embedded role trust root verification failed: {error}"
                ));
                std::process::exit(1);
            }
        }
    }
    if process_arguments
        .iter()
        .any(|argument| argument == "--adb-backend")
    {
        if process_arguments.len() != 1 {
            crate::utils::logger::error("--adb-backend does not accept other arguments");
            std::process::exit(2);
        }
        #[cfg(all(target_os = "macos", voboost_native_adb))]
        println!("direct");
        #[cfg(not(all(target_os = "macos", voboost_native_adb)))]
        println!("external-adb");
        return;
    }
    if process_arguments
        .iter()
        .any(|argument| argument == "--licenses")
    {
        let result = (|| -> Result<(), String> {
            if process_arguments.len() != 2 || process_arguments[0] != "--licenses" {
                return Err("--licenses requires only one absolute new directory".into());
            }
            let destination = std::path::PathBuf::from(&process_arguments[1]);
            if !destination.is_absolute()
                || destination.to_string_lossy().chars().any(char::is_control)
            {
                return Err(
                    "--licenses requires an absolute directory without control characters".into(),
                );
            }
            #[cfg(not(target_os = "windows"))]
            {
                let _ = destination;
                Err("--licenses is available for the Windows portable EXE only".into())
            }
            #[cfg(target_os = "windows")]
            {
                verify_current_package()?;
                crate::product_core::ExecutableArtifactSource::open_current()?
                    .extract_readable_licenses(&destination)
            }
        })();
        match result {
            Ok(()) => {
                crate::utils::logger::enable_console_echo();
                crate::utils::logger::log("INFO", "Readable licenses exported");
                std::process::exit(0);
            }
            Err(error) => {
                crate::utils::logger::error(&bounded_cli_error(&error));
                std::process::exit(1);
            }
        }
    }

    // Headless CLI runs in a terminal with no GUI to drain the in-memory log
    // buffer. Echo meaningful progress from the first step; transport detail
    // is available through VOBOOST_LOG=debug.
    if process_arguments
        .iter()
        .any(|argument| argument.to_string_lossy().starts_with('-'))
    {
        crate::utils::logger::enable_console_echo();
    }
    let package_verification_requested = process_arguments
        .iter()
        .any(|argument| argument == "--verify-package");
    let process_launch = match parse_process_launch(process_arguments) {
        Ok(launch) => launch,
        Err(error) => {
            crate::utils::logger::error(&bounded_cli_error(&error));
            std::process::exit(if package_verification_requested { 1 } else { 2 });
        }
    };
    if process_launch.mode == LaunchMode::Headless(HeadlessMode::ProbeDevice) {
        #[cfg(all(target_os = "macos", voboost_native_adb))]
        let result = crate::adb::probe_device(process_launch.device_serial.as_deref().unwrap());
        #[cfg(not(all(target_os = "macos", voboost_native_adb)))]
        let result: Result<(bool, serde_json::Value), String> =
            Err("device probe requires the direct macOS ADB backend".into());
        match result {
            Ok((supported, receipt)) => {
                println!("{receipt}");
                std::process::exit(i32::from(!supported));
            }
            Err(error) => {
                crate::utils::logger::error(&bounded_cli_error(&error));
                std::process::exit(2);
            }
        }
    }
    if process_launch.mode == LaunchMode::Help {
        crate::utils::logger::enable_console_echo();
        cli_runner::print_help();
        return;
    }
    if process_launch.mode == LaunchMode::Headless(HeadlessMode::VerifyPackage) {
        crate::utils::logger::enable_console_echo();
        match verify_current_package() {
            Ok(message) => {
                println!("{message}");
                std::process::exit(0);
            }
            Err(error) => {
                crate::utils::logger::error(&bounded_cli_error(&error));
                std::process::exit(1);
            }
        }
    }
    #[cfg(all(test, not(feature = "emulator-driver")))]
    if matches!(
        process_launch.mode,
        LaunchMode::Headless(HeadlessMode::EmulatorCheck)
    ) && !process_launch.dry_run
    {
        if let Err(error) = verify_current_package() {
            crate::utils::logger::error(&format!(
                "Emulator check package verification failed: {error}"
            ));
            std::process::exit(1);
        }
    }
    if process_launch.dry_run {
        if let LaunchMode::Headless(mode) = &process_launch.mode {
            crate::utils::logger::enable_console_echo();
            match *mode {
                HeadlessMode::Install => cli_runner::run_install_dry_run(),
                HeadlessMode::Update => cli_runner::exit_result("Update", true, Ok(())),
                HeadlessMode::Restore => cli_runner::exit_result("Restore", true, Ok(())),
                HeadlessMode::Uninstall => cli_runner::exit_result("Uninstall", true, Ok(())),
                HeadlessMode::Logs => cli_runner::exit_result("Logs", true, Ok(())),
                HeadlessMode::Observe => cli_runner::exit_result("Observe", true, Ok(())),
                HeadlessMode::ObserveNativeCan(_) => {
                    cli_runner::exit_result("Observe native CAN", true, Ok(()))
                }
                HeadlessMode::Status => cli_runner::exit_result("Status", true, Ok(())),
                HeadlessMode::ProbeDevice => unreachable!("device probe exits before dry-run dispatch"),
                HeadlessMode::Diagnostics => cli_runner::exit_result("Diagnostics", true, Ok(())),
                #[cfg(any(test, feature = "emulator-driver"))]
                HeadlessMode::EmulatorCheck => {
                    cli_runner::exit_result("Emulator check", true, Ok(()))
                }
                HeadlessMode::Mode(_) => cli_runner::exit_result("Startup mode", true, Ok(())),
                HeadlessMode::InjectionAdmission(paused) => cli_runner::exit_result(
                    if paused {
                        "Injection pause"
                    } else {
                        "Injection resume"
                    },
                    true,
                    Ok(()),
                ),
                HeadlessMode::VerifyPackage => {
                    unreachable!("package verification exits before dry-run dispatch")
                }
            }
        }
    }
    if process_launch.mode == LaunchMode::Gui && !gui_webview2_preflight() {
        show_webview2_required_message();
        return;
    }
    let builder = tauri::Builder::default();
    #[cfg(feature = "gui-test")]
    let gui_target = if process_launch.mode == LaunchMode::Gui {
        crate::device_core::gui_test_serial().map(Some)
    } else {
        Ok(None)
    };
    #[cfg(not(feature = "gui-test"))]
    let gui_target: Result<Option<String>, String> = Ok(None);
    let launch_options =
        match gui_target.and_then(|target| process_launch.options(target.as_deref())) {
            Ok(options) => options,
            Err(error) => {
                crate::utils::logger::error(&error);
                std::process::exit(2);
            }
        };
    #[cfg(all(target_os = "macos", voboost_native_adb))]
    if let Err(error) = crate::adb::select_target(
        launch_options
            .device_serial
            .as_ref()
            .map(|serial| serial.as_str()),
    ) {
        crate::utils::logger::error(&error);
        std::process::exit(2);
    }
    let context = tauri::generate_context!();
    if let LaunchMode::Headless(mode) = process_launch.mode {
        let builder = builder.manage(launch_options);
        #[cfg(target_os = "macos")]
        let builder = builder.enable_macos_default_menu(false);
        // The backend needs AppHandle for resources and state. Entering the window
        // event loop would allow AppKit to present a session restoration dialog.
        let app = builder
            .build(context)
            .expect("could not initialize the installer CLI backend");
        tauri::async_runtime::block_on(run_headless(app.handle().clone(), mode, process_launch));
    }

    #[cfg(feature = "gui-test")]
    let builder = {
        if let Err(error) = crate::device_core::gui_test_serial() {
            crate::utils::logger::error(&format!("GUI test configuration error: {error}"));
            std::process::exit(2);
        }
        if process_launch.mode == LaunchMode::Gui {
            let Some(port) = std::env::var("TAURI_WEBDRIVER_PORT")
                .ok()
                .and_then(|value| value.parse::<u16>().ok())
                .filter(|port| *port > 0)
            else {
                crate::utils::logger::error("GUI test configuration error: an explicit nonzero TAURI_WEBDRIVER_PORT is required");
                std::process::exit(2);
            };
            builder.plugin(tauri_plugin_wdio_webdriver::init_with_port(port))
        } else {
            builder
        }
    };
    builder
        .manage(launch_options)
        .manage(clipboard::Clipboard::default())
        .manage(BackendTransactionState::default())
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            #[cfg(feature = "gui-test")]
            app.add_capability(
                r#"{
                "identifier": "gui-test-webdriver",
                "windows": ["main", "licenses"],
                "permissions": ["wdio-webdriver:default"]
            }"#,
            )?;
            #[cfg(feature = "gui-test")]
            app.add_capability(
                r#"{
                "identifier": "gui-test-license-menu",
                "windows": ["main"],
                "permissions": ["allow-gui-test-open-licenses"]
            }"#,
            )?;
            crate::utils::logger::connect_gui(app.handle().clone());
            licenses::install_menu(app.handle())?;
            let window_config = match app.config().app.windows.as_slice() {
                [window_config] => window_config.clone(),
                _ => return Err("exactly one configured GUI window is required".into()),
            };
            let window_builder = tauri::WebviewWindowBuilder::from_config(app, &window_config)?;
            #[cfg(feature = "gui-test")]
            let window_builder = {
                let metadata = serde_json::json!({
                    "schemaVersion": 1,
                    "serial": crate::device_core::gui_test_serial()?,
                    "webdriverPort": std::env::var("TAURI_WEBDRIVER_PORT")?.parse::<u16>()?
                });
                let script = format!(
                    "Object.defineProperty(window, \"__VOBOOST_GUI_TEST__\", {{value: Object.freeze({metadata}), writable: false, configurable: false}});"
                );
                let theme = match std::env::var("VOBOOST_GUI_TEST_THEME") {
                    Ok(value) => match value.as_str() {
                        "light" => Some(tauri::Theme::Light),
                        "dark" => Some(tauri::Theme::Dark),
                        _ => return Err("VOBOOST_GUI_TEST_THEME must be light or dark".into()),
                    },
                    Err(std::env::VarError::NotPresent) => None,
                    Err(error) => return Err(error.into()),
                };
                let window_builder = match std::env::var("VOBOOST_GUI_TEST_VISUAL") {
                    Ok(value) if value == "1" => {
                        // Keep diagnostic windows ordinary and unfocused; never
                        // pin them above the user's other applications.
                        window_builder.focused(false).visible(true)
                    }
                    Ok(_) => return Err("VOBOOST_GUI_TEST_VISUAL must be 1 or unset".into()),
                    Err(std::env::VarError::NotPresent) => window_builder.focused(false),
                    Err(error) => return Err(error.into()),
                };
                window_builder
                    .theme(theme)
                    .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
                    .initialization_script(script)
            };
            window_builder.build()?;

            Ok(())
        })
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "main" && window.state::<BackendTransactionState>().is_active() {
                    api.prevent_close();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::adb::start_adb_server,
            commands::adb::get_devices,
            commands::device_compatibility::inspect_device_compatibility,
            cli_runner::run_device_install,
            cli_runner::run_device_update,
            cli_runner::run_device_restore,
            cli_runner::run_device_uninstall,
            management::inspect_installer_startup,
            management::retry_current_operation,
            management::set_startup_mode,
            logs::download_logs,
            clipboard::copy_text,
            platform::has_usb_type_c,
            platform::get_platform_override,
            licenses::read_license_document,
            #[cfg(feature = "gui-test")]
            licenses::gui_test_open_licenses,
            request_app_exit,
        ])
        .build(context)
        .expect("error while building tauri application")
        .run(|app, event| {
            if let tauri::RunEvent::ExitRequested { api, .. } = &event {
                if app.state::<BackendTransactionState>().prepare_exit().is_err() {
                    api.prevent_exit();
                }
            }
            clipboard::on_event(app, event);
        });
}

async fn run_headless(app: tauri::AppHandle, mode: HeadlessMode, request: ProcessLaunch) -> ! {
    match mode {
        HeadlessMode::Install => {
            cli_runner::run_install(
                app,
                request.device_serial,
                request.force,
                #[cfg(any(test, feature = "emulator-driver"))]
                request.emulator_install_acceptance,
            )
            .await
        }
        HeadlessMode::Update => cli_runner::run_update(app, request.device_serial).await,
        HeadlessMode::Restore => cli_runner::run_restore(app, request.device_serial).await,
        HeadlessMode::Uninstall => {
            cli_runner::run_uninstall(
                app,
                request.device_serial,
                #[cfg(any(test, feature = "emulator-driver"))]
                request.emulator_cache_recovery_acceptance,
            )
            .await
        }
        HeadlessMode::Logs => {
            let directory = request.logs.expect("logs mode requires directory");
            match logs::download_logs_to(app, directory, request.device_serial).await {
                Ok(result) => {
                    println!("{}", result.path);
                    if let Some(error) = result.failure() {
                        crate::utils::logger::error(&error);
                        std::process::exit(1);
                    }
                    std::process::exit(0);
                }
                Err(error) => {
                    crate::utils::logger::error(&error);
                    std::process::exit(1);
                }
            }
        }
        #[cfg(any(test, feature = "emulator-driver"))]
        HeadlessMode::EmulatorCheck => {
            commands::emulator_check::run(
                app,
                request.emulator_check.expect("emulator check request"),
                request.device_serial,
            )
            .await
        }
        HeadlessMode::ObserveNativeCan(cursor) => {
            commands::observe::run_native_can(app, request.device_serial, cursor).await
        }
        HeadlessMode::Observe => commands::observe::run(app, request.device_serial).await,
        HeadlessMode::Diagnostics => cli_runner::run_diagnostics(app, request.device_serial).await,
        HeadlessMode::Status => cli_runner::run_status(app, request.device_serial).await,
        HeadlessMode::ProbeDevice => unreachable!("device probe exits before app creation"),
        HeadlessMode::Mode(mode) => cli_runner::run_mode(app, request.device_serial, mode).await,
        HeadlessMode::InjectionAdmission(paused) => {
            cli_runner::run_injection_admission(app, request.device_serial, paused).await
        }
        HeadlessMode::VerifyPackage => {
            unreachable!("package verification exits before Tauri initialization")
        }
    }
}

fn packaged_role_root_verification_arguments() -> Option<Result<Vec<std::path::PathBuf>, String>> {
    let mut arguments = std::env::args_os();
    let _executable = arguments.next();
    if arguments.next().as_deref() != Some(std::ffi::OsStr::new("--verify-embedded-role-roots")) {
        return None;
    }
    let paths = arguments.map(std::path::PathBuf::from).collect::<Vec<_>>();
    if paths.len() != 3 {
        return Some(Err(
            "--verify-embedded-role-roots requires product-manifest, restore, and native-executable fixture signatures"
                .to_string(),
        ));
    }
    Some(Ok(paths))
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ProcessLaunch {
    mode: LaunchMode,
    device_serial: Option<String>,
    force: bool,
    logs: Option<std::path::PathBuf>,
    #[cfg(any(test, feature = "emulator-driver"))]
    emulator_check: Option<std::path::PathBuf>,
    #[cfg(any(test, feature = "emulator-driver"))]
    emulator_install_acceptance: bool,
    #[cfg(any(test, feature = "emulator-driver"))]
    emulator_cache_recovery_acceptance: bool,
    dry_run: bool,
    platform_override: Option<platform::PlatformOverride>,
}

fn parse_process_launch(
    arguments: impl IntoIterator<Item = std::ffi::OsString>,
) -> Result<ProcessLaunch, String> {
    let arguments = arguments
        .into_iter()
        .map(|argument| {
            argument
                .into_string()
                .map_err(|_| "command-line arguments must be valid UTF-8".to_string())
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut mode = None;
    let mut device_serial = None;
    let mut force = false;
    let mut logs = None;
    #[cfg(any(test, feature = "emulator-driver"))]
    let mut emulator_check = None;
    #[cfg(any(test, feature = "emulator-driver"))]
    let mut emulator_install_acceptance = false;
    #[cfg(any(test, feature = "emulator-driver"))]
    let mut emulator_cache_recovery_acceptance = false;
    let mut dry_run = false;
    let mut platform_override = None;
    let mut help = false;
    let mut index = 0;
    while index < arguments.len() {
        let argument = &arguments[index];
        let selected = match argument.as_str() {
            #[cfg(any(test, feature = "emulator-driver"))]
            "--emulator-cache-recovery-acceptance" => {
                if emulator_cache_recovery_acceptance {
                    return Err("duplicate cache recovery acceptance option".into());
                }
                emulator_cache_recovery_acceptance = true;
                None
            }
            #[cfg(any(test, feature = "emulator-driver"))]
            "--emulator-install-acceptance" => {
                if emulator_install_acceptance {
                    return Err("duplicate emulator install acceptance option".into());
                }
                emulator_install_acceptance = true;
                None
            }
            "--force" => {
                if force {
                    return Err("--force may be supplied only once".into());
                }
                force = true;
                None
            }
            "--verify-package" => Some(HeadlessMode::VerifyPackage),
            "-i" | "--install" => Some(HeadlessMode::Install),
            "--update" => Some(HeadlessMode::Update),
            "-r" | "--restore" => Some(HeadlessMode::Restore),
            "-u" | "--uninstall" => Some(HeadlessMode::Uninstall),
            "--status" => Some(HeadlessMode::Status),
            "--pause-injection" => Some(HeadlessMode::InjectionAdmission(true)),
            "--resume-injection" => Some(HeadlessMode::InjectionAdmission(false)),
            "--probe-device" => Some(HeadlessMode::ProbeDevice),
            "--observe" => Some(HeadlessMode::Observe),
            "--observe-native-can" => {
                index += 1;
                let value = arguments
                    .get(index)
                    .ok_or("--observe-native-can requires a decimal cursor")?;
                Some(HeadlessMode::ObserveNativeCan(
                    native_can_observation::cursor(value)?,
                ))
            }
            "--diagnostics" => Some(HeadlessMode::Diagnostics),
            #[cfg(any(test, feature = "emulator-driver"))]
            "--emulator-check" => {
                index += 1;
                let value = arguments
                    .get(index)
                    .ok_or("--emulator-check requires an absolute JSON request path")?;
                let path = std::path::PathBuf::from(value);
                if !path.is_absolute() || value.chars().any(char::is_control) {
                    return Err("invalid emulator request path".into());
                }
                emulator_check = Some(path);
                Some(HeadlessMode::EmulatorCheck)
            }
            "-h" | "--help" => {
                help = true;
                None
            }
            "--dry-run" => {
                if dry_run {
                    return Err("--dry-run may be supplied only once".to_string());
                }
                dry_run = true;
                None
            }
            "--platform" => {
                index += 1;
                let value = arguments
                    .get(index)
                    .ok_or_else(|| "--platform requires a closed platform variant".to_string())?;
                if platform_override.replace(valid_platform(value)?).is_some() {
                    return Err("--platform may be supplied only once".to_string());
                }
                None
            }
            "--logs" => {
                index += 1;
                let value = arguments
                    .get(index)
                    .ok_or_else(|| "--logs requires a directory".to_string())?;
                if value.is_empty() {
                    return Err("--logs requires a non-empty directory".to_string());
                }
                logs = Some(parse_logs_directory(value)?);
                Some(HeadlessMode::Logs)
            }
            "--mode" => {
                index += 1;
                let value = arguments
                    .get(index)
                    .ok_or_else(|| "--mode requires interface, hidden, or none".to_string())?;
                Some(HeadlessMode::Mode(parse_startup_mode(value)?))
            }
            "--device" => {
                index += 1;
                let value = arguments
                    .get(index)
                    .filter(|value| !value.starts_with('-'))
                    .ok_or_else(|| "--device requires a value".to_string())?;
                crate::commands::operations::DeviceSerial::parse(value.clone())?;
                if device_serial.replace(value.clone()).is_some() {
                    return Err("--device may be supplied only once".into());
                }
                None
            }
            _ if argument.starts_with("--logs=") => {
                let value = &argument["--logs=".len()..];
                if value.is_empty() {
                    return Err("--logs requires a non-empty directory".to_string());
                }
                logs = Some(parse_logs_directory(value)?);
                Some(HeadlessMode::Logs)
            }
            _ if argument.starts_with("--device=") => {
                let value = argument.split_once('=').unwrap().1;
                crate::commands::operations::DeviceSerial::parse(value.to_string())?;
                if device_serial.replace(value.to_string()).is_some() {
                    return Err("--device may be supplied only once".into());
                }
                None
            }
            _ if argument.starts_with("--mode=") => Some(HeadlessMode::Mode(parse_startup_mode(
                &argument["--mode=".len()..],
            )?)),
            _ if argument.starts_with("--platform=") => {
                let value = &argument["--platform=".len()..];
                if platform_override.replace(valid_platform(value)?).is_some() {
                    return Err("--platform may be supplied only once".to_string());
                }
                None
            }
            _ => return Err(format!("unknown argument: {argument}")),
        };
        if let Some(selected) = selected {
            if mode.replace(selected).is_some() {
                return Err("conflicting headless modes".to_string());
            }
        }
        index += 1;
    }
    if help {
        #[cfg(any(test, feature = "emulator-driver"))]
        if emulator_install_acceptance || emulator_cache_recovery_acceptance {
            return Err("--help cannot be combined with an operation".into());
        }
        if mode.is_some()
            || device_serial.is_some()
            || force
            || logs.is_some()
            || dry_run
            || platform_override.is_some()
        {
            return Err("--help cannot be combined with an operation".to_string());
        }
        return Ok(ProcessLaunch {
            mode: LaunchMode::Help,
            device_serial: None,
            force: false,
            logs: None,
            #[cfg(any(test, feature = "emulator-driver"))]
            emulator_check: None,
            #[cfg(any(test, feature = "emulator-driver"))]
            emulator_install_acceptance: false,
            #[cfg(any(test, feature = "emulator-driver"))]
            emulator_cache_recovery_acceptance: false,
            dry_run: false,
            platform_override: None,
        });
    }
    if matches!(
        mode,
        Some(HeadlessMode::Observe | HeadlessMode::ObserveNativeCan(_))
    ) && device_serial.is_none()
    {
        return Err("--observe requires --device".into());
    }
    #[cfg(any(test, feature = "emulator-driver"))]
    if mode == Some(HeadlessMode::EmulatorCheck) && device_serial.is_none() {
        return Err("--emulator-check requires --device".into());
    }
    #[cfg(any(test, feature = "emulator-driver"))]
    if emulator_install_acceptance
        && (mode != Some(HeadlessMode::Install) || dry_run || device_serial.is_none())
    {
        return Err(
            "--emulator-install-acceptance requires --install and --device without --dry-run"
                .into(),
        );
    }
    #[cfg(any(test, feature = "emulator-driver"))]
    if cfg!(not(unix)) && emulator_cache_recovery_acceptance {
        return Err("cache recovery acceptance requires Unix gate host".into());
    }
    #[cfg(any(test, feature = "emulator-driver"))]
    if emulator_cache_recovery_acceptance
        && (mode != Some(HeadlessMode::Uninstall) || dry_run || device_serial.is_none())
    {
        return Err("--emulator-cache-recovery-acceptance requires --uninstall and --device without --dry-run".into());
    }
    if force && mode != Some(HeadlessMode::Install) {
        return Err("--force is valid only with --install".into());
    }
    #[cfg(any(test, feature = "emulator-driver"))]
    if force && emulator_install_acceptance {
        return Err("--force cannot be combined with emulator install acceptance".into());
    }
    if mode == Some(HeadlessMode::ProbeDevice)
        && (device_serial.is_none() || dry_run || platform_override.is_some())
    {
        return Err("--probe-device requires an exact --device and no other options".into());
    }
    if device_serial.is_some() && mode.is_none() && dry_run {
        return Err("GUI --device cannot be combined with --dry-run".into());
    }
    if mode == Some(HeadlessMode::VerifyPackage)
        && (device_serial.is_some() || logs.is_some() || dry_run || platform_override.is_some())
    {
        return Err("--verify-package cannot be combined with other options".to_string());
    }
    Ok(ProcessLaunch {
        mode: mode.map_or(LaunchMode::Gui, LaunchMode::Headless),
        device_serial,
        force,
        logs,
        #[cfg(any(test, feature = "emulator-driver"))]
        emulator_check,
        #[cfg(any(test, feature = "emulator-driver"))]
        emulator_install_acceptance,
        #[cfg(any(test, feature = "emulator-driver"))]
        emulator_cache_recovery_acceptance,
        dry_run,
        platform_override,
    })
}

impl ProcessLaunch {
    fn options(&self, gui_target: Option<&str>) -> Result<LaunchOptions, String> {
        let requested = self
            .device_serial
            .clone()
            .map(device_core::DeviceSerial::parse)
            .transpose()?;
        let configured = if self.mode == LaunchMode::Gui {
            gui_target
                .map(|serial| device_core::DeviceSerial::parse(serial.to_string()))
                .transpose()?
        } else {
            None
        };
        if requested
            .as_ref()
            .zip(configured.as_ref())
            .is_some_and(|(requested, configured)| requested != configured)
        {
            return Err("GUI test configuration conflicts with --device".into());
        }
        Ok(LaunchOptions {
            dry_run: self.dry_run,
            #[cfg(any(test, feature = "emulator-driver"))]
            emulator_cache_recovery_acceptance: self.emulator_cache_recovery_acceptance,
            platform_override: self.platform_override,
            device_serial: requested.or(configured),
        })
    }
}

fn valid_platform(value: &str) -> Result<platform::PlatformOverride, String> {
    platform::PlatformOverride::parse(value)
}

fn parse_logs_directory(value: &str) -> Result<std::path::PathBuf, String> {
    let path = std::path::PathBuf::from(value);
    if !path.is_absolute() || value.chars().any(char::is_control) {
        return Err("--logs requires an absolute directory without control characters".to_string());
    }
    Ok(path)
}

fn parse_startup_mode(value: &str) -> Result<device_core::StartupMode, String> {
    match value {
        "interface" => Ok(device_core::StartupMode::Interface),
        "hidden" => Ok(device_core::StartupMode::Hidden),
        "none" => Ok(device_core::StartupMode::None),
        _ => Err("--mode requires interface, hidden, or none".to_string()),
    }
}

fn verify_current_package() -> Result<String, String> {
    let product = PackagedProduct::open_current()?;
    Ok(format!(
        "{}: exact offline closure verified",
        product.release_identity()
    ))
}

#[cfg(not(target_os = "windows"))]
fn gui_webview2_preflight() -> bool {
    true
}

#[cfg(target_os = "windows")]
fn gui_webview2_preflight() -> bool {
    ["ProgramFiles(x86)", "ProgramFiles", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(std::path::PathBuf::from)
        .map(|root| root.join("Microsoft/EdgeWebView/Application"))
        .any(|application| {
            std::fs::read_dir(application).is_ok_and(|entries| {
                entries.filter_map(Result::ok).any(|entry| {
                    entry.file_name().to_str().is_some_and(webview_version_name)
                        && entry.path().join("msedgewebview2.exe").is_file()
                })
            })
        })
}

#[cfg(any(target_os = "windows", test))]
fn webview_version_name(value: &str) -> bool {
    let parts = value.split('.').collect::<Vec<_>>();
    parts.len() >= 3
        && parts
            .iter()
            .all(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
}

#[cfg(not(target_os = "windows"))]
fn show_webview2_required_message() {}

#[cfg(target_os = "windows")]
fn show_webview2_required_message() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }
    let title = wide("Voboost Installer");
    let message = wide(
        "Microsoft Edge WebView2 Runtime is required for the Voboost graphical installer. Install WebView2 from Microsoft and start Voboost Installer again. The command-line interface remains available without WebView2.",
    );
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn bounded_cli_error(error: &str) -> String {
    let bounded: String = error
        .chars()
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .take(512)
        .collect();
    let bounded = bounded.trim();
    if bounded.is_empty() {
        "failed to parse command line".to_string()
    } else {
        bounded.to_string()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum LaunchMode {
    Help,
    Headless(HeadlessMode),
    Gui,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HeadlessMode {
    ProbeDevice,
    VerifyPackage,
    Install,
    Update,
    Restore,
    Uninstall,
    Logs,
    Status,
    Diagnostics,
    #[cfg(any(test, feature = "emulator-driver"))]
    EmulatorCheck,
    Observe,
    ObserveNativeCan(u64),
    Mode(device_core::StartupMode),
    /// `true` holds new injection work for the running boot, `false` releases it.
    InjectionAdmission(bool),
}

#[cfg(test)]
mod command_boundary_tests {
    use super::{parse_process_launch, webview_version_name, HeadlessMode, LaunchMode};

    #[test]
    fn gui_test_target_is_retained_before_native_initialization_without_a_cli_alias() {
        let gui = parse_process_launch(std::iter::empty()).unwrap();
        assert_eq!(
            gui.options(None)
                .unwrap()
                .device_serial
                .map(|serial| serial.as_str().to_string()),
            None
        );
        assert_eq!(
            gui.options(Some("emulator-5588"))
                .unwrap()
                .device_serial
                .map(|serial| serial.as_str().to_string())
                .as_deref(),
            Some("emulator-5588")
        );
        let mut headless = gui.clone();
        headless.mode = LaunchMode::Headless(HeadlessMode::Status);
        headless.device_serial = Some("emulator-5590".into());
        assert_eq!(
            headless
                .options(Some("emulator-5588"))
                .unwrap()
                .device_serial
                .map(|serial| serial.as_str().to_string())
                .as_deref(),
            Some("emulator-5590")
        );
        assert_eq!(
            parse_process_launch(["--device=emulator-5588".into()])
                .unwrap()
                .mode,
            LaunchMode::Gui
        );
    }

    #[test]
    fn gui_device_option_keeps_gui_mode_and_native_selection() {
        for arguments in [
            vec!["--device", "emulator-5588"],
            vec!["--device=emulator-5588"],
        ] {
            let launch = parse_process_launch(arguments.into_iter().map(Into::into)).unwrap();
            assert_eq!(launch.mode, LaunchMode::Gui);
            assert_eq!(
                launch
                    .options(None)
                    .unwrap()
                    .device_serial
                    .map(|serial| serial.as_str().to_string())
                    .as_deref(),
                Some("emulator-5588")
            );
        }
    }

    #[test]
    fn gui_device_startup_retains_discovery_reconnect_and_operation_target() {
        for serial in ["USB1234567", "emulator-5588"] {
            let launch = parse_process_launch(["--device".into(), serial.into()]).unwrap();
            assert_eq!(launch.mode, LaunchMode::Gui);
            let options = launch.options(None).unwrap();
            let target = crate::device_core::DeviceSerial::parse(serial.into()).unwrap();
            assert_eq!(options.resolve_device(None).unwrap(), Some(target.clone()));
            let devices = |rows: &[(&str, &str)]| {
                rows.iter()
                    .map(|(serial, state)| crate::commands::adb::AdbDevice {
                        serial: serial.to_string(),
                        state: state.to_string(),
                        model: None,
                        product: None,
                    })
                    .collect()
            };
            let absent = crate::commands::adb::retained_devices(
                &options,
                devices(&[("foreign-usb", "device"), ("emulator-5590", "device")]),
            );
            assert!(absent.is_empty());
            assert!(crate::device_core::select_device_attempt(
                options.resolve_device(None).unwrap().as_ref(),
                &[],
                false
            )
            .unwrap()
            .is_none());
            assert!(crate::device_core::select_device_attempt(
                options.resolve_device(None).unwrap().as_ref(),
                &[("foreign-usb", "device")],
                true
            )
            .is_err());
            let unauthorized = crate::commands::adb::retained_devices(
                &options,
                devices(&[(serial, "unauthorized"), ("foreign-usb", "device")]),
            );
            assert_eq!(unauthorized.len(), 1);
            assert_eq!(unauthorized[0].state, "unauthorized");
            let reconnected = crate::commands::adb::retained_devices(
                &options,
                devices(&[("foreign-usb", "device"), (serial, "device")]),
            );
            assert_eq!(reconnected.len(), 1);
            assert_eq!(
                crate::device_core::select_device_attempt(
                    options.resolve_device(None).unwrap().as_ref(),
                    &[(
                        reconnected[0].serial.as_str(),
                        reconnected[0].state.as_str()
                    )],
                    true
                )
                .unwrap(),
                Some(target)
            );
            assert!(options
                .resolve_device(Some(
                    crate::device_core::DeviceSerial::parse("foreign-usb".into()).unwrap()
                ))
                .is_err());
        }
        let options = parse_process_launch(std::iter::empty())
            .unwrap()
            .options(None)
            .unwrap();
        assert_eq!(options.resolve_device(None).unwrap(), None);
        assert!(options.accepts_device("foreign-usb"));
        let gui = parse_process_launch(["--device=emulator-5588".into()]).unwrap();
        assert!(gui.options(Some("emulator-5590")).is_err());
        assert_eq!(
            gui.options(Some("emulator-5588"))
                .unwrap()
                .device_serial
                .unwrap()
                .as_str(),
            "emulator-5588"
        );
    }

    #[test]
    fn gui_device_arguments_fail_without_accidental_headless_launch() {
        for arguments in [
            vec!["--device"],
            vec!["--device", "--install"],
            vec!["--device="],
            vec!["--device=bad serial"],
            vec!["--device=emulator-5589"],
            vec!["--device=emulator-05588"],
            vec!["--device=emulator-65536"],
            vec!["--device=a", "--device=a"],
            vec!["--device=a", "--device", "b"],
            vec!["--device-serial=a"],
            vec!["--device=a", "--force"],
            vec!["--device=a", "--eula=yes"],
            vec!["--device=a", "--emulator-install-acceptance"],
            vec!["--device=a", "--dry-run"],
            vec!["--device=a", "--help"],
            vec!["--device=a", "--verify-package"],
        ] {
            assert!(
                parse_process_launch(arguments.iter().map(std::ffi::OsString::from)).is_err(),
                "{arguments:?}"
            );
        }
        assert_eq!(
            parse_process_launch(["--device=USB1234567".into()])
                .unwrap()
                .mode,
            LaunchMode::Gui
        );
        assert_eq!(
            parse_process_launch(["--status".into(), "--device=USB1234567".into()])
                .unwrap()
                .mode,
            LaunchMode::Headless(HeadlessMode::Status)
        );
    }

    #[test]
    fn device_option_selects_the_exact_identifier_and_rejects_duplicates() {
        for serial in ["USB1234567", "emulator-5588"] {
            for arguments in [
                vec!["--status".to_string(), "--device".into(), serial.into()],
                vec!["--status".to_string(), format!("--device={serial}")],
                vec!["--device".to_string(), serial.into()],
                vec![format!("--device={serial}")],
            ] {
                let launch = parse_process_launch(arguments.into_iter().map(Into::into)).unwrap();
                assert_eq!(launch.device_serial.as_deref(), Some(serial));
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
            vec![
                "--status",
                "--device=emulator-5588",
                "--adb-server-port=25588",
            ],
            vec![
                "--status",
                "--device=emulator-5588",
                "--adb-server-port",
                "25588",
            ],
        ] {
            assert!(parse_process_launch(arguments.into_iter().map(Into::into)).is_err());
        }
    }

    #[test]
    fn force_is_an_explicit_install_only_option() {
        assert!(parse_process_launch(["--install".into(), "--force".into()]).is_ok());
        for arguments in [
            vec!["--force"],
            vec!["--restore", "--force"],
            vec!["--update", "--force"],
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
            assert!(
                parse_process_launch(arguments.into_iter().map(std::ffi::OsString::from)).is_err()
            );
        }
    }

    #[test]
    fn native_can_observation_requires_one_device_and_a_closed_cursor() {
        let request = parse_process_launch(
            ["--observe-native-can", "41", "--device=emulator-5582"].map(std::ffi::OsString::from),
        )
        .unwrap();
        assert_eq!(
            request.mode,
            LaunchMode::Headless(HeadlessMode::ObserveNativeCan(41))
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
            assert!(
                parse_process_launch(arguments.into_iter().map(std::ffi::OsString::from)).is_err()
            );
        }
    }

    #[test]
    fn observe_parser_requires_one_explicit_device() {
        assert!(parse_process_launch(vec!["--observe".into()]).is_err());
        let request = parse_process_launch(vec![
            "--observe".into(),
            "--device".into(),
            "emulator-5554".into(),
        ])
        .unwrap();
        assert_eq!(request.mode, LaunchMode::Headless(HeadlessMode::Observe));
    }

    #[test]
    fn acceptance_parser_retains_only_the_emulator_operation() {
        let request_path = if cfg!(windows) {
            "C:/acceptance.json"
        } else {
            "/acceptance.json"
        };
        let launch = parse_process_launch(
            [
                "--emulator-check",
                request_path,
                "--device",
                "emulator-5562",
                "--dry-run",
            ]
            .into_iter()
            .map(std::ffi::OsString::from),
        )
        .unwrap();
        assert_eq!(
            launch.mode,
            LaunchMode::Headless(HeadlessMode::EmulatorCheck)
        );
        assert_eq!(
            launch.emulator_check.unwrap(),
            std::path::Path::new(request_path)
        );
        assert_eq!(launch.device_serial.as_deref(), Some("emulator-5562"));
        assert!(launch.dry_run);
        for arguments in [
            vec!["--vehicle-check", request_path, "--device", "vehicle-1"],
            vec!["--emulator-check"],
            vec!["--emulator-check", request_path],
            vec![
                "--emulator-check",
                "relative.json",
                "--device",
                "emulator-5562",
            ],
            vec![
                "--emulator-check",
                request_path,
                "--device",
                "emulator-5562",
                "--install",
            ],
        ] {
            assert!(
                parse_process_launch(arguments.into_iter().map(std::ffi::OsString::from)).is_err()
            );
        }
    }

    #[test]
    fn diagnostics_is_argument_free_and_rejects_shell_or_path_overrides() {
        assert_eq!(
            parse_process_launch([std::ffi::OsString::from("--diagnostics")])
                .unwrap()
                .mode,
            LaunchMode::Headless(HeadlessMode::Diagnostics)
        );
        for arguments in [
            vec!["--diagnostics", "/foreign"],
            vec!["--diagnostics", "--command=true"],
            vec!["--diagnostics=/foreign"],
        ] {
            assert!(
                parse_process_launch(arguments.into_iter().map(std::ffi::OsString::from)).is_err()
            );
        }
    }

    #[test]
    fn no_flags_select_exactly_the_gui_startup_path() {
        assert_eq!(
            parse_process_launch(std::iter::empty::<std::ffi::OsString>())
                .unwrap()
                .mode,
            LaunchMode::Gui
        );
    }

    #[test]
    fn raw_process_arguments_are_classified_before_tauri_initialization() {
        let launch = parse_process_launch([
            std::ffi::OsString::from("--restore"),
            std::ffi::OsString::from("--device=vehicle-1"),
        ])
        .unwrap();
        assert_eq!(launch.mode, LaunchMode::Headless(HeadlessMode::Restore));
        assert_eq!(launch.device_serial.as_deref(), Some("vehicle-1"));

        assert!(parse_process_launch([
            std::ffi::OsString::from("--install"),
            std::ffi::OsString::from("--uninstall"),
        ])
        .is_err());
        assert!(parse_process_launch([std::ffi::OsString::from("--eula=yes")]).is_err());
    }

    #[test]
    fn package_verification_is_an_exclusive_pre_tauri_headless_mode() {
        assert_eq!(
            parse_process_launch([std::ffi::OsString::from("--verify-package")])
                .unwrap()
                .mode,
            LaunchMode::Headless(HeadlessMode::VerifyPackage)
        );
        for arguments in [
            vec!["--verify-package", "--install"],
            vec!["--verify-package", "--dry-run"],
            vec!["--verify-package", "--platform=mac-new"],
            vec!["--verify-package", "--device=vehicle-1"],
            vec!["--verify-package", "--eula=yes"],
        ] {
            assert!(
                parse_process_launch(arguments.into_iter().map(std::ffi::OsString::from)).is_err()
            );
        }

        let entrypoint = include_str!("lib.rs");
        let verification = entrypoint
            .find("if process_launch.mode == LaunchMode::Headless(HeadlessMode::VerifyPackage)")
            .unwrap();
        assert!(verification < entrypoint.find("tauri::Builder::default()").unwrap());
        let early_path =
            &entrypoint[verification..entrypoint.find("tauri::Builder::default()").unwrap()];
        assert!(early_path.contains("verify_current_package()"));
        assert!(early_path.contains("std::process::exit(0)"));
        assert!(early_path.contains("std::process::exit(1)"));
    }

    #[test]
    fn headless_operations_dispatch_without_entering_the_window_event_loop() {
        let source = include_str!("lib.rs");
        let entrypoint = source
            .split_once("fn run_arguments(")
            .unwrap()
            .1
            .split_once("fn packaged_role_root_verification_arguments(")
            .unwrap()
            .0;
        let gui = entrypoint.find(".plugin(tauri_plugin_os::init())").unwrap();
        let headless = entrypoint
            .find("tauri::async_runtime::block_on(run_headless(")
            .expect("headless operations must dispatch directly before GUI setup");
        assert!(headless < gui);
        assert!(!entrypoint[gui..].contains("LaunchMode::Headless"));
    }

    #[test]
    fn headless_dry_run_exits_before_gui_runtime_and_install_verifies_the_product() {
        let entrypoint = include_str!("lib.rs");
        let dry_run = entrypoint
            .find("if process_launch.dry_run")
            .expect("headless dry-run boundary");
        let tauri = entrypoint
            .find("tauri::Builder::default()")
            .expect("Tauri initialization boundary");
        assert!(dry_run < tauri);
        let early_path = &entrypoint[dry_run..tauri];
        for operation in ["Install", "Restore", "Uninstall", "Logs", "Status", "Mode"] {
            assert!(early_path.contains(&format!("HeadlessMode::{operation}")));
        }

        let cli_runner = include_str!("commands/cli_runner.rs");
        let install = cli_runner
            .split("pub(crate) fn run_install_dry_run")
            .nth(1)
            .and_then(|tail| tail.split("pub(crate) fn exit_result").next())
            .expect("install dry-run implementation");
        assert!(!install.contains("stdin"));
        assert!(install.contains("PackagedProduct::open_current()"));
        assert!(!install.contains("selected_device"));
    }

    #[test]
    fn desktop_device_selection_uses_the_shared_bounded_selector() {
        let source = include_str!("commands/cli_runner.rs");
        let selection = source
            .split("pub(crate) async fn selected_device(")
            .nth(1)
            .and_then(|tail| tail.split("fn acquire_device_lock(").next())
            .expect("desktop selected-device implementation");
        assert!(selection.contains("CoreDeviceSerial::parse"));
        assert!(selection.contains("for attempt in 0..DEVICE_WAIT_ATTEMPTS"));
        assert!(selection.contains("select_device_attempt"));
        assert!(selection.contains("attempt + 1 == DEVICE_WAIT_ATTEMPTS"));
    }

    #[test]
    fn desktop_install_and_restore_wait_for_shared_readiness_after_native_completion() {
        let source = include_str!("commands/cli_runner.rs");
        let install = source
            .split("pub async fn run_device_install(")
            .nth(1)
            .and_then(|tail| tail.split("pub async fn run_device_restore(").next())
            .expect("GUI install implementation");
        let reinstall = install
            .split("if force {")
            .nth(1)
            .unwrap()
            .split("let mut start =")
            .next()
            .unwrap();
        assert!(
            reinstall.find("apply_existing_product").unwrap()
                < reinstall.find("wait_until_ready").unwrap()
        );
        let fresh_install = install.split("let mut start =").nth(1).unwrap();
        assert!(
            fresh_install.find("run_device_workflow").unwrap()
                < fresh_install.find("finish_install_readiness").unwrap()
        );
        let readiness = source
            .split("async fn finish_install_readiness(")
            .nth(1)
            .unwrap()
            .split("async fn completed_install_with")
            .next()
            .unwrap();
        assert!(
            readiness
                .find("device_workflow::wait_for_cluster_install")
                .expect("wait for the autonomous cluster install before application readiness")
                < readiness.find("wait_until_ready").unwrap()
        );
        assert!(readiness.contains("Some(product.release_identity())"));

        let update = source
            .split("async fn update_selected(")
            .nth(1)
            .and_then(|tail| tail.split("#[tauri::command]").next())
            .expect("shared desktop update implementation");
        assert!(
            update.contains("apply_existing_product(app, serial, &product, &transaction, false)")
        );
        assert!(
            update.find("apply_existing_product").unwrap()
                < update.find("wait_until_ready").unwrap()
        );
        for (entry, next) in [
            ("pub async fn run_device_update(", "pub async fn run_update("),
            ("pub async fn run_update(", "pub async fn run_install("),
        ] {
            let route = source.split(entry).nth(1).unwrap().split(next).next().unwrap();
            assert!(route.contains("update_selected(&app, &serial).await"));
        }

        let restore = source
            .split("pub async fn run_device_restore(")
            .nth(1)
            .and_then(|tail| tail.split("pub async fn run_device_uninstall(").next())
            .expect("GUI Restore implementation");
        assert!(
            restore.find("run_device_workflow").unwrap()
                < restore.find("wait_until_ready").unwrap()
        );
        assert!(restore.contains("wait_until_ready(&app, &serial, None)"));
    }

    #[test]
    fn webview_runtime_version_directory_is_strict_and_accepts_four_components() {
        assert!(webview_version_name("124.0.2478.51"));
        assert!(webview_version_name("124.0.2478"));
        for invalid in ["124", "124.0", "124.0.beta.1", "124..1", "124.0.1-preview"] {
            assert!(!webview_version_name(invalid));
        }
    }

    #[test]
    fn parse_errors_never_select_the_gui_startup_path() {
        assert!(parse_process_launch([std::ffi::OsString::from("--unknown")]).is_err());
    }

    #[test]
    fn parser_errors_are_single_line_and_bounded() {
        let error = super::bounded_cli_error(&format!("unknown\n{}", "x".repeat(600)));
        assert!(!error.contains('\n'));
        assert!(error.chars().count() <= 512);
    }

    #[test]
    fn desktop_logs_directory_is_absolute_and_single_line() {
        assert!(parse_process_launch([std::ffi::OsString::from(
            "--logs=/tmp/Voboost logs/данные"
        )])
        .is_ok());
        for invalid in [
            "--logs=relative",
            "--logs=/tmp/line\nbreak",
            "--logs=/tmp/tab\tname",
        ] {
            assert!(parse_process_launch([std::ffi::OsString::from(invalid)]).is_err());
        }
    }

    #[test]
    fn conflicting_headless_modes_are_rejected_instead_of_using_precedence() {
        for flags in [
            &["install", "restore"][..],
            &["install", "uninstall"][..],
            &["restore", "uninstall"][..],
        ] {
            let error = parse_process_launch(
                flags
                    .iter()
                    .map(|flag| std::ffi::OsString::from(format!("--{flag}"))),
            )
            .unwrap_err();
            assert!(error.contains("conflicting headless modes"));
        }
        assert_eq!(
            parse_process_launch([std::ffi::OsString::from("--uninstall")])
                .unwrap()
                .mode,
            LaunchMode::Headless(HeadlessMode::Uninstall)
        );
    }

    #[test]
    fn update_flag_selects_offline_update_without_force() {
        let request = parse_process_launch(
            ["--update", "--device", "emulator-5590"]
                .into_iter()
                .map(Into::into),
        )
        .unwrap();
        assert_eq!(request.mode, LaunchMode::Headless(HeadlessMode::Update));
        assert_eq!(request.device_serial.as_deref(), Some("emulator-5590"));
        assert!(!request.force);
    }

    #[test]
    fn install_flag_selects_headless_mode() {
        assert_eq!(
            parse_process_launch([std::ffi::OsString::from("--install")])
                .unwrap()
                .mode,
            LaunchMode::Headless(HeadlessMode::Install)
        );
    }

    #[test]
    fn short_and_long_operation_flags_select_the_same_headless_modes() {
        for (short, long, expected) in [
            ("-i", "--install", HeadlessMode::Install),
            ("-r", "--restore", HeadlessMode::Restore),
            ("-u", "--uninstall", HeadlessMode::Uninstall),
        ] {
            for flag in [short, long] {
                assert_eq!(
                    parse_process_launch([std::ffi::OsString::from(flag)])
                        .unwrap()
                        .mode,
                    LaunchMode::Headless(expected),
                    "flag {flag}"
                );
            }
        }
    }

    #[test]
    fn packaged_desktop_cli_accepts_status_and_three_typed_startup_modes() {
        assert_eq!(
            parse_process_launch([std::ffi::OsString::from("--status")])
                .unwrap()
                .mode,
            LaunchMode::Headless(HeadlessMode::Status)
        );
        for (value, expected) in [
            ("interface", super::device_core::StartupMode::Interface),
            ("hidden", super::device_core::StartupMode::Hidden),
            ("none", super::device_core::StartupMode::None),
        ] {
            for arguments in [
                vec!["--mode".to_string(), value.to_string()],
                vec![format!("--mode={value}")],
            ] {
                assert_eq!(
                    parse_process_launch(arguments.into_iter().map(std::ffi::OsString::from))
                        .unwrap()
                        .mode,
                    LaunchMode::Headless(HeadlessMode::Mode(expected))
                );
            }
        }
        for invalid in ["", "debug", "Interface", " hidden"] {
            assert!(
                parse_process_launch([std::ffi::OsString::from(format!("--mode={invalid}"))])
                    .is_err()
            );
        }
    }

    #[test]
    fn packaged_desktop_cli_accepts_one_injection_admission_request() {
        for (argument, paused) in [("--pause-injection", true), ("--resume-injection", false)] {
            for arguments in [
                vec![argument.to_string()],
                vec![argument.to_string(), "--device=emulator-5588".to_string()],
                vec![argument.to_string(), "--dry-run".to_string()],
            ] {
                assert_eq!(
                    parse_process_launch(arguments.into_iter().map(std::ffi::OsString::from))
                        .unwrap()
                        .mode,
                    LaunchMode::Headless(HeadlessMode::InjectionAdmission(paused))
                );
            }
        }
        for invalid in [
            vec!["--pause-injection", "--resume-injection"],
            vec!["--pause-injection", "--pause-injection"],
            vec!["--pause-injection", "--status"],
            vec!["--resume-injection", "--install"],
            vec!["--pause-injection", "--force"],
            vec!["--pause-injection=true"],
            vec!["--pause-injection", "extra"],
        ] {
            let rejected =
                parse_process_launch(invalid.iter().map(|value| std::ffi::OsString::from(*value)));
            assert!(rejected.is_err(), "{invalid:?}");
        }
    }

    #[test]
    fn recovery_acceptance_flag_is_uninstall_only() {
        let parse = |args: &[&str]| parse_process_launch(args.iter().map(std::ffi::OsString::from));
        assert!(
            parse(&[
                "--uninstall",
                "--device",
                "emulator-5562",
                "--emulator-cache-recovery-acceptance"
            ])
            .unwrap()
            .emulator_cache_recovery_acceptance
        );
        for args in [
            vec![
                "--install",
                "--device",
                "emulator-5562",
                "--emulator-cache-recovery-acceptance",
            ],
            vec!["--uninstall", "--emulator-cache-recovery-acceptance"],
            vec![
                "--uninstall",
                "--device",
                "emulator-5562",
                "--emulator-cache-recovery-acceptance",
                "--dry-run",
            ],
            vec![
                "--uninstall",
                "--device",
                "emulator-5562",
                "--emulator-cache-recovery-acceptance",
                "--emulator-cache-recovery-acceptance",
            ],
        ] {
            assert!(parse(&args).is_err());
        }
    }

    #[test]
    fn emulator_install_acceptance_option_is_install_only_and_exact() {
        let parse = |args: &[&str]| parse_process_launch(args.iter().map(std::ffi::OsString::from));
        let armed = parse(&[
            "--install",
            "--device",
            "emulator-5562",
            "--emulator-install-acceptance",
        ])
        .unwrap();
        assert!(armed.emulator_install_acceptance);
        for args in [
            vec![
                "--status",
                "--device",
                "emulator-5562",
                "--emulator-install-acceptance",
            ],
            vec!["--install", "--emulator-install-acceptance"],
            vec![
                "--install",
                "--device",
                "emulator-5562",
                "--emulator-install-acceptance",
                "--dry-run",
            ],
            vec!["--help", "--emulator-install-acceptance"],
        ] {
            assert!(parse(&args).is_err());
        }
    }

    #[test]
    fn typed_launch_options_replace_tauri_cli_state() {
        for (value, family, generation) in [
            (
                "win-old",
                super::platform::PlatformFamily::Windows,
                super::platform::PlatformGeneration::Old,
            ),
            (
                "win-new",
                super::platform::PlatformFamily::Windows,
                super::platform::PlatformGeneration::New,
            ),
            (
                "mac-old",
                super::platform::PlatformFamily::Macos,
                super::platform::PlatformGeneration::Old,
            ),
            (
                "mac-new",
                super::platform::PlatformFamily::Macos,
                super::platform::PlatformGeneration::New,
            ),
            (
                "linux-old",
                super::platform::PlatformFamily::Linux,
                super::platform::PlatformGeneration::Old,
            ),
            (
                "linux-new",
                super::platform::PlatformFamily::Linux,
                super::platform::PlatformGeneration::New,
            ),
        ] {
            let launch = parse_process_launch([
                std::ffi::OsString::from("--dry-run"),
                std::ffi::OsString::from(format!("--platform={value}")),
            ])
            .unwrap();
            assert!(launch.dry_run);
            assert_eq!(
                launch.platform_override,
                Some(super::platform::PlatformOverride { family, generation })
            );
            assert_eq!(launch.mode, LaunchMode::Gui);
        }
        for invalid in ["windows", "macos", "linux", "android", "win-current"] {
            assert!(parse_process_launch([std::ffi::OsString::from(format!(
                "--platform={invalid}"
            ))])
            .is_err());
        }
    }

    #[test]
    fn production_rust_has_no_tauri_cli_consumer_or_dependency() {
        let rust_plugin = format!("{}::", ["tauri", "plugin", "cli"].join("_"));
        let cargo_plugin = format!("{} =", ["tauri", "plugin", "cli"].join("-"));
        let accessor = ["app", "cli()"].join(".");
        for source in [
            include_str!("lib.rs"),
            include_str!("commands/adb.rs"),
            include_str!("commands/platform.rs"),
            include_str!("../Cargo.toml"),
        ] {
            assert!(!source.contains(&rust_plugin));
            assert!(!source.contains(&cargo_plugin));
            assert!(!source.contains(&accessor));
        }
    }

    #[test]
    fn raw_adb_command_is_absent_from_webview_and_acl_surfaces() {
        let command_name = ["execute", "adb"].join("_");
        let permission_name = ["allow-execute", "adb"].join("-");
        let frontend_name = ["execute", "Adb"].concat();

        for source in [
            include_str!("lib.rs"),
            include_str!("../permissions/app.toml"),
            include_str!("../capabilities/default.json"),
            include_str!("../gen/schemas/acl-manifests.json"),
            include_str!("../gen/schemas/capabilities.json"),
            include_str!("../gen/schemas/desktop-schema.json"),
            include_str!("../gen/schemas/macOS-schema.json"),
            include_str!("../../src/services/adb.ts"),
            include_str!("../../src/types/adb.ts"),
        ] {
            assert!(!source.contains(&command_name));
            assert!(!source.contains(&permission_name));
            assert!(!source.contains(&frontend_name));
        }
    }
}

#[cfg(test)]
mod license_option_tests {
    use super::*;

    #[test]
    fn removed_license_option_is_unknown() {
        for value in ["yes", "no", "YES", ""] {
            let error =
                parse_process_launch(["--install".into(), format!("--eula={value}").into()])
                    .unwrap_err();
            assert!(error.contains("unknown argument"));
        }
    }
}
