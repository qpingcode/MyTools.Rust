//! What the manager window edits: the saved phrases plus unsaved drafts of any of them,
//! including new phrases, so several can be edited before saving them together.
use crate::store::Phrase;

/// Which phrase a draft belongs to: a saved one by its saved trigger, or a new one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    Saved(String),
    New(u64),
}

pub struct Editor {
    /// The phrases as they are in the store.
    pub saved: Vec<Phrase>,
    /// Edited copies of saved phrases and new phrases, at most one per key.
    drafts: Vec<(Key, Phrase)>,
    /// The phrase shown in the form.
    pub current: Option<Key>,
    next_new: u64,
}

impl Editor {
    pub fn new(saved: Vec<Phrase>) -> Self {
        Self {
            saved,
            drafts: Vec::new(),
            current: None,
            next_new: 0,
        }
    }

    /// The saved version of a phrase, `None` for a new one.
    pub fn original(&self, key: &Key) -> Option<&Phrase> {
        match key {
            Key::Saved(trigger) => self.saved.iter().find(|p| &p.trigger == trigger),
            Key::New(_) => None,
        }
    }

    /// The phrase as last edited: its draft, else its saved version.
    pub fn get(&self, key: &Key) -> Option<&Phrase> {
        self.drafts
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, p)| p)
            .or_else(|| self.original(key))
    }

    /// The values a phrase is compared with: its saved version, or a blank phrase.
    pub fn baseline(&self, key: &Key) -> Phrase {
        self.original(key).cloned().unwrap_or_default()
    }

    /// Starts a new blank phrase and makes it current.
    pub fn create(&mut self) -> Key {
        self.next_new += 1;
        let key = Key::New(self.next_new);
        self.drafts.push((key.clone(), Phrase::default()));
        self.current = Some(key.clone());
        key
    }

    /// Records the form's contents for a phrase. A copy equal to the saved version is
    /// dropped, and so is a new phrase left blank unless it is still the one being edited.
    pub fn put(&mut self, key: Key, phrase: Phrase) {
        let keep = phrase != self.baseline(&key)
            || (matches!(key, Key::New(_)) && self.current.as_ref() == Some(&key));
        self.drafts.retain(|(k, _)| *k != key);
        if keep {
            self.drafts.push((key, phrase));
        }
    }

    /// Makes another phrase current, dropping the previous one if it was new and left blank.
    pub fn select(&mut self, key: Option<Key>) {
        let previous = std::mem::replace(&mut self.current, key);
        if let Some(previous) = previous
            && let Some(draft) = self.drafts.iter().find(|(k, _)| *k == previous).cloned()
        {
            self.put(draft.0, draft.1);
        }
    }

    /// Forgets the unsaved changes of a phrase; a new one disappears.
    pub fn discard(&mut self, key: &Key) {
        self.drafts.retain(|(k, _)| k != key);
    }

    pub fn is_dirty(&self, key: &Key) -> bool {
        self.drafts
            .iter()
            .any(|(k, p)| k == key && self.differs(k, p))
    }

    /// The changed phrases other than `except`.
    pub fn dirty_count(&self, except: Option<&Key>) -> usize {
        self.drafts
            .iter()
            .filter(|(k, p)| Some(k) != except && self.differs(k, p))
            .count()
    }

    /// The changed phrases, trimmed for saving, each with the version it was edited from.
    pub fn changes(&self) -> Vec<(Phrase, Option<Phrase>)> {
        self.drafts
            .iter()
            .filter(|(k, p)| self.differs(k, p))
            .map(|(k, p)| (trimmed(p), self.original(k).cloned()))
            .collect()
    }

    /// Takes the store's phrases after a save. Saved drafts are dropped and the current
    /// phrase, which may have been new or renamed, is found again by its trigger.
    pub fn saved_all(&mut self, saved: Vec<Phrase>) {
        let current = self.current.clone().map(|key| match self.get(&key) {
            Some(phrase) if self.is_dirty(&key) => Key::Saved(trimmed(phrase).trigger),
            _ => key,
        });
        self.saved = saved;
        let drafts = std::mem::take(&mut self.drafts);
        self.drafts = drafts
            .into_iter()
            .filter(|(k, p)| matches!(k, Key::New(_)) && !self.differs(k, p))
            .collect();
        self.current = current.filter(|key| self.get(key).is_some());
    }

    /// The phrases in the order the sidebar lists them: by trigger, new ones first.
    pub fn rows(&self) -> Vec<(Key, &Phrase)> {
        let saved = self.saved.iter().map(|p| {
            let key = Key::Saved(p.trigger.clone());
            let phrase = self.get(&key).unwrap_or(p);
            (key, phrase)
        });
        let new = self
            .drafts
            .iter()
            .filter(|(k, _)| matches!(k, Key::New(_)))
            .map(|(k, p)| (k.clone(), p));
        let mut rows: Vec<_> = new.chain(saved).collect();
        rows.sort_by_cached_key(|(k, p)| {
            (matches!(k, Key::Saved(_)), p.trigger.trim().to_lowercase())
        });
        rows
    }

    fn differs(&self, key: &Key, phrase: &Phrase) -> bool {
        *phrase != self.baseline(key)
    }
}

fn trimmed(phrase: &Phrase) -> Phrase {
    Phrase {
        trigger: phrase.trigger.trim().into(),
        content: phrase.content.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn phrase(trigger: &str, content: &str) -> Phrase {
        Phrase {
            trigger: trigger.into(),
            content: content.into(),
        }
    }
    fn triggers(editor: &Editor) -> Vec<String> {
        editor
            .rows()
            .iter()
            .map(|(_, p)| p.trigger.clone())
            .collect()
    }

    #[test]
    fn lists_by_trigger_with_new_phrases_first() {
        let mut editor = Editor::new(vec![phrase("beta", "b"), phrase("Alpha", "a")]);
        assert_eq!(triggers(&editor), ["Alpha", "beta"]);
        let key = editor.create();
        editor.put(key, phrase("zeta", "z"));
        assert_eq!(triggers(&editor), ["zeta", "Alpha", "beta"]);
    }

    #[test]
    fn keeps_drafts_of_several_phrases_until_saved() {
        let (one, two) = (phrase("one", "1"), phrase("two", "2"));
        let mut editor = Editor::new(vec![one.clone(), two.clone()]);
        let (k1, k2) = (Key::Saved("one".into()), Key::Saved("two".into()));
        editor.select(Some(k1.clone()));
        editor.put(k1.clone(), phrase(" uno ", "1"));
        editor.select(Some(k2.clone()));
        assert!(editor.is_dirty(&k1) && !editor.is_dirty(&k2));
        let changes = editor.changes();
        assert_eq!(changes, vec![(phrase("uno", "1"), Some(one))]);
        // Editing back to the saved values is no change at all.
        editor.put(k2.clone(), two.clone());
        assert!(!editor.is_dirty(&k2));
        editor.discard(&k1);
        assert_eq!(editor.dirty_count(None), 0);
    }

    #[test]
    fn a_saved_rename_or_new_phrase_stays_current() {
        let mut editor = Editor::new(vec![phrase("one", "1")]);
        let key = editor.create();
        assert!(!editor.is_dirty(&key));
        editor.select(None);
        assert!(
            editor.rows().len() == 1,
            "a blank new phrase disappears once left"
        );
        let key = editor.create();
        editor.put(key.clone(), phrase(" mail ", "hello"));
        editor.saved_all(vec![phrase("one", "1"), phrase("mail", "hello")]);
        assert_eq!(editor.current, Some(Key::Saved("mail".into())));
        assert_eq!(editor.dirty_count(None), 0);
    }
}
