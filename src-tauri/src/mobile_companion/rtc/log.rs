use serde::{Deserialize, Serialize};
use std::{collections::VecDeque, path::PathBuf};

const ENTRIES: usize = 100;

/// What the person sees about past connections: when, which phone, which path, and the result.
/// Never secrets, project content or command output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct LogEntry {
    pub at: u64,
    pub device: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub result: String,
}

pub struct ConnectionLog {
    entries: VecDeque<LogEntry>,
    file: Option<PathBuf>,
}

impl ConnectionLog {
    pub fn load(file: Option<PathBuf>) -> Self {
        let entries = file
            .as_ref()
            .and_then(|file| std::fs::read(file).ok())
            .and_then(|bytes| serde_json::from_slice::<VecDeque<LogEntry>>(&bytes).ok())
            .map(|mut entries| {
                while entries.len() > ENTRIES {
                    entries.pop_front();
                }
                entries
            })
            .unwrap_or_default();
        Self { entries, file }
    }

    pub fn push(&mut self, device: &str, path: Option<&str>, result: &str) {
        if self.entries.len() >= ENTRIES {
            self.entries.pop_front();
        }
        self.entries.push_back(LogEntry {
            at: crate::repository::timestamp(),
            device: device.chars().take(40).collect(),
            path: path.map(str::to_owned),
            result: result.to_owned(),
        });
        let Some(file) = &self.file else {
            return;
        };
        let saved = file
            .parent()
            .map_or(Ok(()), crate::orchestration::private_dir)
            .and_then(|()| serde_json::to_vec(&self.entries).map_err(|error| error.to_string()))
            .and_then(|bytes| crate::orchestration::atomic_write(file, &bytes));
        if let Err(error) = saved {
            tracing::warn!(%error, "mobile connection log");
        }
    }

    /// Newest first.
    pub fn entries(&self) -> Vec<LogEntry> {
        self.entries.iter().rev().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_latest_entries_across_restarts() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("connections.json");
        let mut log = ConnectionLog::load(Some(file.clone()));
        for index in 0..ENTRIES + 5 {
            log.push(&format!("phone {index}"), Some("direct"), "연결됨");
        }
        let restored = ConnectionLog::load(Some(file));
        let entries = restored.entries();
        assert_eq!(entries.len(), ENTRIES);
        assert_eq!(entries[0].device, format!("phone {}", ENTRIES + 4));
    }
}
