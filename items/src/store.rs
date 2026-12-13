//! The store: every item of a project (or of the computer) read into memory, with an index of ids, kinds and tags,
//! writing only the file of an item that changed.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io;
use std::path::Path;

use crate::backend::{Backend, DirBackend};
use crate::item::{Item, split_file_name};
use crate::tags::{DEFAULT_QUICK_TAGS, Status, is_link_tag, normalize_tag};
use crate::{Kind, key_between};

/// The file beside the items holding the quick tags offered on the dashboard (a JSON list of strings).
pub const QUICK_TAGS_FILE: &str = "quick-tags.json";

/// What a file held when it was read or written: a hash of its text (64-bit FNV-1a). An edit keeps the version it
/// started from, so a save can tell the file changed underneath it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Version(pub u64);

impl Version {
    pub fn of(text: &str) -> Version {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for b in text.bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        Version(hash)
    }
}

/// An item's file changed on disk (a pull, another agent) after the edit being saved started from it. Nothing was
/// written: the person chooses, keeping theirs with [`Store::save_based_on`] given `theirs_version`, or the file's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Conflict {
    /// The edit that wasn't saved.
    pub mine: Item,
    /// What the file holds now: `None` when it was removed, or couldn't be read as an item.
    pub theirs: Option<Item>,
    /// The file's version now (`None` when removed), to save over it once the person chose theirs.
    pub theirs_version: Option<Version>,
}

/// One thing standing between a problem and its story (see [`Store::story_blockers`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StoryBlocker {
    /// It has no solutions yet.
    NoSolutions,
    /// A solution that's neither Done nor Cancelled.
    Unfinished(Item),
    /// An item that publishing would leave without what it belongs to (a task of another solution, say).
    LinkedOnlyHere(Item),
}

/// Why a store's change didn't happen.
#[derive(Debug)]
pub enum StoreError {
    Io(io::Error),
    /// No item has this id.
    NotFound(String),
    /// Stories are written only by publishing.
    ReadOnly(String),
    Conflict(Box<Conflict>),
    /// The problem still has a solution that isn't Done or Cancelled, or has none.
    NotPublishable(String),
    /// The item can't be kept as it is (an id that can't be a file name, or not a problem to publish).
    Invalid(String),
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Io(e) => write!(f, "{e}"),
            StoreError::NotFound(id) => write!(f, "No item {id}"),
            StoreError::ReadOnly(id) => write!(f, "Story {id} can't be changed"),
            StoreError::Conflict(c) => write!(f, "{} changed on disk", c.mine.name),
            StoreError::NotPublishable(why) => write!(f, "{why}"),
            StoreError::Invalid(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<io::Error> for StoreError {
    fn from(e: io::Error) -> StoreError {
        StoreError::Io(e)
    }
}

/// What the dashboard's toggles show. Kinds and statuses are either-or (an item has one of each); quick tags and other
/// tags must all be carried. An item carries a tag also when it's its own tag, so `problem:x` shows the problem and
/// what's linked to it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Filter {
    /// Kinds shown; none means every kind but Story (stories are listed apart).
    pub kinds: Vec<Kind>,
    /// Statuses shown; none means any, with or without one.
    pub statuses: Vec<Status>,
    pub quick: Vec<String>,
    pub tags: Vec<String>,
}

impl Filter {
    pub fn matches(&self, item: &Item) -> bool {
        let kind = if self.kinds.is_empty() {
            item.kind != Kind::Story
        } else {
            self.kinds.contains(&item.kind)
        };
        kind && (self.statuses.is_empty() || item.status().is_some_and(|s| self.statuses.contains(&s)))
            && self.quick.iter().chain(&self.tags).all(|t| item.has_tag(t))
    }

    /// The tags a new item made under this filter gets: its quick tags and other tags, and its status when only one
    /// is chosen.
    pub fn inherited_tags(&self) -> Vec<String> {
        let mut tags: Vec<String> = self.quick.iter().chain(&self.tags).map(|t| normalize_tag(t)).collect();
        if let [status] = self.statuses.as_slice() {
            tags.push(status.tag());
        }
        tags.retain(|t| !t.is_empty());
        tags
    }
}

/// What reading changed files again found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Reloaded {
    /// Ids of items added or changed.
    pub changed: Vec<String>,
    /// Ids of items whose files are gone (or no longer read as items).
    pub removed: Vec<String>,
    /// Whether the quick tags were read again.
    pub quick_tags: bool,
}

struct Entry {
    item: Item,
    version: Version,
}

#[derive(Default)]
struct Index {
    /// Id to file name.
    by_id: HashMap<String, String>,
    by_kind: HashMap<Kind, Vec<String>>,
    /// Tag to the files carrying it, own tags included, so a link tag finds both ends.
    by_tag: HashMap<String, BTreeSet<String>>,
}

/// A set of items kept by a backend.
pub struct Store {
    backend: Box<dyn Backend>,
    /// File name to its item.
    entries: BTreeMap<String, Entry>,
    index: Index,
    quick_tags: Option<Vec<String>>,
    problems: BTreeMap<String, String>,
}

impl Store {
    /// The items in a folder (a project's `.taskproxy/data/`), which needn't exist until the first save.
    pub fn open(dir: impl AsRef<Path>) -> io::Result<Store> {
        Store::with_backend(DirBackend::new(dir.as_ref()))
    }

    /// The items a backend keeps.
    pub fn with_backend(backend: impl Backend + 'static) -> io::Result<Store> {
        let mut store = Store {
            backend: Box::new(backend),
            entries: BTreeMap::new(),
            index: Index::default(),
            quick_tags: None,
            problems: BTreeMap::new(),
        };
        store.reload_all()?;
        Ok(store)
    }

    /// Files that couldn't be read as items, and why (a merge left markers in one, say).
    pub fn problems(&self) -> impl Iterator<Item = (&str, &str)> {
        self.problems.iter().map(|(f, why)| (f.as_str(), why.as_str()))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn get(&self, id: &str) -> Option<&Item> {
        self.entry(id).map(|e| &e.item)
    }

    /// The version of an item's file as last read or written; an edit keeps it to save with.
    pub fn version(&self, id: &str) -> Option<Version> {
        self.entry(id).map(|e| e.version)
    }

    fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.get(self.index.by_id.get(id)?)
    }

    /// Every item, in order.
    pub fn items(&self) -> Vec<&Item> {
        sorted(self.entries.values().map(|e| &e.item))
    }

    /// Items of one kind, in order.
    pub fn of_kind(&self, kind: Kind) -> Vec<&Item> {
        let files = self.index.by_kind.get(&kind).map_or(&[][..], Vec::as_slice);
        sorted(files.iter().filter_map(|f| self.entries.get(f)).map(|e| &e.item))
    }

    /// The dashboard's list: items the filter shows, in order.
    pub fn list(&self, filter: &Filter) -> Vec<&Item> {
        sorted(self.entries.values().map(|e| &e.item).filter(|i| filter.matches(i)))
    }

    /// Stories whose name or text holds `search` (any case); all of them for an empty search.
    pub fn stories(&self, search: &str) -> Vec<&Item> {
        let search = search.trim().to_lowercase();
        let found = |i: &&Item| {
            search.is_empty()
                || i.name.to_lowercase().contains(&search)
                || i.fields.iter().any(|(_, v)| v.to_lowercase().contains(&search))
        };
        sorted(self.of_kind(Kind::Story).into_iter().filter(found))
    }

    /// Items carrying a tag, or whose own tag it is, in order.
    pub fn tagged(&self, tag: &str) -> Vec<&Item> {
        let tag = normalize_tag(tag);
        let files = self.index.by_tag.get(&tag);
        sorted(
            files
                .into_iter()
                .flatten()
                .filter_map(|f| self.entries.get(f))
                .map(|e| &e.item),
        )
    }

    /// Items carrying this item's own tag: a problem's solutions, a solution's tasks.
    pub fn linked_to(&self, id: &str) -> Vec<&Item> {
        let Some(item) = self.get(id) else { return Vec::new() };
        let own = item.own_tag();
        self.tagged(&own)
            .into_iter()
            .filter(|i| i.id != id && i.tags.contains(&own))
            .collect()
    }

    /// Items whose own tag this item carries: a solution's problem, a task's solution.
    pub fn links_of(&self, id: &str) -> Vec<&Item> {
        let Some(item) = self.get(id) else { return Vec::new() };
        let linked = item
            .tags
            .iter()
            .filter(|t| is_link_tag(t))
            .flat_map(|t| self.tagged(t))
            .filter(|i| i.id != id && item.tags.contains(&i.own_tag()));
        let mut seen = BTreeSet::new();
        sorted(linked.filter(|i| seen.insert(i.id.clone())))
    }

    /// A problem's solutions: the solutions carrying its tag.
    pub fn solutions_of(&self, problem_id: &str) -> Vec<&Item> {
        self.linked_to(problem_id)
            .into_iter()
            .filter(|i| i.kind == Kind::Solution)
            .collect()
    }

    /// A solution's tasks: the tasks carrying its tag, the work done for it.
    pub fn tasks_of(&self, solution_id: &str) -> Vec<&Item> {
        self.linked_to(solution_id).into_iter().filter(|i| i.kind == Kind::Task).collect()
    }

    /// A problem's solutions with their tasks: what publishing it writes into its story and removes.
    pub fn story_parts(&self, problem_id: &str) -> Vec<&Item> {
        let mut parts: Vec<&Item> = Vec::new();
        for s in self.solutions_of(problem_id) {
            parts.push(s);
            for t in self.tasks_of(&s.id) {
                if !parts.iter().any(|p| p.id == t.id) {
                    parts.push(t);
                }
            }
        }
        parts
    }

    /// A solution's problems (usually one): the problems whose tag it carries.
    pub fn problems_of(&self, solution_id: &str) -> Vec<&Item> {
        self.links_of(solution_id)
            .into_iter()
            .filter(|i| i.kind == Kind::Problem)
            .collect()
    }

    /// Whether an item lacks what its kind needs: a solution carrying no tag of a problem kept here, or a task none of
    /// a solution kept here.
    pub fn lacks_link(&self, item: &Item) -> bool {
        item.kind.needs_link() && !is_linked(item, &link_targets(self.entries.values().map(|e| &e.item)))
    }

    /// The items that would be left without what they belong to (a solution's problem, a task's solution), were
    /// `changed` saved and the items with the ids in `removed` removed: any changed item that needs one and has none,
    /// and any item linked now that would lose its link (what it belongs to removed, or no longer of that kind). An item already without a link that the change
    /// doesn't touch isn't counted, so it can still be moved.
    pub fn left_unlinked(&self, changed: &[Item], removed: &[&str]) -> Vec<Item> {
        let now: Vec<&Item> = self.entries.values().map(|e| &e.item).collect();
        let after: Vec<&Item> = now
            .iter()
            .copied()
            .filter(|i| !removed.contains(&i.id.as_str()) && !changed.iter().any(|c| c.id == i.id))
            .chain(changed.iter())
            .collect();
        let (targets_now, targets_after) = (link_targets(now.iter().copied()), link_targets(after.iter().copied()));
        let mut left: Vec<Item> = after
            .into_iter()
            .filter(|i| i.kind.needs_link() && !is_linked(i, &targets_after))
            .filter(|i| changed.iter().any(|c| c.id == i.id) || self.get(&i.id).is_some_and(|before| is_linked(before, &targets_now)))
            .cloned()
            .collect();
        left.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
        left
    }

    /// The quick tags the dashboard offers: the saved set, else `bug` and `blocked`.
    pub fn quick_tags(&self) -> Vec<String> {
        self.quick_tags
            .clone()
            .unwrap_or_else(|| DEFAULT_QUICK_TAGS.map(str::to_string).to_vec())
    }

    /// Saves the quick tags offered (normalized, plain words only, each once).
    pub fn set_quick_tags(&mut self, tags: &[String]) -> io::Result<()> {
        let mut kept: Vec<String> = Vec::new();
        for tag in tags.iter().map(|t| normalize_tag(t)) {
            if crate::is_quick_tag(&tag) && !kept.contains(&tag) {
                kept.push(tag);
            }
        }
        let text = serde_json::to_string_pretty(&kept).expect("strings") + "\n";
        self.backend.write(QUICK_TAGS_FILE, &text)?;
        self.quick_tags = Some(kept);
        Ok(())
    }

    /// A new item, not yet saved: a fresh id no item here has, last in order, with the tags of the filter it was made
    /// under (see [`Filter::inherited_tags`]), so a solution made while looking at a problem is linked to it.
    pub fn new_item(&self, kind: Kind, name: &str, inherit_tags: &[String], now: &str) -> Item {
        let mut id = crate::new_id();
        while self.index.by_id.contains_key(&id) {
            id = crate::new_id();
        }
        let mut item = Item::new(id, kind, name.trim());
        let last = self.entries.values().map(|e| e.item.order.as_str()).max();
        item.order = key_between(last, None);
        item.created = now.to_string();
        item.updated = now.to_string();
        for tag in inherit_tags {
            item.add_tag(tag);
        }
        item
    }

    /// Saves an item edited from the version the store holds. See [`Store::save_based_on`].
    pub fn save(&mut self, item: Item) -> Result<(), StoreError> {
        let base = self.version(&item.id);
        self.save_based_on(item, base)
    }

    /// Saves an item edited from `base` (`None` for a new item), writing only its file. If the file isn't at `base`
    /// any more (changed or removed on disk), nothing is written and the result is a [`Conflict`] with both versions.
    /// Stories are refused.
    pub fn save_based_on(&mut self, item: Item, base: Option<Version>) -> Result<(), StoreError> {
        if item.kind.is_read_only() {
            return Err(StoreError::ReadOnly(item.id));
        }
        self.write_item(item, base)
    }

    fn write_item(&mut self, item: Item, base: Option<Version>) -> Result<(), StoreError> {
        if !crate::id::is_valid_id(&item.id) {
            return Err(StoreError::Invalid(format!("{:?} can't be an item's id", item.id)));
        }
        let old_file = self.index.by_id.get(&item.id).cloned();
        let file = item.file_name();
        let at = old_file.clone().unwrap_or_else(|| file.clone());
        let disk = self.backend.read(&at)?;
        let disk_version = disk.as_deref().map(Version::of);
        if disk_version != base {
            let theirs = disk.and_then(|text| Item::parse(&text, Some(&at)).ok());
            return Err(StoreError::Conflict(Box::new(Conflict {
                mine: item,
                theirs,
                theirs_version: disk_version,
            })));
        }
        if old_file.as_deref() == Some(file.as_str()) && self.entries.get(&file).is_some_and(|e| e.item == item) {
            return Ok(());
        }
        let text = item.to_markdown();
        self.backend.write(&file, &text)?;
        if let Some(old) = old_file.filter(|old| *old != file) {
            // Its kind changed, so its file name did.
            self.backend.remove(&old)?;
            self.entries.remove(&old);
        }
        self.problems.remove(&file);
        self.entries.insert(
            file,
            Entry {
                item,
                version: Version::of(&text),
            },
        );
        self.reindex();
        Ok(())
    }

    /// A conflict when an item's file isn't the version last read or written any more (changed on disk by a pull or
    /// an agent, and not read again yet): what removing it would lose.
    fn unchanged_on_disk(&self, id: &str) -> Result<(), StoreError> {
        let file = self.index.by_id.get(id).ok_or_else(|| StoreError::NotFound(id.to_string()))?;
        let entry = self.entries.get(file).ok_or_else(|| StoreError::NotFound(id.to_string()))?;
        let disk = self.backend.read(file)?;
        let disk_version = disk.as_deref().map(Version::of);
        if disk_version == Some(entry.version) || disk.is_none() {
            return Ok(());
        }
        Err(StoreError::Conflict(Box::new(Conflict {
            mine: entry.item.clone(),
            theirs: disk.and_then(|text| Item::parse(&text, Some(file)).ok()),
            theirs_version: disk_version,
        })))
    }

    /// Removes an item's file, returning the item. A file changed on disk since it was read is a conflict, never
    /// removed unseen.
    pub fn delete(&mut self, id: &str) -> Result<Item, StoreError> {
        self.unchanged_on_disk(id)?;
        let file = self
            .index
            .by_id
            .get(id)
            .cloned()
            .ok_or_else(|| StoreError::NotFound(id.to_string()))?;
        self.backend.remove(&file)?;
        let entry = self.entries.remove(&file).expect("indexed");
        self.reindex();
        Ok(entry.item)
    }

    /// Moves an item between two others (by id; `None` for the start or end of the list), changing only its order and
    /// writing only its file. Returns its new sort key.
    pub fn move_between(&mut self, id: &str, above: Option<&str>, below: Option<&str>) -> Result<String, StoreError> {
        let order_of = |other: Option<&str>| -> Result<Option<String>, StoreError> {
            other
                .map(|o| {
                    self.get(o)
                        .map(|i| i.order.clone())
                        .ok_or_else(|| StoreError::NotFound(o.to_string()))
                })
                .transpose()
        };
        let (a, b) = (order_of(above)?, order_of(below)?);
        let mut item = self
            .get(id)
            .cloned()
            .ok_or_else(|| StoreError::NotFound(id.to_string()))?;
        if item.kind.is_read_only() {
            return Err(StoreError::ReadOnly(item.id));
        }
        item.order = key_between(a.as_deref(), b.as_deref());
        let order = item.order.clone();
        self.save(item)?;
        Ok(order)
    }

    /// Renames an item, and moves its own tag on every item linked to it to the new name, so links follow. Returns
    /// the ids of the other items changed.
    pub fn rename(&mut self, id: &str, name: &str, now: &str) -> Result<Vec<String>, StoreError> {
        let mut item = self
            .get(id)
            .cloned()
            .ok_or_else(|| StoreError::NotFound(id.to_string()))?;
        let old_tag = item.own_tag();
        item.name = name.trim().to_string();
        item.updated = now.to_string();
        let new_tag = item.own_tag();
        self.save(item)?;
        let mut changed = Vec::new();
        if new_tag != old_tag {
            let linked: Vec<Item> = self
                .tagged(&old_tag)
                .into_iter()
                .filter(|i| i.id != id)
                .cloned()
                .collect();
            for mut other in linked {
                if other.kind.is_read_only() {
                    continue;
                }
                other.remove_tag(&old_tag);
                other.add_tag(&new_tag);
                changed.push(other.id.clone());
                self.save(other)?;
            }
        }
        Ok(changed)
    }

    /// Reads again the files a watcher says changed (any path; those not this store's are skipped).
    pub fn reload_changed<P: AsRef<Path>>(&mut self, paths: impl IntoIterator<Item = P>) -> io::Result<Reloaded> {
        let names: Vec<String> = paths
            .into_iter()
            .filter_map(|p| self.backend.name_for(p.as_ref()))
            .collect();
        self.reload_names(names)
    }

    /// Reads every file again, finding any added or removed.
    pub fn reload_all(&mut self) -> io::Result<Reloaded> {
        let mut names: BTreeSet<String> = self.backend.list()?.into_iter().collect();
        names.extend(self.entries.keys().cloned());
        names.insert(QUICK_TAGS_FILE.to_string());
        self.reload_names(names)
    }

    /// Reads these files again: one changed since read or written is read anew, one gone is dropped.
    pub fn reload_names(&mut self, names: impl IntoIterator<Item = String>) -> io::Result<Reloaded> {
        let mut out = Reloaded::default();
        for name in names {
            if name == QUICK_TAGS_FILE {
                self.quick_tags = self
                    .backend
                    .read(&name)?
                    .and_then(|text| serde_json::from_str::<Vec<String>>(&text).ok());
                out.quick_tags = true;
                continue;
            }
            if split_file_name(&name).is_none() {
                continue;
            }
            let Some(text) = self.backend.read(&name)? else {
                self.problems.remove(&name);
                if let Some(gone) = self.entries.remove(&name) {
                    out.removed.push(gone.item.id);
                }
                continue;
            };
            let version = Version::of(&text);
            if self.entries.get(&name).is_some_and(|e| e.version == version) {
                continue;
            }
            match Item::parse(&text, Some(&name)) {
                Ok(item) => {
                    self.problems.remove(&name);
                    out.changed.push(item.id.clone());
                    self.entries.insert(name, Entry { item, version });
                }
                Err(e) => {
                    if let Some(gone) = self.entries.remove(&name) {
                        out.removed.push(gone.item.id);
                    }
                    self.problems.insert(name, e.0);
                }
            }
        }
        self.reindex();
        Ok(out)
    }

    fn reindex(&mut self) {
        let mut index = Index::default();
        for (file, entry) in &self.entries {
            let item = &entry.item;
            if let Some(other) = index.by_id.insert(item.id.clone(), file.clone()) {
                // Two files with one id (a copy): the later name wins, and the other is said.
                self.problems.insert(other, format!("{} has the same id", file));
            }
            index.by_kind.entry(item.kind).or_default().push(file.clone());
            for tag in item.tags.iter().cloned().chain([item.own_tag()]) {
                index.by_tag.entry(tag).or_default().insert(file.clone());
            }
        }
        self.index = index;
    }

    /// Whether a problem can be published as a story: nothing [stands in its way](Store::story_blockers).
    pub fn publishable(&self, problem_id: &str) -> bool {
        self.get(problem_id).is_some_and(|p| p.kind == Kind::Problem) && self.story_blockers(problem_id).is_empty()
    }

    /// What stands between a problem and its story, in the order to see to it: no solutions yet, each solution and
    /// each of their tasks not Done or Cancelled, and each item that publishing would leave without what it belongs to
    /// (a task of another solution, say). Empty for a problem ready to publish (and for anything not a problem).
    pub fn story_blockers(&self, problem_id: &str) -> Vec<StoryBlocker> {
        let Some(problem) = self.get(problem_id).filter(|p| p.kind == Kind::Problem) else { return Vec::new() };
        let solutions = self.solutions_of(problem_id);
        let mut blockers = Vec::new();
        if solutions.is_empty() {
            blockers.push(StoryBlocker::NoSolutions);
        }
        let parts = self.story_parts(problem_id);
        for s in &parts {
            if !matches!(s.status(), Some(Status::Done | Status::Cancelled)) {
                blockers.push(StoryBlocker::Unfinished((*s).clone()));
            }
        }
        let mut removed: Vec<&str> = parts.iter().map(|s| s.id.as_str()).collect();
        removed.push(problem.id.as_str());
        for item in self.left_unlinked(&[], &removed) {
            blockers.push(StoryBlocker::LinkedOnlyHere(item));
        }
        blockers
    }

    /// The story publishing a problem would write, for the dialog's preview: the problem's fields under Problem, and
    /// each solution with its fields under Implemented (Done) or Dropped (Cancelled).
    pub fn story_preview(&self, problem_id: &str, now: &str) -> Result<Item, StoreError> {
        let problem = self
            .get(problem_id)
            .ok_or_else(|| StoreError::NotFound(problem_id.to_string()))?;
        if problem.kind != Kind::Problem {
            return Err(StoreError::Invalid(format!("{} isn't a problem", problem.name)));
        }
        if !self.publishable(problem_id) {
            return Err(StoreError::NotPublishable(format!(
                "{} needs solutions, each Done or Cancelled, before it's published",
                problem.name
            )));
        }
        let solutions = self.solutions_of(problem_id);
        let mut story = self.new_item(Kind::Story, &problem.name, &[], now);
        story.order = problem.order.clone();
        story.tags = problem
            .tags
            .iter()
            .filter(|t| Status::from_tag(t).is_none())
            .cloned()
            .collect();
        story.add_tag(&problem.own_tag());
        for s in &solutions {
            for tag in s.tags.iter().filter(|t| is_link_tag(t) && !t.starts_with("problem:")) {
                story.add_tag(tag);
            }
        }
        let mut problem_text = Vec::new();
        if !problem.preamble.is_empty() {
            problem_text.push(problem.preamble.clone());
        }
        for (name, value) in &problem.fields {
            problem_text.push(format!("### {name}\n\n{value}"));
        }
        story.set_field("Problem", &problem_text.join("\n\n"));
        let section = |status: Status| {
            let parts: Vec<String> = solutions
                .iter()
                .filter(|s| s.status() == Some(status))
                .map(|s| {
                    let mut text = format!("### {}", s.name);
                    for (name, value) in &s.fields {
                        text.push_str(&format!("\n\n#### {name}\n\n{value}"));
                    }
                    let tasks = self.tasks_of(&s.id);
                    if !tasks.is_empty() {
                        text.push_str("\n\n#### Tasks\n");
                        for t in tasks {
                            let status = t.status().map_or("", |st| st.label());
                            let summary = t.field("Summary").and_then(|v| v.lines().find(|l| !l.trim().is_empty())).map(|l| format!(": {}", l.trim())).unwrap_or_default();
                            text.push_str(&format!("\n- **{}** ({status}){summary}", t.name));
                        }
                    }
                    text
                })
                .collect();
            parts.join("\n\n")
        };
        story.set_field("Implemented", &section(Status::Done));
        story.set_field("Dropped", &section(Status::Cancelled));
        let ids: Vec<String> = solutions
            .iter()
            .map(|s| serde_json::to_string(&s.id).expect("a string"))
            .collect();
        story.extra.push((
            "problem".into(),
            format!(" {}", serde_json::to_string(&problem.id).expect("a string")),
        ));
        story.extra.push(("solutions".into(), format!(" [{}]", ids.join(", "))));
        let tasks: Vec<String> = self
            .story_parts(problem_id)
            .iter()
            .filter(|i| i.kind == Kind::Task)
            .map(|t| serde_json::to_string(&t.id).expect("a string"))
            .collect();
        if !tasks.is_empty() {
            story.extra.push(("tasks".into(), format!(" [{}]", tasks.join(", "))));
        }
        Ok(story)
    }

    /// Publishes a problem: writes its story, then removes the problem's, its solutions' and their tasks' files (git history keeps
    /// them). Returns the story. One of those files changed on disk since it was read is a conflict, and nothing is
    /// written: the story would tell the old one, and removing it would lose the new.
    pub fn publish(&mut self, problem_id: &str, now: &str) -> Result<Item, StoreError> {
        let story = self.story_preview(problem_id, now)?;
        let solutions: Vec<String> = self.story_parts(problem_id).iter().map(|s| s.id.clone()).collect();
        for id in solutions.iter().map(String::as_str).chain([problem_id]) {
            self.unchanged_on_disk(id)?;
        }
        self.write_item(story.clone(), None)?;
        for id in solutions.iter().map(String::as_str).chain([problem_id]) {
            self.delete(id)?;
        }
        Ok(story)
    }
}

/// The own tags of the items among `items` that something may belong to (problems and solutions), with their kinds.
fn link_targets<'a>(items: impl Iterator<Item = &'a Item>) -> HashMap<String, Kind> {
    items.filter(|i| matches!(i.kind, Kind::Problem | Kind::Solution)).map(|i| (i.own_tag(), i.kind)).collect()
}

/// Whether an item carries the tag of one kept of the kind it belongs to.
fn is_linked(item: &Item, targets: &HashMap<String, Kind>) -> bool {
    let Some(wanted) = item.kind.belongs_to() else { return true };
    item.tags.iter().any(|t| targets.get(t) == Some(&wanted))
}

fn sorted<'a>(items: impl Iterator<Item = &'a Item>) -> Vec<&'a Item> {
    let mut items: Vec<&Item> = items.collect();
    items.sort_by(|a, b| a.order.cmp(&b.order).then_with(|| a.id.cmp(&b.id)));
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::MemoryBackend;
    use crate::backend::tests::TempDir;

    const NOW: &str = "2026-12-08T10:00:00Z";
    const LATER: &str = "2026-12-08T11:00:00Z";

    fn tags(list: &[&str]) -> Vec<String> {
        list.iter().map(|t| t.to_string()).collect()
    }

    fn add(store: &mut Store, kind: Kind, name: &str, with: &[&str]) -> String {
        let mut item = store.new_item(kind, name, &tags(with), NOW);
        item.set_field("Summary", &format!("About {name}."));
        let id = item.id.clone();
        store.save(item).unwrap();
        id
    }

    fn files_in(dir: &Path) -> BTreeMap<String, String> {
        std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap())
            .map(|e| {
                (
                    e.file_name().into_string().unwrap(),
                    std::fs::read_to_string(e.path()).unwrap(),
                )
            })
            .collect()
    }

    #[test]
    fn items_saved_in_a_folder_read_back_the_same() {
        let temp = TempDir::new();
        let dir = temp.0.join(".taskproxy").join("data");
        let mut store = Store::open(&dir).unwrap();
        assert!(store.is_empty());
        let problem = add(&mut store, Kind::Problem, "Slow start", &["bug", "status:concept"]);
        let solution = add(
            &mut store,
            Kind::Solution,
            "Read projects lazily",
            &["problem:slow-start"],
        );
        let mut item = store.get(&problem).unwrap().clone();
        item.set_field("How", "Open the app with 40 projects.\n\n## Steps\n\n1. Wait");
        store.save(item).unwrap();
        let again = Store::open(&dir).unwrap();
        assert_eq!(again.len(), 2);
        assert_eq!(again.get(&problem), store.get(&problem));
        assert_eq!(again.get(&solution), store.get(&solution));
        assert_eq!(again.problems().count(), 0);
        let names: Vec<String> = files_in(&dir).into_keys().collect();
        assert_eq!(
            names,
            [format!("problem-{problem}.md"), format!("solution-{solution}.md")]
        );
    }

    #[test]
    fn new_items_get_unique_ids_and_go_last() {
        let mut store = Store::with_backend(MemoryBackend::new()).unwrap();
        let mut ids = BTreeSet::new();
        let mut last = String::new();
        for n in 0..300 {
            let item = store.new_item(Kind::Task, &format!("Task {n}"), &[], NOW);
            assert!(item.order > last);
            last = item.order.clone();
            assert!(ids.insert(item.id.clone()));
            store.save(item).unwrap();
        }
        assert_eq!(store.len(), 300);
    }

    #[test]
    fn moving_an_item_writes_only_its_file() {
        let temp = TempDir::new();
        let mut store = Store::open(&temp.0).unwrap();
        let ids: Vec<String> = (0..5)
            .map(|n| add(&mut store, Kind::Task, &format!("Task {n}"), &[]))
            .collect();
        let before = files_in(&temp.0);
        let order = store.move_between(&ids[4], Some(&ids[0]), Some(&ids[1])).unwrap();
        let after = files_in(&temp.0);
        let changed: Vec<&String> = after.keys().filter(|k| before.get(*k) != after.get(*k)).collect();
        assert_eq!(changed, [&format!("task-{}.md", ids[4])]);
        assert!(after[changed[0].as_str()].contains(&format!("order: \"{order}\"")));
        let listed: Vec<&str> = store.items().iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            listed,
            [&ids[0], &ids[4], &ids[1], &ids[2], &ids[3]].map(String::as_str)
        );
        // To the very start and end too.
        store.move_between(&ids[3], None, Some(&ids[0])).unwrap();
        store.move_between(&ids[0], Some(&ids[2]), None).unwrap();
        let listed: Vec<&str> = store.items().iter().map(|i| i.id.as_str()).collect();
        assert_eq!(
            listed,
            [&ids[3], &ids[4], &ids[1], &ids[2], &ids[0]].map(String::as_str)
        );
    }

    #[test]
    fn saving_unchanged_writes_nothing() {
        let memory = MemoryBackend::new();
        let mut store = Store::with_backend(memory.clone()).unwrap();
        let id = add(&mut store, Kind::Task, "Once", &[]);
        let item = store.get(&id).unwrap().clone();
        store.save(item).unwrap();
        assert_eq!(memory.writes(), [format!("task-{id}.md")]);
    }

    #[test]
    fn a_status_tag_replaces_another_in_the_store() {
        let mut store = Store::with_backend(MemoryBackend::new()).unwrap();
        let id = add(
            &mut store,
            Kind::Solution,
            "Fix",
            &["status:planned", "status:in-progress"],
        );
        assert_eq!(store.get(&id).unwrap().tags, ["status:in-progress"]);
        let mut item = store.get(&id).unwrap().clone();
        item.add_tag("status:done");
        store.save(item).unwrap();
        assert_eq!(store.tagged("status:in-progress").len(), 0);
        assert_eq!(store.tagged("status:done").len(), 1);
    }

    #[test]
    fn an_edit_of_a_file_changed_on_disk_is_a_conflict() {
        let memory = MemoryBackend::new();
        let mut store = Store::with_backend(memory.clone()).unwrap();
        let id = add(&mut store, Kind::Problem, "Crash", &[]);
        let file = format!("problem-{id}.md");
        let base = store.version(&id);
        let mut mine = store.get(&id).unwrap().clone();
        mine.set_field("Who", "Me.");
        // Someone else's change lands on disk before the edit is saved.
        let mut theirs = mine.clone();
        theirs.set_field("Who", "Them.");
        memory.put(&file, &theirs.to_markdown());
        let Err(StoreError::Conflict(conflict)) = store.save_based_on(mine.clone(), base) else {
            panic!("expected a conflict");
        };
        assert_eq!(conflict.mine, mine);
        assert_eq!(conflict.theirs.as_ref(), Some(&theirs));
        assert_eq!(memory.files()[&file], theirs.to_markdown());
        // Still a conflict after the watcher read theirs in, since the edit started from the old version.
        store.reload_changed([Path::new(&file)]).unwrap();
        assert_eq!(store.get(&id), Some(&theirs));
        assert!(matches!(
            store.save_based_on(mine.clone(), base),
            Err(StoreError::Conflict(_))
        ));
        // Keeping mine, knowingly.
        store.save_based_on(mine.clone(), conflict.theirs_version).unwrap();
        assert_eq!(memory.files()[&file], mine.to_markdown());
        // Removed on disk: also a conflict, with nothing on their side.
        memory.take(&file);
        let Err(StoreError::Conflict(conflict)) = store.save(theirs) else {
            panic!("expected a conflict")
        };
        assert_eq!((conflict.theirs, conflict.theirs_version), (None, None));
    }

    #[test]
    fn reload_changed_reads_edits_and_removals() {
        let temp = TempDir::new();
        let mut store = Store::open(&temp.0).unwrap();
        let a = add(&mut store, Kind::Task, "A", &[]);
        let b = add(&mut store, Kind::Task, "B", &[]);
        let path_a = temp.0.join(format!("task-{a}.md"));
        let path_b = temp.0.join(format!("task-{b}.md"));
        let text = std::fs::read_to_string(&path_a)
            .unwrap()
            .replace("About A.", "About A, edited by a pull.");
        std::fs::write(&path_a, text).unwrap();
        std::fs::remove_file(&path_b).unwrap();
        let mut c = Item::new("c0ffee", Kind::Problem, "Written by an agent");
        c.set_field("Summary", "By hand.");
        std::fs::write(temp.0.join(c.file_name()), c.to_markdown()).unwrap();
        std::fs::write(temp.0.join("task-broken.md"), "<<<<<<< HEAD\n").unwrap();
        let other = TempDir::new();
        let reloaded = store
            .reload_changed([
                path_a.clone(),
                path_b,
                temp.0.join(c.file_name()),
                temp.0.join("task-broken.md"),
                other.0.join("task-x.md"),
            ])
            .unwrap();
        assert_eq!(reloaded.changed, [a.clone(), "c0ffee".to_string()]);
        assert_eq!(reloaded.removed, std::slice::from_ref(&b));
        assert_eq!(
            store.get(&a).unwrap().field("Summary"),
            Some("About A, edited by a pull.")
        );
        assert!(store.get(&b).is_none());
        assert_eq!(store.get("c0ffee"), Some(&c));
        assert_eq!(store.problems().map(|(f, _)| f).collect::<Vec<_>>(), ["task-broken.md"]);
        // Unchanged files read again change nothing.
        assert_eq!(store.reload_changed([path_a]).unwrap(), Reloaded::default());
    }

    #[test]
    fn links_are_found_from_both_ends() {
        let mut store = Store::with_backend(MemoryBackend::new()).unwrap();
        let feature = add(&mut store, Kind::Problem, "Remote Connections", &[]);
        let problem = add(
            &mut store,
            Kind::Problem,
            "Account shows twice",
            &["problem:remote-connections"],
        );
        let s1 = add(
            &mut store,
            Kind::Solution,
            "Dedupe accounts",
            &["problem:account-shows-twice"],
        );
        let s2 = add(
            &mut store,
            Kind::Solution,
            "Key by id",
            &["problem:account-shows-twice", "person:erik"],
        );
        let ids = |items: Vec<&Item>| items.into_iter().map(|i| i.id.clone()).collect::<Vec<_>>();
        assert_eq!(ids(store.solutions_of(&problem)), [s1.clone(), s2.clone()]);
        assert_eq!(ids(store.problems_of(&s2)), std::slice::from_ref(&problem));
        assert_eq!(ids(store.linked_to(&feature)), std::slice::from_ref(&problem));
        assert_eq!(ids(store.links_of(&problem)), std::slice::from_ref(&feature));
        assert_eq!(ids(store.tagged("person:Erik")), std::slice::from_ref(&s2));
        // Renaming the problem moves its tag on its solutions.
        let changed = store.rename(&problem, "Account listed twice", LATER).unwrap();
        assert_eq!(changed.len(), 2);
        assert_eq!(ids(store.solutions_of(&problem)), [s1, s2]);
    }

    #[test]
    fn the_filter_shows_and_hides_what_it_should() {
        let mut store = Store::with_backend(MemoryBackend::new()).unwrap();
        let p = add(&mut store, Kind::Problem, "Crash", &["status:concept", "bug"]);
        let s = add(
            &mut store,
            Kind::Solution,
            "Guard",
            &["status:in-progress", "problem:crash", "bug"],
        );
        let t = add(&mut store, Kind::Task, "Tidy", &["blocked"]);
        let f = add(&mut store, Kind::Problem, "Start", &[]);
        let mut story = Item::new("st1", Kind::Story, "Old");
        story.set_field("Problem", "Long ago.");
        store.write_item(story, None).unwrap();
        let shown = |filter: Filter| store.list(&filter).iter().map(|i| i.id.clone()).collect::<Vec<_>>();
        assert_eq!(shown(Filter::default()), [p.clone(), s.clone(), t.clone(), f.clone()]);
        assert_eq!(
            shown(Filter {
                kinds: vec![Kind::Task, Kind::Problem],
                ..Filter::default()
            }),
            [p.clone(), t.clone(), f]
        );
        assert_eq!(
            shown(Filter {
                statuses: vec![Status::Concept, Status::InProgress],
                ..Filter::default()
            }),
            [p.clone(), s.clone()]
        );
        assert_eq!(
            shown(Filter {
                quick: tags(&["BUG"]),
                ..Filter::default()
            }),
            [p.clone(), s.clone()]
        );
        assert_eq!(
            shown(Filter {
                quick: tags(&["bug", "blocked"]),
                ..Filter::default()
            }),
            Vec::<String>::new()
        );
        assert_eq!(
            shown(Filter {
                tags: tags(&["problem:crash"]),
                ..Filter::default()
            }),
            [p, s.clone()]
        );
        assert_eq!(
            shown(Filter {
                kinds: vec![Kind::Solution],
                tags: tags(&["problem:crash"]),
                ..Filter::default()
            }),
            [s]
        );
        assert_eq!(store.stories("").len(), 1);
        assert_eq!(store.stories("long AGO").len(), 1);
        assert_eq!(store.stories("never").len(), 0);
    }

    #[test]
    fn a_new_item_gets_the_filters_tags() {
        let store = Store::with_backend(MemoryBackend::new()).unwrap();
        let filter = Filter {
            kinds: vec![Kind::Solution],
            statuses: vec![Status::Planned],
            quick: tags(&["Bug"]),
            tags: tags(&["problem:Crash on start"]),
        };
        let item = store.new_item(Kind::Solution, "Guard", &filter.inherited_tags(), NOW);
        assert_eq!(item.tags, ["bug", "problem:crash-on-start", "status:planned"]);
        // Two statuses chosen say nothing about the new item's.
        let two = Filter {
            statuses: vec![Status::Planned, Status::Done],
            ..Filter::default()
        };
        assert!(two.inherited_tags().is_empty());
        // Made under its own tag, an item doesn't carry it.
        let own = store.new_item(Kind::Problem, "Crash on start", &tags(&["problem:crash-on-start"]), NOW);
        assert!(own.tags.is_empty());
    }

    #[test]
    fn quick_tags_default_and_are_kept() {
        let memory = MemoryBackend::new();
        let mut store = Store::with_backend(memory.clone()).unwrap();
        assert_eq!(store.quick_tags(), ["bug", "blocked"]);
        store
            .set_quick_tags(&tags(&["Bug", "needs design", "status:done", "bug"]))
            .unwrap();
        assert_eq!(store.quick_tags(), ["bug", "needs-design"]);
        let again = Store::with_backend(memory).unwrap();
        assert_eq!(again.quick_tags(), ["bug", "needs-design"]);
    }

    #[test]
    fn publishing_writes_the_story_and_removes_the_rest() {
        let memory = MemoryBackend::new();
        let mut store = Store::with_backend(memory.clone()).unwrap();
        let problem = add(
            &mut store,
            Kind::Problem,
            "Crash",
            &["status:concept", "problem:start", "bug"],
        );
        let mut item = store.get(&problem).unwrap().clone();
        item.set_field("Who", "Everyone.");
        store.save(item).unwrap();
        let built = add(
            &mut store,
            Kind::Solution,
            "Guard",
            &["problem:crash", "status:in-progress"],
        );
        let dropped = add(
            &mut store,
            Kind::Solution,
            "Rewrite",
            &["problem:crash", "status:cancelled"],
        );
        let other = add(&mut store, Kind::Task, "Unrelated", &[]);
        assert!(!store.publishable(&problem));
        assert!(matches!(
            store.publish(&problem, LATER),
            Err(StoreError::NotPublishable(_))
        ));
        let mut item = store.get(&built).unwrap().clone();
        item.set_status(Some(Status::Done));
        item.set_field("Testing", "A regression test.");
        store.save(item).unwrap();
        assert!(store.publishable(&problem));
        let story = store.publish(&problem, LATER).unwrap();
        assert_eq!(story.kind, Kind::Story);
        assert_eq!(story.name, "Crash");
        assert_eq!(story.created, LATER);
        assert!(story.has_tag("problem:crash") && story.has_tag("problem:start") && story.has_tag("bug"));
        assert_eq!(story.status(), None);
        assert_eq!(
            story.field("Problem"),
            Some("### Summary\n\nAbout Crash.\n\n### Who\n\nEveryone.")
        );
        assert_eq!(
            story.field("Implemented"),
            Some("### Guard\n\n#### Summary\n\nAbout Guard.\n\n#### Testing\n\nA regression test.")
        );
        assert_eq!(
            story.field("Dropped"),
            Some("### Rewrite\n\n#### Summary\n\nAbout Rewrite.")
        );
        let files: Vec<String> = memory.files().into_keys().collect();
        assert_eq!(files, [format!("story-{}.md", story.id), format!("task-{other}.md")]);
        assert!(store.get(&problem).is_none() && store.get(&built).is_none() && store.get(&dropped).is_none());
        let read = Store::with_backend(memory).unwrap();
        assert_eq!(read.get(&story.id), Some(&story));
        // Stories are read-only.
        let mut edited = story.clone();
        edited.set_field("Dropped", "");
        assert!(matches!(store.save(edited), Err(StoreError::ReadOnly(_))));
        assert!(matches!(
            store.move_between(&story.id, None, None),
            Err(StoreError::ReadOnly(_))
        ));
    }

    #[test]
    fn a_problem_with_no_solutions_isnt_publishable() {
        let mut store = Store::with_backend(MemoryBackend::new()).unwrap();
        let problem = add(&mut store, Kind::Problem, "Alone", &[]);
        let task = add(&mut store, Kind::Task, "Not a problem", &[]);
        assert!(!store.publishable(&problem));
        assert!(!store.publishable(&task));
        assert!(!store.publishable("missing"));
    }

    #[test]
    fn deleting_removes_the_file() {
        let memory = MemoryBackend::new();
        let mut store = Store::with_backend(memory.clone()).unwrap();
        let id = add(&mut store, Kind::Task, "Gone", &[]);
        assert_eq!(store.delete(&id).unwrap().name, "Gone");
        assert!(memory.files().is_empty());
        assert!(matches!(store.delete(&id), Err(StoreError::NotFound(_))));
    }

    /// An item whose file changed on disk since it was read (a pull, an agent) is never removed unseen, by a delete
    /// or by publishing: it's a conflict showing what's there, and nothing is written or removed.
    #[test]
    fn a_file_changed_on_disk_is_never_deleted_or_published_away() {
        let memory = MemoryBackend::new();
        let mut store = Store::with_backend(memory.clone()).unwrap();
        let task = add(&mut store, Kind::Task, "Edited elsewhere", &[]);
        let file = format!("task-{task}.md");
        let mut theirs = store.get(&task).unwrap().clone();
        theirs.set_field("Notes", "Written by an agent.");
        memory.put(&file, &theirs.to_markdown());
        let Err(StoreError::Conflict(conflict)) = store.delete(&task) else { panic!("expected a conflict") };
        assert_eq!(conflict.theirs.as_ref(), Some(&theirs));
        assert_eq!(memory.files()[&file], theirs.to_markdown(), "still there");
        // Read again, it's removed as asked
        store.reload_changed([Path::new(&file)]).unwrap();
        store.delete(&task).unwrap();
        assert!(!memory.files().contains_key(&file));

        let problem = add(&mut store, Kind::Problem, "Crash", &[]);
        let solution = add(&mut store, Kind::Solution, "Guard", &["problem:crash", "status:done"]);
        let solution_file = format!("solution-{solution}.md");
        let mut newer = store.get(&solution).unwrap().clone();
        newer.set_field("Testing", "A test added on another branch.");
        memory.put(&solution_file, &newer.to_markdown());
        let before = memory.files();
        assert!(matches!(store.publish(&problem, LATER), Err(StoreError::Conflict(_))));
        assert_eq!(memory.files(), before, "no story written, nothing removed");
    }

    #[test]
    fn changing_an_items_kind_moves_its_file() {
        let memory = MemoryBackend::new();
        let mut store = Store::with_backend(memory.clone()).unwrap();
        let id = add(&mut store, Kind::Task, "Grew", &[]);
        let mut item = store.get(&id).unwrap().clone();
        item.kind = Kind::Solution;
        store.save(item).unwrap();
        assert_eq!(
            memory.files().into_keys().collect::<Vec<_>>(),
            [format!("solution-{id}.md")]
        );
        assert_eq!(store.of_kind(Kind::Solution).len(), 1);
        assert!(store.of_kind(Kind::Task).is_empty());
    }

    #[test]
    fn solutions_without_a_problem_and_tasks_without_a_solution_are_found() {
        let mut store = Store::with_backend(MemoryBackend::new()).unwrap();
        let problem = add(&mut store, Kind::Problem, "Slow start", &[]);
        let cache = add(&mut store, Kind::Solution, "Cache it", &["problem:slow-start"]);
        let measure = add(&mut store, Kind::Task, "Measure it", &["solution:cache-it"]);
        let old = add(&mut store, Kind::Task, "From before", &[]);
        let names = |left: Vec<Item>| left.into_iter().map(|i| i.name).collect::<Vec<_>>();

        // A solution needs a problem kept here; a task a solution (a problem's tag alone isn't enough)
        let bare = store.new_item(Kind::Solution, "Bare", &[], NOW);
        assert_eq!(names(store.left_unlinked(&[bare], &[])), ["Bare"]);
        let dangling = store.new_item(Kind::Task, "Dangling", &tags(&["problem:slow-start", "solution:not-kept"]), NOW);
        assert_eq!(names(store.left_unlinked(&[dangling], &[])), ["Dangling"]);
        let linked = store.new_item(Kind::Task, "Linked", &tags(&["solution:cache-it"]), NOW);
        assert!(store.left_unlinked(&[linked], &[]).is_empty());
        let idea = store.new_item(Kind::Problem, "Idea", &[], NOW);
        assert!(store.left_unlinked(&[idea], &[]).is_empty());

        // Removing a problem leaves its solutions without one; removing a solution, or making it a task, its tasks
        assert_eq!(names(store.left_unlinked(&[], &[&problem])), ["Cache it"]);
        assert_eq!(names(store.left_unlinked(&[], &[&cache])), ["Measure it"]);
        let mut turned = store.get(&cache).unwrap().clone();
        turned.kind = Kind::Task;
        assert_eq!(names(store.left_unlinked(&[turned], &[])), ["Cache it", "Measure it"]);

        // An item that already had none is counted only when it's changed
        assert!(store.lacks_link(store.get(&old).unwrap()));
        assert!(!store.lacks_link(store.get(&cache).unwrap()) && !store.lacks_link(store.get(&measure).unwrap()));
        assert!(store.left_unlinked(&[], &[&problem]).iter().all(|i| i.id != old));
        let mut touched = store.get(&old).unwrap().clone();
        touched.add_tag("status:done");
        assert_eq!(names(store.left_unlinked(&[touched], &[])), ["From before"]);
    }

    #[test]
    fn a_problems_story_blockers_say_what_is_left() {
        let mut store = Store::with_backend(MemoryBackend::new()).unwrap();
        let problem = add(&mut store, Kind::Problem, "Slow start", &[]);
        let other = add(&mut store, Kind::Problem, "Start up", &[]);
        assert_eq!(store.story_blockers(&problem), [StoryBlocker::NoSolutions]);
        let cache = add(&mut store, Kind::Solution, "Cache it", &["problem:slow-start", "status:in-progress"]);
        let dropped = add(&mut store, Kind::Solution, "Rewrite it", &["problem:slow-start", "status:cancelled"]);
        let names = |b: Vec<StoryBlocker>| {
            b.into_iter()
                .map(|b| match b {
                    StoryBlocker::NoSolutions => String::from("none"),
                    StoryBlocker::Unfinished(i) => format!("unfinished {}", i.name),
                    StoryBlocker::LinkedOnlyHere(i) => format!("only here {}", i.name),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(names(store.story_blockers(&problem)), ["unfinished Cache it"]);
        assert!(!store.publishable(&problem));
        let mut done = store.get(&cache).unwrap().clone();
        done.set_status(Some(Status::Done));
        store.save(done).unwrap();
        assert!(store.story_blockers(&problem).is_empty() && store.publishable(&problem));
        assert_eq!(store.story_blockers(&other), [StoryBlocker::NoSolutions]);
        assert!(store.story_blockers(&dropped).is_empty(), "only problems");
    }

    #[test]
    fn a_solutions_tasks_are_finished_before_its_story_and_go_into_it() {
        let memory = MemoryBackend::new();
        let mut store = Store::with_backend(memory.clone()).unwrap();
        let problem = add(&mut store, Kind::Problem, "Slow start", &[]);
        add(&mut store, Kind::Solution, "Cache it", &["problem:slow-start", "status:done"]);
        let measure = add(&mut store, Kind::Task, "Measure it", &["solution:cache-it", "status:in-progress"]);
        assert_eq!(store.tasks_of(&store.solutions_of(&problem)[0].id.clone()).len(), 1);
        assert!(matches!(store.story_blockers(&problem).as_slice(), [StoryBlocker::Unfinished(t)] if t.id == measure));
        let mut done = store.get(&measure).unwrap().clone();
        done.set_status(Some(Status::Done));
        store.save(done).unwrap();
        let story = store.publish(&problem, LATER).unwrap();
        let implemented = story.field("Implemented").unwrap();
        assert!(implemented.contains("#### Tasks\n\n- **Measure it** (Done): About Measure it."), "{implemented}");
        assert_eq!(memory.files().len(), 1, "the task went with its solution");
    }

    #[test]
    fn a_feature_from_before_is_read_and_saved_as_a_problem_with_its_links() {
        let memory = MemoryBackend::new();
        let mut files = memory.clone();
        files.write("feature-f00000000a.md", "---\nid: \"f00000000a\"\ntype: \"feature\"\nname: \"Checkout\"\ntags: []\norder: \"V\"\n---\n\n## Summary\n\nPaying.\n").unwrap();
        files.write("solution-s00000000a.md", "---\nid: \"s00000000a\"\ntype: \"solution\"\nname: \"One step\"\ntags:\n  - \"feature:checkout\"\norder: \"W\"\n---\n").unwrap();
        let mut store = Store::with_backend(memory.clone()).unwrap();
        let checkout = store.get("f00000000a").unwrap().clone();
        assert_eq!(checkout.kind, Kind::Problem);
        assert_eq!(store.solutions_of("f00000000a").len(), 1, "its link reads as the problem's");
        assert!(!store.lacks_link(store.get("s00000000a").unwrap()));
        store.save(checkout).unwrap();
        assert!(memory.files().contains_key("problem-f00000000a.md") && !memory.files().contains_key("feature-f00000000a.md"));
    }
}
