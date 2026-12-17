//! The window that lists, adds, edits and deletes quick texts, opened with `--manage`.
use crate::{
    I18n, PhraseRow, QuickTextManager,
    editor::{Editor, Key},
    i18n,
    store::{Phrase, Store},
};
use slint::{ComponentHandle, ModelRc, VecModel};
use std::{cell::RefCell, rc::Rc};

struct State {
    store: Store,
    editor: Editor,
    /// The keys of the sidebar rows, in their order.
    order: Vec<Key>,
}

pub fn run(trigger: Option<String>) -> Result<(), Box<dyn std::error::Error>> {
    let store = Store::new();
    let editor = Editor::new(store.load()?);
    let ui = QuickTextManager::new()?;
    crate::fonts::prefer_ui_font_for_chinese();
    ui.global::<I18n>().on_text(|key| i18n::t(&key).into());
    let state = Rc::new(RefCell::new(State {
        store,
        editor,
        order: Vec::new(),
    }));
    // Open the requested phrase, else the first one; an empty store starts a new phrase.
    let initial = {
        let editor = &state.borrow().editor;
        trigger
            .map(Key::Saved)
            .filter(|key| editor.original(key).is_some())
            .or_else(|| editor.rows().first().map(|(key, _)| key.clone()))
    };
    show(&ui, &mut state.borrow_mut(), initial);
    ui.set_status(i18n::t("manage.hint").into());
    connect_editing(&ui, &state);
    connect_saving(&ui, &state);
    connect_closing(&ui, &state);
    ui.run()?;
    Ok(())
}

/// Choosing, creating, filtering and discarding; none of these saves anything.
fn connect_editing(ui: &QuickTextManager, state: &Rc<RefCell<State>>) {
    let (weak, state_copy) = (ui.as_weak(), state.clone());
    ui.on_choose(move |index| {
        let Some(ui) = weak.upgrade() else { return };
        let mut state = state_copy.borrow_mut();
        stash(&ui, &mut state);
        let key = usize::try_from(index)
            .ok()
            .and_then(|i| state.order.get(i))
            .cloned();
        show(&ui, &mut state, key);
    });
    let (weak, state_copy) = (ui.as_weak(), state.clone());
    ui.on_create(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut state = state_copy.borrow_mut();
        stash(&ui, &mut state);
        show(&ui, &mut state, None);
    });
    let (weak, state_copy) = (ui.as_weak(), state.clone());
    ui.on_filter_changed(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut state = state_copy.borrow_mut();
        stash(&ui, &mut state);
        refresh(&ui, &mut state);
    });
    let (weak, state_copy) = (ui.as_weak(), state.clone());
    ui.on_discard(move || {
        let Some(ui) = weak.upgrade() else { return };
        let mut state = state_copy.borrow_mut();
        let Some(key) = state.editor.current.clone() else {
            return;
        };
        // A new phrase goes back to blank rather than disappearing from under the form.
        state.editor.discard(&key);
        if matches!(key, Key::New(_)) {
            state.editor.put(key.clone(), Phrase::default());
        }
        show(&ui, &mut state, Some(key));
        ui.set_status(i18n::t("discarded").into());
    });
}

/// Saving and deleting, which write to the store.
fn connect_saving(ui: &QuickTextManager, state: &Rc<RefCell<State>>) {
    let (weak, state_copy) = (ui.as_weak(), state.clone());
    ui.on_save(move || {
        let Some(ui) = weak.upgrade() else { return };
        save_all(&ui, &mut state_copy.borrow_mut());
    });
    let (weak, state_copy) = (ui.as_weak(), state.clone());
    ui.on_remove(move || {
        let Some(ui) = weak.upgrade() else { return };
        if !ui.get_deleting() {
            ui.set_deleting(true);
            ui.set_status(i18n::t("delete.hint").into());
            return;
        }
        let mut state = state_copy.borrow_mut();
        let Some(key) = state.editor.current.clone() else {
            return;
        };
        let Some(original) = state.editor.original(&key).cloned() else {
            return;
        };
        match state
            .store
            .delete(&original)
            .and_then(|()| state.store.load())
        {
            Ok(phrases) => {
                state.editor.discard(&key);
                state.editor.current = None;
                state.editor.saved = phrases;
                let next = state.editor.rows().first().map(|(key, _)| key.clone());
                show(&ui, &mut state, next);
                ui.set_status(i18n::t("deleted").into());
            }
            Err(error) => ui.set_status(error_text(&error).into()),
        }
    });
}

/// Closing with unsaved phrases asks whether to save them first.
fn connect_closing(ui: &QuickTextManager, state: &Rc<RefCell<State>>) {
    let (weak, state_copy) = (ui.as_weak(), state.clone());
    ui.window().on_close_requested(move || {
        let Some(ui) = weak.upgrade() else {
            return slint::CloseRequestResponse::HideWindow;
        };
        let mut state = state_copy.borrow_mut();
        stash(&ui, &mut state);
        let count = state.editor.dirty_count(None);
        if count == 0 {
            return slint::CloseRequestResponse::HideWindow;
        }
        ui.set_close_message(
            i18n::format("close.message", &[("count", &count.to_string())]).into(),
        );
        ui.set_close_prompt(true);
        slint::CloseRequestResponse::KeepWindowShown
    });
    let (weak, state_copy) = (ui.as_weak(), state.clone());
    ui.on_close_save(move || {
        let Some(ui) = weak.upgrade() else { return };
        ui.set_close_prompt(false);
        if save_all(&ui, &mut state_copy.borrow_mut()) {
            quit(&ui);
        }
    });
    let weak = ui.as_weak();
    ui.on_close_discard(move || {
        if let Some(ui) = weak.upgrade() {
            quit(&ui);
        }
    });
    let weak = ui.as_weak();
    ui.on_close_cancel(move || {
        if let Some(ui) = weak.upgrade() {
            ui.set_close_prompt(false);
        }
    });
}

fn quit(ui: &QuickTextManager) {
    let _ = ui.hide();
    let _ = slint::quit_event_loop();
}

fn error_text(error: &str) -> String {
    i18n::format("store.error", &[("error", error)])
}

/// Saves every changed phrase together. When one is invalid nothing is saved and that
/// phrase is opened with the reason. Returns whether everything was saved.
fn save_all(ui: &QuickTextManager, state: &mut State) -> bool {
    stash(ui, state);
    let changes = state.editor.changes();
    if changes.is_empty() {
        return true;
    }
    let invalid = state.editor.rows().into_iter().find_map(|(key, phrase)| {
        let error = state
            .editor
            .is_dirty(&key)
            .then(|| phrase.validate().err())??;
        Some((key, phrase.trigger.trim().to_owned(), error))
    });
    if let Some((key, trigger, error)) = invalid {
        let name = if trigger.is_empty() {
            i18n::t("new")
        } else {
            trigger
        };
        show(ui, state, Some(key));
        ui.set_status(
            i18n::format("save.invalid", &[("trigger", &name), ("error", &error)]).into(),
        );
        return false;
    }
    match state
        .store
        .save_all(&changes)
        .and_then(|()| state.store.load())
    {
        Ok(phrases) => {
            state.editor.saved_all(phrases);
            let current = state.editor.current.clone();
            show(ui, state, current);
            ui.set_status(match changes.len() {
                1 => i18n::t("saved").into(),
                count => i18n::format("saved.count", &[("count", &count.to_string())]).into(),
            });
            true
        }
        Err(error) => {
            ui.set_status(error_text(&error).into());
            false
        }
    }
}

/// Keeps the form's contents as the current phrase's draft.
fn stash(ui: &QuickTextManager, state: &mut State) {
    let Some(key) = state.editor.current.clone() else {
        return;
    };
    state.editor.put(
        key,
        Phrase {
            trigger: ui.get_trigger().into(),
            content: ui.get_content().into(),
        },
    );
}

/// Opens a phrase in the form, or a new one for `None`.
fn show(ui: &QuickTextManager, state: &mut State, key: Option<Key>) {
    match key.filter(|key| state.editor.get(key).is_some()) {
        Some(key) => state.editor.select(Some(key)),
        None => {
            state.editor.select(None);
            state.editor.create();
        }
    }
    let Some(key) = state.editor.current.clone() else {
        return;
    };
    let phrase = state.editor.get(&key).cloned().unwrap_or_default();
    let baseline = state.editor.baseline(&key);
    // The baseline defines "unchanged"; the form is dirty once it differs from it.
    ui.set_saved_trigger(baseline.trigger.into());
    ui.set_saved_content(baseline.content.into());
    ui.set_trigger(phrase.trigger.into());
    ui.set_content(phrase.content.into());
    ui.set_saved(state.editor.original(&key).is_some());
    if ui.get_deleting() {
        ui.set_deleting(false);
        ui.set_status("".into());
    }
    refresh(ui, state);
}

/// Lists the phrases matching the filter in the sidebar; the current one is always listed.
fn refresh(ui: &QuickTextManager, state: &mut State) {
    let editor = &state.editor;
    let filter = ui.get_filter().trim().to_lowercase();
    let current = editor.current.as_ref();
    let rows: Vec<_> = editor
        .rows()
        .into_iter()
        .filter(|(key, phrase)| Some(key) == current || matches(phrase, &filter))
        .collect();
    ui.set_total(editor.saved.len() as i32);
    ui.set_selected(
        rows.iter()
            .position(|(key, _)| Some(key) == current)
            .map_or(-1, |i| i as i32),
    );
    ui.set_other_unsaved(editor.dirty_count(current) as i32);
    ui.set_phrases(ModelRc::new(VecModel::from(
        rows.iter()
            .map(|(key, phrase)| PhraseRow {
                trigger: phrase.trigger.clone().into(),
                preview: preview(&phrase.content).into(),
                dirty: editor.is_dirty(key),
            })
            .collect::<Vec<_>>(),
    )));
    state.order = rows.into_iter().map(|(key, _)| key).collect();
}

fn matches(phrase: &Phrase, filter: &str) -> bool {
    filter.is_empty()
        || mytools_plugin_api::matching::rank(&phrase.trigger, filter) < 4
        || phrase.content.to_lowercase().contains(filter)
}

/// The first non-empty line of the content, shortened for the sidebar.
fn preview(content: &str) -> String {
    let line = content
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    let mut preview: String = line.chars().take(80).collect();
    if line.chars().count() > 80 {
        preview.push('…');
    }
    preview
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_the_first_non_empty_line() {
        assert_eq!(preview("\n  hello \nworld"), "hello");
        assert_eq!(preview(&"中".repeat(90)), format!("{}…", "中".repeat(80)));
    }

    #[test]
    fn filters_by_trigger_or_content() {
        let phrase = Phrase {
            trigger: "mail".into(),
            content: "Best Regards".into(),
        };
        assert!(matches(&phrase, ""));
        assert!(matches(&phrase, "ma"));
        assert!(matches(&phrase, "regards"));
        assert!(!matches(&phrase, "zzz"));
    }
}
