//! The Git Controller's other tabs and Commit's helpers, as the web one has them: Branches (switch, new from any,
//! merge into the current one, delete, asking again to delete one unmerged), Ignore (each `.gitignore` edited,
//! new ones made, and a path checked), Auth (the token and its server, by project or for every project), Review
//! (the AI's review of what's changed, kept by repo in `_aiReviews`), Run Before Commit (a project script run before
//! the commit, with its parameters' values kept in `_gitBeforeCommit`), and Write with AI for the message.

use super::{Confirm, Git, Incoming as Outer, Reload, Tab};
use crate::git_model::{self, Inclusion, ParamKind, ScriptParam};
use fabric_ui::{Ui, Variant};
use serde_json::{Map, Value, json};

pub(crate) enum Incoming {
    Branches {
        repo: String,
        result: Result<Value, String>,
    },
    /// A branch couldn't be deleted: its name and why (an unmerged one is asked about again).
    NotDeleted {
        branch: String,
        err: String,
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
        repo: String,
        result: Result<Value, String>,
    },
    Models(Vec<crate::ai::AiModel>),
    /// What saving a review as a page did.
    ReviewSaved(String, Variant),
}

#[derive(Default)]
pub(crate) struct State {
    pub branches: Option<Result<Value, String>>,
    pub ignores: Vec<String>,
    pub ignore_file: Option<String>,
    pub ignore_text: String,
    pub ignore_saved: Option<String>,
    pub new_ignore_folder: Option<String>,
    pub check_path: String,
    pub checked: Option<String>,
    pub token: String,
    pub token_host: String,
    pub token_global: bool,
    /// The project's scripts, to run before a commit.
    pub scripts: Vec<String>,
    /// The script chosen for this repo, its text read and its parameters.
    pub script: Option<(String, Option<Vec<ScriptParam>>)>,
    pub writing: bool,
    /// A review is being saved as a page (a second click would write a second page).
    pub saving_review: bool,
    pub review_scope_project: bool,
    pub review_focus: String,
    pub reviewing: bool,
    /// The AI providers' models, once read, and the one chosen for each integration.
    pub models: Option<Vec<crate::ai::AiModel>>,
    models_asked: bool,
    pub chosen: std::collections::BTreeMap<String, (String, String)>,
    /// Instructions for AI, for the commit message's row and the review's.
    pub instructions: crate::ai_instructions::Instructions,
}

/// A token shown hidden: its first and last three characters.
pub fn masked(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    if chars.len() <= 6 {
        return "*".repeat(chars.len());
    }
    format!(
        "{}***{}",
        chars[..3].iter().collect::<String>(),
        chars[chars.len() - 3..].iter().collect::<String>()
    )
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
        self.tabs.branches = None;
        self.tabs.ignore_file = None;
        self.tabs.ignore_saved = None;
        self.load_branches();
        self.load_ignores();
        self.load_scripts();
        self.load_token();
    }

    /// What a tab loads when it's opened.
    pub(super) fn tab_opened(&mut self) {
        if self.tab == Tab::Ignore {
            self.load_ignores();
        }
    }

    /// The tabs shown: Review only while its AI integration is on.
    pub(super) fn tabs_shown(&self) -> Vec<Tab> {
        let review = crate::ai::is_on(&self.app, "review");
        [
            Tab::Commit,
            Tab::Review,
            Tab::Branches,
            Tab::Ignore,
            Tab::Auth,
            Tab::Queue,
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
            Incoming::NotDeleted { branch, err } => {
                if err.contains("isn't merged") {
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
                    Err(err) => self.note = Some((err, Variant::Error)),
                }
            }
            Incoming::IgnoreText { repo, file, result } => {
                if Some(&repo) == self.repo.as_ref()
                    && self.tabs.ignore_file.as_deref() == Some(file.as_str())
                {
                    let text = result
                        .ok()
                        .and_then(|t| t.as_str().map(String::from))
                        .unwrap_or_default();
                    self.tabs.ignore_text = text.clone();
                    self.tabs.ignore_saved = Some(text);
                }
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
                self.tabs.writing = false;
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
                self.note = Some((text, variant));
            }
            Incoming::Review { repo, result } => {
                self.tabs.reviewing = false;
                match result {
                    Ok(markdown) => {
                        let mut reviews = self
                            .data("_aiReviews")
                            .as_object()
                            .cloned()
                            .unwrap_or_default();
                        reviews.insert(
                            repo,
                            json!({
                                "markdown": markdown.as_str().unwrap_or_default(),
                                "scope": if self.tabs.review_scope_project { "project" } else { "changes" },
                                "focus": self.tabs.review_focus,
                                "at": std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0),
                            }),
                        );
                        self.set_data(json!({ "_aiReviews": reviews }));
                    }
                    Err(err) if err == "Cancelled." => {}
                    Err(err) => self.note = Some((err, Variant::Error)),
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
                format!(
                    "Merge {branch} into the current branch ({})?",
                    current.unwrap_or_default()
                ),
                "",
                "Merge",
            ),
            Confirm::DeleteBranch(branch) if branch.starts_with("origin/") => (
                format!("Delete {branch} from the remote?"),
                "This removes the branch for everyone using this remote.",
                "Delete",
            ),
            Confirm::DeleteBranch(branch) => (format!("Delete the branch {branch}?"), "", "Delete"),
            Confirm::DeleteUnmerged(_, err) => (
                format!("Delete Unmerged Branch? {err}"),
                "Its commits can only be found again through Git's reflog, and only for a while.",
                "Delete Anyway",
            ),
            Confirm::NewBranch(base) => {
                (format!("Create a new branch from '{base}':"), "", "Create")
            }
            Confirm::DeleteToken => (
                if self.tabs.token_global {
                    String::from("Delete your global token?")
                } else {
                    String::from("Delete this project's token?")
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
            Confirm::DeleteBranch(branch) => self.delete_branch(&branch, false),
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
        let b = branch.to_string();
        self.call(
            "git_delete_branch",
            json!({ "repo": repo, "branch": branch, "force": force }),
            move |result| match result {
                Ok(message) => Outer::Done {
                    result: Ok(message.as_str().unwrap_or_default().to_string()),
                    reload: Reload::Branches,
                },
                Err(err) => Outer::Tab(Incoming::NotDeleted { branch: b, err }),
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
                ui.wrapped_label(err);
                return;
            }
            Some(Ok(b)) => b.clone(),
        };
        let pending = !self.changes.is_empty();
        let mut chosen: Option<Confirm> = None;
        let mut switch = None;
        for branch in branches["branches"].as_array().into_iter().flatten() {
            let name = branch["name"].as_str().unwrap_or_default().to_string();
            let current = branch["isCurrent"].as_bool().unwrap_or(false);
            ui.horizontal_wrapped(|ui| {
                ui.label(&if current {
                    format!("\u{2605} {name} (Active)")
                } else {
                    name.clone()
                });
                ui.weak(branch["updatedDate"].as_str().unwrap_or_default());
                if !current && crate::widgets::button(ui, &format!("Switch to {name}"), "info").clicked() {
                    switch = Some(name.clone());
                }
                if crate::widgets::button(ui, &format!("New from {name}"), "secondary").clicked() {
                    chosen = Some(Confirm::NewBranch(name.clone()));
                }
                if !current && crate::widgets::button(ui, &format!("Merge {name}"), "warning").clicked() {
                    chosen = Some(Confirm::Merge(name.clone()));
                }
                if !current && crate::widgets::button(ui, &format!("Delete {name}"), "danger").clicked() {
                    chosen = Some(Confirm::DeleteBranch(name.clone()));
                }
            });
        }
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

    fn ignore_ui(&mut self, ui: &mut Ui) {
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
        ui.horizontal_wrapped(|ui| {
            if !files.is_empty() && crate::widgets::select(ui, ".gitignore file", &mut at, &labels).changed() {
                if unsaved {
                    self.note = Some((
                        String::from("Save or revert your changes before choosing another file."),
                        Variant::Warning,
                    ));
                } else {
                    let file = files[at].clone();
                    self.read_ignore(&file);
                }
            }
            if ui.small_button("New .gitignore").clicked() {
                self.tabs.new_ignore_folder = match self.tabs.new_ignore_folder {
                    Some(_) => None,
                    None => Some(String::new()),
                };
            }
        });
        if let Some(mut folder) = self.tabs.new_ignore_folder.take() {
            let mut keep = true;
            ui.horizontal_wrapped(|ui| {
                ui.text_edit(&mut folder, "Folder");
                if crate::widgets::button(ui, "Create", "success").clicked() {
                    keep = false;
                    let folder = folder.trim().trim_matches('/').replace('\\', "/");
                    if unsaved {
                        self.note = Some((
                            String::from(
                                "Save or revert your changes before making another .gitignore.",
                            ),
                            Variant::Warning,
                        ));
                    } else if folder.split('/').any(|part| part == "..") {
                        self.note = Some((
                            String::from("A folder cannot be outside the repo."),
                            Variant::Error,
                        ));
                    } else {
                        let file = if folder.is_empty() {
                            String::from(".gitignore")
                        } else {
                            format!("{folder}/.gitignore")
                        };
                        // (Written only when it's saved)
                        self.tabs.ignore_file = Some(file);
                        self.tabs.ignore_text.clear();
                        self.tabs.ignore_saved = Some(String::new());
                    }
                }
            });
            if keep {
                self.tabs.new_ignore_folder = Some(folder);
            }
        }
        if self.tabs.ignore_saved.as_deref() == Some("") && self.tabs.ignore_text.is_empty() {
            ui.weak("This file is empty or not made yet. Save to write it.");
        }
        ui.text_edit_multiline(&mut self.tabs.ignore_text, "Patterns", 14);
        // Revert at the left edge, Save at the right
        let (revert, save) = crate::widgets::action_row(
            ui,
            |ui| {
                let revert = ui.add_enabled(unsaved, |ui| ui.small_button("Revert")).clicked();
                if unsaved {
                    crate::widgets::row_label(ui, "Not saved");
                }
                revert
            },
            &[crate::widgets::Action::new("Save", "primary").enabled(unsaved)],
        );
        if revert {
            self.tabs.ignore_text = self.tabs.ignore_saved.clone().unwrap_or_default();
        }
        {
            if save[0].clicked()
                && let (Some(file), Some(repo)) = (self.tabs.ignore_file.clone(), self.repo.clone())
            {
                self.tabs.ignore_saved = Some(self.tabs.ignore_text.clone());
                self.call(
                    "git_save_gitignore",
                    json!({ "repo": repo, "file": file, "contents": self.tabs.ignore_text }),
                    |result| Outer::Done {
                        result: result.map(|m| m.as_str().unwrap_or_default().to_string()),
                        reload: Reload::Changes,
                    },
                );
                self.load_ignores();
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.text_edit(&mut self.tabs.check_path, "Check a path");
            if ui.small_button("Check").clicked()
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
        });
        if let Some(checked) = &self.tabs.checked {
            ui.wrapped_label(checked);
        }
    }

    fn auth_ui(&mut self, ui: &mut Ui) {
        ui.heading("Authentication Settings");
        ui.wrapped_label("A personal access token (PAT) lets Task Proxy push and pull over https. It's only sent to the server named here, over https: github.com when none is.");
        let saved = if self.tabs.token_global {
            taskproxy::shell_view::app_value(&self.app, "git_pat")
        } else {
            self.data("git_pat")
        };
        let saved = saved.as_str().unwrap_or_default().to_string();
        ui.horizontal_wrapped(|ui| {
            let hint = if saved.is_empty() {
                String::from("Token")
            } else {
                masked(&saved)
            };
            ui.text_edit(&mut self.tabs.token, &hint);
            ui.text_edit(&mut self.tabs.token_host, "Server (github.com)");
            let mut scope = usize::from(self.tabs.token_global);
            if ui
                .push_id("scope", |ui| crate::widgets::select(ui, "Scope", &mut scope, &["Project Level", "Global Level"]))
                .changed()
            {
                self.tabs.token_global = scope == 1;
            }
        });
        // Delete Token at the left edge, Save Token at the right
        let (delete, save) = crate::widgets::action_row(
            ui,
            |ui| ui.add_enabled(!saved.is_empty(), |ui| crate::widgets::button(ui, "Delete Token", "danger")).clicked(),
            &[crate::widgets::Action::new("Save Token", "success").enabled(!self.tabs.token.trim().is_empty())],
        );
        if delete {
            self.confirm = Some(Confirm::DeleteToken);
        }
        if save[0].clicked() {
            self.save_token();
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
            self.call("patch_app_data", json!({ "patch": { "set": { "git_pat": token, "git_pat_host": host_value } }, "screen": "native-git" }), |result| Outer::Done {
                result: result.map(|_| String::from("PAT successfully saved to global scope.")),
                reload: Reload::Nothing,
            });
        } else {
            self.set_data(json!({ "git_pat": token, "git_pat_host": host_value }));
            self.note = Some((
                String::from("PAT successfully saved to project scope."),
                Variant::Success,
            ));
        }
        self.tabs.token.clear();
    }

    fn delete_token(&mut self) {
        if self.tabs.token_global {
            self.call("patch_app_data", json!({ "patch": { "set": { "git_pat": null, "git_pat_host": null } }, "screen": "native-git" }), |result| Outer::Done {
                result: result.map(|_| String::from("Global PAT successfully deleted.")),
                reload: Reload::Nothing,
            });
        } else {
            self.set_data(json!({ "git_pat": null, "git_pat_host": null }));
            self.note = Some((
                String::from("Project PAT successfully deleted."),
                Variant::Success,
            ));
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

    /// Write with AI for the commit message, while the git integration is on.
    pub(super) fn ai_message_ui(&mut self, ui: &mut Ui) {
        if !crate::ai::is_on(&self.app, "git") {
            return;
        }
        ui.horizontal_wrapped(|ui| {
            self.model_ui(ui, "git");
            let look = crate::ai_instructions::Look { busy: "Writing the message", ..crate::ai_instructions::WRITE };
            match crate::ai_instructions::action_ui(ui, &look, crate::ai_instructions::State::of(self.tabs.writing, false), &mut self.tabs.instructions, &self.app, &self.wake, "git") {
                Some(crate::ai_instructions::Pressed::Write) => self.write_message(),
                Some(crate::ai_instructions::Pressed::Cancel) => self.call(
                    "ai_cancel",
                    json!({ "requestId": "native-git-message" }),
                    |_| Outer::Wake,
                ),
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
        self.tabs.writing = true;
        let request = json!({
            "requestId": "native-git-message",
            "integration": "git",
            "model": model,
            "instructions": crate::ai::instructions_for(&self.app, "git"),
            "repo": repo,
            "files": files,
        });
        let (r, before) = (repo.clone(), self.message.clone());
        let path = taskproxy::shell_view::open_project(&self.app).map(|p| p.path.replace('\\', "/")).unwrap_or_default();
        self.call("ai_write", json!({ "request": request }), move |result| {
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
        ui.horizontal_wrapped(|ui| {
            let mut scope = usize::from(self.tabs.review_scope_project);
            if ui
                .segmented(
                    &mut scope,
                    &[
                        "The changes included for the next commit",
                        "The entire project",
                    ],
                )
                .changed()
            {
                self.tabs.review_scope_project = scope == 1;
            }
        });
        ui.text_edit_multiline(&mut self.tabs.review_focus, "What to look for this time", 3);
        ui.horizontal_wrapped(|ui| {
            self.model_ui(ui, "review");
            let look = crate::ai_instructions::Look { label: "Review", icon: "clipboard-check", busy: "Reviewing" };
            match crate::ai_instructions::action_ui(ui, &look, crate::ai_instructions::State::of(self.tabs.reviewing, false), &mut self.tabs.instructions, &self.app, &self.wake, "review") {
                Some(crate::ai_instructions::Pressed::Write) => self.review(),
                Some(crate::ai_instructions::Pressed::Cancel) => self.call(
                    "ai_cancel",
                    json!({ "requestId": "native-git-review" }),
                    |_| Outer::Wake,
                ),
                None => {}
            }
        });
        let report = self.data("_aiReviews")[repo.as_str()]["markdown"]
            .as_str()
            .map(String::from);
        if let Some(markdown) = report {
            ui.horizontal_wrapped(|ui| {
                ui.heading("Review");
                if ui.small_button("Copy").clicked() {
                    self.call("copy_text", json!({ "text": markdown }), |_| Outer::Wake);
                }
                if ui.add_enabled(!self.tabs.saving_review, |ui| crate::widgets::button(ui, "Save as Page", "success")).clicked() {
                    self.save_review(&repo);
                }
                if ui.small_button("Clear").clicked() {
                    let mut reviews = self
                        .data("_aiReviews")
                        .as_object()
                        .cloned()
                        .unwrap_or_default();
                    reviews.remove(&repo);
                    self.set_data(json!({ "_aiReviews": reviews }));
                }
            });
            let rich = fabric_ui::widgets::RichText::from_markdown(&markdown).selectable(true);
            ui.scroll_area("review", f32::INFINITY, |ui| {
                ui.rich_label(&rich);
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
        let at = report["at"].as_i64().and_then(chrono::DateTime::from_timestamp_millis).map(|d| d.with_timezone(&chrono::Local)).unwrap_or_else(chrono::Local::now);
        let page = git_model::review_page(&report, repo, &at.format("%-m/%-d/%Y").to_string());
        let id = uuid::Uuid::new_v4().to_string();
        let file = format!(".taskproxy/pages/{id}.md");
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let contents = taskproxy::services::page_format::write(&page);
            let saved = match taskproxy::commands::Args::new(json!({ "filePath": file, "contents": contents })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "save_page_file", args).await.map(|_| ()),
                Err(err) => Err(err),
            };
            let said = match saved {
                Err(err) => (format!("The review couldn't be saved: {err}"), Variant::Error),
                Ok(()) => match taskproxy::shell_view::open_project(&app).filter(|open| open.id == project.id) {
                    None => (format!("The review was saved as {file}, but another project was opened before it was added to the navigation."), Variant::Warning),
                    Some(open) => {
                        let nav = git_model::with_review(&open.navigation, &page.title, &id);
                        match taskproxy::shell_view::save_navigation(&app, &nav).await {
                            Ok(_) => (format!("Saved the review as {}, under {}.", page.title, git_model::REVIEWS_FOLDER), Variant::Success),
                            Err(err) => (format!("The review couldn't be added to the navigation: {err} The page itself was saved as {file}."), Variant::Error),
                        }
                    }
                },
            };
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
            self.note = Some((
                String::from(
                    "Include at least one changed file to review, or review the entire project.",
                ),
                Variant::Warning,
            ));
            return;
        }
        let Some(model) = self.ai_model("review") else {
            return;
        };
        self.tabs.reviewing = true;
        let request = json!({
            "requestId": "native-git-review",
            "model": model,
            "instructions": crate::ai::instructions_for(&self.app, "review"),
            "repo": repo,
            "scope": if self.tabs.review_scope_project { "project" } else { "changes" },
            "files": files,
            "focus": self.tabs.review_focus,
        });
        let r = repo.clone();
        self.call("ai_review", json!({ "request": request }), move |result| {
            Outer::Tab(Incoming::Review { repo: r, result })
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
        let mut picked = false;
        ui.horizontal_wrapped(|ui| {
            let look = fabric_ui::TileSelect { titles: Some(&titles), width_chars: Some(20.0), ..Default::default() };
            picked = crate::widgets::select_with(ui, "Run Before Commit", &mut at, &labels, &["xmark"], look).changed();
            for param in params.iter().flatten() {
                let label = if param.mandatory {
                    format!("{} (required)", param.name)
                } else {
                    param.name.clone()
                };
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
                        let mut at = param
                            .choices
                            .iter()
                            .position(|c| Some(c.as_str()) == value.as_str())
                            .unwrap_or(0);
                        let r = crate::widgets::select(ui, &label, &mut at, &choices);
                        value = Value::String(param.choices.get(at).cloned().unwrap_or_default());
                        r
                    }
                    _ => {
                        let mut text = value.as_str().unwrap_or_default().to_string();
                        let r = ui.text_edit(&mut text, &label);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_hosts_and_checks_read_as_the_web_one_says_them() {
        assert_eq!(masked("ghp_abcdef123456"), "ghp***456");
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
