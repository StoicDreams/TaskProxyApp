//! What the web app's `app.js` did for the whole app, natively: reading the app's data and the saved projects as the
//! app starts (leaving out keys that aren't the app's own or a global variable, switching every variable scope on
//! for a new install, noting the app's version), opening the project last open, opening and closing projects one at
//! a time (`app-current-project` as `{display, value}`, the project's last page after), keeping the page shown as
//! the project's `currentPage`, reading `.taskproxy/` again when it changes on disk, and saving everything when asked.

use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// What the core did, for the shell.
#[derive(Clone, Debug, PartialEq)]
pub enum Done {
    /// The app's data and projects were read.
    Started,
    /// A project opened: the page to show it on.
    Opened { path: String, page: String },
    /// The project was closed.
    Closed,
    /// Something to say in the app's alerts: its text and variant.
    Alert(String, &'static str),
    /// A project didn't open, or didn't close (said in an alert too).
    Failed,
}

/// Keys of the app's data that are its own (the rest are global variables), as the services tell them.
pub use taskproxy::services::secrets::is_app_key;

/// What a just-read app's data needs changed, as `app.js` changes it: keys that aren't the app's own or a global
/// variable removed, the version noted, and each variable scope switched on unless the user switched it off.
pub fn startup_patch(data: &Value, version: Option<&str>) -> Value {
    let globals: Vec<&str> = data["variables"].as_array().into_iter().flatten().filter_map(Value::as_str).map(|v| v.split('|').next().unwrap_or_default()).collect();
    let remove: Vec<&String> = data["data"].as_object().into_iter().flatten().map(|(k, _)| k).filter(|k| k.as_str() == "app-terminal-state" || (!is_app_key(k) && !globals.contains(&k.as_str()))).collect();
    let mut set = serde_json::Map::new();
    if let Some(version) = version {
        set.insert(String::from("app-version"), json!(format!("v{version}")));
    }
    for key in taskproxy::services::variable_names::SCOPE_SWITCHES {
        if data["data"][key].is_null() {
            set.insert(key.to_string(), json!(true));
        }
    }
    json!({ "set": set, "remove": remove })
}

/// Pages that were removed, and where their work is done now, for a project last left on one.
/// Whether a `project-files-changed` payload names the project's navigation or variable definitions, which the
/// services read again (`reload_project_files`).
pub fn reloads_project(payload: &Value) -> bool {
    payload["files"].as_array().into_iter().flatten().any(|f| matches!(f.as_str(), Some(".taskproxy/Navigation.json" | ".taskproxy/Variables.json")))
}

pub fn moved_page(path: &str) -> &str {
    match path {
        "/docs" | "/script-manager" => "/files",
        "/root" | "" => "/",
        other => other,
    }
}

pub struct Core {
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Done>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// Project changes run one at a time: the one going on.
    changing: Arc<tokio::sync::Mutex<()>>,
    started: bool,
    /// The page last kept as the project's, so it's written only when it changes.
    kept_page: Option<(String, String)>,
    /// A project is opening or closing: the page shown isn't kept as anyone's until the shell has heard it's done.
    busy: Arc<std::sync::atomic::AtomicUsize>,
    /// The event listener `start` added, removed when this is dropped (each remote screen makes its own).
    listener: Option<u64>,
    /// The open project's folder as the shell has it, so one opened or closed by another window is followed. None:
    /// not looked at yet.
    shown: Option<Option<String>>,
}

impl Drop for Core {
    fn drop(&mut self) {
        if let Some(listener) = self.listener {
            taskproxy::events::unlisten(&self.app, listener);
        }
    }
}

impl Core {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Core {
        Core { app, inbox: Arc::default(), wake, changing: Arc::default(), started: false, kept_page: None, busy: Arc::default(), listener: None, shown: None }
    }

    /// What the core did since last asked.
    pub fn take(&mut self) -> Vec<Done> {
        let mut done = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        let finished = done.iter().filter(|d| matches!(d, Done::Opened { .. } | Done::Closed | Done::Failed)).count();
        if finished > 0 {
            self.busy.fetch_sub(finished.min(self.busy.load(std::sync::atomic::Ordering::SeqCst)), std::sync::atomic::Ordering::SeqCst);
        }
        // Another window opened or closed the project (a remote browser's screen, or this computer's from there): this
        // one goes with it, as if it had (2027-01-01)
        if !self.busy() {
            let open = taskproxy::shell_view::open_project_path(&self.app).filter(|path| !path.is_empty());
            let followed = self.shown.as_ref().is_some_and(|shown| *shown != open) && finished == 0;
            if followed {
                self.kept_page = None;
                done.push(match &open {
                    Some(path) => Done::Opened { path: path.clone(), page: moved_page(taskproxy::shell_view::project_page(&self.app).as_deref().unwrap_or("/")).to_string() },
                    None => Done::Closed,
                });
            }
            self.shown = Some(open);
        }
        done
    }

    /// Whether a project is opening or closing.
    pub fn busy(&self) -> bool {
        self.busy.load(std::sync::atomic::Ordering::SeqCst) > 0
    }

    fn push(inbox: &Arc<Mutex<Vec<Done>>>, wake: &Arc<dyn Fn() + Send + Sync>, done: Done) {
        if let Ok(mut i) = inbox.lock() {
            i.push(done);
        }
        wake();
    }

    async fn run(app: &AppCtx, name: &str, args: Value) -> Result<Value, String> {
        taskproxy::commands::from_window(app, crate::host::WINDOW, name, Args::new(args)?).await
    }

    /// The navigation and the variables follow their files changed on disk (through git, an editor or Claude), as
    /// the web app had them: read again by the services, which every screen draws from.
    fn follow_files(&mut self) {
        let (reader, wake) = (self.app.clone(), self.wake.clone());
        let said_to = self.inbox.clone();
        self.listener = Some(taskproxy::events::listen(&self.app, move |event, payload| {
            // (A team notification that couldn't be sent, said in the app's alerts: 2026-12-09, it failed silently)
            if event == taskproxy::services::team_notify::SEND_FAILED {
                if let Some(text) = payload["text"].as_str() {
                    Core::push(&said_to, &wake, Done::Alert(text.to_string(), "warning"));
                }
                return;
            }
            if event == taskproxy::shell_view::PROJECT_SWITCHED {
                return wake();
            }
            if event != "project-files-changed" || !reloads_project(payload) {
                return;
            }
            let (app, wake) = (reader.clone(), wake.clone());
            taskproxy::app::spawn(async move {
                let _ = Core::run(&app, "reload_project_files", json!({})).await;
                wake();
            });
        }));
    }

    /// A remote browser's screen, which doesn't `start`: it's drawn again when another window opens or closes a project,
    /// to go with it (`take`).
    pub fn follow_project(&mut self) {
        let wake = self.wake.clone();
        self.listener = Some(taskproxy::events::listen(&self.app, move |event, _| {
            if event == taskproxy::shell_view::PROJECT_SWITCHED {
                wake();
            }
        }));
    }

    /// Reads the app's data and the saved projects, then opens the project last open. Once.
    pub fn start(&mut self) {
        if self.started {
            return;
        }
        self.started = true;
        self.follow_files();
        let (app, inbox, wake, changing, busy) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), self.changing.clone(), self.busy.clone());
        drop(taskproxy::app::spawn(async move {
            let (data, version) = tokio::join!(Core::run(&app, "get_app_data", json!({})), Core::run(&app, "get_version", json!({})));
            let data = match data {
                Ok(data) => data,
                // Carrying on blank could write over what was saved
                Err(err) => {
                    Core::push(&inbox, &wake, Done::Alert(err, "danger"));
                    return;
                }
            };
            let patch = startup_patch(&data, version.ok().as_ref().and_then(Value::as_str));
            let removed = !patch["remove"].as_array().is_none_or(Vec::is_empty);
            let _ = Core::run(&app, "patch_app_data", json!({ "patch": patch, "screen": "native-core" })).await;
            if removed {
                let _ = taskproxy::lifecycle::save_now(&app).await;
            }
            // (A missing key reads as no projects, as the web app has it)
            if let Err(err) = Core::run(&app, "load_projects", json!({})).await
                && !err.contains("Failed to retrieve security key")
            {
                Core::push(&inbox, &wake, Done::Alert(err, "danger"));
            }
            // Every saved project's triggers for Task Proxy opening, each in its own project (once the app's data and
            // the projects are read: which are trusted, paused, and saved), while the last project opens
            {
                let app = app.clone();
                drop(taskproxy::app::spawn(async move { taskproxy::services::triggers::app_opened(&app, crate::clock::now().naive_local()).await }));
            }
            Core::push(&inbox, &wake, Done::Started);
            let current = taskproxy::shell_view::app_value(&app, "app-current-project");
            if let (Some(name), Some(path)) = (current["display"].as_str(), current["value"].as_str()) {
                busy.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                Core::open_now(&app, &inbox, &wake, &changing, name.to_string(), path.replace('\\', "/")).await;
            }
        }));
    }

    async fn open_now(app: &AppCtx, inbox: &Arc<Mutex<Vec<Done>>>, wake: &Arc<dyn Fn() + Send + Sync>, changing: &Arc<tokio::sync::Mutex<()>>, name: String, path: String) {
        let _turn = changing.lock().await;
        if taskproxy::shell_view::open_project(app).is_some_and(|open| open.path.replace('\\', "/") == path) {
            Core::push(inbox, wake, Done::Failed);
            return;
        }
        match Core::run(app, "get_project_data", json!({ "project": { "name": name, "path": path } })).await {
            Ok(project) => {
                let _ = Core::run(app, "patch_app_data", json!({ "patch": { "set": { "app-current-project": { "display": name, "value": path } } }, "screen": "native-core" })).await;
                let page = moved_page(project["currentPage"].as_str().unwrap_or("/")).to_string();
                // Its logs marked for searches and reports are read into the index while it's open
                let offset = crate::clock::now().offset().local_minus_utc() as i64 / 60;
                let _ = Core::run(app, "logs_index", json!({ "offset": offset })).await;
                Core::push(inbox, wake, Done::Opened { path, page });
            }
            Err(err) => {
                Core::push(inbox, wake, Done::Alert(err, "danger"));
                Core::push(inbox, wake, Done::Failed);
            }
        }
    }

    /// Opens a saved project (after any other change going on), then its last page: in turn after the data patches
    /// sent before it (`taskproxy::app::spawn_ordered`), so a screen's draft sent for the project open now lands there
    /// before another opens (2026-12-10: opened at once, a draft sent just before could reach the services after).
    pub fn open_project(&mut self, name: &str, path: &str) {
        let (app, inbox, wake, changing) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), self.changing.clone());
        let (name, path) = (name.to_string(), path.replace('\\', "/"));
        self.kept_page = None;
        self.busy.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        taskproxy::app::spawn_ordered(app.turns(), async move { Core::open_now(&app, &inbox, &wake, &changing, name, path).await });
    }

    /// Closes the open project, saving it first, and shows home. A project that couldn't be saved stays open, saying
    /// why, so its changes aren't dropped with it (2026-12-09: the saves' answers were dropped, and it closed anyway).
    pub fn close_project(&mut self) {
        let (app, inbox, wake, changing) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), self.changing.clone());
        self.kept_page = None;
        self.busy.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _turn = changing.lock().await;
            let (saved_app, saved_project) = taskproxy::lifecycle::save_now(&app).await;
            if let Err(err) = saved_app {
                Core::push(&inbox, &wake, Done::Alert(err, "danger"));
            }
            if let Err(err) = saved_project {
                Core::push(&inbox, &wake, Done::Alert(format!("The project wasn't closed, since its data couldn't be saved: {err}"), "danger"));
                Core::push(&inbox, &wake, Done::Failed);
                return;
            }
            let _ = Core::run(&app, "clear_current_project", json!({})).await;
            let _ = Core::run(&app, "patch_app_data", json!({ "patch": { "remove": ["app-current-project"] }, "screen": "native-core" })).await;
            Core::push(&inbox, &wake, Done::Closed);
        });
    }

    /// Keeps the page shown as the open project's, so it opens there next time.
    pub fn page_shown(&mut self, path: &str) {
        if self.busy() {
            return;
        }
        let Some((id, _)) = taskproxy::shell_view::project_variables(&self.app) else { return };
        if path.is_empty() || self.kept_page.as_ref().is_some_and(|(i, p)| *i == id && p == path) {
            return;
        }
        self.kept_page = Some((id.clone(), path.to_string()));
        let app = self.app.clone();
        let path = path.to_string();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = Core::run(&app, "patch_project_data", json!({ "id": id, "patch": { "fields": { "currentPage": path } }, "screen": "native-core" })).await;
        });
    }

    /// Saves the app's data and the open project's, saying how it went in the alerts (the header's Save).
    pub fn save(&mut self) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let (saved_app, saved_project) = taskproxy::lifecycle::save_now(&app).await;
            for (result, what) in [(saved_project, "Project data"), (saved_app, "App data")] {
                Core::push(&inbox, &wake, match result {
                    Ok(()) => Done::Alert(format!("{what} saved."), "success"),
                    Err(err) => Done::Alert(err, "danger"),
                });
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The navigation and variables are read again when their files change on disk, and not for a page's file.
    #[test]
    fn the_navigation_and_variables_are_read_again_when_their_files_change() {
        assert!(super::reloads_project(&json!({ "files": [".taskproxy/Navigation.json"] })));
        assert!(super::reloads_project(&json!({ "files": [".taskproxy/pages/a.md", ".taskproxy/Variables.json"] })));
        assert!(!super::reloads_project(&json!({ "files": [".taskproxy/pages/a.md"] })));
        assert!(!super::reloads_project(&json!({})));
    }

    #[test]
    fn startup_leaves_out_what_isnt_the_apps_and_switches_scopes_on() {
        let data = json!({ "variables": ["token|secret|"], "data": { "app-theme": "x", "token": "t", "stray": 1, "app-terminal-state": {}, "app-env-page-enabled": false } });
        let patch = startup_patch(&data, Some("2.1.0"));
        let mut removed: Vec<&str> = patch["remove"].as_array().unwrap().iter().filter_map(Value::as_str).collect();
        removed.sort();
        assert_eq!(removed, ["app-terminal-state", "stray"]);
        assert_eq!(patch["set"]["app-version"], "v2.1.0");
        assert_eq!(patch["set"]["app-env-project-enabled"], true);
        assert!(patch["set"]["app-env-page-enabled"].is_null(), "switched off stays off");
        assert_eq!(moved_page("/docs"), "/files");
        assert_eq!(moved_page("/root"), "/");
        assert_eq!(moved_page("/x"), "/x");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_project_opens_on_its_last_page_and_the_page_shown_is_kept_for_next_time() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let mut core = Core::new(app.clone(), Arc::new(|| {}));
        core.open_project("Repo", &path);
        let opened = tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                if let Some(done) = core.take().into_iter().find(|d| matches!(d, Done::Opened { .. })) {
                    return done;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("opened");
        assert_eq!(opened, Done::Opened { path: path.clone(), page: String::from("/") });
        assert_eq!(taskproxy::shell_view::app_value(&app, "app-current-project")["value"], json!(path));
        core.page_shown("/files");
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                if taskproxy::shell_view::project_page(&app).as_deref() == Some("/files") {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("kept");
    }

    /// A project another window opens or closes (a remote browser's screen) is followed here, once, and one opened here
    /// isn't followed back (2027-01-01).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_project_opened_in_another_window_is_followed() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let paths: Vec<String> = ["one", "two"].iter().map(|name| {
            std::fs::create_dir_all(dir.path().join(name)).unwrap();
            dir.path().join(name).to_string_lossy().replace('\\', "/")
        }).collect();
        let (mut here, mut there) = (Core::new(app.clone(), Arc::new(|| {})), Core::new(app.clone(), Arc::new(|| {})));
        assert!(here.take().is_empty() && there.take().is_empty());
        for path in &paths {
            there.open_project("Repo", path);
            taken_until(&mut there, |d| matches!(d, Done::Opened { .. })).await;
            assert_eq!(here.take(), [Done::Opened { path: path.clone(), page: String::from("/") }]);
            assert!(here.take().is_empty() && there.take().is_empty(), "said once");
        }
        there.close_project();
        taken_until(&mut there, |d| matches!(d, Done::Closed)).await;
        assert_eq!(here.take(), [Done::Closed]);
        assert!(here.take().is_empty() && there.take().is_empty());
    }

    /// A remote browser's screen is drawn again when another window opens or closes a project, and not for other events.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_remote_screen_is_woken_when_the_project_switches() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let woken = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counting = woken.clone();
        let mut core = Core::new(app.clone(), Arc::new(move || {
            counting.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }));
        core.follow_project();
        taskproxy::shell_view::testing::send_event(&app, "run-changed", json!({}));
        assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 0);
        taskproxy::shell_view::testing::send_event(&app, taskproxy::shell_view::PROJECT_SWITCHED, json!({ "path": null }));
        assert_eq!(woken.load(std::sync::atomic::Ordering::SeqCst), 1);
    }

    /// A project whose data couldn't be saved stays open as it closes, saying why; saved, it closes (2026-12-09: the
    /// saves' answers were dropped, and it closed anyway).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_project_that_cant_be_saved_stays_open_saying_why() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let data = dir.path().join("data");
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(data.clone()), crate::host::TestHost::default());
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let mut core = Core::new(app.clone(), Arc::new(|| {}));
        core.open_project("Repo", &path);
        taken_until(&mut core, |d| matches!(d, Done::Opened { .. })).await;
        // (The data folder a file, so nothing can be written in it)
        let had = data.exists();
        if had {
            std::fs::rename(&data, dir.path().join("kept")).unwrap();
        }
        std::fs::write(&data, "").unwrap();
        core.close_project();
        let taken = taken_until(&mut core, |d| matches!(d, Done::Failed)).await;
        assert!(taken.iter().any(|d| matches!(d, Done::Alert(text, "danger") if text.contains("wasn't closed"))), "{taken:?}");
        assert!(!taken.iter().any(|d| matches!(d, Done::Closed)), "{taken:?}");
        assert!(taskproxy::shell_view::open_project(&app).is_some(), "still open");
        assert!(!core.busy());
        // Saved, it closes
        std::fs::remove_file(&data).unwrap();
        if had {
            std::fs::rename(dir.path().join("kept"), &data).unwrap();
        }
        core.close_project();
        taken_until(&mut core, |d| matches!(d, Done::Closed)).await;
        assert!(taskproxy::shell_view::open_project(&app).is_none());
    }

    /// What the core did, taken until `wanted` comes (the limit only ends a test that would hang).
    async fn taken_until(core: &mut Core, wanted: fn(&Done) -> bool) -> Vec<Done> {
        let mut taken = Vec::new();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                taken.extend(core.take());
                if taken.iter().any(wanted) {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("answered");
        taken
    }

    /// A team notification that couldn't be sent (its webhook revoked) is said in the app's alerts, naming the
    /// channel (2026-12-09: it failed silently).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_team_notification_not_sent_is_said_in_an_alert() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let mut core = Core::new(app.clone(), Arc::new(|| {}));
        core.follow_files();
        core.open_project("Repo", &path);
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !core.take().iter().any(|d| matches!(d, Done::Opened { .. })) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("opened");
        let hook = "https://hooks.slack.example.com/services/T1/B2/revoked";
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        let settings = json!({ "on": true, "kind": "slack", "webhook": "slack_hook", "runbooks": true });
        let mut set = serde_json::Map::new();
        set.insert(String::from("slack_hook"), json!(hook));
        set.insert(String::from(taskproxy::services::team_notify::SETTINGS_KEY), settings);
        Core::run(&app, "patch_project_data", json!({ "id": id, "patch": { "set": set }, "screen": "test" })).await.unwrap();
        taskproxy::os::play(&app).reply(hook, taskproxy::os::HttpReply { status: 410, ..Default::default() });
        let record = json!({ "page": "release", "title": "Release", "started": "2026-12-08T09:30:00.000Z", "ended": "2026-12-08T09:40:00.000Z", "steps": [] });
        Core::run(&app, "runbook_record", json!({ "record": record })).await.unwrap();
        let said = tokio::time::timeout(std::time::Duration::from_secs(60), async {
            loop {
                if let Some(Done::Alert(text, variant)) = core.take().into_iter().find(|d| matches!(d, Done::Alert(..))) {
                    return (text, variant);
                }
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("said");
        assert!(said.0.contains("Slack") && said.0.contains("410"), "{said:?}");
        assert_eq!(said.1, "warning");
    }

    /// Each remote screen makes its own core: dropping it removes the listener following project files, while the
    /// app lives on (the listener held a clone of its waker, and of the app).
    #[test]
    fn a_dropped_core_stops_following_files() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let mut core = Core::new(app.clone(), wake.clone());
        core.follow_files();
        assert_eq!(Arc::strong_count(&wake), 3, "this one, the core's and its listener's");
        drop(core);
        assert_eq!(Arc::strong_count(&wake), 1, "only this one, the app still running");
        drop(app);
    }
}
