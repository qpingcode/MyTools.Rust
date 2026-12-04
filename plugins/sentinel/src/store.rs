//! The plugin's files: each guard's latest result and pause (`state.json`) and a log of every
//! check and fix (`history.jsonl`).
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

const HISTORY_LIMIT: u64 = 1024 * 1024;

pub struct Paths {
    pub root: PathBuf,
    pub guards: PathBuf,
    pub runner: PathBuf,
    pub state: PathBuf,
    pub history: PathBuf,
}

impl Paths {
    pub fn new(root: PathBuf) -> Self {
        Self {
            guards: root.join("guards"),
            runner: root.join("runner.ps1"),
            state: root.join("state.json"),
            history: root.join("history.jsonl"),
            root,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Pending,
    Healthy,
    Unhealthy,
    Unknown,
}

/// What happened after the latest check, beyond its result.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum Note {
    /// Fixed, and the check after the fix passed.
    Fixed,
    /// The fix ran, but the check after it still failed.
    NotFixed,
    FixFailed {
        message: String,
    },
    /// `Auto` waits until this time before fixing again.
    Cooldown {
        until: u64,
    },
    /// `Confirm` waits for the user.
    Confirm,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Record {
    #[serde(default)]
    pub status: Status,
    /// Why it is unhealthy, or why the check failed.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<Note>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<u64>,
    /// The latest fix attempt, which starts the cooldown whether or not it worked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixed_at: Option<u64>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub paused: bool,
}

pub fn load_records(path: &Path) -> BTreeMap<String, Record> {
    let Ok(text) = fs::read_to_string(path) else {
        return BTreeMap::new();
    };
    serde_json::from_str(&text).unwrap_or_else(|error| {
        mytools_plugin_api::log::warn("sentinel.state.invalid", error.to_string());
        BTreeMap::new()
    })
}

pub fn save_records(path: &Path, records: &BTreeMap<String, Record>) -> io::Result<()> {
    let temporary = path.with_extension("json.tmp");
    fs::write(&temporary, serde_json::to_vec_pretty(records)?)?;
    fs::rename(temporary, path)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum Entry {
    Check {
        time: u64,
        guard: String,
        status: Status,
        #[serde(default, skip_serializing_if = "String::is_empty")]
        reason: String,
    },
    Fix {
        time: u64,
        guard: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
}

impl Entry {
    pub fn guard(&self) -> &str {
        match self {
            Self::Check { guard, .. } | Self::Fix { guard, .. } => guard,
        }
    }
}

/// Appends entries, first moving a full file to `history.jsonl.1` (replacing the older one).
pub fn append_history(path: &Path, entries: &[Entry]) -> io::Result<()> {
    if fs::metadata(path).is_ok_and(|metadata| metadata.len() > HISTORY_LIMIT) {
        fs::rename(path, path.with_extension("jsonl.1"))?;
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?;
    for entry in entries {
        let mut line = serde_json::to_vec(entry)?;
        line.push(b'\n');
        file.write_all(&line)?;
    }
    Ok(())
}

/// The latest `limit` entries of one guard, newest first.
pub fn recent_history(path: &Path, guard: &str, limit: usize) -> Vec<Entry> {
    let text = fs::read_to_string(path).unwrap_or_default();
    let mut entries: Vec<Entry> = text
        .lines()
        .filter_map(|line| serde_json::from_str::<Entry>(line).ok())
        .filter(|entry| entry.guard() == guard)
        .collect();
    entries.reverse();
    entries.truncate(limit);
    entries
}

#[cfg(test)]
mod tests {
    use super::*;

    fn directory(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("mytools-sentinel-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&directory);
        fs::create_dir_all(&directory).unwrap();
        directory
    }

    #[test]
    fn records_round_trip() {
        let path = directory("records").join("state.json");
        assert!(load_records(&path).is_empty());
        let mut records = BTreeMap::new();
        records.insert(
            "proxy".to_owned(),
            Record {
                status: Status::Unhealthy,
                reason: "PAC 为空".into(),
                note: Some(Note::Cooldown { until: 9 }),
                checked_at: Some(5),
                fixed_at: Some(3),
                paused: true,
            },
        );
        save_records(&path, &records).unwrap();
        assert_eq!(load_records(&path), records);
    }

    #[test]
    fn history_filters_by_guard_and_lists_newest_first() {
        let path = directory("history").join("history.jsonl");
        let check = |time, guard: &str| Entry::Check {
            time,
            guard: guard.into(),
            status: Status::Healthy,
            reason: String::new(),
        };
        append_history(&path, &[check(1, "a"), check(2, "b")]).unwrap();
        append_history(
            &path,
            &[Entry::Fix {
                time: 3,
                guard: "a".into(),
                error: None,
            }],
        )
        .unwrap();
        let recent = recent_history(&path, "a", 10);
        assert_eq!(recent.len(), 2);
        assert!(matches!(recent[0], Entry::Fix { time: 3, .. }));
        assert_eq!(recent_history(&path, "a", 1).len(), 1);
    }
}
