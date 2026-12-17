#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
mod editor;
#[path = "../../../ui/fonts.rs"]
mod fonts;
mod i18n;
mod manager;
mod store;
use mytools_plugin_api::{
    PluginActionRequest, PluginEffect, Resource, SearchResponse, i18n::Catalog, text,
};
use std::cell::RefCell;
use store::{Phrase, Store};
slint::include_modules!();

struct State {
    store: Store,
    /// The phrases as last read; the manager window may change the store at any time.
    phrases: Vec<Phrase>,
    pending: Option<(String, Phrase)>,
    revision: u64,
}
fn draft(query: &str) -> Result<Option<Phrase>, String> {
    let Some(value) = query.strip_prefix("add ") else {
        return Ok(None);
    };
    let (trigger, content) = value
        .split_once('|')
        .ok_or_else(|| "add <trigger> | <text>".to_owned())?;
    let trigger = trigger.trim();
    if trigger.is_empty() || trigger.len() > 128 {
        return Err("1..128 bytes".into());
    }
    // @file supports multiline snippets; inline content keeps its internal whitespace.
    let content = text::input(content.trim_start())?;
    if content.is_empty() {
        return Err("1..16384 bytes".into());
    }
    Ok(Some(Phrase {
        trigger: trigger.into(),
        content,
    }))
}

impl State {
    fn new(store: Store) -> Self {
        Self {
            store,
            phrases: Vec::new(),
            pending: None,
            revision: 0,
        }
    }

    /// Reads the store again; a change made elsewhere starts a new revision.
    fn reload(&mut self, catalog: &Catalog) -> Result<(), String> {
        let phrases = self
            .store
            .load()
            .map_err(|error| catalog.format("store.error", &[("error", &error)]))?;
        if phrases != self.phrases {
            self.phrases = phrases;
            self.revision += 1;
        }
        Ok(())
    }

    fn search(&mut self, query: &str, catalog: &Catalog) -> SearchResponse {
        if let Err(error) = self.reload(catalog) {
            return SearchResponse {
                error: Some(error),
                ..Default::default()
            };
        }
        let mut items = vec![];
        match draft(query) {
            Ok(Some(phrase)) => {
                let id = format!("draft:{}", serde_json::to_string(&phrase).unwrap());
                if self
                    .pending
                    .as_ref()
                    .is_none_or(|(previous, _)| previous != &id)
                {
                    self.revision += 1;
                }
                let mut item = text::item(
                    catalog.format("save.title", &[("trigger", &phrase.trigger)]),
                    phrase.content.clone(),
                    catalog.get("save.hint"),
                );
                item.resource = Resource::PluginItem { id: id.clone() };
                item.actions = Some(vec![
                    text::command("save", catalog.get("save").into()).with_item(id.clone()),
                ]);
                self.pending = Some((id, phrase));
                items.push(item);
            }
            Err(error) => {
                self.pending = None;
                items.push(text::hint(catalog.get("usage"), error));
            }
            Ok(None) => {
                self.pending = None;
                items = self.matches(query, catalog);
            }
        }
        // Many long snippets must still fit in the host's 1 MiB JSON-line limit.
        let mut bytes = 0;
        items.retain(|item| {
            bytes += serde_json::to_vec(item).map_or(1_048_576, |json| json.len());
            bytes < 900_000
        });
        // Input changes are reset by the host; saved data changes increment the revision.
        SearchResponse {
            items,
            revision: Some(self.revision),
            ..Default::default()
        }
    }

    /// The saved phrases whose trigger or content matches `query`.
    fn matches(&self, query: &str, catalog: &Catalog) -> Vec<mytools_plugin_api::SearchItem> {
        let query = query.trim().to_lowercase();
        let mut phrases: Vec<_> = self
            .phrases
            .iter()
            .filter(|phrase| {
                mytools_plugin_api::matching::rank(&phrase.trigger, &query) < 4
                    || phrase.content.to_lowercase().contains(&query)
            })
            .collect();
        phrases.sort_by_key(|phrase| {
            (
                !phrase.trigger.to_lowercase().starts_with(&query),
                phrase.trigger.to_lowercase(),
            )
        });
        let mut items = vec![];
        for phrase in phrases.into_iter().take(50) {
            let summary: String = phrase.content.chars().take(150).collect();
            let mut item = text::item(&phrase.trigger, phrase.content.clone(), summary);
            let id = format!("phrase:{}", phrase.trigger);
            item.actions = Some(vec![
                text::command("copy", catalog.get("copy").into()).with_item(id.clone()),
                text::command("edit", catalog.get("edit").into()).with_item(id.clone()),
                text::command("delete", catalog.get("delete").into()).with_item(id.clone()),
            ]);
            item.resource = Resource::PluginItem { id };
            items.push(item);
        }
        // This hint is only returned for an empty query; ordinary global searches stay clean.
        if items.is_empty() && query.is_empty() {
            items.push(text::hint(
                catalog.get("usage"),
                catalog.get("usage.detail"),
            ));
        }
        items
    }

    fn execute(
        &mut self,
        request: PluginActionRequest,
        catalog: &Catalog,
    ) -> Result<PluginEffect, String> {
        // "Manage Quick Text" is the manifest command `manage`, which the launcher lists itself.
        if request.command == "manage" && request.item.is_none() {
            open_manager(None).map_err(|error| error.to_string())?;
            return Ok(PluginEffect::hide());
        }
        self.reload(catalog)?;
        let missing = || catalog.get("missing").to_owned();
        let item = request.item.as_deref().unwrap_or_default();
        let message = match request.command.as_str() {
            "save" => {
                let phrase = self
                    .pending
                    .as_ref()
                    .filter(|(id, _)| id == item)
                    .map(|(_, phrase)| phrase.clone())
                    .ok_or_else(missing)?;
                let original = self
                    .phrases
                    .iter()
                    .find(|saved| saved.trigger == phrase.trigger)
                    .cloned();
                self.store
                    .save_all(&[(phrase, original)])
                    .map_err(|error| catalog.format("store.error", &[("error", &error)]))?;
                "saved"
            }
            "copy" | "edit" | "delete" => {
                let trigger = item.strip_prefix("phrase:").ok_or_else(missing)?;
                let phrase = self
                    .phrases
                    .iter()
                    .find(|phrase| phrase.trigger == trigger)
                    .ok_or_else(missing)?;
                match request.command.as_str() {
                    "copy" => {
                        return Ok(PluginEffect {
                            copy_text: Some(phrase.content.clone()),
                            message: catalog.get("copied").into(),
                            ..PluginEffect::hide()
                        });
                    }
                    "edit" => {
                        open_manager(Some(trigger)).map_err(|error| error.to_string())?;
                        return Ok(PluginEffect::hide());
                    }
                    _ => {}
                }
                self.store
                    .delete(phrase)
                    .map_err(|error| catalog.format("store.error", &[("error", &error)]))?;
                "deleted"
            }
            _ => return Err(missing()),
        };
        self.reload(catalog)?;
        Ok(PluginEffect {
            refresh: true,
            message: catalog.get(message).into(),
            ..PluginEffect::stay()
        })
    }
}

/// Opens the manager window in a process of its own, showing `trigger` if given.
fn open_manager(trigger: Option<&str>) -> std::io::Result<()> {
    let mut command = std::process::Command::new(std::env::current_exe()?);
    command.arg("--manage");
    if let Some(trigger) = trigger {
        command.arg(trigger);
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    mytools_plugin_api::crash::install();
    mytools_plugin_api::i18n::language();
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() == Some("--manage") {
        return manager::run(args.next());
    }
    let catalog = i18n::catalog();
    let state = RefCell::new(State::new(Store::new()));
    mytools_plugin_api::serve_interactive(
        |query| state.borrow_mut().search(query, catalog),
        |request| match state.borrow_mut().execute(request, catalog) {
            Ok(effect) => SearchResponse {
                effect: Some(effect),
                ..Default::default()
            },
            Err(error) => SearchResponse {
                error: Some(error),
                ..Default::default()
            },
        },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn action(command: &str, item: &str) -> PluginActionRequest {
        PluginActionRequest {
            command: command.into(),
            item: Some(item.into()),
            editable: None,
            argument: None,
        }
    }

    #[test]
    fn search_does_not_save_and_actions_update_copy_delete_and_persist() {
        let root =
            std::env::temp_dir().join(format!("mytools-quick-actions-{}", std::process::id()));
        let mut state = State::new(Store { root: root.clone() });
        let catalog = Catalog::from_json("{}", "{}").unwrap();
        for content in ["first", "中文\nsecond"] {
            let query = format!("add mail | {content}");
            let response = state.search(&query, &catalog);
            assert_eq!(
                state.store.load().unwrap().len(),
                usize::from(content != "first")
            );
            let Resource::PluginItem { id } = &response.items[0].resource else {
                panic!()
            };
            assert!(state.execute(action("save", id), &catalog).unwrap().refresh);
        }
        assert_eq!(state.store.load().unwrap().len(), 1);
        let response = state.search("second", &catalog);
        let Resource::PluginItem { id } = &response.items[0].resource else {
            panic!()
        };
        assert_eq!(
            state
                .execute(action("copy", id), &catalog)
                .unwrap()
                .copy_text
                .as_deref(),
            Some("中文\nsecond")
        );
        assert_eq!(state.store.load().unwrap().len(), 1);
        state.execute(action("delete", id), &catalog).unwrap();
        assert!(state.search("mail", &catalog).items.is_empty());
        assert!(state.execute(action("copy", id), &catalog).is_err());
        drop(state);
        assert!(Store { root: root.clone() }.load().unwrap().is_empty());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn many_long_snippets_stay_within_protocol_limit() {
        let root = std::env::temp_dir().join(format!("mytools-quick-size-{}", std::process::id()));
        let store = Store { root: root.clone() };
        let changes: Vec<_> = (0..50)
            .map(|index| {
                let phrase = Phrase {
                    trigger: index.to_string(),
                    content: "\0".repeat(16384),
                };
                (phrase, None)
            })
            .collect();
        store.save_all(&changes).unwrap();
        let mut state = State::new(store);
        let response = state.search("", &Catalog::from_json("{}", "{}").unwrap());
        assert!(!response.items.is_empty());
        assert!(serde_json::to_vec(&response).unwrap().len() < 1_048_576);
        drop(state);
        std::fs::remove_dir_all(root).unwrap();
    }
}
