//! App and project data as patches.
//!
//! A screen sends only what it changed (`patch_app_data`, `patch_project_data`), rather than its whole copy, so two
//! screens changing different values do not undo each other. Rust applies the patch to its copy, which is what
//! saving writes, raises the revision, and sends the patch to every screen as `data-changed`. The screen that sent
//! it ignores its own. Which keys each screen keeps for itself, such as the page it shows, is decided in `app.js`.

use crate::prelude::*;
use crate::services::secrets;
use serde_json::Map;
use std::sync::atomic::AtomicU64;

/// Project fields a patch may not change, since they say which project it is.
const FIXED_PROJECT_FIELDS: [&str; 2] = ["id", "path"];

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
}

impl DataRevs {
    /// Applies a change to app data. Returns the new revision, which a refused change does not raise.
    pub(crate) fn patch_app(
        &self,
        data: &mut TaskProxyData,
        patch: &DataPatch,
    ) -> Result<u64, String> {
        apply_patch(data, patch, &[])?;
        Ok(self.app.fetch_add(1, Ordering::SeqCst) + 1)
    }

    /// Applies a change to the open project's data, when `id` is that project. A change for a project that is no
    /// longer open is dropped, and returns 0. Returns the new revision.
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
fn send_changed(app: &AppHandle, changed: DataChanged, from_window: Option<&str>) {
    let for_devices = || {
        let globals = app.state::<SharedAppData>().lock().ok()?.variables.clone();
        let project = app.state::<CurrentProject>().lock().ok()?.variables.clone();
        let mut redacted = changed.clone();
        redacted.patch =
            secrets::redact_patch(&changed.patch, changed.scope == "app", &project, &globals);
        serde_json::to_value(redacted).ok()
    };
    match from_window {
        Some(label) => crate::remote::hub::broadcast_redacted_except(
            app,
            "data-changed",
            changed.clone(),
            for_devices,
            label,
        ),
        None => crate::remote::hub::broadcast_redacted(
            app,
            "data-changed",
            changed.clone(),
            for_devices,
        ),
    }
}

/// Applies a screen's change to app data, and sends it to every other screen. Returns the new revision. Async, so
/// it runs off the window's main thread.
#[tauri::command]
pub(crate) async fn patch_app_data(
    window: tauri::WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, SharedAppData>,
    revs: State<'_, DataRevs>,
    patch: DataPatch,
    screen: String,
) -> Result<u64, String> {
    apply_app_patch(app_handle, state, revs, patch, screen, Some(window.label())).await
}

/// Applies a change to app data from a screen: the desktop window labeled `from_window`, or a remote browser.
pub(crate) async fn apply_app_patch(
    app_handle: AppHandle,
    state: State<'_, SharedAppData>,
    revs: State<'_, DataRevs>,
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

/// Applies a screen's change to the open project's data, and sends it to every other screen. A change for a
/// project that is no longer open is dropped, and returns 0, which the window says. Returns the new revision. Async,
/// so it runs off the window's main thread.
#[tauri::command]
pub(crate) async fn patch_project_data(
    window: tauri::WebviewWindow,
    app_handle: AppHandle,
    state: State<'_, CurrentProject>,
    revs: State<'_, DataRevs>,
    id: String,
    patch: DataPatch,
    screen: String,
) -> Result<u64, String> {
    apply_project_patch(
        app_handle,
        state,
        revs,
        id,
        patch,
        screen,
        Some(window.label()),
    )
    .await
}

/// Applies a change to the open project's data from a screen: the desktop window labeled `from_window`, or a
/// remote browser.
pub(crate) async fn apply_project_patch(
    app_handle: AppHandle,
    state: State<'_, CurrentProject>,
    revs: State<'_, DataRevs>,
    id: String,
    patch: DataPatch,
    screen: String,
    from_window: Option<&str>,
) -> Result<u64, String> {
    let rev = {
        let mut project = state
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        let rev = revs.patch_project(&mut project, &id, &patch)?;
        if rev == 0 {
            return Ok(0);
        }
        rev
    };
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

/// Set by the window once it has sent everything it changed, so closing saves it all (`close_ready`).
pub(crate) static CLOSE_READY: std::sync::LazyLock<tokio::sync::Notify> =
    std::sync::LazyLock::new(tokio::sync::Notify::new);
/// How long closing waits for the window to send what it changed.
pub(crate) const CLOSE_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// The window has sent what it changed, as it is closing, so the data can be saved.
#[tauri::command]
pub(crate) fn close_ready() {
    CLOSE_READY.notify_one();
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
