//! What a plugin allowed the open project's items reads and writes of them (the spec's `tasksRead` and `tasksWrite`), as
//! Task Story's does to sync them. Every change is saved against the version the plugin read, so what changed here
//! meanwhile is never written over, and the window is told who made it, so a plugin's own changes don't ask it to sync
//! again.

use super::project_files::Gone;
use super::*;
use std::collections::BTreeMap;

/// One change a plugin makes. They're made in the order given, each answered on its own.
#[derive(Deserialize, Debug)]
#[serde(tag = "op", rename_all = "camelCase")]
pub(crate) enum Change {
    /// A new item, or one changed: its name and tags, and the fields given (others stay as they are).
    Save {
        id: String,
        kind: String,
        name: String,
        #[serde(default)]
        tags: Vec<String>,
        #[serde(default)]
        fields: BTreeMap<String, String>,
        /// The version read, or none for a new one.
        #[serde(default)]
        version: Option<String>,
        #[serde(default)]
        created: Option<String>,
        #[serde(default)]
        updated: Option<String>,
    },
    Delete {
        id: String,
        version: String,
    },
    /// A story published elsewhere, taking the place of the problem it tells of with its solutions and their tasks.
    Story {
        /// The problem's id.
        problem: String,
        name: String,
        #[serde(default)]
        tags: Vec<String>,
        #[serde(default)]
        fields: BTreeMap<String, String>,
        #[serde(default)]
        updated: Option<String>,
        /// The version read of each item it takes the place of.
        #[serde(default)]
        versions: BTreeMap<String, String>,
    },
    /// Items gone that the plugin has taken in, so it isn't told of them again.
    Taken { ids: Vec<String> },
}

impl Change {
    fn id(&self) -> String {
        match self {
            Change::Save { id, .. } | Change::Delete { id, .. } => id.clone(),
            Change::Story { problem, .. } => problem.clone(),
            Change::Taken { .. } => String::new(),
        }
    }
}

/// Runs `work` on the project at `root`, refused once another is open: a plugin's call began in this one.
fn with_project_at<T>(app: &AppCtx, root: &Path, work: impl FnOnce(&mut OpenProject) -> Result<T, String>) -> Result<T, String> {
    let text = |path: &Path| path.to_string_lossy().replace('\\', "/");
    with_project(app, |open| {
        if text(&open.root) != text(root) {
            return Err(String::from("Another project was opened meanwhile, so nothing was read or changed in it."));
        }
        work(open)
    })
}

/// Keeps items gone for the plugins syncing the open project. One not kept is only seen as missing, which they ask about.
pub(super) fn add_gone(app: &AppCtx, items: &[Item], how: &str, except: Option<&str>) {
    let gone: Vec<Gone> = items
        .iter()
        .map(|i| {
            let (tags, fields) = if how == "published" { (i.tags.clone(), i.fields.iter().cloned().collect()) } else { Default::default() };
            Gone { id: i.id.clone(), kind: i.kind.name().to_string(), name: i.name.clone(), how: how.to_string(), tags, fields }
        })
        .collect();
    if let Err(err) = with_project(app, |open| open.files.add_gone(&gone, except).map_err(|err| err.to_string())) {
        eprintln!("Plugins syncing the project can't be told what's gone: {err}");
    }
}

fn for_plugin(store: &Store, item: &Item) -> Value {
    let mut out = json!({
        "id": item.id,
        "kind": item.kind.name(),
        "name": item.name,
        "tags": item.tags,
        "created": item.created,
        "updated": item.updated,
        "version": version_text(store.version(&item.id)),
        "fields": item.fields.iter().cloned().collect::<BTreeMap<String, String>>(),
    });
    if let Some(problem) = item.story_problem() {
        out["problem"] = json!(problem);
    }
    out
}

/// The project's items, those gone since the plugin last took them in, and the files that can't be read (so what's in
/// them isn't taken to be missing).
pub(crate) fn read(app: &AppCtx, root: &Path, plugin: &str) -> Result<Value, String> {
    with_project_at(app, root, |open| {
        let gone = open.files.gone_for(plugin).map_err(|err| format!("What this project's items are kept with can't be saved: {err}"))?;
        let store = &open.store;
        Ok(json!({
            "items": store.items().into_iter().map(|item| for_plugin(store, item)).collect::<Vec<_>>(),
            "gone": gone,
            "unreadable": store.problems().filter_map(|(file, _)| split_file_name(file).map(|(_, id)| id.to_string())).collect::<Vec<_>>(),
        }))
    })
}

/// What came of a change that couldn't be made as asked: a conflict to read again, or why it's refused.
enum Refused {
    Changed,
    Because(String),
}

impl From<StoreError> for Refused {
    fn from(err: StoreError) -> Refused {
        match err {
            StoreError::Conflict(_) => Refused::Changed,
            other => Refused::Because(error(other)),
        }
    }
}

impl From<String> for Refused {
    fn from(why: String) -> Refused {
        Refused::Because(why)
    }
}

/// What the changes of one write did, for the window, and for the ones after them.
#[derive(Default)]
struct Made {
    changed: Vec<String>,
    removed: Vec<Item>,
    /// The version an item had before a rename in this write moved a tag on it: the plugin read that one.
    followed: HashMap<String, Version>,
}

/// An item with the tags and fields given set.
fn filled(item: &mut Item, tags: &[String], fields: &BTreeMap<String, String>) -> Result<(), String> {
    item.tags.clear();
    for tag in tags {
        item.add_tag(tag);
    }
    for (name, value) in fields {
        if !item.set_field(name, value) {
            return Err(format!("A {} has no field {name}.", item.kind.label()));
        }
    }
    Ok(())
}

fn make(open: &mut OpenProject, plugin: &str, change: Change, made: &mut Made) -> Result<(), Refused> {
    let store = &mut open.store;
    let time = |given: Option<String>| given.filter(|t| chrono::DateTime::parse_from_rfc3339(t).is_ok()).unwrap_or_else(now);
    match change {
        Change::Save { id, kind, name, tags, fields, version, created, updated } => {
            let kind = Kind::from_name(&kind).filter(|k| *k != Kind::Story).ok_or_else(|| format!("A plugin can't save a '{kind}'."))?;
            if name.trim().is_empty() {
                return Err(Refused::Because(String::from("An item needs a name.")));
            }
            let mut base = version_of(version.as_deref())?;
            if base.is_some() && made.followed.get(&id) == base.as_ref() {
                base = store.version(&id);
            }
            let stored = store.get(&id).cloned();
            let mut item = match &stored {
                Some(item) if item.kind == kind => item.clone(),
                Some(item) => return Err(Refused::Because(format!("{} is a {} here.", item.name, item.kind.label()))),
                None => {
                    let mut item = store.new_item(kind, &name, &[], &now());
                    item.id = id.clone();
                    item.created = time(created);
                    item
                }
            };
            item.name = name.trim().to_string();
            filled(&mut item, &tags, &fields)?;
            follow_flow(&mut item, stored.is_none());
            if stored.as_ref() == Some(&item) {
                return Ok(());
            }
            item.updated = time(updated);
            let before: HashMap<String, Version> = store.linked_to(&id).iter().filter_map(|i| Some((i.id.clone(), store.version(&i.id)?))).collect();
            let ids = save_following_links(store, item, base, stored.as_ref().map(Item::own_tag))?;
            for other in ids.iter().filter(|other| **other != id) {
                if let Some(version) = before.get(other) {
                    made.followed.entry(other.clone()).or_insert(*version);
                }
            }
            made.changed.extend(ids);
        }
        Change::Delete { id, version } => {
            let Some(item) = store.get(&id).cloned() else { return Ok(()) };
            if store.version(&id) != version_of(Some(&version))? {
                return Err(Refused::Changed);
            }
            require_links(store, &[], &[&id])?;
            store.delete(&id)?;
            made.removed.push(item);
        }
        Change::Story { problem, name, tags, fields, updated, versions } => {
            if store.of_kind(Kind::Story).iter().any(|story| story.story_problem().as_deref() == Some(problem.as_str())) {
                // (Pulled with git meanwhile, as a teammate's was made)
                return Ok(());
            }
            let parts: Vec<Item> = store.story_parts(&problem).into_iter().chain(store.get(&problem)).cloned().collect();
            for part in &parts {
                let read = version_of(versions.get(&part.id).map(String::as_str))?;
                if read.is_none() || store.version(&part.id) != read {
                    return Err(Refused::Changed);
                }
            }
            require_links(store, &[], &parts.iter().map(|part| part.id.as_str()).collect::<Vec<_>>())?;
            let time = time(updated);
            let mut story = store.new_item(Kind::Story, &name, &[], &time);
            if let Some(problem) = store.get(&problem) {
                story.order = problem.order.clone();
            }
            filled(&mut story, &tags, &fields)?;
            story.set_story_problem(&problem);
            made.changed.push(story.id.clone());
            store.take_story(story, &problem)?;
            made.removed.extend(parts);
        }
        Change::Taken { ids } => open.files.forget_gone(plugin, &ids).map_err(|err| err.to_string())?,
    }
    Ok(())
}

/// Makes a plugin's changes, in order: for each, `{id, version}` (none once it's gone), `{id, changed: true}` when it
/// isn't as the plugin read it any more, or `{id, error}`.
pub(crate) fn write(app: &AppCtx, root: &Path, plugin: &str, changes: Vec<Change>) -> Result<Value, String> {
    let mut made = Made::default();
    let answers = with_project_at(app, root, |open| {
        let mut answers = Vec::new();
        for change in changes {
            let id = change.id();
            answers.push(match make(open, plugin, change, &mut made) {
                Ok(()) => json!({ "id": id, "version": version_text(open.store.version(&id)) }),
                Err(Refused::Changed) => json!({ "id": id, "changed": true }),
                Err(Refused::Because(why)) => json!({ "id": id, "error": why }),
            });
        }
        Ok(answers)
    })?;
    if !made.removed.is_empty() {
        add_gone(app, &made.removed, "deleted", Some(plugin));
    }
    let removed: Vec<String> = made.removed.into_iter().map(|item| item.id).collect();
    if !made.changed.is_empty() || !removed.is_empty() {
        crate::events::send(app, CHANGED, json!({ "scope": Scope::Project.name(), "changed": made.changed, "removed": removed, "by": plugin }));
    }
    Ok(json!(answers))
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn project(dir: &Path) -> (AppCtx, PathBuf) {
        let (app, _host) = crate::app::tests::test_app(&dir.join("data"));
        let root = dir.join("game");
        fs::create_dir_all(&root).unwrap();
        app.state::<CurrentProject>().lock().unwrap().path = root.to_string_lossy().to_string();
        (app, root)
    }

    fn changes(list: Value) -> Vec<Change> {
        serde_json::from_value(list).unwrap()
    }

    fn of<'a>(read: &'a Value, id: &str) -> &'a Value {
        read["items"].as_array().unwrap().iter().find(|i| i["id"] == id).unwrap_or(&Value::Null)
    }

    /// Items saved by a plugin are read back as it gave them: a task privately, never a file of the project, and the
    /// window is told who changed them.
    #[tokio::test]
    async fn a_plugin_saves_items_and_reads_them_back() {
        let dir = tempfile::tempdir().unwrap();
        let (app, root) = project(dir.path()).await;
        let heard: Arc<Mutex<Vec<Value>>> = Arc::default();
        let hears = heard.clone();
        crate::events::listen(&app, move |event, payload| {
            if event == CHANGED {
                hears.lock().unwrap().push(payload.clone());
            }
        });
        let answers = write(&app, &root, "story", changes(json!([
            { "op": "save", "id": "p1", "kind": "problem", "name": "Slow start", "tags": ["bug"], "fields": { "Summary": "It waits." }, "created": "2026-12-01T00:00:00Z", "updated": "2026-12-02T00:00:00Z" },
            { "op": "save", "id": "s1", "kind": "solution", "name": "Load later", "tags": ["problem:slow-start", "status:planned"] },
            { "op": "save", "id": "t1", "kind": "task", "name": "Measure", "tags": ["solution:load-later"] },
            { "op": "save", "id": "t2", "kind": "task", "name": "Loose", "tags": ["solution:nowhere"] },
        ]))).unwrap();
        assert!(answers[0]["version"].is_string() && answers[2]["version"].is_string(), "{answers}");
        assert!(answers[3]["error"].as_str().unwrap().contains("Loose"), "{answers}");
        let read = read(&app, &root, "story").unwrap();
        assert_eq!((&of(&read, "p1")["fields"]["Summary"], &of(&read, "p1")["updated"]), (&json!("It waits."), &json!("2026-12-02T00:00:00Z")));
        assert_eq!(of(&read, "t1")["tags"], json!(["solution:load-later", "status:planned"]));
        assert!(root.join(DATA_DIR).join("solution-s1.md").is_file());
        assert!(!root.join(DATA_DIR).join("task-t1.md").exists());
        let heard = heard.lock().unwrap();
        assert_eq!((heard.len(), &heard[0]["by"]), (1, &json!("story")));
    }

    /// A change is refused when the item isn't as the plugin read it, but not for the tag its own rename moved.
    #[tokio::test]
    async fn a_plugin_never_writes_over_a_change_it_hasnt_read() {
        let dir = tempfile::tempdir().unwrap();
        let (app, root) = project(dir.path()).await;
        write(&app, &root, "story", changes(json!([
            { "op": "save", "id": "p1", "kind": "problem", "name": "Slow start" },
            { "op": "save", "id": "s1", "kind": "solution", "name": "Load later", "tags": ["problem:slow-start"] },
        ]))).unwrap();
        let before = read(&app, &root, "story").unwrap();
        let version = |id: &str| of(&before, id)["version"].clone();
        let answers = write(&app, &root, "story", changes(json!([
            { "op": "save", "id": "p1", "kind": "problem", "name": "Slow first start", "version": version("p1") },
            { "op": "save", "id": "s1", "kind": "solution", "name": "Load much later", "tags": ["problem:slow-first-start"], "version": version("s1") },
        ]))).unwrap();
        assert!(answers[1]["version"].is_string(), "{answers}");
        let answers = write(&app, &root, "story", changes(json!([
            { "op": "save", "id": "p1", "kind": "problem", "name": "Old", "version": version("p1") },
            { "op": "delete", "id": "s1", "version": version("s1") },
            { "op": "save", "id": "s1", "kind": "task", "name": "Another kind", "version": version("s1") },
        ]))).unwrap();
        assert_eq!((&answers[0]["changed"], &answers[1]["changed"]), (&json!(true), &json!(true)));
        assert!(answers[2]["error"].is_string());
        assert_eq!(of(&read(&app, &root, "story").unwrap(), "p1")["name"], "Slow first start");
    }

    /// What the person deletes or publishes is told to a plugin that has read the project's items, until it takes it in;
    /// what the plugin removes itself isn't.
    #[tokio::test]
    async fn a_plugin_is_told_what_was_deleted_and_published_once() {
        let dir = tempfile::tempdir().unwrap();
        let (app, root) = project(dir.path()).await;
        write(&app, &root, "story", changes(json!([
            { "op": "save", "id": "p0", "kind": "problem", "name": "Before" },
            { "op": "save", "id": "p1", "kind": "problem", "name": "Slow start" },
            { "op": "save", "id": "s1", "kind": "solution", "name": "Load later", "tags": ["problem:slow-start", "status:done"] },
            { "op": "save", "id": "p2", "kind": "problem", "name": "Typo" },
            { "op": "save", "id": "p3", "kind": "problem", "name": "Its own" },
        ]))).unwrap();
        tasks_delete(&app, Scope::Project, "p0").await.unwrap();
        let first = read(&app, &root, "story").unwrap();
        assert_eq!(first["gone"], json!([]), "nothing was kept before it first read");
        tasks_delete(&app, Scope::Project, "p2").await.unwrap();
        tasks_publish(&app, Scope::Project, "p1").await.unwrap();
        let deleted = write(&app, &root, "story", changes(json!([{ "op": "delete", "id": "p3", "version": of(&first, "p3")["version"] }]))).unwrap();
        assert_eq!(deleted, json!([{ "id": "p3", "version": null }]));
        let told = read(&app, &root, "story").unwrap();
        let gone: Vec<(&str, &str)> = told["gone"].as_array().unwrap().iter().map(|g| (g["id"].as_str().unwrap(), g["how"].as_str().unwrap())).collect();
        assert_eq!(gone, [("p2", "deleted"), ("s1", "published"), ("p1", "published")]);
        assert_eq!(told["gone"][1]["tags"], json!(["problem:slow-start", "status:done"]), "as it was when published");
        let story = told["items"].as_array().unwrap().iter().find(|i| i["kind"] == "story").unwrap();
        assert_eq!(story["problem"], "p1");
        write(&app, &root, "story", changes(json!([{ "op": "taken", "ids": ["p2", "s1", "p1"] }]))).unwrap();
        assert_eq!(read(&app, &root, "story").unwrap()["gone"], json!([]));
    }

    /// A story published elsewhere takes the place of its problem, solutions and tasks, unless one changed here since.
    #[tokio::test]
    async fn a_story_published_elsewhere_takes_its_problems_place() {
        let dir = tempfile::tempdir().unwrap();
        let (app, root) = project(dir.path()).await;
        write(&app, &root, "story", changes(json!([
            { "op": "save", "id": "p1", "kind": "problem", "name": "Slow start" },
            { "op": "save", "id": "s1", "kind": "solution", "name": "Load later", "tags": ["problem:slow-start"] },
            { "op": "save", "id": "t1", "kind": "task", "name": "Measure", "tags": ["solution:load-later"] },
        ]))).unwrap();
        let now = read(&app, &root, "story").unwrap();
        let versions = json!({ "p1": of(&now, "p1")["version"], "s1": of(&now, "s1")["version"], "t1": of(&now, "t1")["version"] });
        let story = |versions: Value| json!([{ "op": "story", "problem": "p1", "name": "Slow start", "fields": { "Problem": "It waited." }, "versions": versions }]);
        let refused = write(&app, &root, "story", changes(story(json!({ "p1": versions["p1"], "s1": versions["s1"] })))).unwrap();
        assert_eq!(refused[0]["changed"], true, "the task is one it hadn't read");
        write(&app, &root, "story", changes(story(versions.clone()))).unwrap();
        // (Again, as after an answer was lost: still one)
        write(&app, &root, "story", changes(story(versions))).unwrap();
        let after = read(&app, &root, "story").unwrap();
        let left: Vec<&Value> = after["items"].as_array().unwrap().iter().collect();
        assert_eq!((left.len(), &left[0]["kind"], &left[0]["problem"], &left[0]["fields"]["Problem"]), (1, &json!("story"), &json!("p1"), &json!("It waited.")));
    }

    /// A call that began in one project changes nothing in another opened meanwhile.
    #[tokio::test]
    async fn a_call_begun_in_another_project_reads_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _root) = project(dir.path()).await;
        let other = dir.path().join("other");
        assert!(read(&app, &other, "story").is_err());
        assert!(write(&app, &other, "story", changes(json!([{ "op": "save", "id": "p1", "kind": "problem", "name": "Slow start" }]))).is_err());
        assert_eq!(tasks_list(&app, Scope::Project, FilterArg::default()).unwrap()["items"], json!([]));
    }
}
