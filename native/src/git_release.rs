//! The Git Controller's Release tab (a child of `git.rs`): a release's notes drafted from the commits since the last
//! tag (`release_draft`), rewritten by AI for the people using the software when Release notes is on in Use AI For
//! (`release_write`), edited beside their preview, then saved as chosen: a CHANGELOG.md section and the tag made with
//! them, pushed if asked (`release_save`), a page in the project's navigation (as New Page makes one), and a release
//! on GitHub or GitLab through a plugin contributing `releases` (`release_publish`).

use crate::widgets::Action;
use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

type Wake = Arc<dyn Fn() + Send + Sync>;

enum Incoming {
    Drafted(String, Result<Value, String>),
    /// AI's notes, for the request `id`, asked in `repo` with the notes as they were (`before`).
    Written { id: String, repo: String, before: String, result: Result<Value, String> },
    Plugins(Value),
    /// Saving ended: what each part said, and whether any failed.
    Saved(Vec<(String, &'static str)>),
    /// Something that failed on its own, such as a link: why.
    Failed(String),
}

/// What's said when AI's notes come after the notes were changed, or another repo was chosen.
pub const CHANGED_WHILE_WRITING: &str = "The notes changed while AI was writing, so its rewrite wasn't used, to keep your changes. Write with AI again to replace them.";

/// Where the notes go.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SaveTo {
    pub changelog: bool,
    pub page: bool,
    pub tag: bool,
    pub push_tag: bool,
    /// Publish a release through the plugin chosen (`plugin`).
    pub publish: bool,
    pub plugin: usize,
    /// GitHub's releases are made as drafts, to publish there once checked.
    pub draft: bool,
    pub prerelease: bool,
}

#[derive(Default)]
pub struct Release {
    inbox: Arc<Mutex<Vec<Incoming>>>,
    /// The repo drafted for, and what `release_draft` said of it.
    pub drafted: Option<(String, Result<Value, String>)>,
    pub version: String,
    pub notes: String,
    /// The notes were changed since drafted, so a new draft asks first.
    pub edited: bool,
    pub drafting: bool,
    /// The AI request writing the notes, while it writes.
    pub writing: Option<String>,
    pub save: SaveTo,
    pub saving: bool,
    pub said: Vec<(String, &'static str)>,
    /// The plugins that make releases (`releases`): id and name.
    pub plugins: Vec<(String, String)>,
    plugins_asked: bool,
    asking_redraft: bool,
    asks: u64,
}

impl Release {
    /// Drafts the notes again when next shown, unless they were changed, or are being written or saved.
    pub fn refresh(&mut self) {
        if !(self.edited || self.drafting || self.writing.is_some() || self.saving) {
            *self = Release::default();
        }
    }

    fn call(&self, app: &AppCtx, wake: &Wake, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (app.clone(), self.inbox.clone(), wake.clone(), name.to_string());
        taskproxy::app::spawn(async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    /// Drafts the notes for `repo` from its commits.
    pub fn draft(&mut self, app: &AppCtx, wake: &Wake, repo: &str) {
        self.drafting = true;
        self.drafted = Some((repo.to_string(), Ok(Value::Null)));
        let r = repo.to_string();
        self.call(app, wake, "release_draft", json!({ "repo": repo }), move |result| Incoming::Drafted(r, result));
    }

    fn receive(&mut self, repo: &str, item: Incoming) {
        match item {
            Incoming::Drafted(r, result) => {
                if r != repo {
                    return;
                }
                self.drafting = false;
                if let Ok(d) = &result {
                    self.version = d["version"].as_str().unwrap_or_default().to_string();
                    self.notes = d["notes"].as_str().unwrap_or_default().to_string();
                    self.edited = false;
                    self.save.changelog = d["changelog"] == true;
                }
                self.drafted = Some((r, result));
            }
            Incoming::Written { id, repo: asked_in, before, result } => {
                if self.writing.as_deref() != Some(id.as_str()) {
                    return;
                }
                self.writing = None;
                match result {
                    // (Typed over, or another repo's notes shown now: kept as they are; 2026-12-10, they were replaced)
                    Ok(_) if asked_in != repo || self.notes != before => {
                        self.said = vec![(String::from(CHANGED_WHILE_WRITING), "info")];
                    }
                    Ok(written) => {
                        self.notes = written.as_str().unwrap_or_default().to_string();
                        self.edited = true;
                        self.said = vec![(String::from("Rewritten by AI. Read it through before saving."), "info")];
                    }
                    Err(err) => self.said = vec![(err, "danger")],
                }
            }
            Incoming::Plugins(list) => {
                self.plugins = list
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|p| p["enabled"].as_bool().unwrap_or(false))
                    .filter(|p| p["manifest"]["contributes"].as_array().is_some_and(|c| c.iter().any(|c| c == "releases")))
                    .map(|p| (p["id"].as_str().unwrap_or_default().to_string(), p["manifest"]["name"].as_str().unwrap_or_default().to_string()))
                    .collect();
                if self.save.plugin >= self.plugins.len() {
                    self.save.plugin = 0;
                }
            }
            Incoming::Saved(said) => {
                self.saving = false;
                self.said = said;
            }
            Incoming::Failed(err) if err.is_empty() => {}
            Incoming::Failed(err) => self.said = vec![(err, "danger")],
        }
    }

    /// The tab for repo `repo` ("" the project's root).
    pub fn ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Wake, repo: &str) {
        let items = std::mem::take(&mut *self.inbox.lock().unwrap_or_else(|e| e.into_inner()));
        for item in items {
            self.receive(repo, item);
        }
        if self.drafted.as_ref().is_none_or(|(r, _)| r != repo) {
            self.said.clear();
            self.draft(app, wake, repo);
        }
        if !self.plugins_asked {
            self.plugins_asked = true;
            self.call(app, wake, "plugin_list", json!({}), |r| Incoming::Plugins(r.unwrap_or(Value::Null)));
        }
        ui.wrapped_label("Draft a release's notes from the commits since the last tag, grouped into what's new, what's fixed and the rest, with the tickets and pull requests they name. Change them as you like, then save them where your project keeps them.");
        let ai = crate::ai::is_on(app, "release");
        let busy = self.drafting || self.writing.is_some() || self.saving;
        let mut actions = vec![Action::icon("Draft Again", "refresh", "secondary").enabled(!busy)];
        if ai {
            actions.push(match self.writing {
                Some(_) => Action::icon("Stop Writing", "stop", "warning"),
                None => Action::icon("Write with AI", "sparkles", "info").enabled(!busy && !self.notes.trim().is_empty()),
            });
        }
        let pressed = crate::layout::section_header(ui, "Notes", &actions);
        ui.tooltip(&pressed[0], "Draft the notes again from the commits since the last tag");
        if pressed[0].clicked() {
            if self.edited { self.asking_redraft = true } else { self.draft(app, wake, repo) }
        }
        if let Some(write) = pressed.get(1)
            && write.clicked()
        {
            match self.writing.take() {
                // (Stopping it said nothing of the notes or a save: 2026-12-10, its answer cleared what was said)
                Some(id) => self.call(app, wake, "ai_cancel", json!({ "requestId": id }), |r| Incoming::Failed(r.err().unwrap_or_default())),
                None => {
                    self.asks += 1;
                    let id = format!("release-{}", self.asks);
                    self.writing = Some(id.clone());
                    let (r, before) = (repo.to_string(), self.notes.clone());
                    self.call(app, wake, "release_write", json!({ "repo": repo, "notes": self.notes, "requestId": id }), move |result| Incoming::Written { id, repo: r, before, result });
                }
            }
        }
        match self.drafted.as_ref().map(|(_, d)| d) {
            Some(Err(err)) => {
                crate::widgets::alert(ui, err, "danger", false);
                return;
            }
            Some(Ok(d)) if !d.is_null() => {
                ui.small(&about(d));
            }
            _ => {
                ui.weak("Reading the commits…");
            }
        }
        crate::widgets::text_field(ui, "Version", &mut self.version, "v2.4.0", false);
        let edit = crate::layout::markdown_editor(ui, app, ("release-notes", repo), &mut self.notes, crate::layout::MarkdownEditor::new("Release notes", 14));
        if edit.changed {
            self.edited = true;
        }
        if let Some(link) = edit.link {
            // (A link that can't open says why, by the notes)
            let (inbox, wake) = (self.inbox.clone(), wake.clone());
            crate::layout::open_link(app, &link, move |err| {
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(Incoming::Failed(err));
                }
                wake();
            });
        }
        self.save_ui(ui, app, wake, repo, busy);
        if self.asking_redraft {
            let mut open = true;
            let version = self.version.trim();
            let asked = format!("Draft {}'s notes{} again from the commits? Your changes to them are lost.", crate::git::repo_called(app, repo), if version.is_empty() { String::new() } else { format!(" for {version}") });
            if let Some(yes) = ui.confirm_dialog(&mut open, "Draft Again", &asked, "Draft Again", "Cancel") {
                if yes {
                    self.draft(app, wake, repo);
                }
                self.asking_redraft = false;
            } else if !open {
                self.asking_redraft = false;
            }
        }
    }

    fn save_ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Wake, repo: &str, busy: bool) {
        crate::layout::section(ui, "Save to", None, |ui| {
            crate::widgets::row_checkbox(ui, &mut self.save.changelog, "A section of CHANGELOG.md, above the releases before");
            crate::widgets::row_checkbox(ui, &mut self.save.page, "A page in the project's navigation, under Releases");
            let version = self.version.trim().to_string();
            crate::widgets::row_checkbox(ui, &mut self.save.tag, &format!("The tag {} on the commit checked out, the notes its message", if version.is_empty() { "named by the version" } else { version.as_str() }));
            if self.save.tag {
                crate::widgets::row_checkbox(ui, &mut self.save.push_tag, "Push the tag to origin");
            } else {
                self.save.push_tag = false;
            }
            if self.plugins.is_empty() {
                ui.small("A release on GitHub or GitLab is made through its plugin, once one that makes releases is installed and set up for this project.");
            } else {
                let names: Vec<String> = self.plugins.iter().map(|(_, n)| n.clone()).collect();
                crate::widgets::row_checkbox(ui, &mut self.save.publish, &format!("A release on {}", names.get(self.save.plugin).cloned().unwrap_or_default()));
                if self.save.publish {
                    if names.len() > 1 {
                        let names: Vec<&str> = names.iter().map(String::as_str).collect();
                        let width = ui.available_width().min(320.0);
                        crate::widgets::themed_combo(ui, "Release on", "", width, &mut self.save.plugin, &names);
                    }
                    crate::widgets::row_checkbox(ui, &mut self.save.draft, "As a draft, published there once checked");
                    crate::widgets::row_checkbox(ui, &mut self.save.prerelease, "Marked as a pre-release");
                }
            }
        });
        for (text, variant) in self.said.clone() {
            crate::widgets::alert(ui, &text, variant, false);
        }
        let any = self.save.changelog || self.save.page || self.save.tag || self.save.publish;
        let ready = any && !self.version.trim().is_empty() && !self.notes.trim().is_empty();
        let (_, pressed) = crate::widgets::action_row(ui, |ui| {
            if self.saving {
                ui.weak("Saving…");
            }
        }, &[Action::icon("Save Release", "tag", "primary").enabled(ready && !busy)]);
        if pressed[0].clicked() {
            self.saving = true;
            self.said.clear();
            self.start_save(app, wake, repo);
        }
    }

    /// Saves to each place chosen, in turn: the changelog and tag, the page, then the release; each says how it went.
    /// Each goes only to the project open when Save Release was clicked.
    fn start_save(&mut self, app: &AppCtx, wake: &Wake, repo: &str) {
        let (app, inbox, wake, repo) = (app.clone(), self.inbox.clone(), wake.clone(), repo.to_string());
        let (version, notes, save) = (self.version.trim().to_string(), self.notes.trim().to_string(), self.save.clone());
        let plugin = self.plugins.get(save.plugin).cloned();
        let project = crate::page_manage::open_project_id(&app).unwrap_or_default();
        taskproxy::app::spawn(async move {
            let said = save_release(&app, &project, &repo, &version, &notes, &save, plugin).await;
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Saved(said));
            }
            wake();
        });
    }
}

/// What a draft is of: the commits, the tag before, the format read.
pub fn about(d: &Value) -> String {
    let commits = d["commits"].as_u64().unwrap_or(0);
    let since = match d["lastTag"].as_str() {
        Some(tag) => format!(" since {tag}"),
        None => String::from(", with no tag before"),
    };
    let format = match d["format"].as_str() {
        Some("taskProxy") => "Feature:, Bug: and Doc: lines",
        Some("conventional") => "Conventional Commits",
        _ => "each commit's first line",
    };
    let internal = match d["internal"].as_u64().unwrap_or(0) {
        0 => String::new(),
        n => format!(" {n} change{} only developers see (tests, builds, tidying) left out.", if n == 1 { "" } else { "s" }),
    };
    format!("{commits} commit{}{since}, read as {format}.{internal}", if commits == 1 { "" } else { "s" })
}

async fn command(app: &AppCtx, name: &str, args: Value) -> Result<Value, String> {
    taskproxy::commands::from_window(app, crate::host::WINDOW, name, Args::new(args)?).await
}

/// Saves a release's notes to each place `save` names, in turn, in project `project` only (each part refused once
/// another is open: 2026-12-10, a part saved after another project opened, as the page after a tag's push, went into
/// that project, its root repo taking a changelog and tag); what each said.
async fn save_release(app: &AppCtx, project: &str, repo: &str, version: &str, notes: &str, save: &SaveTo, plugin: Option<(String, String)>) -> Vec<(String, &'static str)> {
    let mut said = Vec::new();
    let elsewhere = |said: &mut Vec<(String, &'static str)>| match crate::page_manage::require_open(app, project) {
        Ok(()) => false,
        Err(err) => {
            said.push((err, "danger"));
            true
        }
    };
    if save.changelog || save.tag {
        if elsewhere(&mut said) {
            return said;
        }
        let ask = json!({ "version": version, "notes": notes, "changelog": save.changelog, "tag": save.tag, "pushTag": save.push_tag });
        match command(app, "release_save", json!({ "repo": repo, "ask": ask })).await {
            Ok(text) => {
                let text = text.as_str().unwrap_or_default().to_string();
                let variant = if text.contains("wasn't pushed") { "warning" } else { "success" };
                said.push((text, variant));
            }
            // (Nothing else is saved when the changelog or tag was refused, such as a tag taken)
            Err(err) => return vec![(err, "danger")],
        }
    }
    if save.page {
        if elsewhere(&mut said) {
            return said;
        }
        match save_page(app, project, version, notes).await {
            Ok(()) => said.push((format!("Saved the page Release {version}, under Releases."), "success")),
            Err(err) => said.push((format!("The page wasn't saved: {err}"), "danger")),
        }
    }
    if save.publish
        && let Some((id, name)) = plugin
    {
        if elsewhere(&mut said) {
            return said;
        }
        let ask = json!({ "tag": version, "name": version, "body": notes, "draft": save.draft, "prerelease": save.prerelease, "target": Value::Null });
        match command(app, "release_publish", json!({ "repo": repo, "plugin": id, "ask": ask })).await {
            Ok(made) => {
                let url = made["url"].as_str().unwrap_or_default();
                let draft = if made["draft"] == true { "a draft release" } else { "the release" };
                said.push((format!("Made {draft} {version} on {name}{}", if url.is_empty() { String::from(".") } else { format!(": {url}") }), "success"));
            }
            Err(err) => said.push((format!("{name} didn't make the release: {err}"), "danger")),
        }
    }
    said
}

/// Makes the page "Release {version}" with the notes, first in a top-level Releases folder (made when missing), in
/// project `project`.
async fn save_page(app: &AppCtx, project: &str, version: &str, notes: &str) -> Result<(), String> {
    use taskproxy::services::page_format::{self, Page};
    use taskproxy::shell_view::NavLink;
    crate::page_manage::require_open(app, project)?;
    let url = format!("/{}", taskproxy::shell_view::new_page_id());
    let title = format!("Release {version}");
    let date = crate::clock::now().format("%Y-%m-%d").to_string();
    let text = page_format::write(&Page { title: title.clone(), subtitle: date, fields: Vec::new(), segments: vec![notes.to_string()] });
    let link = NavLink { name: title, icon: String::from("tag"), url: Some(url.clone()), children: Vec::new() };
    // (Onto the navigation as it is in the save's turn: one made from it as read before the page's save undid a change
    // still on its way)
    let change = Box::new(move |nav: &mut Vec<NavLink>| match nav.iter_mut().find(|l| l.url.is_none() && l.name == "Releases") {
        Some(folder) => folder.children.insert(0, link),
        None => nav.push(NavLink { name: String::from("Releases"), icon: String::from("tag"), url: None, children: vec![link] }),
    });
    crate::page_manage::require_open(app, project)?;
    command(app, "save_page_file", json!({ "filePath": crate::page_manage::page_file(&url), "contents": text, "base": taskproxy::services::whole_files::NO_FILE })).await?;
    crate::page_manage::save_navigation_in(app, project, crate::page_manage::Navigation::Edit(change)).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};
    use std::time::{Duration, Instant};

    fn until(h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool) {
        let started = Instant::now();
        loop {
            crate::ui::settle(h);
            if done(h) {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
            std::thread::sleep(Duration::from_millis(5));
        }
        crate::ui::settle(h);
    }

    /// A release's page is linked onto the navigation as it is in the link's turn, so a change to the navigation sent
    /// before it still on its way is kept (2026-12-10: the navigation was read before the page's save and saved whole
    /// after it, undoing that change).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_release_page_keeps_a_navigation_change_on_its_way() {
        use taskproxy::shell_view::NavLink;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        command(&app, "get_project_data", json!({ "project": { "name": "Repo", "path": root.to_string_lossy().replace('\\', "/") } })).await.unwrap();
        let project = crate::page_manage::open_project_id(&app).unwrap();
        // (The turns held, so the change before waits on its way)
        let (release, held) = tokio::sync::oneshot::channel::<()>();
        let holding = crate::page_manage::in_turn(app.turns(), async move {
            let _ = held.await;
            Ok(())
        });
        let before = Box::new(|nav: &mut Vec<NavLink>| nav.push(NavLink { name: String::from("Before"), icon: String::from("file"), url: Some(String::from("/before")), children: Vec::new() }));
        let before = crate::page_manage::save_navigation_in(&app, &project, crate::page_manage::Navigation::Edit(before));
        let (made_app, made_project) = (app.clone(), project.clone());
        let made = taskproxy::app::spawn(async move { save_page(&made_app, &made_project, "v2.4.0", "- Notes").await });
        // (Its page is written before its link is: the turns let go once it is)
        let pages = root.join(".taskproxy/pages");
        while crate::ui::page_written(&pages).is_none() {
            tokio::task::yield_now().await;
        }
        release.send(()).unwrap();
        holding.await.unwrap();
        before.await.unwrap();
        made.await.unwrap().unwrap();
        let nav = taskproxy::shell_view::open_project(&app).map(|o| o.navigation).unwrap_or_default();
        let names: Vec<&str> = nav.iter().map(|l| l.name.as_str()).collect();
        assert!(names.contains(&"Before") && names.contains(&"Releases"), "{names:?}");
    }

    #[test]
    fn what_a_draft_is_of_is_said_in_a_line() {
        let d = json!({ "commits": 3, "lastTag": "v2.3.0", "format": "conventional", "internal": 1 });
        assert_eq!(about(&d), "3 commits since v2.3.0, read as Conventional Commits. 1 change only developers see (tests, builds, tidying) left out.");
        let d = json!({ "commits": 1, "lastTag": null, "format": "taskProxy", "internal": 0 });
        assert_eq!(about(&d), "1 commit, with no tag before, read as Feature:, Bug: and Doc: lines.");
    }

    /// The tab drafts the notes from the commits since the last tag, and Save Release writes them to CHANGELOG.md,
    /// tags the commit with them, and makes their page under Releases.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_release_is_drafted_from_the_commits_and_saved_to_the_changelog_a_tag_and_a_page() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "1").unwrap();
        crate::repo_setup::TEST.init(&root).unwrap();
        crate::repo_setup::TEST.commit_all(&root, "Feature: The start").unwrap();
        {
            let repository = git2::Repository::open(&root).unwrap();
            let head = repository.head().unwrap().peel_to_commit().unwrap();
            repository.tag_lightweight("v2.3.0", head.as_object(), false).unwrap();
        }
        std::fs::write(root.join("a.txt"), "2").unwrap();
        crate::repo_setup::TEST.commit_all(&root, "Feature: Export to PDF\nBug: Keep the window's size").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        command(&app, "get_project_data", json!({ "project": { "name": "Repo", "path": path } })).await.unwrap();
        let tab = std::rc::Rc::new(std::cell::RefCell::new(Release::default()));
        let (drawn, drawn_app) = (tab.clone(), app.clone());
        let wake: Wake = Arc::new(|| {});
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui, &drawn_app, &wake, ""));
        h.set_size(fabric_ui::vec2(1400.0, 1400.0));
        until(&mut h, "drafted", &|_| !tab.borrow().drafting && !tab.borrow().notes.is_empty());
        assert_eq!(tab.borrow().version, "v2.4.0");
        assert_eq!(tab.borrow().notes, "### New\n\n- Export to PDF\n\n### Fixed\n\n- Keep the window's size");
        h.get_label("1 commit since v2.3.0, read as Feature:, Bug: and Doc: lines.");
        h.click(Role::CheckBox, "A section of CHANGELOG.md, above the releases before");
        h.click(Role::CheckBox, "A page in the project's navigation, under Releases");
        h.click(Role::CheckBox, "The tag v2.4.0 on the commit checked out, the notes its message");
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Save Release");
        until(&mut h, "saved", &|_| !tab.borrow().saving && !tab.borrow().said.is_empty());
        let said = tab.borrow().said.clone();
        assert!(said.iter().all(|(_, v)| *v == "success"), "{said:?}");
        let changelog = std::fs::read_to_string(root.join("CHANGELOG.md")).unwrap();
        assert!(changelog.starts_with("# Changelog\n\n## v2.4.0 - ") && changelog.ends_with("### New\n\n- Export to PDF\n\n### Fixed\n\n- Keep the window's size\n"), "{changelog}");
        let repository = git2::Repository::open(&root).unwrap();
        let tag = repository.find_reference("refs/tags/v2.4.0").unwrap().peel_to_tag().unwrap();
        assert!(tag.message().unwrap().unwrap_or_default().contains("- Export to PDF"));
        let nav = taskproxy::shell_view::open_project(&app).map(|o| o.navigation).unwrap_or_default();
        let releases = nav.iter().find(|l| l.name == "Releases").expect("a Releases folder");
        assert_eq!(releases.children[0].name, "Release v2.4.0");
        let file = crate::page_manage::page_file(releases.children[0].url.as_deref().unwrap());
        let page = std::fs::read_to_string(root.join(file)).unwrap();
        assert!(page.contains("title: \"Release v2.4.0\"") && page.contains("- Keep the window's size"), "{page}");
    }

    /// A release saved after another project was opened saves nothing there: the changelog, tag and page are the
    /// project's it was asked in (2026-12-10: a part saved after another project opened went into that one).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_release_saved_after_another_project_opened_saves_nothing_there() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "1").unwrap();
        crate::repo_setup::TEST.init(&root).unwrap();
        crate::repo_setup::TEST.commit_all(&root, "Feature: The start").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        command(&app, "get_project_data", json!({ "project": { "name": "Other", "path": root.to_string_lossy().replace('\\', "/") } })).await.unwrap();
        let save = SaveTo { changelog: true, page: true, tag: true, ..SaveTo::default() };
        let said = save_release(&app, "the-project-asked-in", "", "v1.0.0", "- Notes", &save, None).await;
        assert_eq!(said, vec![(String::from(crate::page_manage::ANOTHER_OPENED), "danger")]);
        assert!(!root.join("CHANGELOG.md").exists(), "no changelog written in the project open now");
        assert!(git2::Repository::open(&root).unwrap().find_reference("refs/tags/v1.0.0").is_err(), "no tag made there");
        assert!(!taskproxy::shell_view::open_project(&app).map(|o| o.navigation).unwrap_or_default().iter().any(|l| l.name == "Releases"), "no page there");
    }

    /// AI's notes coming after the notes were typed in, or another repo was chosen, are left out and said
    /// (2026-12-10: they replaced what was typed meanwhile, or the other repo's notes).
    #[test]
    fn notes_written_by_ai_never_replace_notes_changed_meanwhile() {
        let mut tab = Release { writing: Some(String::from("release-1")), notes: String::from("Typed meanwhile"), ..Release::default() };
        let written = |repo: &str, before: &str| Incoming::Written { id: String::from("release-1"), repo: repo.to_string(), before: before.to_string(), result: Ok(json!("By AI")) };
        tab.receive("", written("", "As drafted"));
        assert_eq!(tab.notes, "Typed meanwhile");
        assert_eq!(tab.said, vec![(String::from(CHANGED_WHILE_WRITING), "info")]);
        tab.writing = Some(String::from("release-1"));
        tab.receive("other", written("", "Typed meanwhile"));
        assert_eq!(tab.notes, "Typed meanwhile", "another repo's notes kept");
        tab.writing = Some(String::from("release-1"));
        tab.receive("", written("", "Typed meanwhile"));
        assert_eq!(tab.notes, "By AI", "unchanged: replaced");
    }

    /// A release is published through a plugin that makes releases, with the notes as its body, as a draft when
    /// asked.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_release_is_published_through_a_plugin_that_makes_releases() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), "1").unwrap();
        crate::repo_setup::TEST.init(&root).unwrap();
        crate::repo_setup::TEST.commit_all(&root, "fix: handle empty names").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        command(&app, "get_project_data", json!({ "project": { "name": "Repo", "path": path } })).await.unwrap();
        let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
        let heard = asked.clone();
        let manifest = json!({ "id": "hosting", "name": "Hosting", "version": "2.3.0", "apiVersion": 1, "description": "", "category": "source-control", "icon": "github", "permissions": {}, "pages": [], "contributes": ["releases"] });
        taskproxy::shell_view::testing::show_plugins(
            &app,
            vec![manifest],
            |_, _, _| Value::Null,
            move |_, request| {
                heard.lock().unwrap().push(request.clone());
                json!({ "name": request["createRelease"]["name"], "tag": request["createRelease"]["tag"], "url": "https://example.com/releases/1", "draft": request["createRelease"]["draft"] })
            },
            |_| Vec::new(),
            json!([]),
        )
        .unwrap();
        let tab = std::rc::Rc::new(std::cell::RefCell::new(Release::default()));
        let (drawn, drawn_app) = (tab.clone(), app.clone());
        let wake: Wake = Arc::new(|| {});
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui, &drawn_app, &wake, ""));
        h.set_size(fabric_ui::vec2(1400.0, 1400.0));
        until(&mut h, "drafted", &|_| !tab.borrow().drafting && !tab.borrow().notes.is_empty() && !tab.borrow().plugins.is_empty());
        assert_eq!(tab.borrow().version, "0.1.0", "no tag before");
        h.click(Role::CheckBox, "A release on Hosting");
        crate::ui::settle(&mut h);
        h.click(Role::CheckBox, "As a draft, published there once checked");
        crate::ui::settle(&mut h);
        h.click(Role::Button, "Save Release");
        until(&mut h, "published", &|_| !tab.borrow().saving && !tab.borrow().said.is_empty());
        assert_eq!(tab.borrow().said, vec![(String::from("Made a draft release 0.1.0 on Hosting: https://example.com/releases/1"), "success")]);
        let sent = asked.lock().unwrap().clone();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0]["createRelease"]["body"], "### Fixed\n\n- Handle empty names");
        assert_eq!((sent[0]["createRelease"]["tag"].as_str(), sent[0]["createRelease"]["draft"].as_bool(), sent[0]["createRelease"]["repo"].as_str()), (Some("0.1.0"), Some(true), Some("")));
    }
}
