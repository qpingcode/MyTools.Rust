//! One run of a guard: check, then (by policy, or because the user asked) fix and check
//! again to confirm. The result goes to the record and the history.
use crate::{
    engine::{self, Job, Refused, Shared},
    policy::{self, Health, Next},
    runner::{Action, Failure, Reply, Run},
    store::{self, Entry, Note, Record, Status},
};
use mytools_plugin_api::{i18n::Catalog, log};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    /// A check, fixed as the guard's mode and cooldown allow.
    Check,
    /// The user's fix, whatever the mode and cooldown.
    Fix,
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs())
        .unwrap_or_default()
}

/// Runs a guard to the end; `scheduled` jobs were marked as running by the scheduler.
pub fn run(
    shared: &Shared,
    key: &str,
    request: Request,
    scheduled: bool,
    catalog: &Catalog,
) -> Result<Record, Refused> {
    let begun = engine::lock(shared).begin(key, scheduled);
    let job = match begun {
        Ok(job) => job,
        Err(refused) => {
            if scheduled {
                engine::lock(shared).release(key);
            }
            return Err(refused);
        }
    };
    let (record, entries) = execute(&job, request, catalog, now);
    report(&job, &record, &entries);
    let history = engine::lock(shared).paths.history.clone();
    if let Err(error) = store::append_history(&history, &entries) {
        log::warn("sentinel.history.write_failed", error.to_string());
    }
    engine::lock(shared).finish(key, record.clone(), now());
    Ok(record)
}

pub fn execute(
    job: &Job,
    request: Request,
    catalog: &Catalog,
    now: impl Fn() -> u64,
) -> (Record, Vec<Entry>) {
    let mut record = Record {
        note: None,
        ..job.record.clone()
    };
    let mut entries = Vec::new();
    let definition = &job.definition;
    let next = match request {
        Request::Fix => Next::Fix,
        Request::Check => {
            let health = check(job, catalog);
            apply(&mut record, &mut entries, &job.key, &health, now());
            policy::after_check(
                definition.mode,
                definition.has_fix,
                &health,
                record.fixed_at,
                definition.cooldown,
                now(),
            )
        }
    };
    match next {
        Next::Done => {}
        Next::Confirm => record.note = Some(Note::Confirm),
        Next::Cooldown { until } => record.note = Some(Note::Cooldown { until }),
        Next::Fix => fix_and_confirm(job, catalog, &now, &mut record, &mut entries),
    }
    (record, entries)
}

fn fix_and_confirm(
    job: &Job,
    catalog: &Catalog,
    now: &impl Fn() -> u64,
    record: &mut Record,
    entries: &mut Vec<Entry>,
) {
    let error = match call(job, Action::Fix) {
        Ok(Reply::Fixed) => None,
        Ok(Reply::Error { message }) => Some(message),
        Ok(_) => Some(failure_text(&Failure::NoResult(String::new()), catalog)),
        Err(failure) => Some(failure_text(&failure, catalog)),
    };
    record.fixed_at = Some(now());
    entries.push(Entry::Fix {
        time: now(),
        guard: job.key.clone(),
        error: error.clone(),
    });
    let health = check(job, catalog);
    apply(record, entries, &job.key, &health, now());
    record.note = Some(match (error, &health) {
        (Some(message), _) => Note::FixFailed { message },
        (None, Health::Healthy) => Note::Fixed,
        (None, _) => Note::NotFixed,
    });
}

fn check(job: &Job, catalog: &Catalog) -> Health {
    match call(job, Action::Check) {
        Ok(Reply::Healthy) => Health::Healthy,
        Ok(Reply::Unhealthy { reason }) => Health::Unhealthy(reason),
        Ok(Reply::Error { message }) => Health::Unknown(message),
        Ok(_) => Health::Unknown(failure_text(&Failure::NoResult(String::new()), catalog)),
        Err(failure) => Health::Unknown(failure_text(&failure, catalog)),
    }
}

fn call(job: &Job, action: Action) -> Result<Reply, Failure> {
    job.runner.run(&job.file, action, job.definition.timeout)
}

fn apply(record: &mut Record, entries: &mut Vec<Entry>, key: &str, health: &Health, now: u64) {
    let (status, reason) = match health {
        Health::Healthy => (Status::Healthy, String::new()),
        Health::Unhealthy(reason) => (Status::Unhealthy, reason.clone()),
        Health::Unknown(reason) => (Status::Unknown, reason.clone()),
    };
    record.status = status;
    record.reason = reason.clone();
    record.checked_at = Some(now);
    entries.push(Entry::Check {
        time: now,
        guard: key.into(),
        status,
        reason,
    });
}

pub fn failure_text(failure: &Failure, catalog: &Catalog) -> String {
    match failure {
        Failure::NoPowerShell => catalog.get("failure.powershell").into(),
        Failure::Start(error) => catalog.format("failure.start", &[("error", error)]),
        Failure::Timeout(seconds) => {
            catalog.format("failure.timeout", &[("seconds", &seconds.to_string())])
        }
        Failure::NoResult(detail) => catalog.format("failure.result", &[("detail", detail)]),
    }
}

/// Logs problems and fixes; healthy checks only go to the history.
fn report(job: &Job, record: &Record, entries: &[Entry]) {
    for entry in entries {
        if let Entry::Fix { error, .. } = entry {
            match error {
                None => log::info("sentinel.fix", format!("{}: fix ran", job.key)),
                Some(error) => log::warn("sentinel.fix.failed", format!("{}: {error}", job.key)),
            }
        }
    }
    if record.status != job.record.status {
        let message = format!("{}: {:?} {}", job.key, record.status, record.reason);
        match record.status {
            Status::Unknown => log::warn("sentinel.check.failed", message),
            Status::Unhealthy => log::warn("sentinel.check.unhealthy", message),
            _ => log::info("sentinel.check.changed", message),
        }
    }
}

/// Reads the guard's description; the text says why when it cannot be used.
pub fn describe(
    runner: &dyn Run,
    file: &Path,
    catalog: &Catalog,
) -> Result<crate::guard::Definition, String> {
    let reply = runner
        .run(file, Action::Describe, crate::guard::DEFAULT_TIMEOUT)
        .map_err(|failure| failure_text(&failure, catalog))?;
    match reply {
        Reply::Described(described) => validate(described, catalog),
        Reply::Error { message } => Err(message),
        _ => Err(failure_text(&Failure::NoResult(String::new()), catalog)),
    }
}

fn validate(
    described: crate::guard::Described,
    catalog: &Catalog,
) -> Result<crate::guard::Definition, String> {
    crate::guard::validate(described).map_err(|problem| {
        catalog.format(
            problem.key,
            &[("field", problem.field), ("value", &problem.value)],
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::{Definition, Mode};
    use std::sync::{Arc, Mutex};

    /// Answers checks from a script of replies and records what was asked.
    struct Scripted {
        checks: Mutex<Vec<Reply>>,
        fix: Mutex<Option<Reply>>,
        calls: Mutex<Vec<Action>>,
    }

    impl Run for Scripted {
        fn run(&self, _: &Path, action: Action, _: u64) -> Result<Reply, Failure> {
            self.calls.lock().unwrap().push(action);
            match action {
                Action::Check => Ok(self.checks.lock().unwrap().remove(0)),
                Action::Fix => self.fix.lock().unwrap().take().ok_or(Failure::Timeout(5)),
                Action::Describe => Err(Failure::NoPowerShell),
            }
        }
    }

    fn job(
        mode: Mode,
        record: Record,
        checks: Vec<Reply>,
        fix: Option<Reply>,
    ) -> (Job, Arc<Scripted>) {
        let runner = Arc::new(Scripted {
            checks: Mutex::new(checks),
            fix: Mutex::new(fix),
            calls: Mutex::new(Vec::new()),
        });
        let job = Job {
            key: "proxy".into(),
            file: "proxy.guard.ps1".into(),
            definition: Definition {
                id: "proxy".into(),
                name: "Proxy".into(),
                interval: Some(300),
                mode,
                cooldown: 600,
                timeout: 5,
                has_fix: true,
            },
            record,
            runner: runner.clone(),
        };
        (job, runner)
    }

    fn catalog() -> Catalog {
        Catalog::from_json(r#"{"failure.timeout":"timed out after {seconds}s"}"#, "{}").unwrap()
    }

    fn unhealthy() -> Reply {
        Reply::Unhealthy {
            reason: "PAC empty".into(),
        }
    }

    #[test]
    fn auto_fixes_and_confirms_with_a_second_check() {
        let (job, runner) = job(
            Mode::Auto,
            Record::default(),
            vec![unhealthy(), Reply::Healthy],
            Some(Reply::Fixed),
        );
        let (record, entries) = execute(&job, Request::Check, &catalog(), || 1000);
        assert_eq!(
            *runner.calls.lock().unwrap(),
            [Action::Check, Action::Fix, Action::Check]
        );
        assert_eq!(record.status, Status::Healthy);
        assert_eq!(record.note, Some(Note::Fixed));
        assert_eq!(record.fixed_at, Some(1000));
        assert_eq!(entries.len(), 3);
    }

    #[test]
    fn a_fix_that_does_not_help_or_fails_is_reported() {
        let (job1, _) = job(
            Mode::Auto,
            Record::default(),
            vec![unhealthy(), unhealthy()],
            Some(Reply::Fixed),
        );
        let (record, _) = execute(&job1, Request::Check, &catalog(), || 1000);
        assert_eq!(
            (record.status, record.note),
            (Status::Unhealthy, Some(Note::NotFixed))
        );

        let (job2, _) = job(
            Mode::Auto,
            Record::default(),
            vec![unhealthy(), unhealthy()],
            None,
        );
        let (record, _) = execute(&job2, Request::Check, &catalog(), || 1000);
        assert_eq!(
            record.note,
            Some(Note::FixFailed {
                message: "timed out after 5s".into()
            })
        );
        assert_eq!(
            record.fixed_at,
            Some(1000),
            "a failed attempt also starts the cooldown"
        );
    }

    #[test]
    fn cooldown_and_confirm_leave_the_problem_for_later() {
        let recent = Record {
            fixed_at: Some(900),
            ..Default::default()
        };
        let (job1, runner) = job(Mode::Auto, recent, vec![unhealthy()], Some(Reply::Fixed));
        let (record, _) = execute(&job1, Request::Check, &catalog(), || 1000);
        assert_eq!(record.note, Some(Note::Cooldown { until: 1500 }));
        assert_eq!(*runner.calls.lock().unwrap(), [Action::Check]);

        let (job2, _) = job(
            Mode::Confirm,
            Record::default(),
            vec![unhealthy()],
            Some(Reply::Fixed),
        );
        let (record, _) = execute(&job2, Request::Check, &catalog(), || 1000);
        assert_eq!(record.note, Some(Note::Confirm));
    }

    #[test]
    fn a_manual_fix_ignores_mode_and_cooldown() {
        let recent = Record {
            fixed_at: Some(900),
            paused: true,
            ..Default::default()
        };
        let (job, runner) = job(
            Mode::Watch,
            recent,
            vec![Reply::Healthy],
            Some(Reply::Fixed),
        );
        let (record, _) = execute(&job, Request::Fix, &catalog(), || 1000);
        assert_eq!(*runner.calls.lock().unwrap(), [Action::Fix, Action::Check]);
        assert_eq!(record.note, Some(Note::Fixed));
        assert!(record.paused, "a run keeps the pause");
    }

    #[test]
    fn a_failed_check_is_unknown_and_not_fixed() {
        let error = Reply::Error {
            message: "access denied".into(),
        };
        let (job, runner) = job(
            Mode::Auto,
            Record::default(),
            vec![error],
            Some(Reply::Fixed),
        );
        let (record, _) = execute(&job, Request::Check, &catalog(), || 1000);
        assert_eq!(
            (record.status, record.reason.as_str()),
            (Status::Unknown, "access denied")
        );
        assert_eq!(*runner.calls.lock().unwrap(), [Action::Check]);
    }
}
