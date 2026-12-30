//! Claude Code as a chat's model: one `claude` process kept open for the chat, spoken to in its stream-json form
//! (`--input-format stream-json --output-format stream-json`), with Claude Code's own tools. Each tool it needs
//! permission for is asked of Task Proxy (`--permission-prompt-tool stdio`), which asks the user in the chat. Its
//! handshake names the exact model each of its model names runs as (`opus` is `claude-opus-5-5`), with no model asked.

use super::*;
use serde_json::json;
use tokio::io::AsyncBufReadExt;

/// Whether a command provider's command runs Claude Code in print mode, as Settings writes it.
pub(crate) fn is_claude_code(command: &str) -> bool {
    let command = command.trim();
    (command.starts_with("claude ") || command.starts_with("claude.exe ")) && command.split_whitespace().any(|word| word == "-p" || word == "--print")
}

static TOOLS_FLAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"\s--tools\s+"[^"]*""#).expect("a valid pattern"));
static OUTPUT_FLAG: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"\s--output-format\s+\S+"#).expect("a valid pattern"));

/// Claude Code's command with none of its own tools: they're off, whatever it was set up to read.
pub(crate) fn without_tools(command: &str) -> String {
    format!("{} --tools \"\"", TOOLS_FLAG.replace_all(command.trim(), ""))
}

/// A Claude Code command as a chat runs it: with all of Claude Code's tools (each one that changes something asked of
/// the user), speaking stream-json, continuing session `resume` when given.
pub(crate) fn chat_command(command: &str, resume: Option<&str>) -> String {
    let command = TOOLS_FLAG.replace_all(command.trim(), "");
    let command = OUTPUT_FLAG.replace_all(&command, "");
    let mut line = format!(
        "{command} --input-format stream-json --output-format stream-json --verbose --include-partial-messages --permission-prompt-tool stdio"
    );
    // (A session id is Claude Code's own uuid: only one is passed, never other text)
    if let Some(id) = resume.filter(|id| Uuid::parse_str(id).is_ok()) {
        line.push_str(&format!(" --resume {id}"));
    }
    line
}

/// A Claude Code process a chat talks to. Dropping it ends the process and what it started.
pub(crate) struct Session {
    stdin: crate::os::WritePipe,
    lines: tokio::sync::mpsc::UnboundedReceiver<Value>,
    process: Box<dyn crate::os::Process>,
    errors: Arc<Mutex<String>>,
    asked: u64,
    /// How long it may take to read what it's sent.
    limit: Duration,
    /// Whether it was put in its auto mode, where its own check decides which tools ask.
    pub(crate) auto: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.process.end_tree();
    }
}

impl Session {
    /// Starts Claude Code for a chat in `folder` with `model`, and has it ready (its handshake answered). The models it
    /// named in the handshake, and what each runs as, are returned.
    pub(super) async fn start(provider: &StoredProvider, model: &str, folder: Option<&Path>, resume: Option<&str>, limit: Duration) -> Result<(Self, Vec<(String, String)>), String> {
        let os = provider.reach.os();
        let (looking, line) = (os.clone(), command_line(&chat_command(&provider.command, resume)));
        let spec = task::spawn_blocking(move || crate::services::script_shell::command(looking.as_ref(), &line)).await.map_err(|err| err.to_string())??;
        let mut spec = spec
            .env(MODEL_VARIABLE, model)
            .piped_in()
            .piped_out()
            .piped_err()
            .tree();
        // (Never the project's variables: Claude Code runs its own commands, whose output Task Proxy never sees to mask)
        if let Some(folder) = folder.filter(|folder| folder.is_dir()) {
            spec = spec.cwd(folder);
        }
        let started = os.start(&spec).map_err(|err| format!("{} could not start: {}", provider.name, err))?;
        let stdin = started.stdin.ok_or_else(|| format!("{} has no input.", provider.name))?;
        let (send, lines) = tokio::sync::mpsc::unbounded_channel();
        if let Some(stdout) = started.stdout {
            crate::app::spawn(async move {
                let mut reader = tokio::io::BufReader::new(stdout).lines();
                while let Ok(Some(line)) = reader.next_line().await {
                    if let Ok(value) = serde_json::from_str::<Value>(&line)
                        && send.send(value).is_err()
                    {
                        break;
                    }
                }
            });
        }
        let errors = Arc::new(Mutex::new(String::new()));
        if let Some(stderr) = started.stderr {
            let kept = errors.clone();
            crate::app::spawn(async move {
                let (text, _) = read_upto(Some(stderr), REFUSAL_LIMIT).await;
                if let Ok(mut kept) = kept.lock() {
                    *kept = String::from_utf8_lossy(&text).to_string();
                }
            });
        }
        let mut session = Session { stdin, lines, process: started.process, errors, asked: 0, limit, auto: false };
        let answer = session.ask(json!({ "subtype": "initialize", "hooks": null })).await.map_err(|err| format!("{} didn't start: {err}", provider.name))?;
        Ok((session, resolved_models(&answer)))
    }

    /// Writes one message to Claude Code.
    pub(crate) async fn write(&mut self, message: &Value) -> Result<(), String> {
        let mut line = message.to_string();
        line.push('\n');
        let written = tokio::time::timeout(self.limit, async {
            self.stdin.write_all(line.as_bytes()).await?;
            self.stdin.flush().await
        })
        .await;
        match written {
            Ok(Ok(())) => Ok(()),
            Ok(Err(_)) => Err(self.ended()),
            Err(_) => Err(format!("Claude Code didn't take what it was sent within {} seconds, so it was ended.", self.limit.as_secs())),
        }
    }

    /// Sends a user message: its text, pictures and files as Claude's content blocks.
    pub(crate) async fn say(&mut self, content: Vec<Value>) -> Result<(), String> {
        self.write(&json!({ "type": "user", "message": { "role": "user", "content": content }, "parent_tool_use_id": null, "session_id": "" })).await
    }

    /// Asks Claude Code something of its own (a control request) without waiting for its answer: its id.
    pub(crate) async fn request(&mut self, request: Value) -> Result<String, String> {
        self.asked += 1;
        let id = format!("tp-{}", self.asked);
        self.write(&json!({ "type": "control_request", "request_id": id, "request": request })).await?;
        Ok(id)
    }

    /// Asks Claude Code something of its own and waits for its answer, setting aside nothing else (used before a
    /// conversation starts).
    async fn ask(&mut self, request: Value) -> Result<Value, String> {
        let id = self.request(request).await?;
        while let Some(message) = self.next().await {
            if message["type"] == "control_response" && message.pointer("/response/request_id").and_then(Value::as_str) == Some(id.as_str()) {
                return match message.pointer("/response/subtype").and_then(Value::as_str) {
                    Some("success") => Ok(message.pointer("/response/response").cloned().unwrap_or(Value::Null)),
                    _ => Err(message.pointer("/response/error").and_then(Value::as_str).unwrap_or("it refused").to_string()),
                };
            }
        }
        Err(self.ended())
    }

    /// Answers a permission request (`can_use_tool`) with `id`.
    pub(crate) async fn permit(&mut self, id: &str, input: &Value, allowed: bool) -> Result<(), String> {
        let answer = if allowed {
            json!({ "behavior": "allow", "updatedInput": input })
        } else {
            json!({ "behavior": "deny", "message": "The user refused this. Do without it, or ask them." })
        };
        self.write(&json!({ "type": "control_response", "response": { "subtype": "success", "request_id": id, "response": answer } })).await
    }

    /// Stops what it's doing now, keeping the conversation.
    pub(crate) async fn interrupt(&mut self) -> Result<(), String> {
        self.request(json!({ "subtype": "interrupt" })).await.map(|_| ())
    }

    /// Carries on the conversation with another of its models.
    pub(crate) async fn set_model(&mut self, model: &str) -> Result<(), String> {
        self.request(json!({ "subtype": "set_model", "model": model })).await.map(|_| ())
    }

    /// Puts it in its auto mode, or back to asking before each change, between messages: once it says it has.
    pub(crate) async fn set_auto(&mut self, auto: bool) -> Result<(), String> {
        let mode = if auto { "auto" } else { "default" };
        let answer = tokio::time::timeout(Duration::from_secs(30), self.ask(json!({ "subtype": "set_permission_mode", "mode": mode }))).await.map_err(|_| String::from("Claude Code didn't answer."))??;
        // (Asked for auto where it isn't available, it can say it stays as it was)
        if answer["mode"].as_str().is_some_and(|now| now != mode) {
            return Err(String::from("Claude Code stayed in its own mode."));
        }
        self.auto = auto;
        Ok(())
    }

    /// Asks for the same while it answers: the request's id, for its answer among its messages (`mode_answer`). It's in
    /// the mode asked for only once it says so.
    pub(crate) async fn switch_auto(&mut self, auto: bool) -> Result<String, String> {
        self.request(json!({ "subtype": "set_permission_mode", "mode": if auto { "auto" } else { "default" } })).await
    }

    /// Its next message, or None once it has ended.
    pub(crate) async fn next(&mut self) -> Option<Value> {
        self.lines.recv().await
    }

    /// Why it can't be talked to: it ended, with what it printed as an error.
    pub(crate) fn ended(&self) -> String {
        let errors = self.errors.lock().map(|e| e.trim().to_string()).unwrap_or_default();
        if errors.is_empty() { String::from("Claude Code ended.") } else { format!("Claude Code ended: {}", error_detail(&errors)) }
    }
}

/// Whether its answer (`control_response`) to `switch_auto` says it's in the mode asked for, or why not.
pub(crate) fn mode_answer(message: &Value, auto: bool) -> Result<(), String> {
    let answer = &message["response"];
    if answer["subtype"] != "success" {
        return Err(answer["error"].as_str().unwrap_or("it refused").to_string());
    }
    match answer.pointer("/response/mode").and_then(Value::as_str) {
        Some(now) if now != if auto { "auto" } else { "default" } => Err(String::from("it stayed in its own mode")),
        _ => Ok(()),
    }
}

/// The models Claude Code's handshake names, and the exact model each runs as.
pub(crate) fn resolved_models(answer: &Value) -> Vec<(String, String)> {
    answer["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| Some((m["value"].as_str()?.to_string(), m["resolvedModel"].as_str()?.to_string())))
        .collect()
}

/// What each of a Claude Code provider's models runs as now, from its handshake: no model is asked, so nothing is used.
pub(super) async fn versions(provider: &StoredProvider) -> Result<Vec<(String, String)>, String> {
    let model = provider.models.first().map(|m| m.id.clone()).unwrap_or_default();
    let (session, models) = tokio::time::timeout(Duration::from_secs(60), Session::start(provider, &model, None, None, Duration::from_secs(60)))
        .await
        .map_err(|_| format!("{} took too long to start.", provider.name))??;
    drop(session);
    Ok(models)
}

/// How much of the plan it's signed in with is used, as it says itself: no model is asked. (Without what it makes of the
/// account's habits, which took it 6 seconds.)
pub(super) async fn usage(provider: &StoredProvider) -> Result<Value, String> {
    let model = provider.models.first().map(|m| m.id.clone()).unwrap_or_default();
    let (mut session, _) = Session::start(provider, &model, None, None, Duration::from_secs(30)).await?;
    session.ask(json!({ "subtype": "get_usage", "skip_behaviors": true })).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_claude_code_command_is_known_and_runs_with_its_tools_speaking_stream_json() {
        assert!(is_claude_code(&claude_command(true)) && is_claude_code(&claude_command(false)));
        assert!(!is_claude_code("llm -m {model}") && !is_claude_code("claude-helper -p"));
        let line = chat_command(&claude_command(true), Some("6f1c2a3b-4d5e-4f60-8a7b-9c0d1e2f3a4b"));
        assert!(!line.contains("--tools") && !line.contains("--output-format json"), "{line}");
        assert!(line.contains("--setting-sources user --strict-mcp-config --permission-mode default"), "keeps its safety flags: {line}");
        assert!(line.contains("--input-format stream-json --output-format stream-json") && line.contains("--permission-prompt-tool stdio"), "{line}");
        assert!(line.ends_with("--resume 6f1c2a3b-4d5e-4f60-8a7b-9c0d1e2f3a4b"), "{line}");
        assert!(!chat_command(&claude_command(true), Some("x; rm -rf /")).contains("--resume"), "only a session's uuid is passed");
    }

    #[test]
    fn the_handshake_names_what_each_model_runs_as() {
        let answer = json!({ "models": [{ "value": "opus", "resolvedModel": "claude-opus-5-5" }, { "value": "sonnet", "resolvedModel": "claude-sonnet-5-5" }, { "value": "odd" }] });
        assert_eq!(resolved_models(&answer), [("opus".to_string(), "claude-opus-5-5".to_string()), ("sonnet".to_string(), "claude-sonnet-5-5".to_string())]);
    }
}
