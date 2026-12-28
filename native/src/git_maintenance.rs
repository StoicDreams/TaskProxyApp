//! The Git Controller's Maintenance tab (a child of `git.rs`): what takes the room in the repository's history, and
//! making it smaller: files taken out of every commit, history started again from the files now, the repository
//! compacted, and the rewritten branches force pushed (`taskproxy::services::git_maintenance`). Each rewrite asks
//! first, saying what it does to everyone else's copies.

use crate::widgets::Action;
use fabric_ui::Ui;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

enum Incoming {
    Files(String, Result<Value, String>),
    /// An action ended: the repo it ran in, what it said, and whether it rewrote history.
    Done(String, Result<Value, String>, bool),
}

/// An action asked about first.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Asking {
    Remove,
    Squash,
    Compact,
    Push,
}

#[derive(Default)]
pub struct Maintenance {
    inbox: Arc<Mutex<Vec<Incoming>>>,
    /// The repo the list was read for, and the list.
    pub files: Option<(String, Result<Vec<Value>, String>)>,
    pub chosen: BTreeSet<String>,
    /// Whether anything asked for is still going (in whichever repo): the actions are off until it ends.
    pub busy: bool,
    /// How many asks are still going: another repo chosen meanwhile still waits for them.
    working: usize,
    pub note: Option<(String, &'static str)>,
    asking: Option<Asking>,
    /// The branch checked out, for its question.
    pub branch: Option<String>,
    pub message: String,
    /// A rewrite was made: the Git Controller reads its repo again.
    pub rewritten: bool,
}

/// What Force Push asks of the repo called `repo`, saying what's lost: origin's commits that this copy's branches don't
/// have (2026-12-10: it said only that what's there is replaced).
fn force_push_asked(repo: &str) -> String {
    format!("Send every local branch and tag of {repo} over origin's, replacing what's there? Commits on origin that your local branches don't have, such as others' pushed since you last pulled, are lost from it. Everyone else must then clone it afresh.")
}

/// A size as people read it.
pub fn size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.1} KB", b as f64 / 1024.0),
        b => format!("{b} bytes"),
    }
}

impl Maintenance {
    /// Reads the files again when next shown, unless something is still going.
    pub fn refresh(&mut self) {
        if !self.busy {
            self.files = None;
        }
    }

    fn call(&self, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (app.clone(), self.inbox.clone(), wake.clone(), name.to_string());
        taskproxy::app::spawn(async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    fn read(&mut self, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, repo: &str) {
        let r = repo.to_string();
        self.files = Some((r.clone(), Ok(Vec::new())));
        self.started();
        self.call(app, wake, "git_big_files", json!({ "repo": repo }), move |result| Incoming::Files(r, result));
    }

    fn run(&mut self, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, repo: &str, name: &str, args: Value, rewrites: bool) {
        self.started();
        self.note = Some((String::from("Working… a large repository can take a while."), "info"));
        let repo = repo.to_string();
        self.call(app, wake, name, args, move |result| Incoming::Done(repo, result, rewrites));
    }

    /// Trusts the open project, then compacts it.
    fn trust_and_compact(&mut self, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, repo: &str) {
        self.started();
        self.note = Some((String::from("Working… a large repository can take a while."), "info"));
        let path = taskproxy::shell_view::open_project_path(app).unwrap_or_default();
        let (app, inbox, wake, repo) = (app.clone(), self.inbox.clone(), wake.clone(), repo.to_string());
        taskproxy::app::spawn(async move {
            let call = async |name: &str, args: Value| taskproxy::commands::from_window(&app, crate::host::WINDOW, name, Args::new(args)?).await;
            let result = match call("trust_project", json!({ "path": path, "screen": "native-git" })).await {
                Ok(_) => call("git_compact", json!({ "repo": repo })).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Done(repo, result, false));
            }
            wake();
        });
    }

    fn started(&mut self) {
        self.working += 1;
        self.busy = true;
    }

    fn ended(&mut self) {
        self.working = self.working.saturating_sub(1);
        self.busy = self.working > 0;
    }

    /// The tab for repo `repo` ("" the project's root).
    pub fn ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, repo: &str) {
        let items = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(|e| e.into_inner()));
        for item in items {
            match item {
                Incoming::Files(r, result) => {
                    self.ended();
                    if self.files.as_ref().is_some_and(|(at, _)| *at == r) {
                        self.files = Some((r, result.map(|v| v.as_array().cloned().unwrap_or_default())));
                    }
                }
                Incoming::Done(ran_in, result, rewrites) => {
                    self.ended();
                    match result {
                        Ok(said) => self.note = Some((said.as_str().unwrap_or("Done.").to_string(), "success")),
                        Err(err) => self.note = Some((err, "danger")),
                    }
                    if rewrites {
                        self.rewritten = true;
                        // (Another repo shown meanwhile keeps its list and ticks: the one rewritten is read again
                        // once shown)
                        if ran_in == repo {
                            self.chosen.clear();
                            self.read(app, wake, repo);
                        } else if self.files.as_ref().is_some_and(|(r, _)| *r == ran_in) {
                            self.files = None;
                        }
                    }
                }
            }
        }
        if self.files.as_ref().is_none_or(|(r, _)| r != repo) {
            // (Files ticked in another repository are never taken out of this one's history)
            self.chosen.clear();
            self.asking = None;
            self.read(app, wake, repo);
        }
        ui.wrapped_label("Make the repository smaller: see what takes the room in its history, take files out of every commit, or start its history again from the files now. These rewrite history: everyone else working on it must clone it afresh (or reset to it) once it's force pushed. What each branch was is noted in .git/taskproxy-rewrite.log, so it can be put back until the repository is compacted.");
        let busy = self.busy;
        // The repository as a whole: compacted, or its rewritten branches sent (each asked first)
        let pressed = crate::layout::section_header(
            ui,
            "Repository",
            &[
                Action::new("Compact Repository", "warning").enabled(!busy),
                Action::new("Start History Again", "danger").enabled(!busy),
                Action::new("Force Push", "danger").enabled(!busy),
            ],
        );
        ui.tooltip(&pressed[0], "Let go of everything no branch or tag refers to any more");
        ui.tooltip(&pressed[1], "Make the branch checked out one commit holding its files now");
        ui.tooltip(&pressed[2], "Send every local branch and tag over origin's");
        for (at, asking) in [Asking::Compact, Asking::Squash, Asking::Push].into_iter().enumerate() {
            if pressed[at].clicked() {
                self.asking = Some(asking);
            }
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        // The files taking the room, Remove from History for those ticked
        let pressed = crate::layout::section_header(
            ui,
            "What takes the room",
            &[Action::icon("Read Again", "refresh", "secondary").enabled(!busy), Action::new("Remove from History", "danger").enabled(!busy && !self.chosen.is_empty())],
        );
        if pressed[0].clicked() {
            self.read(app, wake, repo);
        }
        if pressed[1].clicked() {
            self.asking = Some(Asking::Remove);
        }
        ui.small("Largest first. Tick files to take them out of every commit.");
        match self.files.clone().map(|(_, f)| f) {
            None | Some(Ok(_)) if busy && self.files.as_ref().is_some_and(|(_, f)| f.as_ref().is_ok_and(Vec::is_empty)) => {
                ui.weak("Reading the history…");
            }
            Some(Err(err)) => {
                crate::widgets::alert(ui, &err, "danger", false);
            }
            Some(Ok(list)) if list.is_empty() => {
                crate::layout::empty_state(ui, "Nothing in the history yet", "Once the repository has commits, the files taking the most room in them are listed here.", None);
            }
            Some(Ok(list)) => {
                ui.scroll_area("maintenance-files", 420.0, |ui| {
                    for f in &list {
                        let path = f["path"].as_str().unwrap_or_default().to_string();
                        let mut on = self.chosen.contains(&path);
                        let versions = f["versions"].as_u64().unwrap_or(0);
                        let label = format!(
                            "{path}  {} in {versions} version{}, the largest {}{}",
                            size(f["total"].as_u64().unwrap_or(0)),
                            if versions == 1 { "" } else { "s" },
                            size(f["largest"].as_u64().unwrap_or(0)),
                            if f["current"] == true { "" } else { " (deleted since)" }
                        );
                        if ui.push_id(("maintenance", &path), |ui| ui.checkbox(&mut on, &label)).changed() {
                            if on {
                                self.chosen.insert(path.clone());
                            } else {
                                self.chosen.remove(&path);
                            }
                        }
                    }
                });
            }
            None => {}
        }
        self.ask_ui(ui, app, wake, repo);
    }

    fn ask_ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, repo: &str) {
        let Some(asking) = self.asking else { return };
        let mut open = true;
        let chosen: Vec<String> = self.chosen.iter().cloned().collect();
        let trusted = taskproxy::shell_view::open_project_trusted(app);
        let called = crate::git::repo_called(app, repo);
        let branch = self.branch.as_deref().unwrap_or("the branch checked out");
        let (title, text, act) = match asking {
            Asking::Remove => ("Remove from History", format!("Take {} out of every commit of every local branch and tag of {called}? Their files stay on disk, untracked. This rewrites history.", chosen.join(", ")), "Remove"),
            Asking::Squash => ("Start History Again", format!("Make {branch} in {called} one commit holding its files now? Its history before is let go once compacted. This rewrites history."), "Start Again"),
            Asking::Compact if !trusted => ("Compact Repository", format!("Let go of everything in {called} no branch or tag refers to any more? What was rewritten can't be put back after this. This runs git, which starts any program this repository's settings name, with everything your user account can do. Only continue if you trust this project."), "Trust Project & Compact"),
            Asking::Compact => ("Compact Repository", format!("Let go of everything in {called} no branch or tag refers to any more? What was rewritten can't be put back after this."), "Compact"),
            Asking::Push => ("Force Push", force_push_asked(&called), "Force Push"),
        };
        if let Some(yes) = ui.confirm_dialog(&mut open, title, &text, act, "Cancel") {
            if yes {
                match asking {
                    Asking::Remove => self.run(app, wake, repo, "git_remove_from_history", json!({ "repo": repo, "paths": chosen }), true),
                    Asking::Squash => self.run(app, wake, repo, "git_squash_history", json!({ "repo": repo, "message": self.message }), true),
                    Asking::Compact if !trusted => self.trust_and_compact(app, wake, repo),
                    Asking::Compact => self.run(app, wake, repo, "git_compact", json!({ "repo": repo }), false),
                    Asking::Push => self.run(app, wake, repo, "git_force_push", json!({ "repo": repo }), false),
                }
            }
            self.asking = None;
        } else if !open {
            self.asking = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};
    use std::time::{Duration, Instant};

    #[test]
    fn sizes_read_as_people_write_them() {
        assert_eq!(size(512), "512 bytes");
        assert_eq!(size(2048), "2.0 KB");
        assert_eq!(size(5 * 1024 * 1024), "5.0 MB");
    }

    /// Files ticked in one repository aren't kept ticked when the tab shows another, where Remove from History would
    /// take them out of that one's history.
    #[test]
    fn files_ticked_in_one_repository_are_let_go_in_another() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let tab = std::rc::Rc::new(std::cell::RefCell::new(Maintenance::default()));
        tab.borrow_mut().files = Some((String::from("first"), Ok(vec![json!({ "path": "big.bin", "total": 9, "largest": 9, "versions": 1, "current": true })])));
        tab.borrow_mut().chosen.insert(String::from("big.bin"));
        tab.borrow_mut().asking = Some(Asking::Remove);
        let repo = std::rc::Rc::new(std::cell::RefCell::new(String::from("first")));
        let (drawn, drawn_app, shown) = (tab.clone(), app.clone(), repo.clone());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui, &drawn_app, &wake, &shown.borrow()));
        h.set_size(fabric_ui::vec2(1200.0, 1200.0)).step();
        assert!(tab.borrow().chosen.contains("big.bin"), "kept while its repository shows");
        *repo.borrow_mut() = String::from("second");
        h.step();
        assert!(tab.borrow().chosen.is_empty(), "let go in another repository");
        assert!(h.query(Role::AlertDialog, "Remove from History").is_none(), "nothing asked about in another repository");
    }

    /// Compacting in a project not trusted says so and asks to trust it: only that button trusts it, then compacts.
    #[tokio::test(flavor = "multi_thread")]
    async fn compact_in_a_project_not_trusted_asks_to_trust_it_first() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        std::fs::create_dir_all(&root).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Shop", "path": path } })).unwrap()).await.unwrap();
        let tab = std::rc::Rc::new(std::cell::RefCell::new(Maintenance::default()));
        let (drawn, drawn_app) = (tab.clone(), app.clone());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui, &drawn_app, &wake, &path));
        h.set_size(fabric_ui::vec2(1200.0, 1200.0)).steps(2);
        tab.borrow_mut().asking = Some(Asking::Compact);
        h.steps(2);
        assert!(h.query(Role::Button, "Compact").is_none(), "{}", h.tree().dump());
        h.click(Role::Button, "Cancel").step();
        assert!(!taskproxy::shell_view::open_project_trusted(&app));
        tab.borrow_mut().asking = Some(Asking::Compact);
        h.steps(2);
        h.click(Role::Button, "Trust Project & Compact").step();
        crate::ui::settled(&mut h).await;
        assert!(taskproxy::shell_view::open_project_trusted(&app));
    }

    /// A rewrite running in one repository while another was chosen: the other's list being read set the tab idle
    /// (its actions on) while the rewrite still ran, and the rewrite's end let go of the other's ticks and read it.
    #[test]
    fn a_rewrite_in_one_repository_keeps_the_tab_busy_and_leaves_another_shown() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let tab = std::rc::Rc::new(std::cell::RefCell::new(Maintenance::default()));
        let list = vec![json!({ "path": "big.bin", "total": 9, "largest": 9, "versions": 1, "current": true })];
        {
            let mut t = tab.borrow_mut();
            // Remove from History running in "first", then "second" chosen and its list asked for
            t.started();
            t.started();
            t.files = Some((String::from("second"), Ok(Vec::new())));
            t.inbox.lock().unwrap().push(Incoming::Files(String::from("second"), Ok(Value::Array(list.clone()))));
        }
        let (drawn, drawn_app) = (tab.clone(), app.clone());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui, &drawn_app, &wake, "second"));
        h.set_size(fabric_ui::vec2(1200.0, 1200.0)).step();
        assert!(tab.borrow().busy, "the rewrite in the first still runs");
        tab.borrow_mut().chosen.insert(String::from("big.bin"));
        tab.borrow().inbox.lock().unwrap().push(Incoming::Done(String::from("first"), Ok(json!("Removed.")), true));
        h.step();
        let t = tab.borrow();
        assert!(!t.busy && t.rewritten);
        assert!(t.chosen.contains("big.bin"), "the second's ticks are kept");
        assert_eq!(t.files.as_ref().map(|(r, f)| (r.as_str(), f.as_ref().map(Vec::len))), Some(("second", Ok(1))), "the second's list isn't read again");
    }

    /// Force Push asks first, saying origin's commits this copy doesn't have are lost.
    #[test]
    fn force_push_asks_first_saying_what_is_lost() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let tab = std::rc::Rc::new(std::cell::RefCell::new(Maintenance::default()));
        tab.borrow_mut().files = Some((String::new(), Ok(Vec::new())));
        let (drawn, drawn_app) = (tab.clone(), app.clone());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui, &drawn_app, &wake, ""));
        h.set_size(fabric_ui::vec2(1200.0, 1200.0)).step();
        h.click(Role::Button, "Force Push").steps(2);
        h.get(Role::AlertDialog, "Force Push");
        assert!(h.tree().dump().contains("are lost from it"), "{}", h.tree().dump());
        // Each names the repo, and the branch, it's about (2026-12-28)
        for (asking, says) in [(Asking::Push, "tag of ui over origin's"), (Asking::Squash, "Make main in ui one commit"), (Asking::Compact, "everything in ui no branch")] {
            let tab = std::rc::Rc::new(std::cell::RefCell::new(Maintenance { asking: Some(asking), branch: Some(String::from("main")), ..Maintenance::default() }));
            let (app, wake): (_, Arc<dyn Fn() + Send + Sync>) = (app.clone(), Arc::new(|| {}));
            let mut h = Harness::new(move |ui| tab.borrow_mut().ask_ui(ui, &app, &wake, "libs/ui"));
            h.set_size(fabric_ui::vec2(1200.0, 1200.0)).steps(2);
            assert!(h.tree().dump().contains(says), "{says}: {}", h.tree().dump());
        }
    }

    /// The tab lists what takes the room, and a file ticked and removed (asked first) is in no commit after.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_large_file_is_listed_and_removed_from_history_once_asked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("assets")).unwrap();
        std::fs::write(root.join("assets/video.bin"), vec![7u8; 80_000]).unwrap();
        std::fs::write(root.join("README.md"), "hi").unwrap();
        crate::repo_setup::TEST.init(&root).unwrap();
        crate::repo_setup::TEST.commit_all(&root, "Start").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let tab = std::rc::Rc::new(std::cell::RefCell::new(Maintenance::default()));
        let (drawn, drawn_app) = (tab.clone(), app.clone());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui, &drawn_app, &wake, ""));
        h.set_size(fabric_ui::vec2(1200.0, 1200.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            loop {
                h.step();
                if done(h) {
                    break;
                }
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        let label = "assets/video.bin  78.1 KB in 1 version, the largest 78.1 KB";
        until(&mut h, "listed", &|h| h.query(Role::CheckBox, label).is_some());
        h.click(Role::CheckBox, label).step();
        h.click(Role::Button, "Remove from History").steps(2);
        h.get(Role::AlertDialog, "Remove from History");
        h.click(Role::Button, "Remove").step();
        until(&mut h, "removed", &|_| tab.borrow().rewritten && !tab.borrow().busy);
        let repo = git2::Repository::open(&root).unwrap();
        let head = repo.head().unwrap().peel_to_tree().unwrap();
        assert!(head.get_path(std::path::Path::new("assets/video.bin")).is_err(), "in no commit");
        assert!(root.join("assets/video.bin").is_file(), "left on disk");
    }
}
