//! A release's notes, drafted from what changed since the last release: the Git Controller's Release tab.
//!
//! - **What it reads** (`release_draft`): the commits since the last tag on HEAD's history (`last_tag`), in the
//!   project's commit format, found from them (`Format`): Task Proxy's own `Feature:`/`Bug:`/`Doc:` lines, Conventional
//!   Commits (`feat(scope)!: ...`, `BREAKING CHANGE:`), or plain subjects; and the tickets and pull requests each names
//!   (`refs_in`: `#12`, GitLab's `!12`, `PROJ-12`, `AB#12`), linked where the remote's service is known.
//! - **The draft** (`draft`): grouped into breaking changes, new, fixed, documentation and other changes, each line as
//!   written for people using the software (prefixes taken off, first letter capitalised); changes only developers see
//!   (tests, builds, tidying) are left out and counted. AI rewrites it on request (`release_write`, the `release`
//!   integration).
//! - **Where it goes** (`release_save`): a `CHANGELOG.md` section (`changelog_with`), an annotated tag made with the
//!   notes as its message, pushed if asked; a page is made by the window, and a GitHub or GitLab release by the
//!   plugin that contributes `releases` (`plugins::commands::create_release_in`).

use crate::prelude::*;
use crate::services::git_controller;
use git2::{Oid, Repository, Sort};
use regex::Regex;
use std::collections::HashMap as Map;
use std::sync::LazyLock;

/// The most commits looked through for the last tag, and drafted from.
const MOST_COMMITS: usize = 5_000;
/// The changelog file, at the repo's root.
pub(crate) const CHANGELOG: &str = "CHANGELOG.md";

/// How a project writes its commit messages.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Format {
    /// Task Proxy's own: each change a line starting `Feature:`, `Bug:` or `Doc:`.
    TaskProxy,
    /// Conventional Commits: `type(scope)!: description`.
    Conventional,
    /// Anything else: each commit's first line.
    Plain,
}

/// A group of the notes, in the order they're written.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Group {
    Breaking,
    New,
    Fixed,
    Docs,
    Other,
    /// Seen only by developers: left out of the notes.
    Internal,
}

impl Group {
    fn heading(self) -> &'static str {
        match self {
            Group::Breaking => "Breaking changes",
            Group::New => "New",
            Group::Fixed => "Fixed",
            Group::Docs => "Documentation",
            Group::Other => "Other changes",
            Group::Internal => "Internal",
        }
    }
}

/// A commit, as drafted from.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Commit {
    pub sha: String,
    pub message: String,
}

/// A ticket or pull request a change names, linked where the service is known.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub(crate) struct Ref {
    pub label: String,
    pub url: Option<String>,
}

/// One change in the notes.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub(crate) struct Change {
    pub group: Group,
    pub text: String,
    pub refs: Vec<Ref>,
}

/// The service a repository's remote is on, for links.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Web {
    GitHub(String),
    GitLab(String),
    Other,
}

/// The service at a remote.
pub(crate) fn web_of(remote: Option<&str>) -> Web {
    match remote.and_then(crate::services::commit_queue::web_address) {
        Some(web) if web.contains("gitlab") => Web::GitLab(web),
        Some(web) if web.contains("github") => Web::GitHub(web),
        _ => Web::Other,
    }
}

/// The tickets and pull requests `text` names, each once, in order: `#12` (an issue or pull request; GitHub's and
/// GitLab's linked), `!12` (a GitLab merge request), `PROJ-12` (Jira's and the like), `AB#12` and `TDX#12`.
pub(crate) fn refs_in(text: &str, web: &Web) -> Vec<Ref> {
    static REF: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:^|[\s(\[,])((?:AB|TDX)#\d+|#\d+|![0-9]+|[A-Z][A-Z0-9]{1,9}-\d+)\b").expect("reference pattern")
    });
    let mut refs: Vec<Ref> = Vec::new();
    for captures in REF.captures_iter(text) {
        let label = captures[1].to_string();
        // (Standards' names read as keys: UTF-8, HTTP-2, SHA-256)
        let not_tickets = ["UTF", "HTTP", "SHA", "ISO", "RFC", "TLS", "AES", "PEP", "CVE", "WCAG", "ES"];
        if refs.iter().any(|r| r.label == label) || label.split_once('-').is_some_and(|(key, _)| not_tickets.contains(&key)) {
            continue;
        }
        let number = label.trim_start_matches(['#', '!']);
        let url = match (web, label.chars().next()) {
            (Web::GitHub(base), Some('#')) => Some(format!("{base}/issues/{number}")),
            (Web::GitLab(base), Some('#')) => Some(format!("{base}/-/issues/{number}")),
            (Web::GitLab(base), Some('!')) => Some(format!("{base}/-/merge_requests/{number}")),
            _ => None,
        };
        refs.push(Ref { label, url });
    }
    refs
}

/// `text` without the references `refs_in` finds in parentheses at its end, as `Fix login (#12)` has.
fn without_trailing_refs(text: &str) -> String {
    static TRAILING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s*\((?:(?:AB|TDX)#\d+|#\d+|!\d+|[A-Z][A-Z0-9]{1,9}-\d+)(?:,\s*(?:(?:AB|TDX)#\d+|#\d+|!\d+|[A-Z][A-Z0-9]{1,9}-\d+))*\)\s*$").expect("trailing pattern"));
    TRAILING.replace(text, "").trim().to_string()
}

/// Capitalised, as a line of notes starts.
fn sentence(text: &str) -> String {
    let text = text.trim();
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

static TASK_PROXY_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(Feature|Bug|Fix|Doc|Docs|Breaking|Change):\s+(.+)$").expect("task proxy pattern"));
static CONVENTIONAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^([a-zA-Z]+)(?:\(([^)]*)\))?(!)?:\s+(.+)$").expect("conventional pattern"));
static MERGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Merge (?:pull request|branch|remote-tracking branch|commit) ").expect("merge pattern"));

/// The format most of `commits` are written in.
pub(crate) fn format_of(commits: &[Commit]) -> Format {
    let (mut task_proxy, mut conventional) = (0, 0);
    for commit in commits {
        if commit.message.lines().any(|l| TASK_PROXY_LINE.is_match(l.trim())) {
            task_proxy += 1;
        } else if let Some(c) = commit.message.lines().next().and_then(|l| CONVENTIONAL.captures(l.trim()))
            && is_conventional_type(&c[1])
        {
            conventional += 1;
        }
    }
    let half = commits.len().div_ceil(2).max(1);
    if task_proxy >= half && task_proxy >= conventional {
        Format::TaskProxy
    } else if conventional >= half {
        Format::Conventional
    } else {
        Format::Plain
    }
}

fn is_conventional_type(kind: &str) -> bool {
    matches!(kind.to_ascii_lowercase().as_str(), "feat" | "feature" | "fix" | "bugfix" | "perf" | "docs" | "doc" | "refactor" | "chore" | "ci" | "build" | "test" | "tests" | "style" | "revert")
}

/// The changes in `commits`, read in `format`, with the references each names.
pub(crate) fn changes(commits: &[Commit], format: Format, web: &Web) -> Vec<Change> {
    let mut out: Vec<Change> = Vec::new();
    let mut add = |group: Group, text: &str, refs: Vec<Ref>| {
        let text = sentence(&without_trailing_refs(text));
        if text.is_empty() || out.iter().any(|c| c.group == group && c.text == text) {
            return;
        }
        out.push(Change { group, text, refs });
    };
    for commit in commits {
        let message = commit.message.trim();
        let first = message.lines().next().unwrap_or_default().trim();
        if MERGE.is_match(first) {
            continue;
        }
        match format {
            Format::TaskProxy => {
                let mut any = false;
                for line in message.lines().map(str::trim) {
                    let Some(c) = TASK_PROXY_LINE.captures(line) else { continue };
                    any = true;
                    let group = match &c[1] {
                        "Feature" | "Change" => Group::New,
                        "Bug" | "Fix" => Group::Fixed,
                        "Doc" | "Docs" => Group::Docs,
                        _ => Group::Breaking,
                    };
                    add(group, &c[2], refs_in(&c[2], web));
                }
                if !any {
                    add(Group::Other, first, refs_in(message, web));
                }
            }
            Format::Conventional => {
                let refs = refs_in(message, web);
                let Some(c) = CONVENTIONAL.captures(first) else {
                    add(Group::Other, first, refs);
                    continue;
                };
                let text = match c.get(2).map(|s| s.as_str().trim()).filter(|s| !s.is_empty()) {
                    Some(scope) => format!("{}: {}", sentence(scope), c[4].trim()),
                    None => c[4].to_string(),
                };
                let breaking_note = message.lines().find_map(|l| l.trim().strip_prefix("BREAKING CHANGE:").or_else(|| l.trim().strip_prefix("BREAKING-CHANGE:")));
                if c.get(3).is_some() || breaking_note.is_some() {
                    add(Group::Breaking, breaking_note.map(str::trim).filter(|n| !n.is_empty()).unwrap_or(&text), refs.clone());
                }
                let group = match c[1].to_ascii_lowercase().as_str() {
                    "feat" | "feature" => Group::New,
                    "fix" | "bugfix" | "perf" => Group::Fixed,
                    "docs" | "doc" => Group::Docs,
                    "revert" => Group::Other,
                    _ if is_conventional_type(&c[1]) => Group::Internal,
                    _ => Group::Other,
                };
                add(group, &text, refs);
            }
            Format::Plain => add(Group::Other, first, refs_in(message, web)),
        }
    }
    out
}

/// The notes in markdown, a `###` section per group, leaving out the internal changes.
pub(crate) fn draft(changes: &[Change]) -> String {
    let mut sections: Vec<String> = Vec::new();
    for group in [Group::Breaking, Group::New, Group::Fixed, Group::Docs, Group::Other] {
        let lines: Vec<String> = changes
            .iter()
            .filter(|c| c.group == group)
            .map(|c| {
                let refs: Vec<String> = c.refs.iter().map(|r| match &r.url {
                    Some(url) => format!("[{}]({url})", r.label),
                    None => r.label.clone(),
                }).collect();
                // (A reference the text names already isn't said twice, unless it's linked)
                let refs: Vec<String> = refs.into_iter().zip(&c.refs).filter(|(_, r)| r.url.is_some() || !c.text.contains(&r.label)).map(|(text, _)| text).collect();
                if refs.is_empty() { format!("- {}", c.text) } else { format!("- {} ({})", c.text, refs.join(", ")) }
            })
            .collect();
        if !lines.is_empty() {
            sections.push(format!("### {}\n\n{}", group.heading(), lines.join("\n")));
        }
    }
    sections.join("\n\n")
}

/// A version tag's parts: what's before the numbers (`v`), and the numbers.
fn version_parts(tag: &str) -> Option<(String, [u64; 3])> {
    static VERSION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([^0-9]*?)(\d+)\.(\d+)(?:\.(\d+))?$").expect("version pattern"));
    let c = VERSION.captures(tag.trim())?;
    let number = |i: usize| c.get(i).map(|m| m.as_str().parse().unwrap_or(0)).unwrap_or(0);
    Some((c[1].to_string(), [number(2), number(3), number(4)]))
}

/// The version suggested after `last` for `changes`: the major raised for a breaking change (the minor before 1.0),
/// the minor for something new, else the patch. `0.1.0` with no tag before, with a `v` when the project's tags have one.
pub(crate) fn next_version(last: Option<&str>, changes: &[Change]) -> String {
    let Some((prefix, [major, minor, patch])) = last.and_then(version_parts) else {
        return String::from("0.1.0");
    };
    let breaking = changes.iter().any(|c| c.group == Group::Breaking);
    let new = changes.iter().any(|c| c.group == Group::New);
    // (Saturating: a tag's numbers can be as large as a number gets, and adding to that overflowed)
    let [major, minor, patch] = if breaking && major > 0 {
        [major.saturating_add(1), 0, 0]
    } else if breaking || new {
        [major, minor.saturating_add(1), 0]
    } else {
        [major, minor, patch.saturating_add(1)]
    };
    format!("{prefix}{major}.{minor}.{patch}")
}

/// The tag nearest HEAD on its history (a version-like one first when a commit has several), with its commit.
pub(crate) fn last_tag(repository: &Repository) -> Result<Option<(String, Oid)>, String> {
    let mut tagged: Map<Oid, Vec<String>> = Map::new();
    repository
        .tag_foreach(|oid, name| {
            let name = String::from_utf8_lossy(name).trim_start_matches("refs/tags/").to_string();
            let target = repository.find_object(oid, None).ok().and_then(|o| o.peel_to_commit().ok()).map(|c| c.id());
            if let Some(target) = target {
                tagged.entry(target).or_default().push(name);
            }
            true
        })
        .map_err(|e| e.to_string())?;
    if tagged.is_empty() {
        return Ok(None);
    }
    let mut walk = repository.revwalk().map_err(|e| e.to_string())?;
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME).map_err(|e| e.to_string())?;
    if walk.push_head().is_err() {
        return Ok(None);
    }
    for oid in walk.flatten().take(MOST_COMMITS) {
        if let Some(names) = tagged.get(&oid) {
            let mut names = names.clone();
            names.sort_by_key(|n| (version_parts(n).is_none(), std::cmp::Reverse(version_parts(n).map(|(_, v)| v))));
            return Ok(Some((names[0].clone(), oid)));
        }
    }
    Ok(None)
}

/// The commits on HEAD's history since `since` (all of them without), newest first.
pub(crate) fn commits_since(repository: &Repository, since: Option<Oid>) -> Result<Vec<Commit>, String> {
    let mut walk = repository.revwalk().map_err(|e| e.to_string())?;
    walk.set_sorting(Sort::TOPOLOGICAL | Sort::TIME).map_err(|e| e.to_string())?;
    walk.push_head().map_err(|_| String::from("The repository has no commits yet."))?;
    if let Some(since) = since {
        walk.hide(since).map_err(|e| e.to_string())?;
    }
    let mut out = Vec::new();
    for oid in walk.flatten().take(MOST_COMMITS) {
        let commit = repository.find_commit(oid).map_err(|e| e.to_string())?;
        out.push(Commit { sha: oid.to_string(), message: commit.message().unwrap_or_default().to_string() });
    }
    Ok(out)
}

/// A changelog with a section for `version` added above the releases already in it (below a Keep a Changelog
/// `## [Unreleased]` section and the title), or a new changelog. Refused when it has that version already.
pub(crate) fn changelog_with(existing: &str, version: &str, date: &str, notes: &str) -> Result<String, String> {
    let section = format!("## {version} - {date}\n\n{}\n", notes.trim());
    if existing.trim().is_empty() {
        return Ok(format!("# Changelog\n\n{section}"));
    }
    let bare = version.trim_start_matches(['v', 'V']);
    let heading_of = |line: &str| line.strip_prefix("## ").map(|h| h.trim().trim_start_matches('[').to_string());
    for line in existing.lines() {
        if let Some(heading) = heading_of(line) {
            let named = heading.split([']', ' ']).next().unwrap_or_default().trim_start_matches(['v', 'V']).to_string();
            if named == bare {
                return Err(format!("{CHANGELOG} has a section for {version} already."));
            }
        }
    }
    let mut out = String::new();
    let mut placed = false;
    for line in existing.split_inclusive('\n') {
        if !placed && heading_of(line).is_some_and(|h| !h.to_ascii_lowercase().starts_with("unreleased")) {
            out.push_str(&section);
            out.push('\n');
            placed = true;
        }
        out.push_str(line);
    }
    if !placed {
        if !out.ends_with('\n') {
            out.push('\n');
        }
        out.push('\n');
        out.push_str(&section);
    }
    Ok(out)
}

/// What `release_draft` answers.
#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Drafted {
    pub last_tag: Option<String>,
    pub version: String,
    pub format: Format,
    pub commits: usize,
    /// The changes only developers see, left out.
    pub internal: usize,
    pub notes: String,
    /// The repo has a CHANGELOG.md.
    pub changelog: bool,
    /// The service its origin is on: `github`, `gitlab`, or none.
    pub service: Option<String>,
}

/// The draft for repo `repo` of the open project: from the commits since its last tag.
pub(crate) fn drafted(repository: &Repository) -> Result<Drafted, String> {
    let last = last_tag(repository)?;
    let commits = commits_since(repository, last.as_ref().map(|(_, oid)| *oid))?;
    let remote = repository.find_remote("origin").ok().and_then(|r| r.url().ok().map(str::to_string));
    let web = web_of(remote.as_deref());
    let format = format_of(&commits);
    let found = changes(&commits, format, &web);
    let tag = last.map(|(name, _)| name);
    Ok(Drafted {
        version: next_version(tag.as_deref(), &found),
        last_tag: tag,
        format,
        commits: commits.len(),
        internal: found.iter().filter(|c| c.group == Group::Internal).count(),
        notes: draft(&found),
        changelog: repository.workdir().is_some_and(|w| w.join(CHANGELOG).is_file()),
        service: match web {
            Web::GitHub(_) => Some(String::from("github")),
            Web::GitLab(_) => Some(String::from("gitlab")),
            Web::Other => None,
        },
    })
}

pub(crate) async fn release_draft(app: AppCtx, repo: String) -> Result<Drafted, String> {
    let git_path = git_controller::repo_path_of(&app, &repo)?;
    crate::app::spawn_blocking(move || drafted(&crate::common::open_repo(&git_path).map_err(|e| e.to_string())?))
        .await
        .map_err(|e| e.to_string())?
}

/// The notes rewritten by AI (the `release` integration) for people using the software, from `notes` and the commits
/// since the last tag. `request_id` lets `ai_cancel` stop it.
pub(crate) async fn release_write(app: AppCtx, repo: String, notes: String, request_id: String) -> Result<String, String> {
    if !crate::shell_view::ai_is_on(&app, "release") {
        return Err(String::from("Turn on Release notes in Settings, AI, Use AI For, to write them with AI."));
    }
    let git_path = git_controller::repo_path_of(&app, &repo)?;
    let commits = crate::app::spawn_blocking(move || {
        let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
        let last = last_tag(&repository)?;
        commits_since(&repository, last.map(|(_, oid)| oid))
    })
    .await
    .map_err(|e| e.to_string())??;
    let listed: Vec<String> = commits.iter().map(|c| format!("- {}", c.message.trim().replace('\n', "\n  "))).collect();
    let text = format!("The draft:\n\n{}\n\nThe commits, newest first:\n\n{}", notes.trim(), listed.join("\n"));
    let written = crate::services::ai::integration_write_as(&app, "release", "Write this release's notes.", &text, &request_id).await?;
    Ok(written.trim().to_string())
}

/// Makes an annotated tag `name` at HEAD with `message`, refused when the tag is taken or isn't a valid name.
pub(crate) fn make_tag(repository: &Repository, name: &str, message: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || !git2::Reference::is_valid_name(&format!("refs/tags/{name}")) {
        return Err(format!("'{name}' can't be a tag's name."));
    }
    if repository.find_reference(&format!("refs/tags/{name}")).is_ok() {
        return Err(format!("The tag {name} is taken already."));
    }
    let head = repository.head().and_then(|h| h.peel_to_commit()).map_err(|_| String::from("The repository has no commits yet."))?;
    let tagger = repository.signature().or_else(|_| git2::Signature::now("Task Proxy User", "user@taskproxy.local")).map_err(|e| e.to_string())?;
    repository.tag(name, head.as_object(), &tagger, message, false).map_err(|e| e.to_string())?;
    Ok(())
}

/// What to save a release's notes to.
#[derive(Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SaveAsk {
    pub version: String,
    pub notes: String,
    #[serde(default)]
    pub changelog: bool,
    #[serde(default)]
    pub tag: bool,
    #[serde(default)]
    pub push_tag: bool,
}

/// Saves a release's notes to repo `repo` of the open project: a CHANGELOG.md section, then the tag (the notes its
/// message) and its push, as asked. Says what it did.
pub(crate) async fn release_save(app: AppCtx, repo: String, ask: SaveAsk) -> Result<String, String> {
    let version = ask.version.trim().to_string();
    if version.is_empty() {
        return Err(String::from("Give the release a version."));
    }
    if ask.notes.trim().is_empty() {
        return Err(String::from("The notes are empty."));
    }
    let git_path = git_controller::repo_path_of(&app, &repo)?;
    let date = crate::clock::now().format("%Y-%m-%d").to_string();
    let path = git_path.clone();
    let (version_kept, notes) = (version.clone(), ask.notes.clone());
    let mut said = crate::app::spawn_blocking(move || -> Result<Vec<String>, String> {
        let mut said = Vec::new();
        let repository = crate::common::open_repo(&path).map_err(|e| e.to_string())?;
        if ask.tag {
            // (Refused before anything is written, so a taken tag leaves the changelog as it was)
            make_tag_check(&repository, &version_kept)?;
        }
        if ask.changelog {
            let file = path.join(CHANGELOG);
            let existing = match std::fs::read_to_string(&file) {
                Ok(text) => text,
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(err) => return Err(format!("{CHANGELOG} couldn't be read: {err}")),
            };
            let text = changelog_with(&existing, &version_kept, &date, &notes)?;
            crate::common::write_in_project(&path, &file, text.as_bytes()).map_err(|e| format!("{CHANGELOG} couldn't be saved: {e}"))?;
            said.push(format!("Added {version_kept} to {CHANGELOG}; commit it with the release."));
        }
        if ask.tag {
            make_tag(&repository, &version_kept, &format!("{version_kept}\n\n{}\n", notes.trim()))?;
            said.push(format!("Tagged the commit checked out {version_kept}."));
        }
        Ok(said)
    })
    .await
    .map_err(|e| e.to_string())??;
    if ask.tag && ask.push_tag {
        let token = git_controller::credentials_for(app.clone(), None);
        let spec = format!("refs/tags/{version}:refs/tags/{version}");
        let pushed = crate::app::spawn_blocking(move || -> Result<(), String> {
            let repository = crate::common::open_repo(&git_path).map_err(|e| e.to_string())?;
            let mut remote = repository.find_remote("origin").map_err(|_| String::from("This repository has no remote named origin."))?;
            git_controller::push_refspec(&mut remote, &spec, token)
        })
        .await
        .map_err(|e| e.to_string())?;
        match pushed {
            Ok(()) => said.push(String::from("Pushed the tag.")),
            Err(err) => said.push(format!("The tag wasn't pushed: {err}")),
        }
    }
    if said.is_empty() {
        return Err(String::from("Choose where to save the notes."));
    }
    Ok(said.join(" "))
}

/// Refuses a tag `make_tag` would refuse, without making it.
fn make_tag_check(repository: &Repository, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() || !git2::Reference::is_valid_name(&format!("refs/tags/{name}")) {
        return Err(format!("'{name}' can't be a tag's name."));
    }
    if repository.find_reference(&format!("refs/tags/{name}")).is_ok() {
        return Err(format!("The tag {name} is taken already."));
    }
    Ok(())
}

/// Publishes the notes as a release through plugin `plugin`, which contributes `releases`: `ask` is
/// `{tag, name, body, draft, prerelease}`, the export's input without `repo`.
pub(crate) async fn release_publish(app: AppCtx, repo: String, plugin: String, ask: Value) -> Result<Value, String> {
    let root = PathBuf::from(app.state::<CurrentProject>().lock().map_err(|e| e.to_string())?.path.clone());
    if root.as_os_str().is_empty() {
        return Err(String::from("Project not loaded."));
    }
    if ask.get("tag").and_then(Value::as_str).is_none_or(|t| t.trim().is_empty()) {
        return Err(String::from("Give the release a tag."));
    }
    crate::plugins::commands::create_release_in(&app, &plugin, &root, &repo, None, ask).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use git2::Signature;

    fn commit(message: &str) -> Commit {
        Commit { sha: String::new(), message: message.to_string() }
    }

    fn github() -> Web {
        Web::GitHub(String::from("https://github.com/acme/app"))
    }

    #[test]
    fn task_proxys_own_lines_are_grouped_each_as_a_change() {
        let commits = [
            commit("Feature: Add a Release tab\nBug: Stop the queue from losing a job (#12)\nDoc: Document the tab"),
            commit("Feature: Add a Release tab\nBug: keep tags, PROJ-7"),
            commit("Merge pull request #13 from acme/branch\n\nFeature: Merged"),
        ];
        assert_eq!(format_of(&commits), Format::TaskProxy);
        let found = changes(&commits, Format::TaskProxy, &github());
        assert_eq!(
            draft(&found),
            "### New\n\n- Add a Release tab\n\n### Fixed\n\n- Stop the queue from losing a job ([#12](https://github.com/acme/app/issues/12))\n- Keep tags, PROJ-7\n\n### Documentation\n\n- Document the tab"
        );
    }

    #[test]
    fn conventional_commits_are_grouped_with_breaking_changes_first_and_internal_ones_left_out() {
        let commits = [
            commit("feat(api)!: drop the v1 routes\n\nBREAKING CHANGE: the v1 routes are gone"),
            commit("fix: handle empty names (!4)"),
            commit("chore: bump deps"),
            commit("docs: explain tags"),
            commit("test: more cases"),
        ];
        assert_eq!(format_of(&commits), Format::Conventional);
        let web = Web::GitLab(String::from("https://gitlab.com/acme/app"));
        let found = changes(&commits, Format::Conventional, &web);
        assert_eq!(found.iter().filter(|c| c.group == Group::Internal).count(), 2);
        assert_eq!(
            draft(&found),
            "### Breaking changes\n\n- The v1 routes are gone\n\n### New\n\n- Api: drop the v1 routes\n\n### Fixed\n\n- Handle empty names ([!4](https://gitlab.com/acme/app/-/merge_requests/4))\n\n### Documentation\n\n- Explain tags"
        );
        assert_eq!(next_version(Some("v1.4.2"), &found), "v2.0.0");
        assert_eq!(next_version(Some("0.4.2"), &found), "0.5.0", "before 1.0 a breaking change raises the minor");
    }

    #[test]
    fn plain_messages_are_other_changes_and_versions_follow_what_changed() {
        let commits = [commit("Tidy the readme"), commit("Make it faster\n\nDetails")];
        assert_eq!(format_of(&commits), Format::Plain);
        let found = changes(&commits, Format::Plain, &Web::Other);
        assert_eq!(draft(&found), "### Other changes\n\n- Tidy the readme\n- Make it faster");
        assert_eq!(next_version(Some("v2.3.4"), &found), "v2.3.5");
        assert_eq!(next_version(Some("release-2.3"), &[Change { group: Group::New, text: String::new(), refs: Vec::new() }]), "release-2.4.0");
        assert_eq!(next_version(None, &found), "0.1.0");
    }

    /// A tag whose numbers are as large as a number gets suggests a version without overflowing (it panicked).
    #[test]
    fn the_next_version_after_the_largest_numbers_doesnt_overflow() {
        let most = u64::MAX;
        let tag = format!("v{most}.{most}.{most}");
        let change = |group: Group| [Change { group, text: String::from("x"), refs: Vec::new() }];
        assert_eq!(next_version(Some(&tag), &change(Group::Fixed)), tag);
        assert_eq!(next_version(Some(&tag), &change(Group::New)), format!("v{most}.{most}.0"));
        assert_eq!(next_version(Some(&tag), &change(Group::Breaking)), format!("v{most}.0.0"));
    }

    #[test]
    fn references_are_found_once_and_linked_where_the_service_is_known() {
        let refs = refs_in("Fix #3 and PROJ-12, AB#9 (#3) TDX#44", &github());
        let labels: Vec<(&str, Option<&str>)> = refs.iter().map(|r| (r.label.as_str(), r.url.as_deref())).collect();
        assert_eq!(labels, [("#3", Some("https://github.com/acme/app/issues/3")), ("PROJ-12", None), ("AB#9", None), ("TDX#44", None)]);
        assert!(refs_in("UTF-8 and HTTP-2 aren't tickets, and A-1 is too short", &github()).is_empty());
        assert_eq!(web_of(Some("git@github.com:acme/app.git")), github());
    }

    #[test]
    fn a_changelog_gets_the_new_section_above_the_releases_and_below_unreleased() {
        let notes = "### Fixed\n\n- A fix";
        assert_eq!(changelog_with("", "v2.1.0", "2026-12-09", notes).unwrap(), "# Changelog\n\n## v2.1.0 - 2026-12-09\n\n### Fixed\n\n- A fix\n");
        let existing = "# Changelog\n\n## [Unreleased]\n\n## [2.0.0] - 2026-01-01\n\n- Old\n";
        assert_eq!(
            changelog_with(existing, "v2.1.0", "2026-12-09", notes).unwrap(),
            "# Changelog\n\n## [Unreleased]\n\n## v2.1.0 - 2026-12-09\n\n### Fixed\n\n- A fix\n\n## [2.0.0] - 2026-01-01\n\n- Old\n"
        );
        assert!(changelog_with(existing, "v2.0.0", "2026-12-09", notes).unwrap_err().contains("already"));
        assert_eq!(changelog_with("# Changes\n", "2.1.0", "2026-12-09", notes).unwrap(), "# Changes\n\n## 2.1.0 - 2026-12-09\n\n### Fixed\n\n- A fix\n");
    }

    fn sig() -> Signature<'static> {
        Signature::new("Test", "test@example.com", &git2::Time::new(1_700_000_000, 0)).unwrap()
    }

    fn commit_in(repository: &Repository, message: &str) -> Oid {
        let tree_id = repository.index().unwrap().write_tree().unwrap();
        let tree = repository.find_tree(tree_id).unwrap();
        let parents: Vec<git2::Commit> = repository.head().ok().and_then(|h| h.peel_to_commit().ok()).into_iter().collect();
        let parents: Vec<&git2::Commit> = parents.iter().collect();
        repository.commit(Some("HEAD"), &sig(), &sig(), message, &tree, &parents).unwrap()
    }

    /// The draft is of the commits since the last tag on HEAD's history, and a tag made with the notes is refused
    /// once taken.
    #[test]
    fn the_draft_is_of_the_commits_since_the_last_tag() {
        let dir = tempfile::tempdir().unwrap();
        let repository = Repository::init(dir.path()).unwrap();
        commit_in(&repository, "Feature: The first");
        let tagged = commit_in(&repository, "Bug: Before the release");
        repository.tag_lightweight("v2.3.0", &repository.find_object(tagged, None).unwrap(), false).unwrap();
        commit_in(&repository, "Feature: After the release");
        commit_in(&repository, "Bug: Fixed after");
        let drafted = drafted(&repository).unwrap();
        assert_eq!((drafted.last_tag.as_deref(), drafted.version.as_str(), drafted.commits), (Some("v2.3.0"), "v2.4.0", 2));
        assert_eq!(drafted.notes, "### New\n\n- After the release\n\n### Fixed\n\n- Fixed after");
        assert!(!drafted.changelog);
        make_tag(&repository, "v2.4.0", "v2.4.0\n\nNotes\n").unwrap();
        let tag = repository.find_reference("refs/tags/v2.4.0").unwrap().peel_to_tag().unwrap();
        assert_eq!(tag.message().ok().flatten(), Some("v2.4.0\n\nNotes\n"));
        assert!(make_tag(&repository, "v2.4.0", "again").unwrap_err().contains("taken"));
        assert!(make_tag(&repository, "bad..name", "x").is_err());
        let after = drafted_after(&repository);
        assert_eq!((after.last_tag.as_deref(), after.commits), (Some("v2.4.0"), 0));
    }

    fn drafted_after(repository: &Repository) -> Drafted {
        drafted(repository).unwrap()
    }
}
