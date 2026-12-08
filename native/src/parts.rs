//! Parts (`/parts`): one view per app or form. A project lists its parts in `.taskproxy/parts.json`
//! (`taskproxy::services::parts`), and choosing one shows everything about it together: its recent errors from the
//! log index (a count by day), its recent commits, its docs pages, its tickets, buttons for its scripts, and its code
//! to open in Files. Parts are added and edited here, or written by a script of the project's own.

use fabric_ui::widgets::ChartBar;
use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::log_reports::Query;
use taskproxy::services::parts::{PARTS_FILE, Part, PartLink, Parts};

/// How long the errors shown cover.
const ERROR_DAYS: u64 = 14;
/// How often a part's errors are asked again while it shows.
const ERRORS_EVERY: Duration = Duration::from_secs(3);

enum Incoming {
    Parts(String, Result<Parts, String>),
    Saved(Result<Parts, String>),
    Commits(String, Result<Value, String>),
    Errors(String, Result<Value, String>),
    Note(String, &'static str),
}

/// What the shell does for the page.
pub enum Asked {
    /// Opens a route (a docs page, a plugin's tickets, Files).
    Go(String),
    /// Shows the Logs page's search for a part's entries.
    Logs(String),
    /// A script started: Terminals opens.
    Started,
}

pub struct PartsPage {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    project: Option<String>,
    pub parts: Option<Result<Parts, String>>,
    /// The part shown, by id.
    pub chosen: Option<String>,
    pub filter: String,
    pub commits: Option<(String, Result<Value, String>)>,
    pub errors: Option<(String, Result<Value, String>)>,
    errors_at: Option<Instant>,
    asking_errors: bool,
    /// The part edited and which it replaces, with its lists as typed (a line each).
    pub editing: Option<(Option<usize>, Part, [String; 3])>,
    confirm_delete: Option<usize>,
    pub note: Option<(String, &'static str)>,
    pub asked: Vec<Asked>,
}

/// Lines typed into a list: each trimmed, empty ones left out.
fn lines(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

/// Ticket links typed a line each as `Name | where`.
fn links(text: &str) -> Vec<PartLink> {
    lines(text)
        .into_iter()
        .map(|l| match l.split_once('|') {
            Some((name, to)) => PartLink { name: name.trim().to_string(), to: to.trim().to_string() },
            None => PartLink { name: l.clone(), to: l },
        })
        .collect()
}

/// The open project's pages from its navigation: name and route, folders' pages included.
pub fn nav_pages(nav: &Value) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for entry in nav.as_array().into_iter().flatten() {
        if let Some(url) = entry["url"].as_str().filter(|u| !u.is_empty()) {
            out.push((entry["name"].as_str().unwrap_or(url).to_string(), url.to_string()));
        }
        out.extend(nav_pages(&entry["children"]));
    }
    out
}

/// An id for a part named `name` that no other part has.
fn id_for(name: &str, parts: &Parts) -> String {
    let base: String = name.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect::<String>().trim_matches('-').to_string();
    let base = if base.is_empty() { String::from("part") } else { base };
    (1..).map(|n| if n == 1 { base.clone() } else { format!("{base}-{n}") }).find(|id| !parts.parts.iter().any(|p| p.id == *id)).unwrap_or(base)
}

impl PartsPage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> PartsPage {
        PartsPage { app, wake, inbox: Arc::default(), project: None, parts: None, chosen: None, filter: String::new(), commits: None, errors: None, errors_at: None, asking_errors: false, editing: None, confirm_delete: None, note: None, asked: Vec::new() }
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(ordered, async move {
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

    fn load(&mut self) {
        let project = taskproxy::shell_view::open_project(&self.app).map(|p| p.path);
        if project == self.project {
            return;
        }
        self.project = project.clone();
        self.parts = None;
        self.chosen = None;
        self.commits = None;
        self.errors = None;
        self.editing = None;
        if let Some(project) = project {
            self.call("parts_list", json!({}), move |r| Incoming::Parts(project, r.and_then(|v| serde_json::from_value(v).map_err(|e| e.to_string()))));
        }
    }

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Parts(project, result) => {
                    if self.project.as_deref() == Some(project.as_str()) {
                        if self.chosen.is_none()
                            && let Ok(parts) = &result
                            && let Some(first) = parts.parts.first()
                        {
                            self.chosen = Some(first.id.clone());
                        }
                        self.parts = Some(result);
                    }
                }
                Incoming::Saved(result) => match result {
                    Ok(parts) => {
                        if self.chosen.as_ref().is_none_or(|c| !parts.parts.iter().any(|p| p.id == *c)) {
                            self.chosen = parts.parts.first().map(|p| p.id.clone());
                        }
                        self.parts = Some(Ok(parts));
                        self.editing = None;
                        self.commits = None;
                        self.errors = None;
                        self.note = Some((String::from("Parts saved."), "success"));
                    }
                    Err(err) => self.note = Some((format!("The parts couldn't be saved: {err}"), "danger")),
                },
                Incoming::Commits(id, result) => self.commits = Some((id, result)),
                Incoming::Errors(id, result) => {
                    self.asking_errors = false;
                    self.errors = Some((id, result));
                }
                Incoming::Note(text, variant) => self.note = Some((text, variant)),
            }
        }
    }

    fn part(&self) -> Option<Part> {
        let id = self.chosen.as_ref()?;
        self.parts.as_ref()?.as_ref().ok()?.parts.iter().find(|p| p.id == *id).cloned()
    }

    fn save(&self, parts: Parts) {
        let sent = parts.clone();
        self.call("parts_save", json!({ "parts": parts }), move |r| Incoming::Saved(r.map(|_| sent)));
    }

    /// Asks for the part's commits once, and its errors every `ERRORS_EVERY`.
    fn ask(&mut self, part: &Part, ui: &mut Ui) {
        if self.commits.as_ref().is_none_or(|(id, _)| *id != part.id) {
            let id = part.id.clone();
            self.commits = Some((id.clone(), Ok(Value::Null)));
            self.call("parts_commits", json!({ "id": id.clone(), "limit": 15 }), move |r| Incoming::Commits(id, r));
        }
        if part.logs.trim().is_empty() {
            return;
        }
        let stale = self.errors.as_ref().is_none_or(|(id, _)| *id != part.id) || self.errors_at.is_none_or(|at| at.elapsed() >= ERRORS_EVERY);
        if stale && !self.asking_errors {
            self.asking_errors = true;
            self.errors_at = Some(Instant::now());
            let id = part.id.clone();
            let query = Query { search: format!("{} level=error", part.logs.trim()), minutes: Some(ERROR_DAYS * 24 * 60), bucket: String::from("day"), limit: Some(5), ..Default::default() };
            self.call("logs_query", json!({ "query": query }), move |r| Incoming::Errors(id, r));
        }
        ui.ctx().request_repaint_after(ERRORS_EVERY.as_secs_f64());
    }

    fn run_script(&mut self, path: &str) {
        let path = path.to_string();
        self.call("run_script", json!({ "terminalId": path.clone(), "args": [], "queue": crate::terminals::switch_on(&self.app, "app-script-queue"), "inSeparateWindow": crate::terminals::switch_on(&self.app, "app-script-separate-window") }), move |r| match r {
            Ok(_) => Incoming::Note(format!("Started {path}."), "success"),
            Err(err) => Incoming::Note(format!("{path} couldn't start: {err}"), "danger"),
        });
        self.asked.push(Asked::Started);
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.load();
        self.receive();
        if self.project.is_none() {
            ui.heading("Parts");
            ui.wrapped_label("Open a project to see its parts.");
            return;
        }
        let parts = match &self.parts {
            None => {
                ui.weak("Reading the project's parts…");
                return;
            }
            Some(Err(err)) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            Some(Ok(parts)) => parts.clone(),
        };
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        if self.editing.is_some() {
            self.editor_ui(ui, &parts);
            return;
        }
        ui.horizontal_wrapped(|ui| {
            if !parts.parts.is_empty() {
                let shown: Vec<&Part> = parts.parts.iter().filter(|p| self.filter.trim().is_empty() || p.name.to_lowercase().contains(&self.filter.trim().to_lowercase()) || p.group.to_lowercase().contains(&self.filter.trim().to_lowercase())).collect();
                let names: Vec<String> = shown.iter().map(|p| if p.group.is_empty() { p.name.clone() } else { format!("{}: {}", p.group, p.name) }).collect();
                let names: Vec<&str> = names.iter().map(String::as_str).collect();
                let mut at = self.chosen.as_ref().and_then(|c| shown.iter().position(|p| p.id == *c)).unwrap_or(usize::MAX);
                if ui.combo("Part", &mut at, &names).changed()
                    && let Some(p) = shown.get(at)
                {
                    self.chosen = Some(p.id.clone());
                }
                if parts.parts.len() > 12 {
                    ui.text_edit(&mut self.filter, "Find a part");
                }
            }
            if crate::widgets::button(ui, "Add Part", "success").clicked() {
                self.editing = Some((None, Part::default(), Default::default()));
            }
            if let Some(at) = self.chosen.as_ref().and_then(|c| parts.parts.iter().position(|p| p.id == *c))
                && crate::widgets::button(ui, "Edit Part", "secondary").clicked()
            {
                let p = parts.parts[at].clone();
                let typed = [p.code.join("\n"), p.scripts.join("\n"), p.tickets.iter().map(|l| format!("{} | {}", l.name, l.to)).collect::<Vec<_>>().join("\n")];
                self.editing = Some((Some(at), p, typed));
            }
        });
        let Some(part) = self.part() else {
            ui.wrapped_label(&format!("A part is an app, a form, a service: anything you look into as one. Add one with its code, its tag in the logs, its docs pages, its tickets and its scripts, and it shows them all together here. Parts are saved in {PARTS_FILE}, so a script of the project's can write a long list of them."));
            return;
        };
        self.ask(&part, ui);
        ui.heading(&part.name);
        if !part.description.is_empty() {
            ui.wrapped_label(&part.description);
        }
        self.errors_ui(ui, &part);
        self.commits_ui(ui);
        self.links_ui(ui, &part);
    }

    /// Its recent errors in the log index, by day, and the newest.
    fn errors_ui(&mut self, ui: &mut Ui, part: &Part) {
        ui.label(&format!("Errors in the last {ERROR_DAYS} days"));
        if part.logs.trim().is_empty() {
            ui.weak("Give the part its search in the logs (Edit Part) to see its errors.");
            return;
        }
        match self.errors.as_ref().filter(|(id, _)| *id == part.id).map(|(_, r)| r.clone()) {
            None => ui.weak("Searching the logs…"),
            Some(Err(err)) => ui.weak(&err),
            Some(Ok(answer)) => {
                let total = answer["total"].as_u64().unwrap_or(0);
                let indexed = answer["sources"].as_array().is_some_and(|s| !s.is_empty());
                if !indexed {
                    ui.weak("No logs are indexed: mark a source Index for searches and reports on the Logs page.")
                } else if total == 0 {
                    ui.weak("None.")
                } else {
                    let bars: Vec<ChartBar> = answer["buckets"].as_array().into_iter().flatten().map(|b| ChartBar::new(b["name"].as_str().unwrap_or_default(), vec![b["counts"][0].as_f64().unwrap_or(0.0)])).collect();
                    let _ = ui.bar_chart(&format!("{}'s errors by day", part.name), &["Errors"], &bars, 80.0);
                    for entry in answer["entries"].as_array().into_iter().flatten() {
                        ui.weak(&crate::logs::entry_summary(entry));
                    }
                    ui.weak(&format!("{} error{}", fabric_ui::widgets::chart_number(total as f64), if total == 1 { "" } else { "s" }))
                }
            }
        };
        if crate::widgets::button(ui, "Open in Logs", "secondary").clicked() {
            self.asked.push(Asked::Logs(part.logs.trim().to_string()));
        }
    }

    /// The recent commits that touched its code.
    fn commits_ui(&mut self, ui: &mut Ui) {
        ui.add_space(8.0);
        ui.label("Recent commits to its code");
        match self.commits.as_ref().map(|(_, r)| r.clone()) {
            None | Some(Ok(Value::Null)) => {
                ui.weak("Reading…");
            }
            Some(Err(err)) => {
                ui.weak(&err);
            }
            Some(Ok(Value::Array(commits))) if commits.is_empty() => {
                ui.weak("None found.");
            }
            Some(Ok(commits)) => {
                for c in commits.as_array().into_iter().flatten() {
                    let when = chrono::DateTime::from_timestamp(c["time"].as_i64().unwrap_or(0), 0).map(|t| crate::clock::local(&t).format("%Y-%m-%d").to_string()).unwrap_or_default();
                    let repo = c["repo"].as_str().filter(|r| !r.is_empty()).map(|r| format!("{r}  ")).unwrap_or_default();
                    ui.wrapped_label(&format!("{when}  {repo}{}  {}  ({})", c["short"].as_str().unwrap_or_default(), c["summary"].as_str().unwrap_or_default(), c["author"].as_str().unwrap_or_default()));
                }
            }
        }
    }

    /// Its docs, tickets, scripts and code.
    fn links_ui(&mut self, ui: &mut Ui, part: &Part) {
        let pages = nav_pages(&taskproxy::shell_view::navigation_value(&self.app));
        ui.add_space(8.0);
        ui.label("Docs");
        if part.docs.is_empty() {
            ui.weak("None yet.");
        }
        ui.horizontal_wrapped(|ui| {
            for (i, doc) in part.docs.iter().enumerate() {
                let name = pages.iter().find(|(_, url)| url == doc).map(|(n, _)| n.clone()).unwrap_or_else(|| doc.clone());
                if ui.push_id(("doc", i), |ui| crate::widgets::button(ui, &name, "info")).clicked() {
                    self.asked.push(Asked::Go(doc.clone()));
                }
            }
        });
        ui.label("Tickets");
        if part.tickets.is_empty() {
            ui.weak("None yet.");
        }
        ui.horizontal_wrapped(|ui| {
            for (i, link) in part.tickets.iter().enumerate() {
                if ui.push_id(("ticket", i), |ui| crate::widgets::button(ui, &link.name, "info")).clicked() {
                    if link.to.starts_with('/') {
                        self.asked.push(Asked::Go(link.to.clone()));
                    } else if link.to.starts_with("https://") || link.to.starts_with("http://") {
                        let url = link.to.clone();
                        self.call("open_url", json!({ "url": url }), |r| match r {
                            Ok(_) => Incoming::Note(String::new(), "info"),
                            Err(err) => Incoming::Note(err, "danger"),
                        });
                    }
                }
            }
        });
        ui.label("Scripts");
        if part.scripts.is_empty() {
            ui.weak("None yet.");
        }
        ui.horizontal_wrapped(|ui| {
            for (i, script) in part.scripts.iter().enumerate() {
                let name = std::path::Path::new(script).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| script.clone());
                if ui.push_id(("script", i), |ui| crate::widgets::button(ui, &name, "success")).clicked() {
                    self.run_script(script);
                }
            }
        });
        ui.label("Code");
        if part.code.is_empty() {
            ui.weak("None yet.");
        }
        for (i, path) in part.code.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(path);
                if !path.contains(['*', '?']) && ui.push_id(("code", i), |ui| ui.small_button("Open in Files")).clicked() {
                    crate::files::open_in_files(&self.app, path);
                    self.asked.push(Asked::Go(String::from("/files")));
                }
            });
        }
    }

    /// The part edited: its name, group, description, code, log search, docs, tickets and scripts; Save, Cancel and
    /// Delete.
    fn editor_ui(&mut self, ui: &mut Ui, parts: &Parts) {
        let Some((at, mut part, mut typed)) = self.editing.clone() else { return };
        ui.heading(if at.is_some() { "Edit Part" } else { "Add Part" });
        ui.label("Name");
        ui.text_edit(&mut part.name, "Name");
        ui.label("Group (Apps, Forms…)");
        ui.text_edit(&mut part.group, "Group");
        ui.label("Description");
        ui.text_edit(&mut part.description, "Description");
        ui.label("Code: files, folders or patterns from the project's folder, a line each");
        ui.text_edit_multiline(&mut typed[0], "Code", 3);
        ui.label("Its entries in the logs: a search, such as form=contact or app:shop");
        ui.text_edit(&mut part.logs, "Log search");
        ui.label("Docs: the project's pages about it");
        let pages = nav_pages(&taskproxy::shell_view::navigation_value(&self.app));
        ui.horizontal_wrapped(|ui| {
            for (name, url) in &pages {
                let mut on = part.docs.contains(url);
                if ui.push_id(("doc-pick", url), |ui| ui.checkbox(&mut on, name)).changed() {
                    if on {
                        part.docs.push(url.clone());
                    } else {
                        part.docs.retain(|d| d != url);
                    }
                }
            }
        });
        ui.label("Tickets: a line each as Name | where (an app route such as a plugin's search, or a web address)");
        ui.text_edit_multiline(&mut typed[2], "Tickets", 2);
        ui.label("Scripts: the project's .ps1 files, a line each");
        ui.text_edit_multiline(&mut typed[1], "Scripts", 2);
        self.editing = Some((at, part.clone(), typed.clone()));
        let (cancel, chosen) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Cancel"), &[crate::widgets::Action::new("Save Part", "success")]);
        if cancel {
            self.editing = None;
            return;
        }
        if at.is_some() && crate::widgets::button(ui, "Delete Part", "danger").clicked() {
            self.confirm_delete = at;
        }
        if chosen[0].clicked() {
            let mut next = parts.clone();
            part.code = lines(&typed[0]);
            part.scripts = lines(&typed[1]);
            part.tickets = links(&typed[2]);
            if part.id.is_empty() {
                part.id = id_for(&part.name, parts);
            }
            self.chosen = Some(part.id.clone());
            match at {
                Some(at) if at < next.parts.len() => next.parts[at] = part,
                _ => next.parts.push(part),
            }
            self.save(next);
        }
        if let Some(at) = self.confirm_delete {
            let mut open = true;
            let name = parts.parts.get(at).map(|p| p.name.clone()).unwrap_or_default();
            if let Some(yes) = ui.confirm_dialog(&mut open, "Delete Part", &format!("Delete {name} from the project's parts? Its code, logs and pages are left as they are."), "Delete", "Cancel") {
                if yes {
                    let mut next = parts.clone();
                    if at < next.parts.len() {
                        next.parts.remove(at);
                    }
                    self.save(next);
                }
                self.confirm_delete = None;
            } else if !open {
                self.confirm_delete = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Role, vec2};

    #[test]
    fn typed_lists_and_links_are_read_a_line_each() {
        assert_eq!(lines(" a \n\n b"), ["a", "b"]);
        assert_eq!(links("Open | /plugin/jira/search?q=x\nhttps://example.com"), [PartLink { name: String::from("Open"), to: String::from("/plugin/jira/search?q=x") }, PartLink { name: String::from("https://example.com"), to: String::from("https://example.com") }]);
        let parts = Parts { parts: vec![Part { id: String::from("contact-form"), ..Default::default() }] };
        assert_eq!(id_for("Contact Form", &parts), "contact-form-2");
        let nav = json!([{ "name": "Guide", "url": "/a", "children": [{ "name": "Forms", "url": "/b", "children": null }] }, { "name": "Folder", "url": "", "children": null }]);
        assert_eq!(nav_pages(&nav), [(String::from("Guide"), String::from("/a")), (String::from("Forms"), String::from("/b"))]);
    }

    /// A part is added, then shows its commits, its errors from the log index, its docs and its scripts, each a
    /// button that asks the shell for what it opens.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_part_is_added_and_shows_its_commits_errors_docs_and_scripts() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("site/forms")).unwrap();
        std::fs::write(root.join("site/forms/contact.cfm"), "1").unwrap();
        crate::repo_setup::TEST.init(&root).unwrap();
        crate::repo_setup::TEST.commit_all(&root, "Add the contact form").unwrap();
        std::fs::create_dir_all(root.join("logs")).unwrap();
        std::fs::write(root.join("logs/app.log"), "2026-12-07 10:00:00 ERROR form=contact failed\n2026-12-07 10:01:00 ERROR form=order failed\n").unwrap();
        std::fs::create_dir_all(root.join(".taskproxy/logs")).unwrap();
        std::fs::write(root.join(".taskproxy/logs/sources.json"), json!({ "sources": [{ "id": "app", "name": "App", "path": "logs/app.log", "index": true }] }).to_string()).unwrap();
        std::fs::write(root.join(".taskproxy/Navigation.json"), json!([{ "name": "Contact Guide", "icon": "book", "url": "/guide", "children": null }]).to_string()).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "logs_index", Args::new(json!({ "offset": 0 })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(PartsPage::new(app, Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(1200.0, 1400.0)).step();
        let until = |h: &mut fabric_ui::Harness<'_>, what: &str, done: &dyn Fn(&fabric_ui::Harness<'_>) -> bool| {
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
        until(&mut h, "parts read", &|h| h.query(Role::Button, "Add Part").is_some());
        h.click(Role::Button, "Add Part").step();
        h.focus(Role::TextInput, "Name");
        h.type_text("Contact form");
        h.focus(Role::MultilineTextInput, "Code");
        h.type_text("site/forms/contact*");
        h.focus(Role::TextInput, "Log search");
        h.type_text("form=contact");
        h.click(Role::CheckBox, "Contact Guide").step();
        h.focus(Role::MultilineTextInput, "Scripts");
        h.type_text("scripts/Deploy.ps1");
        h.click(Role::Button, "Save Part").step();
        until(&mut h, "saved and shown", &|h| h.query(Role::Heading, "Contact form").is_some());
        assert!(root.join(PARTS_FILE).is_file());
        until(&mut h, "its commit", &|h| h.all(Role::Label).iter().any(|n| n.label.contains("Add the contact form")));
        until(&mut h, "its error, not the order form's", &|h| h.query(Role::Label, "1 error").is_some());
        h.click(Role::Button, "Contact Guide").step();
        h.click(Role::Button, "Deploy").step();
        h.click(Role::Button, "Open in Logs").step();
        let asked: Vec<String> = page.borrow_mut().asked.drain(..).map(|a| match a {
            Asked::Go(to) => format!("go {to}"),
            Asked::Logs(search) => format!("logs {search}"),
            Asked::Started => String::from("started"),
        }).collect();
        assert_eq!(asked, ["go /guide", "started", "logs form=contact"]);
    }
}
