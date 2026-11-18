//! Installer-owned canonical runtime records, shared by desktop and standalone CLI.
use serde::Serialize;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

static SEQUENCE: AtomicU64 = AtomicU64::new(0);
static PRODUCER: Mutex<()> = Mutex::new(());
#[cfg(all(feature = "cli", target_os = "linux"))]
static CLI_SESSION: Mutex<std::collections::VecDeque<Record>> =
    Mutex::new(std::collections::VecDeque::new());

#[cfg(all(feature = "cli", target_os = "linux"))]
pub fn session() -> serde_json::Value {
    let records = CLI_SESSION
        .lock()
        .unwrap_or_else(|error| error.into_inner());
    serde_json::to_value(&*records).expect("canonical installer records serialize")
}

pub fn producer_guard() -> MutexGuard<'static, ()> {
    PRODUCER
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Debug, Clone, Serialize)]
pub struct Source {
    pub kind: &'static str,
    pub id: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    pub schema_version: u8,
    pub sequence: u64,
    pub timestamp: String,
    pub source: Source,
    pub level: String,
    pub component: &'static str,
    pub message: String,
    pub fields: HashMap<String, String>,
}

pub fn record(level: &str, message: &str) -> Record {
    let mut fields = HashMap::new();
    let level = match level.to_ascii_lowercase().as_str() {
        "error" => "error",
        "debug" => "debug",
        "info" => "info",
        "success" => {
            fields.insert("outcome".into(), "success".into());
            "info"
        }
        _ => {
            fields.insert("invalidLevel".into(), level.into());
            "error"
        }
    };
    Record {
        schema_version: 1,
        sequence: SEQUENCE.fetch_add(1, Ordering::Relaxed) + 1,
        timestamp: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
        source: Source {
            kind: "installer",
            id: if cfg!(feature = "desktop") {
                "desktop"
            } else {
                "cli"
            },
        },
        level: level.into(),
        component: "installer",
        message: message.into(),
        fields,
    }
}

pub fn rank(level: &str) -> u8 {
    match level.to_ascii_lowercase().as_str() {
        "debug" => 0,
        "error" => 2,
        _ => 1,
    }
}

pub fn threshold() -> u8 {
    rank(&std::env::var("VOBOOST_LOG").unwrap_or_else(|_| "info".into()))
}

pub fn echo(value: &Record) {
    if rank(&value.level) >= threshold() {
        // stderr keeps every protocol/content stdout channel free of log records.
        let _ = write_record(&mut std::io::stderr().lock(), value);
    }
}

fn write_record(writer: &mut impl std::io::Write, value: &Record) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(value).map_err(std::io::Error::other)?;
    line.push(b'\n');
    writer.write_all(&line)
}

#[allow(dead_code)] // Used by the standalone CLI entrypoint, not the desktop library.
pub fn emit(level: &str, message: &str) {
    let _guard = producer_guard();
    let value = record(level, message);
    #[cfg(all(feature = "cli", target_os = "linux"))]
    {
        let mut records = CLI_SESSION
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if records.len() == 256 {
            records.pop_front();
        }
        let mut retained = value.clone();
        retained.message = retained.message.chars().take(4096).collect();
        records.push_back(retained);
    }
    echo(&value);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn canonical_records_preserve_content_and_have_only_three_levels() {
        let first = record("SUCCESS", "finished\nnext");
        let next = record("ERROR", "real failure");
        assert_eq!(first.level, "info");
        assert_eq!(first.fields["outcome"], "success");
        assert_eq!(next.level, "error");
        assert!(next.sequence > first.sequence);
        assert!(first.timestamp.ends_with('Z'));
        let line = serde_json::to_string(&first).unwrap();
        assert!(!line.contains('\n'));
        let parsed: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(parsed["schemaVersion"], 1);
        assert_eq!(parsed["source"]["kind"], "installer");
        assert_eq!(parsed["message"], "finished\nnext");
        assert_eq!(record("WARN", "unclassified warning").level, "error");
        assert_eq!(
            record("TYPO", "unclassified record").fields["invalidLevel"],
            "TYPO"
        );
    }

    #[test]
    fn failed_log_sink_does_not_log_recursively_or_panic() {
        struct Failed(usize);
        impl std::io::Write for Failed {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                self.0 += 1;
                Err(std::io::Error::other("fixture sink unavailable"))
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut sink = Failed(0);
        assert!(write_record(&mut sink, &record("error", "actual error")).is_err());
        assert_eq!(sink.0, 1);
    }

    #[test]
    fn parallel_producers_append_in_canonical_sequence_order() {
        let bytes = std::sync::Arc::new(Mutex::new(Vec::new()));
        let threads: Vec<_> = (0..32)
            .map(|index| {
                let bytes = bytes.clone();
                std::thread::spawn(move || {
                    let _producer = producer_guard();
                    let entry = record("debug", &format!("parallel {index}"));
                    std::thread::yield_now();
                    write_record(&mut *bytes.lock().unwrap(), &entry).unwrap();
                })
            })
            .collect();
        for thread in threads {
            thread.join().unwrap();
        }
        let values: Vec<serde_json::Value> =
            serde_json::Deserializer::from_slice(&bytes.lock().unwrap())
                .into_iter()
                .collect::<Result<_, _>>()
                .unwrap();
        assert_eq!(values.len(), 32);
        assert!(values
            .windows(2)
            .all(|pair| pair[0]["sequence"].as_u64().unwrap()
                < pair[1]["sequence"].as_u64().unwrap()));
    }
}
