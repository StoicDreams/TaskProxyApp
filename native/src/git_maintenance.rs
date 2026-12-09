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
    Done(Result<Value, String>, bool),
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
    pub busy: bool,
    pub note: Option<(String, &'static str)>,
    asking: Option<Asking>,
    pub message: String,
    /// A rewrite was made: the Git Controller reads its repo again.
    pub rewritten: bool,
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
        self.busy = true;
        self.call(app, wake, "git_big_files", json!({ "repo": repo }), move |result| Incoming::Files(r, result));
    }

    fn run(&mut self, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, name: &str, args: Value, rewrites: bool) {
        self.busy = true;
        self.note = Some((String::from("Working… a large repository can take a while."), "info"));
        self.call(app, wake, name, args, move |result| Incoming::Done(result, rewrites));
    }

    /// The tab for repo `repo` ("" the project's root).
    pub fn ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, repo: &str) {
        let items = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(|e| e.into_inner()));
        for item in items {
            match item {
                Incoming::Files(r, result) => {
                    self.busy = false;
                    if self.files.as_ref().is_some_and(|(at, _)| *at == r) {
                        self.files = Some((r, result.map(|v| v.as_array().cloned().unwrap_or_default())));
                    }
                }
                Incoming::Done(result, rewrites) => {
                    self.busy = false;
                    match result {
                        Ok(said) => self.note = Some((said.as_str().unwrap_or("Done.").to_string(), "success")),
                        Err(err) => self.note = Some((err, "danger")),
                    }
                    if rewrites {
                        self.rewritten = true;
                        self.chosen.clear();
                        self.read(app, wake, repo);
                    }
                }
            }
        }
        if self.files.as_ref().is_none_or(|(r, _)| r != repo) {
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
        let (title, text, act) = match asking {
            Asking::Remove => ("Remove from History", format!("Take {} out of every commit of every local branch and tag? Their files stay on disk, untracked. This rewrites history.", chosen.join(", ")), "Remove"),
            Asking::Squash => ("Start History Again", String::from("Make the branch checked out one commit holding its files now? Its history before is let go once compacted. This rewrites history."), "Start Again"),
            Asking::Compact => ("Compact Repository", String::from("Let go of everything no branch or tag refers to any more? What was rewritten can't be put back after this."), "Compact"),
            Asking::Push => ("Force Push", String::from("Send every local branch and tag over origin's, replacing what's there? Everyone else must then clone it afresh."), "Force Push"),
        };
        if let Some(yes) = ui.confirm_dialog(&mut open, title, &text, act, "Cancel") {
            if yes {
                match asking {
                    Asking::Remove => self.run(app, wake, "git_remove_from_history", json!({ "repo": repo, "paths": chosen }), true),
                    Asking::Squash => self.run(app, wake, "git_squash_history", json!({ "repo": repo, "message": self.message }), true),
                    Asking::Compact => self.run(app, wake, "git_compact", json!({ "repo": repo }), false),
                    Asking::Push => self.run(app, wake, "git_force_push", json!({ "repo": repo }), false),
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
                assert!(started.elapsed() < Duration::from_secs(10), "{what}: {}", h.tree().dump());
                std::thread::sleep(Duration::from_millis(5));
            }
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
