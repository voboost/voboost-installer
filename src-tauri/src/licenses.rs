use crate::product_core;
use sha2::{Digest, Sha256};
use std::io::Read;
#[cfg(not(target_os = "windows"))]
use tauri::menu::MenuItemKind;
use tauri::menu::{Menu, MenuItem, Submenu};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder};

const WINDOW_LABEL: &str = "licenses";
const MAX_NOTICE_BYTES: u64 = 4 * 1024 * 1024;
#[cfg(target_os = "macos")]
const QUIT_MENU_ID: &str = "request-app-exit";
#[cfg(not(target_os = "macos"))]
const ADB_NOTICE: (&str, &str) = (
    "ADB-LICENSE.txt",
    "619a0f10825d687640f4924a47286d2c285faa5339301cc92b9168ab334412ad",
);

fn notice_title(name: &str) -> &str {
    match name {
        "LICENSE" => "Voboost — MIT license",
        "ADB-LICENSE.txt" => "Android Debug Bridge (ADB)",
        "installer-native-adb-NOTICES.txt" => "Native Android Debug Bridge (ADB)",
        "android-jvm-NOTICES.txt" => "Android and JVM components",
        "rust-standard-library-NOTICES.html" => "Rust standard library",
        "native-runtime-NOTICES.txt" => "Native runtime components",
        "native-rust-NOTICES.txt" => "Native Rust components",
        "yyjson-LICENSE.txt" => "yyjson",
        "lsplant-LICENSE.txt" => "LSPlant",
        "dobby-LICENSE.txt" => "Dobby",
        "libsepol-COPYING.txt" => "libsepol",
        "installer-frontend-NOTICES.txt" => "Installer frontend components",
        "installer-mac-rust-NOTICES.txt" => "Installer Rust components (macOS)",
        "installer-windows-rust-NOTICES.txt" => "Installer Rust components (Windows)",
        _ => name,
    }
}

fn notices() -> &'static [(&'static str, &'static str)] {
    #[cfg(target_os = "windows")]
    {
        product_core::WINDOWS_READABLE_LICENSES
    }
    #[cfg(not(target_os = "windows"))]
    {
        product_core::MAC_READABLE_LICENSES
    }
}

#[cfg(target_os = "windows")]
fn platform_menu(
    app: &tauri::AppHandle,
    item: &Submenu<tauri::Wry>,
) -> tauri::Result<Menu<tauri::Wry>> {
    Menu::with_items(app, &[&Submenu::with_items(app, "Help", true, &[item])?])
}

#[cfg(not(target_os = "windows"))]
fn platform_menu(
    app: &tauri::AppHandle,
    item: &Submenu<tauri::Wry>,
) -> tauri::Result<Menu<tauri::Wry>> {
    let menu = Menu::default(app)?;
    let items = menu.items()?;
    #[cfg(target_os = "macos")]
    {
        let Some(MenuItemKind::Submenu(parent)) = items.first() else {
            return Err(std::io::Error::other("default application menu is missing").into());
        };
        let entries = parent.items()?;
        // Tauri's default macOS app menu ends with Quit, which invokes AppKit directly.
        let Some(MenuItemKind::Predefined(quit)) = entries.last() else {
            return Err(std::io::Error::other("default Quit menu item is missing").into());
        };
        let text = quit.text()?.replace('&', "&&");
        parent.remove(quit)?;
        parent.append(&MenuItem::with_id(
            app,
            QUIT_MENU_ID,
            text,
            true,
            Some("CmdOrCtrl+Q"),
        )?)?;
        parent.insert(item, 1)?;
    }
    #[cfg(not(target_os = "macos"))]
    if let Some(MenuItemKind::Submenu(parent)) = items.last() {
        parent.insert(item, 1.min(parent.items()?.len()))?;
    }
    Ok(menu)
}

pub(crate) fn install_menu(app: &tauri::AppHandle) -> tauri::Result<()> {
    let item = Submenu::new(app, "Licenses", true)?;
    for name in get_license_catalog() {
        item.append(&MenuItem::with_id(
            app,
            name,
            notice_title(name),
            true,
            None::<&str>,
        )?)?;
    }
    app.set_menu(platform_menu(app, &item)?)?;
    app.on_menu_event(|app, event| {
        #[cfg(target_os = "macos")]
        if event.id().as_ref() == QUIT_MENU_ID {
            if let Err(error) = crate::exit_app(app) {
                crate::utils::logger::error(&error);
            }
            return;
        }
        if let Err(error) = handle_menu_action(app, event.id().as_ref(), true) {
            crate::utils::logger::error(&format!("Cannot open licenses: {error}"));
        }
    });
    Ok(())
}

fn is_license_menu(id: &str) -> bool {
    get_license_catalog().contains(&id)
}

fn handle_menu_action(app: &tauri::AppHandle, id: &str, activate: bool) -> tauri::Result<()> {
    if is_license_menu(id) {
        open_window(app, id, activate)?;
    }
    Ok(())
}

fn open_window(app: &tauri::AppHandle, name: &str, activate: bool) -> tauri::Result<()> {
    if let Some(window) = app.get_webview_window(WINDOW_LABEL) {
        let mut url = window.url()?;
        url.query_pairs_mut()
            .clear()
            .append_pair("view", "licenses")
            .append_pair("document", name);
        window.navigate(url)?;
        window.set_title(notice_title(name))?;
        window.show()?;
        if activate {
            window.set_focus()?;
        }
        return Ok(());
    }
    let builder = WebviewWindowBuilder::new(
        app,
        WINDOW_LABEL,
        WebviewUrl::App(format!("index.html?view=licenses&document={name}").into()),
    )
    .title(notice_title(name))
    .inner_size(900.0, 700.0)
    .min_inner_size(620.0, 420.0)
    .resizable(true)
    .always_on_top(false)
    .focused(activate);
    #[cfg(feature = "gui-test")]
    let builder = {
        let serial = crate::device_core::gui_test_serial()
            .map_err(|error| tauri::Error::Io(std::io::Error::other(error)))?;
        let port = std::env::var("TAURI_WEBDRIVER_PORT")
            .ok()
            .and_then(|value| value.parse::<u16>().ok())
            .expect("validated GUI test port");
        let metadata =
            serde_json::json!({ "schemaVersion": 1, "serial": serial, "webdriverPort": port });
        builder.initialization_script(format!("Object.defineProperty(window, \"__VOBOOST_GUI_TEST__\", {{value: Object.freeze({metadata}), writable: false, configurable: false}});"))
            .background_throttling(tauri::utils::config::BackgroundThrottlingPolicy::Disabled)
    };
    builder.build()?;
    Ok(())
}

#[cfg(feature = "gui-test")]
#[tauri::command]
pub(crate) async fn gui_test_open_licenses(
    app: tauri::AppHandle,
    name: Option<String>,
) -> Result<serde_json::Value, String> {
    crate::device_core::gui_test_serial()?;
    let name = name.as_deref().unwrap_or("LICENSE");
    expected_digest(name)?;
    let existed = app.get_webview_window(WINDOW_LABEL).is_some();
    handle_menu_action(&app, name, false).map_err(|error| error.to_string())?;
    Ok(serde_json::json!({
        "menuId": name,
        "menuTitle": "Licenses",
        "windowLabel": WINDOW_LABEL,
        "windowExisted": existed,
        "activationRequested": false,
        "alwaysOnTopRequested": false,
        "catalog": get_license_catalog(),
    }))
}

fn adb_notice() -> Option<&'static (&'static str, &'static str)> {
    #[cfg(target_os = "macos")]
    {
        None
    }
    #[cfg(not(target_os = "macos"))]
    {
        Some(&ADB_NOTICE)
    }
}

pub(crate) fn get_license_catalog() -> Vec<&'static str> {
    notices()
        .iter()
        .chain(adb_notice())
        .map(|(name, _)| *name)
        .filter(|name| *name != "LICENSE.ru.md")
        .collect()
}

fn expected_digest(name: &str) -> Result<&'static str, String> {
    notices()
        .iter()
        .chain(adb_notice())
        .find(|(entry, _)| *entry == name && *entry != "LICENSE.ru.md")
        .map(|(_, digest)| *digest)
        .ok_or_else(|| "unknown packaged license document".to_string())
}

fn read_notice(mut input: impl Read, expected: &str) -> Result<String, String> {
    let mut bytes = Vec::new();
    (&mut input)
        .take(MAX_NOTICE_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "cannot read packaged license document")?;
    if bytes.is_empty()
        || bytes.len() as u64 > MAX_NOTICE_BYTES
        || hex::encode(Sha256::digest(&bytes)) != expected
    {
        return Err("packaged license document identity differs".into());
    }
    String::from_utf8(bytes).map_err(|_| "packaged license document is not UTF-8".into())
}

#[tauri::command]
pub(crate) fn read_license_document(
    _app: tauri::AppHandle,
    name: String,
) -> Result<String, String> {
    let expected = expected_digest(&name)?;
    #[cfg(target_os = "windows")]
    let input = std::io::Cursor::new(
        product_core::ExecutableArtifactSource::open_current()?.read_readable_license(&name)?,
    );
    #[cfg(not(target_os = "windows"))]
    let input = {
        let path = _app
            .path()
            .resource_dir()
            .map_err(|_| "license resources are unavailable")?
            .join(&name);
        let metadata =
            std::fs::symlink_metadata(&path).map_err(|_| "packaged license document is missing")?;
        if !metadata.is_file()
            || metadata.file_type().is_symlink()
            || metadata.len() > MAX_NOTICE_BYTES
        {
            return Err("packaged license document must be a bounded regular file".into());
        }
        let mut options = std::fs::OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
        }
        options
            .open(path)
            .map_err(|_| "packaged license document is unavailable")?
    };
    read_notice(input, expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_is_the_packaged_notice_inventory_and_rejects_paths() {
        assert_eq!(
            get_license_catalog(),
            notices()
                .iter()
                .map(|(name, _)| *name)
                .filter(|name| *name != "LICENSE.ru.md")
                .chain(adb_notice().map(|(name, _)| *name))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            get_license_catalog().len(),
            notices().len() - 1 + usize::from(adb_notice().is_some())
        );
        if let Some((name, _)) = adb_notice() {
            let adb = std::fs::read(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("resources/adb/ADB-LICENSE.txt"),
            )
            .unwrap();
            assert_eq!(
                read_notice(&adb[..], expected_digest(name).unwrap())
                    .unwrap()
                    .as_bytes(),
                adb.as_slice()
            );
        }
        assert_eq!(get_license_catalog().len(), 12);
        for name in get_license_catalog() {
            assert!(is_license_menu(name));
            assert_ne!(notice_title(name), name);
        }
        for id in [
            "",
            "licenses",
            "about",
            "quit",
            "licenses/../install",
            "LICENSE.ru.md",
        ] {
            assert!(!is_license_menu(id));
        }
        for name in ["../LICENSE", "/etc/passwd", "LICENSE\0"] {
            assert!(expected_digest(name).is_err());
        }
    }

    #[test]
    fn notice_reader_returns_exact_text_and_rejects_corruption_and_oversize() {
        let bytes = b"Copyright Example\n\nFull terms\n";
        let digest = hex::encode(Sha256::digest(bytes));
        assert_eq!(read_notice(&bytes[..], &digest).unwrap().as_bytes(), bytes);
        assert!(read_notice(&b"changed"[..], &digest).is_err());
        assert!(read_notice(std::io::repeat(b'x').take(MAX_NOTICE_BYTES + 1), &digest).is_err());
        let invalid = [0xff];
        assert!(read_notice(&invalid[..], &hex::encode(Sha256::digest(invalid))).is_err());
    }
}
