//! Host-only access to the signed QNX stock observer.

use std::ffi::CString;
use std::mem::MaybeUninit;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

use serde_json::{json, Value};
use tauri::AppHandle;

use super::{checked, cli_runner, read_input, AdbOperation, DeviceSerial};
use crate::cluster_bootstrap::observe_stock_for_candidate;
use crate::commands::device_workflow::{
    require_qnx_stock_unpaired, require_stock_cluster, with_stock_cluster_observer,
};
use crate::product_core::{DirectoryArtifactSource, VerifiedProduct};

fn require_readonly_mount(path: &Path) -> Result<(), String> {
    let path = CString::new(path.as_os_str().as_bytes()).map_err(|_| "unsafe package path")?;
    let mut stats = MaybeUninit::<libc::statvfs>::uninit();
    if unsafe { libc::statvfs(path.as_ptr(), stats.as_mut_ptr()) } != 0
        || unsafe { stats.assume_init() }.f_flag & libc::ST_RDONLY == 0
    {
        return Err("QNX stock observation requires the read-only mounted candidate".into());
    }
    Ok(())
}

async fn require_boot(
    app: &AppHandle,
    serial: &DeviceSerial,
    expected: &str,
) -> Result<(), String> {
    if checked(app, serial, AdbOperation::WaitBootCompleted)
        .await?
        .trim()
        != expected
        || checked(app, serial, AdbOperation::EmulatorGuard).await?
            != "voboost-emulator-enforcing-root-v1\n"
    {
        return Err(
            "QNX stock observation boot or emulator root/Enforcing attestation differs".into(),
        );
    }
    Ok(())
}

pub(super) async fn observe(
    app: &AppHandle,
    serial: &DeviceSerial,
    boot_id: &str,
    candidate_signature: &str,
    product_public_root: &str,
) -> Result<Value, String> {
    let _lease = cli_runner::acquire_device_lock(app, serial)?;
    require_boot(app, serial, boot_id).await?;
    require_qnx_stock_unpaired(app, serial)?;
    let candidate = crate::EMULATOR_CANDIDATE
        .get()
        .ok_or("test driver candidate unavailable")?;
    let resources = crate::utils::platform::mac_bundle_resources_from_invocation(candidate)?;
    let public_root = product_public_root.to_owned();
    let signature = candidate_signature.to_owned();
    let release =
        with_stock_cluster_observer(app, serial, move |mut transport, app_data, serial| {
            require_readonly_mount(&resources)?;
            let root: [u8; 32] = read_input(Path::new(&public_root), 32)?
                .try_into()
                .map_err(|_| "product release trust root must contain exactly 32 bytes")?;
            let package = VerifiedProduct::open(
                DirectoryArtifactSource::new_packaged_mac(resources)?,
                &root,
            )?;
            if hex::encode(package.manifest_signature()) != signature {
                return Err("QNX stock observation candidate signature differs".into());
            }
            transport.wait_for_network()?;
            require_stock_cluster(observe_stock_for_candidate(
                &package,
                &mut transport,
                app_data,
                serial,
                &signature,
            )?)?;
            Ok(package.manifest.release_identity)
        })
        .await?;
    require_boot(app, serial, boot_id).await?;
    Ok(json!({
        "schemaVersion": 1,
        "serial": serial.as_str(),
        "bootId": boot_id,
        "releaseIdentity": release,
        "candidateSignature": candidate_signature,
        "kind": "qnx-stock-observation",
        "qnx": "absent",
        "enforcing": true
    }))
}
