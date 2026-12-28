//! The nav's project picker, as the web one (`app-project-dropdown`, a `webui-select`): each saved project with its
//! icon (or a tile of its initials) and its git status (CI, changed files, commits behind and ahead) as badges. The
//! status is read as the projects change, then sent by the services as each repo changes (`git_watch`); CI results are
//! read every 30 seconds, and the remotes fetched every five minutes; icons are read when the projects change.

use fabric_ui::{Rect, Response, Role, TextureId, Ui};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::shell_view::ProjectEntry;

/// How often CI results are read.
const CI_EVERY: Duration = Duration::from_secs(30);

const FETCH_EVERY: Duration = Duration::from_secs(300);

enum Incoming {
    /// Every project's status and CI result, for the ask they answer (by its number).
    Status(u64, Value),
    Ci(u64, Value),
    /// One project's status (false) or CI result (true), sent as each is read.
    One(bool, String, Value),
    /// Each project's icon, decoded off the window's thread and the runtime's (None: it can't be drawn), for the read
    /// it answers (by its number).
    Icons(u64, Vec<(String, Option<fabric_ui::images::DecodedImage>)>),
    Fetched,
}

pub struct ProjectPicker {
    /// The event listener `new` added, removed when this is dropped (each remote screen makes its own).
    listener: u64,
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    /// Each project's status and CI result, by its path.
    pub status: Value,
    pub ci: Value,
    /// Each project's icon as decoded, until it's given to the context, and as given to it (None: none, or it can't
    /// be drawn).
    icon_images: HashMap<String, Option<fabric_ui::images::DecodedImage>>,
    icons: HashMap<String, Option<TextureId>>,
    /// Pictures no longer shown, let go with the next frame.
    stale: Vec<TextureId>,
    /// The projects the icons were read for.
    icons_for: Vec<String>,
    asked: Option<Instant>,
    /// Whether every project's git status was asked for since the projects changed.
    status_read: bool,
    fetched: Option<Instant>,
    /// The number of the last status ask and icon read: an answer to an older one, landing after it, is let go.
    status_asked: u64,
    icons_asked: u64,
}

/// Paths as Rust compares them: either slash.
fn key(path: &str) -> String {
    path.replace('\\', "/")
}

/// Each project's icon in `get_project_icons`' answer, decoded (None: it can't be drawn).
fn decode_icons(list: &Value) -> Vec<(String, Option<fabric_ui::images::DecodedImage>)> {
    use base64::Engine;
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let path = key(item["path"].as_str()?);
            let (_, encoded) = item["icon"].as_str()?.split_once(";base64,")?;
            let bytes = base64::engine::general_purpose::STANDARD.decode(encoded).ok()?;
            Some((path, crate::widgets::decode_picture(&bytes)))
        })
        .collect()
}

impl Drop for ProjectPicker {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl ProjectPicker {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> ProjectPicker {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            // Each project's markers as they're read, rather than all of them once the slowest is
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                if let Some((ci, path, value)) = crate::git::project_status_event(event, payload)
                    && let Ok(mut inbox) = inbox.lock()
                {
                    inbox.push(Incoming::One(ci, path, value));
                    wake();
                }
            })
        };
        ProjectPicker {
            listener,
            app,
            wake,
            inbox,
            status: Value::Null,
            ci: Value::Null,
            icon_images: HashMap::new(),
            icons: HashMap::new(),
            stale: Vec::new(),
            icons_for: Vec::new(),
            asked: None,
            status_read: false,
            fetched: None,
            status_asked: 0,
            icons_asked: 0,
        }
    }

    fn call(&self, name: &'static str, args: Value, done: impl FnOnce(Result<Value, String>) -> Option<Incoming> + Send + 'static) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, name, args).await,
                Err(err) => Err(err),
            };
            if let Some(item) = done(result)
                && let Ok(mut inbox) = inbox.lock()
            {
                inbox.push(item);
            }
            wake();
        });
    }

    /// The open project's repo chosen in the Git Controller, which its status is of.
    fn current_repo(&self) -> Value {
        let repo = taskproxy::shell_view::project_value(&self.app, "selectedGitRepo").map(|(_, v)| v).unwrap_or_default();
        match repo {
            Value::Object(o) => o.get("value").cloned().unwrap_or_default(),
            Value::String(s) => Value::String(s),
            _ => Value::Null,
        }
    }

    /// Asks again when it's time, and takes in what came.
    pub fn tick(&mut self, projects: &[ProjectEntry]) {
        let items: Vec<Incoming> = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Status(n, v) if n == self.status_asked => crate::git::fill_project_values(&mut self.status, v),
                Incoming::Ci(n, v) if n == self.status_asked => self.ci = v,
                Incoming::Status(..) | Incoming::Ci(..) => {}
                Incoming::One(ci, path, value) => crate::git::set_project_value(if ci { &mut self.ci } else { &mut self.status }, path, value),
                Incoming::Icons(n, list) if n == self.icons_asked => {
                    self.stale.extend(self.icons.drain().filter_map(|(_, t)| t));
                    self.icon_images = list.into_iter().collect();
                }
                Incoming::Icons(..) => {}
                // (CI results of what was fetched; the services send the new ahead and behind counts)
                Incoming::Fetched => self.asked = None,
            }
        }
        if projects.is_empty() {
            return;
        }
        let paths: Vec<String> = projects.iter().map(|p| key(&p.path)).collect();
        if paths != self.icons_for {
            self.icons_for = paths;
            self.read_icons();
            (self.asked, self.status_read) = (None, false);
        }
        if self.fetched.is_none_or(|at| at.elapsed() >= FETCH_EVERY) {
            self.fetched = Some(Instant::now());
            self.call("fetch_project_remotes", json!({}), |_| Some(Incoming::Fetched));
        }
        if self.asked.is_none_or(|at| at.elapsed() >= CI_EVERY) {
            self.asked = Some(Instant::now());
            let repo = self.current_repo();
            self.status_asked += 1;
            let n = self.status_asked;
            if !std::mem::replace(&mut self.status_read, true) {
                self.call("get_project_git_status", json!({ "currentRepo": repo }), move |r| r.ok().map(|v| Incoming::Status(n, v)));
            }
            self.call("get_project_ci_status", json!({ "currentRepo": repo }), move |r| r.ok().map(|v| Incoming::Ci(n, v)));
            self.wake_after(CI_EVERY);
        }
    }

    fn wake_after(&self, wait: Duration) {
        let wake = self.wake.clone();
        taskproxy::app::spawn(async move {
            tokio::time::sleep(wait).await;
            wake();
        });
    }

    /// Reads every project's icon again (a project's icon was changed).
    pub fn read_icons(&mut self) {
        self.icons_asked += 1;
        let n = self.icons_asked;
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let asked = match Args::new(json!({})) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_project_icons", args).await,
                Err(err) => Err(err),
            };
            let Ok(list) = asked else {
                wake();
                return;
            };
            // (Decoded on a thread for blocking work, never the window's (forty projects' logos took it seconds) nor
            // the runtime's, which a picture taking seconds would hold from every other answer)
            let icons = taskproxy::app::spawn_blocking(move || decode_icons(&list)).await.unwrap_or_default();
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Icons(n, icons));
            }
            wake();
        });
    }

    /// A project's icon in `rect`, when it has one that can be drawn: more than 0 then (else the picker draws its
    /// monogram).
    fn icon(&mut self, ui: &mut Ui, path: &str, rect: Rect) -> f32 {
        let path = key(path);
        let texture = match self.icons.get(&path) {
            Some(t) => *t,
            None => {
                let t = self.icon_images.remove(&path).flatten().and_then(|image| ui.ctx().load_image(image.width, image.height, image.rgba));
                self.icons.insert(path.clone(), t);
                t
            }
        };
        match texture {
            Some(t) => {
                ui.paint_image(t, rect, fabric_ui::Color::WHITE);
                1.0
            }
            None => 0.0,
        }
    }

    /// The picker across the nav, on the project `open` (none: nothing chosen); the project picked, when one is.
    pub fn ui(&mut self, ui: &mut Ui, projects: &[ProjectEntry], open: Option<&str>) -> Option<usize> {
        self.tick(projects);
        for texture in std::mem::take(&mut self.stale) {
            ui.ctx().free_image(texture);
        }
        let names: Vec<&str> = projects.iter().map(|p| p.name.as_str()).collect();
        let mut at = open.and_then(|o| projects.iter().position(|p| key(&p.path) == key(o))).unwrap_or(usize::MAX);
        let before = at;
        let (status, ci) = (self.status.clone(), self.ci.clone());
        // Tiles 8 times the text size, as the web picker's (`item-size="8em"`)
        let look = fabric_ui::TileSelect { item_size: Some(ui.theme().text_size * 8.0), ..Default::default() };
        let picker: Response = ui.tile_select_with("", &mut at, &names, look, |ui, i, part, rect| {
            let Some(project) = projects.get(i) else { return 0.0 };
            match part {
                fabric_ui::TilePart::Picture => self.icon(ui, &project.path, rect),
                // (Its tile's badges fill their row, twice the field's, drawn over the picture where they meet)
                fabric_ui::TilePart::Badge => crate::widgets::git_markers_sized(ui, &status[&project.path], &ci[&project.path], rect, rect.height()),
            }
        });
        // (Named Project for a screen reader, its status said with the project)
        let said = projects.get(at).map(|p| crate::git::repo_markers(&status[&p.path], &ci[&p.path])).unwrap_or_default();
        ui.access(&picker, Role::ComboBox, "Project").description = (!said.is_empty()).then_some(said);
        (picker.changed() && at != before && at < projects.len()).then_some(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::Harness;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[test]
    fn the_picker_lists_the_projects_and_says_which_was_picked() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let picker = Rc::new(RefCell::new(ProjectPicker::new(app, Arc::new(|| {}))));
        let projects = vec![
            ProjectEntry { name: "Acme Storefront".into(), path: "/a".into() },
            ProjectEntry { name: "Docs".into(), path: "/b".into() },
        ];
        // (Its status as the services gave it, with nothing asked again for a while)
        {
            let mut p = picker.borrow_mut();
            p.status = json!({ "/a": { "changes": 2, "ahead": 1 } });
            (p.asked, p.fetched, p.icons_for) = (Some(Instant::now()), Some(Instant::now()), vec![String::from("/a"), String::from("/b")]);
        }
        let picked = Rc::new(RefCell::new(None));
        let (drawn, seen) = (picker.clone(), picked.clone());
        let mut harness = Harness::new(move |ui| {
            if let Some(i) = drawn.borrow_mut().ui(ui, &projects, Some("/a")) {
                *seen.borrow_mut() = Some(i);
            }
        });
        harness.step();
        let field = harness.get(Role::ComboBox, "Project");
        assert_eq!(field.value.as_deref(), Some("Acme Storefront"));
        assert_eq!(field.description.as_deref(), Some("2 changed, 1 ahead"));
        harness.click(Role::ComboBox, "Project").step();
        harness.step();
        harness.click(Role::ListBoxOption, "Docs").step();
        assert_eq!(*picked.borrow(), Some(1));
    }

    /// Projects' icons are decoded off the window's thread (2026-12-06: forty logos decoded as the picker drew held
    /// the window), and show once they are.
    #[test]
    fn icons_are_decoded_off_the_windows_thread() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(repo.join(".taskproxy")).unwrap();
        std::fs::write(repo.join("logo.svg"), r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8" fill="#0f766e"/></svg>"##).unwrap();
        std::fs::write(repo.join(".taskproxy/Project.json"), r#"{"icon":"logo.svg"}"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = repo.to_string_lossy().replace('\\', "/");
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &path);
        let picker = Rc::new(RefCell::new(ProjectPicker::new(app, Arc::new(|| {}))));
        {
            let mut p = picker.borrow_mut();
            (p.asked, p.fetched) = (Some(Instant::now()), Some(Instant::now()));
        }
        let projects = vec![ProjectEntry { name: "Repo".into(), path: path.clone() }];
        let drawn = picker.clone();
        let mut harness = Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui, &projects, Some(&path));
        });
        let before = crate::widgets::DECODED_HERE.with(|n| n.get());
        // (Decoded off the window's thread: waited for, failing after 60 s only to end a test that would hang)
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        loop {
            harness.step();
            if picker.borrow().icons.values().any(Option::is_some) {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "the icon never showed");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(picker.borrow().icons.values().any(Option::is_some), "the icon shows");
        assert_eq!(crate::widgets::DECODED_HERE.with(|n| n.get()), before, "nothing decoded on the window's thread");
    }

    /// A project's icon is decoded on a thread for blocking work, not on the runtime's (a picture taking seconds held
    /// that thread from every other answer). The runtime here is the test's one thread, so anything decoded on the
    /// runtime is decoded here.
    #[tokio::test]
    async fn icons_are_decoded_off_the_runtimes_threads() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(repo.join(".taskproxy")).unwrap();
        std::fs::write(repo.join("logo.svg"), r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 8 8"><rect width="8" height="8" fill="#0f766e"/></svg>"##).unwrap();
        std::fs::write(repo.join(".taskproxy/Project.json"), r#"{"icon":"logo.svg"}"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = repo.to_string_lossy().replace('\\', "/");
        taskproxy::shell_view::testing::remember_project(&app, "Repo", &path);
        let picker = Rc::new(RefCell::new(ProjectPicker::new(app, Arc::new(|| {}))));
        {
            let mut p = picker.borrow_mut();
            (p.asked, p.fetched) = (Some(Instant::now()), Some(Instant::now()));
        }
        let projects = vec![ProjectEntry { name: "Repo".into(), path: path.clone() }];
        let drawn = picker.clone();
        let mut harness = Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui, &projects, Some(&path));
        });
        let before = crate::widgets::DECODED_HERE.with(|n| n.get());
        // (Waited for, the runtime running between frames: failing after 60 s only to end a test that would hang)
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        loop {
            harness.step();
            if picker.borrow().icons.values().any(Option::is_some) {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "the icon never showed");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert_eq!(crate::widgets::DECODED_HERE.with(|n| n.get()), before, "nothing decoded on the runtime's thread");
    }

    /// Icons read for an older list of projects, landing after a newer read's, are let go (they named the projects as
    /// they were); so is a status asked before the newest.
    #[test]
    fn an_older_reads_answer_landing_late_is_let_go() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut picker = ProjectPicker::new(app, Arc::new(|| {}));
        (picker.icons_asked, picker.status_asked) = (2, 2);
        let picture = || Some(fabric_ui::images::DecodedImage { width: 1, height: 1, rgba: vec![0, 0, 0, 255] });
        picker.inbox.lock().unwrap().push(Incoming::Icons(2, vec![(String::from("/new"), picture())]));
        picker.inbox.lock().unwrap().push(Incoming::Status(2, json!({ "/new": { "changes": 1 } })));
        picker.inbox.lock().unwrap().push(Incoming::Icons(1, vec![(String::from("/old"), picture())]));
        picker.inbox.lock().unwrap().push(Incoming::Status(1, json!({ "/old": { "changes": 9 } })));
        picker.tick(&[]);
        assert!(picker.icon_images.contains_key("/new") && !picker.icon_images.contains_key("/old"), "the newest read's icons");
        assert_eq!(picker.status, json!({ "/new": { "changes": 1 } }), "the newest ask's status");
    }

    /// A status the services sent since every project's was asked for stays when that answer lands after it: a commit
    /// made meanwhile was shown, then its files counted again.
    #[test]
    fn a_status_sent_since_is_kept_over_an_older_answer() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut picker = ProjectPicker::new(app.clone(), Arc::new(|| {}));
        taskproxy::shell_view::testing::send_event(&app, "project-git-status", json!({ "path": "/a", "status": { "changes": 0 } }));
        picker.inbox.lock().unwrap().push(Incoming::Status(0, json!({ "/a": { "changes": 6 }, "/b": { "changes": 2 } })));
        picker.tick(&[]);
        assert_eq!(picker.status, json!({ "/a": { "changes": 0 }, "/b": { "changes": 2 } }));
    }

    #[test]
    fn badges_are_as_web_ui_has_them() {
        assert_eq!(
            crate::widgets::git_marker_specs(&json!({ "changes": 3, "behind": 0, "ahead": 1 }), &json!({ "state": "failure" })),
            ["xmark|theme:danger", "code-commit|theme:info|count:3", "upload|theme:success|count:1"]
        );
        assert!(crate::widgets::git_marker_specs(&Value::Null, &Value::Null).is_empty());
    }

    /// Each remote screen makes its own: dropping it removes its event listener, while the app lives on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_projectpicker_stops_listening() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let woken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> = {
            let woken = woken.clone();
            std::sync::Arc::new(move || {
                woken.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            })
        };
        let woken_now = || woken.load(std::sync::atomic::Ordering::SeqCst);
        let shown = crate::project_picker::ProjectPicker::new(app.clone(), wake);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "project-git-status", serde_json::json!({ "path": "/project", "status": {} }));
        assert!(woken_now() > before, "heard while shown");
        drop(shown);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "project-git-status", serde_json::json!({ "path": "/project", "status": {} }));
        assert_eq!(woken_now(), before, "not heard once dropped");
    }
}
