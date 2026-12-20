//! A project's Runbooks page (`/runbooks`): its pages marked `runbook: true`, each with its last run, one not run
//! for a long while flagged for a check, and a link that opens it, to start it there. **Draft a Runbook with AI**
//! writes a new runbook page from an incident's notes (or a run's record), added to the navigation and opened.

use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// The list read for a project: its folder, and the list or why not.
type Read = Arc<Mutex<Option<(String, Result<Value, String>)>>>;

/// What's asked to write a runbook from an incident's notes.
const ASKED: &str = "Write a runbook for handling this kind of incident again, from what happened. Reply with markdown only: the runbook's title on the first line as `# Title`, then its steps, each starting with `## ` and its name, with what to check or do, and PowerShell in ```pwsh blocks where a step can be run. Put a line `<!-- segment -->` between steps. Use {NAME} for values that differ between environments, such as {API_URL}.";

/// A runbook page from an AI's answer: its title (`# Title`, else `untitled`) and steps (`<!-- segment -->` apart),
/// marked as a runbook.
pub fn page_from_answer(answer: &str, untitled: &str) -> taskproxy::services::page_format::Page {
    // (A whole answer wrapped in a markdown fence is unwrapped; a step's own closing fence is kept)
    let trimmed = answer.trim();
    let text = match trimmed.strip_prefix("```markdown").or_else(|| trimmed.strip_prefix("```md")) {
        Some(inner) => inner.trim_end().strip_suffix("```").unwrap_or(inner).trim(),
        None => trimmed,
    };
    let (title, body) = match text.split_once('\n') {
        Some((first, rest)) if first.trim_start().starts_with("# ") => (first.trim_start()[2..].trim().to_string(), rest.to_string()),
        _ if text.starts_with("# ") => (text[2..].trim().to_string(), String::new()),
        _ => (untitled.to_string(), text.to_string()),
    };
    let segments: Vec<String> = body.split("<!-- segment -->").map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    taskproxy::services::page_format::Page { title: if title.is_empty() { untitled.to_string() } else { title }, subtitle: String::new(), fields: vec![(String::from("runbook"), String::from("true"))], segments }
}

/// What drafting with AI has come to.
enum Drafted {
    Models(Vec<crate::ai::AiModel>),
    Written(Result<String, String>),
    Made(Result<String, String>),
    /// The project's runs' records (`project_paths`' answer), to start the notes from.
    Records(Result<Value, String>),
    /// A record's text read, to put in the notes.
    Record(Result<String, String>),
}

/// Where a project keeps its runbooks' runs' records.
const RECORDS: &str = ".taskproxy/runbooks";

/// The records offered, newest first (their names are the page's id, then when the run started): (path, name).
pub fn records_of(listed: &Value) -> Vec<(String, String)> {
    let mut records: Vec<(String, String)> = listed
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["folder"] != true)
        .filter_map(|p| Some((p["path"].as_str()?.to_string(), p["name"].as_str()?.to_string())))
        .filter(|(_, name)| name.ends_with(".md"))
        .collect();
    // (By when they ran, after the page's id: sorted by the whole name, every run of one page came before any of the
    // next, whenever they ran, 2026-12-10)
    let started = |name: &str| name.split_once(' ').map_or(String::new(), |(_, at)| at.to_string());
    records.sort_by(|a, b| started(&b.1).cmp(&started(&a.1)).then_with(|| b.1.cmp(&a.1)));
    records
}

/// The AI Guide's action here.
pub const GUIDE_DRAFT: &str = "draft-runbook";

pub struct RunbooksPage {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    read: Read,
    project: Option<String>,
    pub listed: Option<Result<Value, String>>,
    /// A runbook's route, for the shell to open.
    pub follow: Option<String>,
    /// Draft with AI: the notes being typed (the dialog open), the models, a draft being written, and what it said.
    pub drafting: Option<String>,
    models: Option<Vec<crate::ai::AiModel>>,
    pub writing: bool,
    drafted: Arc<Mutex<Vec<Drafted>>>,
    pub note: Option<(String, &'static str)>,
    /// The notes sent to be drafted and the project they're for: given back to the dialog if drafting fails, and the
    /// draft dropped if another project opened meanwhile.
    sent: Option<(String, Option<String>)>,
    /// The project's runs' records, once read for the dialog.
    records: Option<Vec<(String, String)>>,
}

/// When a runbook last ran, as people say it.
pub fn last_said(runbook: &Value) -> String {
    let last = runbook["lastRun"].as_str().map(|l| format!("Last run {}", l.replacen('-', ":", 3).replacen(':', "-", 2))).unwrap_or_else(|| String::from("Never run"));
    if runbook["stale"] == true { format!("{last}: check it still works") } else { last }
}

impl RunbooksPage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> RunbooksPage {
        RunbooksPage { app, wake, read: Arc::default(), project: None, listed: None, follow: None, drafting: None, models: None, writing: false, drafted: Arc::default(), note: None, sent: None, records: None }
    }

    fn load(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project == self.project {
            return;
        }
        self.project = project.clone();
        self.listed = None;
        self.records = None;
        // (Its alert was the project before's: alerts stay with the project they're for)
        self.note = None;
        // (So was a dialog of notes being typed, unless they were sent: drafting says what came of them)
        if !self.writing {
            self.drafting = None;
        }
        let Some(project) = project else { return };
        let (app, read, wake) = (self.app.clone(), self.read.clone(), self.wake.clone());
        crate::ui::spawn_command(app.turns(), false, async move {
            let got = match Args::new(json!({})) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "runbooks_list", args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut read) = read.lock() {
                *read = Some((project, got));
            }
            wake();
        });
    }

    /// Runs `command`, its answer handed to `then` and kept.
    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Drafted + Send + 'static) {
        let (app, drafted, wake, name) = (self.app.clone(), self.drafted.clone(), self.wake.clone(), name.to_string());
        crate::ui::spawn_command(app.turns(), false, async move {
            let got = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut drafted) = drafted.lock() {
                drafted.push(then(got));
            }
            wake();
        });
    }

    /// Sends the incident's notes to the AI chosen for pages.
    fn draft(&mut self, notes: &str) {
        let Some(model) = self.models.as_deref().and_then(|models| crate::ai::pick(&self.app, models, None, "pages")) else {
            self.note = Some((String::from("Set up an AI provider in Settings' AI tab first."), "warning"));
            // (What was typed kept, to send once one is)
            self.drafting = Some(notes.to_string());
            return;
        };
        self.writing = true;
        self.sent = Some((notes.to_string(), self.project.clone()));
        let id = format!("ai-native-runbook-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default());
        let request = json!({
            "requestId": id,
            "integration": "pages",
            "model": { "provider": model.provider, "model": model.model },
            "instructions": crate::ai::instructions_for(&self.app, "pages"),
            "request": ASKED,
            "context": format!("What happened:\n\n{notes}"),
        });
        self.call("ai_write", json!({ "request": request }), |r| Drafted::Written(r.map(|d| d.as_str().unwrap_or_default().to_string())));
    }

    /// Makes the drafted runbook a page of the project: its file, then its link at the navigation's end; then opens it.
    fn make(&mut self, answer: &str) {
        let page = page_from_answer(answer, "New Runbook");
        let url = format!("/{}", taskproxy::shell_view::new_page_id());
        let link = taskproxy::shell_view::NavLink { name: page.title.clone(), icon: String::from("file"), url: Some(url.clone()), children: Vec::new() };
        let text = taskproxy::services::page_format::write(&page);
        let (app, drafted, wake) = (self.app.clone(), self.drafted.clone(), self.wake.clone());
        // (Made in the project open now, and only there: 2026-12-09, a draft answered after another project opened
        // was written into that one)
        let project = crate::page_manage::open_project_id(&self.app).unwrap_or_default();
        // (In turn as it's made, its file and its link together, as a page made from the navigation is)
        let making = crate::page_manage::in_turn(app.turns(), async move {
            crate::page_manage::require_open(&app, &project)?;
            let args = Args::new(json!({ "filePath": crate::page_manage::page_file(&url), "contents": text, "base": taskproxy::services::whole_files::NO_FILE }))?;
            taskproxy::commands::from_window(&app, crate::host::WINDOW, "save_page_file", args).await?;
            // (At the end of the navigation as it is then, not as it was when the draft was asked for)
            let change = Box::new(move |nav: &mut Vec<taskproxy::shell_view::NavLink>| nav.push(link));
            crate::page_manage::save_navigation_now(&app, &project, crate::page_manage::Navigation::Edit(change)).await?;
            Ok::<String, String>(url)
        });
        taskproxy::app::spawn(async move {
            let made = making.await;
            if let Ok(mut drafted) = drafted.lock() {
                drafted.push(Drafted::Made(made));
            }
            wake();
        });
    }

    /// The dialog for an incident's notes, and what drafting has come to.
    fn draft_ui(&mut self, ui: &mut Ui) {
        for item in self.drafted.lock().map(|mut d| std::mem::take(&mut *d)).unwrap_or_default() {
            match item {
                Drafted::Models(models) => self.models = Some(models),
                Drafted::Written(Ok(answer)) => {
                    match self.sent.take() {
                        Some((notes, project)) if project == self.project => {
                            self.sent = Some((notes, project));
                            self.make(&answer);
                        }
                        other => {
                            self.writing = false;
                            self.drafting = other.map(|(notes, _)| notes);
                            self.note = Some((String::from("Another project was opened while it was drafted, so it wasn't added: draft it again here, or go back."), "warning"));
                        }
                    }
                }
                Drafted::Written(Err(err)) | Drafted::Made(Err(err)) => {
                    self.writing = false;
                    // (What was typed given back, to try again)
                    if let Some((notes, _)) = self.sent.take().filter(|(n, _)| !n.is_empty()) {
                        self.drafting = Some(notes);
                    }
                    self.note = Some((format!("The runbook couldn't be drafted: {err}"), "danger"));
                }
                Drafted::Records(got) => self.records = Some(got.map(|v| records_of(&v)).unwrap_or_default()),
                Drafted::Record(Ok(text)) => {
                    if let Some(notes) = self.drafting.as_mut() {
                        if !notes.trim().is_empty() {
                            notes.push_str("\n\n");
                        }
                        notes.push_str(text.trim());
                    }
                }
                Drafted::Record(Err(err)) => self.note = Some((format!("The run's record couldn't be read: {err}"), "danger")),
                Drafted::Made(Ok(url)) => {
                    self.writing = false;
                    self.sent = None;
                    self.project = None;
                    self.note = Some((String::from("Drafted: read it through and check each step before it's needed."), "success"));
                    self.follow = Some(url);
                }
            }
        }
        let Some(mut notes) = self.drafting.take() else { return };
        // (The project's runs' records, read once the dialog opens, to start from)
        if self.records.is_none() {
            self.records = Some(Vec::new());
            self.call("project_paths", json!({ "query": { "dir": RECORDS, "folders": false, "ignored": true, "limit": 200 } }), Drafted::Records);
        }
        let mut open = true;
        let mut read: Option<String> = None;
        let records = self.records.clone().unwrap_or_default();
        let app = self.app.clone();
        let ready = !notes.trim().is_empty();
        let answer = crate::layout::DialogForm::new("Draft a Runbook with AI", &[crate::widgets::Action::icon("Draft Runbook", "sparkles", "success").enabled(ready)])
            .width(880.0)
            .hint((!ready).then_some("Write what happened, or start from a run's record, to draft it."))
            .show(ui, &mut open, |ui| {
                ui.wrapped_label("What happened: the incident's notes, what was checked and what fixed it, or a run's record. The runbook is drafted as a new page to read through.");
                if !records.is_empty() {
                    crate::layout::section(ui, "Start from a run's record", None, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            for (path, name) in records.iter().take(crate::pickers::SHOWN) {
                                if ui.push_id(("record", path.as_str()), |ui| crate::widgets::icon_button(ui, "file", &format!("Use {}", name.trim_end_matches(".md")), "secondary")).clicked() {
                                    read = Some(path.clone());
                                }
                            }
                        });
                    });
                }
                crate::layout::section(ui, "What happened", None, |ui| {
                    crate::layout::markdown_editor(ui, &app, "runbook-notes", &mut notes, crate::layout::MarkdownEditor::new("What happened", 8));
                });
            });
        if let Some(path) = read {
            self.call("get_project_file", json!({ "filePath": path }), |r| Drafted::Record(r.map(|v| v.as_str().unwrap_or_default().to_string())));
        }
        if answer.pressed == Some(0) {
            self.draft(notes.trim());
        } else if open && answer.stays_open() {
            self.drafting = Some(notes);
        }
    }

    /// Opens the dialog drafting a runbook with AI, its models asked for once.
    fn start_draft(&mut self) {
        self.drafting = Some(String::new());
        if self.models.is_none() {
            self.call("ai_settings", json!({}), |r| Drafted::Models(r.map(|v| crate::ai::models_of(&v)).unwrap_or_default()));
        }
    }

    /// The AI Guide's guided action here, while a project is open: Draft a Runbook with AI, as the header's button.
    pub fn guide_actions(&self) -> Vec<crate::ai_guide::GuideAction> {
        if taskproxy::shell_view::open_project_path(&self.app).is_none() {
            return Vec::new();
        }
        vec![(GUIDE_DRAFT, String::from("Draft a Runbook with AI"), String::from("From an incident's notes or a run's record, AI drafts a runbook as a new page of steps to read through."))]
    }

    /// Runs one of `guide_actions` by its id: the draft's dialog opens, or, with AI off for pages, where to turn it on is
    /// said.
    pub fn guide_run(&mut self, id: &str) {
        if id != GUIDE_DRAFT || self.writing {
            return;
        }
        if crate::ai::is_on(&self.app, "pages") {
            self.start_draft();
        } else {
            self.note = Some((String::from("Drafting a runbook writes a page with AI: in Settings, open AI, then Use AI For, and turn on Pages."), "warning"));
        }
    }

    /// "Runbooks" with Draft a Runbook with AI at its right (when AI writes pages), then what drafting said.
    fn header_ui(&mut self, ui: &mut Ui) -> Option<crate::widgets::Action<'static>> {
        let draft = crate::ai::is_on(&self.app, "pages").then(|| crate::widgets::Action::icon(if self.writing { "Drafting…" } else { "Draft a Runbook with AI" }, "sparkles", "success").enabled(!self.writing));
        let pressed = crate::layout::screen_header(ui, "Runbooks", Some("The project's pages that walk through an incident step by step, with when each last ran."), draft.as_slice());
        if pressed.first().is_some_and(|p| p.clicked()) {
            self.start_draft();
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        draft
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.load();
        if let Some((project, got)) = self.read.lock().ok().and_then(|mut r| r.take())
            && self.project.as_deref() == Some(project.as_str())
        {
            self.listed = Some(got);
        }
        if self.project.is_none() {
            crate::layout::screen_header(ui, "Runbooks", None, &[]);
            ui.wrapped_label("Open a project to see its runbooks.");
            return;
        }
        let draft = self.header_ui(ui);
        self.draft_ui(ui);
        let list = match &self.listed {
            None => {
                ui.weak("Reading the project's runbooks…");
                return;
            }
            Some(Err(err)) => {
                let err = err.clone();
                crate::widgets::alert(ui, &err, "danger", false);
                return;
            }
            Some(Ok(list)) => list.as_array().cloned().unwrap_or_default(),
        };
        if list.is_empty() {
            let what = "A runbook is a page that walks through an incident step by step, with the scripts that check and fix it ready to run. Mark a page as one with runbook: true in its front matter, then Start Runbook on it: each step is marked done as its script finishes, with notes, and the run is kept in .taskproxy/runbooks.";
            if crate::layout::empty_state(ui, "No runbooks yet", what, draft.filter(|d| d.enabled)) {
                self.start_draft();
            }
            return;
        }
        ui.add_space(crate::layout::ROW_GAP);
        for r in &list {
            let title = r["title"].as_str().unwrap_or_default().to_string();
            let route = format!("/{}", r["id"].as_str().unwrap_or_default());
            let open = format!("Open {title}");
            let (opened, pressed) = ui.push_id(("runbook", route.as_str()), |ui| {
                crate::widgets::action_row(
                    ui,
                    |ui| {
                        let opened = crate::widgets::link(ui, &title).clicked();
                        if r["stale"] == true {
                            crate::widgets::badge(ui, "Check it", "warning");
                        }
                        crate::widgets::row_label(ui, &last_said(r));
                        opened
                    },
                    &[crate::widgets::Action::icon(&open, "book-open", "secondary")],
                )
            });
            if opened || pressed[0].clicked() {
                self.follow = Some(route);
            }
            ui.add_space(crate::layout::ROW_GAP);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use std::time::{Duration, Instant};

    #[test]
    fn a_drafted_runbook_reads_its_title_and_steps() {
        let page = page_from_answer("```markdown\n# Gateway down\n\n## Check it\n\nLook.\n\n<!-- segment -->\n\n## Restart\n\n```pwsh\nRestart-Service gw\n```\n```", "New Runbook");
        assert_eq!(page.title, "Gateway down");
        assert_eq!(page.fields, vec![(String::from("runbook"), String::from("true"))]);
        assert_eq!(page.segments.len(), 2);
        assert!(page.segments[1].starts_with("## Restart") && page.segments[1].contains("Restart-Service gw"), "{:?}", page.segments);
        assert_eq!(page_from_answer("## Only a step", "New Runbook").title, "New Runbook");
        // Not wrapped: the last step's own fence stays
        let plain = page_from_answer("# Disk full\n\n## Clean\n\n```pwsh\nClear-Temp\n```", "New Runbook");
        assert!(plain.segments[0].ends_with("```"), "{:?}", plain.segments);
    }

    /// Runs' records are offered newest first whichever runbook they're of (2026-12-10: sorted by their whole names,
    /// which start with the page's id, every run of one page came first).
    #[test]
    fn records_are_offered_newest_first_across_runbooks() {
        let listed = json!([
            { "path": ".taskproxy/runbooks/b-page 2026-12-01 09-00.md", "name": "b-page 2026-12-01 09-00.md" },
            { "path": ".taskproxy/runbooks/a-page 2026-12-07 10-30.md", "name": "a-page 2026-12-07 10-30.md" },
            { "path": ".taskproxy/runbooks/notes", "name": "notes", "folder": true },
        ]);
        let names: Vec<String> = records_of(&listed).into_iter().map(|(_, name)| name).collect();
        assert_eq!(names, ["a-page 2026-12-07 10-30.md", "b-page 2026-12-01 09-00.md"]);
    }

    #[test]
    fn a_last_run_reads_as_a_time() {
        assert_eq!(last_said(&json!({ "lastRun": "2026-12-07 09-30", "stale": false })), "Last run 2026-12-07 09:30");
        assert_eq!(last_said(&json!({ "lastRun": null, "stale": true })), "Never run: check it still works");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn runbooks_are_listed_and_one_opened() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::write(root.join(".taskproxy/pages/rb1.md"), "---\ntitle: \"Gateway down\"\nrunbook: \"true\"\n---\n\nCheck.\n").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(RunbooksPage::new(app, Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(900.0, 600.0)).step();
        let started = Instant::now();
        while h.query(Role::Link, "Gateway down").is_none() {
            assert!(started.elapsed() < Duration::from_secs(60), "{}", h.tree().dump());
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        h.get_label("Never run: check it still works");
        h.click(Role::Link, "Gateway down").step();
        assert_eq!(page.borrow().follow.as_deref(), Some("/rb1"));
        // Its Open at the right of its row opens it too
        page.borrow_mut().follow = None;
        h.click(Role::Button, "Open Gateway down").step();
        assert_eq!(page.borrow().follow.as_deref(), Some("/rb1"));
    }

    /// A project without runbooks says what one is, under the screen's header.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_project_without_runbooks_says_what_one_is() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(RunbooksPage::new(app, Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(900.0, 600.0)).step();
        let started = Instant::now();
        while h.query(Role::Label, "No runbooks yet").is_none() {
            assert!(started.elapsed() < Duration::from_secs(60), "{}", h.tree().dump());
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        h.get(Role::Heading, "Runbooks");
    }

    /// A drafted runbook becomes a page of the project, marked as one, linked at the navigation's end, and opened.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_drafted_runbook_is_made_a_page_and_opened() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(RunbooksPage::new(app.clone(), Arc::new(|| {}))));
        page.borrow_mut().make("# Disk full\n\n## Clean\n\n```pwsh\nClear-Temp\n```");
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(900.0, 600.0)).step();
        let started = Instant::now();
        while page.borrow().follow.is_none() {
            assert!(started.elapsed() < Duration::from_secs(60), "{:?}", page.borrow().note);
            h.step();
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        let url = page.borrow().follow.clone().unwrap();
        let text = std::fs::read_to_string(root.join(crate::page_manage::page_file(&url))).unwrap();
        assert!(text.contains("title: \"Disk full\"") && text.contains("runbook: \"true\"") && text.contains("Clear-Temp"), "{text}");
        let nav = taskproxy::shell_view::open_project(&app).unwrap().navigation;
        assert!(nav.iter().any(|l| l.name == "Disk full" && l.url.as_deref() == Some(url.as_str())));
    }

    /// Drafting's notes start from a run's record chosen from the project's, newest first, rather than pasted.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_drafts_notes_start_from_a_runs_record_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(RECORDS)).unwrap();
        std::fs::write(root.join(RECORDS).join("Gateway down 2026-12-01 09-00.md"), "Step 1 done: restarted it.").unwrap();
        std::fs::write(root.join(RECORDS).join("Gateway down 2026-12-07 10-30.md"), "Step 2 failed: disk full.").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(RunbooksPage::new(app, Arc::new(|| {}))));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(900.0, 900.0)).step();
        page.borrow_mut().drafting = Some(String::new());
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        until(&mut h, "the records", &|h| h.query(Role::Button, "Use Gateway down 2026-12-07 10-30").is_some());
        let buttons: Vec<String> = h.all(Role::Button).into_iter().map(|b| b.label).filter(|l| l.starts_with("Use ")).collect();
        assert_eq!(buttons, ["Use Gateway down 2026-12-07 10-30", "Use Gateway down 2026-12-01 09-00"], "newest first");
        // (The dialog has grown in)
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Use Gateway down 2026-12-07 10-30").step();
        until(&mut h, "its text", &|_| page.borrow().drafting.as_deref() == Some("Step 2 failed: disk full."));
    }
}
