//! The Git Controller's other tabs and Commit's helpers, as the web one has them: Branches (switch, new from any,
//! merge into the current one, delete, asking again to delete one unmerged), Ignore (each `.gitignore` edited,
//! new ones made, and a path checked), Auth (the token and its server, by project or for every project), Review
//! (the AI's review of what's changed, kept by repo in `_aiReviews`), Run Before Commit (a project script run before
//! the commit, with its parameters' values kept in `_gitBeforeCommit`), and Write with AI for the message.

use super::{Confirm, Git, Incoming as Outer, PAD, Reload, Tab};
use crate::git_model::{self, Inclusion, ParamKind, ScriptParam};
use fabric_ui::{Direction, Rect, Response, Ui, Variant, vec2};
use serde_json::{Map, Value, json};

pub(crate) enum Incoming {
    Branches {
        repo: String,
        result: Result<Value, String>,
    },
    /// A branch couldn't be deleted: its repo, its name and why (an unmerged one is asked about again).
    NotDeleted {
        repo: String,
        branch: String,
        err: String,
    },
    /// A .gitignore was saved, or wasn't: its repo and file, the text sent, and the text saved before it.
    IgnoreSaved {
        repo: String,
        file: String,
        text: String,
        before: Option<String>,
        result: Result<String, String>,
    },
    Ignores {
        repo: String,
        result: Result<Value, String>,
    },
    IgnoreText {
        repo: String,
        file: String,
        result: Result<Value, String>,
    },
    Checked {
        path: String,
        result: Result<Value, String>,
    },
    Scripts(Result<Value, String>),
    Script {
        path: String,
        result: Result<Value, String>,
    },
    Draft {
        path: String,
        repo: String,
        before: String,
        result: Result<Value, String>,
    },
    Review {
        path: String,
        repo: String,
        /// What was asked: the whole project or the changes, and what to look for.
        scope: &'static str,
        focus: String,
        result: Result<Value, String>,
    },
    Models(Vec<crate::ai::AiModel>),
    /// The other projects with a Git token of their own, asked for open project `.0`.
    ProjectTokens(String, Result<Value, String>),
    /// Project `.0`'s token was given to the open one.
    TokenUsed(String, Result<Value, String>),
    /// What saving a review as a page did.
    ReviewSaved(String, Variant),
    /// What a tab's action did, said beside its buttons (as the web tabs' own alerts), then what to read again.
    Said {
        tab: Tab,
        result: Result<String, String>,
        reload: Reload,
    },
}

#[derive(Default)]
pub(crate) struct State {
    pub branches: Option<Result<Value, String>>,
    /// The Branches table's sort, as its headers were clicked.
    pub branch_sort: Option<fabric_ui::widgets::TableSort>,
    pub ignores: Vec<String>,
    pub ignore_file: Option<String>,
    pub ignore_text: String,
    pub ignore_saved: Option<String>,
    pub new_ignore_folder: Option<String>,
    pub check_path: String,
    /// The pickers choosing a new .gitignore's folder and a path to check, from the repo's folders.
    ignore_picker: Option<crate::pickers::PathPicker>,
    check_picker: Option<crate::pickers::PathPicker>,
    pub checked: Option<String>,
    pub token: String,
    pub token_host: String,
    pub token_global: bool,
    /// The other projects with a token of their own, by the open project they were asked for, and the one chosen.
    project_tokens: crate::pickers::Ask,
    project_token: usize,
    /// The project's scripts, to run before a commit.
    pub scripts: Vec<String>,
    /// The script chosen for this repo, its text read and its parameters.
    pub script: Option<(String, Option<Vec<ScriptParam>>)>,
    /// The commit messages AI is writing, and the reviews it's writing, by project path and repo (`busy_key`): each
    /// project's own, so one started in another project doesn't stop one here.
    pub writing: std::collections::HashSet<String>,
    /// A review is being saved as a page (a second click would write a second page).
    pub saving_review: bool,
    pub review_scope_project: bool,
    pub review_focus: String,
    pub reviewing: std::collections::HashSet<String>,
    /// The AI providers' models, once read, and the one chosen for each integration.
    pub models: Option<Vec<crate::ai::AiModel>>,
    models_asked: bool,
    pub chosen: std::collections::BTreeMap<String, (String, String)>,
    /// Instructions for AI, for the commit message's row and the review's.
    pub instructions: crate::ai_instructions::Instructions,
    /// What a tab's action last did, shown in that tab by its buttons until closed or said again.
    pub said: Option<(Tab, String, Variant)>,
}

/// A path of the project's (from its folder) as its repo `repo` names it ("" the project's own folder): None when it's
/// outside the repo.
pub fn in_repo(repo: &str, path: &str) -> Option<String> {
    let repo = repo.trim_matches('/');
    if repo.is_empty() {
        return Some(path.to_string());
    }
    if path == repo {
        return Some(String::new());
    }
    path.strip_prefix(&format!("{repo}/")).map(String::from)
}

/// A token shown hidden: its first and last three characters.
pub fn masked(token: &str) -> String {
    taskproxy::services::secrets::secret_hint(token).unwrap_or_else(|| "*".repeat(token.chars().count()))
}

/// A server's name as tokens are kept by (`patHost`): lower case, with no scheme, path or trailing dot.
pub fn pat_host(text: &str) -> String {
    let text = text.trim().to_lowercase();
    let text = text
        .split_once("://")
        .map_or(text.as_str(), |(_, rest)| rest);
    text.split('/')
        .next()
        .unwrap_or_default()
        .trim_end_matches('.')
        .to_string()
}

/// Whether a branch the Branches tab lists is a remote's (`origin/main`), which Delete removes from the remote for
/// everyone: as the services say, else by the name, a remote's being `origin/…`.
pub fn is_remote(branch: &Value, name: &str) -> bool {
    branch["isRemote"].as_bool().unwrap_or_else(|| name.starts_with("origin/"))
}

/// What checking whether a path is ignored says.
pub fn checked_text(path: &str, answer: &Value) -> String {
    let (ignored, tracked) = (
        answer["ignored"].as_bool().unwrap_or(false),
        answer["tracked"].as_bool().unwrap_or(false),
    );
    match (ignored, tracked) {
        (true, true) => {
            format!("{path} matches a pattern, but git already tracks it, so it stays in the repo.")
        }
        (true, false) => format!("{path} is ignored: git will not add it."),
        (false, true) => format!("{path} is not ignored, and git tracks it."),
        (false, false) => format!("{path} is not ignored."),
    }
}

impl Git {
    /// What the tabs load when a repo is chosen.
    pub(super) fn tabs_repo_chosen(&mut self) {
        // (What was said of another repo's tab goes with it)
        self.tabs.said = None;
        self.tabs.branches = None;
        self.tabs.ignore_file = None;
        self.tabs.ignore_saved = None;
        // (This repo's Run Before Commit at once: until the scripts were listed, a commit here ran the last repo's)
        let chosen = self.data("_gitBeforeCommit")["scripts"][self.repo.clone().unwrap_or_default().as_str()].as_str().map(String::from);
        self.choose_script(chosen);
        self.tabs_read();
        self.load_token();
    }

    /// Reads what the tabs show of the repo.
    pub(super) fn tabs_read(&mut self) {
        self.load_branches();
        self.load_ignores();
        self.load_scripts();
    }

    /// The tabs' part of Refresh: what was said goes, and the AI models are read again.
    pub(super) fn tabs_refresh(&mut self) {
        self.tabs.said = None;
        (self.tabs.models, self.tabs.models_asked) = (None, false);
        // (A token being typed stays)
        if self.tabs.token.is_empty() {
            self.load_token();
        }
    }

    /// What a tab loads when it's opened.
    pub(super) fn tab_opened(&mut self) {
        match self.tab {
            Tab::Ignore => self.load_ignores(),
            // (What's incoming is as new as the last fetch)
            Tab::History => self.fetch_quietly(),
            _ => {}
        }
    }

    /// The tabs shown: Review only while its AI integration is on.
    pub(super) fn tabs_shown(&self) -> Vec<Tab> {
        let review = crate::ai::is_on(&self.app, "review");
        [
            Tab::Commit,
            Tab::History,
            Tab::Review,
            Tab::Secrets,
            Tab::Branches,
            Tab::Release,
            Tab::Ignore,
            Tab::Auth,
            Tab::Queue,
            Tab::Maintenance,
        ]
        .into_iter()
        .filter(|tab| *tab != Tab::Review || review)
        .collect()
    }

    pub(super) fn load_branches(&mut self) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let r = repo.clone();
        self.call("get_git_branches", json!({ "repo": repo }), move |result| {
            Outer::Tab(Incoming::Branches { repo: r, result })
        });
        // (As the web one: with the branches, the plugins' cards about the current one)
        self.load_cards();
    }

    fn load_ignores(&mut self) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let r = repo.clone();
        self.call(
            "git_list_gitignores",
            json!({ "repo": repo }),
            move |result| Outer::Tab(Incoming::Ignores { repo: r, result }),
        );
    }

    fn read_ignore(&mut self, file: &str) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        self.tabs.ignore_file = Some(file.to_string());
        self.tabs.ignore_saved = None;
        let (r, f) = (repo.clone(), file.to_string());
        self.call(
            "git_read_gitignore",
            json!({ "repo": repo, "file": file }),
            move |result| {
                Outer::Tab(Incoming::IgnoreText {
                    repo: r,
                    file: f,
                    result,
                })
            },
        );
    }

    fn load_scripts(&mut self) {
        self.call("get_scripts", json!({}), |result| {
            Outer::Tab(Incoming::Scripts(result))
        });
    }

    /// The token shown: the project's, or else the global one, with its server and scope.
    fn load_token(&mut self) {
        let project = (self.data("git_pat"), self.data("git_pat_host"));
        let (token, host, global) = if project.0.as_str().is_some_and(|t| !t.is_empty()) {
            (project.0, project.1, false)
        } else {
            let app = |key| taskproxy::shell_view::app_value(&self.app, key);
            (app("git_pat"), app("git_pat_host"), true)
        };
        self.tabs.token.clear();
        self.tabs.token_host = host.as_str().unwrap_or_default().to_string();
        self.tabs.token_global = global && token.as_str().is_some_and(|t| !t.is_empty());
        self.tabs.checked = None;
    }

    pub(super) fn receive_tab(&mut self, item: Incoming) {
        match item {
            Incoming::Branches { repo, result } => {
                if Some(&repo) == self.repo.as_ref() {
                    self.tabs.branches = Some(result);
                }
            }
            Incoming::NotDeleted { repo, branch, err } => {
                // (Asked to delete it anyway only in its own repo: another chosen meanwhile, Delete Anyway would have
                // deleted a branch of that name there, unmerged, unasked; 2026-12-10)
                if err.contains("isn't merged") && Some(&repo) == self.repo.as_ref() {
                    self.confirm = Some(Confirm::DeleteUnmerged(branch, err));
                } else {
                    self.note = Some((err, Variant::Error));
                }
                self.load_branches();
            }
            Incoming::Ignores { repo, result } => {
                if Some(&repo) != self.repo.as_ref() {
                    return;
                }
                match result {
                    Ok(list) => {
                        self.tabs.ignores = list
                            .as_array()
                            .into_iter()
                            .flatten()
                            .filter_map(|f| f.as_str().map(String::from))
                            .collect();
                        if self.tabs.ignore_file.is_none() {
                            let first = self
                                .tabs
                                .ignores
                                .iter()
                                .find(|f| *f == ".gitignore")
                                .or(self.tabs.ignores.first())
                                .cloned();
                            let file = first.unwrap_or_else(|| String::from(".gitignore"));
                            self.read_ignore(&file);
                        }
                    }
                    Err(err) => self.say(Tab::Ignore, err, Variant::Error),
                }
            }
            Incoming::IgnoreText { repo, file, result } => {
                if Some(&repo) == self.repo.as_ref()
                    && self.tabs.ignore_file.as_deref() == Some(file.as_str())
                {
                    match result.map(|t| t.as_str().map(String::from)) {
                        Ok(Some(text)) => {
                            self.tabs.ignore_text = text.clone();
                            self.tabs.ignore_saved = Some(text);
                        }
                        // (Unread, it isn't shown as empty: saving then would write over what it holds)
                        failed => {
                            self.tabs.ignore_text.clear();
                            self.tabs.ignore_saved = None;
                            let why = failed.err().unwrap_or_else(|| format!("{file} couldn't be read."));
                            self.say(Tab::Ignore, why, Variant::Error);
                        }
                    }
                }
            }
            Incoming::IgnoreSaved { repo, file, text, before, result } => {
                // (Not saved: it's shown unsaved again, so its changes aren't taken as kept; 2026-12-10: it showed as
                // saved whatever the save said)
                if result.is_err()
                    && Some(&repo) == self.repo.as_ref()
                    && self.tabs.ignore_file.as_deref() == Some(file.as_str())
                    && self.tabs.ignore_saved.as_deref() == Some(text.as_str())
                {
                    self.tabs.ignore_saved = before;
                }
                self.receive_tab(Incoming::Said { tab: Tab::Ignore, result, reload: Reload::Changes });
            }
            Incoming::Checked { path, result } => {
                self.tabs.checked = Some(match result {
                    Ok(answer) => checked_text(&path, &answer),
                    Err(err) => err,
                });
            }
            Incoming::Scripts(result) => {
                let mut scripts: Vec<String> = result
                    .unwrap_or(Value::Null)
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|s| s.as_str().map(|s| s.replace('\\', "/")))
                    .filter(|s| !s.contains("taskproxy_tmp_"))
                    .collect();
                scripts.sort();
                self.tabs.scripts = scripts;
                let chosen = self.data("_gitBeforeCommit")["scripts"]
                    [self.repo.clone().unwrap_or_default().as_str()]
                .as_str()
                .map(String::from);
                self.choose_script(chosen);
            }
            Incoming::Script { path, result } => {
                if let Some((chosen, params)) = &mut self.tabs.script
                    && *chosen == path
                {
                    *params = Some(match result {
                        Ok(text) => git_model::script_params(text.as_str().unwrap_or_default()),
                        Err(_) => Vec::new(),
                    });
                }
            }
            Incoming::Draft {
                path,
                repo,
                before,
                result,
            } => {
                self.tabs.writing.remove(&busy_key(&path, &repo));
                match result {
                    // Into the repo it was written for, whichever is shown now, or kept until its project opens
                    Ok(draft) => {
                        let draft = draft.as_str().unwrap_or_default().trim().to_string();
                        let open = taskproxy::shell_view::open_project(&self.app).map(|p| p.path.replace('\\', "/"));
                        if open.as_deref() != Some(path.as_str()) {
                            super::defer_draft(&self.app, &path, &repo, &draft, &before);
                            self.note = Some((
                                format!("AI wrote the commit message for {repo} after its project was closed. It's put in when that project opens again."),
                                Variant::Info,
                            ));
                        } else if self.repo.as_ref() == Some(&repo) {
                            if self.message == before {
                                self.message = draft;
                                self.keep_message_now();
                            } else {
                                self.note = Some((String::from(super::CHANGED_WHILE_WRITING), Variant::Info));
                            }
                        } else {
                            let mut messages = self.data("_gitCommitMessages").as_object().cloned().unwrap_or_default();
                            match git_model::place_draft(&mut messages, &repo, &before, &draft) {
                                true => self.set_data(json!({ "_gitCommitMessages": messages })),
                                false => self.note = Some((String::from(super::CHANGED_WHILE_WRITING), Variant::Info)),
                            }
                        }
                    }
                    Err(err) if err == "Cancelled." => {}
                    Err(err) => self.note = Some((err, Variant::Error)),
                }
            }
            Incoming::Models(models) => self.tabs.models = Some(models),
            Incoming::ReviewSaved(text, variant) => {
                self.tabs.saving_review = false;
                self.say(Tab::Review, text, variant);
            }
            Incoming::ProjectTokens(project, result) => self.tabs.project_tokens.answer(project, result),
            Incoming::TokenUsed(name, result) => match result {
                Ok(_) => {
                    self.load_token();
                    self.note = None;
                    self.say(Tab::Auth, format!("This project now uses {name}'s Git token, saved at Project Level."), Variant::Success);
                }
                Err(err) => self.say(Tab::Auth, err, Variant::Error),
            },
            Incoming::Said { tab, result, reload } => {
                match result {
                    Ok(text) if text.is_empty() => {}
                    Ok(text) => self.say(tab, text, Variant::Success),
                    Err(err) => self.say(tab, err, Variant::Error),
                }
                self.receive(Outer::Done { result: Ok(String::new()), reload });
            }
            Incoming::Review { path, repo, scope, focus, result } => {
                self.tabs.reviewing.remove(&busy_key(&path, &repo));
                match result {
                    Ok(markdown) => {
                        let review = json!({
                            "markdown": markdown.as_str().unwrap_or_default(),
                            "scope": scope,
                            "focus": focus,
                            "at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
                        });
                        // Into the project it was written for: kept until it opens when another is open now
                        let open = taskproxy::shell_view::open_project(&self.app).map(|p| p.path.replace('\\', "/"));
                        if open.as_deref() != Some(path.as_str()) {
                            super::defer_review(&self.app, &path, &repo, review);
                            self.note = Some((
                                format!("AI finished reviewing {} after its project was closed. The review shows when that project opens again.", super::repo_name(&repo)),
                                Variant::Info,
                            ));
                        } else {
                            let mut reviews = self
                                .data("_aiReviews")
                                .as_object()
                                .cloned()
                                .unwrap_or_default();
                            reviews.insert(repo, review);
                            self.set_data(json!({ "_aiReviews": reviews }));
                        }
                    }
                    Err(err) if err == "Cancelled." => {}
                    Err(err) => self.say(Tab::Review, err, Variant::Error),
                }
            }
        }
    }

    pub(super) fn keep_message_now(&mut self) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let mut messages = self
            .data("_gitCommitMessages")
            .as_object()
            .cloned()
            .unwrap_or_default();
        messages.insert(repo, Value::String(self.message.clone()));
        self.set_data(json!({ "_gitCommitMessages": messages }));
    }

    /// The confirmation asked for a tab's action: what's asked, the warning, and the action's name.
    pub(super) fn confirm_text(
        &self,
        what: &Confirm,
    ) -> Option<(String, &'static str, &'static str)> {
        let current = self
            .tabs
            .branches
            .as_ref()
            .and_then(|b| b.as_ref().ok())
            .and_then(|b| b["currentBranch"].as_str().map(String::from));
        Some(match what {
            Confirm::Merge(branch) => (
                match current.filter(|c| !c.is_empty()) {
                    Some(current) => format!("Merge {branch} into {current}?"),
                    None => format!("Merge {branch} into what's checked out now?"),
                },
                "",
                "Merge",
            ),
            Confirm::DeleteBranch(branch, true) => (
                format!("Delete {branch} from the remote?"),
                "This removes the branch for everyone using this remote.",
                "Delete",
            ),
            Confirm::DeleteBranch(branch, false) => (format!("Delete the branch {branch}?"), "", "Delete"),
            Confirm::DeleteUnmerged(branch, err) => (
                format!("Delete the branch {branch}, whose commits aren't merged? {err}"),
                "Its commits can only be found again through Git's reflog, and only for a while.",
                "Delete Anyway",
            ),
            Confirm::NewBranch(base) => {
                (format!("Create a new branch from '{base}':"), "", "Create")
            }
            Confirm::DeleteToken => (
                if self.tabs.token_global {
                    String::from("Delete your global token, used by every project without its own?")
                } else {
                    format!("Delete the token kept for {}?", crate::trust::project_name(&self.app))
                },
                "",
                "Delete Token",
            ),
            _ => return None,
        })
    }

    pub(super) fn confirmed_tab(&mut self, what: Confirm) {
        match what {
            Confirm::Merge(branch) => self.action(
                "git_merge_branch",
                json!({ "branch": branch }),
                Reload::Branches,
            ),
            Confirm::DeleteBranch(branch, _) => self.delete_branch(&branch, false),
            Confirm::DeleteUnmerged(branch, _) => self.delete_branch(&branch, true),
            Confirm::NewBranch(base) => {
                let name = self.branch_name.trim().to_string();
                if name.is_empty() {
                    self.note =
                        Some((String::from("Branch name cannot be empty."), Variant::Error));
                    return;
                }
                self.branch_name.clear();
                self.action(
                    "git_create_branch",
                    json!({ "branch": name, "baseBranch": base }),
                    Reload::Branches,
                );
            }
            Confirm::DeleteToken => self.delete_token(),
            _ => {}
        }
    }

    fn delete_branch(&mut self, branch: &str, force: bool) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let (b, r) = (branch.to_string(), repo.clone());
        self.call(
            "git_delete_branch",
            json!({ "repo": repo, "branch": branch, "force": force }),
            move |result| match result {
                Ok(message) => Outer::Done {
                    result: Ok(message.as_str().unwrap_or_default().to_string()),
                    reload: Reload::Branches,
                },
                Err(err) => Outer::Tab(Incoming::NotDeleted { repo: r, branch: b, err }),
            },
        );
    }

    pub(super) fn tab_ui(&mut self, ui: &mut Ui, tab: Tab) {
        match tab {
            Tab::Branches => self.branches_ui(ui),
            Tab::Ignore => self.ignore_ui(ui),
            Tab::Auth => self.auth_ui(ui),
            Tab::Review => self.review_ui(ui),
            _ => {}
        }
    }

    fn branches_ui(&mut self, ui: &mut Ui) {
        let branches = match &self.tabs.branches {
            None => {
                ui.weak("Reading the branches…");
                return;
            }
            Some(Err(err)) => {
                crate::widgets::alert(ui, err, "danger", false);
                return;
            }
            Some(Ok(b)) => b.clone(),
        };
        let pending = !self.changes.is_empty();
        let mut chosen: Option<Confirm> = None;
        let mut switch = None;
        // New Branch (from the one checked out) at the right of the section's title
        let current = branches["currentBranch"].as_str().unwrap_or_default().to_string();
        let pressed = crate::layout::section_header(ui, "Branches", &[crate::widgets::Action::icon("New Branch", "plus", "success").enabled(!current.is_empty())]);
        ui.tooltip(&pressed[0], "A new branch from the one checked out, checked out once made");
        if pressed[0].clicked() {
            chosen = Some(Confirm::NewBranch(current));
        }
        self.said_ui(ui, Tab::Branches);
        // As the web Branches tab: a bordered table, Branch and Updated sortable, each row's actions at its right
        let mut rows: Vec<(String, String, bool, bool)> = branches["branches"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|b| {
                let name = b["name"].as_str().unwrap_or_default().to_string();
                let remote = is_remote(b, &name);
                (name, b["updatedDate"].as_str().unwrap_or_default().to_string(), b["isCurrent"].as_bool().unwrap_or(false), remote)
            })
            .collect();
        if let Some(sort) = &self.tabs.branch_sort {
            rows.sort_by(|a, b| {
                let order = if sort.column == "updated" { a.1.cmp(&b.1) } else { a.0.to_lowercase().cmp(&b.0.to_lowercase()) };
                if sort.direction == fabric_ui::SortDirection::Descending { order.reverse() } else { order }
            });
        }
        let actions_w = crate::widgets::small(ui, |ui| {
            let t = ui.theme().clone();
            let w = |ui: &mut Ui, text: &str| ui.layout_text(text, t.text_size, None).size.x + t.button_padding.x * 2.0 + t.item_spacing.x;
            ["Switch", "New", "Merge", "Delete"].iter().map(|text| w(ui, text)).sum::<f32>() + 16.0
        });
        let updated_w = 120.0;
        // (Within the rows' view, beside their scrollbar: wider, the table scrolled sideways)
        let name_w = (ui.available_width() - ui.theme().scrollbar_width - 2.0 - updated_w - actions_w - 4.0).max(160.0);
        let columns = [
            fabric_ui::widgets::Column::new("branch", "Branch", name_w),
            fabric_ui::widgets::Column::new("updated", "Updated", updated_w),
            fabric_ui::widgets::Column::new("actions", "Actions", actions_w).unsortable(),
        ];
        let height = (rows.len() as f32 + 1.0) * (ui.theme().row_height + 4.0) + 8.0;
        let mut sort = self.tabs.branch_sort.take();
        let mut selection = fabric_ui::widgets::Selection::new();
        ui.table(
            "git-branches",
            fabric_ui::widgets::ListOptions::new("Branches", rows.len()).height(height).not_selectable(),
            &columns,
            &mut sort,
            &mut selection,
            |ui, cell| {
                let Some((name, updated, current, remote)) = rows.get(cell.row) else { return };
                match cell.column {
                    0 => {
                        ui.horizontal(|ui| {
                            if *current {
                                let side = ui.theme().text_size;
                                let rect = ui.allocate(fabric_ui::vec2(side, side));
                                let star = crate::widgets::color(ui, "warning").unwrap_or(ui.theme().accent);
                                crate::icons::paint(ui, "star|fill", rect, star);
                            }
                            ui.label(name);
                        });
                    }
                    1 => {
                        ui.label(updated);
                    }
                    _ => {
                        crate::widgets::small(ui, |ui| {
                            ui.horizontal(|ui| {
                                if *current {
                                    crate::widgets::badge(ui, "Active", "success");
                                } else {
                                    let r = crate::widgets::button(ui, "Switch", "info");
                                    ui.access(&r, fabric_ui::Role::Button, &format!("Switch to {name}"));
                                    if r.clicked() {
                                        switch = Some(name.clone());
                                    }
                                }
                                let r = crate::widgets::button(ui, "New", "secondary");
                                ui.access(&r, fabric_ui::Role::Button, &format!("New from {name}"));
                                if r.clicked() {
                                    chosen = Some(Confirm::NewBranch(name.clone()));
                                }
                                if !*current {
                                    let r = crate::widgets::button(ui, "Merge", "warning");
                                    ui.access(&r, fabric_ui::Role::Button, &format!("Merge {name}"));
                                    if r.clicked() {
                                        chosen = Some(Confirm::Merge(name.clone()));
                                    }
                                    let r = crate::widgets::button(ui, "Delete", "danger");
                                    ui.access(&r, fabric_ui::Role::Button, &format!("Delete {name}"));
                                    if r.clicked() {
                                        chosen = Some(Confirm::DeleteBranch(name.clone(), *remote));
                                    }
                                }
                            });
                        });
                    }
                }
            },
        );
        self.tabs.branch_sort = sort;
        let blocked = "Cannot change branches with uncommitted changes. Please commit or stash your changes first.";
        if let Some(name) = switch {
            if pending {
                self.note = Some((String::from(blocked), Variant::Warning));
            } else {
                self.action(
                    "git_switch_branch",
                    json!({ "branch": name }),
                    Reload::Branches,
                );
            }
        }
        if let Some(what) = chosen {
            if matches!(what, Confirm::NewBranch(_)) && pending {
                self.note = Some((String::from(blocked), Variant::Warning));
            } else {
                self.confirm = Some(what);
            }
        }
    }

    /// What a tab's action did, beside its buttons.
    pub(super) fn say(&mut self, tab: Tab, text: impl Into<String>, variant: Variant) {
        self.tabs.said = Some((tab, text.into(), variant));
    }

    /// What `tab`'s action last did, as an alert where it's drawn, closed with its ×.
    fn said_ui(&mut self, ui: &mut Ui, tab: Tab) {
        let Some((at, text, variant)) = self.tabs.said.clone() else { return };
        if at != tab {
            return;
        }
        let variant = match variant {
            Variant::Success => "success",
            Variant::Error => "danger",
            Variant::Warning => "warning",
            _ => "info",
        };
        if ui.push_id(("said", tab.id()), |ui| crate::widgets::alert(ui, &text, variant, true)) {
            self.tabs.said = None;
        }
    }

    fn ignore_ui(&mut self, ui: &mut Ui) {
        // As the web panel: a column at most 60em wide, a padding below the tabs
        ui.add_space(PAD);
        let spare = (ui.available_width() - IGNORE_MAX_W).max(0.0);
        crate::widgets::inset(ui, 0.0, spare, |ui| self.ignore_panel_ui(ui));
    }

    fn ignore_panel_ui(&mut self, ui: &mut Ui) {
        let unsaved = self
            .tabs
            .ignore_saved
            .as_ref()
            .is_some_and(|saved| *saved != self.tabs.ignore_text);
        let mut files = self.tabs.ignores.clone();
        if let Some(file) = &self.tabs.ignore_file
            && !files.contains(file)
        {
            files.push(file.clone());
        }
        let labels: Vec<String> = files
            .iter()
            .map(|f| {
                if f == ".gitignore" {
                    String::from(".gitignore (top level)")
                } else {
                    f.clone()
                }
            })
            .collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let mut at = self
            .tabs
            .ignore_file
            .as_ref()
            .and_then(|f| files.iter().position(|x| x == f))
            .unwrap_or(0);
        // The file chosen at the left, New .gitignore at the right
        let (_, pressed) = crate::layout::toolbar(
            ui,
            |ui| {
                if !files.is_empty() {
                    let r = crate::widgets::select(ui, ".gitignore file", &mut at, &labels);
                    ui.tooltip(&r, "The .gitignore files in this repo");
                    if r.changed() {
                        if unsaved {
                            self.say(Tab::Ignore, "Save or revert your changes before choosing another file.", Variant::Warning);
                        } else {
                            let file = files[at].clone();
                            self.read_ignore(&file);
                        }
                    }
                }
            },
            &[crate::widgets::Action::icon("New .gitignore", "plus", "success")],
        );
        ui.tooltip(&pressed[0], "Make a .gitignore for a folder that has none");
        if pressed[0].clicked() {
            self.tabs.new_ignore_folder = Some(String::new());
        }
        self.new_ignore_ui(ui, unsaved);
        if self.tabs.ignore_saved.as_deref() == Some("") && self.tabs.ignore_text.is_empty() {
            ui.weak("This file is empty or not made yet. Save to write it.");
        }
        // The patterns, about 20em tall as the web one's
        let r = ui.text_edit_multiline(&mut self.tabs.ignore_text, "One pattern per line, such as node_modules/ or *.log. A # starts a comment.", 14);
        if let Some(node) = ui.access_get(r.id) {
            node.label = String::from("Patterns in the chosen .gitignore");
        }
        // Revert at the left edge, with whether it's saved, and Save at the right
        let (revert, save) = crate::widgets::action_row(
            ui,
            |ui| {
                let r = ui.add_enabled(unsaved, |ui| crate::widgets::button(ui, "Revert", ""));
                ui.tooltip(&r, "Put back the text as it was saved");
                if unsaved {
                    crate::widgets::row_strong(ui, "Not saved");
                }
                r.clicked()
            },
            &[crate::widgets::Action::new("Save", "primary").enabled(unsaved)],
        );
        ui.tooltip(&save[0], "Write the .gitignore file");
        if revert {
            self.tabs.ignore_text = self.tabs.ignore_saved.clone().unwrap_or_default();
        }
        if save[0].clicked()
            && let (Some(file), Some(repo)) = (self.tabs.ignore_file.clone(), self.repo.clone())
        {
            let text = self.tabs.ignore_text.clone();
            let before = self.tabs.ignore_saved.replace(text.clone());
            let (r, f) = (repo.clone(), file.clone());
            self.call(
                "git_save_gitignore",
                json!({ "repo": repo, "file": file, "contents": text }),
                move |result| Outer::Tab(Incoming::IgnoreSaved {
                    repo: r,
                    file: f,
                    text,
                    before,
                    result: result.map(|m| m.as_str().unwrap_or_default().to_string()),
                }),
            );
            self.load_ignores();
        }
        self.said_ui(ui, Tab::Ignore);
        // Checking a path: the path, Check at its end, then what git says of it
        crate::layout::section(ui, "Check a path", Some("Whether git leaves a file or folder out, and which pattern says so."), |_| {});
        {
            let repo = self.repo.clone().unwrap_or_default();
            let picker = self.tabs.check_picker.get_or_insert_with(|| crate::pickers::PathPicker::new(self.app.clone(), self.wake.clone()).with_ignored());
            picker.set_base(&repo);
            if let Some(picked) = picker.ui(ui, "Choose a File or Folder to Check", &[]).pop().and_then(|p| in_repo(&repo, &p.path)) {
                self.tabs.check_path = picked;
            }
        }
        let check = field_and_button(ui, "Check", "", |ui| {
            let r = ui.text_edit(&mut self.tabs.check_path, "A file or folder, such as build/app.log");
            if let Some(node) = ui.access_get(r.id) {
                node.label = String::from("Path to check");
            }
        });
        if check.clicked()
            && let Some(repo) = self.repo.clone()
        {
            let path = self.tabs.check_path.trim().to_string();
            let p = path.clone();
            self.call(
                "git_check_ignored",
                json!({ "repo": repo, "path": path }),
                move |result| Outer::Tab(Incoming::Checked { path: p, result }),
            );
        }
        if let Some(checked) = &self.tabs.checked {
            ui.wrapped_label(checked);
        }
        ui.weak("Patterns apply to the folder their .gitignore is in, and to the folders below it. A file that git already tracks stays in the repo, whatever the patterns say.");
    }

    /// New .gitignore's dialog: the folder chosen from the repo's (or typed), Create at the right once it's one in
    /// the repo. The file is written only once saved.
    fn new_ignore_ui(&mut self, ui: &mut Ui, unsaved: bool) {
        let Some(mut folder) = self.tabs.new_ignore_folder.take() else {
            return;
        };
        let repo = self.repo.clone().unwrap_or_default();
        let clean = folder.trim().trim_matches('/').replace('\\', "/");
        let outside = clean.split('/').any(|part| part == "..");
        let mut open = true;
        let answer = crate::layout::DialogForm::new("New .gitignore", &[crate::widgets::Action::new("Create", "success").enabled(!outside)])
            .width(560.0)
            .hint(outside.then_some("A folder cannot be outside the repo."))
            .show(ui, &mut open, |ui| {
                let picker = self.tabs.ignore_picker.get_or_insert_with(|| crate::pickers::PathPicker::new(self.app.clone(), self.wake.clone()).folders_only());
                picker.set_base(&repo);
                if let Some(picked) = picker.ui(ui, "Choose a Folder", &[]).pop().and_then(|p| in_repo(&repo, &p.path)) {
                    folder = picked;
                }
                let r = crate::widgets::text_field_above(ui, "Folder", &mut folder, "Such as src. Leave empty for the top level", false);
                if let Some(node) = ui.access_get(r.id) {
                    node.label = String::from("Folder for the new .gitignore");
                }
            });
        if answer.cancelled {
            return;
        }
        if answer.pressed != Some(0) {
            self.tabs.new_ignore_folder = Some(folder);
            return;
        }
        let folder = folder.trim().trim_matches('/').replace('\\', "/");
        if unsaved {
            self.say(Tab::Ignore, "Save or revert your changes before making another .gitignore.", Variant::Warning);
            return;
        }
        let file = if folder.is_empty() { String::from(".gitignore") } else { format!("{folder}/.gitignore") };
        self.tabs.ignore_file = Some(file);
        self.tabs.ignore_text.clear();
        self.tabs.ignore_saved = Some(String::new());
    }

    fn auth_ui(&mut self, ui: &mut Ui) {
        crate::layout::section(ui, "Authentication Settings", None, |ui| {
            ui.wrapped_label("Set your Personal Access Token (PAT) for remote Git operations. It is only sent to the server named here, over https: github.com when none is given.");
        });
        let saved = if self.tabs.token_global {
            taskproxy::shell_view::app_value(&self.app, "git_pat")
        } else {
            self.data("git_pat")
        };
        let saved = saved.as_str().unwrap_or_default().to_string();
        let hint = if saved.is_empty() { String::new() } else { masked(&saved) };
        // As the web grid: the token filling the row, the server, the scope, then Delete Token and Save Token (the
        // primary action last, at the right), lined up along their bottoms; one under another when narrow
        let actions = [
            crate::widgets::Action::icon("Delete Token", "trash", "danger").enabled(!saved.is_empty()),
            crate::widgets::Action::new("Save Token", "success").enabled(!self.tabs.token.trim().is_empty()),
        ];
        let spacing = ui.theme().item_spacing.x;
        let buttons_w: f32 = actions.iter().map(|a| a.width(ui)).sum::<f32>() + spacing + 1.0;
        let width = ui.available_width();
        let token_w = width - AUTH_SERVER_W - AUTH_SCOPE_W - buttons_w - PAD * 3.0;
        let mut scope = usize::from(self.tabs.token_global);
        let (scope_changed, pressed) = if token_w >= AUTH_TOKEN_MIN_W {
            let start = ui.cursor();
            let t = ui.theme().clone();
            let label_h = ui.layout_text("Ag", (t.text_size * 0.9).round(), None).size.y + 2.0;
            let (field_h, select_h, button_h) = (t.row_height, select_height(ui), crate::widgets::button_height(ui));
            let content_h = field_h.max(select_h).max(button_h);
            // Each part's rect, its bottom on the row's
            let part = |x: f32, w: f32, h: f32| Rect::from_min_size(vec2(x, start.y + label_h + content_h - h), vec2(w, h + 1e3));
            let mut x = start.x;
            {
                let mut c = ui.child_ui(part(x, token_w, label_h + field_h), Direction::Vertical);
                crate::widgets::text_field_above(&mut c, "Personal Access Token (PAT)", &mut self.tabs.token, &hint, false);
            }
            x += token_w + PAD;
            {
                let mut c = ui.child_ui(part(x, AUTH_SERVER_W, label_h + field_h), Direction::Vertical);
                let r = crate::widgets::text_field_above(&mut c, "Server", &mut self.tabs.token_host, "github.com", false);
                c.tooltip(&r, SERVER_TIP);
            }
            x += AUTH_SERVER_W + PAD;
            let changed = {
                let mut c = ui.child_ui(part(x, AUTH_SCOPE_W, label_h + select_h), Direction::Vertical);
                let g = c.layout_text("Scope", (t.text_size * 0.9).round(), None);
                let at = c.cursor();
                c.paint_galley(at, &g, t.text);
                c.ctx().theme.item_spacing.y = 2.0;
                c.allocate(vec2(g.size.x, g.size.y));
                c.ctx().theme.item_spacing.y = t.item_spacing.y;
                scope_select(&mut c, "", &mut scope)
            };
            x += AUTH_SCOPE_W + PAD;
            let pressed: Vec<fabric_ui::Response> = {
                let mut c = ui.child_ui(part(x, buttons_w, button_h), Direction::Horizontal { wrap: false });
                actions.iter().map(|a| a.ui(&mut c)).collect()
            };
            ui.reserve(Rect::from_min_max(start, vec2(start.x + width, start.y + label_h + content_h)));
            (changed, pressed)
        } else {
            crate::widgets::text_field_above(ui, "Personal Access Token (PAT)", &mut self.tabs.token, &hint, false);
            let r = crate::widgets::text_field_above(ui, "Server", &mut self.tabs.token_host, "github.com", false);
            ui.tooltip(&r, SERVER_TIP);
            crate::widgets::action_row(ui, |ui| scope_select(ui, "Scope", &mut scope), &actions)
        };
        if scope_changed {
            self.tabs.token_global = scope == 1;
        }
        if pressed[0].clicked() {
            self.confirm = Some(Confirm::DeleteToken);
        }
        if pressed[1].clicked() {
            self.save_token();
        }
        self.project_token_ui(ui);
        self.said_ui(ui, Tab::Auth);
    }

    /// Another project's token, used in this one: for a repo moved here from it. None shows when no other has one.
    fn project_token_ui(&mut self, ui: &mut Ui) {
        let Some(project) = self.project.clone() else { return };
        if self.tabs.project_tokens.start(&project) {
            self.tabs.project_token = 0;
            let asked = project.clone();
            self.call("git_project_tokens", json!({}), move |result| Outer::Tab(Incoming::ProjectTokens(asked, result)));
        }
        let Some(Ok(found)) = self.tabs.project_tokens.of(&project) else { return };
        let found: Vec<(String, String, String)> = found.as_array().into_iter().flatten().map(|p| {
            let text = |key: &str| p[key].as_str().unwrap_or_default().to_string();
            (text("name"), text("path"), text("server"))
        }).collect();
        if found.is_empty() {
            return;
        }
        crate::layout::section(ui, "Use another project's token", Some("For a repo moved here from another project. Its token is saved for this project too, at Project Level."), |_| {});
        let labels: Vec<String> = found.iter().map(|(name, _, server)| format!("{name} ({server})")).collect();
        let shown: Vec<&str> = labels.iter().map(String::as_str).collect();
        let at = &mut self.tabs.project_token;
        let (_, pressed) = crate::widgets::action_row(ui, |ui| ui.combo("Project", at, &shown).changed(), &[crate::widgets::Action::new("Use Its Token", "success")]);
        if pressed[0].clicked() && let Some((name, path, _)) = found.get(self.tabs.project_token).cloned() {
            self.call("git_use_project_token", json!({ "id": project, "from": path, "screen": "native-git" }), move |result| Outer::Tab(Incoming::TokenUsed(name, result)));
        }
    }

    fn save_token(&mut self) {
        let token = self.tabs.token.trim().to_string();
        let host = pat_host(&self.tabs.token_host);
        let host_value = if host.is_empty() {
            Value::Null
        } else {
            Value::String(host)
        };
        if self.tabs.token_global {
            self.set_data(json!({ "git_pat": null, "git_pat_host": null }));
            self.call("patch_app_data", json!({ "patch": { "set": { "git_pat": token, "git_pat_host": host_value } }, "screen": "native-git" }), |result| Outer::Tab(Incoming::Said {
                tab: Tab::Auth,
                result: result.map(|_| String::from("PAT successfully saved to global scope.")),
                reload: Reload::Nothing,
            }));
        } else {
            self.set_data(json!({ "git_pat": token, "git_pat_host": host_value }));
            self.say(Tab::Auth, "PAT successfully saved to project scope.", Variant::Success);
        }
        self.tabs.token.clear();
    }

    fn delete_token(&mut self) {
        if self.tabs.token_global {
            self.call("patch_app_data", json!({ "patch": { "set": { "git_pat": null, "git_pat_host": null } }, "screen": "native-git" }), |result| Outer::Tab(Incoming::Said {
                tab: Tab::Auth,
                result: result.map(|_| String::from("Global PAT successfully deleted.")),
                reload: Reload::Nothing,
            }));
        } else {
            self.set_data(json!({ "git_pat": null, "git_pat_host": null }));
            self.say(Tab::Auth, "Project PAT successfully deleted.", Variant::Success);
        }
    }

    /// The model an AI integration writes with, or a note saying none is set up.
    fn ai_model(&mut self, integration: &str) -> Option<Value> {
        let picked = self.tabs.models.as_deref().and_then(|models| {
            crate::ai::pick(
                &self.app,
                models,
                self.tabs.chosen.get(integration),
                integration,
            )
        });
        match picked {
            Some(model) => Some(json!({ "provider": model.provider, "model": model.model })),
            None => {
                self.note = Some((
                    String::from(
                        "Choose a model to write with. Models come from the AI providers set up in Settings, under AI.",
                    ),
                    Variant::Warning,
                ));
                None
            }
        }
    }

    /// The model picker for an AI integration, its models read from the providers once.
    fn model_ui(&mut self, ui: &mut Ui, integration: &str) {
        let Some(models) = self.tabs.models.clone() else {
            if !self.tabs.models_asked {
                self.tabs.models_asked = true;
                self.call("ai_settings", json!({}), |result| {
                    Outer::Tab(Incoming::Models(
                        result
                            .map(|view| crate::ai::models_of(&view))
                            .unwrap_or_default(),
                    ))
                });
            }
            return;
        };
        if models.is_empty() {
            return;
        }
        let current = crate::ai::pick(
            &self.app,
            &models,
            self.tabs.chosen.get(integration),
            integration,
        );
        let mut at = current
            .and_then(|c| models.iter().position(|m| *m == c))
            .unwrap_or(0);
        let labels: Vec<&str> = models.iter().map(|m| m.label.as_str()).collect();
        if ui.combo("Model", &mut at, &labels).changed() {
            let m = &models[at];
            self.tabs.chosen.insert(
                integration.to_string(),
                (m.provider.clone(), m.model.clone()),
            );
        }
    }

    /// The open project's path and the repo shown, as `busy_key` names them (None with no repo).
    fn busy_here(&self) -> Option<String> {
        let repo = self.repo.clone()?;
        let path = taskproxy::shell_view::open_project(&self.app).map(|p| p.path.replace('\\', "/")).unwrap_or_default();
        Some(busy_key(&path, &repo))
    }

    /// Write with AI for the commit message, while the git integration is on.
    pub(super) fn ai_message_ui(&mut self, ui: &mut Ui) {
        if !crate::ai::is_on(&self.app, "git") {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            self.model_ui(ui, "git");
            let look = crate::ai_instructions::Look { busy: "Writing the message", ..crate::ai_instructions::WRITE };
            let key = self.busy_here();
            let busy = key.as_ref().is_some_and(|k| self.tabs.writing.contains(k));
            match crate::ai_instructions::action_ui(ui, &look, crate::ai_instructions::State::of(busy, false), &mut self.tabs.instructions, &self.app, &self.wake, "git") {
                Some(crate::ai_instructions::Pressed::Write) => self.write_message(),
                Some(crate::ai_instructions::Pressed::Cancel) => {
                    if let Some(key) = key {
                        self.call("ai_cancel", json!({ "requestId": request_id("message", &key) }), |_| Outer::Wake);
                    }
                }
                None => {}
            }
        });
    }

    fn write_message(&mut self) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let files: Vec<String> = self
            .changes
            .iter()
            .filter(|c| c.include == Inclusion::Include)
            .map(|c| c.path.clone())
            .collect();
        if files.is_empty() {
            self.note = Some((
                String::from("Include at least one file to write a commit message for."),
                Variant::Warning,
            ));
            return;
        }
        let Some(model) = self.ai_model("git") else {
            return;
        };
        let path = taskproxy::shell_view::open_project(&self.app).map(|p| p.path.replace('\\', "/")).unwrap_or_default();
        let key = busy_key(&path, &repo);
        self.tabs.writing.insert(key.clone());
        // (Why the last one failed goes as the next starts)
        self.note = None;
        let request = json!({
            "requestId": request_id("message", &key),
            "integration": "git",
            "model": model,
            "instructions": crate::ai::instructions_for(&self.app, "git"),
            "repo": repo,
            "files": files,
        });
        let (r, before) = (repo.clone(), self.message.clone());
        self.call_ai("ai_write", json!({ "request": request }), move |result| {
            Outer::Tab(Incoming::Draft {
                path,
                repo: r,
                before,
                result,
            })
        });
    }

    fn review_ui(&mut self, ui: &mut Ui) {
        let repo = self.repo.clone().unwrap_or_default();
        let report = self.data("_aiReviews")[repo.as_str()].clone();
        let markdown = report["markdown"].as_str().filter(|m| !m.is_empty()).map(String::from);
        // As the web one: Web UI's padding all round, its parts a padding apart
        ui.add_space(PAD);
        crate::widgets::inset(ui, PAD, PAD, |ui| {
            ui.wrapped_label("Review the changes you are about to commit, or the whole project, with the AI model you choose. The review follows your review instructions, and anything you add below for this review.");
            ui.horizontal_wrapped(|ui| {
                for (i, text) in ["The changes included for the next commit", "The entire project"].into_iter().enumerate() {
                    let on = usize::from(self.tabs.review_scope_project) == i;
                    if ui.radio(on, text).clicked() {
                        self.tabs.review_scope_project = i == 1;
                    }
                    ui.add_space(PAD);
                }
            });
            ui.label("What to look for this time (optional)");
            let r = ui.text_edit_multiline(&mut self.tabs.review_focus, "Such as security, error handling, or how well it follows our naming rules.", 3);
            if let Some(node) = ui.access_get(r.id) {
                node.label = String::from("What to look for this time");
            }
            ui.horizontal_wrapped(|ui| {
                self.model_ui(ui, "review");
                let look = crate::ai_instructions::Look { label: "Review", icon: "clipboard-check", busy: "Reviewing" };
                let key = self.busy_here();
                let busy = key.as_ref().is_some_and(|k| self.tabs.reviewing.contains(k));
                match crate::ai_instructions::action_ui(ui, &look, crate::ai_instructions::State::of(busy, false), &mut self.tabs.instructions, &self.app, &self.wake, "review") {
                    Some(crate::ai_instructions::Pressed::Write) => self.review(),
                    Some(crate::ai_instructions::Pressed::Cancel) => {
                        if let Some(key) = key {
                            self.call("ai_cancel", json!({ "requestId": request_id("review", &key) }), |_| Outer::Wake);
                        }
                    }
                    None => {}
                }
            });
            let Some(markdown) = &markdown else {
                self.said_ui(ui, Tab::Review);
                return;
            };
            // What the report is, then Clear, Copy and Save as Page (the primary action last, at the right)
            let heading = review_heading(&report);
            let (_, pressed) = crate::widgets::action_row(
                ui,
                |ui| crate::widgets::row_strong(ui, &heading),
                &[
                    crate::widgets::Action::icon("Clear", "xmark", "secondary"),
                    crate::widgets::Action::icon("Copy", "copy", "secondary"),
                    crate::widgets::Action::icon("Save as Page", "save", "success").enabled(!self.tabs.saving_review),
                ],
            );
            if pressed[0].clicked() {
                let mut reviews = self.data("_aiReviews").as_object().cloned().unwrap_or_default();
                reviews.remove(&repo);
                self.set_data(json!({ "_aiReviews": reviews }));
                self.tabs.said = None;
            }
            if pressed[1].clicked() {
                self.call("copy_text", json!({ "text": markdown }), |result| {
                    Outer::Tab(Incoming::Said {
                        tab: Tab::Review,
                        result: result.map(|_| String::from("Copied the review.")).map_err(|err| format!("The review couldn't be copied: {err}")),
                        reload: Reload::Nothing,
                    })
                });
            }
            if pressed[2].clicked() {
                self.save_review(&repo);
            }
            self.said_ui(ui, Tab::Review);
        });
        if let Some(markdown) = markdown {
            // (By the app's one markdown renderer, read once rather than every frame: its code blocks as blocks)
            let area = Rect::from_min_max(ui.cursor() + vec2(PAD, 0.0), ui.max_rect().max - vec2(PAD, 0.0));
            ui.reserve(area);
            let mut c = ui.child_ui(area, Direction::Vertical);
            let reading = crate::webui_md::Reading { joined: true, ..crate::webui_md::Reading::WEB };
            c.scroll_area("review", f32::INFINITY, |ui| {
                crate::webui_md::markdown_read_ui(ui, &markdown, reading);
            });
        }
    }

    /// Saves the repo's review as a page, linked under Reviews in the project's navigation, as the web Review tab's
    /// Save as Page does. A project opened meanwhile is left alone: the page stays in the project it was saved in,
    /// without a place in its navigation.
    fn save_review(&mut self, repo: &str) {
        let report = self.data("_aiReviews")[repo].clone();
        let Some(project) = taskproxy::shell_view::open_project(&self.app) else { return };
        self.tabs.saving_review = true;
        let at = report["at"].as_i64().and_then(chrono::DateTime::from_timestamp_millis).map(|d| crate::clock::local(&d)).unwrap_or_else(crate::clock::now);
        let page = git_model::review_page(&report, repo, &at.format("%-m/%-d/%Y").to_string());
        let id = uuid::Uuid::new_v4().to_string();
        let file = format!(".taskproxy/pages/{id}.md");
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        // (In turn as it's asked, its file and its link together, as a page made from the navigation is)
        let turns = app.turns();
        let saving = crate::page_manage::in_turn(turns, async move {
            let contents = taskproxy::services::page_format::write(&page);
            // (Only into the project it was asked in: one opened meanwhile never gets it)
            let saved = match (crate::page_manage::require_open(&app, &project.id), taskproxy::commands::Args::new(json!({ "filePath": file, "contents": contents, "base": taskproxy::services::whole_files::NO_FILE }))) {
                (Err(_), _) => Err(String::from("another project was opened first.")),
                (Ok(()), Ok(args)) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "save_page_file", args).await.map(|_| ()),
                (Ok(()), Err(err)) => Err(err),
            };
            let said = match saved {
                Err(err) => (format!("The review couldn't be saved: {err}"), Variant::Error),
                Ok(()) => match taskproxy::shell_view::open_project(&app).filter(|open| open.id == project.id) {
                    None => (format!("The review was saved as {file}, but another project was opened before it was added to the navigation."), Variant::Warning),
                    Some(_) => {
                        // (Onto the navigation as it is in the save's turn: one made from it as read here undid a change
                        // still on its way)
                        let (title, linked) = (page.title.clone(), id.clone());
                        let change = Box::new(move |nav: &mut Vec<taskproxy::shell_view::NavLink>| *nav = git_model::with_review(nav, &title, &linked));
                        match crate::page_manage::save_navigation_now(&app, &project.id, crate::page_manage::Navigation::Edit(change)).await {
                            Ok(_) => (format!("Saved the review as {}, under {}.", page.title, git_model::REVIEWS_FOLDER), Variant::Success),
                            Err(err) => (format!("The review couldn't be added to the navigation: {err} The page itself was saved as {file}."), Variant::Error),
                        }
                    }
                },
            };
            Ok::<_, String>(said)
        });
        taskproxy::app::spawn(async move {
            let said = saving.await.unwrap_or_else(|err| (err, Variant::Error));
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Outer::Tab(Incoming::ReviewSaved(said.0, said.1)));
            }
            wake();
        });
    }

    fn review(&mut self) {
        let Some(repo) = self.repo.clone() else {
            return;
        };
        let files: Vec<String> = self
            .changes
            .iter()
            .filter(|c| c.include == Inclusion::Include)
            .map(|c| c.path.clone())
            .collect();
        if !self.tabs.review_scope_project && files.is_empty() {
            self.say(Tab::Review, "Include at least one changed file to review, or review the entire project.", Variant::Warning);
            return;
        }
        let Some(model) = self.ai_model("review") else {
            return;
        };
        let path = taskproxy::shell_view::open_project(&self.app).map(|p| p.path.replace('\\', "/")).unwrap_or_default();
        let key = busy_key(&path, &repo);
        self.tabs.reviewing.insert(key.clone());
        let scope = if self.tabs.review_scope_project { "project" } else { "changes" };
        let focus = self.tabs.review_focus.clone();
        let request = json!({
            "requestId": request_id("review", &key),
            "model": model,
            "instructions": crate::ai::instructions_for(&self.app, "review"),
            "repo": repo,
            "scope": scope,
            "files": files,
            "focus": focus,
        });
        let r = repo.clone();
        self.call_ai("ai_review", json!({ "request": request }), move |result| {
            Outer::Tab(Incoming::Review { path, repo: r, scope, focus, result })
        });
    }

    /// Chooses the script to run before this repo's commits (None: nothing), and reads its parameters.
    pub(super) fn choose_script(&mut self, path: Option<String>) {
        let Some(path) = path.filter(|p| !p.is_empty()) else {
            self.tabs.script = None;
            return;
        };
        self.tabs.script = Some((path.clone(), None));
        let p = path.clone();
        self.call(
            "get_project_file",
            json!({ "filePath": path }),
            move |result| Outer::Tab(Incoming::Script { path: p, result }),
        );
    }

    pub(super) fn before_commit_values(&self) -> Map<String, Value> {
        let path = self
            .tabs
            .script
            .as_ref()
            .map(|(p, _)| p.clone())
            .unwrap_or_default();
        self.data("_gitBeforeCommit")["values"][path.as_str()]
            .as_object()
            .cloned()
            .unwrap_or_default()
    }

    pub(super) fn set_before_commit(
        &self,
        script: Option<&str>,
        values: Option<Map<String, Value>>,
    ) {
        let mut saved = self.data("_gitBeforeCommit");
        if !saved.is_object() {
            saved = json!({ "scripts": {}, "values": {} });
        }
        let repo = self.repo.clone().unwrap_or_default();
        if let Some(script) = script {
            if !saved["scripts"].is_object() {
                saved["scripts"] = json!({});
            }
            saved["scripts"][repo.as_str()] = Value::String(script.to_string());
        }
        if let (Some(values), Some((path, _))) = (values, &self.tabs.script) {
            if !saved["values"].is_object() {
                saved["values"] = json!({});
            }
            saved["values"][path.as_str()] = Value::Object(values);
        }
        self.set_data(json!({ "_gitBeforeCommit": saved }));
    }

    /// Run Before Commit: the script chosen and its parameters' values.
    pub(super) fn before_commit_ui(&mut self, ui: &mut Ui) {
        let mut names = vec![String::from("Nothing")];
        let chosen = self.tabs.script.as_ref().map(|(p, _)| p.clone());
        let mut scripts = self.tabs.scripts.clone();
        // (One chosen that's gone stays listed)
        if let Some(chosen) = &chosen
            && !scripts.contains(chosen)
        {
            scripts.push(chosen.clone());
        }
        let (shown, paths) = crate::widgets::file_options(&scripts);
        names.extend(shown);
        let titles: Vec<&str> = std::iter::once("Run nothing before each commit").chain(paths.iter().map(String::as_str)).collect();
        let labels: Vec<&str> = names.iter().map(String::as_str).collect();
        let mut at = chosen
            .as_ref()
            .and_then(|c| scripts.iter().position(|s| s == c))
            .map_or(0, |i| i + 1);
        // The script's choice just after its label, about 20 characters wide, and its parameters after it on the row
        let params = match &self.tabs.script {
            Some((_, Some(params))) => Some(params.clone()),
            _ => None,
        };
        let mut values = self.before_commit_values();
        let mut changed = false;
        let look = fabric_ui::TileSelect { titles: Some(&titles), width_chars: Some(20.0), ..Default::default() };
        // The choice right after its label, then its parameters after it on the same rows: each item placed whole
        // (a switch's name never breaks mid-word), a new row only when the next item doesn't fit (2026-12-08: the
        // choice sat half the row away from its label, and Version took a row of its own)
        let params: Vec<ScriptParam> = params.unwrap_or_default();
        let t = ui.theme().clone();
        let width = ui.available_width();
        let gap = t.item_spacing.x * 2.0;
        let mut text_w = |text: &str| ui.layout_text(text, t.text_size, None).size.x;
        let char_w = t.text_size * 0.6;
        let choice_need = text_w("Run Before Commit") + 20.0 * char_w + t.row_height * 2.0 + gap;
        let needs: Vec<f32> = params
            .iter()
            .map(|param| match param.kind {
                ParamKind::Switch | ParamKind::Bool => t.row_height * 0.72 + gap + text_w(&param_label(param)),
                ParamKind::Choice => text_w(&param_label(param)) + 12.0 * char_w + t.row_height * 2.0 + gap,
                _ => text_w(&param_label(param)) + 14.0 * char_w + crate::widgets::PADDING * 3.0 + gap,
            })
            .collect();
        // (Rows of items: None is the script's choice, Some(i) its parameter i)
        let mut rows: Vec<Vec<Option<usize>>> = vec![vec![None]];
        let mut used = choice_need;
        for (i, need) in needs.iter().enumerate() {
            if used + need > width {
                rows.push(Vec::new());
                used = 0.0;
            }
            if let Some(row) = rows.last_mut() {
                row.push(Some(i));
            }
            used += need;
        }
        let mut picked = false;
        for (n, row) in rows.iter().enumerate() {
            ui.push_id(("before-commit-params", n), |ui| {
                ui.horizontal(|ui| {
                    for item in row {
                        let Some(i) = *item else {
                            picked = crate::widgets::select_with(ui, "Run Before Commit", &mut at, &labels, &["xmark"], look).changed();
                            continue;
                        };
                        let param = &params[i];
                        let label = param_label(param);
                        let mut value = git_model::starting_value(param, &values);
                        let r = match param.kind {
                            ParamKind::Switch | ParamKind::Bool => {
                                let mut on = value.as_bool().unwrap_or(false);
                                let r = ui.checkbox(&mut on, &label);
                                value = Value::Bool(on);
                                r
                            }
                            ParamKind::Choice => {
                                let choices: Vec<&str> = param.choices.iter().map(String::as_str).collect();
                                let mut at = param.choices.iter().position(|c| Some(c.as_str()) == value.as_str()).unwrap_or(0);
                                let r = crate::widgets::select(ui, &label, &mut at, &choices);
                                value = Value::String(param.choices.get(at).cloned().unwrap_or_default());
                                r
                            }
                            _ => {
                                // (Its label beside it, as wide as it needs, not the whole row)
                                let mut text = value.as_str().unwrap_or_default().to_string();
                                let w = (needs[i] - gap).min(ui.available_width());
                                let rect = fabric_ui::Rect::from_min_size(ui.cursor(), fabric_ui::vec2(w, t.row_height));
                                let r = crate::widgets::text_field(&mut ui.child_ui(rect, fabric_ui::Direction::Vertical), &label, &mut text, &label, false);
                                ui.allocate(fabric_ui::vec2(w, t.row_height));
                                value = Value::String(text);
                                r
                            }
                        };
                        if !param.help.is_empty() {
                            ui.tooltip(&r, &param.help);
                        }
                        if r.changed() {
                            values.insert(param.name.clone(), value);
                            changed = true;
                        }
                    }
                });
            });
        }
        if picked {
            let script = if at == 0 {
                String::new()
            } else {
                scripts[at - 1].clone()
            };
            self.choose_script(Some(script.clone()));
            self.set_before_commit(Some(&script), None);
            return;
        }
        if changed {
            self.set_before_commit(None, Some(values));
        }
    }

    /// The script to send with the commit: Some(null) for none, the call of the one chosen with its values, or
    /// None when it can't run yet (said in a note).
    pub(super) fn before_commit_script(&mut self) -> Option<Value> {
        let Some((path, params)) = self.tabs.script.clone() else {
            return Some(Value::Null);
        };
        let Some(params) = params else {
            self.note = Some((
                format!("{path} is still being read. Commit again in a moment."),
                Variant::Warning,
            ));
            return None;
        };
        let values = self.before_commit_values();
        let values: Map<String, Value> = params
            .iter()
            .map(|p| (p.name.clone(), git_model::starting_value(p, &values)))
            .collect();
        let missing = git_model::missing_values(&params, &values);
        if !missing.is_empty() {
            self.note = Some((
                format!(
                    "Fill in {} for {path} before committing.",
                    missing.join(", ")
                ),
                Variant::Warning,
            ));
            return None;
        }
        // A project's own script runs only once the project is trusted, which the user is asked for
        let trusted = taskproxy::shell_view::open_project(&self.app).is_some_and(|project| {
            taskproxy::shell_view::app_value(&self.app, "app-trusted-projects")
                .as_array()
                .is_some_and(|list| {
                    list.iter()
                        .any(|p| p.as_str() == Some(project.path.as_str()))
                })
        });
        if !trusted {
            self.trust = true;
            return None;
        }
        Some(
            json!({ "path": path, "content": git_model::before_commit_script(&path, &params, &values) }),
        )
    }
}

/// What an AI request for a project's repo is known by: its path and the repo.
pub(super) fn busy_key(path: &str, repo: &str) -> String {
    format!("{path}|{repo}")
}

/// The id an AI request for `key` (`busy_key`) is sent with: one of its own for each project and repo, so requests in
/// different projects run together (2026-12-07: every project's had one id, so a second was refused as still running).
pub(super) fn request_id(kind: &str, key: &str) -> String {
    format!("native-git-{kind}:{key}")
}

/// The Ignore tab's widest, as the web panel's `max-width: 60em`.
const IGNORE_MAX_W: f32 = 960.0;
/// The Auth row's server field (the web grid's `minmax(10em, max-content)`), scope, and the least the token can have
/// before the row is drawn one part under another.
const AUTH_SERVER_W: f32 = 200.0;
const AUTH_SCOPE_W: f32 = 190.0;
const AUTH_TOKEN_MIN_W: f32 = 240.0;
const SERVER_TIP: &str = "The server the token is for, such as gitlab.example.com. It is never sent to any other.";

/// A field filling a row with a button in Web UI's colour `theme` at its end, as the web tabs' `flex: 1` inputs
/// beside their buttons; the button's response.
fn field_and_button(ui: &mut Ui, text: &str, theme: &str, field: impl FnOnce(&mut Ui)) -> Response {
    let start = ui.cursor();
    let width = ui.available_width();
    let button_w = crate::widgets::buttons_width(ui, &[text]) + 1.0;
    let h = crate::widgets::button_height(ui);
    let field_w = (width - button_w - PAD).max(0.0);
    let field_h = ui.theme().row_height;
    let field_used = {
        let mut c = ui.child_ui(Rect::from_min_size(vec2(start.x, start.y + ((h - field_h) / 2.0).max(0.0)), vec2(field_w, 1e3)), Direction::Vertical);
        field(&mut c);
        c.used_rect()
    };
    let (r, used) = {
        let mut c = ui.child_ui(Rect::from_min_size(vec2(start.x + field_w + PAD, start.y), vec2(button_w, h)), Direction::Horizontal { wrap: false });
        (crate::widgets::button(&mut c, text, theme), c.used_rect())
    };
    let bottom = field_used.max.y.max(used.max.y).max(start.y + h);
    ui.reserve(Rect::from_min_max(start, vec2(start.x + width, bottom)));
    r
}

/// How tall a select is: Web UI's field, at least 2em.
/// A script parameter's name as its field shows it, "(required)" after a mandatory one's.
fn param_label(param: &ScriptParam) -> String {
    if param.mandatory { format!("{} (required)", param.name) } else { param.name.clone() }
}

fn select_height(ui: &Ui) -> f32 {
    ui.theme().row_height.max(ui.theme().text_size * 2.0)
}

/// The token's scope, the project's or every project's; true when it was changed. Without a `label` shown, it's
/// still named Scope.
fn scope_select(ui: &mut Ui, label: &str, scope: &mut usize) -> bool {
    let r = ui.push_id("scope", |ui| crate::widgets::select(ui, label, scope, &["Project Level", "Global Level"]));
    if label.is_empty() {
        ui.access(&r, fabric_ui::Role::ComboBox, "Scope");
    }
    r.changed()
}

/// What a review shown is, as the web one heads it: what it looked at, and when.
fn review_heading(report: &Value) -> String {
    let what = if report["scope"] == "project" { "Project review" } else { "Review of the changes" };
    let at = report["at"]
        .as_i64()
        .and_then(chrono::DateTime::from_timestamp_millis)
        .or_else(|| report["at"].as_str().and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok()).map(|d| d.to_utc()));
    match at {
        Some(at) => format!("{what}, {}", crate::clock::local(&at).format("%-m/%-d/%Y, %-I:%M:%S %p")),
        None => what.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A .gitignore that couldn't be read (too large to edit here) says so, and can't be saved over as if empty.
    #[test]
    fn a_gitignore_that_couldnt_be_read_is_never_saved_over_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut git = Git::new(app, std::sync::Arc::new(|| {}));
        git.repo = Some(String::new());
        git.tabs.ignore_file = Some(String::from(".gitignore"));
        let err = String::from(".gitignore is too large to edit here.");
        git.receive_tab(Incoming::IgnoreText { repo: String::new(), file: String::from(".gitignore"), result: Err(err.clone()) });
        assert_eq!(git.tabs.ignore_saved, None, "nothing read, so nothing to save over");
        assert_eq!(git.tabs.said.as_ref().map(|(_, text, _)| text.clone()), Some(err));
        // Typing in it doesn't make it saveable
        git.tabs.ignore_text = String::from("target/");
        assert!(!git.tabs.ignore_saved.as_ref().is_some_and(|saved| *saved != git.tabs.ignore_text));
    }

    fn screen() -> (Git, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        (Git::new(app, std::sync::Arc::new(|| {})), dir)
    }

    /// A branch that couldn't be deleted unmerged, its answer coming after another repo was chosen, isn't asked about
    /// there: Delete Anyway would have force deleted a branch of that name in the repo shown now (2026-12-10).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_unmerged_branch_is_asked_about_only_in_its_own_repo() {
        let (mut git, _dir) = screen();
        git.repo = Some(String::from("libs/core"));
        let err = String::from("feature has 2 commits that no other branch has, so it isn't merged.");
        git.receive_tab(Incoming::NotDeleted { repo: String::new(), branch: String::from("feature"), err: err.clone() });
        assert_eq!(git.confirm, None, "not asked in another repo");
        assert_eq!(git.note.as_ref().map(|(n, _)| n.as_str()), Some(err.as_str()), "said");
        git.receive_tab(Incoming::NotDeleted { repo: String::from("libs/core"), branch: String::from("feature"), err: err.clone() });
        assert_eq!(git.confirm, Some(Confirm::DeleteUnmerged(String::from("feature"), err)));
    }

    /// A .gitignore whose save failed shows unsaved again, its changes not taken as kept (2026-12-10: it showed saved
    /// whatever the save said).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_gitignore_whose_save_failed_shows_unsaved() {
        let (mut git, _dir) = screen();
        git.repo = Some(String::new());
        git.tabs.ignore_file = Some(String::from(".gitignore"));
        git.tabs.ignore_text = String::from("target/\n");
        git.tabs.ignore_saved = Some(String::from("target/\n"));
        git.receive_tab(Incoming::IgnoreSaved {
            repo: String::new(),
            file: String::from(".gitignore"),
            text: String::from("target/\n"),
            before: Some(String::new()),
            result: Err(String::from("The disk is full.")),
        });
        assert_eq!(git.tabs.ignore_saved.as_deref(), Some(""), "the text saved before");
        assert!(matches!(&git.tabs.said, Some((Tab::Ignore, text, Variant::Error)) if text == "The disk is full."));
    }

    /// A remote's branch is asked about as deleted from the remote for everyone, whatever the remote's name, when the
    /// services say it's a remote's; by its name (`origin/…`) otherwise.
    #[test]
    fn a_remote_branch_is_asked_about_as_deleted_from_the_remote() {
        let (git, _dir) = screen();
        let (question, warning, _) = git.confirm_text(&Confirm::DeleteBranch(String::from("upstream/main"), true)).unwrap();
        assert!(question.contains("from the remote") && warning.contains("everyone"), "{question} {warning}");
        let (question, _, _) = git.confirm_text(&Confirm::DeleteBranch(String::from("release/2"), false)).unwrap();
        assert_eq!(question, "Delete the branch release/2?");
        let (question, _, _) = git.confirm_text(&Confirm::DeleteUnmerged(String::from("fix/one"), String::from("It isn't merged."))).unwrap();
        assert_eq!(question, "Delete the branch fix/one, whose commits aren't merged? It isn't merged.");
        assert!(is_remote(&json!({ "isRemote": true }), "upstream/main"));
        assert!(!is_remote(&json!({ "isRemote": false }), "origin/local-name"));
        assert!(is_remote(&json!({}), "origin/main") && !is_remote(&json!({}), "release/2"));
    }

    #[test]
    fn tokens_hosts_and_checks_read_as_the_web_one_says_them() {
        assert_eq!(masked("ghp_abcdef123456"), "ghp***456");
        assert_eq!(in_repo("", "build/app.log").as_deref(), Some("build/app.log"));
        assert_eq!(in_repo("site", "site/build/app.log").as_deref(), Some("build/app.log"));
        assert_eq!(in_repo("site", "site").as_deref(), Some(""));
        assert_eq!(in_repo("site", "sites/x"), None, "outside the repo");
        assert_eq!(masked("abc"), "***");
        assert_eq!(
            pat_host(" HTTPS://GitLab.Example.com./group "),
            "gitlab.example.com"
        );
        assert_eq!(
            checked_text("target/", &json!({ "ignored": true, "tracked": false })),
            "target/ is ignored: git will not add it."
        );
        assert_eq!(
            checked_text("a", &json!({ "ignored": true, "tracked": true })),
            "a matches a pattern, but git already tracks it, so it stays in the repo."
        );
    }
}
