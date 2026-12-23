//! Secrets about to be committed, found before they are: the Git Controller's Secrets tab, and a check the commit
//! queue makes before every commit (the Git Controller's, and Git Across Repos' through it).
//!
//! - **What it looks for**, in the lines a commit adds (a new file's every line): the values of the project's and the
//!   global secret variables and the git tokens, which Task Proxy knows, so they're found exactly (`Known`); common
//!   token shapes (`SHAPES`); and files that usually hold secrets, such as `.env` (`secret_file`).
//! - **What it shows** (`Finding`): the file and line, the value masked (never the value), which variable it is, and a
//!   line with it masked. Findings reach the window, and browsers through the commit queue's jobs, so nothing in one
//!   is a secret: `hash` is a SHA-256 of the file and value, to say which one without it.
//! - **Dealing with one**: the value replaced by a `{VARIABLE}` or an environment read (`draft_line`, applied by
//!   `secrets_fix`, which reads the value again here, so the window never has it); the file added to `.gitignore`
//!   (`secrets_ignore`); or marked as not a secret, in `.taskproxy/secret-check.json`, committed so the team isn't
//!   asked again (`secrets_not_secret`).
//! - **Already pushed**: the branch's history looked through the same way (`history`), with each value replaced in
//!   every commit on request (`replace_in_history`, as the Maintenance tab rewrites).

use crate::prelude::*;
use crate::services::git_controller;
use crate::services::secrets::{TOKEN_KEYS, secret_definitions};
use git2::{Oid, Repository, Sort};
use regex::Regex;
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
use std::sync::LazyLock;

/// Where the values marked as not secret are kept, in the project's `.taskproxy` folder, committed with it.
pub(crate) const SETTINGS_FILE: &str = "secret-check.json";
/// Variable values shorter than this aren't looked for: `on` or `dev` would be found in every other line.
const SHORTEST_VALUE: usize = 8;
/// Files larger than this aren't read.
const LARGEST_FILE: usize = 2 * 1024 * 1024;
/// The most findings given, so a dump of keys can't flood the screen.
const MOST_FINDINGS: usize = 200;
/// The most commits of a branch's history looked through.
const MOST_COMMITS: usize = 2_000;
/// What a secret becomes in history rewritten to take it out.
pub(crate) const REMOVED: &str = "***REMOVED***";
/// How a masked value shows.
const DOTS: &str = "••••••••";

/// A secret the app knows: a variable's name (a plugin setting's key) and its value, and for a plugin's setting what
/// it is ("GitHub's Token setting").
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Known {
    pub name: String,
    pub value: String,
    pub setting: Option<String>,
}

/// A common token shape: what it's called, the variable name it's usually read from, the pattern (its value the
/// whole match, or group 1), and where it's revoked.
struct Shape {
    id: &'static str,
    what: &'static str,
    env: &'static str,
    pattern: &'static str,
    revoke: Option<&'static str>,
}

/// Common token shapes. A pattern's own text must never match a pattern, so this file can be committed.
const SHAPES: &[Shape] = &[
    Shape { id: "github", what: "a GitHub token", env: "GITHUB_TOKEN", pattern: r"\b(?:ghp|gho|ghu|ghs|ghr)_[A-Za-z0-9]{36}\b", revoke: Some("https://github.com/settings/tokens") },
    Shape { id: "github-fine", what: "a GitHub token", env: "GITHUB_TOKEN", pattern: r"\bgithub_pat_[A-Za-z0-9_]{60,}", revoke: Some("https://github.com/settings/personal-access-tokens") },
    Shape { id: "gitlab", what: "a GitLab token", env: "GITLAB_TOKEN", pattern: r"\bglpat-[A-Za-z0-9_-]{20,}", revoke: Some("https://gitlab.com/-/user_settings/personal_access_tokens") },
    Shape { id: "aws-key-id", what: "an AWS access key", env: "AWS_ACCESS_KEY_ID", pattern: r"\b(?:AKIA|ASIA)[A-Z0-9]{16}\b", revoke: Some("https://console.aws.amazon.com/iam/home#/security_credentials") },
    Shape { id: "aws-secret", what: "an AWS secret key", env: "AWS_SECRET_ACCESS_KEY", pattern: r#"(?i)aws_?secret_?access_?key["']?\s*[:=]\s*["']?([A-Za-z0-9/+=]{40})\b"#, revoke: Some("https://console.aws.amazon.com/iam/home#/security_credentials") },
    Shape { id: "azure-storage", what: "an Azure storage key", env: "AZURE_STORAGE_CONNECTION_STRING", pattern: r"AccountKey=([A-Za-z0-9+/]{80,}={0,2})", revoke: Some("https://portal.azure.com") },
    Shape { id: "azure-shared", what: "an Azure shared access key", env: "AZURE_CONNECTION_STRING", pattern: r"SharedAccessKey=([A-Za-z0-9+/]{40,}={0,2})", revoke: Some("https://portal.azure.com") },
    Shape { id: "stripe", what: "a Stripe secret key", env: "STRIPE_SECRET_KEY", pattern: r"\b(?:sk|rk)_live_[A-Za-z0-9]{20,}", revoke: Some("https://dashboard.stripe.com/apikeys") },
    Shape { id: "slack", what: "a Slack token", env: "SLACK_TOKEN", pattern: r"\bxox[abposr]-[A-Za-z0-9-]{10,}", revoke: Some("https://api.slack.com/apps") },
    Shape { id: "slack-webhook", what: "a Slack webhook", env: "SLACK_WEBHOOK_URL", pattern: r"https://hooks\.slack\.com/services/[A-Za-z0-9]+/[A-Za-z0-9]+/[A-Za-z0-9]+", revoke: Some("https://api.slack.com/apps") },
    Shape { id: "discord-webhook", what: "a Discord webhook", env: "DISCORD_WEBHOOK_URL", pattern: r"https://(?:ptb\.|canary\.)?discord(?:app)?\.com/api/webhooks/[0-9]+/[A-Za-z0-9_-]{20,}", revoke: None },
    Shape { id: "google", what: "a Google API key", env: "GOOGLE_API_KEY", pattern: r"\bAIza[0-9A-Za-z_-]{35}\b", revoke: Some("https://console.cloud.google.com/apis/credentials") },
    Shape { id: "openai", what: "an OpenAI key", env: "OPENAI_API_KEY", pattern: r"\bsk-(?:proj|svcacct|admin)-[A-Za-z0-9_-]{20,}", revoke: Some("https://platform.openai.com/api-keys") },
    Shape { id: "anthropic", what: "an Anthropic key", env: "ANTHROPIC_API_KEY", pattern: r"\bsk-ant-[A-Za-z0-9_-]{20,}", revoke: Some("https://console.anthropic.com/settings/keys") },
    Shape { id: "npm", what: "an npm token", env: "NPM_TOKEN", pattern: r"\bnpm_[A-Za-z0-9]{36}\b", revoke: Some("https://www.npmjs.com/settings/tokens") },
    Shape { id: "sendgrid", what: "a SendGrid key", env: "SENDGRID_API_KEY", pattern: r"\bSG\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43}\b", revoke: Some("https://app.sendgrid.com/settings/api_keys") },
    Shape { id: "private-key", what: "a private key", env: "PRIVATE_KEY", pattern: r"-{5}BEGIN (?:[A-Z0-9]+ )*PRIVATE KEY(?: BLOCK)?-{5}", revoke: None },
    Shape { id: "connection-url", what: "a connection string with a password", env: "DATABASE_URL", pattern: r#"(?i)\b(?:postgres(?:ql)?|mysql|mariadb|mongodb(?:\+srv)?|rediss?|amqps?|mssql|sqlserver)://[^:@/\s'"]+:([^@\s'"]+)@"#, revoke: None },
    Shape { id: "connection-string", what: "a connection string with a password", env: "CONNECTION_STRING", pattern: r#"(?i)(?:server|data source|host)\s*=[^;'"]*;.*?\b(?:password|pwd)\s*=\s*([^;'"\s]{4,})"#, revoke: None },
];

static COMPILED: LazyLock<Vec<Regex>> =
    LazyLock::new(|| SHAPES.iter().map(|shape| Regex::new(shape.pattern).expect("a shape's pattern")).collect());

/// What kind of thing a finding is.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Kind {
    /// A secret variable's value.
    Variable,
    /// A common token shape.
    Token,
    /// A file that usually holds secrets.
    File,
}

/// A secret found, as the window and browsers are sent it: never the value.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Finding {
    /// From the repo's root.
    pub file: String,
    /// From 1 (None for a file).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<usize>,
    pub kind: Kind,
    /// What it is, such as "a GitHub token" or "the api_key variable's value".
    pub what: String,
    /// The secret variable it's the value of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variable: Option<String>,
    /// The value masked: a token's public prefix at most, then dots, and its length.
    pub masked: String,
    /// The line with every value found in it masked, cut short.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<String>,
    /// Which value in which file, without the value: SHA-256 of the file and value, the first 16 hex digits.
    pub hash: String,
    /// The variable name suggested to read it from.
    pub name: String,
    /// Where it's revoked, for a token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoke: Option<String>,
    /// The commit it came in with, for history.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit: Option<String>,
    /// For history: whether that commit is on the remote already.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pushed: Option<bool>,
}

/// A finding with its value, kept here.
#[derive(Clone, Debug)]
pub(crate) struct Found {
    pub finding: Finding,
    pub value: String,
    /// Where the value is in its line (bytes).
    pub at: Option<(usize, usize)>,
}

/// The values marked as not secret, by file and hash.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CheckSettings {
    #[serde(default)]
    pub not_secrets: Vec<NotSecret>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NotSecret {
    /// From the project's root.
    pub file: String,
    pub hash: String,
    #[serde(default)]
    pub what: String,
    #[serde(default)]
    pub marked: String,
}

impl CheckSettings {
    fn allows(&self, file_in_project: &str, hash: &str) -> bool {
        self.not_secrets.iter().any(|n| n.hash == hash && n.file == file_in_project)
    }
}

/// Which value in which file, without the value.
pub(crate) fn hash_of(file: &str, value: &str) -> String {
    let digest = Sha256::digest(format!("{file}\n{value}").as_bytes());
    hex::encode(digest)[..16].to_string()
}

/// A value masked: for a token, its public prefix (up to its first `_`, `-` or `.` in the first 12 characters), never
/// more of it.
pub(crate) fn mask(value: &str, token: bool) -> String {
    let count = value.chars().count();
    let prefix: String = if token {
        let head: String = value.chars().take(12).collect();
        head.find(['_', '-', '.']).map(|at| head[..=at].to_string()).unwrap_or_default()
    } else {
        String::new()
    };
    format!("{prefix}{DOTS} ({count} characters)")
}

/// Whether a value found by a shape is a stand-in rather than a key: a placeholder, a documented example, or too
/// plain to be random.
fn stand_in(value: &str) -> bool {
    // (Judged after a token's public prefix, `ghp_` say, which every one of its kind has)
    let head: String = value.chars().take(12).collect();
    let body = match head.find(['_', '-', '.']) {
        Some(at) if at + 1 < value.len() => &value[at + 1..],
        _ => value,
    };
    let distinct: HashSet<char> = body.chars().collect();
    value.contains("EXAMPLE")
        || value.starts_with(['{', '$', '%', '<'])
        || body.chars().all(|c| c == '*' || c == 'x' || c == 'X')
        || distinct.len() < 5
}

/// What a file name says it is, when it's a file that usually holds secrets.
pub(crate) fn secret_file(path: &str) -> Option<&'static str> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let lower = name.to_ascii_lowercase();
    let examples = ["example", "sample", "template", "dist", "defaults"];
    if lower == ".env" || lower.starts_with(".env.") {
        return (!examples.iter().any(|e| lower.ends_with(e))).then_some("an environment file");
    }
    if ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"].contains(&lower.as_str()) {
        return Some("an SSH private key");
    }
    let extension = lower.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    if ["pem", "key", "p12", "pfx", "jks", "keystore", "ppk", "kdbx"].contains(&extension) {
        return Some("a key or certificate store");
    }
    if [".npmrc", ".pypirc", ".netrc", "_netrc", ".pgpass", ".git-credentials", "credentials", "credentials.json", "secrets.json", "secrets.yml", "secrets.yaml", "terraform.tfstate"]
        .contains(&lower.as_str())
        || extension == "tfvars"
        || (lower.starts_with("client_secret") && extension == "json")
    {
        return Some("a file that usually holds credentials");
    }
    None
}

/// The name a value on a line is set to, as `api_key = "..."` or `"apiKey": "..."` say, in capitals with
/// underscores.
fn key_before(line: &str, start: usize) -> Option<String> {
    static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"([A-Za-z_][A-Za-z0-9_.-]*)["']?\s*(?::|=|:=)\s*["'`]?$"#).expect("key pattern"));
    let before = &line[..start];
    let found = KEY.captures(before)?.get(1)?.as_str();
    let found = found.rsplit('.').next().unwrap_or(found);
    let mut out = String::new();
    let mut last_lower = false;
    for c in found.chars() {
        if c.is_ascii_uppercase() && last_lower {
            out.push('_');
        }
        last_lower = c.is_ascii_lowercase() || c.is_ascii_digit();
        out.push(if c.is_ascii_alphanumeric() { c.to_ascii_uppercase() } else { '_' });
    }
    (out.len() >= 3).then_some(out)
}

/// A line with each value at `spans` masked, cut to about 160 characters round the first.
fn masked_line(line: &str, spans: &[(usize, usize)]) -> String {
    let mut spans = spans.to_vec();
    spans.sort();
    let mut out = String::new();
    let mut at = 0;
    for (start, end) in spans {
        if start < at {
            continue;
        }
        out.push_str(&line[at..start]);
        out.push_str(DOTS);
        at = end;
    }
    out.push_str(&line[at..]);
    let out = out.trim().to_string();
    if out.chars().count() <= 160 {
        return out;
    }
    let first = out.find(DOTS).unwrap_or(0);
    let chars: Vec<(usize, char)> = out.char_indices().collect();
    let index = chars.iter().position(|(i, _)| *i >= first).unwrap_or(0);
    let from = index.saturating_sub(60);
    let to = (from + 160).min(chars.len());
    let text: String = chars[from..to].iter().map(|(_, c)| c).collect();
    format!("{}{text}{}", if from > 0 { "…" } else { "" }, if to < chars.len() { "…" } else { "" })
}

/// The secrets in the lines `added` of `file` (from the repo's root; `in_project` the same from the project's root):
/// the known values first, then the token shapes where no known value is.
pub(crate) fn scan_lines(file: &str, in_project: &str, added: &[(usize, String)], known: &[Known], settings: &CheckSettings) -> Vec<Found> {
    let mut found = Vec::new();
    for (number, line) in added {
        let mut spans: Vec<(usize, usize, Found)> = Vec::new();
        for k in known {
            let mut from = 0;
            while let Some(at) = line[from..].find(k.value.as_str()) {
                let start = from + at;
                let end = start + k.value.len();
                from = end;
                if spans.iter().any(|(s, e, _)| start < *e && *s < end) {
                    continue;
                }
                let finding = Finding {
                    file: file.to_string(),
                    line: Some(*number),
                    kind: Kind::Variable,
                    what: match &k.setting {
                        Some(setting) => format!("the value of {setting}"),
                        None => format!("the {} variable's value", k.name),
                    },
                    variable: k.setting.is_none().then(|| k.name.clone()),
                    masked: mask(&k.value, false),
                    context: None,
                    hash: hash_of(in_project, &k.value),
                    name: k.name.clone(),
                    revoke: None,
                    commit: None,
                    pushed: None,
                };
                spans.push((start, end, Found { finding, value: k.value.clone(), at: Some((start, end)) }));
            }
        }
        for (shape, pattern) in SHAPES.iter().zip(COMPILED.iter()) {
            for captures in pattern.captures_iter(line) {
                let Some(m) = captures.get(1).or_else(|| captures.get(0)) else { continue };
                let (start, end) = (m.start(), m.end());
                if stand_in(m.as_str()) || spans.iter().any(|(s, e, _)| start < *e && *s < end) {
                    continue;
                }
                let value = m.as_str().to_string();
                let name = key_before(line, captures.get(0).map(|w| w.start()).unwrap_or(start))
                    .filter(|_| !matches!(shape.id, "private-key" | "connection-url" | "connection-string"))
                    .unwrap_or_else(|| shape.env.to_string());
                let finding = Finding {
                    file: file.to_string(),
                    line: Some(*number),
                    kind: Kind::Token,
                    what: shape.what.to_string(),
                    variable: None,
                    masked: mask(&value, shape.id != "private-key" && !shape.id.starts_with("connection")),
                    context: None,
                    hash: hash_of(in_project, &value),
                    name,
                    revoke: shape.revoke.map(str::to_string),
                    commit: None,
                    pushed: None,
                };
                spans.push((start, end, Found { finding, value, at: Some((start, end)) }));
            }
        }
        let all: Vec<(usize, usize)> = spans.iter().map(|(s, e, _)| (*s, *e)).collect();
        let context = masked_line(line, &all);
        spans.sort_by_key(|(s, _, _)| *s);
        for (_, _, mut one) in spans {
            if settings.allows(in_project, &one.finding.hash) {
                continue;
            }
            one.finding.context = Some(context.clone());
            found.push(one);
        }
    }
    found
}

/// A finding for a file that usually holds secrets, unless marked as not secret.
fn file_finding(file: &str, in_project: &str, settings: &CheckSettings) -> Option<Found> {
    let what = secret_file(file)?;
    let hash = hash_of(in_project, "");
    if settings.allows(in_project, &hash) {
        return None;
    }
    let finding = Finding {
        file: file.to_string(),
        line: None,
        kind: Kind::File,
        what: what.to_string(),
        variable: None,
        masked: String::new(),
        context: None,
        hash,
        name: String::new(),
        revoke: None,
        commit: None,
        pushed: None,
    };
    Some(Found { finding, value: String::new(), at: None })
}

/// The lines `new` adds to `old` (None: a new file), numbered from 1 as in `new`.
fn added_lines(old: Option<&[u8]>, new: &[u8]) -> Vec<(usize, String)> {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).to_string();
    let Some(old) = old else {
        return text(new).lines().enumerate().map(|(i, l)| (i + 1, l.to_string())).collect();
    };
    let mut lines = Vec::new();
    let Ok(patch) = git2::Patch::from_buffers(old, None, new, None, None) else {
        return lines;
    };
    for hunk in 0..patch.num_hunks() {
        let count = patch.num_lines_in_hunk(hunk).unwrap_or(0);
        for at in 0..count {
            if let Ok(line) = patch.line_in_hunk(hunk, at)
                && line.origin() == '+'
                && let Some(number) = line.new_lineno()
            {
                lines.push((number as usize, text(line.content()).trim_end_matches(['\n', '\r']).to_string()));
            }
        }
    }
    lines
}

/// Whether bytes look like a binary file's.
fn binary(bytes: &[u8]) -> bool {
    bytes.iter().take(8000).any(|b| *b == 0)
}

/// The secrets `files` (from the root of the repo at `git_path`, which is `repo` in the project) would commit, as
/// their working copies are: the lines each adds to HEAD's, and the files that usually hold secrets.
pub(crate) fn about_to_commit(repository: &Repository, git_path: &Path, repo: &str, files: &[String], known: &[Known], settings: &CheckSettings) -> Vec<Found> {
    let head = repository.head().ok().and_then(|h| h.peel_to_tree().ok());
    let mut found = Vec::new();
    for file in files {
        let Ok(relative) = safe_relative_path(file) else { continue };
        let in_project = in_project(repo, file);
        let path = git_path.join(&relative);
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if let Some(one) = file_finding(file, &in_project, settings) {
            found.push(one);
        }
        if !meta.is_file() || meta.len() as usize > LARGEST_FILE {
            continue;
        }
        let Ok(new) = std::fs::read(&path) else { continue };
        if binary(&new) {
            continue;
        }
        let old = head
            .as_ref()
            .and_then(|tree| tree.get_path(&relative).ok())
            .and_then(|entry| repository.find_blob(entry.id()).ok());
        let added = added_lines(old.as_ref().map(|b| b.content()), &new);
        found.extend(scan_lines(file, &in_project, &added, known, settings));
        if found.len() >= MOST_FINDINGS {
            found.truncate(MOST_FINDINGS);
            break;
        }
    }
    found
}

/// A file of repo `repo` from the project's root.
fn in_project(repo: &str, file: &str) -> String {
    let repo = repo.trim_matches('/');
    if repo.is_empty() { file.to_string() } else { format!("{repo}/{file}") }
}

/// The values of the secret variables `keys` in `values`, and in each of its environments.
fn values_of(values: &HashMap<String, Value>, keys: &HashSet<String>, out: &mut Vec<Known>) {
    let mut add = |name: &str, value: &Value| {
        if let Some(text) = value.as_str()
            && text.trim().chars().count() >= SHORTEST_VALUE
            && !out.iter().any(|k| k.value == text)
        {
            out.push(Known { name: name.to_string(), value: text.to_string(), setting: None });
        }
    };
    let mut names: Vec<&String> = keys.iter().collect();
    names.sort();
    for key in names {
        if let Some(value) = values.get(key) {
            add(key, value);
        }
    }
    for environment in values.get("_environments").and_then(Value::as_array).into_iter().flatten() {
        for (key, value) in environment.get("variables").and_then(Value::as_object).into_iter().flatten() {
            if keys.contains(key) {
                add(key, value);
            }
        }
    }
}

/// The secrets known for a project: its secret variables' values (its environments' too), the global secret
/// variables', and the git tokens wherever they're set; the longest first, so one holding another is found whole.
pub(crate) fn known_values(global: &HashMap<String, Value>, global_definitions: &[String], project: &HashMap<String, Value>, project_definitions: &[String]) -> Vec<Known> {
    let mut global_keys = secret_definitions(global_definitions);
    global_keys.extend(TOKEN_KEYS.iter().map(|k| k.to_string()));
    let mut project_keys = secret_definitions(project_definitions);
    project_keys.extend(global_keys.iter().cloned());
    let mut known = Vec::new();
    values_of(project, &project_keys, &mut known);
    values_of(global, &global_keys, &mut known);
    known.sort_by(|a, b| b.value.len().cmp(&a.value.len()).then_with(|| a.name.cmp(&b.name)));
    known
}

/// The secrets known for the project at `project_path`: the open project's from its state, another's from its
/// saved values and `.taskproxy/Variables.json`; and the secret settings of the plugins set up for it (their tokens),
/// read on this computer as the plugins' own screens read them.
pub(crate) async fn known_for(app: &AppCtx, project_path: &str) -> Vec<Known> {
    known_or_why(app, project_path, false).await.unwrap_or_default()
}

/// As `known_for`; with `strict`, a project that isn't open whose saved values can't be read is an error, never a
/// project with no secrets: the check before a commit would otherwise pass a secret it couldn't know of.
async fn known_or_why(app: &AppCtx, project_path: &str, strict: bool) -> Result<Vec<Known>, String> {
    let (global, global_definitions) = match app.state::<SharedAppData>().lock() {
        Ok(data) => (data.data.clone(), data.variables.clone()),
        Err(_) => (HashMap::new(), Vec::new()),
    };
    let open = app.state::<CurrentProject>().lock().ok().and_then(|p| {
        (p.path.replace('\\', "/") == project_path.replace('\\', "/")).then(|| (p.data.clone(), p.variables.clone()))
    });
    let (project, definitions) = match open {
        Some(open) => open,
        None => {
            let values = match git_controller::read_saved_project_values(app, project_path).await {
                Ok(values) => (*values).clone(),
                Err(err) if strict => return Err(format!("The commit couldn't be checked for secrets: this project's saved values couldn't be read ({err}).")),
                Err(_) => HashMap::new(),
            };
            let definitions = crate::common::read_project_text(Path::new(project_path), ".taskproxy/Variables.json").ok().and_then(|t| serde_json::from_str::<Vec<String>>(&t).ok()).unwrap_or_default();
            (values, definitions)
        }
    };
    let mut known = known_values(&global, &global_definitions, &project, &definitions);
    for (setting, key, value) in crate::plugins::commands::secret_settings_for(app, project_path).await {
        if value.trim().chars().count() >= SHORTEST_VALUE && !known.iter().any(|k| k.value == value) {
            known.push(Known { name: key, value, setting: Some(setting) });
        }
    }
    known.sort_by(|a, b| b.value.len().cmp(&a.value.len()).then_with(|| a.name.cmp(&b.name)));
    Ok(known)
}

/// The project's values marked as not secret (none when its file is missing or unreadable).
pub(crate) fn read_settings(root: &Path) -> CheckSettings {
    crate::common::read_project_text(root, Path::new(".taskproxy").join(SETTINGS_FILE))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// Checks what a commit of `files` in repo `repo` of the project at `project_path` would take, for the commit queue.
pub(crate) async fn check_commit(app: &AppCtx, project_path: &str, repo: &str, files: &[String]) -> Result<Vec<Finding>, String> {
    let known = known_or_why(app, project_path, true).await?;
    let root = PathBuf::from(project_path);
    let git_path = if repo.is_empty() { root.clone() } else { root.join(safe_relative_path(repo)?) };
    let (repo, files) = (repo.to_string(), files.to_vec());
    crate::app::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| format!("The commit couldn't be checked for secrets: {e}"))?;
        let settings = read_settings(&root);
        Ok(about_to_commit(&repository, &git_path, &repo, &files, &known, &settings).into_iter().map(|f| f.finding).collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// What the commit queue says of a commit stopped for secrets.
pub(crate) fn stopped_text(findings: &[Finding]) -> String {
    let listed: Vec<String> = findings
        .iter()
        .take(5)
        .map(|f| match f.line {
            Some(line) => format!("{}:{line} ({})", f.file, f.what),
            None => format!("{} ({})", f.file, f.what),
        })
        .collect();
    let more = if findings.len() > 5 { format!(" and {} more", findings.len() - 5) } else { String::new() };
    format!(
        "Possible secrets found, so nothing was committed: {}{more}. Deal with each on the Git Controller's Secrets tab: use a variable for it, ignore its file, or mark it as not a secret.",
        listed.join(", ")
    )
}

// ---- Dealing with one ----

/// How a value is taken out of a line.
#[derive(Deserialize, Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Way {
    /// `{NAME}`, as Task Proxy's pages and scripts fill in.
    Placeholder,
    /// The file's language reading an environment variable.
    Env,
}

/// How a file's language reads environment variable `name`, and whether it's an expression that takes the place of
/// a whole quoted string (else it goes inside the string, in place of the value).
fn env_read(file: &str, name: &str) -> Option<(String, bool)> {
    let lower = file.to_ascii_lowercase();
    let base = lower.rsplit('/').next().unwrap_or(&lower);
    let extension = base.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    if lower.contains(".github/workflows/") && matches!(extension, "yml" | "yaml") {
        return Some((format!("${{{{ secrets.{name} }}}}"), false));
    }
    let expression = match extension {
        "ps1" | "psm1" | "psd1" => return Some((format!("$env:{name}"), false)),
        "js" | "mjs" | "cjs" | "ts" | "tsx" | "jsx" => format!("process.env.{name}"),
        "py" => format!("os.environ[\"{name}\"]"),
        "rs" => format!("std::env::var(\"{name}\").unwrap_or_default()"),
        "cs" => format!("Environment.GetEnvironmentVariable(\"{name}\")"),
        "go" => format!("os.Getenv(\"{name}\")"),
        "java" | "kt" | "kts" => format!("System.getenv(\"{name}\")"),
        "rb" => format!("ENV[\"{name}\"]"),
        "php" => format!("getenv('{name}')"),
        "sh" | "bash" | "zsh" | "yml" | "yaml" | "env" | "ini" | "conf" | "properties" | "toml" => return Some((format!("${{{name}}}"), false)),
        _ if base == "dockerfile" || base.starts_with(".env") => return Some((format!("${{{name}}}"), false)),
        _ => return None,
    };
    Some((expression, true))
}

/// The quoted string round bytes `start..end` of `line`, quotes included.
fn quoted_round(line: &str, start: usize, end: usize) -> Option<(usize, usize)> {
    for quote in ['"', '\'', '`'] {
        let Some(open) = line[..start].rfind(quote) else { continue };
        // (An even count of that quote before it would put it outside a string)
        if line[..open].matches(quote).count() % 2 != 0 {
            continue;
        }
        if let Some(close) = line[end..].find(quote) {
            return Some((open, end + close + 1));
        }
    }
    None
}

/// `line` with the value at `start..end` replaced as `way` says, reading `name`, for `file`. None when the file's
/// language has no environment read.
pub(crate) fn draft_line(line: &str, file: &str, start: usize, end: usize, way: Way, name: &str) -> Option<String> {
    let name = name.trim();
    if name.is_empty() || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') {
        return None;
    }
    match way {
        Way::Placeholder => Some(format!("{}{{{name}}}{}", &line[..start], &line[end..])),
        Way::Env => {
            let env = name.to_ascii_uppercase().replace('-', "_");
            let (read, whole_string) = env_read(file, &env)?;
            if whole_string && let Some((open, close)) = quoted_round(line, start, end) {
                return Some(format!("{}{read}{}", &line[..open], &line[close..]));
            }
            Some(format!("{}{read}{}", &line[..start], &line[end..]))
        }
    }
}

/// A value found again in its file: the file's text as it is now, the hash of its bytes (which the save checks, so
/// a file changed meanwhile isn't written over), the value, and where its line's text is in the file (bytes, without
/// the line's end).
struct Again {
    text: String,
    base: String,
    found: Found,
    line: (usize, usize),
}

/// The value with hash `hash` on line `line` of `file` (from the repo at `git_path`) as it is now, and where. Only a
/// file inside the repository once links are followed, and never one of git's own.
fn find_again(git_path: &Path, repo: &str, file: &str, line: usize, hash: &str, known: &[Known]) -> Result<Again, String> {
    let relative = safe_relative_path(file)?;
    let target = git_path.join(&relative);
    ensure_inside_root(git_path, &target)?;
    if targets_git_dir(&relative) || crate::common::reaches_git_dir(git_path, &target) {
        return Err(String::from("Task Proxy doesn't change files inside .git."));
    }
    let bytes = std::fs::read(&target).map_err(|e| format!("{file} couldn't be read: {e}"))?;
    let base = crate::services::explorer::hash_of(&bytes);
    let text = String::from_utf8(bytes).map_err(|_| format!("{file} isn't UTF-8 text, so it can't be changed here."))?;
    let mut at = 0;
    let mut span = None;
    for (index, whole) in text.split_inclusive('\n').enumerate() {
        if index + 1 == line {
            let body = whole.strip_suffix('\n').map(|b| b.strip_suffix('\r').unwrap_or(b)).unwrap_or(whole);
            span = Some((at, at + body.len()));
            break;
        }
        at += whole.len();
    }
    let (start, end) = span.ok_or_else(|| format!("{file} has no line {line} now. Check it again."))?;
    let found = scan_lines(file, &in_project(repo, file), &[(line, text[start..end].to_string())], known, &CheckSettings::default())
        .into_iter()
        .find(|f| f.finding.hash == hash)
        .ok_or_else(|| format!("{file}:{line} changed since it was checked. Check it again."))?;
    Ok(Again { text, base, found, line: (start, end) })
}

/// The line drafted, as `secrets_fix` would write it (without writing it), for the window to show first.
pub(crate) async fn secrets_draft(app: AppCtx, repo: String, file: String, line: usize, hash: String, way: Way, name: String) -> Result<Value, String> {
    let project = app.state::<CurrentProject>().lock().map_err(|e| e.to_string())?.path.clone();
    let git_path = git_controller::repo_path_of(&app, &repo)?;
    let known = known_for(&app, &project).await;
    crate::app::spawn_blocking(move || {
        let again = find_again(&git_path, &repo, &file, line, &hash, &known)?;
        let (start, end) = again.found.at.ok_or("Nothing to replace on that line.")?;
        let drafted = draft_line(&again.text[again.line.0..again.line.1], &file, start, end, way, &name).ok_or_else(|| match way {
            Way::Env => format!("Task Proxy doesn't know how {file}'s language reads an environment variable. Use a {{VARIABLE}} instead."),
            Way::Placeholder => String::from("Name the variable with letters, digits and _ only."),
        })?;
        // (Only the line drafted goes back, which has no secret left in it, but another secret could be on that line
        // too: it's masked as the check masks it)
        let others = scan_lines(&file, &in_project(&repo, &file), &[(line, drafted.clone())], &known, &CheckSettings::default());
        let spans: Vec<(usize, usize)> = others.iter().filter_map(|f| f.at).collect();
        Ok(json!({ "line": if spans.is_empty() { drafted } else { masked_line(&drafted, &spans) } }))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Replaces the value with hash `hash` on line `line` of `file` (from the repo at `git_path`) as `way` says, reading
/// `name`, and gives the value replaced. Only that line's text changes: every other byte of the file, each line's
/// end and the file's last among them, stays as it was. Saved as Files saves (`explorer::save_file`): only while the
/// file is still as it was read, through a link inside the repository, with its permissions kept.
#[allow(clippy::too_many_arguments)]
fn fix_in(git_path: &Path, repo: &str, file: &str, line: usize, hash: &str, way: Way, name: &str, known: &[Known]) -> Result<String, String> {
    let again = find_again(git_path, repo, file, line, hash, known)?;
    let (start, end) = again.found.at.ok_or("Nothing to replace on that line.")?;
    let (from, to) = again.line;
    let drafted = draft_line(&again.text[from..to], file, start, end, way, name)
        .ok_or_else(|| format!("Task Proxy doesn't know how {file}'s language reads an environment variable. Use a {{VARIABLE}} instead."))?;
    let text = format!("{}{drafted}{}", &again.text[..from], &again.text[to..]);
    crate::services::explorer::save_file(git_path, file, &text, &again.base, false)
        .map_err(|e| format!("{file} couldn't be saved: {}", e.trim_start_matches("Files: ")))?;
    Ok(again.found.value)
}

/// Replaces the value with hash `hash` on line `line` of `file` as `way` says, reading `name`; with `keep`, the value
/// is first kept as the open project's secret variable `name` (defined as secret when it isn't), so it isn't lost.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn secrets_fix(app: AppCtx, repo: String, file: String, line: usize, hash: String, way: Way, name: String, keep: bool) -> Result<String, String> {
    let project = app.state::<CurrentProject>().lock().map_err(|e| e.to_string())?.path.clone();
    let git_path = git_controller::repo_path_of(&app, &repo)?;
    let known = known_for(&app, &project).await;
    let name_kept = name.clone();
    let value = crate::app::spawn_blocking(move || fix_in(&git_path, &repo, &file, line, &hash, way, &name, &known))
        .await
        .map_err(|e| e.to_string())??;
    if keep {
        keep_as_variable(&app, &project, &name_kept, &value)?;
    }
    Ok(format!("Replaced on line {line}.{}", if keep { format!(" Its value is kept as the secret variable {name_kept}.") } else { String::new() }))
}

/// Keeps `value` as the open project's secret variable `name`: its value set, and defined as secret when it isn't.
fn keep_as_variable(app: &AppCtx, project_path: &str, name: &str, value: &str) -> Result<(), String> {
    let changed = crate::services::shared_data::change_project(app, project_path, "secret-check", |project| {
        Some(kept_patch(&project.variables, name, value))
    })?;
    if !changed {
        return Err(String::from("Another project was opened, so the value wasn't kept as a variable."));
    }
    Ok(())
}

/// The patch keeping `value` as secret variable `name`: its value, and its definition as secret when `definitions`
/// has none for it.
fn kept_patch(definitions: &[String], name: &str, value: &str) -> crate::services::shared_data::DataPatch {
    let mut patch = crate::services::shared_data::DataPatch { set: HashMap::from([(name.to_string(), json!(value))]), ..Default::default() };
    if !definitions.iter().any(|d| d.split('|').next().map(str::trim) == Some(name)) {
        let mut definitions = definitions.to_vec();
        definitions.push(format!("{name}|secret|"));
        patch.fields.insert(String::from("variables"), json!(definitions));
    }
    patch
}

/// The escaped line `.gitignore` takes for exactly `file`: its patterns' marks escaped, and its spaces at the end too,
/// which git otherwise drops (a name ending in a space matched the name without it). None for a name with a line end
/// in it, which no line can hold: it would add lines of its own.
pub(crate) fn ignore_line(file: &str) -> Option<String> {
    if file.contains(['\n', '\r']) {
        return None;
    }
    let kept = file.trim_end_matches(' ');
    let mut out = String::from("/");
    for c in kept.chars() {
        if matches!(c, '*' | '?' | '[' | ']' | '\\' | '!' | '#') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push_str(&"\\ ".repeat(file.len() - kept.len()));
    Some(out)
}

/// Adds `file` to the repo's root `.gitignore`. Says whether git still tracks it, which ignoring doesn't change: the
/// window then leaves it out of commits.
pub(crate) async fn secrets_ignore(app: AppCtx, repo: String, file: String) -> Result<Value, String> {
    safe_relative_path(&file)?;
    let line = ignore_line(&file).ok_or_else(|| String::from("A file whose name has a line end in it can't be added to .gitignore."))?;
    let git_path = git_controller::repo_path_of(&app, &repo)?;
    crate::app::spawn_blocking(move || {
        let check = git_controller::check_ignored(&git_path, &file)?;
        if !check.ignored {
            let now = git_controller::read_gitignore(&git_path, ".gitignore")?;
            let mut text = now.clone();
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&line);
            text.push('\n');
            git_controller::save_gitignore(&git_path, ".gitignore", &text)?;
        }
        Ok(json!({ "tracked": check.tracked }))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Marks the value with hash `hash` in `file` as not secret, in the project's `.taskproxy/secret-check.json`.
pub(crate) async fn secrets_not_secret(app: AppCtx, repo: String, file: String, hash: String, what: String) -> Result<String, String> {
    safe_relative_path(&file)?;
    if hash.len() != 16 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(String::from("That isn't a finding's hash."));
    }
    let root = PathBuf::from(app.state::<CurrentProject>().lock().map_err(|e| e.to_string())?.path.clone());
    if root.as_os_str().is_empty() {
        return Err(String::from("Project not loaded."));
    }
    crate::app::spawn_blocking(move || {
        mark_not_secret(&root, &in_project(&repo, &file), &hash, &what, &chrono::Utc::now().format("%Y-%m-%d").to_string())?;
        Ok(format!("Marked as not a secret in .taskproxy/{SETTINGS_FILE}. Commit it so your team isn't asked again."))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Adds the value with hash `hash` in `file` (from the project's root) to the project's values marked as not secret.
/// A settings file that's there but can't be read, such as one a merge left with conflict markers, is left as it is
/// and said: written over, it would lose every value the team had marked.
fn mark_not_secret(root: &Path, file: &str, hash: &str, what: &str, marked: &str) -> Result<(), String> {
    let target = root.join(".taskproxy").join(SETTINGS_FILE);
    let unreadable = |why: &dyn std::fmt::Display| format!(".taskproxy/{SETTINGS_FILE} can't be read ({why}), so nothing was marked. Fix or remove that file first.");
    let mut settings: CheckSettings = match crate::common::read_project_text(root, &target) {
        Ok(text) if text.trim().is_empty() => CheckSettings::default(),
        Ok(text) => serde_json::from_str(&text).map_err(|e| unreadable(&e))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => CheckSettings::default(),
        Err(e) => return Err(unreadable(&e)),
    };
    if !settings.allows(file, hash) {
        settings.not_secrets.push(NotSecret { file: file.to_string(), hash: hash.to_string(), what: what.to_string(), marked: marked.to_string() });
    }
    let text = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    crate::common::write_in_project(root, &target, format!("{text}\n").as_bytes()).map_err(|e| format!("{SETTINGS_FILE} couldn't be saved: {e}"))
}

/// The open project's files about to be committed in repo `repo`, checked: `files`, or every changed file.
pub(crate) async fn secrets_check(app: AppCtx, repo: String, files: Option<Vec<String>>) -> Result<Vec<Finding>, String> {
    let project = app.state::<CurrentProject>().lock().map_err(|e| e.to_string())?.path.clone();
    let files = match files {
        Some(files) => files,
        None => {
            let changes = git_controller::get_git_changes(repo.clone(), None, app.state(), app.state()).await?;
            changes.iter().filter_map(|line| crate::services::commit_queue::change_name(line)).collect()
        }
    };
    check_commit(&app, &project, &repo, &files).await
}

// ---- History ----

/// The commits of HEAD's branch to look through: those on its remote (its upstream, else every remote branch), then
/// those not pushed yet, each with whether it's pushed. At most `MOST_COMMITS`, newest first.
fn branch_commits(repository: &Repository) -> Result<Vec<(Oid, bool)>, String> {
    let mut pushed_walk = repository.revwalk().map_err(|e| e.to_string())?;
    pushed_walk.set_sorting(Sort::TIME).map_err(|e| e.to_string())?;
    let head = repository.head().map_err(|_| String::from("The repository has no commits yet."))?;
    let upstream = head
        .name()
        .ok()
        .and_then(|name| repository.branch_upstream_name(name).ok())
        .and_then(|name| name.as_str().ok().map(str::to_string));
    let mut any = false;
    match upstream.and_then(|name| repository.refname_to_id(&name).ok()) {
        Some(oid) => {
            pushed_walk.push(oid).map_err(|e| e.to_string())?;
            any = true;
        }
        None => {
            if pushed_walk.push_glob("refs/remotes/*").is_ok() {
                any = repository.references_glob("refs/remotes/*").map(|mut r| r.next().is_some()).unwrap_or(false);
            }
        }
    }
    let mut commits = Vec::new();
    let mut pushed: HashSet<Oid> = HashSet::new();
    if any {
        for oid in pushed_walk.flatten().take(MOST_COMMITS) {
            pushed.insert(oid);
            commits.push((oid, true));
        }
    }
    let mut local = repository.revwalk().map_err(|e| e.to_string())?;
    local.set_sorting(Sort::TIME).map_err(|e| e.to_string())?;
    if let Some(target) = head.target() {
        local.push(target).map_err(|e| e.to_string())?;
    }
    for oid in local.flatten().take(MOST_COMMITS) {
        if !pushed.contains(&oid) {
            commits.push((oid, false));
        } else {
            break;
        }
    }
    Ok(commits)
}

/// The secrets each commit of HEAD's branch added (as `branch_commits` lists them), each once, at the commit it came
/// in with.
pub(crate) fn history(repository: &Repository, repo: &str, known: &[Known], settings: &CheckSettings) -> Result<Vec<Found>, String> {
    let commits = branch_commits(repository)?;
    let mut by_hash: BTreeMap<String, Found> = BTreeMap::new();
    let mut blobs_seen: HashSet<(Oid, Option<Oid>)> = HashSet::new();
    for (oid, pushed) in commits {
        let commit = repository.find_commit(oid).map_err(|e| e.to_string())?;
        let tree = commit.tree().map_err(|e| e.to_string())?;
        let parent = commit.parent(0).ok().and_then(|p| p.tree().ok());
        let diff = repository.diff_tree_to_tree(parent.as_ref(), Some(&tree), None).map_err(|e| e.to_string())?;
        for delta in diff.deltas() {
            if !matches!(delta.status(), git2::Delta::Added | git2::Delta::Modified | git2::Delta::Renamed | git2::Delta::Copied) {
                continue;
            }
            let Some(file) = delta.new_file().path().map(|p| p.to_string_lossy().replace('\\', "/")) else { continue };
            let new_id = delta.new_file().id();
            let old_id = (delta.status() != git2::Delta::Added).then(|| delta.old_file().id());
            if !blobs_seen.insert((new_id, old_id)) {
                continue;
            }
            let in_project = in_project(repo, &file);
            let mut found: Vec<Found> = Vec::new();
            if delta.status() == git2::Delta::Added
                && let Some(one) = file_finding(&file, &in_project, settings)
            {
                found.push(one);
            }
            if let Ok(blob) = repository.find_blob(new_id)
                && blob.size() <= LARGEST_FILE
                && !blob.is_binary()
            {
                let old = old_id.and_then(|id| repository.find_blob(id).ok());
                let added = added_lines(old.as_ref().map(|b| b.content()), blob.content());
                found.extend(scan_lines(&file, &in_project, &added, known, settings));
            }
            for mut one in found {
                one.finding.commit = Some(oid.to_string());
                one.finding.pushed = Some(pushed);
                // (Newest first: an older commit with the same value is where it came in)
                by_hash.insert(one.finding.hash.clone(), one);
            }
        }
        if by_hash.len() >= MOST_FINDINGS {
            break;
        }
    }
    let mut found: Vec<Found> = by_hash.into_values().collect();
    found.sort_by(|a, b| a.finding.file.cmp(&b.finding.file).then(a.finding.line.cmp(&b.finding.line)));
    Ok(found)
}

/// The secrets in the open project's repo `repo`'s branch history, pushed or not yet.
pub(crate) async fn secrets_history(app: AppCtx, repo: String) -> Result<Vec<Finding>, String> {
    let project = app.state::<CurrentProject>().lock().map_err(|e| e.to_string())?.path.clone();
    let git_path = git_controller::repo_path_of(&app, &repo)?;
    let known = known_for(&app, &project).await;
    crate::app::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        let settings = read_settings(Path::new(&project));
        Ok(history(&repository, &repo, &known, &settings)?.into_iter().map(|f| f.finding).collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A value taken out of history: wherever it is, or only in the files named (from the repo's root).
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Take {
    pub value: String,
    /// A value too short to be told from ordinary text (a five-letter password a connection string had) is taken
    /// out only of the files it was found in: everywhere, it would also change every word that holds those letters.
    pub only_in: Option<HashSet<String>>,
}

impl Take {
    /// `value` taken out wherever it is (the history check makes its takes with `takes_of`).
    #[cfg(test)]
    fn everywhere(value: &str) -> Take {
        Take { value: value.to_string(), only_in: None }
    }

    fn applies_to(&self, path: &str) -> bool {
        self.only_in.as_ref().is_none_or(|files| files.contains(path))
    }
}

/// `bytes` with each of `values` replaced by `REMOVED`, or None when it holds none of them. Bytes, not text: a file
/// in another encoding than UTF-8 keeps every other byte as it was.
fn bytes_without(bytes: &[u8], values: &[&[u8]]) -> Option<Vec<u8>> {
    let mut now: Option<Vec<u8>> = None;
    for value in values.iter().filter(|v| !v.is_empty()) {
        let from = now.as_deref().unwrap_or(bytes);
        let mut out: Vec<u8> = Vec::new();
        let (mut at, mut last) = (0, 0);
        while at + value.len() <= from.len() {
            // (To the value's first byte, then compared whole)
            let Some(next) = from[at..=from.len() - value.len()].iter().position(|b| *b == value[0]) else { break };
            at += next;
            if from[at..].starts_with(value) {
                out.extend_from_slice(&from[last..at]);
                out.extend_from_slice(REMOVED.as_bytes());
                at += value.len();
                last = at;
            } else {
                at += 1;
            }
        }
        if last > 0 {
            out.extend_from_slice(&from[last..]);
            now = Some(out);
        }
    }
    now
}

/// What's already rewritten: a blob or tree, and its path when a value taken out of named files only could make it
/// differ from the same blob or tree elsewhere ("" when its path doesn't matter).
type Rewritten = HashMap<(Oid, String), Option<Oid>>;

fn rewritten_key(id: Oid, path: &str, tree: bool, takes: &[Take]) -> (Oid, String) {
    let under = format!("{path}/");
    let matters = takes
        .iter()
        .filter_map(|take| take.only_in.as_ref())
        .flatten()
        .any(|file| if tree { file.starts_with(&under) } else { file == path });
    (id, if matters { path.to_string() } else { String::new() })
}

/// `tree` (at `path` from the repo's root, "" for the root) with `takes` replaced by `REMOVED` in every text file,
/// as a new tree (None when it had none of them). Blobs and trees already rewritten are taken from `done`.
fn tree_without(repository: &Repository, tree: &git2::Tree, path: &str, takes: &[Take], done: &mut Rewritten) -> Result<Option<Oid>, String> {
    let key = if path.is_empty() { (tree.id(), String::new()) } else { rewritten_key(tree.id(), path, true, takes) };
    if let Some(known) = done.get(&key) {
        return Ok(*known);
    }
    let mut builder: Option<git2::TreeBuilder> = None;
    for entry in tree.iter() {
        let name = String::from_utf8_lossy(entry.name_bytes()).to_string();
        let entry_path = if path.is_empty() { name } else { format!("{path}/{name}") };
        let replaced = match entry.kind() {
            Some(git2::ObjectType::Tree) => {
                let sub = repository.find_tree(entry.id()).map_err(|e| e.to_string())?;
                tree_without(repository, &sub, &entry_path, takes, done)?
            }
            Some(git2::ObjectType::Blob) => {
                let key = rewritten_key(entry.id(), &entry_path, false, takes);
                if let Some(known) = done.get(&key) {
                    *known
                } else {
                    let blob = repository.find_blob(entry.id()).map_err(|e| e.to_string())?;
                    let values: Vec<&[u8]> = takes.iter().filter(|take| take.applies_to(&entry_path)).map(|take| take.value.as_bytes()).collect();
                    let new = match (blob.is_binary(), bytes_without(blob.content(), &values)) {
                        (false, Some(bytes)) => Some(repository.blob(&bytes).map_err(|e| e.to_string())?),
                        _ => None,
                    };
                    done.insert(key, new);
                    new
                }
            }
            _ => None,
        };
        if let Some(new) = replaced {
            let builder = match &mut builder {
                Some(b) => b,
                None => builder.insert(repository.treebuilder(Some(tree)).map_err(|e| e.to_string())?),
            };
            builder.insert(entry.name_bytes(), new, entry.filemode()).map_err(|e| e.to_string())?;
        }
    }
    let new = match builder {
        Some(b) => Some(b.write().map_err(|e| e.to_string())?),
        None => None,
    };
    done.insert(key, new);
    Ok(new)
}

/// Replaces `takes` with `REMOVED` in the files of every commit of every local branch (and the tags on them), each
/// commit otherwise as it was (`git_maintenance::recommit`), then checks the new HEAD out (the working tree was
/// clean, so only the files rewritten change). How many commits changed.
pub(crate) fn replace_in_history(repository: &Repository, takes: &[Take]) -> Result<usize, String> {
    let moved = rewrite_history(repository, takes)?;
    take_rewritten(repository, &moved)?;
    Ok(moved.len())
}

/// The commits `replace_in_history` makes again, each old commit with its new one, written but not yet on any branch.
fn rewrite_history(repository: &Repository, takes: &[Take]) -> Result<HashMap<Oid, Oid>, String> {
    // (The longest first, so a value holding another is taken out whole)
    let mut takes: Vec<Take> = takes.iter().filter(|take| !take.value.is_empty()).cloned().collect();
    takes.sort_by(|a, b| b.value.len().cmp(&a.value.len()).then_with(|| a.value.cmp(&b.value)));
    if takes.is_empty() {
        return Err(String::from("Nothing to take out of the history."));
    }
    crate::services::git_maintenance::require_clean(repository)?;
    crate::services::git_maintenance::note_before(repository, &format!("replace {} secret value{} in history", takes.len(), if takes.len() == 1 { "" } else { "s" }))?;
    let mut walk = repository.revwalk().map_err(|e| e.to_string())?;
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::REVERSE).map_err(|e| e.to_string())?;
    walk.push_glob("refs/heads/*").map_err(|e| e.to_string())?;
    let _ = walk.push_glob("refs/tags/*");
    let mut moved: HashMap<Oid, Oid> = HashMap::new();
    let mut done = Rewritten::new();
    for oid in walk.flatten() {
        let commit = repository.find_commit(oid).map_err(|e| e.to_string())?;
        let tree = commit.tree().map_err(|e| e.to_string())?;
        let new_tree = tree_without(repository, &tree, "", &takes, &mut done)?;
        let parents: Vec<Oid> = commit.parent_ids().map(|p| *moved.get(&p).unwrap_or(&p)).collect();
        let same_parents = parents.iter().zip(commit.parent_ids()).all(|(a, b)| *a == b);
        if new_tree.is_none() && same_parents {
            continue;
        }
        let new = crate::services::git_maintenance::recommit(repository, &commit, new_tree.unwrap_or(tree.id()), &parents)?;
        moved.insert(oid, new);
    }
    Ok(moved)
}

/// Puts the commits `moved` made on the branches and tags, after checking out the files of the branch checked out as
/// rewritten. Checked out safely and first: a file changed while history was rewritten (it can take a while) stops it
/// there, nothing moved and the change kept, where a forced checkout after moving the branches wrote over it.
fn take_rewritten(repository: &Repository, moved: &HashMap<Oid, Oid>) -> Result<(), String> {
    if let Ok(head) = repository.head()
        && head.is_branch()
        && let Some(new) = head.target().and_then(|at| moved.get(&at))
    {
        let commit = repository.find_commit(*new).map_err(|e| e.to_string())?;
        let mut options = git2::build::CheckoutBuilder::new();
        options.safe();
        repository.checkout_tree(commit.as_object(), Some(&mut options)).map_err(|err| {
            if err.code() == git2::ErrorCode::Conflict {
                String::from("Files changed while the history was being rewritten, so it wasn't changed. Commit or stash them, then replace it again.")
            } else {
                err.to_string()
            }
        })?;
    }
    crate::services::git_maintenance::move_refs(repository, moved)
}

/// What to take out of history for the findings `found`: each value once, a value shorter than `SHORTEST_VALUE` only
/// from the files it was found in.
fn takes_of(found: Vec<Found>) -> Vec<Take> {
    let mut by_value: BTreeMap<String, Option<HashSet<String>>> = BTreeMap::new();
    for one in found.into_iter().filter(|f| f.finding.kind != Kind::File && !f.value.is_empty()) {
        let short = one.value.chars().count() < SHORTEST_VALUE;
        if let Some(files) = by_value.entry(one.value).or_insert_with(|| short.then(HashSet::new)) {
            files.insert(one.finding.file);
        }
    }
    by_value.into_iter().map(|(value, only_in)| Take { value, only_in }).collect()
}

/// Takes the values of the findings `hashes` (from a history check) out of every commit of the open project's repo
/// `repo`. The values are found again here, so the window never has them.
pub(crate) async fn secrets_remove_from_history(app: AppCtx, repo: String, hashes: Vec<String>) -> Result<String, String> {
    let project = app.state::<CurrentProject>().lock().map_err(|e| e.to_string())?.path.clone();
    let git_path = git_controller::repo_path_of(&app, &repo)?;
    let known = known_for(&app, &project).await;
    let held = crate::services::git_maintenance::hold(&git_path)?;
    let changed = crate::app::spawn_blocking(move || {
        let _held = held;
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        let found = history(&repository, &repo, &known, &CheckSettings::default())?;
        let values = takes_of(found.into_iter().filter(|f| hashes.contains(&f.finding.hash)).collect());
        if values.is_empty() {
            return Err(String::from("Those values aren't in the history any more. Check it again."));
        }
        replace_in_history(&repository, &values)
    })
    .await
    .map_err(|e| e.to_string())??;
    Ok(format!(
        "Replaced in {changed} commit{}. Compact the repository and force push from the Maintenance tab to send it, then everyone else working on it must clone it afresh.",
        if changed == 1 { "" } else { "s" }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use git2::Signature;

    /// Made-up values only, put together as the tests run, so no file here holds anything that looks like a key,
    /// and this file's own check (and any scanner's) finds nothing in it.
    fn made_up(prefix: &str, body: &str, length: usize) -> String {
        let mut value = format!("{prefix}{body}");
        let filler = "TestOnly0Fake1Value2NotReal3";
        while value.len() < length {
            value.push_str(filler);
        }
        value.truncate(length);
        value
    }

    fn github() -> String {
        made_up(&format!("{}{}_", "gh", "p"), "", 40)
    }

    fn aws() -> String {
        made_up(&format!("{}{}", "AK", "IA"), "TESTONLYFAKE1234", 20)
    }

    fn sig() -> Signature<'static> {
        Signature::new("Test", "test@example.com", &git2::Time::new(1_700_000_000, 0)).unwrap()
    }

    fn commit(repository: &Repository, files: &[(&str, &str)], message: &str) -> Oid {
        let root = repository.workdir().unwrap().to_path_buf();
        let mut index = repository.index().unwrap();
        for (path, text) in files {
            let full = root.join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(&full, text).unwrap();
            index.add_path(Path::new(path)).unwrap();
        }
        index.write().unwrap();
        let tree = repository.find_tree(index.write_tree().unwrap()).unwrap();
        let parents: Vec<git2::Commit> = repository.head().ok().and_then(|h| h.peel_to_commit().ok()).into_iter().collect();
        let parents: Vec<&git2::Commit> = parents.iter().collect();
        repository.commit(Some("HEAD"), &sig(), &sig(), message, &tree, &parents).unwrap()
    }

    fn known(name: &str, value: &str) -> Known {
        Known { name: name.into(), value: value.into(), setting: None }
    }

    #[test]
    fn no_shapes_own_text_is_found_by_a_shape() {
        for shape in SHAPES {
            let lines = [(1, shape.pattern.to_string())];
            let found = scan_lines("x.rs", "x.rs", &lines, &[], &CheckSettings::default());
            assert!(found.is_empty(), "{} found itself", shape.id);
        }
    }

    #[test]
    fn a_secret_variables_value_is_found_exactly_and_named() {
        let value = "proj-db-pass-TestOnly-77";
        let line = format!("let password = \"{value}\";");
        let found = scan_lines("src/db.rs", "app/src/db.rs", &[(4, line)], &[known("db_password", value)], &CheckSettings::default());
        assert_eq!(found.len(), 1);
        let f = &found[0].finding;
        assert_eq!((f.file.as_str(), f.line, f.kind, f.variable.as_deref()), ("src/db.rs", Some(4), Kind::Variable, Some("db_password")));
        assert_eq!(f.hash, hash_of("app/src/db.rs", value));
        assert_eq!(f.masked, "•••••••• (24 characters)");
        assert_eq!(f.context.as_deref(), Some("let password = \"••••••••\";"));
        let sent = serde_json::to_string(&f).unwrap();
        assert!(!sent.contains(value), "a finding never carries the value");
    }

    /// A plugin's secret setting found in a line says which setting it is, never that it's a variable.
    #[test]
    fn a_plugin_settings_value_is_found_and_named_as_that_setting() {
        let value = "plugin-token-TestOnly-2";
        let setting = Known { name: String::from("github_token"), value: value.into(), setting: Some(String::from("GitHub's Token setting")) };
        let found = scan_lines("ci.yml", "ci.yml", &[(3, format!("token: {value}"))], &[setting], &CheckSettings::default());
        assert_eq!(found.len(), 1);
        let f = &found[0].finding;
        assert_eq!((f.what.as_str(), f.variable.clone(), f.name.as_str(), f.kind), ("the value of GitHub's Token setting", None, "github_token", Kind::Variable));
        assert!(!serde_json::to_string(f).unwrap().contains(value));
    }

    #[test]
    fn common_token_shapes_are_found_with_their_prefix_shown_and_names_suggested() {
        let (gh, key) = (github(), aws());
        let lines = vec![(1, format!("GITHUB_TOKEN={gh}")), (2, format!("  awsKeyId: '{key}'")), (3, String::from("nothing here"))];
        let found = scan_lines(".env.local", ".env.local", &lines, &[], &CheckSettings::default());
        let seen: Vec<(Option<usize>, &str, &str, &str)> = found.iter().map(|f| (f.finding.line, f.finding.what.as_str(), f.finding.masked.as_str(), f.finding.name.as_str())).collect();
        assert_eq!(
            seen,
            [
                (Some(1), "a GitHub token", "ghp_•••••••• (40 characters)", "GITHUB_TOKEN"),
                (Some(2), "an AWS access key", "•••••••• (20 characters)", "AWS_KEY_ID")
            ]
        );
        assert!(found.iter().all(|f| f.finding.revoke.is_some()));
    }

    #[test]
    fn placeholders_and_documented_examples_are_not_secrets() {
        let lines = vec![
            (1, String::from("url = \"postgres://app:{DB_PASSWORD}@db/app\"")),
            (2, String::from("url = \"postgres://app:$PASSWORD@db/app\"")),
            (3, format!("key = \"{}\"", made_up(&format!("{}{}", "AK", "IA"), "IOSFODNN7EXAMPLE", 20))),
            (4, format!("token = \"{}{}\"", "gh", "p_xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx")),
        ];
        assert!(scan_lines("a.toml", "a.toml", &lines, &[], &CheckSettings::default()).is_empty());
        // (Put together here, so this file holds no connection string with a password)
        let real = vec![(1, format!("url = \"postgres://app:{}@db/app\"", "Kq7-TestOnly-pass"))];
        let found = scan_lines("a.toml", "a.toml", &real, &[], &CheckSettings::default());
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].value, "Kq7-TestOnly-pass");
        assert_eq!(found[0].finding.name, "DATABASE_URL");
    }

    #[test]
    fn a_value_marked_not_secret_in_that_file_isnt_found_again_but_elsewhere_is() {
        let value = "shared-sample-TestOnly-9";
        let settings = CheckSettings { not_secrets: vec![NotSecret { file: String::from("docs/a.md"), hash: hash_of("docs/a.md", value), what: String::new(), marked: String::new() }] };
        let lines = [(1, format!("key: {value}"))];
        assert!(scan_lines("docs/a.md", "docs/a.md", &lines, &[known("key", value)], &settings).is_empty());
        assert_eq!(scan_lines("docs/b.md", "docs/b.md", &lines, &[known("key", value)], &settings).len(), 1);
    }

    #[test]
    fn files_that_usually_hold_secrets_are_named_and_examples_are_not() {
        for (path, what) in [
            (".env", Some("an environment file")),
            ("app/.env.production", Some("an environment file")),
            (".env.example", None),
            ("keys/id_ed25519", Some("an SSH private key")),
            ("keys/id_ed25519.pub", None),
            ("certs/server.pem", Some("a key or certificate store")),
            ("prod.tfvars", Some("a file that usually holds credentials")),
            ("src/main.rs", None),
        ] {
            assert_eq!(secret_file(path), what, "{path}");
        }
    }

    #[test]
    fn known_values_are_the_secret_variables_and_tokens_longest_first() {
        let global = HashMap::from([
            (String::from("deploy_key"), json!("global-deploy-TestOnly")),
            (String::from("region"), json!("us-east-region-name")),
            (String::from("git_pat"), json!("global-pat-TestOnly-long")),
        ]);
        let project = HashMap::from([
            (String::from("api_key"), json!("project-api-TestOnly")),
            (String::from("short_one"), json!("tiny")),
            (String::from("_environments"), json!([{ "name": "dev", "variables": { "api_key": "dev-api-TestOnly-1", "color": "plain-colour-value" } }])),
        ]);
        let known = known_values(&global, &["deploy_key|secret|".into(), "region|text|".into()], &project, &["api_key|secret|".into(), "short_one|secret|".into(), "color|text|".into()]);
        let names: Vec<(&str, &str)> = known.iter().map(|k| (k.name.as_str(), k.value.as_str())).collect();
        assert_eq!(
            names,
            [
                ("git_pat", "global-pat-TestOnly-long"),
                ("deploy_key", "global-deploy-TestOnly"),
                ("api_key", "project-api-TestOnly"),
                ("api_key", "dev-api-TestOnly-1"),
            ]
        );
    }

    #[test]
    fn a_line_is_drafted_with_a_placeholder_or_the_files_own_environment_read() {
        let line = r#"const key = "VALUE-TestOnly";"#;
        let (start, end) = (13, 27);
        assert_eq!(&line[start..end], "VALUE-TestOnly");
        assert_eq!(draft_line(line, "src/a.ts", start, end, Way::Env, "api_key").as_deref(), Some("const key = process.env.API_KEY;"));
        assert_eq!(draft_line(line, "src/a.ts", start, end, Way::Placeholder, "api_key").as_deref(), Some(r#"const key = "{api_key}";"#));
        let ps = "$headers = @{ Authorization = \"Bearer VALUE-TestOnly\" }";
        let at = ps.find("VALUE").unwrap();
        assert_eq!(draft_line(ps, "deploy.ps1", at, at + 14, Way::Env, "token").as_deref(), Some("$headers = @{ Authorization = \"Bearer $env:TOKEN\" }"));
        let workflow = "        token: VALUE-TestOnly";
        let at = workflow.find("VALUE").unwrap();
        assert_eq!(draft_line(workflow, ".github/workflows/ci.yml", at, at + 14, Way::Env, "deploy_token").as_deref(), Some("        token: ${{ secrets.DEPLOY_TOKEN }}"));
        assert_eq!(draft_line("x = VALUE-TestOnly", "data.json", 4, 18, Way::Env, "k"), None, "no environment read in JSON");
        assert_eq!(draft_line(line, "src/a.ts", start, end, Way::Placeholder, "bad name"), None);
    }

    #[test]
    fn a_files_ignore_line_matches_only_that_file() {
        assert_eq!(ignore_line(".env").as_deref(), Some("/.env"));
        assert_eq!(ignore_line("config/[prod]*.json").as_deref(), Some("/config/\\[prod\\]\\*.json"));
    }

    /// A name ending in spaces keeps them in its line (git drops spaces at a line's end unless escaped, so the line
    /// ignored another file), and a name with a line end in it gets no line (it added lines of its own).
    #[test]
    fn an_ignore_line_keeps_a_names_end_spaces_and_refuses_a_line_end() {
        let dir = tempfile::tempdir().unwrap();
        let repository = Repository::init(dir.path()).unwrap();
        let line = ignore_line("secret.txt  ").unwrap();
        assert_eq!(line, "/secret.txt\\ \\ ");
        std::fs::write(dir.path().join(".gitignore"), format!("{line}\n")).unwrap();
        assert!(repository.is_path_ignored("secret.txt  ").unwrap());
        assert!(!repository.is_path_ignored("secret.txt").unwrap(), "only the file named");
        assert_eq!(ignore_line("a.env\n!important.txt"), None);
        assert_eq!(ignore_line("a.env\r"), None);
    }

    /// What a commit would add is checked, never what HEAD already had, and a new file whole.
    #[test]
    fn only_the_lines_a_commit_adds_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let repository = Repository::init(dir.path()).unwrap();
        let old = "old-value-TestOnly-1";
        let new = "new-value-TestOnly-2";
        commit(&repository, &[("config.txt", &format!("a = {old}\n"))], "First");
        std::fs::write(dir.path().join("config.txt"), format!("a = {old}\nb = {new}\n")).unwrap();
        std::fs::write(dir.path().join(".env"), "PLAIN=1\n").unwrap();
        let known = [known("old", old), known("new", new)];
        let found = about_to_commit(&repository, dir.path(), "", &["config.txt".into(), ".env".into(), "gone.txt".into()], &known, &CheckSettings::default());
        let seen: Vec<(&str, Option<usize>, Kind)> = found.iter().map(|f| (f.finding.file.as_str(), f.finding.line, f.finding.kind)).collect();
        assert_eq!(seen, [("config.txt", Some(2), Kind::Variable), (".env", None, Kind::File)]);
        assert_eq!(found[0].finding.variable.as_deref(), Some("new"));
    }

    /// The history check finds a value where it came in, whether that commit is pushed, and Replace in History takes
    /// it out of every commit, leaving the files as they were otherwise.
    #[test]
    fn a_secret_in_history_is_found_where_it_came_in_and_replaced_in_every_commit() {
        let dir = tempfile::tempdir().unwrap();
        let repository = Repository::init(dir.path()).unwrap();
        let gh = github();
        commit(&repository, &[("README.md", "hello\n")], "Start");
        let leaked = commit(&repository, &[("deploy.ps1", &format!("$token = '{gh}'\n"))], "Deploy");
        // The remote has it: a remote branch at that commit
        repository.reference("refs/remotes/origin/main", leaked, true, "test").unwrap();
        commit(&repository, &[("deploy.ps1", &format!("$token = '{gh}'\nWrite-Host done\n"))], "More");
        let found = history(&repository, "", &[], &CheckSettings::default()).unwrap();
        assert_eq!(found.len(), 1);
        let f = &found[0].finding;
        assert_eq!((f.file.as_str(), f.line, f.commit.clone(), f.pushed), ("deploy.ps1", Some(1), Some(leaked.to_string()), Some(true)));
        let changed = replace_in_history(&repository, &[Take::everywhere(&gh)]).unwrap();
        assert_eq!(changed, 2, "the commit it came in with and the one after");
        let head = repository.head().unwrap().peel_to_commit().unwrap();
        let blob = head.tree().unwrap().get_path(Path::new("deploy.ps1")).unwrap().to_object(&repository).unwrap().peel_to_blob().unwrap();
        assert_eq!(std::str::from_utf8(blob.content()).unwrap(), format!("$token = '{REMOVED}'\nWrite-Host done\n"));
        assert_eq!(head.message().ok(), Some("More"));
        assert_eq!(std::fs::read_to_string(dir.path().join("deploy.ps1")).unwrap(), format!("$token = '{REMOVED}'\nWrite-Host done\n"), "the files checked out follow");
        let mut walk = repository.revwalk().unwrap();
        walk.push_head().unwrap();
        for oid in walk.flatten() {
            let tree = repository.find_commit(oid).unwrap().tree().unwrap();
            if let Ok(entry) = tree.get_path(Path::new("deploy.ps1")) {
                let blob = repository.find_blob(entry.id()).unwrap();
                assert!(!String::from_utf8_lossy(blob.content()).contains(&gh));
            }
        }
        let still = history(&repository, "", &[], &CheckSettings::default()).unwrap();
        assert_eq!(still.len(), 1, "origin still has it until it's force pushed");
        // Once force pushed, origin's branch is the rewritten one
        let head = repository.head().unwrap().target().unwrap();
        repository.reference("refs/remotes/origin/main", head, true, "test").unwrap();
        assert!(history(&repository, "", &[], &CheckSettings::default()).unwrap().is_empty());
    }

    /// A file changed while history was rewritten keeps its change, and the branch stays where it was: the files are
    /// checked out safely before any branch moves (a forced checkout after moving them wrote over the change).
    #[test]
    fn a_file_changed_while_history_is_rewritten_keeps_its_change() {
        let dir = tempfile::tempdir().unwrap();
        let repository = Repository::init(dir.path()).unwrap();
        let value = "rewrite-pass-TestOnly-6";
        let before = commit(&repository, &[("deploy.ps1", &format!("$pass = '{value}'\n"))], "Deploy");
        let moved = rewrite_history(&repository, &[Take::everywhere(value)]).unwrap();
        assert_eq!(moved.len(), 1);
        std::fs::write(dir.path().join("deploy.ps1"), "my edit\n").unwrap();
        let err = take_rewritten(&repository, &moved).unwrap_err();
        assert!(err.contains("changed while"), "{err}");
        assert_eq!(std::fs::read_to_string(dir.path().join("deploy.ps1")).unwrap(), "my edit\n");
        assert_eq!(repository.head().unwrap().target(), Some(before), "the branch wasn't moved");
        // Clean again, it's taken
        std::fs::write(dir.path().join("deploy.ps1"), format!("$pass = '{value}'\n")).unwrap();
        take_rewritten(&repository, &moved).unwrap();
        assert_eq!(std::fs::read_to_string(dir.path().join("deploy.ps1")).unwrap(), format!("$pass = '{REMOVED}'\n"));
        assert_eq!(repository.head().unwrap().target(), moved.get(&before).copied());
    }

    /// Replacing a value in history changes only that value's bytes: a file in another encoding than UTF-8 keeps its
    /// other bytes (read as text, each became a replacement character in every commit).
    #[test]
    fn a_value_taken_out_of_history_leaves_a_file_that_isnt_utf8_otherwise_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let repository = Repository::init(dir.path()).unwrap();
        let value = "legacy-pass-TestOnly-5";
        let mut latin = b"; caf\xE9 settings\r\npassword=".to_vec();
        latin.extend_from_slice(value.as_bytes());
        latin.extend_from_slice(b"\r\nname=Ren\xE9e\r\n");
        std::fs::write(dir.path().join("app.ini"), &latin).unwrap();
        let mut index = repository.index().unwrap();
        index.add_path(Path::new("app.ini")).unwrap();
        index.write().unwrap();
        let tree = repository.find_tree(index.write_tree().unwrap()).unwrap();
        repository.commit(Some("HEAD"), &sig(), &sig(), "Settings", &tree, &[]).unwrap();
        assert_eq!(replace_in_history(&repository, &[Take::everywhere(value)]).unwrap(), 1);
        let head = repository.head().unwrap().peel_to_tree().unwrap();
        let blob = repository.find_blob(head.get_path(Path::new("app.ini")).unwrap().id()).unwrap();
        let mut wanted = b"; caf\xE9 settings\r\npassword=".to_vec();
        wanted.extend_from_slice(REMOVED.as_bytes());
        wanted.extend_from_slice(b"\r\nname=Ren\xE9e\r\n");
        assert_eq!(blob.content(), wanted.as_slice());
        assert_eq!(bytes_without(b"aXbXXc", &[b"X"]), Some(format!("a{REMOVED}b{REMOVED}{REMOVED}c").into_bytes()));
        assert_eq!(bytes_without(b"abc", &[b"X", b"abcd"]), None);
    }

    /// A short value, such as a connection string's five-letter password, is taken out of the files it was found in
    /// and nowhere else (taken out everywhere, every word holding those letters changed in every commit).
    #[test]
    fn a_short_value_is_taken_out_of_history_only_in_the_files_it_was_found_in() {
        let dir = tempfile::tempdir().unwrap();
        let repository = Repository::init(dir.path()).unwrap();
        let short = format!("{}{}", "adm", "in");
        let long = "long-secret-TestOnly-value";
        let config = format!("url = \"postgres://app:{short}@db/app\"\nkey = {long}\n");
        commit(&repository, &[("config/db.toml", &config), ("src/users.rs", &format!("fn is_{short}() {{}} // {long}\n")), ("config/roles.txt", &format!("{short}\n"))], "Start");
        let found = history(&repository, "", &[known("api_key", long)], &CheckSettings::default()).unwrap();
        let takes = takes_of(found);
        let files = |value: &str| takes.iter().find(|t| t.value == value).unwrap().only_in.clone();
        assert_eq!(files(&short), Some(HashSet::from([String::from("config/db.toml")])));
        assert_eq!(files(long), None, "a value long enough is taken out wherever it is");
        replace_in_history(&repository, &takes).unwrap();
        let read = |path: &str| std::fs::read_to_string(dir.path().join(path)).unwrap();
        assert_eq!(read("config/db.toml"), format!("url = \"postgres://app:{REMOVED}@db/app\"\nkey = {REMOVED}\n"));
        assert_eq!(read("src/users.rs"), format!("fn is_{short}() {{}} // {REMOVED}\n"));
        assert_eq!(read("config/roles.txt"), format!("{short}\n"));
    }

    /// A fix changes its line's value and no other byte: mixed line ends and a last line without one stay, and so do
    /// the file's permissions (every line was written again with one kind of end, in a new file).
    #[test]
    fn a_fix_changes_only_its_line_and_keeps_line_ends_and_permissions() {
        let dir = tempfile::tempdir().unwrap();
        let value = "deploy-pass-TestOnly-3";
        let text = format!("#!/bin/sh\r\nexport PASS=\"{value}\"\necho done");
        std::fs::write(dir.path().join("deploy.sh"), &text).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(dir.path().join("deploy.sh"), std::fs::Permissions::from_mode(0o755)).unwrap();
        }
        let known = [known("deploy_pass", value)];
        let hash = hash_of("deploy.sh", value);
        assert_eq!(fix_in(dir.path(), "", "deploy.sh", 2, &hash, Way::Env, "deploy_pass", &known).as_deref(), Ok(value));
        assert_eq!(std::fs::read_to_string(dir.path().join("deploy.sh")).unwrap(), "#!/bin/sh\r\nexport PASS=\"${DEPLOY_PASS}\"\necho done");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.path().join("deploy.sh")).unwrap().permissions().mode() & 0o777, 0o755);
        }
        // Fixed already: the value isn't on that line any more
        assert!(fix_in(dir.path(), "", "deploy.sh", 2, &hash, Way::Env, "deploy_pass", &known).unwrap_err().contains("changed since"));
        assert!(fix_in(dir.path(), "", "deploy.sh", 9, &hash, Way::Env, "deploy_pass", &known).unwrap_err().contains("no line 9"));
    }

    /// A fix never reads or writes git's own files, nor a file a link leads to outside the repository.
    #[test]
    fn a_fix_is_refused_in_gits_own_files_and_outside_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".git")).unwrap();
        let value = "remote-pass-TestOnly-4";
        let line = format!("url = https://sam:{value}@example.com/x.git\n");
        std::fs::write(root.join(".git/config"), &line).unwrap();
        std::fs::write(dir.path().join("outside.txt"), &line).unwrap();
        let known = [known("remote_pass", value)];
        let err = fix_in(&root, "", ".git/config", 1, &hash_of(".git/config", value), Way::Placeholder, "remote_pass", &known).unwrap_err();
        assert!(err.contains(".git"), "{err}");
        assert_eq!(std::fs::read_to_string(root.join(".git/config")).unwrap(), line);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("outside.txt"), root.join("link.txt")).unwrap();
            let err = fix_in(&root, "", "link.txt", 1, &hash_of("link.txt", value), Way::Placeholder, "remote_pass", &known).unwrap_err();
            assert!(err.contains("outside"), "{err}");
            assert_eq!(std::fs::read_to_string(dir.path().join("outside.txt")).unwrap(), line);
        }
    }

    /// Marking a value as not secret adds to the project's list; a list that's there but can't be read is left as it
    /// is, never written over (it was replaced by a list of the one value, losing the team's).
    #[test]
    fn marking_as_not_secret_never_writes_over_a_list_that_cant_be_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join(".taskproxy").join(SETTINGS_FILE);
        mark_not_secret(dir.path(), "docs/a.md", "0123456789abcdef", "a sample", "2030-01-02").unwrap();
        mark_not_secret(dir.path(), "docs/b.md", "fedcba9876543210", "", "2030-01-03").unwrap();
        mark_not_secret(dir.path(), "docs/b.md", "fedcba9876543210", "", "2030-01-04").unwrap();
        let kept = read_settings(dir.path());
        assert_eq!(kept.not_secrets.iter().map(|n| n.file.as_str()).collect::<Vec<_>>(), ["docs/a.md", "docs/b.md"]);
        let conflicted = format!("<<<<<<< ours\n{}", std::fs::read_to_string(&file).unwrap());
        std::fs::write(&file, &conflicted).unwrap();
        let err = mark_not_secret(dir.path(), "docs/c.md", "00112233445566ff", "", "2030-01-05").unwrap_err();
        assert!(err.contains("can't be read"), "{err}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), conflicted);
    }

    /// The check before a commit in a project that isn't open refuses when that project's saved values can't be read,
    /// rather than checking as if it had no secrets.
    #[tokio::test]
    async fn a_commit_isnt_checked_as_if_a_project_whose_saved_values_cant_be_read_had_no_secrets() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let root = dir.path().join("shop");
        Repository::init(&root).unwrap();
        std::fs::write(root.join("a.txt"), "plain\n").unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        let files = [String::from("a.txt")];
        assert_eq!(check_commit(&app, &path, "", &files).await, Ok(Vec::new()), "never saved: no secrets of its own");
        let name = format!("{}.enc", crate::services::projects::project_id(&path));
        crate::appdata::save_json_to_local_storage("Project secrets", &app, json!({ "a": "b" }).to_string(), &name).await.unwrap();
        assert_eq!(check_commit(&app, &path, "", &files).await, Ok(Vec::new()));
        let saved = app_data_dir(&app).unwrap().join(&name);
        let size = std::fs::metadata(&saved).unwrap().len() as usize;
        std::fs::write(&saved, vec![7u8; size + 1]).unwrap();
        let err = check_commit(&app, &path, "", &files).await.unwrap_err();
        assert!(err.contains("saved values couldn't be read"), "{err}");
    }

    #[test]
    fn what_a_stopped_commit_says_lists_the_first_findings() {
        let f = |file: &str, line: Option<usize>| Finding { file: file.into(), line, kind: Kind::Token, what: "a GitHub token".into(), variable: None, masked: String::new(), context: None, hash: String::new(), name: String::new(), revoke: None, commit: None, pushed: None };
        let text = stopped_text(&[f("a.ps1", Some(3)), f(".env", None)]);
        assert!(text.starts_with("Possible secrets found, so nothing was committed: a.ps1:3 (a GitHub token), .env (a GitHub token)."), "{text}");
    }
}
