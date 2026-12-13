//! The AI Guide (a tab of Tools): help from AI wherever the person is. **Ask** answers a question
//! with the context of where they are (`ai_guide_ask`: the screen shown and its help, the open project's name, the
//! project page shown, and the conversation so far, every known secret value masked). Screens that are set up from
//! a project's files offer their own guided actions, each proposing what to add or change as a `Proposal` the person
//! reviews before anything is saved: Services (`project_services::services_guide`), Parts (`parts::parts_guide`),
//! Triggers (`triggers::triggers_guide`), Agents (`agents::agents_guide`) and Logs (`logs::guide::logs_guide`), with
//! what they share here: reading the project's files short and masked, reading AI's answer defensively, and comparing
//! what it proposes with what's listed now. Every call goes to the `ai-guide` integration, only while it's on in Settings' Use AI For; the guided
//! actions read the project's files, so they need a trusted project too.

use crate::app::AppCtx;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::Path;

/// The integration the AI Guide writes with.
pub const INTEGRATION: &str = "ai-guide";
/// Said when the integration is off.
pub const GUIDE_OFF: &str = "The AI Guide is off: in Settings, open AI, then Use AI For, and turn on AI Guide.";
/// Said when a guided action is asked in a project that isn't trusted.
pub const UNTRUSTED: &str = "Trust the project first: the AI Guide reads its files and sends them to AI.";
/// Said when AI's answer had no list to read.
pub const UNREAD: &str = "AI's answer couldn't be read as suggestions. Try again, or choose another model for the AI Guide in Settings, AI.";

/// The most of one file sent.
pub const MOST_FILE: usize = 2_500;
/// The most sent in all for one guided action.
pub const MOST_CONTEXT: usize = 40_000;
/// The most of a screen's help, or of the page shown, sent with a question.
const MOST_HELP: usize = 12_000;
/// The most of the conversation so far sent with a question, and of one answer kept in it.
const MOST_HISTORY: usize = 12_000;
/// The most characters of a reason kept.
pub const MOST_REASON: usize = 240;
/// How deep in the project files are looked for, and the most looked at.
const DEPTH: usize = 4;
const MOST_WALKED: usize = 20_000;

/// Folders never looked in: dependencies, builds and environments.
pub(crate) const SKIPPED: &[&str] = &[".git", "node_modules", "target", "bin", "obj", "dist", "build", "out", "vendor", ".venv", "venv", "__pycache__", ".idea", ".vs", "packages", ".next", "coverage"];

/// The app's screens AI may link to: their route, name and what they're for.
pub const SCREENS: [(&str, &str, &str); 18] = [
    ("/", "Settings", "projects, AI providers and what AI is used for, the keymap, security key, performance"),
    ("/files", "Files", "the project's files, edited with language servers, previews and Write with AI"),
    ("/git-controller", "Git Controller", "changes, commits, branches, stashes, reviews and maintenance of the project's repositories"),
    ("/repos", "Git Across Repos", "pulling, pushing, branching, committing and running scripts in many projects at once"),
    ("/nav-manager", "Project Navigation", "the project's pages and their menu"),
    ("/logs", "Logs", "the project's log sources, followed live, searched and reported on"),
    ("/parts", "Parts", "one view per app, form or service: its errors, commits, docs, tickets, scripts and code"),
    ("/tasks", "Tasks", "the project's features, problems, solutions, tasks and stories"),
    ("/tests", "Tests", "the project's tests, listed and run by framework, file or test, and their code coverage"),
    ("/setup", "Setup", "what a computer needs to work on the project, checked and installed"),
    ("/services", "Services", "what the project runs while you work on it, started, watched and stopped together"),
    ("/triggers", "Triggers", "scripts that run on their own: on a schedule, files changing, git events, logs, pipelines"),
    ("/agents", "Agents", "AI agents that do the project's recurring tasks with the tools they're given"),
    ("/runbooks", "Runbooks", "pages that walk through an incident step by step"),
    ("/servers", "Servers", "the project's servers and their saved commands over SSH"),
    ("/databases", "Databases", "database connections for a page's query blocks"),
    ("/dependencies", "Dependencies", "the project's packages, their updates and known vulnerabilities"),
    ("/vpn", "VPN", "the project's VPN, which only Task Proxy's own connections use"),
];

/// The first `most` characters of `text`, marked when cut.
pub fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most { text.to_string() } else { text.chars().take(most).collect::<String>() + "\n…(cut)" }
}

/// A text of AI's on one line, cut short.
pub fn one_line(text: &str, most: usize) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= most { line } else { line.chars().take(most).collect::<String>() + "…" }
}

/// An id from a name: lowercase letters, digits and `-`.
pub fn slug(name: &str) -> String {
    let id: String = name.trim().to_lowercase().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    id.split('-').filter(|p| !p.is_empty()).collect::<Vec<_>>().join("-")
}

/// A field of AI's as text: a string trimmed, or a number written out; anything else empty.
pub fn text_of(item: &Value, key: &str) -> String {
    match item.get(key) {
        Some(Value::String(s)) => s.trim().to_string(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// A list of AI's as texts (a single text as one), trimmed and without empties.
pub fn texts_of(item: &Value, key: &str) -> Vec<String> {
    match item.get(key) {
        Some(Value::Array(list)) => list.iter().filter_map(Value::as_str).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
        Some(Value::String(s)) if !s.trim().is_empty() => vec![s.trim().to_string()],
        _ => Vec::new(),
    }
}

/// A port of AI's: a number or a text of one, 1 to 65535.
pub fn port_of(value: Option<&Value>) -> Option<u16> {
    let n = match value? {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }?;
    u16::try_from(n).ok().filter(|p| *p > 0)
}

/// A path AI wrote, as the project's paths are kept (`/` between folders, no `./`): None when it leaves the project.
pub fn project_path(text: &str) -> Option<String> {
    let path = text.trim().replace('\\', "/");
    let path = path.trim_start_matches("./").trim_end_matches('/').to_string();
    (!path.is_empty() && super::project_paths::inside(&path) && !path.starts_with('/')).then_some(path)
}

/// The project's files under `root` (`/` between folders), in folders at most `DEPTH` deep, leaving out what's
/// ignored and dependency or build folders, sorted.
pub fn files_in(root: &Path) -> Vec<String> {
    let walk = ignore::WalkBuilder::new(root)
        .hidden(false)
        .max_depth(Some(DEPTH))
        .filter_entry(|entry| !(entry.file_type().is_some_and(|t| t.is_dir()) && SKIPPED.contains(&entry.file_name().to_string_lossy().as_ref())))
        .build();
    let mut files: Vec<String> = walk
        .flatten()
        .take(MOST_WALKED)
        .filter(|entry| entry.file_type().is_some_and(|t| t.is_file()))
        .filter_map(|entry| entry.path().strip_prefix(root).ok().map(|p| p.to_string_lossy().replace('\\', "/")))
        .collect();
    files.sort();
    files
}

/// The project's PowerShell scripts among `files`.
pub fn scripts_in(files: &[String]) -> Vec<String> {
    files.iter().filter(|f| f.to_lowercase().ends_with(".ps1")).take(80).cloned().collect()
}

/// The script of `scripts` AI meant by `named` (any case, `./` or `\` written), if it's one.
pub fn script_named(scripts: &[String], named: &str) -> Option<String> {
    let named = named.trim().replace('\\', "/");
    let named = named.trim_start_matches("./").trim_start_matches("& ").trim_matches(['\'', '"']);
    scripts.iter().find(|s| s.eq_ignore_ascii_case(named)).cloned()
}

/// The start of a project file, `most` characters at most, with every one of `secrets` masked. None when it can't be
/// read or is over a megabyte.
pub fn read_cut(root: &Path, path: &str, most: usize, secrets: &[String]) -> Option<String> {
    let file = root.join(path);
    // A committed link (or `..`) can point out of the project, at ~/.ssh say, and what's read here goes to AI
    // (2026-12-09: it was read wherever it led).
    crate::common::ensure_inside_root(root, &file).ok()?;
    if std::fs::metadata(&file).map(|m| m.len()).unwrap_or(u64::MAX) > 1_048_576 {
        return None;
    }
    let text = std::fs::read_to_string(file).ok()?;
    Some(super::secrets::redact_text(&cut(&text, most), secrets))
}

/// The JSON list in AI's answer: a fenced block's, else what's between the first `[` and the last `]`, else an
/// object's `key`. None when there's none.
pub fn json_list_in(answer: &str, key: &str) -> Option<Vec<Value>> {
    let as_list = |text: &str| -> Option<Vec<Value>> {
        match serde_json::from_str::<Value>(text.trim()).ok()? {
            Value::Array(items) => Some(items),
            Value::Object(object) => object.get(key).and_then(Value::as_array).cloned(),
            _ => None,
        }
    };
    let fenced = answer.split("```").enumerate().filter(|(i, _)| i % 2 == 1).map(|(_, block)| block.trim_start_matches(|c: char| c.is_ascii_alphanumeric())).find_map(as_list);
    let bracketed = || answer.find('[').zip(answer.rfind(']')).filter(|(start, end)| start < end).and_then(|(start, end)| as_list(&answer[start..=end]));
    let braced = || answer.find('{').zip(answer.rfind('}')).filter(|(start, end)| start < end).and_then(|(start, end)| as_list(&answer[start..=end]));
    fenced.or_else(bracketed).or_else(braced)
}

/// How a suggestion compares with what's listed now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    #[default]
    New,
    Changed,
    Unchanged,
}

/// One thing AI suggested, read and checked as the screen saves it, with why.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Suggested {
    pub item: Value,
    pub reason: String,
}

/// One thing proposed: how it compares, which listed now it changes (`at`), the item as it would be saved, its name,
/// a line of what it is, why, and what changes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Proposed {
    pub status: Status,
    pub at: Option<usize>,
    pub item: Value,
    pub name: String,
    pub summary: String,
    pub reason: String,
    pub changes: Vec<String>,
}

/// What a guided action proposes, against the screen's file as it was when asked (`whole`, its list under `key`).
/// `base` is the hash of the file `whole` was read from, which saving the chosen ones is sent with, so a file changed
/// since is never written over unasked (`whole_files`); for files saved each on its own (agents), `bases` holds each
/// one's by id.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Proposal {
    pub whole: Value,
    pub key: String,
    pub items: Vec<Proposed>,
    pub base: String,
    pub bases: std::collections::BTreeMap<String, String>,
}

impl Proposal {
    /// The proposal against the file read with hash `base`.
    pub fn based(self, base: String) -> Self {
        Self { base, ..self }
    }
}

/// Whether a value AI gave says nothing (so it changes nothing).
fn says_nothing(value: &Value) -> bool {
    match value {
        Value::Null => true,
        Value::Bool(b) => !b,
        Value::String(s) => s.trim().is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
        Value::Number(_) => false,
    }
}

/// A field's name as people read it (`maxSteps`: max steps).
fn field_words(key: &str) -> String {
    let mut words = String::new();
    for c in key.chars() {
        if c.is_uppercase() {
            words.push(' ');
            words.extend(c.to_lowercase());
        } else {
            words.push(c);
        }
    }
    words
}

/// A value as a short line.
fn shown(value: &Value) -> String {
    let text = match value {
        Value::String(s) => s.clone(),
        Value::Null => String::from("none"),
        other => other.to_string(),
    };
    one_line(&text, 60)
}

/// `now` with what `suggested` sets (its id kept; a field AI left empty changes nothing), and what changes.
pub fn merge(now: &Value, suggested: &Value) -> (Value, Vec<String>) {
    let mut merged = now.clone();
    let mut changes = Vec::new();
    let (Some(map), Some(wanted)) = (merged.as_object_mut(), suggested.as_object()) else { return (merged, changes) };
    for (key, value) in wanted {
        if key == "id" || says_nothing(value) {
            continue;
        }
        let before = map.get(key).cloned().unwrap_or(Value::Null);
        // (A name matched in any case is the same name)
        let same_name = key == "name" && before.as_str().zip(value.as_str()).is_some_and(|(a, b)| a.trim().eq_ignore_ascii_case(b.trim()));
        if before != *value && !same_name {
            changes.push(if says_nothing(&before) { format!("{} {}", field_words(key), shown(value)) } else { format!("{} from {} to {}", field_words(key), shown(&before), shown(value)) });
            map.insert(key.clone(), value.clone());
        }
    }
    (merged, changes)
}

/// Each suggestion against the list in `whole` under `key`: new, changed (merged, with what changes) or unchanged,
/// matched by `same`, and shown by its `name` and `summary`.
pub fn compare(whole: Value, key: &str, suggested: Vec<Suggested>, same: impl Fn(&Value, &Value) -> bool, summary: impl Fn(&Value) -> String) -> Proposal {
    let current: Vec<Value> = whole[key].as_array().cloned().unwrap_or_default();
    let mut matched = vec![false; current.len()];
    let mut items = Vec::new();
    for s in suggested {
        let at = current.iter().enumerate().position(|(i, c)| !matched[i] && same(c, &s.item));
        let (status, item, changes) = match at {
            Some(at) => {
                matched[at] = true;
                let (merged, changes) = merge(&current[at], &s.item);
                (if changes.is_empty() { Status::Unchanged } else { Status::Changed }, merged, changes)
            }
            None => (Status::New, s.item, Vec::new()),
        };
        let name = item["name"].as_str().unwrap_or_default().to_string();
        items.push(Proposed { status, at, summary: summary(&item), item, name, reason: s.reason, changes });
    }
    Proposal { whole, key: key.to_string(), items, ..Proposal::default() }
}

/// Whether two named things are the same: the same id, or the same name in any case.
pub fn same_named(a: &Value, b: &Value) -> bool {
    let (id_a, id_b) = (a["id"].as_str().unwrap_or_default(), b["id"].as_str().unwrap_or_default());
    let (name_a, name_b) = (a["name"].as_str().unwrap_or_default().trim(), b["name"].as_str().unwrap_or_default().trim());
    (!id_a.is_empty() && id_a == id_b) || (!name_a.is_empty() && name_a.eq_ignore_ascii_case(name_b))
}

/// The file saved when the proposal is applied: `whole` with each changed one chosen (`take`, by place in `items`) in
/// its place, and the new ones chosen after them.
pub fn applied(proposal: &Proposal, take: &[bool]) -> Value {
    let mut list: Vec<Value> = proposal.whole[&proposal.key].as_array().cloned().unwrap_or_default();
    for (i, item) in proposal.items.iter().enumerate() {
        if !take.get(i).copied().unwrap_or(false) {
            continue;
        }
        match (item.status, item.at) {
            (Status::Changed, Some(at)) if at < list.len() => list[at] = item.item.clone(),
            (Status::New, _) => list.push(item.item.clone()),
            _ => {}
        }
    }
    let mut whole = match &proposal.whole {
        Value::Object(map) => map.clone(),
        _ => Map::new(),
    };
    whole.insert(proposal.key.clone(), Value::Array(list));
    Value::Object(whole)
}

/// The chosen ones when each is saved on its own (an agent's file each): the item, and the id of the one listed now it
/// changes (None for a new one).
pub fn each_applied(proposal: &Proposal, take: &[bool]) -> Vec<(Value, Option<String>)> {
    proposal
        .items
        .iter()
        .enumerate()
        .filter(|(i, item)| take.get(*i).copied().unwrap_or(false) && item.status != Status::Unchanged)
        .map(|(_, item)| {
            let id = match (item.status, item.at) {
                (Status::Changed, Some(at)) => proposal.whole[&proposal.key][at]["id"].as_str().map(String::from),
                _ => None,
            };
            (item.item.clone(), id)
        })
        .collect()
}

/// Whether a guided action can ask AI here: the open project (its folder), trusted, with the AI Guide on.
pub fn ready(app: &AppCtx) -> Result<std::path::PathBuf, String> {
    let root = super::logs::root(app).map_err(|_| String::from("Open a project first."))?;
    if !crate::shell_view::open_project_trusted(app) {
        return Err(String::from(UNTRUSTED));
    }
    if !crate::shell_view::ai_is_on(app, INTEGRATION) {
        return Err(String::from(GUIDE_OFF));
    }
    Ok(root)
}

/// Asks AI, as the AI Guide, with `request` and the project's `context` (already masked).
pub async fn write(app: &AppCtx, request: &str, context: &str) -> Result<String, String> {
    super::ai::integration_write(app, INTEGRATION, request, context).await
}

/// One question and its answer, earlier in the conversation.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Turn {
    pub question: String,
    pub answer: String,
}

/// A question asked in the AI Guide, with where it's asked: the screen's route and title, its help (the app's own
/// text), and the conversation so far.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Ask {
    pub question: String,
    pub history: Vec<Turn>,
    pub route: String,
    pub title: String,
    pub help: String,
}

/// A project page's id from its route (`/` and a UUID), if it's one.
fn page_id(route: &str) -> Option<&str> {
    let id = route.split('?').next()?.strip_prefix('/')?;
    (id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')).then_some(id)
}

/// What AI is told of where the question is asked: the screen and the project, the screen's help, the page shown, and
/// the conversation so far (the newest kept when it's long), every one of `secrets` masked.
pub fn ask_context(project: Option<&str>, ask: &Ask, page: Option<&str>, secrets: &[String]) -> String {
    let mut text = format!("### Where the developer is\n\nScreen: {} ({})\nProject: {}\n\n", one_line(&ask.title, 120), one_line(&ask.route, 200), project.unwrap_or("none open"));
    if !ask.help.trim().is_empty() {
        text.push_str(&format!("### This screen's help\n\n{}\n\n", cut(ask.help.trim(), MOST_HELP)));
    }
    if let Some(page) = page.filter(|p| !p.trim().is_empty()) {
        text.push_str(&format!("### The project page shown\n\n{}\n\n", cut(page.trim(), MOST_HELP)));
    }
    if !ask.history.is_empty() {
        let mut turns: Vec<String> = Vec::new();
        let mut size = 0;
        for turn in ask.history.iter().rev() {
            let one = format!("Developer: {}\n\nYou: {}\n", turn.question.trim(), cut(turn.answer.trim(), 3_000));
            size += one.len();
            if size > MOST_HISTORY {
                break;
            }
            turns.push(one);
        }
        turns.reverse();
        text.push_str(&format!("### The conversation so far\n\n{}\n", turns.join("\n")));
    }
    super::secrets::redact_text(&text, secrets)
}

/// What AI is asked: the question, with the app's screens to link to.
pub fn ask_request(question: &str, secrets: &[String]) -> String {
    let screens: Vec<String> = SCREENS.iter().map(|(route, name, what)| format!("- [{name}]({route}): {what}")).collect();
    let question = super::secrets::redact_text(question.trim(), secrets);
    format!(
        "Answer the developer's question about Task Proxy and this project, from what's below. Link to a screen of Task Proxy by its route when it helps, as a markdown link, such as [Setup](/setup). Task Proxy's screens:\n{}\n\nThe question: {question}",
        screens.join("\n")
    )
}

/// Ask in the AI Guide: the question, with where it's asked (the open project's name, the screen and its help, and
/// the project page shown, read here), sent to the AI Guide's model, secrets masked. Its answer, markdown.
pub async fn ai_guide_ask(app: AppCtx, ask: Ask) -> Result<String, String> {
    if !crate::shell_view::ai_is_on(&app, INTEGRATION) {
        return Err(String::from(GUIDE_OFF));
    }
    if ask.question.trim().is_empty() {
        return Err(String::from("Ask a question first."));
    }
    let project = crate::shell_view::open_project(&app).map(|p| p.name);
    let page = match (page_id(&ask.route), super::logs::root(&app)) {
        // Read as the Pages screen reads it, never through a link out of the project: a remote browser can ask, the
        // project needn't be trusted, and the page goes to AI (2026-12-09: a page linked to ~/.ssh was sent).
        (Some(id), Ok(root)) => {
            let path = format!(".taskproxy/pages/{id}.md");
            crate::app::spawn_blocking(move || super::projects::read_project_file(&root, &path).ok()).await.ok().flatten()
        }
        _ => None,
    };
    let secrets = super::secrets::known_values_now(&app);
    let context = ask_context(project.as_deref(), &ask, page.as_deref(), &secrets);
    write(&app, &ask_request(&ask.question, &secrets), &context).await
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    pub(crate) fn write_file(root: &Path, path: &str, text: &str) {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }

    /// A test app with `root` open as a trusted project, the AI Guide on, and a played command provider that answers
    /// `answer` and keeps what it was sent.
    pub(crate) async fn played(dir: &Path, root: &Path, answer: &'static str) -> (AppCtx, std::sync::Arc<std::sync::Mutex<String>>) {
        let (app, _) = crate::app::tests::test_app(&dir.join("data"));
        let path = root.to_string_lossy().replace('\\', "/");
        {
            let mut open = app.state::<crate::datatypes::CurrentProject>().lock().unwrap();
            open.id = String::from("p1");
            open.path = path.clone();
            open.data.insert(String::from("DB_PASSWORD"), json!("hunter2-very-secret"));
            open.variables = vec![String::from("DB_PASSWORD|secret|")];
        }
        let sent = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let seen = sent.clone();
        crate::os::play(&app).pwsh(move |mut call| {
            *seen.lock().unwrap() = call.read_input();
            call.print(answer);
            0
        });
        let update = super::super::ai::SettingsUpdate {
            providers: vec![super::super::ai::ProviderUpdate { name: "Played".into(), kind: super::super::ai::ProviderKind::Command, command: "llm".into(), models: Some(vec![super::super::ai::AiModel { id: "opus".into(), name: String::new() }]), ..Default::default() }],
        };
        app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.insert(String::from("app-trusted-projects"), json!([path]));
        super::super::ai::ai_save_settings(app.clone(), update).await.unwrap();
        (app, sent)
    }

    /// Turns the AI Guide on.
    pub(crate) fn guide_on(app: &AppCtx) {
        app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.insert(String::from("app-ai-integrations"), json!({ INTEGRATION: true }));
    }

    #[test]
    fn answers_are_read_defensively() {
        assert_eq!(json_list_in("Sure:\n```json\n[{\"a\":1}]\n```", "x"), Some(vec![json!({ "a": 1 })]));
        assert_eq!(json_list_in("Here: [1, 2] done", "x"), Some(vec![json!(1), json!(2)]));
        assert_eq!(json_list_in("{\"services\": [{\"a\":1}]}", "services"), Some(vec![json!({ "a": 1 })]));
        assert_eq!(json_list_in("Nothing to suggest.", "services"), None);
        assert_eq!(slug("  My API (v2) "), "my-api-v2");
        assert_eq!(port_of(Some(&json!("5432"))), Some(5432));
        assert_eq!(port_of(Some(&json!(70000))), None);
        assert_eq!(project_path("./src\\app/"), Some(String::from("src/app")));
        assert_eq!(project_path("../outside"), None);
        assert_eq!(project_path("/etc"), None);
        assert_eq!(script_named(&[String::from("scripts/Run.ps1")], "./scripts/run.ps1"), Some(String::from("scripts/Run.ps1")));
        assert_eq!(texts_of(&json!({ "a": "one" }), "a"), vec!["one"]);
    }

    #[test]
    fn suggestions_are_compared_and_applied_as_chosen() {
        let whole = json!({ "services": [{ "id": "api", "name": "API", "run": "dotnet run", "port": 5000 }, { "id": "web", "name": "Web", "run": "npm run dev" }], "compose": false });
        let s = |v: Value| Suggested { item: v, reason: String::from("why") };
        let proposal = compare(whole.clone(), "services", vec![s(json!({ "id": "api", "name": "API", "run": "dotnet run", "port": 5001, "after": [] })), s(json!({ "id": "x", "name": "web", "run": "npm run dev" })), s(json!({ "id": "db", "name": "Database", "run": "docker compose up db" }))], same_named, |v| v["run"].as_str().unwrap_or_default().to_string());
        let summary: Vec<(Status, Option<usize>)> = proposal.items.iter().map(|p| (p.status, p.at)).collect();
        assert_eq!(summary, vec![(Status::Changed, Some(0)), (Status::Unchanged, Some(1)), (Status::New, None)]);
        assert_eq!(proposal.items[0].changes, vec!["port from 5000 to 5001"]);
        assert_eq!(proposal.items[2].summary, "docker compose up db");
        let all = applied(&proposal, &[true, true, true]);
        assert_eq!(all, json!({ "services": [{ "id": "api", "name": "API", "run": "dotnet run", "port": 5001 }, { "id": "web", "name": "Web", "run": "npm run dev" }, { "id": "db", "name": "Database", "run": "docker compose up db" }], "compose": false }));
        assert_eq!(applied(&proposal, &[false, true, false]), whole, "nothing chosen: as it was");
        let each = each_applied(&proposal, &[true, true, true]);
        assert_eq!(each.iter().map(|(_, id)| id.clone()).collect::<Vec<_>>(), vec![Some(String::from("api")), None], "unchanged ones aren't saved");
    }

    #[test]
    fn a_questions_context_says_where_it_is_asked_with_secrets_masked() {
        let ask = Ask {
            question: String::from("How do I add a service?"),
            history: vec![Turn { question: String::from("What is this screen?"), answer: String::from("It lists services.") }],
            route: String::from("/services"),
            title: String::from("Services"),
            help: String::from("Add Service opens a dialog. The token hunter2-very-secret"),
        };
        let context = ask_context(Some("Shop"), &ask, Some("A page"), &[String::from("hunter2-very-secret")]);
        assert!(context.contains("Screen: Services (/services)") && context.contains("Project: Shop") && context.contains("Add Service opens a dialog") && context.contains("### The project page shown\n\nA page"), "{context}");
        assert!(context.contains("Developer: What is this screen?") && context.contains("You: It lists services."), "{context}");
        assert!(!context.contains("hunter2"), "{context}");
        let request = ask_request("Where is hunter2-very-secret used?", &[String::from("hunter2-very-secret")]);
        assert!(request.contains("[Setup](/setup)") && request.contains("[Agents](/agents)") && !request.contains("hunter2"), "{request}");
        assert_eq!(page_id("/0f8e2a51-1111-4c2f-8ce7-08e5963ebe92"), Some("0f8e2a51-1111-4c2f-8ce7-08e5963ebe92"));
        assert_eq!(page_id("/services"), None);
    }

    /// Asking: refused with the AI Guide off; otherwise the question goes with the screen, its help and the project page
    /// shown (read from the project), secrets masked, and the answer comes back.
    #[tokio::test]
    async fn a_question_is_sent_with_where_it_is_asked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        let id = "0f8e2a51-1111-4c2f-8ce7-08e5963ebe92";
        write_file(&root, &format!(".taskproxy/pages/{id}.md"), "---\ntitle: \"Deploying\"\n---\n\nUse hunter2-very-secret to deploy.\n");
        let (app, sent) = played(dir.path(), &root, "Open [Services](/services) and choose **Add Service**.").await;
        let ask = Ask { question: String::from("How do I deploy?"), route: format!("/{id}"), title: String::from("Deploying"), help: String::from("Pages hold steps."), ..Default::default() };
        assert_eq!(ai_guide_ask(app.clone(), ask.clone()).await.unwrap_err(), GUIDE_OFF);
        guide_on(&app);
        let answer = ai_guide_ask(app.clone(), ask).await.unwrap();
        assert_eq!(answer, "Open [Services](/services) and choose **Add Service**.");
        let prompt = sent.lock().unwrap().clone();
        assert!(prompt.contains("Task Proxy's AI Guide") && prompt.contains("How do I deploy?") && prompt.contains("Screen: Deploying") && prompt.contains("Project: shop") && prompt.contains("Pages hold steps.") && prompt.contains("Use *** to deploy."), "{prompt}");
        assert!(!prompt.contains("hunter2"), "{prompt}");
    }

    /// A page committed as a link to a file out of the project isn't read or sent to AI (2026-12-09: it was).
    #[cfg(unix)]
    #[tokio::test]
    async fn a_page_linked_out_of_the_project_is_not_sent() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        write_file(dir.path(), "outside/id_key", "PRIVATE-KEY-TEXT");
        let id = "0f8e2a51-1111-4c2f-8ce7-08e5963ebe92";
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("outside/id_key"), root.join(format!(".taskproxy/pages/{id}.md"))).unwrap();
        let (app, sent) = played(dir.path(), &root, "An answer.").await;
        guide_on(&app);
        let ask = Ask { question: String::from("What is this?"), route: format!("/{id}"), title: String::from("Page"), ..Default::default() };
        assert_eq!(ai_guide_ask(app.clone(), ask).await.unwrap(), "An answer.");
        let prompt = sent.lock().unwrap().clone();
        assert!(prompt.contains("What is this?") && !prompt.contains("PRIVATE-KEY-TEXT"), "{prompt}");
    }

    /// A project file read for a guided action is never read through a link (or `..`) out of the project.
    #[cfg(unix)]
    #[test]
    fn a_file_read_for_ai_stays_in_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        write_file(dir.path(), "outside/id_key", "PRIVATE-KEY-TEXT");
        write_file(&root, "package.json", "{}");
        std::os::unix::fs::symlink(dir.path().join("outside/id_key"), root.join("linked.json")).unwrap();
        assert_eq!(read_cut(&root, "package.json", 100, &[]), Some(String::from("{}")));
        assert_eq!(read_cut(&root, "linked.json", 100, &[]), None);
        assert_eq!(read_cut(&root, "../outside/id_key", 100, &[]), None);
    }
}
