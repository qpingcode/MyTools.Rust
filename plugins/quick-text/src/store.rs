//! The saved phrases, shared by the search process and the manager window. Each write
//! locks the store, reloads it and checks that what was edited is still unchanged.
use crate::i18n;
use serde::{Deserialize, Serialize};
use std::{fs, io::Read, path::PathBuf};

pub const TRIGGER_LIMIT: usize = 128;
pub const CONTENT_LIMIT: usize = 16384;
const PHRASE_COUNT_LIMIT: usize = 5000;
const STORE_BYTES_LIMIT: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub struct Phrase {
    pub trigger: String,
    pub content: String,
}

impl Phrase {
    pub fn validate(&self) -> Result<(), String> {
        let trigger = self.trigger.trim();
        if trigger.is_empty()
            || trigger.len() > TRIGGER_LIMIT
            || trigger.contains(['\n', '\r', '\0'])
        {
            return Err(i18n::t("validation.trigger"));
        }
        if self.content.is_empty() || self.content.len() > CONTENT_LIMIT {
            return Err(i18n::t("validation.content"));
        }
        Ok(())
    }
}

pub struct Store {
    pub root: PathBuf,
}

impl Store {
    pub fn new() -> Self {
        let root = std::env::var_os("MYTOOLS_QUICK_TEXT_DIR").map_or_else(
            || mytools_plugin_api::dirs::plugin("quick-text"),
            PathBuf::from,
        );
        Self { root }
    }

    pub fn load(&self) -> Result<Vec<Phrase>, String> {
        let file = match fs::File::open(self.root.join("phrases.json")) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(error) => return Err(error.to_string()),
        };
        let mut bytes = Vec::new();
        file.take(STORE_BYTES_LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|e| e.to_string())?;
        if bytes.len() > STORE_BYTES_LIMIT {
            return Err(i18n::t("store.limit"));
        }
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    }

    /// Saves several edited phrases together, each paired with the version it was edited
    /// from (`None` for a new phrase): either all are written or none is.
    pub fn save_all(&self, changes: &[(Phrase, Option<Phrase>)]) -> Result<(), String> {
        for (phrase, _) in changes {
            phrase.validate()?;
        }
        self.mutate(|phrases| {
            for (phrase, original) in changes {
                match original {
                    Some(original) => {
                        let index = phrases
                            .iter()
                            .position(|saved| saved == original)
                            .ok_or_else(|| i18n::t("store.conflict"))?;
                        phrases[index] = phrase.clone();
                    }
                    None => phrases.push(phrase.clone()),
                }
            }
            // Checked once everything is applied, so two phrases can swap triggers.
            for (phrase, _) in changes {
                let count = phrases
                    .iter()
                    .filter(|saved| saved.trigger == phrase.trigger)
                    .count();
                if count > 1 {
                    return Err(i18n::format(
                        "validation.duplicate",
                        &[("trigger", &phrase.trigger)],
                    ));
                }
            }
            Ok(())
        })
    }

    pub fn delete(&self, original: &Phrase) -> Result<(), String> {
        self.mutate(|phrases| {
            let index = phrases
                .iter()
                .position(|saved| saved == original)
                .ok_or_else(|| i18n::t("store.conflict"))?;
            phrases.remove(index);
            Ok(())
        })
    }

    fn mutate(
        &self,
        change: impl FnOnce(&mut Vec<Phrase>) -> Result<(), String>,
    ) -> Result<(), String> {
        use std::io::Write;
        fs::create_dir_all(&self.root).map_err(|e| e.to_string())?;
        let lock = fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(self.root.join("store.lock"))
            .map_err(|e| e.to_string())?;
        lock.lock().map_err(|e| e.to_string())?;
        let mut phrases = self.load()?;
        change(&mut phrases)?;
        let bytes = serde_json::to_vec_pretty(&phrases).map_err(|e| e.to_string())?;
        if phrases.len() > PHRASE_COUNT_LIMIT || bytes.len() > STORE_BYTES_LIMIT {
            return Err(i18n::t("store.limit"));
        }
        let temporary = self
            .root
            .join(format!("phrases.{}.tmp", std::process::id()));
        let written = fs::File::create(&temporary).and_then(|mut file| {
            file.write_all(&bytes)?;
            file.sync_all()
        });
        let result = written.and_then(|()| fs::rename(&temporary, self.root.join("phrases.json")));
        if result.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        result.map_err(|e| e.to_string())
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
    fn store(name: &str) -> Store {
        Store {
            root: std::env::temp_dir().join(format!("mytools-quick-{name}-{}", std::process::id())),
        }
    }

    #[test]
    fn persists_multiline_content_and_detects_concurrent_edits() {
        let store = store("store");
        let hello = phrase("hello", "中文\nworld");
        store.save_all(&[(hello.clone(), None)]).unwrap();
        assert_eq!(store.load().unwrap(), vec![hello.clone()]);
        let renamed = phrase("hi", "中文\nworld");
        store
            .save_all(&[(renamed.clone(), Some(hello.clone()))])
            .unwrap();
        // Another window still holding the old version cannot overwrite or delete it.
        assert!(
            store
                .save_all(&[(phrase("x", "y"), Some(hello.clone()))])
                .is_err()
        );
        assert!(store.delete(&hello).is_err());
        store.delete(&renamed).unwrap();
        assert!(store.load().unwrap().is_empty());
        fs::remove_dir_all(store.root).unwrap();
    }

    #[test]
    fn saves_several_phrases_together_or_none() {
        let store = store("batch");
        let (a, b) = (phrase("a", "1"), phrase("b", "2"));
        store
            .save_all(&[(a.clone(), None), (b.clone(), None)])
            .unwrap();
        // Swapping triggers is allowed because duplicates are checked after both apply.
        let (a2, b2) = (phrase("b", "1"), phrase("a", "2"));
        store
            .save_all(&[(a2.clone(), Some(a)), (b2.clone(), Some(b))])
            .unwrap();
        assert!(store.save_all(&[(phrase("a", "3"), None)]).is_err());
        assert!(
            store
                .save_all(&[(phrase("c", "3"), None), (phrase("", "4"), None)])
                .is_err()
        );
        assert_eq!(store.load().unwrap(), vec![a2, b2]);
        fs::remove_dir_all(store.root).unwrap();
    }
}
