//! Telling the team what happened, through a Slack, Microsoft Teams or Discord incoming webhook: a commit pushed
//! (its message, branch, tickets and link), a script finishing or failing (the end of its output, with every
//! secret known masked; a trigger's runs are scripts too, named `Trigger: …`), an agent's job ending, and a watched
//! log pattern found. Set per project on each computer (`_teamNotify` in the project's values here, never
//! committed), so each computer chooses whether it sends and a team isn't told twice; the webhook's address is a
//! secret variable's value, named in the settings, never kept with them.

use crate::app::AppCtx;
use crate::datatypes::{CurrentProject, SharedAppData};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::time::Duration;

/// Where a project keeps, on this computer, what it sends and where.
pub const SETTINGS_KEY: &str = "_teamNotify";
/// The most lines of a script's output sent.
const TAIL_LINES: usize = 12;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NotifySettings {
    /// This computer sends.
    pub on: bool,
    /// `slack`, `teams` or `discord`.
    pub kind: String,
    /// The variable whose value is the webhook's address.
    pub webhook: String,
    pub commits: bool,
    pub failures: bool,
    /// Every script finishing, not only failing.
    pub finishes: bool,
    /// Agents' jobs ending (done, failed or stopped).
    pub agents: bool,
    /// A watched pattern found in the logs.
    pub log_alerts: bool,
    /// A runbook's run finished (Finish Runbook), with how many of its steps were done.
    pub runbooks: bool,
    /// A CI pipeline of one of the project's repos finishing (failed or passed), seen by this computer.
    pub pipelines: bool,
    /// The team's own wording for each message (`commit`, `run`, `agent`, `log`; see `FIELDS`), Task Proxy's when
    /// empty. `{name}` is a field of the message, else a project or global variable's value (secrets masked).
    pub messages: std::collections::BTreeMap<String, String>,
}

/// Each message's fields, as `{name}` in its wording, and Task Proxy's own wording.
pub const FIELDS: [(&str, &[&str], &str); 6] = [
    ("commit", &["project", "branch", "message", "tickets", "url"], "{project}: a commit was pushed to {branch}{tickets}: {message}{url}"),
    ("run", &["project", "name", "result", "output"], "{project}: {name} {result}.{output}"),
    ("agent", &["project", "agent", "result", "text"], "{project}: the agent {agent} {result}.{text}"),
    ("log", &["project", "line"], "{project}: a watched pattern was found in the logs.\n{line}"),
    ("runbook", &["project", "runbook", "done", "steps"], "{project}: the runbook {runbook} was run: {done} of {steps} steps done."),
    ("pipeline", &["project", "repo", "service", "result", "url"], "{project}{repo}: {service} {result}.\n{url}"),
];

/// `template` (else Task Proxy's wording for `kind`) with each `{field}` filled, and any other `{VARIABLE}` with the
/// variable it names (`variable_names::find`).
pub fn render(kind: &str, template: Option<&str>, fields: &[(&str, String)], values: &super::variable_names::Scopes) -> String {
    let default = FIELDS.iter().find(|(k, _, _)| *k == kind).map(|(_, _, d)| *d).unwrap_or_default();
    let text = template.map(str::trim).filter(|t| !t.is_empty()).unwrap_or(default);
    // (One pass over the wording: a field's value, as a commit message, is never read for names again, or a message
    // saying `{deploy_url}` would send that value to the channel)
    static TOKEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\{([A-Za-z0-9_.-]+)\}").expect("a token"));
    // (A variable named as Web UI names them: `{TEAM_CHANNEL}` finds `teamChannel` too; never the app's own keys)
    TOKEN
        .replace_all(text, |found: &regex::Captures| {
            if let Some((_, value)) = fields.iter().find(|(name, _)| *name == &found[1]) {
                return value.clone();
            }
            super::variable_names::find(&found[1], values)
                .map(|f| f.text())
                .unwrap_or_else(|| found[0].to_string())
        })
        .into_owned()
}


/// Task Proxy's own wording for `kind`, with its fields filled: it names no variables.
fn in_own_words(kind: &str, fields: &[(&str, String)]) -> String {
    let none = std::collections::HashMap::new();
    render(kind, None, fields, &super::variable_names::Scopes { page: &Map::new(), project: &none, global: &none })
}

/// A message as each service's webhook takes it.
pub fn payload(kind: &str, text: &str) -> Value {
    match kind {
        "discord" => json!({ "content": text.chars().take(1900).collect::<String>() }),
        "teams" => json!({ "text": text.replace('\n', "  \n") }),
        _ => json!({ "text": text }),
    }
}

/// A pushed commit's fields.
pub fn commit_fields(project: &str, branch: &str, message: &str, tickets: &[String], url: Option<&str>) -> Vec<(&'static str, String)> {
    let first = message.lines().next().unwrap_or_default();
    let tickets = if tickets.is_empty() { String::new() } else { format!(" ({})", tickets.join(", ")) };
    let link = url.map(|u| format!("\n{u}")).unwrap_or_default();
    vec![("project", project.to_string()), ("branch", branch.to_string()), ("message", first.to_string()), ("tickets", tickets), ("url", link)]
}

/// What a pushed commit says.
pub fn commit_text(project: &str, branch: &str, message: &str, tickets: &[String], url: Option<&str>) -> String {
    in_own_words("commit", &commit_fields(project, branch, message, tickets, url))
}

/// The last lines of a run's output, its terminal's colours and cursor moves left out.
pub fn tail(output: &str) -> String {
    static ESCAPES: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07|\r").expect("escapes"));
    let clean = ESCAPES.replace_all(output, "");
    let lines: Vec<&str> = clean.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(TAIL_LINES)..].join("\n")
}

/// A finished run's fields: failed (with its exit code) or finished, and the end of its output.
pub fn run_fields(project: &str, terminal: &str, exit: Option<i64>, output_tail: &str) -> Vec<(&'static str, String)> {
    let said = match exit {
        Some(0) => String::from("finished"),
        Some(code) => format!("failed (exit code {code})"),
        None => String::from("stopped"),
    };
    let body = if output_tail.is_empty() { String::new() } else { format!("\n```\n{output_tail}\n```") };
    vec![("project", project.to_string()), ("name", terminal.to_string()), ("result", said), ("output", body)]
}

/// What a finished run says.
pub fn run_text(project: &str, terminal: &str, exit: Option<i64>, output_tail: &str) -> String {
    in_own_words("run", &run_fields(project, terminal, exit, output_tail))
}

/// An agent's job that ended: done, failed or stopped, and its result's start.
pub fn agent_fields(project: &str, agent: &str, state: &str, result: &str) -> Vec<(&'static str, String)> {
    let said = match state {
        "done" => "finished",
        "stopped" => "was stopped",
        _ => "failed",
    };
    let result: String = result.trim().chars().take(600).collect();
    let body = if result.is_empty() { String::new() } else { format!("\n{result}") };
    vec![("project", project.to_string()), ("agent", agent.to_string()), ("result", said.to_string()), ("text", body)]
}

/// What an agent's job that ended says.
pub fn agent_text(project: &str, agent: &str, state: &str, result: &str) -> String {
    in_own_words("agent", &agent_fields(project, agent, state, result))
}

/// A message as the project's settings word it, filled.
fn worded(app: &AppCtx, settings: &NotifySettings, kind: &str, fields: &[(&'static str, String)]) -> String {
    let fields: Vec<(&str, String)> = fields.iter().map(|(name, value)| (*name, quiet(&settings.kind, value))).collect();
    // (The open project's variables, then the global ones: a message has no page)
    let (project, global) = crate::shell_view::variable_values(app);
    render(kind, settings.messages.get(kind).map(String::as_str), &fields, &super::variable_names::Scopes { page: &Map::new(), project: &project, global: &global })
}

/// A field's value (a commit message, a run's output) as text the service shows and never acts on: Slack reads
/// `<!channel>` and Discord `@everyone` as calls to the whole channel. The wording itself may still call them.
pub fn quiet(service: &str, value: &str) -> String {
    match service {
        "slack" => value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;"),
        "discord" => value.replace("@everyone", "@\u{200b}everyone").replace("@here", "@\u{200b}here").replace("<@", "<\u{200b}@"),
        _ => value.to_string(),
    }
}

/// The open project's settings, and the webhook's address from the variable they name (project, then global).
fn settings_and_url(app: &AppCtx) -> Option<(NotifySettings, String, String, String)> {
    let (settings, project_id, url_project) = {
        let project = app.state::<CurrentProject>().lock().ok()?;
        let settings: NotifySettings = serde_json::from_value(project.data.get(SETTINGS_KEY)?.clone()).ok()?;
        let url = project.data.get(&settings.webhook).and_then(Value::as_str).map(String::from);
        (settings, project.id.clone(), url)
    };
    let url = url_project.or_else(|| app.state::<SharedAppData>().lock().ok()?.data.get(&settings.webhook).and_then(Value::as_str).map(String::from))?;
    let name = crate::shell_view::open_project(app).map(|p| p.name).unwrap_or_default();
    Some((settings, url, project_id, name))
}

/// Sends `text` to the webhook, with every secret value known masked.
async fn send(app: &AppCtx, kind: &str, url: &str, text: &str) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err(String::from("The webhook's address needs https://."));
    }
    let text = crate::services::secrets::redact_text(text, &crate::services::secrets::known_values_now(app));
    let body = payload(kind, &text).to_string().into_bytes();
    let send = crate::os::HttpSend { method: String::from("POST"), url: url.to_string(), headers: vec![(String::from("Content-Type"), String::from("application/json"))], body, most: 64 * 1024, timeout: Duration::from_secs(20), via: None, trust_cert: false };
    // (Why it couldn't be sent names the address asked, which is the channel's key whether or not its variable is
    // marked secret: it's never said, here or to a browser)
    let reply = crate::os::of(app).http_send(send).await.map_err(|err| without_address(&err, url))?;
    if (200..300).contains(&reply.status) { Ok(()) } else { Err(format!("The webhook answered {}.", reply.status)) }
}

/// `err` without the webhook's address, as given or as the HTTP client writes it back (its host in lower case, a
/// default port dropped, a path's spaces escaped).
fn without_address(err: &str, url: &str) -> String {
    let mut said = err.replace(url, "the webhook's address");
    if let Ok(parsed) = url::Url::parse(url) {
        said = said.replace(parsed.as_str(), "the webhook's address");
        // (Its path and query alone are the key too)
        let key = &parsed[url::Position::BeforePath..];
        if key.len() > 1 {
            said = said.replace(key, "/…");
        }
    }
    said
}

/// The event a failed send is said in, as an alert of the app's: `{ "text" }`.
pub const SEND_FAILED: &str = "team-notify-failed";

/// The service's name, as the person chose it in Settings.
fn service_name(kind: &str) -> &str {
    match kind {
        "slack" => "Slack",
        "teams" => "Microsoft Teams",
        "discord" => "Discord",
        other => other,
    }
}

/// Sends `text` for something that happened (`what`: "a commit", ...), and when it can't be sent says so in an alert,
/// naming the channel and why, every time (2026-12-09: the error was dropped, so a revoked webhook failed silently
/// for good).
async fn send_or_say(app: &AppCtx, settings: &NotifySettings, webhook: &str, what: &str, text: &str) {
    if let Err(err) = send(app, &settings.kind, webhook, text).await {
        let text = format!("Team Notifications couldn't tell {} (the webhook in {}) of {what}: {err}", service_name(&settings.kind), settings.webhook);
        crate::events::send(app, SEND_FAILED, json!({ "text": crate::services::secrets::redact_text(&text, &crate::services::secrets::known_values_now(app)) }));
    }
}

/// A commit of the open project was pushed: said when it's set to send commits.
pub async fn commit_pushed(app: &AppCtx, branch: &str, message: &str, tickets: &[String], url: Option<&str>) {
    let Some((settings, webhook, _, project)) = settings_and_url(app) else { return };
    if settings.on && settings.commits {
        send_or_say(app, &settings, &webhook, "a commit pushed", &worded(app, &settings, "commit", &commit_fields(&project, branch, message, tickets, url))).await;
    }
}

/// A run of the open project ended: said when it failed and failures are sent, or always when every finish is.
pub async fn run_ended(app: &AppCtx, project_id: &str, terminal: &str, exit: Option<i64>) {
    let Some((settings, webhook, open_id, project)) = settings_and_url(app) else { return };
    let failed = exit != Some(0);
    if !settings.on || open_id != project_id || !(settings.finishes || (failed && settings.failures)) {
        return;
    }
    let output = app.state::<super::runs::Runs>().lock().ok().and_then(|r| r.output(project_id, terminal, None, None)).map(|o| o.data).unwrap_or_default();
    send_or_say(app, &settings, &webhook, &format!("{terminal} ending"), &worded(app, &settings, "run", &run_fields(&project, terminal, exit, &tail(&output)))).await;
}

/// An agent's job in the project at `root` ended: said when agents are set to send, and `root` is the open project.
pub async fn agent_ended(app: &AppCtx, root: &str, agent: &str, state: &str, result: &str) {
    let open = app.state::<CurrentProject>().lock().map(|p| p.path.replace('\\', "/")).unwrap_or_default();
    if open != root.replace('\\', "/") {
        return;
    }
    let Some((settings, webhook, _, project)) = settings_and_url(app) else { return };
    if settings.on && settings.agents {
        send_or_say(app, &settings, &webhook, &format!("the agent {agent} ending"), &worded(app, &settings, "agent", &agent_fields(&project, agent, state, result))).await;
    }
}

/// A watched pattern was found in the open project's logs (`text`, the source and the line): said when log alerts
/// are set to send.
pub async fn log_alert(app: AppCtx, text: String) -> Result<(), String> {
    let Some((settings, webhook, _, project)) = settings_and_url(&app) else { return Ok(()) };
    if settings.on && settings.log_alerts {
        let line: String = text.chars().take(1000).collect();
        send(&app, &settings.kind, &webhook, &worded(&app, &settings, "log", &[("project", project), ("line", line)])).await?;
    }
    Ok(())
}

/// Whether the open project's settings here send `what` (`pipelines`, ...), with somewhere to send it.
pub fn wants(app: &AppCtx, what: &str) -> bool {
    settings_and_url(app).is_some_and(|(settings, _, _, _)| settings.on && serde_json::to_value(&settings).ok().and_then(|v| v.get(what).and_then(Value::as_bool)).unwrap_or(false))
}

/// A CI pipeline of the open project finished: said when pipelines are set to send.
pub async fn pipeline_finished(app: &AppCtx, repo: &str, state: &str, service: &str, url: &str) {
    let Some((settings, webhook, _, project)) = settings_and_url(app) else { return };
    if settings.on && settings.pipelines {
        let fields = [("project", project), ("repo", if repo.is_empty() { String::new() } else { format!(" ({repo})") }), ("service", service.to_string()), ("result", String::from(if state == "failure" { "failed" } else { "passed" })), ("url", url.to_string())];
        send_or_say(app, &settings, &webhook, "a pipeline finishing", &worded(app, &settings, "pipeline", &fields)).await;
    }
}

/// A runbook's run of the open project finished: said when runbooks are set to send.
pub async fn runbook_finished(app: &AppCtx, title: &str, done: usize, steps: usize) {
    let Some((settings, webhook, _, project)) = settings_and_url(app) else { return };
    if settings.on && settings.runbooks {
        let fields = [("project", project), ("runbook", title.to_string()), ("done", done.to_string()), ("steps", steps.to_string())];
        send_or_say(app, &settings, &webhook, &format!("the runbook {title} finishing"), &worded(app, &settings, "runbook", &fields)).await;
    }
}

/// Sends `text` to the open project's channel (a runbook step's message, as the person wrote or checked it), with
/// every secret masked; refused when the project has no channel set up, or it's turned off.
pub async fn team_notify_send(app: AppCtx, text: String) -> Result<(), String> {
    let (settings, webhook, _, _) = settings_and_url(&app).ok_or_else(|| String::from("Set up Team Notifications for this project first (Settings, Team Notifications)."))?;
    if !settings.on {
        return Err(String::from("Team Notifications are off for this project."));
    }
    let text: String = text.trim().chars().take(4000).collect();
    if text.is_empty() {
        return Err(String::from("Write the message first."));
    }
    send(&app, &settings.kind, &webhook, &text).await
}

/// Sends a test message with the open project's settings: what went wrong, if anything.
pub async fn team_notify_test(app: AppCtx) -> Result<(), String> {
    let (settings, webhook, _, project) = settings_and_url(&app).ok_or_else(|| String::from("Choose the variable holding the webhook's address, and give it a value, first."))?;
    send(&app, &settings.kind, &webhook, &format!("{project}: Task Proxy can tell this channel what happens.")).await
}

/// How many runs that ended are remembered, so each is said once.
const SAID_RUNS: usize = 256;

/// The run a `run-changed` event says ended (its project, terminal and exit code), once: a finished run's event comes
/// again when its output is cleared, which isn't another end, so the runs said are kept in `said` (the latest few).
fn run_end(said: &mut std::collections::VecDeque<u64>, payload: &Value) -> Option<(String, String, Option<i64>)> {
    if payload["run"]["status"] != "Finished" {
        return None;
    }
    let run = payload["run"]["run"].as_u64()?;
    if said.contains(&run) {
        return None;
    }
    said.push_back(run);
    if said.len() > SAID_RUNS {
        said.pop_front();
    }
    Some((payload["projectId"].as_str().unwrap_or_default().to_string(), payload["terminalId"].as_str().unwrap_or_default().to_string(), payload["run"]["exitCode"].as_i64()))
}

/// Hears runs end, while the app runs.
pub fn watch(app: &AppCtx) {
    let heard = app.clone();
    let said = std::sync::Mutex::new(std::collections::VecDeque::new());
    crate::events::listen(app, move |event, payload| {
        if event != "run-changed" {
            return;
        }
        let Some((project, terminal, exit)) = said.lock().ok().and_then(|mut said| run_end(&mut said, payload)) else { return };
        let app = heard.clone();
        crate::app::spawn(async move { run_ended(&app, &project, &terminal, exit).await });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Variables as a message's wording finds them: these as the project's.
    fn scopes(values: &[(&str, Value)]) -> (Map<String, Value>, std::collections::HashMap<String, Value>, std::collections::HashMap<String, Value>) {
        (Map::new(), values.iter().map(|(k, v)| (k.to_string(), v.clone())).collect(), std::collections::HashMap::new())
    }

    #[test]
    fn a_fields_value_is_never_read_for_names_or_calls_to_everyone() {
        let (page, project, global) = scopes(&[("deployUrl", json!("https://internal.example/deploy")), ("branch", json!("not this"))]);
        let values = super::super::variable_names::Scopes { page: &page, project: &project, global: &global };
        let fields = vec![("branch", String::from("main")), ("message", String::from("Use {DEPLOY_URL} and {branch}"))];
        let said = render("commit", Some("{branch}: {message} via {deployUrl}"), &fields, &values);
        assert_eq!(said, "main: Use {DEPLOY_URL} and {branch} via https://internal.example/deploy");
        // (Two spelled alike are each found by their own name)
        let (page, project, global) = scopes(&[("adminPW", json!("one")), ("admin_pw", json!("two"))]);
        let alike = super::super::variable_names::Scopes { page: &page, project: &project, global: &global };
        assert_eq!(render("commit", Some("{admin_pw} {adminPW}"), &fields, &alike), "two one");
        assert_eq!(quiet("slack", "<!channel> a & b"), "&lt;!channel&gt; a &amp; b");
        assert_eq!(quiet("discord", "@everyone look <@12>"), "@\u{200b}everyone look <\u{200b}@12>");
        assert_eq!(quiet("teams", "@everyone"), "@everyone");
    }

    /// A run's end is said once: clearing a finished run's output sends its `run-changed` (still Finished) again,
    /// which sent the channel the same failure a second time.
    #[test]
    fn a_runs_end_is_said_once_however_often_its_change_comes() {
        let mut said = std::collections::VecDeque::new();
        let ended = |run: u64, cleared: u64| json!({ "projectId": "p1", "terminalId": "Deploy", "run": { "status": "Finished", "exitCode": 2, "run": run, "cleared": cleared } });
        assert_eq!(run_end(&mut said, &ended(7, 0)), Some((String::from("p1"), String::from("Deploy"), Some(2))));
        assert_eq!(run_end(&mut said, &ended(7, 1)), None, "its output cleared");
        assert!(run_end(&mut said, &json!({ "run": { "status": "Running", "run": 8 } })).is_none());
        assert!(run_end(&mut said, &ended(8, 1)).is_some(), "the terminal's next run");
    }

    #[test]
    fn messages_are_written_for_each_service() {
        assert_eq!(payload("slack", "a"), json!({ "text": "a" }));
        assert_eq!(payload("discord", "a"), json!({ "content": "a" }));
        assert_eq!(payload("teams", "a\nb"), json!({ "text": "a  \nb" }));
        assert_eq!(commit_text("Shop", "main", "PROJ-1 Fix the login\n\nMore", &[String::from("PROJ-1")], Some("https://x/commit/1")), "Shop: a commit was pushed to main (PROJ-1): PROJ-1 Fix the login\nhttps://x/commit/1");
        assert_eq!(tail("\x1b[31mred\x1b[0m\r\n\nline 2\n"), "red\nline 2");
        assert_eq!(run_text("Shop", "Build", Some(1), "boom"), "Shop: Build failed (exit code 1).\n```\nboom\n```");
        assert_eq!(run_text("Shop", "Build", Some(0), ""), "Shop: Build finished.");
        assert_eq!(agent_text("Shop", "Recent changes", "done", " Three commits. "), "Shop: the agent Recent changes finished.\nThree commits.");
        assert_eq!(agent_text("Shop", "Triage", "failed", ""), "Shop: the agent Triage failed.");
        // The team's wording: the message's fields, then variables
        let fields = commit_fields("Shop", "main", "Fix the login", &[], None);
        let (page, project, global) = scopes(&[("teamChannel", json!("#shop"))]);
        let values = super::super::variable_names::Scopes { page: &page, project: &project, global: &global };
        assert_eq!(render("commit", Some(":rocket: {branch} — {message} ({TEAM_CHANNEL})"), &fields, &values), ":rocket: main — Fix the login (#shop)");
        assert_eq!(render("commit", Some("  "), &fields, &values), "Shop: a commit was pushed to main: Fix the login", "empty: Task Proxy's");
    }

    /// A send that fails (a revoked webhook) is said in an alert naming the channel and why, every time, for each
    /// kind of message (2026-12-09: the errors were dropped).
    #[tokio::test]
    async fn a_failed_send_is_said_in_an_alert_every_time() {
        let dir = tempfile::tempdir().unwrap();
        let (app, host) = crate::app::tests::test_app(dir.path());
        let hook = "https://hooks.slack.example.com/services/T1/B2/revoked";
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.id = String::from("p1");
            project.path = dir.path().to_string_lossy().to_string();
            project.data.insert(String::from("slack_hook"), json!(hook));
            project.variables = vec![String::from("slack_hook|secret|")];
            project.data.insert(String::from(SETTINGS_KEY), json!({ "on": true, "kind": "slack", "webhook": "slack_hook", "commits": true, "failures": true, "agents": true, "pipelines": true, "runbooks": true }));
        }
        let played = crate::os::play(&app);
        played.reply(hook, crate::os::HttpReply { status: 410, ..Default::default() });
        let said = || host.events.lock().unwrap().iter().filter(|e| e.0 == SEND_FAILED).map(|e| e.1["text"].as_str().unwrap_or_default().to_string()).collect::<Vec<_>>();
        commit_pushed(&app, "main", "Fix", &[], None).await;
        commit_pushed(&app, "main", "Fix again", &[], None).await;
        run_ended(&app, "p1", "Deploy", Some(2)).await;
        agent_ended(&app, &dir.path().to_string_lossy(), "Triage", "failed", "").await;
        pipeline_finished(&app, "", "failure", "GitHub Actions", "https://ci/1").await;
        runbook_finished(&app, "Release", 1, 3).await;
        let said = said();
        assert_eq!(said.len(), 6, "{said:?}");
        assert!(said.iter().all(|t| t.contains("Slack") && t.contains("slack_hook") && t.contains("410") && !t.contains("revoked")), "{said:?}");
        assert!(said[2].contains("Deploy") && said[3].contains("Triage") && said[5].contains("Release"), "{said:?}");
    }

    /// The address is left out of an error however the HTTP client writes it back: its host's case changed, its
    /// default port dropped, or its path alone.
    #[test]
    fn a_webhooks_address_is_left_out_however_its_written_back() {
        let key = "k".repeat(12);
        let url = format!("https://Hooks.Example.com:443/services/T1/B2/{key}");
        let said = format!("Could not reach {url}: error sending request for url (https://hooks.example.com/services/T1/B2/{key}); see /services/T1/B2/{key}");
        let hidden = without_address(&said, &url);
        assert!(!hidden.contains(&key) && !hidden.contains("ooks.") && hidden.contains("the webhook's address"), "{hidden}");
    }

    /// A webhook that can't be reached is said without its address, which is the channel's key, even when its
    /// variable isn't marked secret.
    #[tokio::test]
    async fn a_webhook_that_cant_be_reached_is_never_named() {
        let dir = tempfile::tempdir().unwrap();
        let (app, host) = crate::app::tests::test_app(dir.path());
        let hook = format!("https://hooks.slack.example.com/services/T1/B2/{}", "k".repeat(12));
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.id = String::from("p1");
            project.path = dir.path().to_string_lossy().to_string();
            project.data.insert(String::from("slack_hook"), json!(hook));
            project.data.insert(String::from(SETTINGS_KEY), json!({ "on": true, "kind": "slack", "webhook": "slack_hook", "commits": true, "logAlerts": true }));
        }
        // (Nothing answers the address on the played computer)
        crate::os::play(&app);
        for failed in [team_notify_test(app.clone()).await.unwrap_err(), team_notify_send(app.clone(), String::from("Deployed")).await.unwrap_err(), log_alert(app.clone(), String::from("app.log: ERROR")).await.unwrap_err()] {
            assert!(failed.contains("the webhook's address") && !failed.contains("kkkk") && !failed.contains("hooks.slack"), "{failed}");
        }
        commit_pushed(&app, "main", "Fix", &[], None).await;
        let said: Vec<String> = host.events.lock().unwrap().iter().filter(|e| e.0 == SEND_FAILED).map(|e| e.1["text"].as_str().unwrap_or_default().to_string()).collect();
        assert!(said.len() == 1 && !said[0].contains("kkkk") && !said[0].contains("hooks.slack"), "{said:?}");
    }

    /// A runbook step's message goes to the project's channel as written, its secrets masked; with no channel set up,
    /// or it turned off, it says so.
    #[tokio::test]
    async fn a_message_is_sent_to_the_channel_as_written() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let hook = "https://hooks.slack.example.com/services/T1/B2/abcdefgh";
        app.state::<CurrentProject>().lock().unwrap().path = dir.path().to_string_lossy().to_string();
        assert!(team_notify_send(app.clone(), String::from("Deployed")).await.unwrap_err().contains("Set up Team Notifications"));
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.id = String::from("p1");
            project.data.insert(String::from("slack_hook"), json!(hook));
            project.data.insert(String::from("deploy_token"), json!("tok-secret-123"));
            project.variables = vec![String::from("slack_hook|secret|"), String::from("deploy_token|secret|")];
            project.data.insert(String::from(SETTINGS_KEY), json!({ "on": false, "kind": "slack", "webhook": "slack_hook" }));
        }
        let played = crate::os::play(&app);
        played.reply(hook, crate::os::HttpReply { status: 200, ..Default::default() });
        assert!(team_notify_send(app.clone(), String::from("Deployed")).await.unwrap_err().contains("off"));
        app.state::<CurrentProject>().lock().unwrap().data.insert(String::from(SETTINGS_KEY), json!({ "on": true, "kind": "slack", "webhook": "slack_hook" }));
        assert!(team_notify_send(app.clone(), String::from("  ")).await.is_err());
        team_notify_send(app.clone(), String::from("Deployed 2.3.0 with tok-secret-123")).await.unwrap();
        let body: Value = serde_json::from_slice(&played.sent()[0].body).unwrap();
        assert_eq!(body["text"], "Deployed 2.3.0 with ***");
    }

    /// Set to send failures on this computer: a failed run's end is sent to the webhook with its secrets masked; a
    /// run that finished isn't, nor anything once it's off.
    #[tokio::test]
    async fn a_failed_run_is_sent_to_the_webhook_with_secrets_masked() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let hook = "https://hooks.slack.example.com/services/T1/B2/abcdefgh";
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.id = String::from("p1");
            project.path = dir.path().to_string_lossy().to_string();
            project.data.insert(String::from("slack_hook"), json!(hook));
            project.data.insert(String::from("deploy_token"), json!("tok-secret-123"));
            project.variables = vec![String::from("slack_hook|secret|"), String::from("deploy_token|secret|")];
            project.data.insert(String::from(SETTINGS_KEY), json!({ "on": true, "kind": "slack", "webhook": "slack_hook", "failures": true }));
        }
        let played = crate::os::play(&app);
        played.reply(hook, crate::os::HttpReply { status: 200, ..Default::default() });
        // (The run's output, as a run kept it, naming a secret)
        let target = crate::services::runs::run_target(app.state(), app.state(), None).unwrap();
        let request = crate::services::runs::RunRequest { terminal_id: String::from("Deploy"), script_content: String::from("x"), args: Vec::new(), in_separate_window: false, is_page_script: false, display_script: None, cols: None, rows: None, content_only: true, language: Default::default() };
        let crate::services::runs::Begun::Started(info) = app.state::<crate::services::runs::Runs>().lock().unwrap().start(&target, &request, false, 0).unwrap() else { panic!("started") };
        crate::services::runs::output(&app, &target.project_id, "Deploy", info.run, String::from("deploying with tok-secret-123\nerror: it broke\n"));
        run_ended(&app, "p1", "Deploy", Some(0)).await;
        assert!(played.sent().is_empty(), "a run that finished isn't sent");
        run_ended(&app, "p1", "Deploy", Some(2)).await;
        let sent = played.sent();
        assert_eq!(sent.len(), 1);
        let body: Value = serde_json::from_slice(&sent[0].body).unwrap();
        assert!(body["text"].as_str().unwrap().contains("Deploy failed (exit code 2)") && body["text"].as_str().unwrap().contains("error: it broke"), "{body}");
        assert!(!body.to_string().contains("tok-secret-123"), "the secret is masked: {body}");
        run_ended(&app, "other", "Deploy", Some(2)).await;
        assert_eq!(played.sent().len(), 1, "another project's run isn't this one's");
        commit_pushed(&app, "main", "Fix", &[], None).await;
        assert_eq!(played.sent().len(), 1, "commits aren't set to send");
        team_notify_test(app.clone()).await.unwrap();
        assert_eq!(played.sent().len(), 2, "the test message");
        // Agents and log alerts only once set to send, and an agent only of the open project
        let root = dir.path().to_string_lossy().to_string();
        agent_ended(&app, &root, "Triage", "failed", "No model.").await;
        log_alert(app.clone(), String::from("app.log: ERROR boom")).await.unwrap();
        assert_eq!(played.sent().len(), 2, "not set to send");
        app.state::<CurrentProject>().lock().unwrap().data.insert(String::from(SETTINGS_KEY), json!({ "on": true, "kind": "slack", "webhook": "slack_hook", "agents": true, "logAlerts": true }));
        agent_ended(&app, "/elsewhere", "Triage", "failed", "No model.").await;
        assert_eq!(played.sent().len(), 2, "another project's agent");
        agent_ended(&app, &root, "Triage", "failed", "No model.").await;
        log_alert(app.clone(), String::from("app.log: ERROR boom")).await.unwrap();
        let sent = played.sent();
        assert_eq!(sent.len(), 4);
        assert!(String::from_utf8_lossy(&sent[2].body).contains("the agent Triage failed"));
        assert!(String::from_utf8_lossy(&sent[3].body).contains("ERROR boom"));
        // In the team's wording, its secrets masked
        app.state::<CurrentProject>().lock().unwrap().data.insert(String::from(SETTINGS_KEY), json!({ "on": true, "kind": "slack", "webhook": "slack_hook", "agents": true, "messages": { "agent": "{agent}: {result} ({DEPLOY_TOKEN})" } }));
        agent_ended(&app, &root, "Triage", "done", "").await;
        let body = String::from_utf8_lossy(&played.sent()[4].body).to_string();
        assert!(body.contains("Triage: finished (") && !body.contains("tok-secret-123"), "{body}");
        // A runbook's run, once runbooks are set to send
        runbook_finished(&app, "Gateway down", 2, 3).await;
        assert_eq!(played.sent().len(), 5, "not set to send");
        app.state::<CurrentProject>().lock().unwrap().data.insert(String::from(SETTINGS_KEY), json!({ "on": true, "kind": "slack", "webhook": "slack_hook", "runbooks": true }));
        runbook_finished(&app, "Gateway down", 2, 3).await;
        assert!(String::from_utf8_lossy(&played.sent()[5].body).contains("the runbook Gateway down was run: 2 of 3 steps done."));
    }
}
