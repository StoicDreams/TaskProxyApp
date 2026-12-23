//! Git Across Repos' Search & Replace tab: Files' search run in every chosen project at once (`repos_search`), with
//! text or a pattern, Match Case, Whole Word, and files to search or leave out; results grouped by project and file,
//! a line opening in that project's Files (`Repos::open_found`, which the shell opens the project for first). A
//! replacement is previewed as each file's changed lines (`repos_replace_preview`), each project and file included or
//! left out, and applied to those included (`repos_replace`, a batch with a row per project, a file changed since the
//! preview refused); the projects replaced in are then committed, and pushed, with one message (`repos_commit` with
//! `sync`), only the files replaced, each through its project's commit queue and Run Before Commit script.

use super::{Incoming, Outcome, Repos, diff_text_ui};
use fabric_ui::Ui;
use serde_json::{Map, Value, json};

/// The tab's name, kept per project as the others are.
pub const TAB: &str = "Search & Replace";

/// What the services answered, for the search or preview asked for as `.0`.
pub enum SearchIncoming {
    Found(u64, Result<Value, String>),
    Preview(u64, Result<Value, String>),
    /// What each project replaced in commits with, and the message and whether to push.
    Details(Result<Value, String>, String, bool),
}

/// A file in a replacement's preview: what changes in it, and whether it's included.
#[derive(Clone, Debug, PartialEq)]
pub struct PreviewFile {
    pub path: String,
    pub count: usize,
    pub hash: String,
    pub include: bool,
    /// Its changed lines as a diff's (`-` before, `+` after), split into lines once.
    pub diff: super::DiffText,
    pub shown: bool,
}

/// A project in a replacement's preview.
#[derive(Clone, Debug, PartialEq)]
pub struct Previewed {
    pub path: String,
    pub name: String,
    pub include: bool,
    pub error: Option<String>,
    pub files: Vec<PreviewFile>,
}

/// The tab's state: what's searched and how, the results, the preview, and what was replaced, to commit.
#[derive(Default)]
pub struct AcrossSearch {
    pub text: String,
    pub with: String,
    pub case_sensitive: bool,
    pub whole_word: bool,
    pub regex: bool,
    pub include: String,
    pub exclude: String,
    /// The newest search and preview asked for: answers to older ones are let go.
    asked: u64,
    preview_asked: u64,
    pub searching: bool,
    pub found: Option<Result<Vec<Value>, String>>,
    pub previewing: bool,
    pub preview: Option<Result<Vec<Previewed>, String>>,
    /// What the newest preview asked was of: what to find and what with. A replacement sends these, so it replaces only
    /// what was previewed, and waits for Preview Again once either is changed (2026-12-10: it sent the fields as they
    /// were then, so a Replace with or Find changed after the preview was written unseen).
    previewed_for: Option<(Value, String)>,
    /// The files asked to be replaced in, by project; then those replaced in (the projects whose rows said so).
    replacing: Vec<(String, Vec<String>)>,
    pub replaced: Vec<(String, Vec<String>)>,
    pub message: String,
    /// What each project commits with is being read.
    pub committing: bool,
    /// The batch going commits the files replaced.
    pub commit_going: bool,
}

impl AcrossSearch {
    /// Whether what to find and what with are still what the preview was made of.
    pub fn as_previewed(&self) -> bool {
        self.previewed_for.as_ref().is_some_and(|(find, with)| *find == self.find() && *with == self.with)
    }

    /// What to find, as the services read it.
    fn find(&self) -> Value {
        json!({
            "text": self.text,
            "caseSensitive": self.case_sensitive,
            "wholeWord": self.whole_word,
            "regex": self.regex,
            "include": self.include,
            "exclude": self.exclude,
        })
    }

    /// Starts from the header's Search: its text and how it searched files.
    pub fn start_from(&mut self, text: &str, choices: &crate::search::Choices) {
        self.text = text.to_string();
        self.case_sensitive = choices.case_sensitive;
        self.whole_word = choices.whole_word;
        self.regex = choices.regex;
        self.include = choices.include.clone();
        self.exclude = choices.exclude.clone();
    }
}

/// Said when Replace is pressed with what to find or what with changed since the preview.
pub const CHANGED_SINCE_PREVIEW: &str = "Find or Replace with changed since the preview, so nothing was replaced. Preview Again to see what it would change now.";

/// A replacement's preview, from the services' answer: every project and file included.
pub fn previewed(list: &Value) -> Vec<Previewed> {
    list.as_array()
        .into_iter()
        .flatten()
        .map(|p| Previewed {
            path: p["path"].as_str().unwrap_or_default().to_string(),
            name: p["name"].as_str().unwrap_or_default().to_string(),
            error: p["error"].as_str().map(String::from),
            include: p["error"].is_null() && p["files"].as_array().is_some_and(|f| !f.is_empty()),
            files: p["files"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|f| PreviewFile {
                    path: f["path"].as_str().unwrap_or_default().to_string(),
                    count: f["count"].as_u64().unwrap_or(0) as usize,
                    hash: f["hash"].as_str().unwrap_or_default().to_string(),
                    include: true,
                    diff: super::DiffText::of(&diff_text(&f["lines"])),
                    shown: false,
                })
                .collect(),
        })
        .collect()
}

/// A file's changed lines as a diff's: where each is, then its text before and after.
pub fn diff_text(lines: &Value) -> String {
    let mut out = String::new();
    for line in lines.as_array().into_iter().flatten() {
        out.push_str(&format!("@@ line {} @@\n", line["line"].as_u64().unwrap_or(0) + 1));
        for before in line["before"].as_str().unwrap_or_default().split('\n') {
            out.push_str(&format!("-{before}\n"));
        }
        for after in line["after"].as_str().unwrap_or_default().split('\n') {
            out.push_str(&format!("+{after}\n"));
        }
    }
    out
}

/// What a replacement sends, from its preview: each included project's included files, with the hash each was
/// previewed at.
pub fn chosen_files(preview: &[Previewed]) -> Map<String, Value> {
    preview
        .iter()
        .filter(|p| p.include)
        .filter_map(|p| {
            let files: Vec<Value> = p.files.iter().filter(|f| f.include).map(|f| json!({ "path": f.path, "hash": f.hash })).collect();
            (!files.is_empty()).then(|| (p.path.clone(), Value::Array(files)))
        })
        .collect()
}

/// The commits for the files replaced, from what each project commits with (`repos_details`): each one's files from
/// its repo's folder (a file outside its repo can't be committed there), its always-left-out files and its Run Before
/// Commit script; and why each other project replaced in can't commit.
pub fn commit_items_for(details: &Value, replaced: &[(String, Vec<String>)]) -> (Vec<Value>, Vec<(String, String)>) {
    let (mut items, mut skipped) = (Vec::new(), Vec::new());
    for (path, files) in replaced {
        let Some(detail) = details.as_array().into_iter().flatten().find(|d| d["path"].as_str().is_some_and(|p| p.replace('\\', "/") == path.replace('\\', "/"))) else {
            skipped.push((path.clone(), String::from("It wasn't read.")));
            continue;
        };
        let Some(repo) = detail["repo"].as_str() else {
            skipped.push((path.clone(), String::from("This project has no git repo.")));
            continue;
        };
        let script = match super::commit_script(detail) {
            Ok(script) => script,
            Err(why) => {
                skipped.push((path.clone(), why));
                continue;
            }
        };
        let in_repo: Vec<String> = files
            .iter()
            .filter_map(|f| if repo.is_empty() { Some(f.clone()) } else { f.strip_prefix(&format!("{repo}/")).map(String::from) })
            .collect();
        if in_repo.is_empty() {
            skipped.push((path.clone(), format!("No file replaced is in its repo, {repo}.")));
            continue;
        }
        items.push(json!({ "project": path, "repo": repo, "files": in_repo, "excluded": [], "ignored": detail["ignored"], "script": script }));
    }
    (items, skipped)
}

impl Repos {
    /// Shows the Search & Replace tab searching for `text` as the header's Search searched files.
    pub fn show_search(&mut self, text: &str, choices: &crate::search::Choices) {
        self.search.start_from(text, choices);
        self.kept.choose(&self.app, super::TABS, &mut self.tab, TAB);
        self.run_search();
    }

    /// Searches the chosen projects.
    fn run_search(&mut self) {
        let projects = self.chosen_paths();
        if projects.is_empty() {
            self.note = Some((String::from("Choose at least one project first."), "warning"));
            return;
        }
        if self.search.text.is_empty() {
            return;
        }
        self.search.asked += 1;
        self.search.searching = true;
        let asked = self.search.asked;
        self.call("repos_search", json!({ "projects": projects, "find": self.search.find() }), move |r| Incoming::Search(SearchIncoming::Found(asked, r)));
    }

    /// Asks what the replacement would change in each chosen project.
    fn preview_replace(&mut self) {
        let projects = self.chosen_paths();
        if projects.is_empty() {
            self.note = Some((String::from("Choose at least one project first."), "warning"));
            return;
        }
        self.search.preview_asked += 1;
        self.search.previewing = true;
        self.search.preview = None;
        self.search.previewed_for = Some((self.search.find(), self.search.with.clone()));
        let asked = self.search.preview_asked;
        self.call("repos_replace_preview", json!({ "projects": projects, "find": self.search.find(), "with": self.search.with }), move |r| {
            Incoming::Search(SearchIncoming::Preview(asked, r))
        });
    }

    /// Replaces in the files the preview includes, what the preview was of.
    pub(super) fn apply_replace(&mut self) {
        let Some(Ok(preview)) = &self.search.preview else { return };
        let Some((find, with)) = self.search.previewed_for.clone().filter(|_| self.search.as_previewed()) else {
            self.note = Some((String::from(CHANGED_SINCE_PREVIEW), "warning"));
            return;
        };
        let files = chosen_files(preview);
        if files.is_empty() {
            self.note = Some((String::from("No file is included to replace in."), "warning"));
            return;
        }
        self.search.replacing = files
            .iter()
            .map(|(path, list)| (path.clone(), list.as_array().into_iter().flatten().filter_map(|f| f["path"].as_str().map(String::from)).collect()))
            .collect();
        self.search.replaced.clear();
        self.start("Replace", "repos_replace", json!({ "find": find, "with": with, "files": files }));
    }

    /// Once a replacement's batch ends: the projects whose rows say it went are the ones to commit, and the preview,
    /// now out of date, goes.
    pub(super) fn replace_done(&mut self) {
        let replacing = std::mem::take(&mut self.search.replacing);
        self.search.replaced = replacing.into_iter().filter(|(path, _)| matches!(self.rows.get(path), Some(Outcome::Done { ok: true, .. }))).collect();
        self.search.preview = None;
        if !self.search.text.is_empty() {
            self.run_search();
        }
    }

    /// Commits the files replaced, in each project replaced in, with the message, then pushes them when `push`.
    fn commit_replaced(&mut self, push: bool) {
        let message = self.search.message.trim().to_string();
        if message.is_empty() {
            self.note = Some((String::from("Write a commit message to commit."), "warning"));
            return;
        }
        let projects: Vec<String> = self.search.replaced.iter().map(|(path, _)| path.clone()).collect();
        self.search.committing = true;
        self.call("repos_details", json!({ "projects": projects }), move |r| Incoming::Search(SearchIncoming::Details(r, message, push)));
    }

    pub(super) fn receive_search(&mut self, item: SearchIncoming) {
        match item {
            SearchIncoming::Found(asked, result) => {
                if asked == self.search.asked {
                    self.search.searching = false;
                    self.search.found = Some(result.map(|v| v.as_array().cloned().unwrap_or_default()));
                }
            }
            SearchIncoming::Preview(asked, result) => {
                if asked == self.search.preview_asked {
                    self.search.previewing = false;
                    self.search.preview = Some(result.map(|v| previewed(&v)));
                }
            }
            SearchIncoming::Details(result, message, push) => {
                self.search.committing = false;
                let details = match result {
                    Ok(details) => details,
                    Err(err) => {
                        self.note = Some((err, "danger"));
                        return;
                    }
                };
                let (items, skipped) = commit_items_for(&details, &self.search.replaced);
                if items.is_empty() {
                    let why = skipped.iter().map(|(path, why)| format!("{path}: {why}")).collect::<Vec<_>>().join(" ");
                    self.note = Some((format!("Nothing to commit. {why}"), "warning"));
                    return;
                }
                self.start(if push { "Commit and push" } else { "Commit" }, "repos_commit", json!({ "message": message, "items": items, "sync": push }));
                self.search.commit_going = self.batch.is_some();
                for (path, why) in skipped {
                    self.rows.insert(path, Outcome::Done { ok: false, text: format!("Not committed: {why}"), url: None });
                }
            }
        }
    }

    /// The tab: what to find and how, Search; the results; Replace with, its preview and Replace; then Commit and Push
    /// for the files replaced.
    pub(super) fn search_tab(&mut self, ui: &mut Ui) {
        ui.wrapped_label("Search every chosen project's files at once, as Files searches one: files a .gitignore leaves out, .git, and files that aren't text or are over 5 MB are left out, and secret values are never found. Click a line to open it in that project's Files. Replace previews each change first, then commits and pushes the files replaced in each project with one message.");
        let idle = !self.going();
        let mut go = false;
        let typed = !self.search.text.is_empty();
        let ((_, entered), pressed) = crate::widgets::action_row(
            ui,
            |ui| crate::widgets::entered(ui, |ui| crate::widgets::text_field(ui, "Find", &mut self.search.text, "Text, or a pattern with Pattern on", false)),
            &[crate::widgets::Action::icon("Search", "search", "primary").enabled(typed)],
        );
        if entered || pressed.first().is_some_and(|p| p.clicked()) {
            go = true;
        }
        let options = [("Match Case", self.search.case_sensitive), ("Whole Word", self.search.whole_word), ("Pattern", self.search.regex)];
        let chips: Vec<crate::layout::Chip> = options.iter().map(|(label, on)| crate::layout::Chip::new(label, *on)).collect();
        match crate::layout::chip_toggles(ui, Some("Match"), &chips, |_| {}).0 {
            Some(0) => self.search.case_sensitive = !self.search.case_sensitive,
            Some(1) => self.search.whole_word = !self.search.whole_word,
            Some(2) => self.search.regex = !self.search.regex,
            _ => {}
        }
        ui.horizontal_wrapped(|ui| {
            crate::widgets::text_field(ui, "Files to search", &mut self.search.include, "src/**, *.rs", false);
            crate::widgets::text_field(ui, "Files to leave out", &mut self.search.exclude, "*.min.js, dist/**", false);
        });
        if go {
            self.run_search();
        }
        self.results_ui(ui);
        ui.add_space(crate::layout::SECTION_GAP);
        crate::widgets::text_field(ui, "Replace with", &mut self.search.with, if self.search.regex { "Text; $1 or ${name} for a group" } else { "Text" }, false);
        let included: usize = match &self.search.preview {
            Some(Ok(preview)) => preview.iter().filter(|p| p.include).map(|p| p.files.iter().filter(|f| f.include).count()).sum(),
            _ => 0,
        };
        let as_previewed = self.search.as_previewed();
        let replace_label = format!("Replace in {included} {}", if included == 1 { "File" } else { "Files" });
        let (_, rs) = crate::widgets::action_row(
            ui,
            |_| (),
            &[
                crate::widgets::Action::new(if self.search.preview.is_some() { "Preview Again" } else { "Preview Replace" }, "secondary").enabled(idle && !self.search.text.is_empty() && !self.search.previewing),
                crate::widgets::Action::new(&replace_label, "primary").enabled(idle && included > 0 && as_previewed),
            ],
        );
        if self.search.preview.is_some() && !as_previewed {
            ui.tooltip(&rs[1], "Find or Replace with changed since the preview: Preview Again first");
        }
        if rs[0].clicked() {
            self.preview_replace();
        }
        if rs[1].clicked() {
            self.apply_replace();
        }
        if self.search.previewing {
            ui.weak("Working out each project's changes...");
        }
        self.preview_ui(ui);
        if !self.search.replaced.is_empty() {
            self.commit_replaced_ui(ui);
        }
    }

    /// The results, grouped by project and file; a line clicked opens in that project's Files.
    fn results_ui(&mut self, ui: &mut Ui) {
        if self.search.searching {
            ui.weak("Searching each project...");
            return;
        }
        let Some(found) = &self.search.found else { return };
        // (Drawn from where they're kept, not copied every frame)
        let projects = match found {
            Err(err) => {
                crate::widgets::alert(ui, err, "danger", false);
                return;
            }
            Ok(projects) => projects,
        };
        let case_sensitive = self.search.case_sensitive;
        let count = |p: &Value| p["groups"].as_array().into_iter().flatten().map(|g| g["matches"].as_array().map_or(0, Vec::len)).sum::<usize>();
        let total: usize = projects.iter().map(count).sum();
        let files: usize = projects.iter().map(|p| p["groups"].as_array().map_or(0, Vec::len)).sum();
        let with = projects.iter().filter(|p| count(p) > 0).count();
        ui.weak(&format!("{total} {} in {files} {} in {with} of {} {}", if total == 1 { "match" } else { "matches" }, if files == 1 { "file" } else { "files" }, projects.len(), if projects.len() == 1 { "project" } else { "projects" }));
        let mut open = None;
        for (p, project) in projects.iter().enumerate() {
            let name = project["name"].as_str().unwrap_or_default();
            let path = project["path"].as_str().unwrap_or_default();
            let groups = project["groups"].as_array().map(Vec::as_slice).unwrap_or_default();
            ui.push_id(("found", p), |ui| {
                let r = crate::terminals::bold_label(ui, &format!("{name} ({})", count(project)));
                ui.tooltip(&r, path);
                if let Some(err) = project["error"].as_str() {
                    crate::widgets::alert(ui, err, "warning", false);
                }
                if project["truncated"] == true {
                    ui.weak("Stopped at the most it shows: narrow the search to see the rest.");
                }
                crate::widgets::inset(ui, 16.0, 0.0, |ui| {
                    for (g, group) in groups.iter().enumerate() {
                        let matches = group["matches"].as_array().map(Vec::as_slice).unwrap_or_default();
                        ui.label(&format!("{} ({})", group["path"].as_str().unwrap_or_default(), matches.len()));
                        crate::widgets::inset(ui, 16.0, 0.0, |ui| {
                            for (m, found) in matches.iter().enumerate() {
                                let text = format!(
                                    "{}  {}{}{}",
                                    found["line"].as_u64().unwrap_or(0) + 1,
                                    found["before"].as_str().unwrap_or_default().trim_start(),
                                    found["text"].as_str().unwrap_or_default(),
                                    found["after"].as_str().unwrap_or_default().trim_end()
                                );
                                if ui.push_id(("line", g, m), |ui| ui.selectable(false, &text)).clicked()
                                    && let Some(to) = crate::search::go_of(group, found, case_sensitive)
                                {
                                    open = Some((name.to_string(), path.to_string(), to));
                                }
                            }
                        });
                    }
                });
            });
        }
        if open.is_some() {
            self.open_found = open;
        }
    }

    /// The preview: each project and file included or left out, a file's changes shown when clicked.
    fn preview_ui(&mut self, ui: &mut Ui) {
        let Some(preview) = self.search.preview.take() else { return };
        let mut preview = match preview {
            Err(err) => {
                crate::widgets::alert(ui, &err, "danger", false);
                self.search.preview = Some(Err(err));
                return;
            }
            Ok(preview) => preview,
        };
        if preview.iter().all(|p| p.files.is_empty() && p.error.is_none()) {
            ui.weak("Nothing to replace in the chosen projects.");
        }
        for (p, project) in preview.iter_mut().enumerate() {
            ui.push_id(("preview", p), |ui| {
                let replacements: usize = project.files.iter().map(|f| f.count).sum();
                let title = format!("{} ({} in {} {})", project.name, replacements, project.files.len(), if project.files.len() == 1 { "file" } else { "files" });
                let can = !project.files.is_empty();
                let r = ui.add_enabled(can, |ui| ui.checkbox(&mut project.include, &title));
                ui.tooltip(&r, &project.path);
                if let Some(err) = &project.error {
                    crate::widgets::alert(ui, err, "warning", false);
                }
                if !project.include {
                    return;
                }
                crate::widgets::inset(ui, 24.0, 0.0, |ui| {
                    for (f, file) in project.files.iter_mut().enumerate() {
                        ui.push_id(("file", f), |ui| {
                            ui.horizontal(|ui| {
                                ui.checkbox(&mut file.include, &format!("{} ({})", file.path, file.count));
                                if crate::widgets::link(ui, if file.shown { "Hide changes" } else { "Changes" }).clicked() {
                                    file.shown = !file.shown;
                                }
                            });
                            if file.shown {
                                diff_text_ui(ui, &file.diff);
                            }
                        });
                    }
                });
            });
        }
        self.search.preview = Some(Ok(preview));
    }

    /// The message the files replaced are committed with, in each project replaced in, and Commit or Commit and Push.
    fn commit_replaced_ui(&mut self, ui: &mut Ui) {
        ui.add_space(crate::layout::SECTION_GAP);
        let files: usize = self.search.replaced.iter().map(|(_, f)| f.len()).sum();
        let projects = self.search.replaced.len();
        ui.wrapped_label(&format!(
            "Replaced in {files} {} in {projects} {}. Commit them with one message, each project's through its commit queue and Run Before Commit script; Commit and Push pushes each one after.",
            if files == 1 { "file" } else { "files" },
            if projects == 1 { "project" } else { "projects" }
        ));
        crate::widgets::message_field(ui, &mut self.search.message, None, "Commit message", 3, "");
        let ready = !self.going() && !self.search.committing && !self.search.message.trim().is_empty();
        let (_, rs) = crate::widgets::action_row(ui, |_| (), &[crate::widgets::Action::new("Commit", "secondary").enabled(ready), crate::widgets::Action::new("Commit and Push", "primary").enabled(ready)]);
        if rs[0].clicked() {
            self.commit_replaced(false);
        }
        if rs[1].clicked() {
            self.commit_replaced(true);
        }
    }

    /// After a commit of the files replaced: they're committed, so nothing is left to commit.
    pub(super) fn commit_done(&mut self) {
        let committed: Vec<String> = self.rows.iter().filter(|(_, o)| matches!(o, Outcome::Done { ok: true, .. })).map(|(p, _)| p.clone()).collect();
        self.search.replaced.retain(|(path, _)| !committed.contains(path));
        if self.search.replaced.is_empty() {
            self.search.message.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A preview's lines become a diff: where each line is, then before and after.
    #[test]
    fn a_previews_lines_read_as_a_diff() {
        let lines = json!([{ "line": 0, "before": "url = old", "after": "url = new" }, { "line": 9, "before": "a old", "after": "a\nnew" }]);
        assert_eq!(diff_text(&lines), "@@ line 1 @@\n-url = old\n+url = new\n@@ line 10 @@\n-a old\n+a\n+new\n");
    }

    /// Only included projects' included files are sent, with the hash each was previewed at.
    #[test]
    fn only_included_projects_and_files_are_replaced_in() {
        let mut preview = previewed(&json!([
            { "path": "/p/web", "name": "web", "files": [{ "path": "a.txt", "count": 2, "hash": "h1", "lines": [] }, { "path": "b.txt", "count": 1, "hash": "h2", "lines": [] }] },
            { "path": "/p/api", "name": "api", "files": [{ "path": "c.txt", "count": 1, "hash": "h3", "lines": [] }] },
            { "path": "/p/none", "name": "none", "files": [] },
            { "path": "/nowhere", "name": "/nowhere", "files": [], "error": "/nowhere is not one of your projects." },
        ]));
        assert_eq!(preview.iter().map(|p| p.include).collect::<Vec<_>>(), vec![true, true, false, false], "nothing to replace: not included");
        preview[0].files[1].include = false;
        preview[1].include = false;
        let files = chosen_files(&preview);
        assert_eq!(Value::Object(files), json!({ "/p/web": [{ "path": "a.txt", "hash": "h1" }] }));
    }

    /// Replace sends what the preview was of, and nothing once Find or Replace with changed since it (2026-12-10: the
    /// fields as they were then were sent, so a change made after the preview was written unseen).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_replacement_replaces_only_what_was_previewed() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut repos = Repos::new(app, std::sync::Arc::new(|| {}));
        repos.search.text = String::from("old.example.com");
        repos.search.with = String::from("new.example.com");
        repos.search.previewed_for = Some((repos.search.find(), repos.search.with.clone()));
        repos.search.preview = Some(Ok(previewed(&json!([{ "path": "/p/web", "name": "web", "files": [{ "path": "a.txt", "count": 1, "hash": "h1", "lines": [] }] }]))));
        repos.search.with = String::from("typo.example.com");
        repos.apply_replace();
        assert!(repos.batch.is_none(), "nothing sent");
        assert_eq!(repos.note, Some((String::from(CHANGED_SINCE_PREVIEW), "warning")));
        repos.search.with = String::from("new.example.com");
        repos.apply_replace();
        assert!(repos.batch.is_some(), "sent as previewed");
    }

    /// Enter in Find searches, as its button does (2026-12-23: it did nothing).
    #[tokio::test(flavor = "multi_thread")]
    async fn enter_in_find_searches() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::shell_view::testing::remember_project(&app, "Web", &dir.path().join("web").to_string_lossy());
        let repos = std::rc::Rc::new(std::cell::RefCell::new(Repos::new(app, std::sync::Arc::new(|| {}))));
        let drawn = repos.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().search_tab(ui));
        h.set_size(fabric_ui::vec2(900.0, 700.0)).step();
        h.focus(fabric_ui::Role::TextInput, "Find");
        h.type_text("old").step();
        let asked = repos.borrow().search.asked;
        h.press(fabric_ui::Key::Enter).step();
        assert_eq!(repos.borrow().search.asked, asked + 1);
    }

    /// The files replaced are committed from their repo's folder; a file outside it, a project with no repo or a script
    /// that can't run is said, not committed.
    #[test]
    fn files_replaced_are_committed_from_their_repos_folder() {
        let details = json!([
            { "path": "/p/web", "repo": "", "ignored": ["/x"], "script": null },
            { "path": "/p/mono", "repo": "app", "ignored": [], "script": null },
            { "path": "/p/out", "repo": "app", "ignored": [], "script": null },
            { "path": "/p/none", "repo": null },
            { "path": "/p/script", "repo": "", "ignored": [], "script": "build.ps1", "scriptText": "param([Parameter(Mandatory)][string]$Version)\n", "values": {} },
        ]);
        let replaced: Vec<(String, Vec<String>)> = [("/p/web", vec!["a.txt"]), ("/p/mono", vec!["app/src/b.rs", "docs/c.md"]), ("/p/out", vec!["docs/c.md"]), ("/p/none", vec!["a.txt"]), ("/p/script", vec!["a.txt"])]
            .into_iter()
            .map(|(p, f)| (p.to_string(), f.into_iter().map(String::from).collect()))
            .collect();
        let (items, skipped) = commit_items_for(&details, &replaced);
        assert_eq!(items, vec![
            json!({ "project": "/p/web", "repo": "", "files": ["a.txt"], "excluded": [], "ignored": ["/x"], "script": null }),
            json!({ "project": "/p/mono", "repo": "app", "files": ["src/b.rs"], "excluded": [], "ignored": [], "script": null }),
        ]);
        assert_eq!(skipped.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>(), vec!["/p/out", "/p/none", "/p/script"]);
        assert_eq!(skipped[0].1, "No file replaced is in its repo, app.");
        assert!(skipped[2].1.starts_with("Fill in Version"), "{}", skipped[2].1);
    }
}
