//! The `sn` list: one row per guard, problems first, then a row to add a guard.
use crate::{
    engine::{Engine, Guard},
    store::{Note, Record, Status},
};
use mytools_plugin_api::{Resource, SearchItem, SearchResponse, i18n::Catalog, matching, text};

pub const NEW_ITEM: &str = "new";

pub fn search(engine: &Engine, query: &str, catalog: &Catalog, now: u64) -> SearchResponse {
    let query = query.trim();
    let mut rows: Vec<(&Guard, Record)> = engine
        .guards
        .iter()
        .map(|guard| (guard, engine.record(&guard.key())))
        .filter(|(guard, _)| query.is_empty() || matching::find(&title(guard), query).is_some())
        .collect();
    rows.sort_by_key(|(guard, record)| (rank(guard, record), title(guard).to_lowercase()));
    let mut items: Vec<SearchItem> = rows
        .into_iter()
        .map(|(guard, record)| row(guard, &record, catalog, now))
        .collect();
    if engine.guards.is_empty() {
        items.push(empty(catalog));
    } else if query.is_empty() {
        items.push(new_row(catalog));
    }
    SearchResponse {
        items,
        ..Default::default()
    }
}

fn title(guard: &Guard) -> String {
    match &guard.definition {
        Ok(definition) => definition.name.clone(),
        Err(_) => crate::engine::file_name(&guard.file),
    }
}

fn rank(guard: &Guard, record: &Record) -> u8 {
    match (&guard.definition, record.status) {
        (Err(_), _) => 0,
        (_, Status::Unhealthy) => 1,
        (_, Status::Unknown) => 2,
        (_, Status::Pending) => 3,
        (_, Status::Healthy) => 4,
    }
}

fn row(guard: &Guard, record: &Record, catalog: &Catalog, now: u64) -> SearchItem {
    let key = guard.key();
    let command = |name: &str| {
        text::command(name, catalog.get(&format!("action.{name}")).into()).with_item(key.clone())
    };
    let (icon, description, mut actions) = match &guard.definition {
        Err(error) => (
            "builtin:x",
            catalog.format("invalid", &[("error", error)]),
            vec![command("edit")],
        ),
        Ok(definition) => {
            let mut actions = vec![command("check")];
            if definition.has_fix {
                actions.push(command("fix"));
            }
            actions.push(command(if record.paused { "resume" } else { "pause" }));
            actions.extend([command("history"), command("edit")]);
            (
                icon(guard, record),
                describe(guard, record, catalog, now),
                actions,
            )
        }
    };
    actions.push(command("folder"));
    SearchItem {
        intent_match: false,
        title: title(guard),
        icon: Some(icon.into()),
        description,
        resource: Resource::PluginItem { id: key },
        actions: Some(actions),
        preview: None,
    }
}

fn icon(guard: &Guard, record: &Record) -> &'static str {
    if guard.running {
        return "builtin:loader-circle";
    }
    if record.paused {
        return "builtin:circle-stop";
    }
    match record.status {
        Status::Pending => "builtin:clock",
        Status::Healthy => "builtin:circle-check",
        Status::Unhealthy => "builtin:triangle-alert",
        Status::Unknown => "builtin:x",
    }
}

fn describe(guard: &Guard, record: &Record, catalog: &Catalog, now: u64) -> String {
    let mut parts = Vec::new();
    if guard.running {
        parts.push(catalog.get("status.running").to_owned());
    } else if record.paused {
        parts.push(catalog.get("status.paused").to_owned());
    }
    match record.status {
        Status::Pending if !guard.running => parts.push(catalog.get("status.pending").into()),
        Status::Pending => {}
        Status::Healthy => parts.push(catalog.get("status.healthy").into()),
        Status::Unhealthy => parts.push(record.reason.clone()),
        Status::Unknown => {
            parts.push(catalog.format("status.unknown", &[("reason", &record.reason)]))
        }
    }
    if let Some(note) = &record.note {
        parts.push(note_text(note, catalog, now));
    }
    if let Some(at) = record.checked_at {
        parts.push(ago(at, now, catalog));
    }
    parts.join(" · ")
}

fn note_text(note: &Note, catalog: &Catalog, now: u64) -> String {
    match note {
        Note::Fixed => catalog.get("note.fixed").into(),
        Note::NotFixed => catalog.get("note.not_fixed").into(),
        Note::FixFailed { message } => catalog.format("note.fix_failed", &[("error", message)]),
        Note::Confirm => catalog.get("note.confirm").into(),
        Note::Cooldown { until } => {
            let minutes = until.saturating_sub(now).div_ceil(60).max(1);
            catalog.format("note.cooldown", &[("minutes", &minutes.to_string())])
        }
    }
}

pub fn ago(then: u64, now: u64, catalog: &Catalog) -> String {
    let seconds = now.saturating_sub(then);
    let (key, value) = match seconds {
        0..60 => return catalog.get("time.now").into(),
        60..3600 => ("time.minutes", seconds / 60),
        3600..86400 => ("time.hours", seconds / 3600),
        _ => ("time.days", seconds / 86400),
    };
    catalog.format(key, &[("count", &value.to_string())])
}

fn new_row(catalog: &Catalog) -> SearchItem {
    SearchItem {
        intent_match: false,
        title: catalog.get("new.title").into(),
        icon: Some("builtin:plus".into()),
        description: catalog.get("new.description").into(),
        resource: Resource::PluginItem {
            id: NEW_ITEM.into(),
        },
        actions: Some(vec![
            text::command("new", catalog.get("action.new").into()),
            text::command("folder", catalog.get("action.folder").into()),
        ]),
        preview: None,
    }
}

fn empty(catalog: &Catalog) -> SearchItem {
    let mut item = new_row(catalog);
    item.title = catalog.get("empty.title").into();
    item.icon = Some("builtin:shield".into());
    item
}

/// Recent checks and fixes of one guard, newest first, for the launcher's result area.
pub fn history(entries: &[crate::store::Entry], catalog: &Catalog) -> String {
    use crate::store::Entry;
    if entries.is_empty() {
        return catalog.get("history.empty").into();
    }
    entries
        .iter()
        .map(|entry| match entry {
            Entry::Check {
                time,
                status,
                reason,
                ..
            } => {
                let state = match status {
                    Status::Healthy => catalog.get("status.healthy").to_owned(),
                    Status::Unknown => catalog.format("status.unknown", &[("reason", reason)]),
                    _ => reason.clone(),
                };
                format!("{}  {}  {state}", clock(*time), symbol(*status))
            }
            Entry::Fix { time, error, .. } => {
                let result = match error {
                    None => catalog.get("history.fix").to_owned(),
                    Some(error) => catalog.format("note.fix_failed", &[("error", error)]),
                };
                format!("{}  🔧  {result}", clock(*time))
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn symbol(status: Status) -> &'static str {
    match status {
        Status::Healthy => "✓",
        Status::Unhealthy => "⚠",
        Status::Unknown => "✗",
        Status::Pending => "·",
    }
}

fn clock(time: u64) -> String {
    chrono::DateTime::from_timestamp(time as i64, 0)
        .map(|time| {
            time.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guard::{Definition, Mode};

    fn catalog() -> Catalog {
        Catalog::from_json(include_str!("../locales/en.json"), "{}").unwrap()
    }

    fn guard(definition: Result<Definition, String>) -> Guard {
        Guard {
            file: "a.guard.ps1".into(),
            modified: None,
            definition,
            due: None,
            running: false,
        }
    }

    fn definition(has_fix: bool) -> Result<Definition, String> {
        Ok(Definition {
            id: "proxy".into(),
            name: "Proxy".into(),
            interval: None,
            mode: Mode::Auto,
            cooldown: 600,
            timeout: 5,
            has_fix,
        })
    }

    fn commands(item: &SearchItem) -> Vec<String> {
        item.actions
            .iter()
            .flatten()
            .map(|action| action.command.clone().unwrap())
            .collect()
    }

    #[test]
    fn rows_offer_check_first_and_fix_only_with_a_fix_block() {
        let catalog = catalog();
        let item = row(&guard(definition(true)), &Record::default(), &catalog, 0);
        assert_eq!(
            commands(&item),
            ["check", "fix", "pause", "history", "edit", "folder"]
        );
        let paused = Record {
            paused: true,
            ..Default::default()
        };
        let item = row(&guard(definition(false)), &paused, &catalog, 0);
        assert_eq!(
            commands(&item),
            ["check", "resume", "history", "edit", "folder"]
        );
        let item = row(&guard(Err("bad".into())), &Record::default(), &catalog, 0);
        assert_eq!(commands(&item), ["edit", "folder"]);
        assert_eq!(item.title, "a.guard.ps1");
    }

    #[test]
    fn descriptions_show_reason_note_and_age() {
        let catalog = catalog();
        let record = Record {
            status: Status::Unhealthy,
            reason: "PAC is empty".into(),
            note: Some(Note::Cooldown { until: 1000 + 290 }),
            checked_at: Some(1000 - 120),
            ..Default::default()
        };
        assert_eq!(
            describe(&guard(definition(true)), &record, &catalog, 1000),
            "PAC is empty · cooling down, may fix again in 5 min · 2 min ago"
        );
        assert_eq!(ago(990, 1000, &catalog), "just now");
        assert_eq!(ago(0, 7200, &catalog), "2 h ago");
    }
}
