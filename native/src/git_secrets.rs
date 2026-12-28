//! The Git Controller's Secrets tab (a child of `git.rs`): what the next commit would take checked for secrets
//! (`secrets_check`), and the branch's history (`secrets_history`), each finding shown with its file and line, its
//! value masked and the variable it's the value of; and dealt with: a variable used for it (`secrets_draft` shows the
//! line drafted, `secrets_fix` writes it, keeping the value as a secret variable when asked), its file ignored
//! (`secrets_ignore`; a file git already tracks is then always left out of commits), or marked as not a secret
//! (`secrets_not_secret`, kept in `.taskproxy/` for the team). A commit the queue stopped for secrets lands here with
//! its findings. History found is replaced in every commit on request (`secrets_remove_from_history`), with the steps
//! round it.

use crate::widgets::Action;
use fabric_ui::Ui;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

type Wake = Arc<dyn Fn() + Send + Sync>;

enum Incoming {
    /// A check of what the next commit would take: the repo it's for, and what was found.
    Checked(String, Result<Value, String>),
    History(String, Result<Value, String>),
    Drafted(u64, Result<Value, String>),
    /// A fix ended: what it said, and (for Ignore File) whether git tracks the file, so it's left out of commits.
    Fixed { result: Result<Value, String>, leave_out: Option<String> },
    Rewritten(Result<Value, String>),
    /// A Revoke link couldn't be opened: why.
    LinkFailed(String),
}

/// How a value is taken out of its line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Env,
    Placeholder,
}

impl Way {
    fn id(self) -> &'static str {
        match self {
            Way::Env => "env",
            Way::Placeholder => "placeholder",
        }
    }
}

/// Use a Variable, open for one finding.
pub struct Using {
    pub finding: Value,
    pub way: Way,
    /// The names offered: the one suggested, then the project's secret variables; the last is typed.
    pub names: Vec<String>,
    pub chosen: usize,
    pub typed: String,
    pub keep: bool,
    /// The line drafted for the choices as they were when asked (`asked`), or why it can't be.
    pub drafted: Option<Result<String, String>>,
    asked: u64,
    drafted_for: Option<(Way, String)>,
}

impl Using {
    /// The variable's name chosen.
    pub fn name(&self) -> String {
        match self.names.get(self.chosen) {
            Some(name) => name.clone(),
            None => self.typed.trim().to_string(),
        }
    }
}

#[derive(Default)]
pub struct Secrets {
    inbox: Arc<Mutex<Vec<Incoming>>>,
    /// The repo checked, and what the next commit would take that looks like a secret (None: not checked yet).
    pub found: Option<(String, Vec<Value>)>,
    /// The repo whose history was checked, and what it holds.
    pub history: Option<(String, Vec<Value>)>,
    /// The history findings ticked to replace.
    pub chosen: BTreeSet<String>,
    pub checking: bool,
    pub reading_history: bool,
    /// A fix or rewrite is going.
    pub busy: bool,
    pub note: Option<(String, &'static str)>,
    pub history_note: Option<(String, &'static str)>,
    pub using: Option<Using>,
    asking_rewrite: bool,
    /// A file git tracks that was ignored: the Git Controller always leaves it out of commits.
    pub leave_out: Vec<String>,
    /// A file was changed: the Git Controller reads the changes again.
    pub changed: bool,
    asks: u64,
}

/// A finding's place: `file:line`, or the file.
pub fn place(finding: &Value) -> String {
    let file = finding["file"].as_str().unwrap_or_default();
    match finding["line"].as_u64() {
        Some(line) => format!("{file}:{line}"),
        None => file.to_string(),
    }
}

/// A finding's title: where, and what it is.
pub fn title(finding: &Value) -> String {
    format!("{}  {}", place(finding), finding["what"].as_str().unwrap_or_default())
}

impl Secrets {
    /// Forgets what was found, to be checked again, unless something is still going.
    pub fn refresh(&mut self) {
        if !(self.checking || self.reading_history || self.busy || self.using.is_some()) {
            *self = Secrets::default();
        }
    }

    fn call(&self, app: &AppCtx, wake: &Wake, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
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

    /// Checks what the next commit of `files` in `repo` would take.
    pub fn check(&mut self, app: &AppCtx, wake: &Wake, repo: &str, files: Vec<String>) {
        self.checking = true;
        let r = repo.to_string();
        self.call(app, wake, "secrets_check", json!({ "repo": repo, "files": files }), move |result| Incoming::Checked(r, result));
    }

    /// Shows the findings a commit was stopped for, in `repo`.
    pub fn stopped(&mut self, repo: &str, findings: Vec<Value>) {
        self.found = Some((repo.to_string(), findings));
        self.note = None;
    }

    /// How many findings the next commit has, for the tab's name.
    pub fn count(&self, repo: &str) -> usize {
        self.found.as_ref().filter(|(r, _)| r == repo).map_or(0, |(_, f)| f.len())
    }

    fn receive(&mut self, app: &AppCtx, wake: &Wake, repo: &str, files: &[String], item: Incoming) {
        match item {
            Incoming::Checked(r, result) => {
                self.checking = false;
                match result {
                    Ok(found) => {
                        let found = found.as_array().cloned().unwrap_or_default();
                        if found.is_empty() {
                            self.note = Some((String::from("Nothing that looks like a secret in the files to commit."), "success"));
                        } else {
                            self.note = None;
                        }
                        self.found = Some((r, found));
                    }
                    Err(err) => self.note = Some((err, "danger")),
                }
            }
            Incoming::History(r, result) => {
                self.reading_history = false;
                self.chosen.clear();
                match result {
                    Ok(found) => {
                        let found = found.as_array().cloned().unwrap_or_default();
                        self.history_note = found.is_empty().then(|| (String::from("No secret found in the branch's history."), "success"));
                        self.history = Some((r, found));
                    }
                    Err(err) => self.history_note = Some((err, "danger")),
                }
            }
            Incoming::Drafted(asked, result) => {
                if let Some(using) = &mut self.using
                    && using.asked == asked
                {
                    using.drafted = Some(result.map(|v| v["line"].as_str().unwrap_or_default().to_string()));
                }
            }
            Incoming::Fixed { result, leave_out } => {
                self.busy = false;
                match result {
                    Ok(said) => {
                        let mut text = said.as_str().map(str::to_string).unwrap_or_else(|| String::from("Done."));
                        if let Some(file) = leave_out {
                            if said["tracked"] == true {
                                text = format!("Added {file} to .gitignore. Git tracks it already, so it's always left out of commits now; its committed copy stays in the history (check the history below).");
                                self.leave_out.push(file);
                            } else {
                                text = format!("Added {file} to .gitignore.");
                            }
                        }
                        self.note = Some((text, "success"));
                        self.changed = true;
                        // What's left is checked again
                        self.check(app, wake, repo, files.to_vec());
                    }
                    Err(err) => self.note = Some((err, "danger")),
                }
            }
            Incoming::Rewritten(result) => {
                self.busy = false;
                match result {
                    Ok(said) => {
                        self.history_note = Some((said.as_str().unwrap_or("Done.").to_string(), "success"));
                        self.changed = true;
                        self.reading_history = true;
                        let r = repo.to_string();
                        self.call(app, wake, "secrets_history", json!({ "repo": repo }), move |result| Incoming::History(r, result));
                    }
                    Err(err) => self.history_note = Some((err, "danger")),
                }
            }
            // (Said, and nothing else: taken as a rewrite's end, it let a second rewrite start while one still ran)
            Incoming::LinkFailed(err) => self.history_note = Some((err, "danger")),
        }
    }

    /// The tab for repo `repo` ("" the project's root), `files` the files the next commit takes.
    pub fn ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Wake, repo: &str, files: &[String]) {
        let items = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(|e| e.into_inner()));
        for item in items {
            self.receive(app, wake, repo, files, item);
        }
        if self.found.as_ref().is_some_and(|(r, _)| r != repo) {
            self.found = None;
            self.note = None;
        }
        if self.history.as_ref().is_some_and(|(r, _)| r != repo) {
            self.history = None;
            self.history_note = None;
            self.chosen.clear();
        }
        ui.wrapped_label("Every commit is checked for secrets first: the values of your secret variables and git tokens, common key shapes (GitHub, AWS, Azure, Stripe, Slack and others, private keys, connection strings with passwords), and files such as .env that usually hold them. A commit with one is stopped until each is dealt with here.");
        self.next_commit_ui(ui, app, wake, repo, files);
        self.history_ui(ui, app, wake, repo);
        self.using_ui(ui, app, wake, repo);
    }

    fn next_commit_ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Wake, repo: &str, files: &[String]) {
        let pressed = crate::layout::section_header(ui, "The next commit", &[Action::icon("Check Now", "magnifying-glass", "primary").enabled(!self.checking && !files.is_empty())]);
        ui.tooltip(&pressed[0], "Check the files included in the next commit");
        if pressed[0].clicked() {
            self.check(app, wake, repo, files.to_vec());
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        if self.checking {
            ui.weak("Checking…");
        }
        let found = self.found.as_ref().map(|(_, f)| f.clone()).unwrap_or_default();
        if self.found.is_none() && !self.checking {
            ui.small(if files.is_empty() { "No files are included in the next commit." } else { "Check Now looks through the files included in the next commit, as committing does." });
        }
        for (at, finding) in found.iter().enumerate() {
            ui.push_id(("secret", at), |ui| self.finding_ui(ui, app, wake, repo, finding));
        }
    }

    fn finding_ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Wake, repo: &str, finding: &Value) {
        crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, crate::widgets::color(ui, "danger"), |ui| {
            crate::widgets::strong(ui, &title(finding));
            details_ui(ui, finding);
            let file = finding["file"].as_str().unwrap_or_default().to_string();
            let line = finding["line"].as_u64();
            let mut actions = vec![Action::new("Not a Secret", "secondary").enabled(!self.busy), Action::icon("Ignore File", "eye|ban", "warning").enabled(!self.busy)];
            if line.is_some() {
                actions.push(Action::icon("Use a Variable", "key", "primary").enabled(!self.busy));
            }
            let (_, pressed) = crate::widgets::action_row(ui, |_| {}, &actions);
            ui.tooltip(&pressed[0], "Keep it, marked as not a secret in .taskproxy/secret-check.json, so your team isn't asked again");
            ui.tooltip(&pressed[1], &format!("Add {file} to .gitignore"));
            if pressed[0].clicked() {
                self.busy = true;
                self.call(app, wake, "secrets_not_secret", json!({ "repo": repo, "file": file, "hash": finding["hash"], "what": finding["what"] }), |result| Incoming::Fixed { result, leave_out: None });
            }
            if pressed[1].clicked() {
                self.busy = true;
                let f = file.clone();
                self.call(app, wake, "secrets_ignore", json!({ "repo": repo, "file": file }), move |result| Incoming::Fixed { result, leave_out: Some(f) });
            }
            if pressed.get(2).is_some_and(|p| p.clicked()) {
                self.open_using(app, finding.clone());
            }
        });
        ui.add_space(crate::layout::ROW_GAP);
    }

    /// Opens Use a Variable for `finding`: the variable's own name for one, else the name suggested, then the
    /// project's secret variables.
    fn open_using(&mut self, app: &AppCtx, finding: Value) {
        let suggested = finding["name"].as_str().unwrap_or_default().to_string();
        let mut names = vec![suggested.clone()];
        for definition in taskproxy::shell_view::project_variables(app).map(|(_, d)| d).unwrap_or_default() {
            let mut parts = definition.split('|');
            if let (Some(name), Some("secret")) = (parts.next().map(str::trim), parts.next().map(str::trim))
                && !name.is_empty()
                && !names.iter().any(|n| n == name)
            {
                names.push(name.to_string());
            }
        }
        let is_variable = finding["kind"] == "variable";
        let file = finding["file"].as_str().unwrap_or_default();
        // (A page's or Task Proxy script's value is filled in as a {VARIABLE}; code reads the environment)
        let way = if file.starts_with(".taskproxy/") { Way::Placeholder } else { Way::Env };
        self.using = Some(Using { finding, way, names, chosen: 0, typed: String::new(), keep: !is_variable, drafted: None, asked: 0, drafted_for: None });
    }

    fn using_ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Wake, repo: &str) {
        let Some(mut using) = self.using.take() else { return };
        // The line drafted for the choices made, asked again when they change
        let wanted = (using.way, using.name());
        if using.drafted_for.as_ref() != Some(&wanted) && !wanted.1.is_empty() {
            self.asks += 1;
            using.asked = self.asks;
            using.drafted = None;
            using.drafted_for = Some(wanted.clone());
            let asked = using.asked;
            let f = &using.finding;
            self.call(app, wake, "secrets_draft", json!({ "repo": repo, "file": f["file"], "line": f["line"], "hash": f["hash"], "way": wanted.0.id(), "name": wanted.1 }), move |result| Incoming::Drafted(asked, result));
        }
        let ready = matches!(using.drafted, Some(Ok(_)));
        let mut open = true;
        let title = format!("Use a Variable for {}", place(&using.finding));
        let answer = crate::layout::DialogForm::new(&title, &[Action::new("Replace", "primary").enabled(ready && !self.busy)])
            .hint((!ready).then_some("The line is drafted once a name is chosen."))
            .show(ui, &mut open, |ui| {
                ui.wrapped_label(&format!("Take {} out of the file, and read it from a variable instead.", using.finding["what"].as_str().unwrap_or("the value")));
                let mut way = if using.way == Way::Env { 0 } else { 1 };
                if ui.segmented(&mut way, &["Read the environment", "A {VARIABLE} Task Proxy fills in"]).changed() {
                    using.way = if way == 0 { Way::Env } else { Way::Placeholder };
                }
                let mut options: Vec<String> = using.names.clone();
                options.push(String::from("Another name…"));
                let options: Vec<&str> = options.iter().map(String::as_str).collect();
                let width = ui.available_width().min(360.0);
                ui.small("The variable");
                crate::widgets::themed_combo(ui, "The variable", "", width, &mut using.chosen, &options);
                if using.chosen >= using.names.len() {
                    crate::widgets::text_field(ui, "Name", &mut using.typed, "API_KEY", false);
                }
                if using.finding["kind"] != "variable" {
                    let name = using.name();
                    crate::widgets::row_checkbox(ui, &mut using.keep, &format!("Keep its value as the secret variable {}", if name.is_empty() { "named" } else { name.as_str() }));
                }
                ui.small("The line will be");
                match &using.drafted {
                    Some(Ok(line)) => {
                        crate::widgets::code_chip(ui, line);
                    }
                    Some(Err(err)) => {
                        crate::widgets::alert(ui, err, "warning", false);
                    }
                    None => {
                        ui.weak("Drafting…");
                    }
                }
            });
        if answer.pressed == Some(0) {
            self.busy = true;
            let f = &using.finding;
            let keep = using.keep && using.finding["kind"] != "variable";
            self.call(app, wake, "secrets_fix", json!({ "repo": repo, "file": f["file"], "line": f["line"], "hash": f["hash"], "way": using.way.id(), "name": using.name(), "keep": keep }), |result| Incoming::Fixed { result, leave_out: None });
            return;
        }
        if answer.stays_open() && open {
            self.using = Some(using);
        }
    }

    fn history_ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Wake, repo: &str) {
        let pressed = crate::layout::section_header(
            ui,
            "The branch's history",
            &[
                Action::icon("Check History", "history", "secondary").enabled(!self.reading_history && !self.busy),
                Action::new("Replace in History", "danger").enabled(!self.busy && !self.chosen.is_empty()),
            ],
        );
        ui.tooltip(&pressed[0], "Look through the commits of the branch checked out, pushed or not");
        ui.tooltip(&pressed[1], "Replace the values ticked in every commit of every local branch");
        if pressed[0].clicked() {
            self.reading_history = true;
            let r = repo.to_string();
            self.call(app, wake, "secrets_history", json!({ "repo": repo }), move |result| Incoming::History(r, result));
        }
        if pressed[1].clicked() {
            self.asking_rewrite = true;
        }
        if let Some((text, variant)) = self.history_note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.history_note = None;
        }
        if self.reading_history {
            ui.weak("Reading the history…");
        }
        let found = self.history.as_ref().map(|(_, f)| f.clone()).unwrap_or_default();
        if found.is_empty() {
            return;
        }
        let pushed = found.iter().any(|f| f["pushed"] == true);
        ui.wrapped_label(if pushed {
            "A secret on the remote has been seen by anyone who can read it. For each one: 1. Revoke it where it was issued, and make a new one. 2. Take it out of the files now (above) and commit. 3. Tick it and Replace in History, which puts ***REMOVED*** in its place in every commit. 4. Compact the repository and Force Push from the Maintenance tab; everyone else working on it must then clone it afresh."
        } else {
            "None of these is pushed yet, so nobody else has them: take each out of the files now (above), then tick it and Replace in History before pushing."
        });
        for (at, finding) in found.iter().enumerate() {
            let hash = finding["hash"].as_str().unwrap_or_default().to_string();
            ui.push_id(("history", at), |ui| {
                crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, crate::widgets::color(ui, if finding["pushed"] == true { "danger" } else { "warning" }), |ui| {
                    let sha: String = finding["commit"].as_str().unwrap_or_default().chars().take(8).collect();
                    let label = format!("{}  (commit {sha}, {})", title(finding), if finding["pushed"] == true { "pushed" } else { "not pushed" });
                    if finding["kind"] == "file" {
                        crate::widgets::strong(ui, &label);
                        ui.small("A file is taken out of history from the Maintenance tab's Remove from History.");
                    } else {
                        let mut on = self.chosen.contains(&hash);
                        if ui.checkbox(&mut on, &label).changed() {
                            if on {
                                self.chosen.insert(hash.clone());
                            } else {
                                self.chosen.remove(&hash);
                            }
                        }
                    }
                    details_ui(ui, finding);
                    if let Some(url) = finding["revoke"].as_str() {
                        let link = crate::widgets::link(ui, &format!("Revoke it at {}", url.split('/').nth(2).unwrap_or(url)));
                        if link.clicked() {
                            let inbox = self.inbox.clone();
                            let wake = wake.clone();
                            crate::layout::open_link(app, url, move |err| {
                                if let Ok(mut inbox) = inbox.lock() {
                                    inbox.push(Incoming::LinkFailed(err));
                                }
                                wake();
                            });
                        }
                    }
                });
                ui.add_space(crate::layout::ROW_GAP);
            });
        }
        if self.asking_rewrite {
            let mut open = true;
            let text = format!("Replace the {} value{} ticked with ***REMOVED*** in every commit of every local branch and tag of {}? This rewrites history: force push it afterwards, and everyone else must clone it afresh. What each branch was is noted in .git/taskproxy-rewrite.log.", self.chosen.len(), if self.chosen.len() == 1 { "" } else { "s" }, crate::git::repo_called(app, repo));
            if let Some(yes) = ui.confirm_dialog(&mut open, "Replace in History", &text, "Replace", "Cancel") {
                if yes {
                    self.busy = true;
                    let hashes: Vec<String> = self.chosen.iter().cloned().collect();
                    self.call(app, wake, "secrets_remove_from_history", json!({ "repo": repo, "hashes": hashes }), Incoming::Rewritten);
                }
                self.asking_rewrite = false;
            } else if !open {
                self.asking_rewrite = false;
            }
        }
    }
}

/// A finding's value masked, the variable it is, and its line with the value masked.
fn details_ui(ui: &mut Ui, finding: &Value) {
    let mut said = Vec::new();
    if let Some(masked) = finding["masked"].as_str().filter(|m| !m.is_empty()) {
        said.push(format!("Value {masked}"));
    }
    if let Some(variable) = finding["variable"].as_str() {
        said.push(format!("the secret variable {variable}"));
    }
    if !said.is_empty() {
        ui.small(&said.join(", "));
    }
    if let Some(context) = finding["context"].as_str() {
        crate::widgets::code_chip(ui, context);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};
    use std::time::{Duration, Instant};

    fn until(h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool) {
        let started = Instant::now();
        loop {
            crate::ui::settle(h);
            if done(h) {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
            std::thread::sleep(Duration::from_millis(5));
        }
        crate::ui::settle(h);
    }

    /// A value found in a file to commit is shown masked with its line, and Use a Variable drafts the line and,
    /// once Replace is clicked, the file reads the environment and the value is kept as a secret variable.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_secret_found_is_replaced_with_an_environment_read_and_kept_as_a_variable() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("README.md"), "hi\n").unwrap();
        crate::repo_setup::TEST.init(&root).unwrap();
        crate::repo_setup::TEST.commit_all(&root, "Start").unwrap();
        // A made-up token, put together here so this file holds nothing shaped like a key
        let token = format!("{}{}_{}", "gh", "p", "TestOnly0Fake1Value2NotReal3Abcdefgh");
        std::fs::write(root.join("deploy.ps1"), format!("$token = '{token}'\nWrite-Host done\n")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let tab = std::rc::Rc::new(std::cell::RefCell::new(Secrets::default()));
        let (drawn, drawn_app) = (tab.clone(), app.clone());
        let wake: Wake = Arc::new(|| {});
        let files = vec![String::from("deploy.ps1")];
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui, &drawn_app, &wake, "", &files));
        h.set_size(fabric_ui::vec2(1200.0, 1200.0));
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Check Now");
        until(&mut h, "found", &|h| h.query(Role::Label, "deploy.ps1:1  a GitHub token").is_some());
        assert!(!h.tree().dump().contains(&token), "the value is never shown");
        h.get(Role::Label, "$token = '••••••••'");
        h.click(Role::Button, "Use a Variable");
        until(&mut h, "drafted", &|h| h.query(Role::Label, "$token = '$env:TOKEN'").is_some());
        h.click(Role::Button, "Replace");
        until(&mut h, "replaced", &|_| tab.borrow().changed && !tab.borrow().busy);
        assert_eq!(std::fs::read_to_string(root.join("deploy.ps1")).unwrap(), "$token = '$env:TOKEN'\nWrite-Host done\n");
        let kept = taskproxy::shell_view::project_value(&app, "TOKEN").map(|(_, v)| v);
        assert_eq!(kept, Some(json!(token)), "its value kept as a variable");
        let defined = taskproxy::shell_view::project_variables(&app).map(|(_, d)| d).unwrap_or_default();
        assert!(defined.contains(&String::from("TOKEN|secret|")), "{defined:?}");
        until(&mut h, "checked again", &|_| tab.borrow().found.as_ref().is_some_and(|(_, f)| f.is_empty()));
    }

    /// A Revoke link that can't be opened says why, and a rewrite still going stays going: its buttons stay off
    /// (2026-12-10: the failure was taken as the rewrite's end, so Replace in History could be started again meanwhile).
    #[test]
    fn a_revoke_link_that_cant_open_leaves_a_rewrite_going() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let wake: Wake = Arc::new(|| {});
        let mut tab = Secrets { busy: true, ..Secrets::default() };
        tab.receive(&app, &wake, "", &[], Incoming::LinkFailed(String::from("That isn't a web address.")));
        assert!(tab.busy, "the rewrite still going");
        assert_eq!(tab.history_note, Some((String::from("That isn't a web address."), "danger")));
    }

    /// Ignore File adds the file to .gitignore, and a file git already tracks is handed to the Git Controller to
    /// leave out of commits.
    #[tokio::test(flavor = "multi_thread")]
    async fn ignoring_a_tracked_file_leaves_it_out_of_commits() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(".env"), "A=1\n").unwrap();
        crate::repo_setup::TEST.init(&root).unwrap();
        crate::repo_setup::TEST.commit_all(&root, "Start").unwrap();
        std::fs::write(root.join(".env"), "A=2\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let tab = std::rc::Rc::new(std::cell::RefCell::new(Secrets::default()));
        let (drawn, drawn_app) = (tab.clone(), app.clone());
        let wake: Wake = Arc::new(|| {});
        let files = vec![String::from(".env")];
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui, &drawn_app, &wake, "", &files));
        h.set_size(fabric_ui::vec2(1200.0, 1200.0));
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Check Now");
        until(&mut h, "found", &|h| h.query(Role::Label, ".env  an environment file").is_some());
        h.click(Role::Button, "Ignore File");
        until(&mut h, "ignored", &|_| !tab.borrow().leave_out.is_empty());
        assert_eq!(tab.borrow().leave_out, vec![String::from(".env")]);
        assert_eq!(std::fs::read_to_string(root.join(".gitignore")).unwrap(), "/.env\n");
    }
}
