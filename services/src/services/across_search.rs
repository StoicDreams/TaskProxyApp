//! Search and replace across saved projects (Git Across Repos' Search tab): Files' search (`project_search`'s All
//! Files: ignored files, `.git`, files that aren't UTF-8 and files over 5 MB left out) run in each chosen project,
//! with text or a pattern, Match Case, Whole Word, and patterns of files to search or leave out. A replacement is
//! previewed first, each file's changed lines before and after, and applied only to the files chosen from that preview,
//! a file changed since refused; then Git Across Repos commits and pushes them with one message.
//!
//! Every secret value known for a project (the global ones, and that project's own) is masked before it's searched,
//! so a secret is never found nor shown, and a replacement never touches one.

use crate::prelude::*;
use crate::services::across_repos::{self, RowResult};
use crate::services::project_search::{self, Ask};

/// What to find and where, as the Search tab asks.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct Find {
    pub text: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    /// Patterns of files to search (`src/**`, `*.rs`; empty: every file) and to leave out, comma separated.
    pub include: String,
    pub exclude: String,
}

impl Find {
    /// The same search as the header's Search asks for all of a project's files.
    fn ask(&self) -> Ask {
        Ask {
            text: self.text.clone(),
            scopes: vec![String::from("files")],
            case_sensitive: self.case_sensitive,
            whole_word: self.whole_word,
            regex: self.regex,
            include: self.include.clone(),
            exclude: self.exclude.clone(),
            page: None,
            file: None,
            asker: String::new(),
        }
    }
}

/// One project's results: its groups as `project_search` gives them (`{scope, label, path, matches}`), or why it
/// couldn't be searched.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectFound {
    pub path: String,
    pub name: String,
    pub groups: Value,
    pub truncated: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A line a replacement changes: its number (from 0), and the text before and after (secrets masked).
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LineChange {
    pub line: usize,
    pub before: String,
    pub after: String,
}

/// A file a replacement changes: how many matches, the hash of the file it was worked out from (the apply refuses a
/// file that no longer has it), and its changed lines (the first `MOST_LINES`).
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FileChange {
    pub path: String,
    pub count: usize,
    pub hash: String,
    pub lines: Vec<LineChange>,
}

/// One project's preview.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ProjectPreview {
    pub path: String,
    pub name: String,
    pub files: Vec<FileChange>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A file chosen from a preview, to replace in: its path from the project's folder, and its hash in the preview.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub(crate) struct Chosen {
    pub path: String,
    pub hash: String,
}

/// The most changed lines a file's preview shows.
const MOST_LINES: usize = 200;
/// The most files a project's preview lists.
const MOST_FILES: usize = 500;
/// Files larger than this are left out, as Files' search leaves them out.
const MOST_FILE: u64 = 5 * 1024 * 1024;

/// The secret values known for a project: the global ones (and those filled into scripts), and the project's own,
/// by its variables' definitions in its `.taskproxy/Variables.json`.
fn secrets_of(app: &AppCtx, root: &Path, data: &HashMap<String, Value>) -> Vec<String> {
    let definitions: Vec<String> = crate::common::read_project_text(root, ".taskproxy/Variables.json")
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    crate::services::secrets::known_values_for(app, data, &definitions)
}

/// Searches each chosen project's files, four at a time, in the order named. A project that isn't saved, or can't be
/// searched, says why in its place.
pub(crate) async fn repos_search(app: AppCtx, projects: Vec<String>, find: Find) -> Result<Vec<ProjectFound>, String> {
    if find.text.is_empty() {
        return Ok(Vec::new());
    }
    // (A pattern that can't be searched with is said once, not for every project)
    project_search::finder(&find.ask())?;
    let found = across_repos::targets(&app, &projects).await?;
    let mut jobs = Vec::new();
    let mut order = Vec::new();
    let mut early = HashMap::new();
    for target in found {
        match target {
            Err((path, why)) => {
                order.push(path.clone());
                early.insert(path.clone(), ProjectFound { name: path.clone(), path, groups: Value::Array(Vec::new()), truncated: false, error: Some(why) });
            }
            Ok(target) => {
                order.push(target.path.clone());
                let (app, ask) = (app.clone(), find.ask());
                jobs.push((target.path.clone(), async move {
                    let secrets = secrets_of(&app, &target.root, &target.data);
                    let root = target.root.clone();
                    let found = crate::app::spawn_blocking(move || project_search::search(&root, &ask, None, &secrets)).await.map_err(|err| err.to_string());
                    Some(found.and_then(|found| found).map(|found| (target.name.clone(), found)))
                }));
            }
        }
    }
    let done = crate::services::git_controller::run_futures_each(jobs, |_, _| {}).await;
    Ok(order
        .into_iter()
        .map(|path| {
            if let Some(found) = early.remove(&path) {
                return found;
            }
            match done.get(&path) {
                Some(Ok((name, found))) => ProjectFound { path: path.clone(), name: name.clone(), groups: found["groups"].clone(), truncated: found["truncated"] == true, error: None },
                Some(Err(err)) => ProjectFound { path: path.clone(), name: path.clone(), groups: Value::Array(Vec::new()), truncated: false, error: Some(err.clone()) },
                None => ProjectFound { path: path.clone(), name: path.clone(), groups: Value::Array(Vec::new()), truncated: false, error: Some(String::from("It stopped before it said what it found.")) },
            }
        })
        .collect())
}

/// Where each secret value sits in `line`, as byte ranges.
fn secret_ranges(line: &str, secrets: &[String]) -> Vec<(usize, usize)> {
    let mut ranges = Vec::new();
    for secret in secrets.iter().filter(|s| !s.is_empty()) {
        let mut from = 0;
        while let Some(at) = line[from..].find(secret.as_str()) {
            ranges.push((from + at, from + at + secret.len()));
            from += at + secret.len().max(1);
        }
    }
    ranges
}

/// `text` with every match of `finder` on each of its lines replaced by `with` (a pattern's `$1` and `${name}` filled
/// in when `pattern`, else as written), as the search finds them: a line at a time, empty matches and matches touching
/// a secret value left alone. Line ends are kept as they were. Gives the new text, how many were replaced, and each
/// line changed.
pub(crate) fn replace_lines(text: &str, finder: &regex::Regex, with: &str, pattern: bool, secrets: &[String]) -> (String, usize, Vec<LineChange>) {
    let mut out = String::with_capacity(text.len());
    let mut count = 0;
    let mut changed = Vec::new();
    for (number, whole) in text.split_inclusive('\n').enumerate() {
        let body = whole.strip_suffix('\n').map(|b| b.strip_suffix('\r').unwrap_or(b)).unwrap_or(whole);
        let end = &whole[body.len()..];
        let hidden = secret_ranges(body, secrets);
        let mut line = String::with_capacity(body.len());
        let mut last = 0;
        let mut here = 0;
        for caps in finder.captures_iter(body) {
            let Some(found) = caps.get(0) else { continue };
            if found.start() == found.end() || hidden.iter().any(|(s, e)| found.start() < *e && *s < found.end()) {
                continue;
            }
            line.push_str(&body[last..found.start()]);
            if pattern {
                caps.expand(with, &mut line);
            } else {
                line.push_str(with);
            }
            last = found.end();
            here += 1;
        }
        if here == 0 {
            out.push_str(whole);
            continue;
        }
        line.push_str(&body[last..]);
        count += here;
        changed.push(LineChange { line: number, before: body.to_string(), after: line.clone() });
        out.push_str(&line);
        out.push_str(end);
    }
    (out, count, changed)
}

/// Each file of the project at `root` a replacement changes, by path, as the search finds them.
fn preview_project(root: &Path, find: &Find, with: &str, secrets: &[String]) -> Result<Vec<FileChange>, String> {
    let ask = find.ask();
    let finder = project_search::finder(&ask)?;
    let mut paths = Vec::new();
    crate::common::walk_project_files(root, &[".git"], |file| {
        if let Ok(rel) = file.strip_prefix(root) {
            paths.push(rel.to_string_lossy().replace('\\', "/"));
        }
    });
    paths.sort_by_key(|p| p.to_lowercase());
    let mut files = Vec::new();
    for path in paths.iter().filter(|p| project_search::wanted(p, &find.include, &find.exclude)) {
        if files.len() >= MOST_FILES {
            break;
        }
        let full = root.join(path);
        if fs::metadata(&full).map(|m| m.len() > MOST_FILE).unwrap_or(true) {
            continue;
        }
        let Ok(bytes) = fs::read(&full) else { continue };
        let hash = crate::services::explorer::hash_of(&bytes);
        let Ok(text) = String::from_utf8(bytes) else { continue };
        let (_, count, mut lines) = replace_lines(&text, &finder, with, find.regex, secrets);
        if count == 0 {
            continue;
        }
        lines.truncate(MOST_LINES);
        for line in &mut lines {
            line.before = crate::services::secrets::redact_text(&line.before, secrets);
            line.after = crate::services::secrets::redact_text(&line.after, secrets);
        }
        files.push(FileChange { path: path.clone(), count, hash, lines });
    }
    Ok(files)
}

/// What replacing `find` with `with` would change in each chosen project, four at a time, in the order named.
pub(crate) async fn repos_replace_preview(app: AppCtx, projects: Vec<String>, find: Find, with: String) -> Result<Vec<ProjectPreview>, String> {
    if find.text.is_empty() {
        return Err(String::from("Type what to find first."));
    }
    project_search::finder(&find.ask())?;
    let found = across_repos::targets(&app, &projects).await?;
    let mut jobs = Vec::new();
    let mut order = Vec::new();
    let mut early = HashMap::new();
    for target in found {
        match target {
            Err((path, why)) => {
                order.push(path.clone());
                early.insert(path.clone(), ProjectPreview { name: path.clone(), path, files: Vec::new(), error: Some(why) });
            }
            Ok(target) => {
                order.push(target.path.clone());
                let (app, find, with) = (app.clone(), find.clone(), with.clone());
                jobs.push((target.path.clone(), async move {
                    let secrets = secrets_of(&app, &target.root, &target.data);
                    let root = target.root.clone();
                    let files = crate::app::spawn_blocking(move || preview_project(&root, &find, &with, &secrets)).await.map_err(|err| err.to_string());
                    Some(files.and_then(|files| files).map(|files| (target.name.clone(), files)))
                }));
            }
        }
    }
    let done = crate::services::git_controller::run_futures_each(jobs, |_, _| {}).await;
    Ok(order
        .into_iter()
        .map(|path| {
            if let Some(preview) = early.remove(&path) {
                return preview;
            }
            match done.get(&path) {
                Some(Ok((name, files))) => ProjectPreview { path: path.clone(), name: name.clone(), files: files.clone(), error: None },
                Some(Err(err)) => ProjectPreview { path: path.clone(), name: path.clone(), files: Vec::new(), error: Some(err.clone()) },
                None => ProjectPreview { path: path.clone(), name: path.clone(), files: Vec::new(), error: Some(String::from("It stopped before it said what it would change.")) },
            }
        })
        .collect())
}

/// Replaces in the files `chosen` of the project at `root`, each only while it still has the hash it was previewed
/// with, writing through Files' save (inside the project, never in `.git`, links and permissions kept). Says how many
/// were replaced in how many files, naming the files it couldn't.
fn replace_in(root: &Path, find: &Find, with: &str, chosen: &[Chosen], secrets: &[String]) -> Result<String, String> {
    let finder = project_search::finder(&find.ask())?;
    let (mut replaced, mut files) = (0, 0);
    let mut refused = Vec::new();
    for file in chosen {
        let result = (|| {
            let bytes = crate::services::explorer::read_bytes(root, &file.path, MOST_FILE)?;
            if crate::services::explorer::hash_of(&bytes) != file.hash {
                return Err(String::from("changed since the preview"));
            }
            let text = String::from_utf8(bytes).map_err(|_| String::from("no longer text"))?;
            let (new, count, _) = replace_lines(&text, &finder, with, find.regex, secrets);
            if count > 0 {
                crate::services::explorer::save_file(root, &file.path, &new, &file.hash, false)?;
            }
            Ok(count)
        })();
        match result {
            Ok(0) => {}
            Ok(count) => {
                replaced += count;
                files += 1;
            }
            Err(why) => refused.push(format!("{} ({why})", file.path)),
        }
    }
    let done = format!("Replaced {replaced} in {files} {}.", if files == 1 { "file" } else { "files" });
    match (refused.is_empty(), files) {
        (true, _) => Ok(done),
        (false, 0) => Err(format!("Nothing replaced: {}.", refused.join(", "))),
        (false, _) => Ok(format!("{done} Not replaced: {}.", refused.join(", "))),
    }
}

/// Replaces `find` with `with` in the files chosen in each project (`files`, by project path, from the preview), four
/// projects at a time, each one's result sent as it ends (`repos-result`). A batch, so Cancel stops projects not
/// started yet.
pub(crate) async fn repos_replace(app: AppCtx, batch: String, find: Find, with: String, files: HashMap<String, Vec<Chosen>>) -> Result<Vec<RowResult>, String> {
    if find.text.is_empty() {
        return Err(String::from("Type what to find first."));
    }
    project_search::finder(&find.ask())?;
    let normal = |p: &str| p.replace('\\', "/");
    let files: HashMap<String, Vec<Chosen>> = files.into_iter().map(|(path, chosen)| (normal(&path), chosen)).collect();
    let projects: Vec<String> = files.keys().cloned().collect();
    across_repos::across(&app, &batch, &projects, |target, _| {
        let (app, find, with) = (app.clone(), find.clone(), with.clone());
        let chosen = files.get(&normal(&target.path)).cloned().unwrap_or_default();
        async move {
            let secrets = secrets_of(&app, &target.root, &target.data);
            let root = target.root.clone();
            crate::app::spawn_blocking(move || replace_in(&root, &find, &with, &chosen, &secrets)).await.map_err(|err| err.to_string())?
        }
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(text: &str) -> Find {
        Find { text: text.to_string(), ..Find::default() }
    }

    fn finder(find: &Find) -> regex::Regex {
        project_search::finder(&find.ask()).unwrap()
    }

    /// Text is replaced as written, a pattern's groups filled in, a line at a time with its line end kept; lines
    /// changed are listed with their numbers.
    #[test]
    fn a_replacement_changes_each_match_and_keeps_line_ends() {
        let text = "let api = \"https://old.example.com\";\r\nnothing here\nold.example.com/v2\n";
        let f = find("old.example.com");
        let (new, count, lines) = replace_lines(text, &finder(&f), "new.example.com", false, &[]);
        assert_eq!(new, "let api = \"https://new.example.com\";\r\nnothing here\nnew.example.com/v2\n");
        assert_eq!(count, 2);
        assert_eq!(lines.iter().map(|l| l.line).collect::<Vec<_>>(), vec![0, 2]);
        assert_eq!(lines[1], LineChange { line: 2, before: String::from("old.example.com/v2"), after: String::from("new.example.com/v2") });
        // (As written: `$1` isn't a group unless it's a pattern)
        let (literal, _, _) = replace_lines("a1", &finder(&find("a")), "$1", false, &[]);
        assert_eq!(literal, "$11");
        let p = Find { text: String::from(r"v(\d+)"), regex: true, ..Find::default() };
        let (grouped, count, _) = replace_lines("v1 and v22, no end", &finder(&p), "version-$1", true, &[]);
        assert_eq!((grouped.as_str(), count), ("version-1 and version-22, no end", 2));
    }

    /// Whole words and case are as the search finds them, empty matches are left alone, and a match touching a secret
    /// value is never replaced.
    #[test]
    fn a_replacement_finds_only_what_the_search_finds_and_never_touches_a_secret() {
        let f = Find { text: String::from("log"), whole_word: true, case_sensitive: true, ..Find::default() };
        let (new, count, _) = replace_lines("log Log logger log\n", &finder(&f), "trace", false, &[]);
        assert_eq!((new.as_str(), count), ("trace Log logger trace\n", 2));
        let empty = Find { text: String::from("x*"), regex: true, ..Find::default() };
        let (new, count, _) = replace_lines("abc", &finder(&empty), "-", true, &[]);
        assert_eq!((new.as_str(), count), ("abc", 0));
        let secret = vec![String::from("tok-abc-123")];
        let (new, count, _) = replace_lines("tok-abc-123 abc\n", &finder(&find("abc")), "xyz", false, &secret);
        assert_eq!((new.as_str(), count), ("tok-abc-123 xyz\n", 1));
    }

    /// A project's preview lists each file with what changes, the patterns choosing the files, secrets masked; the
    /// apply replaces only in files still as previewed.
    #[test]
    fn a_preview_lists_each_file_and_the_apply_refuses_a_file_changed_since() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::write(root.join("src/a.rs"), "const URL: &str = \"old.example.com\"; // key-9876\n").unwrap();
        fs::write(root.join("src/b.rs"), "old.example.com\n").unwrap();
        fs::write(root.join("docs/a.md"), "old.example.com\n").unwrap();
        fs::write(root.join(".gitignore"), "build/\n").unwrap();
        fs::create_dir_all(root.join("build")).unwrap();
        fs::write(root.join("build/out.txt"), "old.example.com\n").unwrap();
        let f = Find { include: String::from("src/**"), ..find("old.example.com") };
        let secrets = vec![String::from("key-9876")];
        let files = preview_project(root, &f, "new.example.com", &secrets).unwrap();
        assert_eq!(files.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), vec!["src/a.rs", "src/b.rs"], "only src, and nothing ignored");
        assert_eq!(files[0].lines[0].after, "const URL: &str = \"new.example.com\"; // ***");
        let all = preview_project(root, &find("old.example.com"), "new.example.com", &secrets).unwrap();
        assert!(all.iter().all(|f| !f.path.starts_with("build/")), "ignored files are left out");
        // b.rs changes after the preview: it's refused, a.rs is replaced
        fs::write(root.join("src/b.rs"), "old.example.com\nmore\n").unwrap();
        let chosen: Vec<Chosen> = files.iter().map(|f| Chosen { path: f.path.clone(), hash: f.hash.clone() }).collect();
        let said = replace_in(root, &f, "new.example.com", &chosen, &secrets).unwrap();
        assert_eq!(said, "Replaced 1 in 1 file. Not replaced: src/b.rs (changed since the preview).");
        assert_eq!(fs::read_to_string(root.join("src/a.rs")).unwrap(), "const URL: &str = \"new.example.com\"; // key-9876\n");
        assert_eq!(fs::read_to_string(root.join("src/b.rs")).unwrap(), "old.example.com\nmore\n");
        assert_eq!(fs::read_to_string(root.join("docs/a.md")).unwrap(), "old.example.com\n", "not chosen");
        // A path out of the project is never read or written
        let out = replace_in(root, &f, "x", &[Chosen { path: String::from("../outside.txt"), hash: String::new() }], &[]);
        assert!(out.is_err(), "{out:?}");
    }

    async fn app_with(dir: &Path, names: &[&str]) -> (AppCtx, Vec<String>) {
        let (app, _host) = crate::app::tests::test_app(&dir.join("data"));
        let mut paths = Vec::new();
        for name in names {
            let root = dir.join(name);
            fs::create_dir_all(&root).unwrap();
            fs::write(root.join("config.txt"), format!("api: old.example.com\nname: {name}\n")).unwrap();
            paths.push(root.to_string_lossy().replace('\\', "/"));
        }
        app.state::<SharedProjects>().lock().unwrap().extend(names.iter().zip(&paths).map(|(name, path)| Project { name: name.to_string(), path: path.clone() }));
        (app, paths)
    }

    /// Each chosen project is searched, in the order named, one that isn't saved saying so in its place.
    #[tokio::test(flavor = "multi_thread")]
    async fn each_chosen_project_is_searched_and_one_not_saved_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let (app, mut paths) = app_with(dir.path(), &["web", "api"]).await;
        paths.push(String::from("/nowhere/else"));
        let found = repos_search(app, paths.clone(), find("old.example.com")).await.unwrap();
        assert_eq!(found.iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), paths.iter().map(String::as_str).collect::<Vec<_>>());
        assert_eq!((found[0].name.as_str(), found[0].groups[0]["path"].as_str(), found[0].groups[0]["matches"].as_array().map(Vec::len)), ("web", Some("config.txt"), Some(1)));
        assert!(found[1].error.is_none() && found[1].groups[0]["matches"][0]["line"] == 0);
        assert_eq!(found[2].error.as_deref(), Some("/nowhere/else is not one of your projects."));
    }

    /// A preview then an apply across projects: each project's row says what it replaced.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_previewed_replacement_is_applied_in_each_project_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let (app, paths) = app_with(dir.path(), &["web", "api"]).await;
        let preview = repos_replace_preview(app.clone(), paths.clone(), find("old.example.com"), String::from("new.example.com")).await.unwrap();
        assert_eq!(preview.iter().map(|p| p.files.len()).collect::<Vec<_>>(), vec![1, 1]);
        // Only web chosen
        let files = HashMap::from([(paths[0].clone(), preview[0].files.iter().map(|f| Chosen { path: f.path.clone(), hash: f.hash.clone() }).collect())]);
        let rows = repos_replace(app, String::from("replace-1"), find("old.example.com"), String::from("new.example.com"), files).await.unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].path.as_str(), rows[0].ok, rows[0].text.as_str()), (paths[0].as_str(), true, "Replaced 1 in 1 file."));
        assert_eq!(fs::read_to_string(dir.path().join("web/config.txt")).unwrap(), "api: new.example.com\nname: web\n");
        assert_eq!(fs::read_to_string(dir.path().join("api/config.txt")).unwrap(), "api: old.example.com\nname: api\n");
    }

    /// A pattern that can't be searched with is said once, before any project is read.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_pattern_that_cannot_be_searched_with_is_said_once() {
        let dir = tempfile::tempdir().unwrap();
        let (app, paths) = app_with(dir.path(), &["web"]).await;
        let bad = Find { text: String::from("("), regex: true, ..Find::default() };
        let err = repos_search(app, paths, bad).await.unwrap_err();
        assert!(err.starts_with("That isn't a pattern that can be searched with"), "{err}");
    }
}
