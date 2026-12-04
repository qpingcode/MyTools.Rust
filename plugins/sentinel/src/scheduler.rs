//! The background thread: reloads changed guard scripts and starts the checks that are due,
//! each on its own thread, a few at a time.
use crate::{
    engine::{self, Shared},
    jobs::{self, Request},
};
use mytools_plugin_api::{i18n::Catalog, log};
use std::{
    thread,
    time::{Duration, Instant},
};

const TICK: Duration = Duration::from_secs(1);
const SCAN_EVERY: Duration = Duration::from_secs(5);
const PARALLEL: usize = 3;

pub fn start(shared: Shared, catalog: &'static Catalog) {
    thread::spawn(move || {
        let mut scanned_at: Option<Instant> = None;
        loop {
            if scanned_at.is_none_or(|at| at.elapsed() >= SCAN_EVERY) {
                reload(&shared, catalog);
                scanned_at = Some(Instant::now());
            }
            let due = engine::lock(&shared).take_due(jobs::now(), PARALLEL);
            for key in due {
                let shared = shared.clone();
                thread::spawn(move || {
                    let _ = jobs::run(&shared, &key, Request::Check, true, catalog);
                });
            }
            thread::sleep(TICK);
        }
    });
}

/// Loads new and changed scripts (describing them outside the lock) and drops removed ones.
pub fn reload(shared: &Shared, catalog: &'static Catalog) {
    let (directory, runner) = {
        let engine = engine::lock(shared);
        (engine.paths.guards.clone(), engine.runner.clone())
    };
    let scanned = engine::scan(&directory);
    let stale = {
        let mut engine = engine::lock(shared);
        engine.remove_missing(&scanned);
        engine.stale(&scanned)
    };
    for (file, modified) in stale {
        let definition = jobs::describe(runner.as_ref(), &file, catalog);
        if let Err(error) = &definition {
            log::warn(
                "sentinel.guard.invalid",
                format!("{}: {error}", engine::file_name(&file)),
            );
        }
        engine::lock(shared).install(
            file,
            modified,
            definition,
            |id| catalog.format("invalid.duplicate", &[("id", id)]),
            jobs::now(),
        );
    }
}
