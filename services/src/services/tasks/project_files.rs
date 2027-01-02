//! Where a project's items are kept: its problems, solutions and stories in its `.taskproxy/data/`, committed with it,
//! and its tasks private to the person, in an encrypted file of their own in the app-local data folder (2027-01-01:
//! tasks were files of the project too, so everyone working on it got each other's).
//!
//! A task still in the project's folder (from before, or brought by a pull) is read and written there until the person
//! makes the project's tasks private ([`ProjectFiles::make_private`]); one kept privately is the one read when both are.
//! The file is named after the project's path, as its saved values are, and holds that path, so a project whose folder
//! was moved can be given the tasks it had ([`kept_elsewhere`]).

use super::encrypted::EncryptedFiles;
use crate::prelude::*;
use std::collections::{BTreeMap, HashSet};
use taskproxy_items::{Backend, DirBackend, Item, Kind, Store, split_file_name};

/// The encrypted file's own entry holding the project's path (no item's file name, so the store skips it).
const PATH_ENTRY: &str = "project-path";
const FILE_START: &str = "project-tasks-";
/// What a plugin syncing the project hasn't been told yet, an entry for each: `gone-<plugin>`, a list of [`Gone`].
const GONE_START: &str = "gone-";

/// An item deleted or published here, kept until each plugin syncing the project has taken it in: its file missing
/// alone may only be another branch, so a plugin never deletes its own for that.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Gone {
    pub id: String,
    pub kind: String,
    pub name: String,
    /// `deleted`, or `published` (the problem, and the solutions and tasks its story took the place of).
    pub how: String,
    /// What it was then, when published: a plugin may not have synced its last changes yet.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, String>,
}

/// A project's files, shared by clones (the store's backend and the commands' handle).
#[derive(Clone)]
pub(crate) struct ProjectFiles {
    dir: PathBuf,
    path: String,
    private: EncryptedFiles,
}

fn is_task(name: &str) -> bool {
    split_file_name(name).is_some_and(|(kind, _)| kind == Kind::Task)
}

fn private_path(data: &Path, project: &str) -> PathBuf {
    data.join(format!("{FILE_START}{}.enc", crate::services::projects::project_id(project)))
}

fn updated(name: &str, text: &str) -> String {
    Item::parse(text, Some(name)).map(|i| i.updated).unwrap_or_default()
}

impl ProjectFiles {
    /// The files of the project at `root`, its private tasks kept in `data` (the app's data folder).
    pub(crate) fn open(data: &Path, root: &Path) -> Result<ProjectFiles, String> {
        let path = root.to_string_lossy().replace('\\', "/");
        let private = EncryptedFiles::load(private_path(data, &path)).map_err(|err| format!("This project's private tasks can't be read: {err}"))?;
        Ok(ProjectFiles { dir: root.join(super::DATA_DIR), path, private })
    }

    fn folder(&self) -> DirBackend {
        DirBackend::new(&self.dir)
    }

    fn is_private(&self, name: &str) -> bool {
        self.private.text(name).is_some()
    }

    /// Whether any task is kept privately for this project.
    fn has_private(&self) -> bool {
        self.private.snapshot().keys().any(|name| is_task(name))
    }

    /// Saves tasks privately, with the path of the project they're for.
    fn keep(&self, mut tasks: Vec<(String, Option<String>)>) -> io::Result<()> {
        tasks.push((PATH_ENTRY.to_string(), Some(self.path.clone())));
        self.private.change(&tasks)
    }

    fn gone_entry(&self, entry: &str) -> Vec<Gone> {
        self.private.text(entry).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    /// Saves each plugin's list of items gone.
    fn keep_gone(&self, lists: Vec<(String, Vec<Gone>)>) -> io::Result<()> {
        let mut entries = vec![(PATH_ENTRY.to_string(), Some(self.path.clone()))];
        for (entry, gone) in lists {
            entries.push((entry, Some(serde_json::to_string(&gone)?)));
        }
        self.private.change(&entries)
    }

    /// The items gone since `plugin` last took them in. From the first time it asks, they're kept for it.
    pub(crate) fn gone_for(&self, plugin: &str) -> io::Result<Vec<Gone>> {
        let entry = format!("{GONE_START}{plugin}");
        if self.private.text(&entry).is_none() {
            self.keep_gone(vec![(entry, Vec::new())])?;
            return Ok(Vec::new());
        }
        Ok(self.gone_entry(&entry))
    }

    /// Keeps items gone for every plugin that syncs this project but `except`, which removed them itself. With none,
    /// nothing is kept.
    pub(crate) fn add_gone(&self, gone: &[Gone], except: Option<&str>) -> io::Result<()> {
        let except = except.map(|plugin| format!("{GONE_START}{plugin}"));
        let lists: Vec<(String, Vec<Gone>)> = self
            .private
            .snapshot()
            .into_keys()
            .filter(|name| name.starts_with(GONE_START) && Some(name) != except.as_ref())
            .map(|entry| {
                let mut list = self.gone_entry(&entry);
                list.retain(|old| !gone.iter().any(|new| new.id == old.id));
                list.extend(gone.iter().cloned());
                (entry, list)
            })
            .collect();
        if lists.is_empty() { Ok(()) } else { self.keep_gone(lists) }
    }

    /// `plugin` took these in.
    pub(crate) fn forget_gone(&self, plugin: &str, ids: &[String]) -> io::Result<()> {
        let entry = format!("{GONE_START}{plugin}");
        let mut list = self.gone_entry(&entry);
        list.retain(|gone| !ids.contains(&gone.id));
        self.keep_gone(vec![(entry, list)])
    }

    /// The tasks that are still files in the project's folder, by file name, with their text. (One that can't be read
    /// as an item isn't among them: the page shows it as unreadable, and it stays where it can be mended)
    pub(crate) fn in_folder(&self) -> io::Result<Vec<(String, String)>> {
        let folder = self.folder();
        let mut found = Vec::new();
        for name in folder.list()?.into_iter().filter(|name| is_task(name)) {
            if let Some(text) = folder.read(&name)?
                && Item::parse(&text, Some(&name)).is_ok()
            {
                found.push((name, text));
            }
        }
        Ok(found)
    }

    /// Moves the tasks in the project's folder to the person's private ones: all saved, then read back from the
    /// encrypted file, and only then each file removed. Of a task kept in both, the one changed last is kept. The
    /// names moved.
    pub(crate) fn make_private(&self) -> Result<Vec<String>, String> {
        let found = self.in_folder().map_err(|err| format!("The project's tasks can't be read: {err}"))?;
        let kept: Vec<(String, String)> = found
            .iter()
            .map(|(name, text)| match self.private.text(name) {
                Some(mine) if updated(name, &mine) >= updated(name, text) => (name.clone(), mine),
                _ => (name.clone(), text.clone()),
            })
            .collect();
        self.keep(kept.iter().map(|(name, text)| (name.clone(), Some(text.clone()))).collect())
            .map_err(|err| format!("The tasks couldn't be saved privately, so their files are as they were: {err}"))?;
        let saved = self.private.saved().map_err(|err| format!("The tasks saved privately couldn't be read back, so their files are as they were: {err}"))?;
        if let Some((name, _)) = kept.iter().find(|(name, text)| saved.get(name) != Some(text)) {
            return Err(format!("{name} wasn't saved privately, so the tasks' files are as they were."));
        }
        let mut folder = self.folder();
        for (name, text) in &found {
            // (One changed since it was read stays, to be moved next time)
            if folder.read(name).ok().flatten().as_ref() != Some(text) {
                continue;
            }
            folder.remove(name).map_err(|err| format!("The tasks are saved privately, but {name} couldn't be removed from {}: {err}", super::DATA_DIR))?;
        }
        Ok(found.into_iter().map(|(name, _)| name).collect())
    }

    /// Takes the tasks kept for the project when it was at `from`, which are saved here before they're removed there.
    /// The names taken.
    pub(crate) fn take_from(&self, data: &Path, from: &str) -> Result<Vec<String>, String> {
        let old = private_path(data, from);
        let there = EncryptedFiles::load(old.clone())?.snapshot();
        let tasks: Vec<(String, Option<String>)> =
            there.into_iter().filter(|(name, _)| is_task(name) && !self.is_private(name)).map(|(name, text)| (name, Some(text))).collect();
        let names: Vec<String> = tasks.iter().map(|(name, _)| name.clone()).collect();
        self.keep(tasks.clone()).map_err(|err| format!("The tasks couldn't be saved: {err}"))?;
        let saved = self.private.saved()?;
        if tasks.iter().any(|(name, text)| saved.get(name) != text.as_ref()) {
            return Err(format!("The tasks kept for {from} couldn't be read back here, so they're as they were."));
        }
        fs::remove_file(&old).map_err(|err| format!("The tasks are here now, but the ones kept for {from} couldn't be removed: {err}"))?;
        Ok(names)
    }
}

/// The private tasks kept for a project at a folder that's gone, which has tasks of this project's solutions: what it
/// had before its folder moved. Nothing when it has private tasks already.
pub(crate) fn kept_elsewhere(data: &Path, files: &ProjectFiles, store: &Store) -> Vec<(String, usize)> {
    if files.has_private() {
        return Vec::new();
    }
    let solutions: HashSet<String> = store.of_kind(Kind::Solution).into_iter().map(Item::own_tag).collect();
    if solutions.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    for entry in fs::read_dir(data).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with(FILE_START) || !name.ends_with(".enc") {
            continue;
        }
        let Ok(there) = EncryptedFiles::load(entry.path()) else { continue };
        let Some(path) = there.text(PATH_ENTRY).filter(|path| *path != files.path && !Path::new(path).exists()) else { continue };
        let tasks: Vec<Item> = there.snapshot().iter().filter(|(name, _)| is_task(name)).filter_map(|(name, text)| Item::parse(text, Some(name)).ok()).collect();
        if tasks.iter().any(|t| t.tags.iter().any(|tag| solutions.contains(tag))) {
            found.push((path, tasks.len()));
        }
    }
    found.sort();
    found
}

impl Backend for ProjectFiles {
    fn list(&self) -> io::Result<Vec<String>> {
        let mut names = self.folder().list()?;
        names.extend(self.private.snapshot().into_keys().filter(|name| is_task(name)));
        names.sort();
        names.dedup();
        Ok(names)
    }

    fn read(&self, name: &str) -> io::Result<Option<String>> {
        match self.private.text(name).filter(|_| is_task(name)) {
            Some(text) => Ok(Some(text)),
            None => self.folder().read(name),
        }
    }

    fn write(&mut self, name: &str, text: &str) -> io::Result<()> {
        if is_task(name) && (self.is_private(name) || self.folder().read(name)?.is_none()) {
            return self.keep(vec![(name.to_string(), Some(text.to_string()))]);
        }
        self.folder().write(name, text)
    }

    fn remove(&mut self, name: &str) -> io::Result<()> {
        if self.is_private(name) {
            self.private.change(&[(name.to_string(), None)])?;
        }
        // (Its file too, when it's in both: left, the task would be back)
        self.folder().remove(name)
    }

    fn name_for(&self, path: &Path) -> Option<String> {
        self.folder().name_for(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(id: &str, name: &str, updated: &str) -> (String, String) {
        let mut item = Item::new(id, Kind::Task, name);
        item.add_tag("solution:cache-it");
        item.updated = updated.to_string();
        (item.file_name(), item.to_markdown())
    }

    fn files(dir: &Path, project: &str) -> ProjectFiles {
        let root = dir.join(project);
        fs::create_dir_all(root.join(super::super::DATA_DIR)).unwrap();
        fs::create_dir_all(dir.join("data")).unwrap();
        ProjectFiles::open(&dir.join("data"), &root).unwrap()
    }

    /// A new task is never a file of the project; the other kinds are. What's written is read back, and removed.
    #[test]
    fn tasks_are_private_and_the_rest_are_the_projects_files() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = files(dir.path(), "shop");
        let (name, text) = task("abcdefghjk", "Measure it", "2027-01-01T00:00:00Z");
        files.write(&name, &text).unwrap();
        files.write("problem-abcdefghjm.md", "a problem").unwrap();
        let folder: Vec<String> = fs::read_dir(&files.dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(folder, ["problem-abcdefghjm.md"]);
        assert_eq!(files.list().unwrap(), ["problem-abcdefghjm.md", name.as_str()]);
        let mut again = self::files(dir.path(), "shop");
        assert_eq!(again.read(&name).unwrap(), Some(text));
        again.remove(&name).unwrap();
        assert_eq!(again.read(&name).unwrap(), None);
    }

    /// Tasks in the folder are read and written there until made private: then each is read back from the encrypted
    /// file, its file gone, with the later of a task kept in both. One that can't be read as an item stays.
    #[test]
    fn making_tasks_private_keeps_every_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut files = files(dir.path(), "shop");
        let (old, old_text) = task("abcdefghjk", "Old", "2027-01-01T00:00:00Z");
        let (both, mine) = task("abcdefghjm", "Mine", "2027-01-03T00:00:00Z");
        let (_, theirs) = task("abcdefghjm", "Theirs", "2027-01-02T00:00:00Z");
        files.write(&both, &mine).unwrap();
        fs::write(files.dir.join(&both), &theirs).unwrap();
        fs::write(files.dir.join(&old), &old_text).unwrap();
        fs::write(files.dir.join("task-abcdefghjn.md"), "---\nnot an item").unwrap();
        let edited = old_text.replace("Old", "Edited");
        files.write(&old, &edited).unwrap();
        assert_eq!(fs::read_to_string(files.dir.join(&old)).unwrap(), edited, "written where it is");
        assert_eq!(files.read(&both).unwrap().as_ref(), Some(&mine), "the private one is the one read");
        assert_eq!(files.make_private().unwrap(), [old.clone(), both.clone()]);
        let left: Vec<String> = fs::read_dir(&files.dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        assert_eq!(left, ["task-abcdefghjn.md"]);
        let again = self::files(dir.path(), "shop");
        assert_eq!((again.read(&old).unwrap(), again.read(&both).unwrap()), (Some(edited), Some(mine)));
    }

    /// Tasks that can't be saved privately keep their files.
    #[test]
    fn tasks_that_cant_be_saved_keep_their_files() {
        let dir = tempfile::tempdir().unwrap();
        let files = files(dir.path(), "shop");
        let (name, text) = task("abcdefghjk", "Measure it", "2027-01-01T00:00:00Z");
        fs::write(files.dir.join(&name), &text).unwrap();
        // (A folder where the encrypted file goes, so writing it fails)
        fs::create_dir_all(private_path(&dir.path().join("data"), &files.path).join("x")).unwrap();
        let refused = files.make_private().unwrap_err();
        assert!(refused.contains("as they were"), "{refused}");
        assert_eq!(fs::read_to_string(files.dir.join(&name)).unwrap(), text);
        assert_eq!(files.read(&name).unwrap(), Some(text), "and it's still read");
    }

    /// A project whose folder moved is offered the tasks it had by its solutions, and takes them; another's tasks, or
    /// those of a folder that's still there, aren't offered.
    #[test]
    fn a_moved_projects_tasks_are_found_and_taken() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path().join("data");
        let (name, text) = task("abcdefghjk", "Measure it", "2027-01-01T00:00:00Z");
        let mut before = files(dir.path(), "before");
        before.write(&name, &text).unwrap();
        let mut after = files(dir.path(), "after");
        let mut store = Store::with_backend(after.clone()).unwrap();
        assert!(kept_elsewhere(&data, &after, &store).is_empty(), "no solution of its tasks is here");
        let mut solution = Item::new("abcdefghjm", Kind::Solution, "Cache it");
        solution.order = String::from("a");
        store.save_based_on(solution, None).unwrap();
        assert!(kept_elsewhere(&data, &after, &store).is_empty(), "its folder is still there");
        fs::remove_dir_all(dir.path().join("before")).unwrap();
        assert_eq!(kept_elsewhere(&data, &after, &store), [(before.path.clone(), 1)]);
        assert_eq!(after.take_from(&data, &before.path).unwrap(), std::slice::from_ref(&name));
        assert_eq!(after.read(&name).unwrap(), Some(text));
        assert!(!private_path(&data, &before.path).exists());
        assert!(kept_elsewhere(&data, &after, &store).is_empty());
        after.remove(&name).unwrap();
        assert_eq!(after.read(&name).unwrap(), None);
    }
}
