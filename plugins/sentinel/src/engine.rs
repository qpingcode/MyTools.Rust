//! The loaded guards and their records, shared by the scheduler and the launcher's requests.
//! Scripts run outside the lock: [`Engine::begin`] hands out a [`Job`] and marks the guard as
//! running, and [`Engine::finish`] stores what it found.
use crate::{
    guard::Definition,
    runner::Run,
    store::{self, Paths, Record},
};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard},
    time::SystemTime,
};

pub type Shared = Arc<Mutex<Engine>>;

pub fn lock(shared: &Shared) -> MutexGuard<'_, Engine> {
    shared
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

pub const SUFFIX: &str = ".guard.ps1";

pub struct Guard {
    pub file: PathBuf,
    pub modified: Option<SystemTime>,
    pub definition: Result<Definition, String>,
    /// When the next scheduled check is due; `None` once a guard without an interval ran.
    pub due: Option<u64>,
    pub running: bool,
}

impl Guard {
    /// The id, or for a script that failed to load, its file name (which cannot be an id).
    pub fn key(&self) -> String {
        match &self.definition {
            Ok(definition) => definition.id.clone(),
            Err(_) => file_name(&self.file),
        }
    }
}

pub struct Job {
    pub key: String,
    pub file: PathBuf,
    pub definition: Definition,
    pub record: Record,
    pub runner: Arc<dyn Run>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refused {
    Missing,
    Busy,
    Invalid,
}

pub struct Engine {
    pub paths: Paths,
    pub runner: Arc<dyn Run>,
    pub guards: Vec<Guard>,
    pub records: BTreeMap<String, Record>,
}

impl Engine {
    pub fn new(paths: Paths, runner: Arc<dyn Run>) -> Self {
        let records = store::load_records(&paths.state);
        Self {
            paths,
            runner,
            guards: Vec::new(),
            records,
        }
    }

    pub fn find(&self, key: &str) -> Option<&Guard> {
        self.guards.iter().find(|guard| guard.key() == key)
    }

    pub fn record(&self, key: &str) -> Record {
        self.records.get(key).cloned().unwrap_or_default()
    }

    /// Scanned files that are new or changed since they were loaded.
    pub fn stale(
        &self,
        scanned: &[(PathBuf, Option<SystemTime>)],
    ) -> Vec<(PathBuf, Option<SystemTime>)> {
        scanned
            .iter()
            .filter(|(file, modified)| {
                !self
                    .guards
                    .iter()
                    .any(|guard| &guard.file == file && &guard.modified == modified)
            })
            .cloned()
            .collect()
    }

    pub fn remove_missing(&mut self, scanned: &[(PathBuf, Option<SystemTime>)]) {
        self.guards
            .retain(|guard| scanned.iter().any(|(file, _)| file == &guard.file));
    }

    /// Adds or replaces the guard of a file; it is checked at once. A second file with an id
    /// already in use is rejected, so each id names one script.
    pub fn install(
        &mut self,
        file: PathBuf,
        modified: Option<SystemTime>,
        definition: Result<Definition, String>,
        duplicate: impl Fn(&str) -> String,
        now: u64,
    ) {
        let taken = |id: &str| {
            self.guards.iter().any(|guard| {
                guard.file != file && guard.definition.as_ref().is_ok_and(|other| other.id == id)
            })
        };
        let definition = match definition {
            Ok(definition) if taken(&definition.id) => Err(duplicate(&definition.id)),
            other => other,
        };
        let running = self
            .guards
            .iter()
            .any(|guard| guard.file == file && guard.running);
        self.guards.retain(|guard| guard.file != file);
        self.guards.push(Guard {
            file,
            modified,
            definition,
            due: Some(now),
            running,
        });
        self.guards.sort_by(|a, b| a.file.cmp(&b.file));
    }

    /// Up to `limit` running guards in all: the keys of due guards, now marked as running.
    pub fn take_due(&mut self, now: u64, limit: usize) -> Vec<String> {
        let mut free =
            limit.saturating_sub(self.guards.iter().filter(|guard| guard.running).count());
        let mut keys = Vec::new();
        for guard in &mut self.guards {
            if free == 0 {
                break;
            }
            let key = guard.key();
            let paused = self.records.get(&key).is_some_and(|record| record.paused);
            if guard.running
                || paused
                || guard.definition.is_err()
                || guard.due.is_none_or(|due| due > now)
            {
                continue;
            }
            guard.running = true;
            free -= 1;
            keys.push(key);
        }
        keys
    }

    /// Hands out a job; `already_running` is true when the scheduler marked it already.
    pub fn begin(&mut self, key: &str, already_running: bool) -> Result<Job, Refused> {
        let record = self.record(key);
        let runner = self.runner.clone();
        let guard = self
            .guards
            .iter_mut()
            .find(|guard| guard.key() == key)
            .ok_or(Refused::Missing)?;
        let Ok(definition) = guard.definition.clone() else {
            return Err(Refused::Invalid);
        };
        if guard.running && !already_running {
            return Err(Refused::Busy);
        }
        guard.running = true;
        Ok(Job {
            key: key.into(),
            file: guard.file.clone(),
            definition,
            record,
            runner,
        })
    }

    pub fn finish(&mut self, key: &str, record: Record, now: u64) {
        if let Some(guard) = self.guards.iter_mut().find(|guard| guard.key() == key) {
            guard.running = false;
            guard.due = guard
                .definition
                .as_ref()
                .ok()
                .and_then(|definition| definition.interval)
                .map(|interval| now + interval);
        }
        self.records.insert(key.into(), record);
        self.save();
    }

    /// Clears a scheduled run that could not start, e.g. its script became invalid.
    pub fn release(&mut self, key: &str) {
        if let Some(guard) = self.guards.iter_mut().find(|guard| guard.key() == key) {
            guard.running = false;
        }
    }

    pub fn set_paused(&mut self, key: &str, paused: bool, now: u64) {
        self.records.entry(key.into()).or_default().paused = paused;
        if !paused && let Some(guard) = self.guards.iter_mut().find(|guard| guard.key() == key) {
            guard.due = Some(now);
        }
        self.save();
    }

    fn save(&self) {
        if let Err(error) = store::save_records(&self.paths.state, &self.records) {
            mytools_plugin_api::log::warn("sentinel.state.save_failed", error.to_string());
        }
    }
}

/// The guard scripts in `directory`, sorted, with their modification times.
pub fn scan(directory: &Path) -> Vec<(PathBuf, Option<SystemTime>)> {
    let Ok(entries) = fs::read_dir(directory) else {
        return Vec::new();
    };
    let mut files: Vec<_> = entries
        .flatten()
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
        .filter(|entry| {
            file_name(&entry.path())
                .to_ascii_lowercase()
                .ends_with(SUFFIX)
        })
        .map(|entry| {
            (
                entry.path(),
                entry.metadata().and_then(|meta| meta.modified()).ok(),
            )
        })
        .collect();
    files.sort();
    files
}

pub fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        guard::Mode,
        runner::{Action, Failure, Reply},
    };

    struct Never;
    impl Run for Never {
        fn run(&self, _: &Path, _: Action, _: u64) -> Result<Reply, Failure> {
            Err(Failure::NoPowerShell)
        }
    }

    fn engine() -> Engine {
        let root =
            std::env::temp_dir().join(format!("mytools-sentinel-engine-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        Engine::new(Paths::new(root), Arc::new(Never))
    }

    fn definition(id: &str, interval: Option<u64>) -> Result<Definition, String> {
        Ok(Definition {
            id: id.into(),
            name: id.into(),
            interval,
            mode: Mode::Auto,
            cooldown: 600,
            timeout: 5,
            has_fix: true,
        })
    }

    fn install(engine: &mut Engine, file: &str, definition: Result<Definition, String>) {
        engine.install(file.into(), None, definition, |id| format!("dup {id}"), 100);
    }

    #[test]
    fn a_second_file_cannot_take_an_id_in_use() {
        let mut engine = engine();
        install(&mut engine, "a.guard.ps1", definition("proxy", None));
        install(&mut engine, "b.guard.ps1", definition("proxy", None));
        assert_eq!(engine.guards[1].definition, Err("dup proxy".into()));
        assert_eq!(engine.guards[1].key(), "b.guard.ps1");
        // Reloading the first file keeps its id.
        install(&mut engine, "a.guard.ps1", definition("proxy", Some(60)));
        assert!(engine.guards[0].definition.is_ok());
    }

    #[test]
    fn schedules_up_to_the_limit_and_skips_paused_running_and_invalid_guards() {
        let mut engine = engine();
        install(&mut engine, "a.guard.ps1", definition("a", Some(60)));
        install(&mut engine, "b.guard.ps1", definition("b", None));
        install(&mut engine, "c.guard.ps1", definition("c", None));
        install(&mut engine, "d.guard.ps1", Err("broken".into()));
        engine.records.entry("c".into()).or_default().paused = true;
        assert_eq!(engine.take_due(100, 1), vec!["a"]);
        assert_eq!(
            engine.take_due(100, 1),
            Vec::<String>::new(),
            "a is still running"
        );
        assert_eq!(engine.take_due(100, 3), vec!["b"]);
        assert_eq!(engine.begin("b", false).err(), Some(Refused::Busy));
        assert_eq!(
            engine.begin("d.guard.ps1", false).err(),
            Some(Refused::Invalid)
        );

        engine
            .guards
            .iter_mut()
            .for_each(|guard| guard.running = false);
        engine.guards[0].running = true;
        engine.finish("a", Record::default(), 200);
        engine.guards[1].running = true;
        engine.finish("b", Record::default(), 200);
        assert_eq!(engine.guards[0].due, Some(260), "every interval");
        assert_eq!(engine.guards[1].due, None, "only at start");
        assert!(engine.take_due(259, 3).is_empty());
        assert_eq!(engine.take_due(260, 3), vec!["a"]);
    }
}
