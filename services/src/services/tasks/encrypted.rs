//! Item files' texts by name, kept in one encrypted file in the app-local data folder, as the other `.enc` files are:
//! the computer's task items (those in no project), and each project's private tasks (`project_files.rs`). A backend of
//! the item store (`taskproxy_items::Backend`), and what synced items are read from and written to
//! (`remote::variable_sync`'s `tasks` scope).

use crate::prelude::*;
use std::collections::BTreeMap;
use taskproxy_items::Backend;

/// The file's text by its name, in an encrypted file, shared by clones (the store's backend and sync's handle).
#[derive(Clone)]
pub(crate) struct EncryptedFiles {
    path: PathBuf,
    files: Arc<Mutex<BTreeMap<String, String>>>,
}

fn other(err: impl ToString) -> io::Error {
    io::Error::other(err.to_string())
}

fn read(path: &Path) -> Result<BTreeMap<String, String>, String> {
    match crate::appdata::read_encrypted_now(path)? {
        None => Ok(BTreeMap::new()),
        Some(bytes) => serde_json::from_slice(&bytes).map_err(|err| format!("The task items kept can't be read: {err}")),
    }
}

impl EncryptedFiles {
    /// What `path` holds (nothing yet: none). A file the key can't read, or that isn't a list of files, is an error,
    /// so it's never written over with a blank one.
    pub(crate) fn load(path: PathBuf) -> Result<EncryptedFiles, String> {
        let files = read(&path)?;
        Ok(EncryptedFiles { path, files: Arc::new(Mutex::new(files)) })
    }

    /// What the encrypted file holds now, read from it again.
    pub(crate) fn saved(&self) -> Result<BTreeMap<String, String>, String> {
        read(&self.path)
    }

    /// One file's text.
    pub(crate) fn text(&self, name: &str) -> Option<String> {
        self.lock().get(name).cloned()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, BTreeMap<String, String>> {
        self.files.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn save(&self, files: &BTreeMap<String, String>) -> io::Result<()> {
        let json = serde_json::to_vec(files).map_err(other)?;
        crate::appdata::write_encrypted_now(&self.path, &json).map_err(other)
    }

    /// Every file's text, by name.
    pub(crate) fn snapshot(&self) -> BTreeMap<String, String> {
        self.lock().clone()
    }

    /// Writes or removes (None) several files at once, saving once. Nothing changes when the save fails.
    pub(crate) fn change(&self, changes: &[(String, Option<String>)]) -> io::Result<()> {
        let mut files = self.lock();
        let mut next = files.clone();
        for (name, text) in changes {
            match text {
                Some(text) => next.insert(name.clone(), text.clone()),
                None => next.remove(name),
            };
        }
        if next == *files {
            return Ok(());
        }
        self.save(&next)?;
        *files = next;
        Ok(())
    }
}

impl Backend for EncryptedFiles {
    fn list(&self) -> io::Result<Vec<String>> {
        Ok(self.lock().keys().cloned().collect())
    }

    fn read(&self, name: &str) -> io::Result<Option<String>> {
        Ok(self.lock().get(name).cloned())
    }

    fn write(&mut self, name: &str, text: &str) -> io::Result<()> {
        self.change(&[(name.to_string(), Some(text.to_string()))])
    }

    fn remove(&mut self, name: &str) -> io::Result<()> {
        self.change(&[(name.to_string(), None)])
    }

    // (No paths: nothing a watcher sees is this backend's)
    fn name_for(&self, _path: &Path) -> Option<String> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Items written are kept encrypted (no item text is in the file) and read back by a new handle; a file the key
    /// can't read is refused rather than read as empty.
    #[test]
    fn computer_items_are_kept_encrypted_and_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("computer-items.enc");
        let mut files = EncryptedFiles::load(path.clone()).unwrap();
        files.write("task-abc.md", "---\nname: \"Water the plants\"\n---\n").unwrap();
        files.write("task-def.md", "two").unwrap();
        files.remove("task-def.md").unwrap();
        let raw = std::fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("Water"), "kept encrypted");
        let again = EncryptedFiles::load(path.clone()).unwrap();
        assert_eq!(again.list().unwrap(), vec![String::from("task-abc.md")]);
        assert!(again.read("task-abc.md").unwrap().unwrap().contains("Water the plants"));
        std::fs::write(&path, b"not encrypted at all").unwrap();
        assert!(EncryptedFiles::load(path).is_err());
    }
}
