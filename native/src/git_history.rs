//! The Git Controller's History tab (a child of `git.rs`): the commits a pull would bring in and the branch's own
//! history (`git_history`), and the commit chosen shown as the Commit tab shows pending changes: its message, its files
//! (`git_commit_changes`), and the chosen file's two sides (`git_commit_file`). It changes nothing.

use super::{DiffPress, LinedUp, PAD, diff_ui};
use crate::files::preview;
use crate::git_model::{self, Change, ChangeKind, Inclusion, Sides};
use base64::Engine;
use fabric_ui::widgets::{ListOptions, Selection, SplitOptions, SplitPane};
use fabric_ui::{Direction, Rect, Role, Sense, Ui, vec2};
use serde_json::{Value, json};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

type Wake = Arc<dyn Fn() + Send + Sync>;

/// How many commits of the history are read at first, and more each time the list's end is reached.
const PAGE: usize = 200;
/// How long typing in the search pauses before it's searched for.
const FIND_DELAY: Duration = Duration::from_millis(300);
/// The commits' share of the left side's height, and the least they and the files under them take.
const COMMITS_SHARE: f32 = 0.42;
const COMMITS_MIN_H: f32 = 110.0;
const FILES_MIN_H: f32 = 150.0;
/// The most a commit's message takes before it scrolls.
const MESSAGE_MOST_H: f32 = 110.0;

#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    pub id: String,
    pub message: String,
    pub author: String,
    pub time: i64,
    pub merge: bool,
    pub not_pushed: bool,
}

impl Commit {
    fn read(v: &Value) -> Commit {
        let text = |key: &str| v[key].as_str().unwrap_or_default().to_string();
        Commit { id: text("id"), message: text("message"), author: text("author"), time: v["time"].as_i64().unwrap_or(0), merge: v["merge"] == true, not_pushed: v["notPushed"] == true }
    }

    fn summary(&self) -> &str {
        self.message.lines().next().filter(|line| !line.is_empty()).unwrap_or("(No message)")
    }

    fn short(&self) -> &str {
        self.id.get(..8).unwrap_or(&self.id)
    }

    /// Who made it, when and its id.
    fn about(&self) -> String {
        let when = chrono::DateTime::from_timestamp(self.time, 0).map(|t| crate::clock::local(&t).format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
        format!("{} · {when} · {}", self.author, self.short())
    }
}

/// What's shown: a commit, or with `base`, everything between it and that commit.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub commit: String,
    pub base: Option<String>,
}

/// A file a commit changed.
#[derive(Clone, Debug)]
struct Changed {
    change: Change,
    /// What it was called before, when renamed.
    from: Option<String>,
    size: String,
}

impl Changed {
    fn read(v: &Value) -> Changed {
        let path = v["path"].as_str().unwrap_or_default().to_string();
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", &path));
        let kind = match v["kind"].as_str() {
            Some("add") => ChangeKind::Add,
            Some("delete") => ChangeKind::Delete,
            _ => ChangeKind::Modify,
        };
        Changed {
            change: Change { kind, name: name.to_string(), folder: folder.to_string(), path: path.clone(), include: Inclusion::Include },
            from: v["from"].as_str().map(String::from),
            size: git_model::size_text(v["size"].as_u64(), v["savedSize"].as_u64()),
        }
    }
}

/// The chosen file, as read.
enum Read {
    Text(Sides),
    Picture(fabric_ui::images::DecodedImage),
}

/// Each answer is for the ask numbered with it: an answer to an older one is let go.
enum Incoming {
    Listed(u64, Result<Value, String>),
    Changes(u64, Result<Value, String>),
    File(u64, Result<Read, String>),
}

/// What a link in a previewed file asks of the Git Controller.
pub(super) enum Link {
    Web(String),
    File(String),
}

#[derive(Default)]
pub struct History {
    inbox: Arc<Mutex<Vec<Incoming>>>,
    /// What's listed may have changed (fetched, pulled, committed, another branch): read again when next drawn.
    pub stale: bool,
    pub find: String,
    find_changed: Option<Instant>,
    /// The newest ask, and the newest for each of the list, a commit's changes and a file.
    load: u64,
    list_load: u64,
    changes_load: u64,
    file_load: u64,
    loading: bool,
    /// How many commits of the history are asked for.
    take: usize,
    pub listed: Option<Result<(), String>>,
    tracking: bool,
    pub incoming: Vec<Commit>,
    incoming_count: u64,
    /// Every incoming commit together.
    all: Option<Shown>,
    pub commits: Vec<Commit>,
    more: bool,
    /// Incoming (0) or History (1), once chosen; until then, whichever has something new.
    pub side: Option<usize>,
    selection: Selection,
    pub shown: Option<Shown>,
    /// The chosen commit itself, kept so it still reads once a pull or a search takes it from the list.
    commit: Option<Commit>,
    changes: Option<Result<(u64, u64), String>>,
    files: Vec<Changed>,
    pub filter: String,
    file_selection: Selection,
    /// The chosen file, by its place in `files`.
    file: Option<usize>,
    read: Option<Result<Sides, String>>,
    full_file: bool,
    render_preview: bool,
    lined: Option<(bool, Rc<LinedUp>)>,
    previewed: Option<Rc<String>>,
    drawing: Option<preview::Drawing>,
    picture: Option<preview::Preview>,
    /// Pictures no longer shown, their textures freed at the next frame.
    unused: Vec<preview::Preview>,
    press: DiffPress,
    /// A file was chosen since the last frame: where only one pane fits, its changes show.
    show_changes: bool,
}

/// `selection` as it was, unless another row was chosen: the row chosen now.
fn newly(selection: &Selection, was: Option<usize>) -> Option<usize> {
    selection.first().filter(|now| Some(*now) != was)
}

impl History {
    /// Another repo was chosen: read afresh, on the side chosen (Incoming or History).
    pub(super) fn repo_chosen(&mut self) {
        self.let_go_of_file();
        *self = History { side: self.side, unused: std::mem::take(&mut self.unused), ..History::default() };
    }

    fn call<T: Send + 'static>(&self, app: &AppCtx, wake: &Wake, name: &'static str, args: Value, read: impl FnOnce(Value) -> Result<T, String> + Send + 'static, then: impl FnOnce(Result<T, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake) = (app.clone(), self.inbox.clone(), wake.clone());
        taskproxy::app::spawn(async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, name, args).await,
                Err(err) => Err(err),
            };
            // (Lining up a long file or decoding a picture takes a while: off the window's thread, and the runtime's)
            let result = tokio::task::spawn_blocking(move || result.and_then(read)).await.unwrap_or_else(|err| Err(err.to_string()));
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    fn list(&mut self, app: &AppCtx, wake: &Wake, repo: &str) {
        (self.stale, self.loading, self.find_changed) = (false, true, None);
        self.take = self.take.max(PAGE);
        self.load += 1;
        let load = self.load;
        self.list_load = load;
        self.call(app, wake, "git_history", json!({ "repo": repo, "find": self.find, "take": self.take }), Ok, move |r| Incoming::Listed(load, r));
    }

    /// Shows a commit's changes.
    fn show(&mut self, app: &AppCtx, wake: &Wake, repo: &str, shown: Shown, commit: Option<Commit>) {
        self.let_go_of_file();
        (self.commit, self.changes, self.files, self.file) = (commit, None, Vec::new(), None);
        self.file_selection.clear();
        self.load += 1;
        let load = self.load;
        self.call(app, wake, "git_commit_changes", json!({ "repo": repo, "commit": shown.commit, "base": shown.base }), Ok, move |r| Incoming::Changes(load, r));
        self.shown = Some(shown);
        self.changes_load = load;
    }

    fn let_go_of_file(&mut self) {
        (self.read, self.lined, self.previewed) = (None, None, None);
        // (Its texture is freed by the next frame that has a context: `free_unused`)
        self.unused.extend(self.picture.take());
    }

    fn choose_file(&mut self, app: &AppCtx, wake: &Wake, repo: &str, at: usize) {
        let (Some(shown), Some(file)) = (self.shown.clone(), self.files.get(at)) else { return };
        let (kind, path) = (file.change.kind, file.change.path.clone());
        let args = json!({ "repo": repo, "commit": shown.commit, "base": shown.base, "file": path, "from": file.from });
        self.let_go_of_file();
        self.file = Some(at);
        self.load += 1;
        let load = self.load;
        self.file_load = load;
        let read = move |v: Value| {
            if v["binary"] != true {
                return Ok(Read::Text(git_model::sides(kind, v["diff"].as_str().unwrap_or_default(), v["text"].as_str())));
            }
            match v["bytes"].as_str().filter(|_| preview::is_image(&path)).and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok()) {
                Some(bytes) => preview::decode_image(&bytes).map(Read::Picture),
                None => Err(String::from("This file isn't text, so its changes can't be shown here.")),
            }
        };
        self.call(app, wake, "git_commit_file", args, read, move |r| Incoming::File(load, r));
    }

    fn receive(&mut self, app: &AppCtx, wake: &Wake, repo: &str, item: Incoming) {
        match item {
            Incoming::Listed(load, result) => {
                if load != self.list_load {
                    return;
                }
                self.loading = false;
                let listed = match result {
                    Ok(listed) => listed,
                    Err(err) => {
                        self.listed = Some(Err(err));
                        return;
                    }
                };
                self.listed = Some(Ok(()));
                let read = |key: &str| listed[key].as_array().into_iter().flatten().map(Commit::read).collect();
                (self.incoming, self.commits) = (read("incoming"), read("commits"));
                self.incoming_count = listed["incomingCount"].as_u64().unwrap_or(0);
                self.tracking = listed["tracking"] == true;
                self.more = listed["more"] == true;
                self.all = listed["all"]["tip"].as_str().map(|tip| Shown { commit: tip.to_string(), base: listed["all"]["base"].as_str().map(String::from) });
                self.mark_shown();
                if self.shown.is_none() {
                    self.show_row(app, wake, repo, 0);
                }
            }
            Incoming::Changes(load, result) => {
                if load != self.changes_load {
                    return;
                }
                self.changes = Some(result.map(|v| {
                    self.files = v["files"].as_array().into_iter().flatten().map(Changed::read).collect();
                    (v["additions"].as_u64().unwrap_or(0), v["deletions"].as_u64().unwrap_or(0))
                }));
                if let Some(&first) = self.files_shown().first() {
                    self.file_selection.select_only(0);
                    self.choose_file(app, wake, repo, first);
                }
            }
            Incoming::File(load, result) => {
                if load != self.file_load {
                    return;
                }
                self.read = Some(match result {
                    Ok(Read::Text(sides)) => Ok(sides),
                    Ok(Read::Picture(picture)) => {
                        self.picture = Some(preview::Preview::Decoded(picture));
                        Ok(Sides::default())
                    }
                    Err(err) => Err(err),
                });
            }
        }
    }

    /// Incoming or History: as chosen, or Incoming while there's anything incoming.
    fn side_now(&self) -> usize {
        self.side.unwrap_or(usize::from(self.incoming.is_empty()))
    }

    /// The rows of the side shown: every incoming commit together first, when there are several.
    fn rows(&self) -> (Option<&Shown>, &[Commit]) {
        if self.side_now() == 0 { (self.all.as_ref(), &self.incoming) } else { (None, &self.commits) }
    }

    fn row(&self, at: usize) -> Option<(Shown, Option<Commit>)> {
        let (all, commits) = self.rows();
        if let (Some(all), 0) = (all, at) {
            return Some((all.clone(), None));
        }
        let commit = commits.get(at - usize::from(all.is_some()))?;
        Some((Shown { commit: commit.id.clone(), base: None }, Some(commit.clone())))
    }

    /// Marks the row of what's shown, where the list has it now.
    fn mark_shown(&mut self) {
        let (all, commits) = self.rows();
        let first = usize::from(all.is_some());
        let at = self.shown.as_ref().and_then(|shown| if all == Some(shown) { Some(0) } else { commits.iter().position(|c| shown.base.is_none() && c.id == shown.commit).map(|at| at + first) });
        match at {
            Some(at) if self.selection.first() != Some(at) => self.selection.select_only(at),
            Some(_) => {}
            None => self.selection.clear(),
        }
    }

    fn show_row(&mut self, app: &AppCtx, wake: &Wake, repo: &str, at: usize) {
        if let Some((shown, commit)) = self.row(at) {
            self.show(app, wake, repo, shown, commit);
            self.selection.select_only(at);
        }
    }

    /// The files the filter shows, as places in `files`.
    fn files_shown(&self) -> Vec<usize> {
        let filter = self.filter.to_lowercase();
        (0..self.files.len()).filter(|&i| filter.is_empty() || self.files[i].change.path.to_lowercase().contains(&filter)).collect()
    }

    /// The tab, filling the room under the tabs. `remote` is the repo's remote status.
    pub(super) fn ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Wake, repo: &str, remote: &Value, sites: &mut crate::site_view::Sites) -> Option<Link> {
        for picture in std::mem::take(&mut self.unused) {
            if let preview::Preview::Shown { texture, .. } = picture {
                ui.ctx().free_image(texture);
            }
        }
        for item in self.inbox.lock().map(|mut inbox| std::mem::take(&mut *inbox)).unwrap_or_default() {
            self.receive(app, wake, repo, item);
        }
        if let Some(at) = self.find_changed {
            match FIND_DELAY.checked_sub(at.elapsed()) {
                Some(left) if !left.is_zero() => ui.ctx().request_repaint_after(left.as_secs_f64()),
                _ => self.stale = true,
            }
        }
        if self.stale || (self.listed.is_none() && !self.loading) {
            self.list(app, wake, repo);
        }
        let area = Rect::from_min_max(ui.cursor(), ui.max_rect().max);
        ui.reserve(area);
        let mut both = ui.child_ui(area, Direction::Vertical);
        let narrow = area.width() < super::LIST_MIN + PAD + super::DIFF_MIN;
        if std::mem::take(&mut self.show_changes) && narrow {
            both.show_split_pane("history-split", SplitPane::Second);
        }
        let options = SplitOptions::horizontal("The commits and the file's changes", ((area.width() - PAD) * super::LIST_SHARE).max(super::LIST_MIN)).min(super::LIST_MIN, super::DIFF_MIN).alone_first(SplitPane::First);
        let history = std::cell::RefCell::new(self);
        both.split_collapsing(
            "history-split",
            options,
            ("Commits", "Changes"),
            narrow,
            |ui| {
                let h = ui.max_rect().height();
                let options = SplitOptions::vertical("The commits and the chosen one's files", h * COMMITS_SHARE).min(COMMITS_MIN_H, FILES_MIN_H);
                ui.split("history-side", options, |ui| history.borrow_mut().commits_ui(ui, app, wake, repo, remote), |ui| history.borrow_mut().files_ui(ui, app, wake, repo));
            },
            |ui| history.borrow_mut().file_ui(ui, repo, sites),
        )
        .second
        .flatten()
    }

    fn commits_ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Wake, repo: &str, remote: &Value) {
        let mut side = self.side_now();
        let incoming = if self.incoming_count > 0 { format!("Incoming ({})", self.incoming_count) } else { String::from("Incoming") };
        ui.horizontal_wrapped(|ui| {
            if ui.segmented(&mut side, &[&incoming, "History"]).changed() {
                self.side = Some(side);
                self.show_row(app, wake, repo, 0);
                self.mark_shown();
            }
            if ui.text_edit(&mut self.find, "Find commits").changed() {
                self.find_changed = Some(Instant::now());
                ui.ctx().request_repaint_after(FIND_DELAY.as_secs_f64());
            }
        });
        match &self.listed {
            None => {
                ui.weak("Reading…");
                return;
            }
            Some(Err(err)) => {
                crate::widgets::alert(ui, &err.clone(), "danger", false);
                return;
            }
            Some(Ok(())) => {}
        }
        let (all, commits) = self.rows();
        let (together, total) = (usize::from(all.is_some()), commits.len() + usize::from(all.is_some()));
        if total == 0 {
            let (branch, tracking) = (remote["branch"].as_str().unwrap_or("This branch"), remote["upstreamName"].as_str().filter(|name| !name.is_empty()).unwrap_or("its tracking branch"));
            let why = match (side, self.find.trim().is_empty()) {
                (_, false) => format!("No commit's message, author or id has \"{}\" in it.", self.find.trim()),
                (0, _) if !self.tracking => format!("{branch} has no tracking branch, so nothing comes in to it."),
                (0, _) => format!("Nothing to pull: {branch} has every commit {tracking} had when last fetched."),
                _ => String::from("No commits yet."),
            };
            ui.wrapped_label(&why);
            return;
        }
        let was = self.selection.first();
        let t = ui.theme().clone();
        let row_h = t.text_size * 1.35 + t.small_text_size * 1.35 + 8.0;
        let options = ListOptions::new(if side == 0 { "Incoming commits" } else { "Commits" }, total).row_height(row_h);
        let count = self.incoming_count;
        let mut selection = std::mem::take(&mut self.selection);
        let (all, commits) = self.rows();
        let list = ui.virtual_list(("commits", side), options, &mut selection, |ui, row| {
            let commit = (all.is_none() || row.index > 0).then(|| &commits[row.index - together]);
            let (title, about) = match commit {
                Some(c) => (c.summary().to_string(), c.about()),
                None => (String::from("All incoming changes"), format!("{count} commits together, as a pull would bring them in")),
            };
            let rect = row.rect;
            let (left, right) = (rect.min.x + 8.0, rect.max.x - 8.0);
            let (g, cut) = ui.layout_text_fitted(&title, t.text_size, (right - left).max(1.0));
            let top = vec2(left, rect.min.y + 3.0);
            // (Bold, as the files' names are)
            ui.paint_galley(top, &g, t.strong_text);
            ui.paint_galley(top + vec2(0.6, 0.0), &g, t.strong_text);
            let y = top.y + g.size.y + 1.0;
            let mut end = right;
            let badges = commit.map(|c| [(c.not_pushed, "Not pushed", "warning"), (c.merge, "Merge", "info")]).unwrap_or_default();
            for (_, text, theme) in badges.into_iter().filter(|(on, ..)| *on) {
                let (bg, ink) = crate::widgets::filled(ui, theme).unwrap_or((t.accent, fabric_ui::Color::WHITE));
                let g = ui.layout_text(text, t.small_text_size, None);
                let badge = Rect::from_min_size(vec2(end - g.size.x - 8.0, y), vec2(g.size.x + 8.0, g.size.y));
                ui.paint_rect(badge, bg, t.radius);
                ui.paint_galley(badge.min + vec2(4.0, 0.0), &g, ink);
                end = badge.min.x - 4.0;
            }
            let (g, _) = ui.layout_text_fitted(&about, t.small_text_size, (end - left).max(1.0));
            ui.paint_galley(vec2(left, y), &g, t.weak_text);
            let r = ui.interact(rect, ui.make_id(("commit", row.index)), Sense::HOVER);
            let said: String = badges.iter().filter(|(on, ..)| *on).map(|(_, text, _)| format!(", {text}")).collect();
            ui.access(&r, Role::Label, &format!("{title}, {about}{said}"));
            if cut {
                ui.tooltip(&r, &title);
            }
        });
        self.selection = selection;
        if let Some(at) = newly(&self.selection, was) {
            self.show_row(app, wake, repo, at);
        }
        // The list's end in sight: more of the history is read
        if side == 1 && self.more && !self.loading && list.visible.end >= total {
            self.take = self.commits.len() + PAGE;
            self.stale = true;
            ui.request_repaint();
        }
    }

    /// The commit's message and who made it, then the files it changed.
    fn files_ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Wake, repo: &str) {
        if self.shown.is_none() {
            return;
        }
        if let Some(commit) = &self.commit {
            let (message, about) = (commit.message.clone(), format!("{} · {}", commit.about(), commit.id));
            ui.push_id(&commit.id, |ui| {
                ui.scroll_area("commit-message", MESSAGE_MOST_H, |ui| {
                    ui.wrapped_label(if message.is_empty() { "(No message)" } else { &message });
                    crate::widgets::small(ui, |ui| ui.wrapped_label(&about));
                });
            });
        } else {
            ui.wrapped_label(&format!("All {} incoming commits together", self.incoming_count));
        }
        let (added, removed) = match &self.changes {
            None => {
                ui.weak("Reading…");
                return;
            }
            Some(Err(err)) => {
                crate::widgets::alert(ui, &err.clone(), "danger", false);
                return;
            }
            Some(Ok(counts)) => *counts,
        };
        if self.files.is_empty() {
            ui.weak("No files changed.");
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let files = self.files.len();
            ui.label(&format!("{files} file{}", if files == 1 { "" } else { "s" }));
            crate::widgets::badge(ui, &format!("+{added}"), "success");
            crate::widgets::badge(ui, &format!("-{removed}"), "danger");
            if ui.text_edit(&mut self.filter, "Filter files").changed() {
                // (The chosen file stays chosen, where the filter still shows it)
                let at = self.files_shown().iter().position(|i| Some(*i) == self.file);
                self.file_selection.clear();
                if let Some(at) = at {
                    self.file_selection.select_only(at);
                }
            }
        });
        let shown = self.files_shown();
        let was = self.file_selection.first();
        let files = &self.files;
        let options = ListOptions::new("Files changed", shown.len()).row_height(ui.theme().row_height + 2.0);
        let list = ui.virtual_list("commit-files", options, &mut self.file_selection, |ui, row| {
            let file = &files[shown[row.index]];
            super::changed_file_ui(ui, row.rect, &file.change, &file.size);
            let r = ui.interact(row.rect, ui.make_id(("commit-file", row.index)), Sense::HOVER);
            ui.access(&r, Role::Label, format!("{} {} {}", file.change.kind.label(), file.change.name, file.change.folder).trim());
            ui.tooltip(&r, &file.from.as_ref().map_or_else(|| file.change.path.clone(), |from| format!("{from} renamed to {}", file.change.path)));
        });
        if let Some(at) = newly(&self.file_selection, was) {
            self.choose_file(app, wake, repo, shown[at]);
        }
        if list.clicked.is_some() {
            self.show_changes = true;
            ui.request_repaint();
        }
    }

    /// The chosen file as the commit left it, beside how it was.
    fn file_ui(&mut self, ui: &mut Ui, repo: &str, sites: &mut crate::site_view::Sites) -> Option<Link> {
        let Some(file) = self.file.and_then(|at| self.files.get(at)).cloned() else {
            ui.weak("Choose a commit's file to see its changes.");
            return None;
        };
        let path = &file.change.path;
        let drawn = preview::drawn_kind(path);
        let ready = matches!(self.read, Some(Ok(_))) && self.picture.is_none();
        ui.horizontal_wrapped(|ui| {
            ui.heading(path);
            if ready && drawn.is_some() {
                let mut at = usize::from(self.render_preview);
                if ui.segmented(&mut at, &["Raw", "Preview"]).changed() {
                    self.render_preview = at == 1;
                }
            }
            if ready && !(drawn.is_some() && self.render_preview) {
                ui.checkbox(&mut self.full_file, "Show Full File");
            }
        });
        if let Some(from) = &file.from {
            ui.weak(&format!("Renamed from {from}"));
        }
        if self.picture.is_some() {
            preview::image_ui(ui, &mut self.picture, &file.change.name);
            return None;
        }
        let sides = match &self.read {
            None => {
                ui.weak("Reading…");
                return None;
            }
            Some(Err(err)) => {
                ui.wrapped_label(&err.clone());
                return None;
            }
            Some(Ok(sides)) => sides,
        };
        if let Some(kind) = drawn.filter(|_| self.render_preview) {
            let lines = if file.change.kind == ChangeKind::Delete { &sides.old } else { &sides.new };
            let text = self.previewed.get_or_insert_with(|| Rc::new(lines.iter().map(|(_, line)| line.as_str()).collect::<Vec<_>>().join("\n"))).clone();
            let full = if repo.is_empty() { path.clone() } else { format!("{repo}/{path}") };
            let key = format!("git-history:{}:{full}", self.shown.as_ref().map_or("", |s| s.commit.as_str()));
            let clicked = if kind == preview::Drawn::Markdown {
                crate::files::markdown::preview_ui(ui, &key, &full, &text)
            } else {
                preview::draw_text(ui, sites, &key, &full, kind, &text, &mut self.drawing)
            };
            return clicked.and_then(|url| preview::link_target(&full, &url)).map(|target| match target {
                Ok(url) => Link::Web(url),
                Err(file) => Link::File(file),
            });
        }
        let full_file = self.full_file;
        if self.lined.as_ref().is_none_or(|(full, _)| *full != full_file) {
            let pairs = git_model::aligned(sides);
            let rows = git_model::shown_rows(&pairs, full_file, 3);
            self.lined = Some((full_file, Rc::new(LinedUp::new(pairs, rows))));
        }
        if let Some((_, lined)) = self.lined.clone() {
            if lined.pairs.is_empty() || !(full_file || lined.pairs.iter().any(|p| p.changed)) {
                ui.weak("No lines changed.");
                return None;
            }
            // (Scrolled apart for each file of each commit)
            let id = (self.shown.as_ref().map(|s| (s.commit.clone(), s.base.clone())), path.clone());
            ui.push_id(id, |ui| diff_ui(ui, &lined, None, &mut self.press));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::Tab;
    use super::super::tests::{project, screen, until};
    use super::*;
    use crate::repo_setup::TEST;
    use fabric_ui::Harness;

    /// The project's repo with a remote that has gone on two commits, not fetched.
    fn behind(dir: &std::path::Path) {
        let (work, remote, other) = (dir.join("repo"), dir.join("remote.git"), dir.join("other"));
        TEST.init_bare(&remote).unwrap();
        TEST.add_remote(&work, "origin", &remote.to_string_lossy()).unwrap();
        let branch = crate::repo_setup::current_branch(&work).unwrap();
        TEST.push(&work, &[&branch], true).unwrap();
        TEST.clone(&remote.to_string_lossy(), &other, Some(&branch)).unwrap();
        std::fs::write(other.join("a.txt"), "one\ntwo\nTHREE\n").unwrap();
        TEST.commit_all(&other, "Shout three\n\nIt was too quiet.").unwrap();
        std::fs::write(other.join("b.txt"), "theirs\n").unwrap();
        std::fs::write(other.join("c.txt"), "also theirs\n").unwrap();
        TEST.commit_all(&other, "Add b and c").unwrap();
        TEST.push(&other, &[&branch], false).unwrap();
    }

    fn click(harness: &mut Harness<'_>, part: &str) {
        let at = harness.all(Role::ListBoxOption).into_iter().chain(harness.all(Role::Label)).find(|n| n.label.contains(part)).unwrap_or_else(|| panic!("no {part}: {}", harness.tree().dump())).rect.center();
        harness.click_at(at).steps(2);
    }

    fn sides(history: &History) -> Option<&Sides> {
        history.read.as_ref().and_then(|r| r.as_ref().ok())
    }

    /// Incoming commits and what each changes are seen without pulling, and stay as chosen once pulled.
    #[tokio::test(flavor = "multi_thread")]
    async fn incoming_commits_show_what_they_change_before_a_pull() {
        let (app, dir) = project().await;
        behind(dir.path());
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.remote.as_ref().is_some_and(|r| r.as_ref().is_ok_and(|r| r["behind"] == 2))).await;
        harness.click(Role::Tab, "History (2 incoming)");
        // All of it together first
        until(&git, &mut harness, |g| g.history.commits.len() == 1 && sides(&g.history).is_some()).await;
        assert_eq!(git.borrow().history.files.iter().map(|f| f.change.path.as_str()).collect::<Vec<_>>(), ["a.txt", "b.txt", "c.txt"]);
        click(&mut harness, "Shout three");
        until(&git, &mut harness, |g| g.history.files.len() == 1 && sides(&g.history).is_some()).await;
        assert!(harness.tree().dump().contains("It was too quiet."), "the whole message: {}", harness.tree().dump());
        let read = sides(&git.borrow().history).unwrap().clone();
        let text = |side: &[(usize, String)]| side.iter().map(|(_, l)| l.clone()).filter(|l| !l.is_empty()).collect::<Vec<_>>();
        // (As the commits have it, not as it's changed here)
        assert_eq!((text(&read.old), text(&read.new)), (vec!["one".into(), "two".into(), "three".into()], vec!["one".into(), "two".into(), "THREE".into()]));
        assert!(harness.tree().dump().contains("THREE"), "{}", harness.tree().dump());
        click(&mut harness, "Add b and c");
        until(&git, &mut harness, |g| g.history.files.len() == 2 && sides(&g.history).is_some()).await;
        click(&mut harness, "c.txt");
        until(&git, &mut harness, |g| g.history.file == Some(1) && sides(&g.history).is_some()).await;
        assert_eq!(text(&sides(&git.borrow().history).unwrap().new), ["also theirs"]);
        // Pulled: nothing incoming, and the commit read is still the one shown, in the history
        let shown = git.borrow().history.shown.clone();
        std::fs::write(dir.path().join("repo/a.txt"), "one\ntwo\nthree\n").unwrap();
        harness.click(Role::Button, "Pull");
        until(&git, &mut harness, |g| g.history.incoming.is_empty() && g.history.commits.len() == 3).await;
        let git = git.borrow();
        assert_eq!((&git.history.shown, git.history.selection.first(), git.history.file), (&shown, Some(0), Some(1)));
        assert_eq!(git.tab, Tab::History);
    }

    /// With nothing incoming the branch's history shows, found in by its messages.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_history_shows_with_nothing_incoming() {
        let (app, dir) = project().await;
        TEST.commit_all(&dir.path().join("repo"), "Second").unwrap();
        let (git, mut harness) = screen(&app);
        until(&git, &mut harness, |g| g.remote.is_some()).await;
        harness.click(Role::Tab, "History");
        until(&git, &mut harness, |g| g.history.commits.len() == 2 && sides(&g.history).is_some()).await;
        assert_eq!(git.borrow().history.shown.as_ref().map(|s| s.commit.clone()), Some(git.borrow().history.commits[0].id.clone()), "the newest");
        git.borrow_mut().history.find = String::from("first");
        git.borrow_mut().history.stale = true;
        until(&git, &mut harness, |g| g.history.commits.len() == 1).await;
        click(&mut harness, "First");
        until(&git, &mut harness, |g| g.history.files.len() == 1 && sides(&g.history).is_some_and(|s| s.old.is_empty())).await;
        harness.click_label("Incoming").steps(2);
        git.borrow_mut().history.find.clear();
        harness.step();
        assert!(harness.tree().dump().contains("has no tracking branch"), "{}", harness.tree().dump());
    }

    /// In a phone's width the commits show, then a file's changes once it's chosen.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_phones_width_shows_the_commits_or_a_files_changes() {
        let (app, _dir) = project().await;
        let (git, mut harness) = screen(&app);
        harness.set_size(vec2(376.0, 900.0));
        git.borrow_mut().tab = Tab::History;
        until(&git, &mut harness, |g| g.remote.is_some() && sides(&g.history).is_some()).await;
        let full_file = |h: &Harness<'_>| h.query(Role::CheckBox, "Show Full File").is_some();
        assert!(!full_file(&harness), "the commits first: {}", harness.tree().dump());
        click(&mut harness, "a.txt");
        assert!(full_file(&harness), "the changes: {}", harness.tree().dump());
        harness.click(Role::Button, "Commits").steps(2);
        assert!(!full_file(&harness));
    }
}
