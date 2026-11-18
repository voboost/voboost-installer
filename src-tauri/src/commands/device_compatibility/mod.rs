//! Read-only OEM facts; ADB model and product display names are never admission authority.
use super::{adb, operations::AdbOperation};
#[cfg(test)]
use crate::device_core::qnx_absence_profile::Status;
pub(super) use crate::device_core::qnx_absence_profile::READ_PROPERTIES;
use crate::device_core::{
    qnx_absence_profile::{inspect, Inspection},
    select_device_attempt, DeviceSerial,
};
use std::time::Duration;
use tauri::AppHandle;

async fn require_selected(app: &AppHandle, requested: &DeviceSerial) -> Result<(), String> {
    let devices = adb::get_devices_bounded(app.clone(), Duration::from_secs(10)).await?;
    let snapshot = devices
        .iter()
        .map(|device| (device.serial.as_str(), device.state.as_str()))
        .collect::<Vec<_>>();
    let selected =
        select_device_attempt(None, &snapshot, true)?.ok_or("No authorized device".to_string())?;
    if selected != *requested {
        return Err("Selected device changed during OEM inspection".into());
    }
    Ok(())
}

#[tauri::command]
pub async fn inspect_device_compatibility(
    app: AppHandle,
    device_serial: String,
) -> Result<Inspection, String> {
    let serial = DeviceSerial::parse(device_serial)?;
    require_selected(&app, &serial).await?;
    let result = adb::execute_operation(
        app.clone(),
        AdbOperation::InspectDeviceCompatibility,
        Some(serial.clone()),
    )
    .await?;
    if !result.success {
        return Err("OEM property inspection failed".into());
    }
    let inspection = inspect(serial.as_str().to_string(), &result.stdout)?;
    require_selected(&app, &serial).await?;
    Ok(inspection)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn properties() -> String {
        "ro.product.board=msmnile\nro.board.platform=msmnile\nro.hardware=ranchu\nro.build.product_3rdparty=\nro.build.product=f0506h\nro.product.device=f0506h\nro.build.version.release=9\nro.product.locale=zh-CN\n".into()
    }
    #[test]
    fn cluster_candidate_requires_known_free_a9_china_8155_facts() {
        assert!(inspect("serial".into(), &properties())
            .unwrap()
            .free_a9_cn_cluster_candidate());
        for (from, to) in [
            ("ro.product.locale=zh-CN", "ro.product.locale=en-US"),
            ("ro.build.version.release=9", "ro.build.version.release=11"),
            ("f0506h", "f0505h"),
            ("msmnile", "unknown"),
        ] {
            assert!(!inspect("serial".into(), &properties().replace(from, to))
                .unwrap()
                .free_a9_cn_cluster_candidate());
        }
    }
    #[test]
    fn supported_oem_facts_do_not_depend_on_adb_display_model() {
        let result = inspect("serial".into(), &properties()).unwrap();
        assert_eq!(result.status, Status::Supported);
        assert_eq!(
            serde_json::to_value(&result).unwrap()["facts"]["vehicle"]["value"],
            "free"
        );
    }
    #[test]
    fn actual_a9_oem_properties_admit_without_emulator_allowlist() {
        let output = "ro.product.board=sa8155\nro.board.platform=\nro.hardware=ranchu\nro.build.product_3rdparty=f0506h\nro.build.product=f0506h\nro.product.device=f0506h\nro.build.version.release=9\nro.product.locale=zh-CN\n";
        assert_eq!(
            inspect("unclassified-transport".into(), output)
                .unwrap()
                .status,
            Status::Supported
        );
    }
    #[test]
    fn unknown_conflicting_and_unrecognized_facts_never_admit() {
        for (from, to) in [
            ("msmnile", "unknown"),
            ("ro.product.device=f0506h", "ro.product.device=f0505h"),
            ("ro.product.locale=zh-CN", "ro.product.locale="),
            ("ro.build.version.release=9", "ro.build.version.release=12"),
            (
                "ro.product.board=msmnile",
                "ro.product.board=prefix-msmnile",
            ),
        ] {
            assert_ne!(
                inspect("serial".into(), &properties().replace(from, to))
                    .unwrap()
                    .status,
                Status::Supported
            );
        }
    }
    #[test]
    fn malformed_missing_duplicate_and_unbounded_observations_fail_closed() {
        for output in [
            String::new(),
            properties() + "ro.product.board=msmnile\n",
            properties().replace("ro.product.locale=zh-CN\n", ""),
            properties().replace("zh-CN", &"x".repeat(93)),
        ] {
            assert!(inspect("serial".into(), &output).is_err());
        }
    }
    #[test]
    fn a11_generic_product_retains_authoritative_third_party_identity() {
        let output = properties()
            .replace(
                "ro.build.product_3rdparty=",
                "ro.build.product_3rdparty=f6804h",
            )
            .replace("ro.build.product=f0506h", "ro.build.product=msmnile_gvmq")
            .replace("ro.product.device=f0506h", "ro.product.device=msmnile_gvmq")
            .replace("release=9", "release=11");
        assert_eq!(
            inspect("serial".into(), &output).unwrap().status,
            Status::Supported
        );
    }
}
