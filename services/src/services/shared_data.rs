//! App and project data as patches.
//!
//! A screen sends only what it changed (`patch_app_data`, `patch_project_data`), rather than its whole copy, so two
//! screens changing different values do not undo each other. Rust applies the patch to its copy, which is what
//! saving writes, raises the revision, and sends the patch to every screen as `data-changed`. The screen that sent
//! it ignores its own. Which keys each screen keeps for itself, such as the page it shows, is decided by the screen (`native/src/core.rs`).

use crate::prelude::*;
use crate::services::secrets;
use serde_json::Map;
use std::sync::atomic::AtomicU64;

/// Project fields a patch may not change, since they say which project it is.
const FIXED_PROJECT_FIELDS: [&str; 2] = ["id", "path"];
/// App data fields a patch may not change: whether app data was read from disk is Task Proxy's to say (2026-12-09: a
/// remote browser's patch could set `isSaved` false, so saving stopped, the next read replaced every change made
/// since from disk, and each later patch was kept for replaying without end).
const FIXED_APP_FIELDS: [&str; 1] = ["isSaved"];

/// What a screen changed: values set and removed in `data`, and other fields, such as `variables` or
/// `navigation`, given whole.
#[derive(Clone, Serialize, Deserialize, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DataPatch {
    #[serde(default)]
    pub set: HashMap<String, Value>,
    #[serde(default)]
    pub remove: Vec<String>,
    #[serde(default)]
    pub fields: Map<String, Value>,
}

/// A patch every screen applies. `screen` names the one that sent it.
#[derive(Clone, Serialize, Debug)]
#[serde(rename_all = "camelCase")]
struct DataChanged {
    scope: &'static str,
    /// The project's id, for project data.
    id: String,
    rev: u64,
    screen: String,
    #[serde(flatten)]
    patch: DataPatch,
}

/// Revisions of app data and of the open project's data, raised by each patch.
#[derive(Default)]
pub(crate) struct DataRevs {
    app: AtomicU64,
    project: AtomicU64,
    /// Changes made to app data before it was read from disk, applied again once it is (`replay_before_load`): the
    /// read replaced what was in memory, so a change made meanwhile, such as docking Tools, was lost.
    before_load: Mutex<Vec<DataPatch>>,
}

impl DataRevs {
    /// Applies a change to app data. Returns the new revision, which a refused change does not raise.
    pub(crate) fn patch_app(
        &self,
        data: &mut TaskProxyData,
        patch: &DataPatch,
    ) -> Result<u64, String> {
        apply_patch(data, patch, &FIXED_APP_FIELDS)?;
        if !data.is_saved
            && let Ok(mut before) = self.before_load.lock()
        {
            before.push(patch.clone());
        }
        Ok(self.app.fetch_add(1, Ordering::SeqCst) + 1)
    }

    /// Applies the changes made before app data was read (`data`, just read) to it, once. Called with app data's
    /// lock held, as `patch_app` is, so none is missed or applied twice.
    pub(crate) fn replay_before_load(&self, data: &mut TaskProxyData) {
        let patches = self.before_load.lock().map(|mut before| std::mem::take(&mut *before)).unwrap_or_default();
        for patch in patches {
            let _ = apply_patch(data, &patch, &FIXED_APP_FIELDS);
        }
    }

    /// Applies a change to the open project's data, when `id` is that project. A change for a project that is no
    /// longer open isn't applied here, and returns 0 (`apply_project_patch` writes a screen's to the project's saved
    /// values). Returns the new revision.
    pub(crate) fn patch_project(
        &self,
        project: &mut ProjectData,
        id: &str,
        patch: &DataPatch,
    ) -> Result<u64, String> {
        if id.is_empty() || project.id != id {
            return Ok(0);
        }
        apply_patch(project, patch, &FIXED_PROJECT_FIELDS)?;
        Ok(self.project.fetch_add(1, Ordering::SeqCst) + 1)
    }
}

/// Data with values by key, which most patches change alone.
pub(crate) trait Values {
    fn values(&mut self) -> &mut HashMap<String, Value>;
}
impl Values for ProjectData {
    fn values(&mut self) -> &mut HashMap<String, Value> {
        &mut self.data
    }
}
impl Values for TaskProxyData {
    fn values(&mut self) -> &mut HashMap<String, Value> {
        &mut self.data
    }
}

/// Applies a patch to `target`, whose `data` holds the values. Fields it does not have, and `fixed` ones, are
/// ignored, and a field of the wrong type is refused, leaving `target` unchanged.
pub(crate) fn apply_patch<T: Serialize + DeserializeOwned + Values>(
    target: &mut T,
    patch: &DataPatch,
    fixed: &[&str],
) -> Result<(), String> {
    // Most patches only set and remove values, which change in place: turning all of the data into JSON and back
    // for each one took time that grew with every value kept, drafts included.
    if patch.fields.is_empty() {
        let data = target.values();
        for key in &patch.remove {
            data.remove(key);
        }
        for (key, item) in &patch.set {
            if let Some(item) = secrets::restore_markers(item, data.get(key)) {
                data.insert(key.clone(), item);
            }
        }
        return Ok(());
    }
    let mut value = serde_json::to_value(&*target).map_err(|err| err.to_string())?;
    let object = value
        .as_object_mut()
        .ok_or_else(|| String::from("Data is not an object."))?;
    // A device sends back the marker for a secret it was shown, which keeps the real value.
    for (key, field) in &patch.fields {
        if key != "data"
            && !fixed.contains(&key.as_str())
            && object.contains_key(key)
            && let Some(field) = secrets::restore_markers(field, object.get(key))
        {
            object.insert(key.clone(), field);
        }
    }
    let data = object
        .get_mut("data")
        .and_then(Value::as_object_mut)
        .ok_or_else(|| String::from("Data has no values."))?;
    for key in &patch.remove {
        data.remove(key);
    }
    for (key, item) in &patch.set {
        if let Some(item) = secrets::restore_markers(item, data.get(key)) {
            data.insert(key.clone(), item);
        }
    }
    *target = serde_json::from_value(value)
        .map_err(|err| format!("The change could not be applied: {}", err))?;
    Ok(())
}

/// Sends a change to every screen. Devices get it with its secrets replaced by the marker, judged by the variable
/// definitions in force after it.
/// `from_window` names the desktop window that made the change, which isn't sent it back.
fn send_changed(app: &AppCtx, changed: DataChanged, from_window: Option<&str>) {
    // (A value, or the environment chosen, a language server of the open project was started with may have changed)
    super::lsp::env_may_have_changed(app);
    let for_devices = || {
        let globals = app.state::<SharedAppData>().lock().ok()?.variables.clone();
        let project = app.state::<CurrentProject>().lock().ok()?.variables.clone();
        let mut redacted = changed.clone();
        redacted.patch =
            secrets::redact_patch(&changed.patch, changed.scope == "app", &project, &globals);
        serde_json::to_value(redacted).ok()
    };
    match from_window {
        Some(label) => crate::events::send_redacted_except(
            app,
            "data-changed",
            changed.clone(),
            for_devices,
            label,
        ),
        None => crate::events::send_redacted(app, "data-changed", changed.clone(), for_devices),
    }
}

/// Applies a change to app data from a screen: the desktop window labeled `from_window`, or a remote browser.
pub(crate) async fn apply_app_patch(
    app_handle: AppCtx,
    state: &SharedAppData,
    revs: &DataRevs,
    patch: DataPatch,
    screen: String,
    from_window: Option<&str>,
) -> Result<u64, String> {
    let rev = {
        let mut app_data = state
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        revs.patch_app(&mut app_data, &patch)?
    };
    send_changed(
        &app_handle,
        DataChanged {
            scope: "app",
            id: String::new(),
            rev,
            screen,
            patch,
        },
        from_window,
    );
    Ok(rev)
}

/// Applies a change to the open project's data from a screen: the desktop window labeled `from_window`, or a
/// remote browser. A desktop window's change for a saved project that isn't open now (a draft typed just before
/// another opened) is written to that project's saved values in its turn (`patch_saved_project`), and answers 0, as
/// does a remote browser's, which is dropped.
pub(crate) async fn apply_project_patch(
    app_handle: AppCtx,
    state: &CurrentProject,
    revs: &DataRevs,
    id: String,
    patch: DataPatch,
    screen: String,
    from_window: Option<&str>,
) -> Result<u64, String> {
    let open = |state: &CurrentProject| -> Result<u64, String> {
        let mut project = state
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        revs.patch_project(&mut project, &id, &patch)
    };
    let mut rev = open(state)?;
    if rev == 0 && !id.is_empty() && from_window.is_some() {
        // (In the project's save turn, which opening or leaving it holds from reading its values until it's saved:
        // open by then, the change is the open project's)
        let _turn = crate::appdata::project_save_turns(&app_handle, &[&id]).await;
        rev = open(state)?;
        if rev == 0 {
            patch_saved_project(&app_handle, &id, &patch).await?;
            return Ok(0);
        }
    }
    if rev == 0 {
        return Ok(0);
    }
    send_changed(
        &app_handle,
        DataChanged {
            scope: "project",
            id,
            rev,
            screen,
            patch,
        },
        from_window,
    );
    Ok(rev)
}

/// Writes a change to the saved values of the project `id`, which isn't open: called in its save turn. Only its values
/// change there (its other fields are its files', saved with it while it's open); a project with no saved values
/// here isn't one of this computer's saved projects, and is refused.
async fn patch_saved_project(app: &AppCtx, id: &str, patch: &DataPatch) -> Result<(), String> {
    if !id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return Err(String::from("That isn't a project's id."));
    }
    if !patch.fields.is_empty() {
        return Err(String::from("Only values can be changed in a project that isn't open."));
    }
    let file = format!("{}.enc", id);
    let decrypted = crate::appdata::get_data_from_local_storage(app, &file).await?;
    if decrypted.is_empty() {
        return Err(String::from("That project isn't open, and has no saved values here, so the change wasn't kept."));
    }
    let path = crate::appdata::app_data_dir(app)?.join(&file);
    let mut project = ProjectData::new();
    project.data = crate::appdata::parse_or_preserve::<HashMap<String, Value>>(&path, &decrypted)?;
    apply_patch(&mut project, patch, &FIXED_PROJECT_FIELDS)?;
    let values = serde_json::to_string(&project.data).map_err(|err| err.to_string())?;
    crate::appdata::save_json_to_local_storage("Project secrets", app, values, &file).await.map(|_| ())
}

/// Changes one value of the open project's data from Task Proxy itself, such as a plugin's host action, as a patch every
/// screen hears (`screen` names who changed it), when the open project is still `project` (its path, either slash):
/// the work asking may have run while another project was opened, and its change belongs to the project it started in
/// (2026-12-09: a query's log, a VPN setting or a commit message landed in whichever project was open by then).
/// `change` is given the value as it is, under the project's lock, so nothing changes it meanwhile, and answers its
/// new value, or None to leave it. Answers whether `project` is the one open (false: nothing was changed).
pub(crate) fn change_project_value(
    app: &AppCtx,
    project_path: &str,
    key: &str,
    screen: &str,
    change: impl FnOnce(Option<&Value>) -> Option<Value>,
) -> Result<bool, String> {
    change_project(app, project_path, screen, |project| {
        change(project.data.get(key)).map(|value| DataPatch {
            set: HashMap::from([(key.to_string(), value)]),
            ..Default::default()
        })
    })
}

/// Changes the open project's data from Task Proxy itself as `change_project_value` does, with any patch: `change` is
/// given the project as it is, under its lock, and answers the patch, or None to leave it.
pub(crate) fn change_project(
    app: &AppCtx,
    project_path: &str,
    screen: &str,
    change: impl FnOnce(&ProjectData) -> Option<DataPatch>,
) -> Result<bool, String> {
    let (id, rev, patch) = {
        let state = app.state::<CurrentProject>();
        let mut project = state
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        if project.id.is_empty()
            || project_path.is_empty()
            || project.path.replace('\\', "/") != project_path.replace('\\', "/")
        {
            return Ok(false);
        }
        let Some(patch) = change(&project) else {
            return Ok(true);
        };
        let id = project.id.clone();
        let rev = app.state::<DataRevs>().patch_project(&mut project, &id, &patch)?;
        (id, rev, patch)
    };
    send_changed(
        app,
        DataChanged {
            scope: "project",
            id,
            rev,
            screen: screen.to_string(),
            patch,
        },
        None,
    );
    Ok(true)
}

/// Changes one value of app data as a patch every screen hears (`from_window` isn't sent it back), `change` given the
/// value as it is under app data's lock, so nothing changes it meanwhile; it answers the new value, or None to leave
/// it. Answers the revision, 0 when nothing changed.
pub(crate) fn change_app_value(
    app: &AppCtx,
    key: &str,
    screen: &str,
    from_window: Option<&str>,
    change: impl FnOnce(Option<&Value>) -> Option<Value>,
) -> Result<u64, String> {
    let (rev, patch) = {
        let state = app.state::<SharedAppData>();
        let mut app_data = state
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        let Some(value) = change(app_data.data.get(key)) else {
            return Ok(0);
        };
        let patch = DataPatch {
            set: HashMap::from([(key.to_string(), value)]),
            ..Default::default()
        };
        let rev = app.state::<DataRevs>().patch_app(&mut app_data, &patch)?;
        (rev, patch)
    };
    send_changed(
        app,
        DataChanged {
            scope: "app",
            id: String::new(),
            rev,
            screen: screen.to_string(),
            patch,
        },
        from_window,
    );
    Ok(rev)
}

/// Set by the window once it has sent everything it changed, so closing saves it all (`close_ready`).
pub(crate) static CLOSE_READY: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);
/// How long closing waits for the window to send what it changed.
pub(crate) const CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// The window has sent what it changed, as it is closing, so the data can be saved.
pub(crate) fn close_ready() {
    CLOSE_READY.notify_one();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A change made to app data before it was read from disk is applied again to what was read, once, so the read
    /// doesn't lose it; a change made after the read isn't kept for that.
    #[test]
    fn a_change_made_before_app_data_is_read_is_kept_once_it_is() {
        let revs = DataRevs::default();
        let mut unread = TaskProxyData::new();
        let docked = DataPatch { set: HashMap::from([(String::from("app-drawer-shared"), json!({ "docked": "true" }))]), ..Default::default() };
        revs.patch_app(&mut unread, &docked).unwrap();
        // What was on disk, read meanwhile
        let mut read = TaskProxyData::new();
        read.is_saved = true;
        read.data.insert(String::from("session-theme"), json!("dark"));
        revs.replay_before_load(&mut read);
        assert_eq!(read.data["app-drawer-shared"], json!({ "docked": "true" }));
        assert_eq!(read.data["session-theme"], json!("dark"));
        // Once read, changes are made to it directly and nothing is kept to apply again
        let theme = DataPatch { set: HashMap::from([(String::from("session-theme"), json!("light"))]), ..Default::default() };
        revs.patch_app(&mut read, &theme).unwrap();
        let mut again = TaskProxyData::new();
        revs.replay_before_load(&mut again);
        assert!(again.data.is_empty(), "{:?}", again.data);
    }

    /// A window's change sent for a saved project that is no longer open (a draft typed just before another opened)
    /// is written to that project's saved values, and shows once it opens again; one for a project with no saved
    /// values here is refused, never written (2026-12-10: it was dropped and answered as if done).
    #[tokio::test]
    async fn a_change_for_a_project_no_longer_open_is_kept_in_its_saved_values() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let call = |name: &'static str, args: Value| {
            let app = app.clone();
            async move { crate::commands::from_window(&app, "taskproxy", name, crate::commands::Args::new(args).unwrap()).await }
        };
        let path = |name: &str| {
            let root = dir.path().join(name);
            std::fs::create_dir_all(&root).unwrap();
            root.to_string_lossy().replace('\\', "/")
        };
        let (one, two) = (path("one"), path("two"));
        let first = call("get_project_data", json!({ "project": { "name": "One", "path": one } })).await.unwrap()["id"].as_str().unwrap().to_string();
        call("get_project_data", json!({ "project": { "name": "Two", "path": two } })).await.unwrap();
        // (Sent while One was open, landing once Two is)
        let drafts = json!({ "id": first, "patch": { "set": { "_fileDrafts": { "a.md": { "text": "typed" } } } }, "screen": "native-files" });
        call("patch_project_data", drafts).await.unwrap();
        let opened = call("get_project_data", json!({ "project": { "name": "One", "path": one } })).await.unwrap();
        assert_eq!(opened["data"]["_fileDrafts"]["a.md"]["text"], json!("typed"), "{opened}");
        let unknown = json!({ "id": "never-saved", "patch": { "set": { "x": 1 } }, "screen": "native-files" });
        assert!(call("patch_project_data", unknown).await.is_err());
        assert!(!dir.path().join("data/never-saved.enc").exists());
    }

    /// A patch can't say app data wasn't read: saving would stop, and every later patch would be kept to replay.
    #[test]
    fn a_patch_cannot_change_whether_app_data_was_read() {
        let revs = DataRevs::default();
        let mut data = TaskProxyData::new();
        data.is_saved = true;
        let unread = patch(json!({ "fields": { "isSaved": false, "saveIntervalMinutes": 5 } }));
        revs.patch_app(&mut data, &unread).unwrap();
        assert!(data.is_saved);
        assert_eq!(data.save_interval_minutes, 5, "other fields still change");
        // Nor through a patch kept from before the read
        let mut early = TaskProxyData::new();
        revs.patch_app(&mut early, &unread).unwrap();
        let mut read = TaskProxyData::new();
        read.is_saved = true;
        revs.replay_before_load(&mut read);
        assert!(read.is_saved);
    }

    /// A value is changed only in the project asked for, named with either slash: work that ran while another project
    /// was opened changes nothing in it.
    #[test]
    fn a_value_changes_only_in_the_project_it_was_meant_for() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        {
            let mut open = app.state::<CurrentProject>().lock().unwrap();
            open.id = String::from("shop");
            open.path = String::from("C:/work/shop");
        }
        let changed = change_project_value(&app, "C:\\work\\shop", "note", "test", |_| Some(json!("kept")));
        assert_eq!(changed, Ok(true));
        let missed = change_project_value(&app, "C:/work/blog", "note", "test", |_| Some(json!("lost")));
        assert_eq!(missed, Ok(false));
        let open = app.state::<CurrentProject>().lock().unwrap().data.get("note").cloned();
        assert_eq!(open, Some(json!("kept")));
    }

    fn project() -> ProjectData {
        serde_json::from_value(json!({
            "id": "p1", "path": "/repo", "currentPage": "/", "docs": [], "navigation": [], "variables": ["one|text|"],
            "data": { "one": "1", "two": 2, "gone": true }
        }))
        .unwrap()
    }

    fn patch(value: Value) -> DataPatch {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_patch_sets_and_removes_only_the_values_it_names() {
        let mut data = project();
        apply_patch(
            &mut data,
            &patch(json!({ "set": { "one": "changed", "new": [1, 2] }, "remove": ["gone"] })),
            &[],
        )
        .unwrap();
        assert_eq!(data.data.get("one"), Some(&json!("changed")));
        assert_eq!(
            data.data.get("two"),
            Some(&json!(2)),
            "values it does not name stay"
        );
        assert_eq!(data.data.get("new"), Some(&json!([1, 2])));
        assert!(!data.data.contains_key("gone"));
    }

    #[test]
    fn two_screens_changing_different_values_keep_both() {
        let mut data = project();
        apply_patch(
            &mut data,
            &patch(json!({ "set": { "one": "from the desk" } })),
            &[],
        )
        .unwrap();
        apply_patch(
            &mut data,
            &patch(json!({ "set": { "two": "from the phone" } })),
            &[],
        )
        .unwrap();
        assert_eq!(data.data.get("one"), Some(&json!("from the desk")));
        assert_eq!(data.data.get("two"), Some(&json!("from the phone")));
    }

    #[test]
    fn fields_are_replaced_whole_except_fixed_and_unknown_ones() {
        let mut data = project();
        let change = patch(json!({ "fields": {
            "currentPage": "/docs", "variables": ["a|text|", "b|secret|"], "id": "other", "path": "/elsewhere",
            "unknown": 1, "data": { "replaced": true }
        } }));
        apply_patch(&mut data, &change, &FIXED_PROJECT_FIELDS).unwrap();
        assert_eq!(data.current_page, "/docs");
        assert_eq!(data.variables, ["a|text|", "b|secret|"]);
        assert_eq!((data.id.as_str(), data.path.as_str()), ("p1", "/repo"));
        assert!(
            !data.data.contains_key("replaced"),
            "values only change through set and remove"
        );
        assert_eq!(data.data.len(), 3);
    }

    #[test]
    fn a_field_of_the_wrong_type_is_refused_and_nothing_changes() {
        let mut data = project();
        let change =
            patch(json!({ "set": { "one": "x" }, "fields": { "variables": "not a list" } }));
        assert!(apply_patch(&mut data, &change, &[]).is_err());
        assert_eq!(data.data.get("one"), Some(&json!("1")));
        assert_eq!(data.variables, ["one|text|"]);
    }

    #[test]
    fn a_secret_sent_back_as_the_marker_keeps_its_real_value() {
        let mut data = project();
        data.data.insert("token".into(), json!("REAL"));
        let change = patch(
            json!({ "set": { "token": secrets::marker(), "one": "changed", "unset": secrets::marker() } }),
        );
        apply_patch(&mut data, &change, &[]).unwrap();
        assert_eq!(data.data.get("token"), Some(&json!("REAL")));
        assert_eq!(data.data.get("one"), Some(&json!("changed")));
        assert!(
            !data.data.contains_key("unset"),
            "a marker with nothing behind it is not saved"
        );
    }

    #[test]
    fn app_data_takes_patches_too() {
        let mut data = TaskProxyData::new();
        apply_patch(&mut data, &patch(json!({ "set": { "app-current-project": { "value": "/repo" } }, "fields": { "variables": ["x|text|"] } })), &[]).unwrap();
        assert_eq!(
            data.data.get("app-current-project"),
            Some(&json!({ "value": "/repo" }))
        );
        assert_eq!(data.variables, ["x|text|"]);
    }

    #[test]
    fn each_change_raises_its_scopes_revision_by_one() {
        let revs = DataRevs::default();
        let mut app = TaskProxyData::new();
        let mut data = project();
        let change = patch(json!({ "set": { "one": "x" } }));
        assert_eq!(revs.patch_app(&mut app, &change).unwrap(), 1);
        assert_eq!(revs.patch_app(&mut app, &change).unwrap(), 2);
        assert_eq!(
            revs.patch_project(&mut data, "p1", &change).unwrap(),
            1,
            "projects are numbered apart from app data"
        );
        assert_eq!(revs.patch_project(&mut data, "p1", &change).unwrap(), 2);
        assert_eq!(revs.patch_app(&mut app, &change).unwrap(), 3);
    }

    #[test]
    fn a_refused_change_does_not_raise_the_revision() {
        let revs = DataRevs::default();
        let mut data = project();
        let bad = patch(json!({ "fields": { "variables": "not a list" } }));
        assert!(revs.patch_project(&mut data, "p1", &bad).is_err());
        assert_eq!(
            revs.patch_project(&mut data, "p1", &patch(json!({ "set": { "a": 1 } })))
                .unwrap(),
            1
        );
    }

    #[test]
    fn a_change_for_a_project_no_longer_open_is_dropped() {
        let revs = DataRevs::default();
        let mut data = project();
        let change = patch(json!({ "set": { "one": "changed" } }));
        assert_eq!(revs.patch_project(&mut data, "other", &change).unwrap(), 0);
        assert_eq!(revs.patch_project(&mut data, "", &change).unwrap(), 0);
        assert_eq!(data.data.get("one"), Some(&json!("1")));
        assert_eq!(
            revs.patch_project(&mut data, "p1", &change).unwrap(),
            1,
            "dropped changes take no revision"
        );
    }
}
