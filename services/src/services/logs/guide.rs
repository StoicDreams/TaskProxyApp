//! The AI Guide's Suggest Log Sources: where the project writes its logs (its logging configuration, its log files and
//! folders, its scripts that write to files, and its saved servers), sent to AI with every secret masked, and the log
//! sources it proposes compared with those listed now. Nothing is saved here: the window saves what's chosen with
//! `logs_save_settings`, the whole settings with only the sources changed.

use super::{LogSettings, LogSource, SETTINGS_FILE, SourceKind, check_source, valid_host};
use crate::app::AppCtx;
use crate::services::ai_guide::{self, MOST_FILE, MOST_REASON, Suggested, cut, one_line, project_path, read_cut, slug, text_of};
use crate::services::servers::{SERVERS_FILE, Server};
use serde_json::Value;
use std::path::Path;

/// The most log files and folders listed.
const MOST_LOG_FILES: usize = 60;
/// The most configuration files read.
const MOST_CONFIGS: usize = 25;
/// The most of a script's lines that write to files, per script.
const MOST_SCRIPT_LINES: usize = 10;

/// Whether a file's name is a log's: `*.log`, a rotated `*.log.1` or `*.log.2026-12-08`.
fn is_log_name(name: &str) -> bool {
    let name = name.to_lowercase();
    name.ends_with(".log") || name.contains(".log.")
}

/// Whether a folder's name is a log folder's.
fn is_log_folder(name: &str) -> bool {
    matches!(name.to_lowercase().as_str(), "logs" | "log" | ".logs")
}

/// The project's log files (ignored ones too, since logs usually are), as `/`-joined paths, at most `MOST_LOG_FILES`.
fn log_files_in(root: &Path) -> Vec<String> {
    let walk = ignore::WalkBuilder::new(root)
        .standard_filters(false)
        .max_depth(Some(4))
        .filter_entry(|entry| !(entry.file_type().is_some_and(|t| t.is_dir()) && ai_guide::SKIPPED.contains(&entry.file_name().to_string_lossy().as_ref())))
        .build();
    let mut found: Vec<String> = walk
        .flatten()
        .take(20_000)
        .filter(|entry| entry.file_type().is_some_and(|t| t.is_file()))
        .filter_map(|entry| entry.path().strip_prefix(root).ok().map(|p| p.to_string_lossy().replace('\\', "/")))
        .filter(|path| {
            let mut parts: Vec<&str> = path.split('/').collect();
            let name = parts.pop().unwrap_or_default();
            is_log_name(name) || parts.iter().any(|p| is_log_folder(p))
        })
        .take(MOST_LOG_FILES)
        .collect();
    found.sort();
    found
}

/// Whether a project file may say where logs go: logging libraries' settings, web servers', compose files, systemd
/// units, and environment files (whose values are never sent).
fn is_log_config(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
    let lower = path.to_lowercase();
    (name.starts_with("appsettings") && name.ends_with(".json"))
        || name == "nlog.config"
        || name.ends_with(".nlog")
        || name.starts_with("log4j")
        || name.starts_with("logback")
        || name.starts_with("log4net")
        || name == "web.config"
        || name == "neo-logging.xml"
        || name == "logging.properties"
        || name == "logging.json"
        || name == "logging.yaml"
        || name == "logging.yml"
        || (name.ends_with(".conf") && ["nginx", "apache", "httpd", "iis", "coldfusion", "supervisor"].iter().any(|w| lower.contains(w)))
        || name == "nginx.conf"
        || name == "httpd.conf"
        || ((name.starts_with("docker-compose") || name.starts_with("compose.")) && (name.ends_with(".yml") || name.ends_with(".yaml")))
        || name.ends_with(".service")
        || is_env_file(&name)
}

/// Whether a file's name is an environment file's (`.env`, `.env.production`, `production.env`).
fn is_env_file(name: &str) -> bool {
    name == ".env" || name.starts_with(".env.") || name.ends_with(".env")
}

/// An environment file's variables about logs, by name only: their values never leave the computer.
fn env_names(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| line.trim().trim_start_matches("export ").split_once('='))
        .map(|(name, _)| name.trim().to_string())
        .filter(|name| name.to_uppercase().contains("LOG") && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .take(20)
        .collect()
}

/// The lines of a script that write to a file: transcripts, `Tee-Object`, `Out-File`, redirections, `.log` paths.
fn writing_lines(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| {
            let lower = line.to_lowercase();
            ["start-transcript", "tee-object", "out-file", "add-content", ".log", "*>", "2>"].iter().any(|w| lower.contains(w)) && !lower.starts_with('#')
        })
        .map(|line| one_line(line, 200))
        .take(MOST_SCRIPT_LINES)
        .collect()
}

/// The project's saved servers (none: none).
fn servers_of(root: &Path) -> Vec<Server> {
    crate::common::read_project_text(root, SERVERS_FILE).ok().and_then(|t| serde_json::from_str::<crate::services::servers::Servers>(&t).ok()).map(|s| s.servers).unwrap_or_default()
}

/// The ids of the formats a source can be read with: the project's own, then the built-in ones.
fn format_ids(root: &Path) -> Vec<(String, String)> {
    crate::services::log_reports::all_formats(root).unwrap_or_else(|_| crate::services::log_reports::built_in()).into_iter().map(|f| (f.id, f.name)).collect()
}

/// What AI is sent for suggesting log sources, read from `root` (`files` its files), every one of `secrets` masked:
/// the project's log files and folders, its logging configuration (environment files by their variables' names only),
/// its scripts' lines that write to files, its saved servers, the formats a source can be read with, and the sources
/// listed now.
pub fn guide_context(root: &Path, files: &[String], secrets: &[String]) -> String {
    let logs = log_files_in(root);
    let mut text = format!("### Log files and files in log folders in the project\n\n{}\n", if logs.is_empty() { String::from("None.") } else { logs.iter().map(|f| format!("- {f}")).collect::<Vec<_>>().join("\n") });
    let configs: Vec<&String> = files.iter().filter(|f| is_log_config(f)).take(MOST_CONFIGS).collect();
    for config in configs {
        let name = config.rsplit('/').next().unwrap_or(config).to_lowercase();
        if is_env_file(&name) {
            let names = crate::common::read_project_text(root, config).map(|t| env_names(&t)).unwrap_or_default();
            if !names.is_empty() {
                text.push_str(&format!("\n### {config}'s variables about logs (values not sent)\n\n{}\n", names.iter().map(|n| format!("- {n}")).collect::<Vec<_>>().join("\n")));
            }
            continue;
        }
        if let Some(read) = read_cut(root, config, MOST_FILE, secrets) {
            text.push_str(&format!("\n### {config}\n\n```\n{}\n```\n", read.trim_end()));
        }
    }
    for script in ai_guide::scripts_in(files).iter().take(40) {
        let lines = read_cut(root, script, 200_000, secrets).map(|t| writing_lines(&t)).unwrap_or_default();
        if !lines.is_empty() {
            text.push_str(&format!("\n### {script}'s lines writing to files\n\n{}\n", lines.iter().map(|l| format!("- `{l}`")).collect::<Vec<_>>().join("\n")));
        }
    }
    let servers = servers_of(root);
    text.push_str(&format!(
        "\n### The project's saved servers ({SERVERS_FILE})\n\n{}\n",
        if servers.is_empty() { String::from("None.") } else { servers.iter().map(|s| format!("- {} (id {}): {}{}", s.name, s.id, if s.user.is_empty() { String::new() } else { format!("{}@", s.user) }, s.host)).collect::<Vec<_>>().join("\n") }
    ));
    text.push_str(&format!("\n### Log formats a source can be read with\n\n{}\n", format_ids(root).iter().map(|(id, name)| format!("- {id}: {name}")).collect::<Vec<_>>().join("\n")));
    let listed: Vec<String> = crate::common::read_project_text(root, SETTINGS_FILE)
        .ok()
        .and_then(|t| serde_json::from_str::<LogSettings>(&t).ok())
        .unwrap_or_default()
        .sources
        .iter()
        .map(|s| format!("- {} ({}): {}", s.name, s.id, summary_of(&serde_json::to_value(s).unwrap_or_default())))
        .collect();
    text.push_str(&format!("\n### The log sources listed now in {SETTINGS_FILE}\n\n{}\n", if listed.is_empty() { String::from("None.") } else { listed.join("\n") }));
    crate::services::secrets::redact_text(&cut(&text, ai_guide::MOST_CONTEXT), secrets)
}

/// What AI is asked for log sources.
pub fn guide_request() -> String {
    format!(
        r#"Propose log sources for Task Proxy's Logs page ({SETTINGS_FILE}): the logs the project writes while it runs, from its log files and folders, its logging configuration, its scripts and its saved servers above.

Reply with only a JSON array. Each item is one log source:
{{"id": "api", "name": "API", "kind": "folder", "path": "logs", "pattern": "api-*.log", "format": "json", "index": true, "reason": "one line saying why"}}
- "kind": "file" (one file, followed as it grows), "folder" (its newest file whose name matches "pattern", such as *.log, followed as logs rotate) or "ssh" (a file on one of the saved servers).
- "path": for a file or folder, its path from the project's folder, such as logs/app.log; for ssh, the file's whole path on the server, with "server" the saved server's id.
- "format": one of the log formats listed above when the log's lines are written in it; else leave it out.
- "index": true to search and report on it (for logs worth counting, such as errors).
Propose only logs the files show the project writes, at most eight, and keep the sources listed now."#
    )
}

/// One source of AI's answer as one that can be saved (`check_source`ed): a file or folder in the project, or a file on
/// one of `servers`, read with one of `formats` or none. None when it can't be one.
pub fn guide_source(item: &Value, servers: &[Server], formats: &[String]) -> Option<Suggested> {
    let name = one_line(&text_of(item, "name"), 60);
    let kind = match text_of(item, "kind").to_lowercase().as_str() {
        "file" => SourceKind::File,
        "folder" => SourceKind::Folder,
        "ssh" => SourceKind::Ssh,
        _ => return None,
    };
    let path = text_of(item, "path");
    if path.contains(['\n', '\r', '\0']) || path.chars().count() > 300 {
        return None;
    }
    let mut source = LogSource { name, kind, ..Default::default() };
    match kind {
        SourceKind::Ssh => {
            let server = text_of(item, "server");
            let server = servers.iter().find(|s| s.id == server || (!server.is_empty() && s.name.eq_ignore_ascii_case(&server)))?;
            source.path = path;
            source.host = server.host.clone();
            source.user = server.user.clone();
            source.port = server.port;
            source.key = server.key.clone();
            if !valid_host(&source.host) {
                return None;
            }
        }
        _ => source.path = project_path(&path)?,
    }
    if kind == SourceKind::Folder {
        let pattern = one_line(&text_of(item, "pattern"), 60);
        if pattern.contains(['/', '\\']) {
            return None;
        }
        source.pattern = if pattern.is_empty() { String::from("*.log") } else { pattern };
    }
    let format = text_of(item, "format");
    if formats.contains(&format) {
        source.format = format;
    }
    source.index = item.get("index").and_then(Value::as_bool).unwrap_or(false);
    let id = slug(&text_of(item, "id"));
    source.id = if id.is_empty() { slug(&source.name) } else { id };
    if source.id.is_empty() {
        return None;
    }
    check_source(&source).ok()?;
    Some(Suggested { item: serde_json::to_value(&source).ok()?, reason: one_line(&text_of(item, "reason"), MOST_REASON) })
}

/// The sources in AI's answer, each read by `guide_source` and named once. None when the answer holds no list.
pub fn guide_answer(answer: &str, servers: &[Server], formats: &[String]) -> Option<Vec<Suggested>> {
    let items = ai_guide::json_list_in(answer, "sources")?;
    let mut read: Vec<Suggested> = Vec::new();
    for item in &items {
        if let Some(s) = guide_source(item, servers, formats)
            && !read.iter().any(|r| r.item["id"] == s.item["id"] || same_place(&r.item, &s.item))
        {
            read.push(s);
        }
    }
    Some(read)
}

/// Whether two sources read the same place: the same kind, server and path.
fn same_place(a: &Value, b: &Value) -> bool {
    let path = |v: &Value| v["path"].as_str().unwrap_or_default().trim().trim_end_matches('/').to_string();
    !path(a).is_empty() && a["kind"] == b["kind"] && a["host"] == b["host"] && path(a) == path(b)
}

/// Whether a proposed source is one listed now: the same id or name, or the same place.
pub fn same_source(a: &Value, b: &Value) -> bool {
    ai_guide::same_named(a, b) || same_place(a, b)
}

/// A source as people read it, for the proposal.
pub fn summary_of(s: &Value) -> String {
    let path = s["path"].as_str().unwrap_or_default();
    let mut said = match s["kind"].as_str().unwrap_or_default() {
        "folder" => format!("The newest {} in {path}", s["pattern"].as_str().filter(|p| !p.is_empty()).unwrap_or("*.log")),
        "ssh" => format!("{path} on {}, over SSH", s["host"].as_str().unwrap_or_default()),
        "plugin" => format!("{path} from the {} plugin", s["plugin"].as_str().unwrap_or_default()),
        _ => path.to_string(),
    };
    if let Some(format) = s["format"].as_str().filter(|f| !f.is_empty()) {
        said.push_str(&format!(", read as {format}"));
    }
    if s["index"] == true {
        said.push_str(", indexed for searches");
    }
    said
}

/// The AI Guide's Suggest Log Sources: where the project writes logs (secrets masked) sent to AI, and its answer
/// compared with the sources listed now. Only in a trusted project with the AI Guide on. Saves nothing: the window
/// saves what's chosen with `logs_save_settings`.
pub async fn logs_guide(app: AppCtx) -> Result<ai_guide::Proposal, String> {
    let root = ai_guide::ready(&app)?;
    let super::super::whole_files::Read { value: current, hash } = super::log_settings_read(&app)?;
    let secrets = crate::services::secrets::known_values_now(&app);
    let gather_root = root.clone();
    let (context, servers, formats) = crate::app::spawn_blocking(move || {
        let files = ai_guide::files_in(&gather_root);
        let formats: Vec<String> = format_ids(&gather_root).into_iter().map(|(id, _)| id).collect();
        (guide_context(&gather_root, &files, &secrets), servers_of(&gather_root), formats)
    })
    .await
    .map_err(|err| err.to_string())?;
    let answer = ai_guide::write(&app, &guide_request(), &context).await?;
    let suggested = guide_answer(&answer, &servers, &formats).ok_or_else(|| String::from(ai_guide::UNREAD))?;
    let whole = serde_json::to_value(&current).map_err(|err| err.to_string())?;
    Ok(ai_guide::compare(whole, "sources", suggested, same_source, summary_of).based(hash))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::ai_guide::tests::write_file;
    use serde_json::json;

    fn server() -> Server {
        Server { id: String::from("prod"), name: String::from("Production"), host: String::from("web1.example.com"), user: String::from("deploy"), port: Some(2222), key: String::from("{DEPLOY_KEY}"), actions: Vec::new() }
    }

    /// The context lists the project's log files (ignored ones too), its logging configuration, environment files'
    /// log variables by name only, scripts' lines that write to files, saved servers, formats and the sources listed
    /// now, with every secret masked.
    #[test]
    fn logs_guide_context_says_where_the_project_writes_logs_with_secrets_masked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write_file(root, ".gitignore", "logs/\n");
        write_file(root, "logs/api-2026-12-08.log", "started\n");
        write_file(root, "appsettings.json", r#"{ "Serilog": { "WriteTo": [{ "Name": "File", "Args": { "path": "logs/api-.log" } }] }, "Db": "hunter2-very-secret" }"#);
        write_file(root, ".env", "LOG_LEVEL=debug\nLOG_TOKEN=abc-not-sent\nDB_PASSWORD=x\n");
        write_file(root, "scripts/run.ps1", "Start-Transcript -Path logs/run.log\nWrite-Host hi\n");
        write_file(root, SERVERS_FILE, &serde_json::to_string(&json!({ "servers": [server()] })).unwrap());
        write_file(root, SETTINGS_FILE, r#"{ "sources": [{ "id": "web", "name": "Web", "kind": "file", "path": "web.log" }] }"#);
        let files = ai_guide::files_in(root);
        let context = guide_context(root, &files, &[String::from("hunter2-very-secret")]);
        assert!(context.contains("- logs/api-2026-12-08.log"), "an ignored log file: {context}");
        assert!(context.contains("### appsettings.json") && context.contains("logs/api-.log"), "{context}");
        assert!(context.contains("- LOG_LEVEL") && context.contains("- LOG_TOKEN") && !context.contains("debug") && !context.contains("abc-not-sent") && !context.contains("DB_PASSWORD"), "{context}");
        assert!(context.contains("Start-Transcript -Path logs/run.log") && !context.contains("Write-Host"), "{context}");
        assert!(context.contains("- Production (id prod): deploy@web1.example.com"), "{context}");
        assert!(context.contains("- coldfusion:") && context.contains("- json:"), "{context}");
        assert!(context.contains("- Web (web): web.log"), "{context}");
        assert!(!context.contains("hunter2"), "{context}");
        assert!(guide_request().contains("\"kind\": \"folder\""));
    }

    /// AI's answer is read as sources that can be saved: in the project or on a saved server, with a known format;
    /// others are left out, and each place once.
    #[test]
    fn logs_guide_answer_is_read_as_sources_that_can_be_saved() {
        let formats = vec![String::from("plain"), String::from("json")];
        let answer = r#"Here:
```json
[
  { "name": "API", "kind": "folder", "path": "./logs/", "pattern": "api-*.log", "format": "json", "index": true, "reason": "Serilog writes there" },
  { "name": "Nginx", "kind": "ssh", "path": "/var/log/nginx/error.log", "server": "prod", "format": "nginx" },
  { "name": "Outside", "kind": "file", "path": "../other/app.log" },
  { "name": "Unknown server", "kind": "ssh", "path": "/var/log/a.log", "server": "nope" },
  { "name": "Plugin", "kind": "plugin", "path": "x" },
  { "name": "API again", "kind": "folder", "path": "logs" },
  { "name": "", "kind": "file", "path": "a.log" }
]
```"#;
        let read = guide_answer(answer, &[server()], &formats).unwrap();
        let items: Vec<Value> = read.iter().map(|s| s.item.clone()).collect();
        assert_eq!(items.len(), 2, "{items:?}");
        assert_eq!((items[0]["id"].clone(), items[0]["kind"].clone(), items[0]["path"].clone(), items[0]["pattern"].clone(), items[0]["format"].clone(), items[0]["index"].clone()), (json!("api"), json!("folder"), json!("logs"), json!("api-*.log"), json!("json"), json!(true)));
        assert_eq!(read[0].reason, "Serilog writes there");
        assert_eq!((items[1]["host"].clone(), items[1]["user"].clone(), items[1]["port"].clone(), items[1]["key"].clone(), items[1]["format"].clone()), (json!("web1.example.com"), json!("deploy"), json!(2222), json!("{DEPLOY_KEY}"), json!("")), "the server's own, an unknown format left out");
        assert_eq!(guide_answer("Nothing to suggest.", &[], &formats), None);
    }

    /// Proposals compare with the sources listed now by id, name or place, and applying the chosen ones keeps the
    /// settings' filters and watched patterns.
    #[test]
    fn logs_guide_proposal_compares_by_place_and_keeps_the_other_settings() {
        let current = LogSettings {
            sources: vec![LogSource { id: String::from("app"), name: String::from("App"), kind: SourceKind::Folder, path: String::from("logs"), pattern: String::from("*.log"), ..Default::default() }],
            watches: vec![String::from("Exception")],
            ..Default::default()
        };
        let formats = vec![String::from("json")];
        let answer = r#"[{ "name": "API", "kind": "folder", "path": "logs", "format": "json" }, { "name": "Worker", "kind": "file", "path": "worker/out.log" }]"#;
        let suggested = guide_answer(answer, &[], &formats).unwrap();
        let proposal = ai_guide::compare(serde_json::to_value(&current).unwrap(), "sources", suggested, same_source, summary_of);
        assert_eq!(proposal.items.iter().map(|p| (p.status, p.at)).collect::<Vec<_>>(), vec![(ai_guide::Status::Changed, Some(0)), (ai_guide::Status::New, None)]);
        assert!(proposal.items[0].changes.contains(&String::from("format json")), "{:?}", proposal.items[0].changes);
        assert_eq!(proposal.items[1].summary, "worker/out.log");
        let saved: LogSettings = serde_json::from_value(ai_guide::applied(&proposal, &[false, true])).unwrap();
        assert_eq!(saved.sources.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), vec!["app", "worker"]);
        assert_eq!(saved.sources[0].format, "", "unchecked: as it was");
        assert_eq!(saved.watches, vec!["Exception"]);
    }

    /// Asked in a project: refused until it's trusted with the AI Guide on; then the played model gets where it writes
    /// logs with secrets masked, and its proposal comes back.
    #[tokio::test]
    async fn logs_guide_sends_the_project_and_proposes_sources() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("shop");
        write_file(&root, "nlog.config", "<target fileName=\"logs/shop.log\" password=\"hunter2-very-secret\" />");
        let (app, sent) = ai_guide::tests::played(dir.path(), &root, r#"[{ "name": "Shop", "kind": "file", "path": "logs/shop.log", "reason": "NLog writes it" }]"#).await;
        assert_eq!(logs_guide(app.clone()).await.unwrap_err(), ai_guide::GUIDE_OFF);
        ai_guide::tests::guide_on(&app);
        let proposal = logs_guide(app.clone()).await.unwrap();
        assert_eq!(proposal.key, "sources");
        assert_eq!(proposal.items.iter().map(|p| (p.name.as_str(), p.status)).collect::<Vec<_>>(), vec![("Shop", ai_guide::Status::New)]);
        let prompt = sent.lock().unwrap().clone();
        assert!(prompt.contains("### nlog.config") && prompt.contains("logs/shop.log") && !prompt.contains("hunter2"), "{prompt}");
    }
}
