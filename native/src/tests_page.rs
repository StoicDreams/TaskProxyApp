//! The Tests page (`/tests`, one of the project's screens): two tabs, kept with the project.
//!
//! - **Tests**: the open project's tests (`taskproxy::services::test_runner`) as a tree by framework, file or target,
//!   module or block, and test, each with its last result and time and a mark when it's flaky, with a search; Find
//!   Tests (each framework's list command), Run All, Run Failed, Run Changed and Run on Save; the last run's counts; a
//!   chosen row's Run, and a test's runs, failure message and a link opening the line it failed at in Files.
//! - **Coverage** (`tests_coverage.rs`): each framework's code coverage from its latest run that collected it, its
//!   files in a table, and Run with Coverage.
//!
//! A run's parts (each framework's, Cargo's per Cargo project) run at once, each in its own Terminals terminal (`Tests: Cargo`).

#[path = "tests_coverage.rs"]
mod coverage;
// (Named by the tests and the website's recordings)
#[cfg(any(test, feature = "record"))]
pub use coverage::SHOW_IN_FILES;

use fabric_ui::{Role, Ui};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::test_runner::{AT_ONCE_KEY, CHANGED, DEFAULT_AT_ONCE, MOST_AT_ONCE, ON_SAVE_KEY, SOLUTIONS_KEY, repos::REPOS_KEY};

/// The page's tabs, in order.
pub const TABS: [&str; 2] = ["Tests", "Coverage"];
/// Where the tab shown is kept with the project.
const TAB_KEY: &str = "_testsTab";
pub const SEARCH_HINT: &str = "Search tests";
pub const FIND: &str = "Find Tests";
pub const RUN_ALL: &str = "Run All";
pub const RUN_FAILED: &str = "Run Failed";
pub const RUN_CHANGED: &str = "Run Changed";
pub const RUN_ON_SAVE: &str = "Run on Save";
pub const RUN: &str = "Run";
/// A test's own buttons beside it, each followed by its name.
pub const RUN_TEST: &str = "Run";
pub const LAST_RESULT: &str = "Last result of";
/// The last result's button running the test once more.
pub const RUN_AGAIN: &str = "Run Again";
pub const SHOW_OUTPUT: &str = "Show Output";
pub const STOP: &str = "Stop";
/// The choice of how many parts of a run run at once.
pub const AT_ONCE: &str = "Parts at once";
/// Before the choice of which repositories' tests are found and run, in a project holding several.
pub const REPOS: &str = "Repos";
/// The row choosing which .NET solutions are listed and run.
pub const SOLUTIONS: &str = "Solutions";
pub const OPEN_LINE: &str = "Open in Files";
/// What adds a TRX report to a .NET test project (followed by its path).
pub const ADD_TRX: &str = "Add TRX Report to";

/// What waits for the project to be trusted, done once it is.
#[derive(Clone)]
enum Retry {
    Find,
    Run(String, Vec<String>, Option<String>),
    Coverage(String),
}

enum Incoming {
    /// What was asked was refused, the project not trusted: the question is asked, and it's done again once trusted.
    Refused(Retry, String),
    /// The list read for a project, for the read it answers (by its number).
    Listed(u64, String, Result<Value, String>),
    /// The tests, their results or what's going changed: what ran, or why it couldn't.
    Changed(Value),
    Note(String, &'static str),
    /// The repositories chosen were kept (or couldn't be): with whether one was added, whose tests are then found.
    ReposKept(Result<bool, String>),
    /// A test's runs, by its id.
    History(String, Result<Value, String>),
    /// The project's coverage (`tests_coverage`), for the project read.
    Coverage(u64, String, Result<Value, String>),
    /// Whether each framework's coverage tool is installed (`tests_coverage_tools`), for the project read.
    Tools(u64, String, Result<Value, String>),
    /// A coverage tool's install started in Terminals (its terminal), or couldn't.
    Installing(Result<String, String>),
    /// What a framework needs (a TRX report) is being added in Terminals (its terminal), or couldn't be.
    Adding(Result<String, String>),
    /// The Coverage tab's own tabs were put down the side or along the top, and that was saved (or not).
    TabsTurned(Result<(), String>),
    /// Showing coverage in Files was switched, and saved (or not).
    CoverageSwitched(Result<(), String>),
    /// Run with All Features was switched, and saved (or not).
    AllFeaturesSaved(Result<(), String>),
}

/// A test as the list gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub framework: String,
    /// The .NET solution it was listed through, from the project's root (`opyn-ui/opyn-ui-all.slnx`): a level of the
    /// tree between its framework and its group.
    pub solution: Option<String>,
    pub group: String,
    pub suite: Vec<String>,
    pub name: String,
    pub file: Option<String>,
    pub line: Option<u32>,
    /// `passed`, `failed` or `skipped`, once run.
    pub verdict: Option<String>,
    pub ms: Option<u64>,
    pub flaky: bool,
}

impl Item {
    fn read(test: &Value, labels: &HashMap<String, String>) -> Option<Item> {
        let framework = test["framework"].as_str()?.to_string();
        Some(Item {
            id: test["id"].as_str()?.to_string(),
            framework: labels.get(&framework).cloned().unwrap_or(framework),
            solution: test["target"].as_array().and_then(|t| t.last()).and_then(Value::as_str).filter(|t| {
                let lower = t.to_lowercase();
                lower.ends_with(".sln") || lower.ends_with(".slnx")
            }).map(|t| {
                let repo = test["repo"].as_str().unwrap_or_default();
                if repo.is_empty() { t.to_string() } else { format!("{repo}/{t}") }
            }),
            group: test["group"].as_str().unwrap_or_default().to_string(),
            suite: test["suite"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect(),
            name: test["name"].as_str().unwrap_or_default().to_string(),
            file: test["file"].as_str().map(String::from),
            line: test["line"].as_u64().map(|l| l as u32),
            verdict: test["last"]["verdict"].as_str().map(String::from),
            ms: test["last"]["ms"].as_u64(),
            flaky: test["flaky"] == true,
        })
    }

    fn matches(&self, search: &str) -> bool {
        search.is_empty() || [&self.name, &self.group, &self.framework].iter().any(|t| t.to_lowercase().contains(search)) || self.suite.iter().any(|s| s.to_lowercase().contains(search))
    }
}

/// What a row of the tree is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Framework,
    Group,
    Suite,
    Test,
}

/// A row of the tree as drawn.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Kept while the tests change: a framework's, group's or block's path, or a test's id.
    pub key: String,
    pub depth: usize,
    pub label: String,
    pub kind: Kind,
    /// The tests it holds that the search shows (a test: itself).
    pub ids: Vec<String>,
    /// Their result together: `failed` when any failed, `passed` when all that ran passed, `skipped`, or none run.
    pub verdict: Option<&'static str>,
    /// A group's: whether it's open.
    pub open: Option<bool>,
    /// What's said after its name: a test's time and flaky mark, a group's count.
    pub note: String,
    /// Its place in the tree, as a run of it is named: its framework, or its path from the framework down
    /// (`shop › cart › tests`).
    pub path: String,
    /// A test's place in the items.
    pub item: Option<usize>,
}

struct Node {
    key: String,
    label: String,
    kind: Kind,
    children: Vec<usize>,
    items: Vec<usize>,
}

/// The tree of `items`: framework, group, each block, then the test (top nodes first, then every node).
fn build(items: &[Item]) -> (Vec<usize>, Vec<Node>) {
    let mut nodes: Vec<Node> = Vec::new();
    let mut roots: Vec<usize> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for (i, item) in items.iter().enumerate() {
        let mut path = vec![(format!("f:{}", item.framework), item.framework.clone(), Kind::Framework)];
        // (A .NET test under the solution it was listed through, then its project)
        let group = match &item.solution {
            Some(solution) => {
                path.push((format!("sol:{}|{solution}", item.framework), solution.clone(), Kind::Group));
                format!("{solution}|{}", item.group)
            }
            None => item.group.clone(),
        };
        path.push((format!("g:{}|{group}", item.framework), item.group.clone(), Kind::Group));
        for k in 1..=item.suite.len() {
            path.push((format!("s:{}|{group}|{}", item.framework, item.suite[..k].join(" > ")), item.suite[k - 1].clone(), Kind::Suite));
        }
        path.push((item.id.clone(), item.name.clone(), Kind::Test));
        let mut parent: Option<usize> = None;
        for (key, label, kind) in path {
            let n = match at.get(&key) {
                Some(n) => *n,
                None => {
                    nodes.push(Node { key: key.clone(), label, kind, children: Vec::new(), items: Vec::new() });
                    let n = nodes.len() - 1;
                    at.insert(key, n);
                    match parent {
                        Some(p) => nodes[p].children.push(n),
                        None => roots.push(n),
                    }
                    n
                }
            };
            nodes[n].items.push(i);
            parent = Some(n);
        }
    }
    (roots, nodes)
}

/// `ms` as people read a time.
pub fn duration(ms: u64) -> String {
    if ms < 1000 { format!("{ms} ms") } else { format!("{:.1} s", ms as f64 / 1000.0) }
}

/// The rows shown of `items`: open groups' rows under them, or with a `search`, every group holding a test it finds,
/// open.
pub fn rows(items: &[Item], open: &HashSet<String>, search: &str) -> Vec<Row> {
    let search = search.trim().to_lowercase();
    let (roots, nodes) = build(items);
    let mut out = Vec::new();
    #[allow(clippy::too_many_arguments)]
    fn walk(n: usize, depth: usize, parent: &str, nodes: &[Node], items: &[Item], open: &HashSet<String>, search: &str, out: &mut Vec<Row>) {
        let node = &nodes[n];
        let shown: Vec<usize> = node.items.iter().copied().filter(|i| items[*i].matches(search)).collect();
        if shown.is_empty() {
            return;
        }
        let verdicts: Vec<Option<&str>> = shown.iter().map(|i| items[*i].verdict.as_deref()).collect();
        let verdict = if verdicts.contains(&Some("failed")) {
            Some("failed")
        } else if verdicts.iter().all(|v| matches!(v, Some("passed") | Some("skipped"))) && verdicts.contains(&Some("passed")) {
            Some("passed")
        } else if verdicts.iter().all(|v| *v == Some("skipped")) {
            Some("skipped")
        } else {
            None
        };
        let test = (node.kind == Kind::Test).then(|| shown[0]);
        let is_open = test.is_none().then(|| !search.is_empty() || open.contains(&node.key));
        let note = match test {
            Some(i) => {
                let item = &items[i];
                let mut parts: Vec<String> = item.ms.map(duration).into_iter().collect();
                if item.flaky {
                    parts.push(String::from("flaky"));
                }
                parts.join(" · ")
            }
            None => {
                let failed = verdicts.iter().filter(|v| **v == Some("failed")).count();
                let count = if shown.len() == 1 { String::from("1 test") } else { format!("{} tests", shown.len()) };
                if failed > 0 { format!("{count}, {failed} failed") } else { count }
            }
        };
        let path = if depth <= 1 { node.label.clone() } else { format!("{parent} › {}", node.label) };
        out.push(Row { key: node.key.clone(), depth, label: node.label.clone(), kind: node.kind, ids: shown.iter().map(|i| items[*i].id.clone()).collect(), verdict, open: is_open, note, path: path.clone(), item: test });
        if is_open == Some(true) {
            for c in &node.children {
                walk(*c, depth + 1, &path, nodes, items, open, search, out);
            }
        }
    }
    for r in roots {
        walk(r, 0, "", &nodes, items, open, &search, &mut out);
    }
    out
}

/// What a run of `row` is called, as the last run's counts name it: a framework's every test, or the row's path.
pub fn run_label(row: &Row) -> String {
    match row.kind {
        Kind::Framework => format!("Every {} test", row.label),
        _ => row.path.clone(),
    }
}

/// What the last run said (`lastRun` of `tests_list`): which run it was and its counts, or why it couldn't run, and
/// its alert's variant. (Before, a group's run was named "3 tests: tests" and the counts followed another colon:
/// "3 tests: tests: 2 passed".)
pub fn last_run_text(last: &Value) -> (String, &'static str) {
    let label = last["label"].as_str().filter(|l| !l.is_empty()).unwrap_or("a run");
    if let Some(err) = last["error"].as_str() {
        return (format!("Last run ({label}) couldn't run: {err}"), "danger");
    }
    let n = |k: &str| last[k].as_u64().unwrap_or(0);
    let variant = if n("failed") > 0 { "danger" } else { "success" };
    (format!("Last run ({label}): {} passed, {} failed, {} skipped.", n("passed"), n("failed"), n("skipped")), variant)
}

/// A part of a run (`PartState`) as the page lists it: its name, its terminal, and how it goes or went.
pub fn part_text(part: &Value) -> (String, String, String) {
    let n = |k: &str| part[k].as_u64().unwrap_or(0);
    let text = match part["state"].as_str().unwrap_or_default() {
        "waiting" => String::from("waiting its turn"),
        "running" => String::from("running…"),
        "stopped" => String::from("stopped"),
        "error" => format!("couldn't run: {}", part["error"].as_str().unwrap_or("it ended with an error")),
        _ => format!("{} passed, {} failed, {} skipped", n("passed"), n("failed"), n("skipped")),
    };
    (part["name"].as_str().unwrap_or_default().to_string(), part["terminal"].as_str().unwrap_or_default().to_string(), text)
}

/// The icon saying a result.
fn verdict_icon(verdict: Option<&str>) -> &'static str {
    match verdict {
        Some("passed") => "circle_check|theme:success",
        Some("failed") => "circle_xmark|theme:danger",
        Some("skipped") => "circle_minus|theme:warning",
        _ => "circle",
    }
}

/// What arrived, and the project it was asked in (None: an event, which says its own project).
type Inbox = Arc<Mutex<Vec<(Option<String>, Incoming)>>>;

pub struct TestsPage {
    listener: u64,
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Inbox,
    project: Option<String>,
    pub listed: Option<Result<Value, String>>,
    items: Vec<Item>,
    /// The rows shown, made again only when the tests, the search or what's open changes (shared, not copied, by
    /// each frame: a framework's row holds every test's id).
    shown: Option<(String, u64, Rc<Vec<Row>>)>,
    /// Raised whenever the tests or what's open change.
    rev: u64,
    pub search: String,
    open: HashSet<String>,
    /// The row chosen (its key), and its runs once read (a test's).
    pub chosen: Option<String>,
    history: Option<(String, Result<Value, String>)>,
    /// The test whose last result is open in its dialog (its id).
    pub result: Option<String>,
    /// The test run from its own row, and whether it was in sight in the last frame: kept in sight when what's above
    /// the tests (a run's parts, its counts) grows or shrinks, as that size (`above`) says.
    ran: Option<(String, bool)>,
    above: f32,
    pub note: Option<(String, &'static str)>,
    /// The question asked when the project isn't trusted to run its tests.
    trust: crate::trust::TrustAsk<Retry>,
    /// The terminal to show in Terminals, and a file's line to open in Files (from 0), for the shell.
    pub show: Option<String>,
    pub open_place: Option<(String, usize)>,
    asked: u64,
    taken: u64,
    /// The tab shown, kept with the project.
    pub tab: usize,
    kept: crate::kept_tab::KeptTab,
    /// The Coverage tab's.
    pub coverage: coverage::Coverage,
}

impl Drop for TestsPage {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl TestsPage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> TestsPage {
        let inbox: Inbox = Arc::default();
        let listener = {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                if event == CHANGED
                    && let Ok(mut inbox) = inbox.lock()
                {
                    inbox.push((None, Incoming::Changed(payload.clone())));
                    wake();
                }
            })
        };
        TestsPage { listener, app, wake, inbox, project: None, listed: None, items: Vec::new(), shown: None, rev: 0, search: String::new(), open: HashSet::new(), chosen: None, history: None, result: None, ran: None, above: 0.0, note: None, trust: crate::trust::TrustAsk::default(), show: None, open_place: None, asked: 0, taken: 0, tab: 0, kept: crate::kept_tab::KeptTab::new(TAB_KEY), coverage: coverage::Coverage::default() }
    }

    /// Sends command `name`, its answer taken only while the project it was asked in is open (2026-12-10: a refusal,
    /// an install or a test's runs asked in one project landed in the next opened, a test there of the same id showing
    /// the other's runs).
    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        let asked_in = self.project.clone().unwrap_or_default();
        crate::ui::spawn_command(app.turns(), name.starts_with("patch_"), async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push((Some(asked_in), then(result)));
            }
            wake();
        });
    }

    fn read(&mut self) {
        let Some(project) = self.project.clone() else { return };
        self.asked += 1;
        let number = self.asked;
        let listed_for = project.clone();
        self.call("tests_list", json!({}), move |r| Incoming::Listed(number, listed_for, r));
        self.call("tests_coverage", json!({}), move |r| Incoming::Coverage(number, project, r));
        if let Some(id) = self.chosen.clone().filter(|id| self.items.iter().any(|i| i.id == *id)) {
            self.read_history(&id);
        }
    }

    fn read_history(&self, id: &str) {
        let id = id.to_string();
        self.call("tests_history", json!({ "id": id }), move |r| Incoming::History(id, r));
    }

    /// How many tests failed when last run, for the count on the Tests link.
    pub fn failing(&self) -> usize {
        self.items.iter().filter(|i| i.verdict.as_deref() == Some("failed")).count()
    }

    fn load(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project == self.project {
            return;
        }
        self.project = project;
        self.listed = None;
        self.items.clear();
        self.open.clear();
        self.chosen = None;
        self.history = None;
        self.result = None;
        self.ran = None;
        self.note = None;
        self.coverage = coverage::Coverage::default();
        self.rev += 1;
        self.read();
    }

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        let mut again = false;
        for (asked_in, item) in items {
            // (Asked in another project: not this one's)
            if asked_in.is_some_and(|p| Some(p) != self.project) {
                continue;
            }
            match item {
                Incoming::Listed(number, project, result) => {
                    if number > self.taken && self.project.as_deref() == Some(project.as_str()) {
                        self.taken = number;
                        if let Ok(listed) = &result {
                            let labels: HashMap<String, String> = listed["frameworks"].as_array().into_iter().flatten().filter_map(|f| Some((f["framework"].as_str()?.to_string(), f["label"].as_str()?.to_string()))).collect();
                            self.items = listed["tests"].as_array().into_iter().flatten().filter_map(|t| Item::read(t, &labels)).collect();
                            // (A framework found once is open to begin with)
                            if self.open.is_empty() {
                                self.open.extend(self.items.iter().map(|i| format!("f:{}", i.framework)));
                            }
                            self.rev += 1;
                        }
                        self.listed = Some(result);
                    }
                }
                Incoming::Changed(payload) => {
                    if payload["project"].as_str().is_some_and(|p| Some(p) == self.project.as_deref().map(|o| o.replace('\\', "/")).as_deref()) {
                        if let Some(err) = payload["error"].as_str()
                            && !self.trust.ask_if_refused(&self.app, err, Retry::Find)
                        {
                            self.note = Some((err.to_string(), "danger"));
                        }
                        again = true;
                    }
                }
                Incoming::Note(text, variant) => self.note = Some((text, variant)),
                Incoming::Refused(retry, err) => {
                    if !self.trust.ask_if_refused(&self.app, &err, retry.clone()) {
                        match retry {
                            Retry::Coverage(_) => self.coverage.note = Some((err, "danger")),
                            _ => self.say(err),
                        }
                    }
                }
                Incoming::ReposKept(Ok(find)) => {
                    again = true;
                    if find {
                        self.find();
                    }
                    // (Their coverage tools, when they were looked for)
                    if self.coverage.asked_tools {
                        self.ask_tools();
                    }
                }
                Incoming::ReposKept(Err(err)) => self.say(err),
                Incoming::History(id, result) => {
                    if self.chosen.as_deref() == Some(id.as_str()) {
                        self.history = Some((id, result));
                    }
                }
                // (An older answer coming after a newer one is of the repositories ticked before)
                Incoming::Coverage(number, project, result) => {
                    if number > self.coverage.taken && self.project.as_deref() == Some(project.as_str()) {
                        self.coverage.taken = number;
                        self.coverage.read = Some(result);
                        self.coverage.rev += 1;
                    }
                }
                Incoming::Tools(number, project, result) => {
                    if number == self.coverage.tools_asked && self.project.as_deref() == Some(project.as_str()) {
                        self.coverage.tools = Some(result);
                    }
                }
                Incoming::Installing(Ok(terminal)) => {
                    self.coverage.note = Some((String::from("Installing in Terminals. Check Again once it ends."), "info"));
                    self.show = Some(terminal);
                }
                Incoming::Installing(Err(err)) => self.coverage.note = Some((err, "danger")),
                Incoming::Adding(Ok(terminal)) => {
                    self.note = Some((String::from("Adding it in Terminals. The next run reads its report."), "info"));
                    self.show = Some(terminal);
                }
                Incoming::Adding(Err(err)) => self.note = Some((err, "danger")),
                // (One not kept shows what is again, saying why; one kept stays as chosen)
                Incoming::AllFeaturesSaved(Ok(())) => {}
                Incoming::AllFeaturesSaved(Err(err)) => {
                    self.coverage.all_features = None;
                    self.coverage.note = Some((format!("Run with All Features couldn't be saved: {err}"), "danger"));
                }
                Incoming::TabsTurned(result) => {
                    self.coverage.vertical = None;
                    if let Err(err) = result {
                        self.coverage.note = Some((format!("How the tabs are placed couldn't be saved: {err}"), "danger"));
                    }
                }
                Incoming::CoverageSwitched(result) => {
                    self.coverage.switched = None;
                    if let Err(err) = result {
                        self.coverage.note = Some((format!("Showing coverage in Files couldn't be switched: {err}"), "danger"));
                    }
                }
            }
        }
        if again {
            self.read();
        }
    }

    /// Says `err` on the tab shown, where what failed was pressed.
    fn say(&mut self, err: String) {
        let note = if self.tab == 1 { &mut self.coverage.note } else { &mut self.note };
        *note = Some((err, "danger"));
    }

    /// Runs `pick` (`scope`, and `ids` for some tests) of the project's tests.
    fn run(&mut self, scope: &str, ids: Vec<String>, label: Option<String>) {
        self.note = None;
        let retry = Retry::Run(scope.to_string(), ids.clone(), label.clone());
        self.call("tests_run", json!({ "pick": { "scope": scope, "ids": ids, "label": label } }), |r| match r {
            Ok(_) => Incoming::Changed(Value::Null),
            Err(err) => Incoming::Refused(retry, err),
        });
    }

    /// Runs every test of `framework` (its key), collecting its coverage; a refusal is said on the Coverage tab.
    fn run_with_coverage(&mut self, framework: &str) {
        self.coverage.note = None;
        let retry = Retry::Coverage(framework.to_string());
        self.call("tests_run", json!({ "pick": { "scope": "all", "framework": framework, "coverage": true } }), |r| match r {
            Ok(_) => Incoming::Changed(Value::Null),
            Err(err) => Incoming::Refused(retry, err),
        });
    }

    /// Runs `command`, adding what `name` (a test project) needs, in Terminals (in a terminal named for it).
    fn add(&mut self, name: &str, command: &str) {
        let terminal = format!("Add TRX report: {name}");
        self.note = None;
        let named = terminal.clone();
        self.call("run_script", json!({ "terminalId": terminal, "scriptContent": command, "args": [], "inSeparateWindow": false, "queue": false, "isPageScript": false }), move |r| Incoming::Adding(r.map(|_| named)));
    }

    fn find(&mut self) {
        self.note = None;
        self.call("tests_refresh", json!({}), |r| match r {
            Ok(_) => Incoming::Changed(Value::Null),
            Err(err) => Incoming::Refused(Retry::Find, err),
        });
    }

    /// Turns Run on Save on or off for the open project.
    /// Stops every part of the run.
    fn stop(&mut self) {
        self.note = None;
        self.call("tests_stop", json!({}), |r| match r {
            Ok(_) => Incoming::Changed(Value::Null),
            Err(err) => Incoming::Note(err, "danger"),
        });
    }

    /// How many parts of a run run at once on this computer (app data), read again once saved.
    fn set_at_once(&mut self, n: usize) {
        self.call("patch_app_data", json!({ "patch": { "set": { AT_ONCE_KEY: n } }, "screen": "native-tests" }), |r| match r {
            Ok(_) => Incoming::Changed(Value::Null),
            Err(err) => Incoming::Note(err, "danger"),
        });
    }

    /// Keeps which repositories' tests the open project finds and runs, finding them when one was added (a removed
    /// one's are only no longer shown or run).
    fn set_repos(&mut self, chosen: Vec<String>, added: bool) {
        let Some((project, _)) = taskproxy::shell_view::project_variables(&self.app) else { return };
        self.call("patch_project_data", json!({ "id": project, "patch": { "set": { REPOS_KEY: chosen } }, "screen": "native-tests" }), move |r| Incoming::ReposKept(r.map(|_| added)));
    }

    /// Keeps the .NET solutions chosen, then finds the tests again: what's listed is theirs.
    fn set_solutions(&mut self, chosen: Vec<String>) {
        let Some((project, _)) = taskproxy::shell_view::project_variables(&self.app) else { return };
        self.call("patch_project_data", json!({ "id": project, "patch": { "set": { SOLUTIONS_KEY: chosen } }, "screen": "native-tests" }), |r| Incoming::ReposKept(r.map(|_| true)));
    }

    fn set_on_save(&mut self, on: bool) {
        let Some((project, _)) = taskproxy::shell_view::project_variables(&self.app) else { return };
        self.call("patch_project_data", json!({ "id": project, "patch": { "set": { ON_SAVE_KEY: on } }, "screen": "native-tests" }), |r| match r {
            Ok(_) => Incoming::Changed(Value::Null),
            Err(err) => Incoming::Note(err, "danger"),
        });
    }

    /// The rows shown now (made again only when something they show changed).
    fn rows(&mut self) -> Rc<Vec<Row>> {
        if self.shown.as_ref().is_none_or(|(s, r, _)| *s != self.search || *r != self.rev) {
            self.shown = Some((self.search.clone(), self.rev, Rc::new(rows(&self.items, &self.open, &self.search))));
        }
        self.shown.as_ref().map(|s| s.2.clone()).unwrap_or_default()
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.load();
        self.receive();
        let wake = self.wake.clone();
        match self.trust.ui(ui, &self.app, &wake) {
            Some(Retry::Find) => self.find(),
            Some(Retry::Run(scope, ids, label)) => self.run(&scope, ids, label),
            Some(Retry::Coverage(framework)) => self.run_with_coverage(&framework),
            None => {}
        }
        if self.project.is_none() {
            ui.wrapped_label("Open a project to see its tests.");
            return;
        }
        let shown = self.tab;
        self.kept.tabs(ui, &self.app, &mut self.tab, &TABS);
        // (The coverage tools are looked for the first time Coverage shows in a project)
        if self.tab == 1 && (shown != 1 || self.coverage.tools.is_none()) && !self.coverage.asked_tools {
            self.ask_tools();
        }
        ui.add_space(crate::layout::ROW_GAP);
        if self.tab == 1 {
            self.coverage_ui(ui);
            return;
        }
        ui.scroll_area("tests-page", f32::INFINITY, |ui| self.body_ui(ui));
    }

    /// The repositories and .NET solutions worked in, each ticked, above both tabs' own (the same choices, kept with
    /// the project).
    fn filters_ui(&mut self, ui: &mut Ui) {
        let Some(Ok(listed)) = &self.listed else { return };
        let of = |list: &str, name: &str| listed[list].as_array().into_iter().flatten().filter_map(|r| Some((r[name].as_str()?.to_string(), r["chosen"] == true))).collect::<Vec<_>>();
        let (repos, solutions) = (of("repos", "repo"), of("solutions", "solution"));
        // (A project holding several repositories: which of them have their tests found and run)
        if !repos.is_empty() {
            let mut ticks: Vec<bool> = repos.iter().map(|(_, on)| *on).collect();
            let switched = crate::widgets::action_row(
                ui,
                |ui| {
                    crate::widgets::row_label(ui, REPOS);
                    let mut switched = None;
                    for (at, (repo, _)) in repos.iter().enumerate() {
                        if crate::widgets::row_checkbox(ui, &mut ticks[at], repo).changed() {
                            switched = Some(at);
                        }
                    }
                    switched
                },
                &[],
            )
            .0;
            if let Some(at) = switched {
                let chosen: Vec<String> = repos.iter().zip(&ticks).filter(|(_, on)| **on).map(|((r, _), _)| r.clone()).collect();
                self.set_repos(chosen, ticks[at]);
            }
        }
        // (A repository holding several .NET solutions: which are listed and run, each whole)
        if solutions.len() > 1 {
            let mut ticks: Vec<bool> = solutions.iter().map(|(_, on)| *on).collect();
            let switched = crate::widgets::action_row(
                ui,
                |ui| {
                    crate::widgets::row_label(ui, SOLUTIONS);
                    let mut switched = false;
                    for (at, (solution, _)) in solutions.iter().enumerate() {
                        switched |= crate::widgets::row_checkbox(ui, &mut ticks[at], solution).changed();
                    }
                    switched
                },
                &[],
            )
            .0;
            if switched {
                let chosen: Vec<String> = solutions.iter().zip(&ticks).filter(|(_, on)| **on).map(|((s, _), _)| s.clone()).collect();
                self.set_solutions(chosen);
            }
        }
    }

    fn body_ui(&mut self, ui: &mut Ui) {
        let top = ui.cursor().y;
        // (What's drawn of the listing, taken from it: never the whole listing, every test in it, copied each frame)
        let (listing, running, last_run, errors, setup, frameworks, parts, at_once) = match &self.listed {
            None => {
                ui.weak("Reading the tests…");
                return;
            }
            Some(Err(err)) => {
                crate::widgets::alert(ui, &format!("The tests can't be read: {err}"), "danger", false);
                return;
            }
            Some(Ok(listed)) => (
                listed["listing"] == true,
                listed["running"].as_str().map(String::from),
                listed["lastRun"].is_object().then(|| last_run_text(&listed["lastRun"])),
                listed["errors"].as_array().into_iter().flatten().map(|e| format!("{} couldn't list its tests: {}", e["label"].as_str().unwrap_or_default(), e["error"].as_str().unwrap_or_default())).collect::<Vec<_>>(),
                listed["setup"].as_array().into_iter().flatten().map(|n| (n["name"].as_str().unwrap_or_default().to_string(), n["install"].as_str().unwrap_or_default().to_string(), n["why"].as_str().unwrap_or_default().to_string())).collect::<Vec<_>>(),
                listed["frameworks"].as_array().into_iter().flatten().filter_map(|f| f["label"].as_str().map(String::from)).collect::<Vec<_>>(),
                // (The parts of what runs now, else of the last run)
                if listed["running"].is_string() { &listed["parts"] } else { &listed["lastRun"]["parts"] }.as_array().into_iter().flatten().map(part_text).collect::<Vec<_>>(),
                listed["atOnce"].as_u64().map_or(DEFAULT_AT_ONCE, |n| n as usize),
            ),
        };
        let has_tests = !self.items.is_empty();
        let failing = self.failing();
        let actions = [
            crate::widgets::Action::icon(FIND, "search", "secondary").enabled(!listing),
            crate::widgets::Action::icon(RUN_CHANGED, "code-branch", "secondary").enabled(has_tests && running.is_none()),
            crate::widgets::Action::icon(RUN_FAILED, "repeat", "secondary").enabled(failing > 0 && running.is_none()),
            crate::widgets::Action::icon(RUN_ALL, "play", "primary").enabled(has_tests && running.is_none()),
        ];
        let mut on_save = taskproxy::shell_view::project_value(&self.app, ON_SAVE_KEY).is_some_and(|(_, v)| v == true);
        // (How many parts run at once on this computer, beside Run on Save: a dropdown as narrow as its numbers)
        let choices: Vec<String> = (1..=MOST_AT_ONCE).map(|n| n.to_string()).collect();
        let named: Vec<&str> = choices.iter().map(String::as_str).collect();
        let mut chosen = at_once.clamp(1, MOST_AT_ONCE) - 1;
        let ((switched, picked), pressed) = crate::widgets::action_row(
            ui,
            |ui| {
                let switched = crate::widgets::row_checkbox(ui, &mut on_save, RUN_ON_SAVE).changed();
                (switched, ui.combo(AT_ONCE, &mut chosen, &named).changed())
            },
            &actions,
        );
        if switched {
            self.set_on_save(on_save);
        }
        if picked {
            self.set_at_once(chosen + 1);
        }
        self.filters_ui(ui);
        if pressed[0].clicked() {
            self.find();
        }
        if pressed[1].clicked() {
            self.run("changed", Vec::new(), None);
        }
        if pressed[2].clicked() {
            self.run("failed", Vec::new(), None);
        }
        if pressed[3].clicked() {
            self.run("all", Vec::new(), None);
        }
        // What's going, and how the last run went
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        if listing {
            crate::widgets::alert(ui, "Finding the tests with each framework's list command (a first build can take a while)…", "info", false);
        }
        if let Some(label) = &running {
            // (Stop on the alert's own line, as the web app puts an action beside what it acts on)
            if crate::widgets::alert_with(ui, &format!("Running: {label}…"), "info", &crate::widgets::Action::icon(STOP, "stop", "danger")).clicked() {
                self.stop();
            }
        } else if let Some((text, variant)) = &last_run {
            crate::widgets::alert(ui, text, variant, false);
        }
        // Each part: how it goes or went, and its own output
        for (name, terminal, text) in &parts {
            ui.push_id(("tests-part", terminal), |ui| {
                let show = format!("{SHOW_OUTPUT}: {name}");
                let shown = crate::widgets::action_row(ui, |ui| crate::widgets::fitted_label(ui, &format!("{name}: {text}"), false, false), &[crate::widgets::Action::icon(&show, "terminal", "secondary")]).1;
                if shown[0].clicked() {
                    self.show = Some(terminal.clone());
                }
            });
        }
        for text in &errors {
            crate::widgets::alert(ui, text, "danger", false);
        }
        // What a framework needs added for its results to be read fully, with the command adding it
        for (name, install, why) in &setup {
            ui.push_id(("tests-setup", name), |ui| {
                crate::widgets::alert(ui, why, "info", false);
                let add = format!("{ADD_TRX} {name}");
                if crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon(&add, "download", "success").enabled(!install.is_empty())]).1[0].clicked() {
                    self.add(name, install);
                }
            });
        }
        if !has_tests {
            // (A listing that failed says why above: no empty list under it)
            if !errors.is_empty() {
                return;
            }
            if frameworks.is_empty() {
                crate::layout::empty_state(ui, "No tests found", "Tests lists the tests of Cargo, .NET, Vitest, Playwright, Pester and pytest projects. This project has none of them.", None);
            } else if !listing {
                let what = format!("This project uses {}. Find Tests lists them with each one's own list command.", frameworks.join(", "));
                if crate::layout::empty_state(ui, "Find the tests", &what, Some(crate::widgets::Action::icon(FIND, "search", "primary"))) {
                    self.find();
                }
            }
            return;
        }
        ui.add_space(crate::layout::ROW_GAP);
        let field = ui.text_edit(&mut self.search, SEARCH_HINT);
        ui.access(&field, Role::TextInput, SEARCH_HINT);
        ui.add_space(crate::layout::ROW_GAP);
        let rows = self.rows();
        if rows.is_empty() {
            ui.weak("No test matches the search.");
        }
        let above = ui.cursor().y - top;
        let moved = (above - self.above).abs() > 0.5;
        self.above = above;
        let (mut run, mut result) = (None, None);
        for row in rows.iter() {
            let test = row.kind == Kind::Test;
            // (A test run on its own turns while it runs, in place of its last result)
            let going = test && running.as_deref() == Some(run_label(row).as_str());
            let icon = if going { "hourglass|theme:info" } else { verdict_icon(row.verdict) };
            let chosen = self.chosen.as_deref() == Some(row.key.as_str());
            let draw = |ui: &mut Ui, depth: usize| crate::widgets::tree_row(ui, &crate::widgets::TreeRow { depth, icon, name: &row.label, folder: Some(&row.note), chosen, ignored: false, expanded: row.open, mark: None, unsaved: false });
            // (Only the rows near what's in view are drawn: a project can have thousands of tests)
            let wanted = chosen || self.ran.as_ref().is_some_and(|(key, _)| *key == row.key);
            let r = ui.near_view(("test-row", &row.key), None, wanted, |ui| {
                if !test {
                    return draw(ui, row.depth);
                }
                // A test: its own Run and Last Result before its name, in line with the other tests'
                ui.horizontal(|ui| {
                    ui.add_space(row.depth as f32 * 16.0);
                    if ui.add_enabled(running.is_none(), |ui| crate::widgets::icon_only_button(ui, "play", &format!("{RUN_TEST} {}", row.label), "primary")).clicked() {
                        run = Some(row.clone());
                    }
                    if ui.add_enabled(row.verdict.is_some(), |ui| crate::widgets::icon_only_button(ui, "history", &format!("{LAST_RESULT} {}", row.label), "secondary")).clicked() {
                        result = Some(row.key.clone());
                    }
                    draw(ui, 0)
                })
            });
            let Some(r) = r else { continue };
            if let Some((key, seen)) = &mut self.ran
                && *key == row.key
            {
                if moved && *seen {
                    ui.scroll_to_rect(r.rect);
                } else {
                    let view = ui.clip_rect();
                    // (Scrolled to the view's edge, it can be a rounding past it)
                    *seen = r.rect.min.y >= view.min.y - 0.5 && r.rect.max.y <= view.max.y + 0.5;
                }
            }
            if r.clicked() {
                if let Some(open) = row.open {
                    if open && self.search.trim().is_empty() {
                        self.open.remove(&row.key);
                    } else {
                        self.open.insert(row.key.clone());
                    }
                    self.rev += 1;
                }
                if !chosen {
                    self.choose(row);
                }
            }
        }
        if let Some(row) = run {
            self.ran = Some((row.key.clone(), true));
            self.run("tests", row.ids.clone(), Some(run_label(&row)));
        }
        if let Some(row) = result.and_then(|key| rows.iter().find(|r| r.key == key)) {
            if self.chosen.as_deref() != Some(row.key.as_str()) {
                self.choose(row);
            }
            self.result = Some(row.key.clone());
        }
        self.result_ui(ui, &rows, running.is_some());
        // The row chosen: Run it, and a test's runs and failure
        let Some(row) = self.chosen.as_ref().and_then(|key| rows.iter().find(|r| r.key == *key)).cloned() else { return };
        ui.add_space(crate::layout::ROW_GAP);
        crate::layout::section(ui, &row.label, None, |ui| self.detail_ui(ui, &row, running.is_some()));
    }

    /// Chooses `row`, reading its runs (a test's).
    fn choose(&mut self, row: &Row) {
        self.chosen = Some(row.key.clone());
        self.history = None;
        if row.kind == Kind::Test {
            self.read_history(&row.key);
        }
    }

    /// The last result of the test whose button asked for it, in a dialog: how it went, its failure, and its runs.
    fn result_ui(&mut self, ui: &mut Ui, rows: &[Row], running: bool) {
        let Some(row) = self.result.as_ref().and_then(|id| rows.iter().find(|r| r.key == *id)) else {
            self.result = None;
            return;
        };
        let Some(item) = row.item.and_then(|i| self.items.get(i)).cloned() else { return };
        let mut open = true;
        let actions = [crate::widgets::Action::icon(OPEN_LINE, "file", "secondary").enabled(item.file.is_some()), crate::widgets::Action::icon(RUN_AGAIN, "play", "primary").enabled(!running)];
        let answer = crate::layout::DialogForm::new(&row.label, &actions).width(900.0).cancel("Close").show(ui, &mut open, |ui| self.runs_ui(ui, &item));
        // (A link to the line it failed at closes it too: Files shows in place of this page)
        if answer.pressed == Some(0) {
            self.open_place = item.file.clone().map(|file| (file, item.line.unwrap_or(1).saturating_sub(1) as usize));
        }
        if answer.pressed == Some(1) {
            self.ran = Some((row.key.clone(), true));
            self.run("tests", row.ids.clone(), Some(run_label(row)));
        }
        if !answer.stays_open() || !open || answer.pressed.is_some() || self.open_place.is_some() {
            self.result = None;
        }
    }

    fn detail_ui(&mut self, ui: &mut Ui, row: &Row, running: bool) {
        let item = row.item.and_then(|i| self.items.get(i)).cloned();
        let mut actions = Vec::new();
        let place = item.as_ref().and_then(|i| i.file.clone().map(|f| (f, i.line)));
        if place.is_some() {
            actions.push(crate::widgets::Action::icon(OPEN_LINE, "file", "secondary"));
        }
        actions.push(crate::widgets::Action::icon(RUN, "play", "primary").enabled(!running));
        let pressed = crate::widgets::action_row(ui, |ui| crate::widgets::row_label(ui, &row.note), &actions).1;
        if let Some((file, line)) = &place
            && pressed[0].clicked()
        {
            self.open_place = Some((file.clone(), line.unwrap_or(1).saturating_sub(1) as usize));
        }
        if pressed.last().is_some_and(|r| r.clicked()) {
            self.run("tests", row.ids.clone(), Some(run_label(row)));
        }
        if let Some(item) = item {
            self.runs_ui(ui, &item);
        }
    }

    /// A test's newest failure and its runs, newest first.
    fn runs_ui(&mut self, ui: &mut Ui, item: &Item) {
        if item.flaky {
            crate::widgets::alert(ui, "Flaky: it passed and failed with the project's files the same. Fix it so it gives the same result every time.", "warning", false);
        }
        let Some((_, history)) = self.history.clone().filter(|(id, _)| *id == item.id) else {
            if item.verdict.is_some() {
                ui.weak("Reading its runs…");
            } else {
                ui.weak("Not run yet.");
            }
            return;
        };
        let runs = match history {
            Ok(h) => h["runs"].as_array().cloned().unwrap_or_default(),
            Err(err) => {
                crate::widgets::alert(ui, &format!("Its runs can't be read: {err}"), "danger", false);
                return;
            }
        };
        if runs.is_empty() {
            ui.weak("Not run yet.");
            return;
        }
        // The newest failure's message, and the line it points to
        if let Some(failed) = runs.first().filter(|r| r["verdict"] == "failed") {
            if let Some(message) = failed["message"].as_str() {
                crate::widgets::quote(ui, message, "danger");
            }
            if let Some(file) = failed["file"].as_str() {
                let line = failed["line"].as_u64().unwrap_or(1);
                if crate::widgets::link(ui, &format!("{file}:{line}")).clicked() {
                    self.open_place = Some((file.to_string(), line.saturating_sub(1) as usize));
                }
            }
        }
        crate::widgets::strong(ui, "Runs");
        for (n, run) in runs.iter().enumerate() {
            ui.push_id(("test-run", n), |ui| {
                ui.horizontal(|ui| {
                    let verdict = run["verdict"].as_str();
                    let (side, ink) = (ui.theme().text_size * 1.2, ui.theme().text);
                    let rect = ui.allocate(fabric_ui::vec2(side, side));
                    crate::icons::paint(ui, verdict_icon(verdict), rect, ink);
                    let at = run["at"].as_i64().and_then(chrono::DateTime::from_timestamp_millis).map(|t| crate::clock::local(&t).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
                    let ms = run["ms"].as_u64().map(|m| format!(" · {}", duration(m))).unwrap_or_default();
                    let text = format!("{} · {at}{ms}", verdict.unwrap_or("not run"));
                    crate::widgets::fitted_label(ui, &text, false, false);
                });
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::{NativePage, Shell, TOOLS};
    use fabric_ui::{Harness, vec2};
    use std::cell::RefCell;
    use std::rc::Rc;

    fn item(framework: &str, group: &str, suite: &[&str], name: &str, verdict: Option<&str>) -> Item {
        Item { id: format!("{framework}|{group}|{}", name), framework: framework.into(), solution: None, group: group.into(), suite: suite.iter().map(|s| s.to_string()).collect(), name: name.into(), file: None, line: None, verdict: verdict.map(String::from), ms: Some(12), flaky: false }
    }

    /// Closed groups hide their tests; a search opens every group holding a test it finds and shows only those; a
    /// group's result is its tests': failed when one failed.
    #[test]
    fn the_tree_opens_by_group_and_a_search_shows_what_it_finds() {
        let items = vec![item("Cargo", "shop", &["cart"], "adds", Some("passed")), item("Cargo", "shop", &["cart"], "totals", Some("failed")), item("pytest", "tests/test_a.py", &[], "test_empty", None)];
        let labels = |rows: &[Row]| rows.iter().map(|r| (r.depth, r.label.clone())).collect::<Vec<_>>();
        let closed = rows(&items, &HashSet::new(), "");
        assert_eq!(labels(&closed), vec![(0, String::from("Cargo")), (0, String::from("pytest"))]);
        assert_eq!((closed[0].verdict, closed[0].note.as_str(), closed[1].verdict), (Some("failed"), "2 tests, 1 failed", None));
        let open: HashSet<String> = ["f:Cargo", "g:Cargo|shop", "s:Cargo|shop|cart"].iter().map(|s| s.to_string()).collect();
        let shown = rows(&items, &open, "");
        assert_eq!(labels(&shown), vec![(0, String::from("Cargo")), (1, String::from("shop")), (2, String::from("cart")), (3, String::from("adds")), (3, String::from("totals")), (0, String::from("pytest"))]);
        assert_eq!((shown[3].note.as_str(), shown[3].open, shown[3].ids.clone()), ("12 ms", None, vec![items[0].id.clone()]));
        let found = rows(&items, &HashSet::new(), "TOT");
        assert_eq!(labels(&found), vec![(0, String::from("Cargo")), (1, String::from("shop")), (2, String::from("cart")), (3, String::from("totals"))]);
        assert_eq!(found[0].ids, vec![items[1].id.clone()], "a group runs what the search shows");
        assert!(rows(&items, &HashSet::new(), "nothing").is_empty());
        assert_eq!((duration(950), duration(1530)), (String::from("950 ms"), String::from("1.5 s")));
    }

    /// Answers asked for in one project landed in the next opened: a test's runs shown for this project's test of the
    /// same id (two clones of one repository have the same tests), and a refusal or an install's note said here.
    #[test]
    fn another_projects_answers_are_not_shown_here() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = TestsPage::new(app, Arc::new(|| {}));
        page.project = Some(String::from("/work/shop-b"));
        page.chosen = Some(String::from("cargo|shop|adds"));
        let before = Some(String::from("/work/shop-a"));
        page.inbox.lock().unwrap().extend([
            (before.clone(), Incoming::History(String::from("cargo|shop|adds"), Ok(json!({ "runs": [{ "verdict": "failed" }] })))),
            (before.clone(), Incoming::Note(String::from("Trust shop-a first."), "danger")),
            (before, Incoming::Installing(Ok(String::from("Install coverage: Cargo")))),
        ]);
        page.receive();
        assert_eq!((page.history.is_none(), page.note.clone(), page.coverage.note.clone(), page.show.clone()), (true, None, None, None));
        page.inbox.lock().unwrap().push((page.project.clone(), Incoming::History(String::from("cargo|shop|adds"), Ok(json!({ "runs": [] })))));
        page.receive();
        assert!(page.history.is_some(), "this project's");
    }

    /// Run with All Features, switched and not saved, kept showing the choice as if it were.
    #[test]
    fn run_with_all_features_not_saved_says_why_and_shows_whats_kept() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = TestsPage::new(app, Arc::new(|| {}));
        page.coverage.all_features = Some(true);
        page.inbox.lock().unwrap().push((None, Incoming::AllFeaturesSaved(Err(String::from("The disk is full.")))));
        page.receive();
        assert_eq!(page.coverage.all_features, None);
        assert_eq!(page.coverage.note, Some((String::from("Run with All Features couldn't be saved: The disk is full."), "danger")));
    }

    /// Projects lists each project's totals, and choosing one shows its files alone, chosen in Files' Project, which
    /// goes back to all.
    #[test]
    fn a_projects_totals_open_its_files() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = TestsPage::new(app, Arc::new(|| {}));
        page.listed = Some(Ok(json!({ "frameworks": [{ "framework": "dotnet", "label": ".NET" }] })));
        let file = |path: &str, group: &str| json!({ "path": path, "group": group, "covered": 1, "partial": 0, "uncovered": 1, "pct": 50.0 });
        let group = |name: &str, covered: u64, lines: u64, pct: f64| json!({ "name": name, "files": 1, "lines": lines, "covered": covered, "partial": 0, "uncovered": lines - covered, "linePct": pct, "branches": 0 });
        page.coverage.read = Some(Ok(json!({ "frameworks": [{ "framework": "dotnet", "label": ".NET", "total": group(".NET", 12, 20, 60.0), "groups": [group("shared/Auth", 10, 10, 100.0), group("shared/Iris", 2, 10, 20.0)], "files": [file("shared/Auth/A.cs", "shared/Auth"), file("shared/Iris/I.cs", "shared/Iris")] }] })));
        page.coverage.view = 1;
        let page = Rc::new(std::cell::RefCell::new(page));
        let drawn = page.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().coverage_ui(ui));
        h.set_size(vec2(900.0, 700.0)).steps(3);
        let rows: Vec<String> = h.all(Role::Row).into_iter().map(|r| r.label).filter(|l| l.contains("shared/")).collect();
        assert!(rows.len() == 2 && rows[0].contains("shared/Iris") && rows[0].contains("20.0%") && rows[1].contains("shared/Auth"), "least covered first: {rows:?}");
        assert!(h.tree().dump().contains(".NET: Lines 60.0%"), "all of them together");
        let iris = h.all(Role::Row).into_iter().find(|r| r.label.contains("shared/Iris")).unwrap().rect;
        h.click_at(iris.center());
        h.steps(3);
        assert_eq!(page.borrow().coverage.view, 2);
        let dump = h.tree().dump();
        assert!(dump.contains("shared/Iris/I.cs") && !dump.contains("shared/Auth/A.cs"), "{dump}");
        page.borrow_mut().coverage.project = None;
        h.steps(3);
        assert!(h.tree().dump().contains("shared/Auth/A.cs"));
    }

    /// The files table's rows are made once for the coverage, search and sort shown, not every frame; again when one
    /// changes.
    #[test]
    fn the_coverage_files_are_gathered_only_when_something_shown_changes() {
        let read = json!({ "frameworks": [{ "framework": "cargo", "label": "Cargo", "files": [{ "path": "src/a.rs", "pct": 50.0 }, { "path": "src/b.rs", "pct": 10.0 }] }] });
        let mut coverage = coverage::Coverage::default();
        let first = coverage.rows_of(&read);
        assert!(Rc::ptr_eq(&first, &coverage.rows_of(&read)), "the same rows, not gathered again");
        coverage.search = String::from("a.rs");
        let found = coverage.rows_of(&read);
        assert_eq!(found.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(), ["src/a.rs"]);
        coverage.rev += 1;
        assert!(!Rc::ptr_eq(&found, &coverage.rows_of(&read)), "gathered again for new coverage");
    }

    /// What a group's run is called, and the last run's counts after it: once each (Erik's run of a module `tests`
    /// with three tests said "3 tests: tests: 2 passed, 1 failed, 0 skipped." while the tree said 203 tests).
    #[test]
    fn a_runs_name_and_counts_are_said_once() {
        let items = vec![item("Cargo", "shop", &["cart", "tests"], "adds", Some("passed")), item("Cargo", "shop", &["cart", "tests"], "totals", Some("failed")), item("Cargo", "shop", &["cart", "tests"], "empties", Some("passed"))];
        let open: HashSet<String> = ["f:Cargo", "g:Cargo|shop", "s:Cargo|shop|cart", "s:Cargo|shop|cart > tests"].iter().map(|s| s.to_string()).collect();
        let shown = rows(&items, &open, "");
        let module = shown.iter().find(|r| r.label == "tests").unwrap();
        assert_eq!((run_label(module), module.ids.len()), (String::from("shop › cart › tests"), 3));
        assert_eq!(run_label(&shown[0]), "Every Cargo test");
        assert_eq!(run_label(shown.iter().find(|r| r.label == "adds").unwrap()), "shop › cart › tests › adds");
        let last = json!({ "label": run_label(module), "passed": 2, "failed": 1, "skipped": 0 });
        assert_eq!(last_run_text(&last), (String::from("Last run (shop › cart › tests): 2 passed, 1 failed, 0 skipped."), "danger"));
        let refused = json!({ "label": "Every test", "error": "it ended with an error before any test's result" });
        assert_eq!(last_run_text(&refused).0, "Last run (Every test) couldn't run: it ended with an error before any test's result");
    }

    /// A project folder holding several repositories shows each as a box to tick by Repos, all ticked to begin with;
    /// unticking one keeps the choice with the project, and its tests are no longer shown.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_repositories_whose_tests_are_found_and_run_are_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let team = dir.path().join("team");
        for repo in ["admin", "shop"] {
            std::fs::create_dir_all(team.join(repo).join("tests")).unwrap();
            std::fs::write(team.join(repo).join("pytest.ini"), "[pytest]\n").unwrap();
            std::fs::write(team.join(repo).join(format!("tests/test_{repo}.py")), "def test_it():\n    pass\n").unwrap();
            git2::Repository::init(team.join(repo)).unwrap();
        }
        let path = team.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Team", "path": path } })).unwrap()).await.unwrap();
        let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        taskproxy::os::play(&app).pwsh(move |mut call| {
            if call.arg_after("-Command").is_some_and(|c| c.contains("--collect-only")) {
                let repo = call.cwd.as_ref().and_then(|c| c.file_name()).map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                call.print(&format!("tests/test_{repo}.py::test_it\n"));
            }
            0
        });
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), Arc::new(|| {}))));
        shell.borrow_mut().go("/tests");
        let page = shell.clone();
        let mut h = Harness::new(move |ui| page.borrow_mut().screen_ui(ui));
        h.set_size(vec2(900.0, 1400.0));
        crate::ui::settle(&mut h);
        let until = |h: &mut Harness, what: &str, done: &dyn Fn(&Harness) -> bool| {
            let started = std::time::Instant::now();
            while !done(h) {
                assert!(started.elapsed() < std::time::Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        until(&mut h, "repos", &|h| h.query(Role::CheckBox, "admin").is_some());
        assert_eq!(h.get(Role::CheckBox, "admin").toggled, Some(true.into()), "every one to begin with");
        assert_eq!(h.get(Role::CheckBox, "shop").toggled, Some(true.into()));
        h.click(Role::Button, FIND);
        until(&mut h, "found", &|h| h.tree().dump().contains("admin/tests/test_admin.py") && h.tree().dump().contains("shop/tests/test_shop.py"));
        h.click(Role::CheckBox, "admin");
        until(&mut h, "admin's gone", &|h| !h.tree().dump().contains("admin/tests/test_admin.py") && h.query(Role::CheckBox, "admin").is_some_and(|b| b.toggled == Some(false.into())));
        assert!(h.tree().dump().contains("shop/tests/test_shop.py"));
        assert_eq!(taskproxy::shell_view::project_value(&app, REPOS_KEY).map(|(_, v)| v), Some(json!(["shop"])));
        // The Coverage tab has the same choice: only shop's tool is said missing, then admin's too once ticked there
        h.click(Role::Tab, "Coverage");
        until(&mut h, "shop's tool", &|h| h.tree().dump().contains("shop: pytest-cov"));
        assert!(!h.tree().dump().contains("admin: pytest-cov"), "{}", h.tree().dump());
        assert_eq!(h.get(Role::CheckBox, "admin").toggled, Some(false.into()));
        h.click(Role::CheckBox, "admin");
        until(&mut h, "admin's tool too", &|h| h.tree().dump().contains("admin: pytest-cov") && h.query(Role::CheckBox, "admin").is_some_and(|b| b.toggled == Some(true.into())));
        assert_eq!(taskproxy::shell_view::project_value(&app, REPOS_KEY).map(|(_, v)| v), Some(json!(["admin", "shop"])));
        // None ticked: said, not that the project has no tests
        h.click(Role::CheckBox, "admin");
        until(&mut h, "admin off", &|h| h.query(Role::CheckBox, "admin").is_some_and(|b| b.toggled == Some(false.into())));
        h.click(Role::CheckBox, "shop");
        until(&mut h, "none", &|h| h.tree().dump().contains("No repository is ticked"));
    }

    /// Finding tests in a project not trusted yet asks to trust it, in a dialog whose Trust Project trusts it and finds
    /// them; Cancel leaves it untrusted (2026-12-12: only an alert said to trust it, with no way to).
    #[tokio::test(flavor = "multi_thread")]
    async fn finding_tests_in_an_untrusted_project_asks_to_trust_it_then_finds_them() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let repo = dir.path().join("shop");
        std::fs::create_dir_all(repo.join("tests")).unwrap();
        std::fs::write(repo.join("pytest.ini"), "[pytest]\n").unwrap();
        std::fs::write(repo.join("tests/test_shop.py"), "def test_it():\n    pass\n").unwrap();
        let path = repo.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Shop", "path": path } })).unwrap()).await.unwrap();
        taskproxy::os::play(&app).pwsh(move |mut call| {
            if call.arg_after("-Command").is_some_and(|c| c.contains("--collect-only")) {
                call.print("tests/test_shop.py::test_it\n");
            }
            0
        });
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), Arc::new(|| {}))));
        shell.borrow_mut().go("/tests");
        let page = shell.clone();
        let mut h = Harness::new(move |ui| page.borrow_mut().screen_ui(ui));
        h.set_size(vec2(900.0, 1400.0));
        crate::ui::settle(&mut h);
        let until = |h: &mut Harness, what: &str, done: &dyn Fn(&Harness) -> bool| {
            let started = std::time::Instant::now();
            while !done(h) {
                assert!(started.elapsed() < std::time::Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        h.click(Role::Button, FIND);
        until(&mut h, "asked", &|h| h.query(Role::Button, "Trust Project").is_some());
        h.click(Role::Button, "Cancel");
        until(&mut h, "cancelled", &|h| h.query(Role::Button, "Trust Project").is_none());
        assert!(!taskproxy::shell_view::open_project_trusted(&app), "cancelled: not trusted");
        h.click(Role::Button, FIND);
        until(&mut h, "asked again", &|h| h.query(Role::Button, "Trust Project").is_some());
        h.click(Role::Button, "Trust Project");
        until(&mut h, "found", &|h| h.tree().dump().contains("tests/test_shop.py"));
        assert!(taskproxy::shell_view::open_project_trusted(&app));
        assert!(h.query(Role::Button, "Trust Project").is_none());
    }

    /// A repository with several .NET solutions shows each by Solutions, the one holding the most test projects ticked to
    /// begin with; its tests are shown under it. Ticking another keeps the choice with the project and lists it too.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_solutions_whose_tests_are_listed_and_run_are_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let repo = dir.path().join("shop");
        for name in ["A.Tests", "B.Tests"] {
            std::fs::create_dir_all(repo.join("tests").join(name)).unwrap();
            std::fs::write(repo.join("tests").join(name).join(format!("{name}.csproj")), r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><IsTestProject>true</IsTestProject></PropertyGroup></Project>"#).unwrap();
        }
        let project = |name: &str| format!("Project(\"{{FAE}}\") = \"{name}\", \"tests\\{name}\\{name}.csproj\", \"{{1}}\"\n");
        std::fs::write(repo.join("Alpha.sln"), project("A.Tests")).unwrap();
        std::fs::write(repo.join("Both.sln"), project("A.Tests") + &project("B.Tests")).unwrap();
        git2::Repository::init(&repo).unwrap();
        let path = repo.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Shop", "path": path } })).unwrap()).await.unwrap();
        let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        taskproxy::os::play(&app).pwsh(move |mut call| {
            let command = call.arg_after("-Command").unwrap_or_default();
            if command.contains("--list-tests") {
                let assembly = if command.contains("'Alpha.sln'") { "A.Tests" } else { "B.Tests" };
                call.print(&format!("Test run for /x/{assembly}.dll (.NETCoreApp,Version=v10.0)\nThe following Tests are available:\n    {assembly}.CartTests.Adds\n"));
            }
            0
        });
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), Arc::new(|| {}))));
        shell.borrow_mut().go("/tests");
        let page = shell.clone();
        let mut h = Harness::new(move |ui| page.borrow_mut().screen_ui(ui));
        h.set_size(vec2(900.0, 1400.0));
        crate::ui::settle(&mut h);
        let until = |h: &mut Harness, what: &str, done: &dyn Fn(&Harness) -> bool| {
            let started = std::time::Instant::now();
            while !done(h) {
                assert!(started.elapsed() < std::time::Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        until(&mut h, "solutions", &|h| h.query(Role::CheckBox, "Both.sln").is_some());
        assert_eq!(h.get(Role::CheckBox, "Both.sln").toggled, Some(true.into()), "the one holding the most test projects");
        assert_eq!(h.get(Role::CheckBox, "Alpha.sln").toggled, Some(false.into()));
        h.click(Role::Button, FIND);
        until(&mut h, "found under its solution", &|h| h.query(Role::TreeItem, "Both.sln").is_some());
        assert!(h.query(Role::TreeItem, "Alpha.sln").is_none());
        h.click(Role::CheckBox, "Alpha.sln");
        until(&mut h, "Alpha listed too", &|h| h.query(Role::TreeItem, "Alpha.sln").is_some() && h.query(Role::CheckBox, "Alpha.sln").is_some_and(|b| b.toggled == Some(true.into())));
        assert_eq!(taskproxy::shell_view::project_value(&app, SOLUTIONS_KEY).map(|(_, v)| v), Some(json!(["Alpha.sln", "Both.sln"])));
    }

    /// A run of two frameworks runs as two parts at once: while they run, the page lists each part with Stop; once
    /// both end, the combined result, and each part with its own counts and its own Show Output.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_page_shows_each_part_and_the_combined_result() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("shop");
        std::fs::create_dir_all(root.join("tests")).unwrap();
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(root.join("Cargo.toml"), "[package]\nname = \"shop\"\n").unwrap();
        std::fs::write(root.join("src/lib.rs"), "#[cfg(test)]\nmod tests {\n    #[test]\n    fn adds() {}\n}\n").unwrap();
        std::fs::write(root.join("pytest.ini"), "[pytest]\n").unwrap();
        std::fs::write(root.join("tests/test_cart.py"), "def test_totals():\n    assert 0\n").unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Shop", "path": path } })).unwrap()).await.unwrap();
        let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        let src = root.join("src/lib.rs").to_string_lossy().replace('\\', "/");
        // (Each part waits until the test lets it end, so it's seen running)
        let (release, held) = std::sync::mpsc::channel::<()>();
        let held = Arc::new(std::sync::Mutex::new(held));
        taskproxy::os::play(&app).pwsh(move |mut call| {
            if let Some(command) = call.arg_after("-Command").map(String::from) {
                if command.contains("cargo metadata") {
                    call.print(&json!({ "packages": [{ "name": "shop", "targets": [{ "name": "shop", "kind": ["lib"], "src_path": src }] }] }).to_string());
                } else if command.contains("cargo test") {
                    call.print("     Running unittests src/lib.rs (target/debug/deps/shop-1f2e)\ntests::adds: test\n\n1 test, 0 benchmarks\n");
                } else if command.contains("--collect-only") {
                    call.print("tests/test_cart.py::test_totals\n");
                }
                return 0;
            }
            let _ = held.lock().unwrap().recv_timeout(std::time::Duration::from_secs(60));
            let script = std::fs::read_to_string(call.arg_after("-File").unwrap_or_default()).unwrap_or_default();
            if let Some(at) = script.find("--junitxml='") {
                let rest = &script[at + "--junitxml='".len()..];
                let file = &rest[..rest.find('\'').unwrap()];
                std::fs::write(file, "<testsuites><testsuite><testcase classname=\"tests.test_cart\" name=\"test_totals\" time=\"0.02\"><failure message=\"assert 0\">tests/test_cart.py:2: AssertionError</failure></testcase></testsuite></testsuites>").unwrap();
                return 1;
            }
            call.print("     Running unittests src/lib.rs (target/debug/deps/shop-1f2e)\r\ntest tests::adds ... ok\r\n");
            0
        });
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), Arc::new(|| {}))));
        shell.borrow_mut().go("/tests");
        let page = shell.clone();
        let mut h = Harness::new(move |ui| page.borrow_mut().screen_ui(ui));
        h.set_size(vec2(900.0, 1400.0));
        crate::ui::settle(&mut h);
        let until = |h: &mut Harness, what: &str, done: &dyn Fn(&Harness) -> bool| {
            let started = std::time::Instant::now();
            while !done(h) {
                assert!(started.elapsed() < std::time::Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        h.click(Role::Button, FIND);
        until(&mut h, "found", &|h| h.query(Role::TreeItem, "pytest").is_some() && h.query(Role::TreeItem, "Cargo").is_some() && h.query(Role::Button, RUN_ALL).is_some_and(|b| !b.disabled));
        h.click(Role::Button, RUN_ALL);
        // (Drawn frame by frame meanwhile: the run is work that doesn't end until the parts are let go)
        let started = std::time::Instant::now();
        while !{
            let dump = h.tree().dump();
            dump.contains("Cargo: running") && dump.contains("pytest: running") && h.query(Role::Button, STOP).is_some()
        } {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "both running: {}", h.tree().dump());
            h.step();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        release.send(()).unwrap();
        release.send(()).unwrap();
        until(&mut h, "ran", &|h| h.tree().dump().contains("Last run (Every test): 1 passed, 1 failed, 0 skipped."));
        let dump = h.tree().dump();
        assert!(dump.contains("Cargo: 1 passed, 0 failed, 0 skipped") && dump.contains("pytest: 0 passed, 1 failed, 0 skipped"), "{dump}");
        assert!(h.query(Role::Button, STOP).is_none(), "nothing to stop");
        h.click(Role::Button, &format!("{SHOW_OUTPUT}: pytest"));
        crate::ui::settle(&mut h);
        assert_eq!(shell.borrow().panel, Some(crate::shell::Panel::Terminals));
        assert_eq!(shell.borrow().tests.show.clone(), None, "handed to Terminals");
    }

    /// The Tests page, one of the project's screens (not a Tools tab): Find Tests lists them with the frameworks' list
    /// commands, Run All runs them in the Tests terminal, Show Output shows it, a failed test shows its message, and
    /// its line opens in Files; the Coverage tab is kept with the project, with its legend of Files' colours.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_tests_page_finds_runs_and_opens_a_failure_in_files() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("shop");
        std::fs::create_dir_all(root.join("tests")).unwrap();
        std::fs::write(root.join("pytest.ini"), "[pytest]\n").unwrap();
        std::fs::write(root.join("tests/test_cart.py"), "def test_adds():\n    assert 1\n\ndef test_totals():\n    assert 0\n").unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Shop", "path": path } })).unwrap()).await.unwrap();
        let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        taskproxy::os::play(&app).pwsh(|mut call| {
            if call.arg_after("-Command").is_some_and(|c| c.contains("--collect-only")) {
                call.print("tests/test_cart.py::test_adds\ntests/test_cart.py::test_totals\n");
                return 0;
            }
            let script = std::fs::read_to_string(call.arg_after("-File").unwrap_or_default()).unwrap_or_default();
            if let Some(at) = script.find("--junitxml='") {
                let rest = &script[at + "--junitxml='".len()..];
                let file = &rest[..rest.find('\'').unwrap()];
                std::fs::write(file, "<testsuites><testsuite><testcase classname=\"tests.test_cart\" name=\"test_adds\" time=\"0.01\"/><testcase classname=\"tests.test_cart\" name=\"test_totals\" time=\"0.02\"><failure message=\"assert 0\">tests/test_cart.py:5: AssertionError</failure></testcase></testsuite></testsuites>").unwrap();
            }
            call.print("1 failed, 1 passed\r\n");
            1
        });
        assert!(!TOOLS.iter().any(|(id, ..)| *id == "tests"), "not a tab of Tools");
        assert!(crate::shell::PROJECT_LINKS.iter().any(|(name, route, _)| *name == "Tests" && *route == "/tests"));
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), Arc::new(|| {}))));
        shell.borrow_mut().go("/tests");
        assert_eq!(shell.borrow().native_page, Some(NativePage::Tests));
        let page = shell.clone();
        let mut h = Harness::new(move |ui| page.borrow_mut().screen_ui(ui));
        h.set_size(vec2(900.0, 1400.0));
        crate::ui::settle(&mut h);
        let until = |h: &mut Harness, what: &str, done: &dyn Fn(&Harness) -> bool| {
            let started = std::time::Instant::now();
            while !done(h) {
                assert!(started.elapsed() < std::time::Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        h.click(Role::Button, FIND);
        until(&mut h, "found", &|h| h.query(Role::TreeItem, "pytest").is_some() && h.query(Role::Button, RUN_ALL).is_some_and(|b| !b.disabled));
        // (A framework is open to begin with; its file opens with a click)
        assert!(h.query(Role::TreeItem, "test_totals").is_none());
        h.click(Role::TreeItem, "tests/test_cart.py");
        crate::ui::settle(&mut h);
        h.get(Role::TreeItem, "test_totals");
        h.click(Role::Button, RUN_ALL);
        until(&mut h, "ran", &|h| h.tree().dump().contains("Last run (Every test): 1 passed, 1 failed, 0 skipped."));
        assert_eq!(shell.borrow().tests.failing(), 1);
        h.click(Role::Button, &format!("{SHOW_OUTPUT}: pytest"));
        crate::ui::settle(&mut h);
        assert_eq!(shell.borrow().panel, Some(crate::shell::Panel::Terminals));
        // The Coverage tab, kept with the project
        h.click(Role::Tab, "Coverage");
        crate::ui::settle(&mut h);
        until(&mut h, "kept", &|_| taskproxy::shell_view::project_value(&app, TAB_KEY).is_some_and(|(_, v)| v == "Coverage"));
        h.get(Role::CheckBox, SHOW_IN_FILES);
        // Its own tabs, along the top until they're put down the side, the one shown kept with the project
        let place = |h: &Harness, name: &str| h.get(Role::Tab, name).rect;
        assert!(place(&h, "Files").min.y < place(&h, "Summary").max.y, "along the top");
        h.click(Role::Button, coverage::VERTICAL);
        until(&mut h, "down the side", &|h| h.query(Role::Button, coverage::HORIZONTAL).is_some());
        assert!(place(&h, "Files").min.y >= place(&h, "Summary").max.y);
        assert!(h.get(Role::CheckBox, SHOW_IN_FILES).rect.min.x >= place(&h, "Files").max.x, "what they show beside them");
        until(&mut h, "kept so", &|_| taskproxy::shell_view::app_value(&app, coverage::VERTICAL_KEY) == true);
        h.click(Role::Tab, "Projects");
        until(&mut h, "Projects kept", &|_| taskproxy::shell_view::project_value(&app, coverage::VIEW_KEY).is_some_and(|(_, v)| v == "Projects"));
        assert!(h.query(Role::CheckBox, SHOW_IN_FILES).is_none(), "one at a time");
        h.click(Role::Tab, "Summary");
        crate::ui::settle(&mut h);
        // Its legend says what Files' colours mean (red read as failing tests, no colour as untested)
        let dump = h.tree().dump();
        for (_, text) in crate::files::LEGEND {
            assert!(dump.contains(text), "{text}: {dump}");
        }
        h.click(Role::Tab, "Tests");
        crate::ui::settle(&mut h);
        h.click(Role::TreeItem, "test_totals");
        until(&mut h, "its runs", &|h| h.tree().dump().contains("assert 0"));
        h.click(Role::Link, "tests/test_cart.py:5");
        crate::ui::settle(&mut h);
        assert_eq!(shell.borrow().native_page, Some(NativePage::Files));
        let open = shell.borrow().files.active.map(|at| shell.borrow().files.tabs[at].path.clone());
        assert_eq!(open.as_deref(), Some("tests/test_cart.py"));
        // Its help is its own
        shell.borrow_mut().go("/tests");
        assert!(shell.borrow().help_of().is_some_and(|(_, parts)| parts.contains(&("", "d/help/tests.md"))));
        assert!(crate::assets::page("d/help/tests.md").is_some());
    }

    /// A test's own buttons: Run runs that test alone, and Last Result, once it has run, opens how it went with its
    /// failure, where Run Again runs it once more. The test run stays in sight as the run's parts come and go above it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_test_is_run_and_its_last_result_opened_from_its_own_row() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("shop");
        std::fs::create_dir_all(root.join("tests")).unwrap();
        std::fs::write(root.join("pytest.ini"), "[pytest]\n").unwrap();
        let names: Vec<String> = (10..50).map(|n| format!("test_n{n}")).collect();
        std::fs::write(root.join("tests/test_cart.py"), names.iter().map(|n| format!("def {n}():\n    assert 0\n")).collect::<String>()).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Shop", "path": path } })).unwrap()).await.unwrap();
        let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        let scripts = Arc::new(Mutex::new(Vec::<String>::new()));
        let ran = scripts.clone();
        let listed: String = names.iter().map(|n| format!("tests/test_cart.py::{n}\n")).collect();
        taskproxy::os::play(&app).pwsh(move |mut call| {
            if call.arg_after("-Command").is_some_and(|c| c.contains("--collect-only")) {
                call.print(&listed);
                return 0;
            }
            let script = std::fs::read_to_string(call.arg_after("-File").unwrap_or_default()).unwrap_or_default();
            let rest = &script[script.find("--junitxml='").unwrap() + "--junitxml='".len()..];
            std::fs::write(&rest[..rest.find('\'').unwrap()], "<testsuites><testsuite><testcase classname=\"tests.test_cart\" name=\"test_n40\" time=\"0.02\"><failure message=\"assert 0\">tests/test_cart.py:62: AssertionError</failure></testcase></testsuite></testsuites>").unwrap();
            ran.lock().unwrap().push(script);
            1
        });
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), Arc::new(|| {}))));
        shell.borrow_mut().go("/tests");
        let page = shell.clone();
        let mut h = Harness::new(move |ui| page.borrow_mut().screen_ui(ui));
        h.set_size(vec2(900.0, 600.0));
        crate::ui::settle(&mut h);
        h.click(Role::Button, FIND);
        crate::ui::settle(&mut h);
        h.click(Role::TreeItem, "tests/test_cart.py");
        crate::ui::settle(&mut h);
        let (run, last) = (format!("{RUN_TEST} test_n40"), format!("{LAST_RESULT} test_n40"));
        let in_sight = |h: &Harness| h.query(Role::Button, &run).is_some_and(|b| b.rect.min.y >= 0.0 && b.rect.max.y <= 600.0);
        for _ in 0..100 {
            // (Not drawn while it's far below what's in view)
            if h.query(Role::Button, &run).is_some_and(|b| b.rect.max.y <= 595.0) {
                break;
            }
            h.scroll_at(vec2(450.0, 400.0), vec2(0.0, -20.0)).step();
        }
        // (At the bottom of the page, where a part's row coming above pushes it out of sight)
        assert!(in_sight(&h) && h.get(Role::Button, &run).rect.max.y > 540.0, "{:?}", h.get(Role::Button, &run).rect);
        assert!(h.get(Role::Button, &last).disabled, "not run yet");
        h.click(Role::Button, &run);
        crate::ui::settle(&mut h);
        {
            let scripts = scripts.lock().unwrap();
            assert_eq!(scripts.len(), 1);
            assert!(scripts[0].contains("test_n40") && !scripts[0].contains("test_n41"), "only that test: {}", scripts[0]);
        }
        h.steps(3);
        assert!(in_sight(&h), "still in sight with the run's parts above: {:?}", h.get(Role::Button, &run).rect);
        // And as more comes above it, a line at a time, each drawn before the next (2026-12-22: scrolled to the view's
        // edge, it could be a ten-thousandth of a point past it, so it was taken as out of sight and left there by what
        // came next, as when a run's part came after its Running was drawn: CI failed on it now and then)
        for lines in 1..=8 {
            shell.borrow_mut().tests.note = Some((vec!["More above."; lines].join("\n"), "info"));
            h.steps(3);
            assert!(in_sight(&h), "{lines} lines above: {:?}", h.query(Role::Button, &run).map(|b| b.rect));
        }
        shell.borrow_mut().tests.note = None;
        h.steps(3);
        // Its last result, with the failure
        h.click(Role::Button, &last);
        crate::ui::settle(&mut h);
        h.pass_time(1.0).steps(2);
        h.get(Role::Dialog, "test_n40");
        assert!(h.tree().dump().contains("assert 0"), "{}", h.tree().dump());
        h.click(Role::Button, RUN_AGAIN);
        crate::ui::settle(&mut h);
        assert!(h.query(Role::Dialog, "test_n40").is_none());
        assert_eq!(scripts.lock().unwrap().len(), 2);
        // Open in Files closes it and opens the test's file
        h.click(Role::Button, &last);
        crate::ui::settle(&mut h);
        h.pass_time(1.0).steps(2);
        h.click(Role::Link, "tests/test_cart.py:62");
        crate::ui::settle(&mut h);
        assert_eq!(shell.borrow().native_page, Some(NativePage::Files));
        assert_eq!(shell.borrow().tests.result, None);
    }

    /// A .NET solution on Microsoft.Testing.Platform (global.json's test runner): a listing that fails shows dotnet's
    /// error, not an empty list; once it lists, its tests show from MTP's listing (found with `--solution`, where
    /// `dotnet test X.slnx` failed at once), and a test project writing no TRX report offers to add it.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_mtp_solutions_tests_are_found_and_a_failed_listing_shows_why() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("shop");
        std::fs::create_dir_all(root.join("tests/Shop.Tests")).unwrap();
        std::fs::write(root.join("Shop.slnx"), "<Solution />").unwrap();
        std::fs::write(root.join("global.json"), r#"{ "test": { "runner": "Microsoft.Testing.Platform" } }"#).unwrap();
        std::fs::write(root.join("tests/Shop.Tests/Shop.Tests.csproj"), r#"<Project Sdk="Microsoft.NET.Sdk.Razor"><ItemGroup><PackageReference Include="Microsoft.NET.Test.Sdk" /><PackageReference Include="NUnit" /><PackageReference Include="NUnit3TestAdapter" /><PackageReference Include="bunit" /></ItemGroup></Project>"#).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Shop", "path": path } })).unwrap()).await.unwrap();
        let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        let builds = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let scripts = Arc::new(Mutex::new(Vec::<String>::new()));
        let (built, ran) = (builds.clone(), scripts.clone());
        let listing = format!("Discovered 2 tests in assembly - {path}/tests/Shop.Tests/bin/Debug/net9.0/Shop.Tests.dll (net9.0|x64)\n  CartTests.Adds\n  CartTests.Totals\n\nDiscovered 2 tests.\n");
        taskproxy::os::play(&app).pwsh(move |mut call| {
            if let Some(command) = call.arg_after("-Command").map(String::from) {
                if !command.contains("--solution 'Shop.slnx' --list-tests") {
                    call.eprint("Specifying a solution for 'dotnet test' should be via '--solution'.\n");
                    return 1;
                }
                if !built.load(std::sync::atomic::Ordering::SeqCst) {
                    call.eprint("tests/Shop.Tests/CartTests.cs(4,1): error CS1002: ; expected\n");
                    return 1;
                }
                call.print(&listing);
                return 0;
            }
            ran.lock().unwrap().push(std::fs::read_to_string(call.arg_after("-File").unwrap_or_default()).unwrap_or_default());
            0
        });
        let shell = Rc::new(RefCell::new(Shell::new(app.clone(), Arc::new(|| {}))));
        shell.borrow_mut().go("/tests");
        let page = shell.clone();
        let mut h = Harness::new(move |ui| page.borrow_mut().screen_ui(ui));
        h.set_size(vec2(900.0, 1400.0));
        crate::ui::settle(&mut h);
        let until = |h: &mut Harness, what: &str, done: &dyn Fn(&Harness) -> bool| {
            let started = std::time::Instant::now();
            while !done(h) {
                assert!(started.elapsed() < std::time::Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        h.click(Role::Button, FIND);
        until(&mut h, "failed", &|h| h.tree().dump().contains(".NET couldn't list its tests: tests/Shop.Tests/CartTests.cs(4,1): error CS1002: ; expected"));
        assert!(!h.tree().dump().contains("Find the tests"), "no empty list under the error");
        builds.store(true, std::sync::atomic::Ordering::SeqCst);
        h.click(Role::Button, FIND);
        until(&mut h, "found", &|h| h.query(Role::TreeItem, ".NET").is_some() && !h.tree().dump().contains("couldn't list"));
        // (Under the solution they were listed through)
        h.click(Role::TreeItem, "Shop.slnx");
        crate::ui::settle(&mut h);
        h.click(Role::TreeItem, "Shop.Tests");
        crate::ui::settle(&mut h);
        h.click(Role::TreeItem, "CartTests");
        crate::ui::settle(&mut h);
        h.get(Role::TreeItem, "Totals");
        // (NUnit writes no TRX of its own: adding Microsoft's runs in Terminals)
        let add = format!("{ADD_TRX} tests/Shop.Tests/Shop.Tests.csproj");
        h.click(Role::Button, &add);
        until(&mut h, "added", &|_| scripts.lock().unwrap().iter().any(|s| s.contains("& dotnet add 'tests/Shop.Tests/Shop.Tests.csproj' package Microsoft.Testing.Extensions.TrxReport")));
    }
}
