use std::path::PathBuf;
use tauri::AppHandle;

use crate::commands::{adb, cli_runner, operations::AdbOperation};
use crate::log_core::{self, DiagnosticRequest, DiagnosticResult};

#[tauri::command]
pub async fn download_logs(
    app: AppHandle,
    device_serial: String,
) -> Result<Option<DiagnosticResult>, String> {
    use tauri_plugin_dialog::DialogExt;

    let session = session_snapshot()?;
    let picker = app.clone();
    let selected =
        tokio::task::spawn_blocking(move || picker.dialog().file().blocking_pick_folder())
            .await
            .map_err(|_| "log directory picker failed".to_string())?;
    let Some(directory) = selected else {
        return Ok(None);
    };
    let directory = directory
        .into_path()
        .map_err(|_| "log directory picker returned an invalid path".to_string())?;
    collect_to(app, directory, Some(device_serial), session)
        .await
        .map(Some)
}

pub(crate) async fn download_logs_to(
    app: AppHandle,
    directory: PathBuf,
    requested: Option<String>,
) -> Result<DiagnosticResult, String> {
    collect_to(app, directory, requested, session_snapshot()?).await
}

fn session_snapshot() -> Result<serde_json::Value, String> {
    serde_json::to_value(crate::utils::logger::get_log())
        .map_err(|_| "cannot serialize installer diagnostics".to_string())
}

async fn collect_to(
    app: AppHandle,
    directory: PathBuf,
    requested: Option<String>,
    session: serde_json::Value,
) -> Result<DiagnosticResult, String> {
    let selected = cli_runner::selected_device(&app, requested).await;
    tokio::task::spawn_blocking(move || {
        let collected = match selected {
            Err(error) => log_core::collect(None, session, Some(&error), |_, _| unreachable!()),
            Ok(serial) => {
                log_core::collect(Some(serial.as_str()), session, None, |request, deadline| {
                    tauri::async_runtime::block_on(async {
                        match request {
                            DiagnosticRequest::Read(source) => {
                                let result = adb::execute_binary_operation_bounded(
                                    app.clone(),
                                    AdbOperation::DiagnosticRead(source),
                                    serial.clone(),
                                    source.maximum(),
                                    deadline,
                                )
                                .await?;
                                if result.success && result.stderr.is_empty() {
                                    Ok(result.stdout)
                                } else {
                                    log_core::transport_capture(result.stdout, &result.stderr)
                                }
                            }
                            DiagnosticRequest::Wait | DiagnosticRequest::Root => {
                                let operation = if request == DiagnosticRequest::Root {
                                    AdbOperation::Root
                                } else {
                                    AdbOperation::WaitForDevice
                                };
                                let result = adb::execute_operation_bounded(
                                    app.clone(),
                                    operation,
                                    Some(serial.clone()),
                                    deadline,
                                )
                                .await?;
                                if !result.success {
                                    return Err(result.stderr);
                                }
                                if request == DiagnosticRequest::Root
                                    && log_core::transport_reason(&result.stdout)
                                        == "adbd-root-unavailable"
                                {
                                    return Err(result.stdout);
                                }
                                Ok(result.stdout.into_bytes())
                            }
                        }
                    })
                })
            }
        };
        collected.save(&directory)
    })
    .await
    .map_err(|_| "log download worker failed".to_string())?
}
