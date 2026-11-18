pub use crate::runtime_log::Record as LogEntry;
use std::sync::{Mutex, OnceLock};

/// Each severity owns this bounded retention budget.
const MAX_LOG_ENTRIES: usize = 2000;

static LOG: OnceLock<Mutex<[Vec<LogEntry>; 3]>> = OnceLock::new();

fn log_entries() -> &'static Mutex<[Vec<LogEntry>; 3]> {
    LOG.get_or_init(|| Mutex::new(std::array::from_fn(|_| Vec::new())))
}

/// Console echo is disabled by default (the GUI owns the log buffer); the
/// headless CLI turns it on once at startup so every logged action is visible
/// in the terminal while the workflow runs.
static CONSOLE_ECHO: OnceLock<bool> = OnceLock::new();
static GUI: OnceLock<tauri::AppHandle> = OnceLock::new();

pub fn connect_gui(app: tauri::AppHandle) {
    let _ = GUI.set(app);
}

/// Enables echoing every logged entry to the console. Idempotent; intended for
/// the headless CLI mode where there is no GUI to read the in-memory buffer.
pub fn enable_console_echo() {
    let _ = CONSOLE_ECHO.set(true);
}

fn console_echo_enabled() -> bool {
    CONSOLE_ECHO.get().copied().unwrap_or(false)
}

/// INFO is the user-facing default. VOBOOST_LOG=debug enables transport detail.
fn echo_level_rank(level: &str) -> u8 {
    crate::runtime_log::rank(level)
}

/// Canonical JSONL goes to stderr; stdout is reserved for protocol/content.
fn echo_to_console(entry: &LogEntry) {
    if !console_echo_enabled() {
        return;
    }
    crate::runtime_log::echo(entry);
}

/// Startup failures must remain visible before CLI/GUI initialization.
pub fn error(message: &str) {
    let _producer = crate::runtime_log::producer_guard();
    let entry = crate::runtime_log::record("ERROR", message);
    if !console_echo_enabled() {
        crate::runtime_log::echo(&entry);
    }
    retain(entry);
}

/// A closed workflow milestone, independent of human-readable diagnostics.
pub(crate) fn milestone(value: crate::progress::Milestone) {
    if let Some(app) = GUI.get() {
        use tauri::Emitter;
        let _ = app.emit(
            "installer-progress",
            serde_json::json!({
                "level": "milestone", "message": value,
            }),
        );
    }
}

pub fn log(level: &str, message: &str) {
    let _producer = crate::runtime_log::producer_guard();
    retain(crate::runtime_log::record(level, message));
}

fn retain(entry: LogEntry) {
    echo_to_console(&entry);
    if let Some(app) = GUI.get() {
        use tauri::Emitter;
        let _ = app.emit("installer-progress", &entry);
    }
    if let Ok(mut log) = log_entries().lock() {
        let bucket = &mut log[echo_level_rank(&entry.level) as usize];
        bucket.push(entry);
        // Each severity owns its budget: debug cannot evict error records.
        if bucket.len() > MAX_LOG_ENTRIES {
            let excess = bucket.len() - MAX_LOG_ENTRIES;
            bucket.drain(0..excess);
        }
    }
}

#[allow(dead_code)]
pub fn get_log() -> Vec<LogEntry> {
    let mut entries: Vec<_> = log_entries()
        .lock()
        .map(|buckets| buckets.iter().flatten().cloned().collect())
        .unwrap_or_default();
    entries.sort_by_key(|entry| entry.sequence);
    entries
}

#[allow(dead_code)]
pub fn clear_log() {
    if let Ok(mut log) = log_entries().lock() {
        for bucket in log.iter_mut() {
            bucket.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    // The logger is a process-wide shared global, so the tests that observe
    // its contents must run serially. This guard mutex is held for the
    // duration of each logger test to prevent parallel races.
    static TEST_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

    fn test_lock() -> &'static Mutex<()> {
        TEST_LOCK.get_or_init(|| Mutex::new(()))
    }

    #[test]
    fn test_log_appends_entry() {
        let _guard = test_lock().lock().unwrap();
        clear_log();
        log("INFO", "first");
        log("ERROR", "second");
        let entries = get_log();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].level, "info");
        assert_eq!(entries[0].message, "first");
        assert_eq!(entries[1].level, "error");
        assert_eq!(entries[1].message, "second");
        clear_log();
    }

    #[test]
    fn test_log_buffer_is_capped() {
        let _guard = test_lock().lock().unwrap();
        clear_log();
        // Push well beyond the cap; the buffer must not grow without bound.
        for i in 0..(MAX_LOG_ENTRIES + 500) {
            log("INFO", &format!("entry {}", i));
        }
        let entries = get_log();
        assert_eq!(
            entries.len(),
            MAX_LOG_ENTRIES,
            "buffer must be capped at MAX_LOG_ENTRIES"
        );
        // The oldest entries are evicted; the first retained entry must be
        // one of the later pushes, not entry 0.
        assert_ne!(entries[0].message, "entry 0");
        // The newest entry is always the last pushed.
        assert_eq!(
            entries.last().unwrap().message,
            format!("entry {}", MAX_LOG_ENTRIES + 499)
        );
        clear_log();
    }

    #[test]
    fn test_log_timestamp_is_populated() {
        let _guard = test_lock().lock().unwrap();
        clear_log();
        log("INFO", "ts check");
        let entries = get_log();
        assert_eq!(entries.len(), 1);
        assert!(entries[0].timestamp.ends_with('Z'));
        assert!(chrono::DateTime::parse_from_rfc3339(&entries[0].timestamp).is_ok());
        clear_log();
    }

    #[test]
    fn test_echo_level_rank_orders_levels() {
        assert_eq!(echo_level_rank("DEBUG"), 0);
        assert_eq!(echo_level_rank("INFO"), 1);
        assert!(echo_level_rank("INFO") < echo_level_rank("ERROR"));
        assert_eq!(echo_level_rank("ERROR"), 2);
    }

    #[test]
    fn debug_flood_cannot_evict_error_or_user_milestones() {
        let _guard = test_lock().lock().unwrap();
        clear_log();
        log("ERROR", "retained failure");
        log("INFO", "retained milestone");
        for _ in 0..(MAX_LOG_ENTRIES + 1) {
            log("DEBUG", "poll detail");
        }
        let entries = get_log();
        assert!(entries.iter().any(|e| e.message == "retained failure"));
        assert!(entries.iter().any(|e| e.message == "retained milestone"));
        assert_eq!(
            entries.iter().filter(|e| e.level == "debug").count(),
            MAX_LOG_ENTRIES
        );
        clear_log();
    }
}
