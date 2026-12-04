//! A guard's recent checks and fixes as a list inside `sn`: the "Show recent history" action
//! opens the search on `history:<id>`, and the first row leads back to the guards.
use crate::{
    engine::Engine,
    store::{self, Entry, Status},
    view,
};
use mytools_plugin_api::{Resource, SearchItem, SearchResponse, i18n::Catalog, text};

pub const PREFIX: &str = "history:";
const LIMIT: usize = 50;

pub fn query(key: &str) -> String {
    format!("{PREFIX}{key}")
}

pub fn search(engine: &Engine, key: &str, catalog: &Catalog, now: u64) -> SearchResponse {
    let name = engine
        .find(key)
        .map(view::title)
        .unwrap_or_else(|| key.into());
    let entries = store::recent_history(&engine.paths.history, key, LIMIT);
    SearchResponse {
        items: items(key, &name, &entries, catalog, now),
        ..Default::default()
    }
}

fn items(key: &str, name: &str, entries: &[Entry], catalog: &Catalog, now: u64) -> Vec<SearchItem> {
    let back = || vec![text::command("back", catalog.get("action.back").into())];
    let item = |title: String, icon: &str, description: String| SearchItem {
        intent_match: false,
        title,
        icon: Some(icon.into()),
        description,
        resource: Resource::PluginItem { id: key.into() },
        actions: Some(back()),
        preview: None,
    };
    let mut items = vec![item(
        catalog.format("history.title", &[("name", name)]),
        "builtin:arrow-left",
        catalog.get("history.back").into(),
    )];
    if entries.is_empty() {
        items.push(item(
            catalog.get("history.empty").into(),
            "builtin:clock",
            String::new(),
        ));
    }
    for entry in entries {
        let (title, icon, time) = match entry {
            Entry::Check {
                time,
                status,
                reason,
                ..
            } => {
                let (title, icon) = match status {
                    Status::Healthy => (
                        catalog.get("status.healthy").to_owned(),
                        "builtin:circle-check",
                    ),
                    Status::Unhealthy => (reason.clone(), "builtin:triangle-alert"),
                    Status::Unknown => (
                        catalog.format("status.unknown", &[("reason", reason)]),
                        "builtin:x",
                    ),
                    Status::Pending => (catalog.get("status.pending").to_owned(), "builtin:clock"),
                };
                (title, icon, *time)
            }
            Entry::Fix { time, error, .. } => match error {
                None => (catalog.get("history.fix").to_owned(), "builtin:zap", *time),
                Some(error) => (
                    catalog.format("history.fix_failed", &[("error", error)]),
                    "builtin:x",
                    *time,
                ),
            },
        };
        let description = format!("{} · {}", clock(time), view::ago(time, now, catalog));
        items.push(item(title, icon, description));
    }
    items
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

    fn catalog() -> Catalog {
        Catalog::from_json(include_str!("../locales/en.json"), "{}").unwrap()
    }

    #[test]
    fn lists_entries_after_a_row_back_to_the_guards() {
        let entries = [
            Entry::Check {
                time: 990,
                guard: "proxy".into(),
                status: Status::Healthy,
                reason: String::new(),
            },
            Entry::Fix {
                time: 900,
                guard: "proxy".into(),
                error: None,
            },
            Entry::Check {
                time: 890,
                guard: "proxy".into(),
                status: Status::Unhealthy,
                reason: "PAC is empty".into(),
            },
        ];
        let items = items("proxy", "Proxy", &entries, &catalog(), 1000);
        let titles: Vec<_> = items.iter().map(|item| item.title.as_str()).collect();
        assert_eq!(
            titles,
            ["Recent history of Proxy", "OK", "Fix ran", "PAC is empty"]
        );
        assert!(items[1].description.ends_with("· just now"));
        for item in &items {
            let actions = item.actions.as_ref().unwrap();
            assert_eq!(actions[0].command.as_deref(), Some("back"));
        }
    }

    #[test]
    fn says_when_there_is_no_history() {
        let items = items("proxy", "Proxy", &[], &catalog(), 1000);
        assert_eq!(items.len(), 2);
        assert_eq!(items[1].title, "No checks yet");
        assert_eq!(query("proxy"), "history:proxy");
    }
}
