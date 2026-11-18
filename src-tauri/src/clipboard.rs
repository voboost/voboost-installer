use std::sync::Mutex;

use tauri::Manager;

#[derive(Default)]
pub(crate) struct Clipboard(Mutex<Option<arboard::Clipboard>>);

#[tauri::command]
pub(crate) fn copy_text(
    text: String,
    clipboard: tauri::State<'_, Clipboard>,
) -> Result<(), String> {
    let mut clipboard = clipboard.0.lock().map_err(|error| error.to_string())?;
    if clipboard.is_none() {
        *clipboard = Some(arboard::Clipboard::new().map_err(|error| error.to_string())?);
    }
    clipboard
        .as_mut()
        .expect("clipboard initialized")
        .set_text(text)
        .map_err(|error| error.to_string())
}

pub(crate) fn on_event(app: &tauri::AppHandle, event: tauri::RunEvent) {
    if let tauri::RunEvent::Exit = event {
        if let Ok(mut clipboard) = app.state::<Clipboard>().0.lock() {
            clipboard.take();
        }
    }
}
