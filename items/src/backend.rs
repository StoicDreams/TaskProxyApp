//! Where a store's files are kept: a folder ([`DirBackend`], a project's `.taskproxy/data/`), memory
//! ([`MemoryBackend`], for tests), or whatever the app gives (the computer's items, in an encrypted file).

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// A flat set of named text files.
pub trait Backend: Send {
    /// The names of the files kept (item files and others; the store picks out its own).
    fn list(&self) -> io::Result<Vec<String>>;
    /// A file's text, or `None` when there's no such file.
    fn read(&self, name: &str) -> io::Result<Option<String>>;
    /// Writes a file whole, so a reader never sees half of it.
    fn write(&mut self, name: &str, text: &str) -> io::Result<()>;
    /// Removes a file; one already gone is no error.
    fn remove(&mut self, name: &str) -> io::Result<()>;
    /// The name a changed path from a file watcher has here, if it's one of this backend's files.
    fn name_for(&self, path: &Path) -> Option<String> {
        path.file_name().and_then(|n| n.to_str()).map(str::to_string)
    }
}

/// Files in a folder, written atomically (a temporary file beside it, then renamed over it).
pub struct DirBackend {
    dir: PathBuf,
}

impl DirBackend {
    pub fn new(dir: impl Into<PathBuf>) -> DirBackend {
        DirBackend { dir: dir.into() }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn path(&self, name: &str) -> io::Result<PathBuf> {
        let plain = !name.is_empty()
            && !name.starts_with('.')
            && !name.contains(['/', '\\'])
            && Path::new(name).file_name().is_some_and(|n| n == name);
        if plain {
            Ok(self.dir.join(name))
        } else {
            Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("{name:?} isn't a file name"),
            ))
        }
    }
}

impl Backend for DirBackend {
    fn list(&self) -> io::Result<Vec<String>> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry?;
            if entry.file_type()?.is_file()
                && let Some(name) = entry.file_name().to_str()
                && !name.starts_with('.')
            {
                names.push(name.to_string());
            }
        }
        names.sort();
        Ok(names)
    }

    fn read(&self, name: &str) -> io::Result<Option<String>> {
        let path = self.path(name)?;
        // (Only a file of the folder's own, as `list` names only those: a link there, which a repository can bring,
        // is no item, or what it leads to anywhere on the computer would be read as one)
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if !meta.file_type().is_file() => return Ok(None),
            _ => {}
        }
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(Some(text)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn write(&mut self, name: &str, text: &str) -> io::Result<()> {
        let path = self.path(name)?;
        std::fs::create_dir_all(&self.dir)?;
        let temp = self.dir.join(format!(".{name}.{}.tmp", crate::id::new_id()));
        let written = (|| {
            use std::io::Write;
            let mut file = std::fs::File::create_new(&temp)?;
            file.write_all(text.as_bytes())?;
            file.sync_all()?;
            std::fs::rename(&temp, &path)
        })();
        if written.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        written
    }

    fn remove(&mut self, name: &str) -> io::Result<()> {
        match std::fs::remove_file(self.path(name)?) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            other => other,
        }
    }

    fn name_for(&self, path: &Path) -> Option<String> {
        let name = path.file_name()?.to_str()?;
        let parent = path.parent()?;
        let here = parent == self.dir
            || parent.as_os_str().is_empty()
            || std::fs::canonicalize(parent)
                .ok()
                .zip(std::fs::canonicalize(&self.dir).ok())
                .is_some_and(|(a, b)| a == b);
        here.then(|| name.to_string())
    }
}

/// Files in memory. Clones share the same files, so a test can change them "on disk" under a store, and see what was
/// written.
#[derive(Clone, Default)]
pub struct MemoryBackend {
    shared: Arc<Mutex<Memory>>,
}

#[derive(Default)]
struct Memory {
    files: BTreeMap<String, String>,
    writes: Vec<String>,
}

impl MemoryBackend {
    pub fn new() -> MemoryBackend {
        MemoryBackend::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Memory> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Every file and its text.
    pub fn files(&self) -> BTreeMap<String, String> {
        self.lock().files.clone()
    }

    /// Sets a file as something other than the store would (a pull, another agent).
    pub fn put(&self, name: &str, text: &str) {
        self.lock().files.insert(name.to_string(), text.to_string());
    }

    /// Removes a file as something other than the store would.
    pub fn take(&self, name: &str) -> Option<String> {
        self.lock().files.remove(name)
    }

    /// The names written through [`Backend::write`], in order.
    pub fn writes(&self) -> Vec<String> {
        self.lock().writes.clone()
    }
}

impl Backend for MemoryBackend {
    fn list(&self) -> io::Result<Vec<String>> {
        Ok(self.lock().files.keys().cloned().collect())
    }

    fn read(&self, name: &str) -> io::Result<Option<String>> {
        Ok(self.lock().files.get(name).cloned())
    }

    fn write(&mut self, name: &str, text: &str) -> io::Result<()> {
        let mut memory = self.lock();
        memory.files.insert(name.to_string(), text.to_string());
        memory.writes.push(name.to_string());
        Ok(())
    }

    fn remove(&mut self, name: &str) -> io::Result<()> {
        self.lock().files.remove(name);
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A new empty folder under the system's temporary folder, removed when dropped.
    pub(crate) struct TempDir(pub PathBuf);

    impl TempDir {
        pub(crate) fn new() -> TempDir {
            let dir = std::env::temp_dir().join(format!("taskproxy-items-{}", crate::id::new_id()));
            std::fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_folder_keeps_files_written_whole() {
        let temp = TempDir::new();
        let mut files = DirBackend::new(temp.0.join("data"));
        assert_eq!(files.list().unwrap(), Vec::<String>::new());
        assert_eq!(files.read("task-a.md").unwrap(), None);
        files.write("task-a.md", "one").unwrap();
        files.write("task-a.md", "two").unwrap();
        files.write("quick-tags.json", "[]").unwrap();
        assert_eq!(files.read("task-a.md").unwrap().as_deref(), Some("two"));
        // No temporary files are left beside them.
        let all: Vec<_> = std::fs::read_dir(temp.0.join("data"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(all.len(), 2);
        assert_eq!(files.list().unwrap(), ["quick-tags.json", "task-a.md"]);
        files.remove("task-a.md").unwrap();
        files.remove("task-a.md").unwrap();
        assert_eq!(files.list().unwrap(), ["quick-tags.json"]);
    }

    #[test]
    fn a_folder_refuses_names_that_reach_outside_it() {
        let temp = TempDir::new();
        let mut files = DirBackend::new(&temp.0);
        for name in ["../x.md", "a/b.md", ".hidden", "", ".."] {
            assert!(files.write(name, "x").is_err(), "{name}");
            assert!(files.read(name).is_err(), "{name}");
        }
    }

    /// A link in the folder is no file of it: what it leads to is never read as an item, and a save takes the link's
    /// place, leaving what it led to as it was.
    #[cfg(unix)]
    #[test]
    fn a_link_in_the_folder_is_never_read_or_written_through() {
        let temp = TempDir::new();
        let outside = temp.0.join("outside.md");
        std::fs::write(&outside, "---\nid: \"a\"\ntype: \"task\"\nname: \"Private\"\n---\n").unwrap();
        let data = temp.0.join("data");
        std::fs::create_dir_all(&data).unwrap();
        std::os::unix::fs::symlink(&outside, data.join("task-a.md")).unwrap();
        let mut files = DirBackend::new(&data);
        assert_eq!(files.list().unwrap(), Vec::<String>::new());
        assert_eq!(files.read("task-a.md").unwrap(), None);
        files.write("task-a.md", "mine").unwrap();
        assert_eq!(files.read("task-a.md").unwrap().as_deref(), Some("mine"));
        assert!(std::fs::read_to_string(&outside).unwrap().contains("Private"), "what the link led to is as it was");
    }

    #[test]
    fn a_folder_names_only_its_own_paths() {
        let temp = TempDir::new();
        let files = DirBackend::new(&temp.0);
        assert_eq!(files.name_for(&temp.0.join("task-a.md")).as_deref(), Some("task-a.md"));
        assert_eq!(files.name_for(&temp.0.join("sub").join("task-a.md")), None);
        assert_eq!(files.name_for(Path::new("task-a.md")).as_deref(), Some("task-a.md"));
    }

    #[test]
    fn memory_is_shared_by_clones_and_logs_writes() {
        let memory = MemoryBackend::new();
        let mut store_side = memory.clone();
        store_side.write("a.md", "1").unwrap();
        memory.put("b.md", "2");
        assert_eq!(store_side.read("b.md").unwrap().as_deref(), Some("2"));
        assert_eq!(memory.writes(), ["a.md"]);
        store_side.remove("a.md").unwrap();
        assert_eq!(memory.files().len(), 1);
    }
}
