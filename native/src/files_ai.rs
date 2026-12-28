//! Files' Write with AI, as the web Files has it (`writeWithAi` in `wc/file-explorer.js`): the file shown is sent
//! with what the user asked, and the draft that comes back replaces its text as one undoable edit, not saved, for the
//! user to check. A draft goes to the file it was asked for, whichever is shown when it arrives, and isn't used when
//! the file changed while it was written, so nothing typed meanwhile is lost. A PowerShell script is written with the
//! instructions for scripts, any other text file with those for files.

use super::{DRAFT_DELAY, Files, Incoming, Place};
use fabric_ui::Ui;
use fabric_ui::widgets::code_editor::{Change, Pos};
use serde_json::json;
use std::time::Instant;

pub use crate::ai::{AiModel, models_of};

/// A request being written: the file it is for, and the file as it was sent.
#[derive(Clone, Debug, PartialEq)]
pub struct AiJob {
    pub id: String,
    pub project: String,
    pub path: String,
    /// The text sent, which the file must still have for the draft to be used.
    pub from: String,
    /// The file as saved, and its hash, for a draft kept for a tab closed meanwhile.
    pub saved: String,
    pub hash: String,
}

#[derive(Default)]
pub struct AiState {
    /// What the user asked for.
    pub asked: String,
    /// The model chosen in the picker, when one was: `(provider, model)`.
    pub chosen: Option<(String, String)>,
    /// The models the providers have, once read.
    pub models: Option<Vec<AiModel>>,
    loading: bool,
    pub job: Option<AiJob>,
    /// The project is being asked to be trusted, for a provider that runs in its folder.
    pub trust: bool,
    /// Write once the project is trusted.
    pub(super) after_trust: bool,
    /// Instructions for AI, for the file's integration.
    pub instructions: crate::ai_instructions::Instructions,
    /// A problem's Fix with AI: written once its file is open and shown, `(path, what's asked)`.
    pub fix: Option<(String, String)>,
}

/// Which instructions a file is written with: those for scripts, or those for files.
pub fn integration(path: &str) -> &'static str {
    if path.to_lowercase().ends_with(".ps1") {
        "scripts"
    } else {
        "files"
    }
}

/// What is asked, and the file it is about, as the web Files sends them: the file in a fence longer than any run of
/// backticks in it, so it can't end its own fence.
/// The most of a file's problems whose fixes are asked for at once.
const MOST_FIXES_ASKED: usize = 50;

/// What Fix with AI asks for one problem: that problem fixed, and nothing else changed.
pub fn fix_one_asked(place: &Place) -> String {
    let (severity, message) = place.text.split_once('\u{1}').unwrap_or(("error", place.text.as_str()));
    format!(
        "Fix only this {severity} at line {}, column {}: {message}\n\nChange nothing else: leave every other line as it is, other problems included.",
        place.line + 1,
        place.ch + 1
    )
}

/// What Fix All with AI asks for a file: each of its problems fixed.
pub fn fix_all_asked(list: &[Place]) -> String {
    let each: Vec<String> = list
        .iter()
        .map(|place| {
            let (severity, message) = place.text.split_once('\u{1}').unwrap_or(("error", place.text.as_str()));
            format!("- Line {}, column {}, {severity}: {message}", place.line + 1, place.ch + 1)
        })
        .collect();
    format!("Fix these problems:\n{}\n\nChange only what fixing them needs.", each.join("\n"))
}

pub fn prompt(path: &str, text: &str, asked: &str) -> (String, String) {
    if text.trim().is_empty() {
        return (
            asked.to_string(),
            format!("The file is {path}, and it is empty."),
        );
    }
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    let language = if integration(path) == "scripts" {
        "powershell"
    } else {
        ""
    };
    (
        format!("{asked}\n\nReply with the whole file as it should be."),
        format!("The file {path} now:\n\n{fence}{language}\n{text}\n{fence}"),
    )
}

impl Files {
    /// The model a request goes to: the one chosen, or the integration's default, when the providers still have it.
    fn ai_model(&self, integration: &str) -> Option<AiModel> {
        crate::ai::pick(
            &self.app,
            self.ai.models.as_deref()?,
            self.ai.chosen.as_ref(),
            integration,
        )
    }

    fn load_ai_models(&mut self) {
        if self.ai.loading {
            return;
        }
        self.ai.loading = true;
        self.call("ai_settings", json!({}), |result| {
            Incoming::AiModels(result.map(|view| models_of(&view)))
        });
    }

    pub(super) fn ai_models_read(&mut self, result: Result<Vec<AiModel>, String>) {
        self.ai.loading = false;
        match result {
            Ok(models) => self.ai.models = Some(models),
            Err(err) => {
                self.ai.models = Some(Vec::new());
                self.note = Some(format!("Your AI providers couldn't be read: {err}"));
            }
        }
    }

    fn project_trusted(&self) -> bool {
        taskproxy::shell_view::open_project_trusted(&self.app)
    }

    /// A problem's Fix with AI: its file opened at the problem, then written with AI asked to fix it.
    pub fn fix_with_ai(&mut self, place: Place) {
        let asked = fix_one_asked(&place);
        self.ai.fix = Some((place.path.clone(), asked));
        self.go_to_place(place);
        self.fix_when_open();
    }

    /// Writes the file at `path` with AI, asked to fix every problem the language servers found in it.
    pub fn fix_all_with_ai(&mut self, path: &str) {
        let Some(list) = self.problems.get(path).filter(|l| !l.is_empty()).cloned() else { return };
        self.ai.fix = Some((path.to_string(), fix_all_asked(&list)));
        self.go_to_place(list[0].clone());
        self.fix_when_open();
    }

    /// Asks the file's language server, when it has fixes, which of the file's problems it can fix, and whether it
    /// has a Fix All; answers for problems since replaced are let go.
    pub(super) fn ask_fixes(&mut self, path: &str) {
        let fixes = self.fixes.entry(path.to_string()).or_default();
        fixes.generation += 1;
        fixes.each.clear();
        fixes.all = None;
        let generation = fixes.generation;
        let offers = self.tabs.iter().find(|tab| tab.path == path).and_then(|tab| tab.lsp.as_ref())
            .is_some_and(|s| s["state"] == "running" && s["features"].as_array().is_some_and(|f| f.iter().any(|f| f == "codeActions")));
        let list = self.problems.get(path).cloned().unwrap_or_default();
        if !offers || list.is_empty() {
            return;
        }
        for place in list.iter().take(MOST_FIXES_ASKED) {
            let at: super::ProblemKey = (place.line, place.ch, place.text.clone());
            let p = path.to_string();
            let args = json!({ "path": path, "kind": "codeActions", "line": place.line, "ch": place.ch, "extra": { "endLine": place.end_line, "endCh": place.end_ch } });
            self.call("lsp_request", args, move |result| Incoming::FixFound {
                path: p, generation, at: Some(at),
                title: result.ok().and_then(|found| found["actions"][0]["title"].as_str().map(String::from)),
            });
        }
        let p = path.to_string();
        self.call("lsp_request", json!({ "path": path, "kind": "fixAll", "line": 0, "ch": 0, "extra": null }), move |result| Incoming::FixFound {
            path: p, generation, at: None,
            title: result.ok().and_then(|found| found["title"].as_str().map(String::from)),
        });
    }

    /// Makes the language server's fix for `place` (`title`, the one offered), asked again for the text as it is
    /// now; the edits go in unsaved, for the user to check.
    pub fn fix_problem(&mut self, place: &Place, title: &str) {
        let revisions = self.open_revisions();
        let args = json!({ "path": place.path, "kind": "codeActions", "line": place.line, "ch": place.ch, "extra": { "endLine": place.end_line, "endCh": place.end_ch } });
        let title = title.to_string();
        self.call("lsp_request", args, move |result| match result {
            Ok(found) => {
                let actions = found["actions"].as_array().cloned().unwrap_or_default();
                match actions.iter().find(|a| a["title"] == title.as_str()).or(actions.first()) {
                    Some(action) => Incoming::RenameEdits {
                        files: action["files"].as_object().cloned().unwrap_or_default(),
                        revisions,
                        fix: Some(action["title"].as_str().unwrap_or("Fix").to_string()),
                    },
                    None => Incoming::Failed(String::from("The language server has no fix for that problem now.")),
                }
            }
            Err(err) => Incoming::Failed(err),
        });
    }

    /// Makes the language server's Fix All in the file at `path`, for its text as it is now, unsaved.
    pub fn fix_all(&mut self, path: &str) {
        let revisions = self.open_revisions();
        self.call("lsp_request", json!({ "path": path, "kind": "fixAll", "line": 0, "ch": 0, "extra": null }), move |result| match result {
            Ok(found) if found.is_object() => Incoming::RenameEdits {
                files: found["files"].as_object().cloned().unwrap_or_default(),
                revisions,
                fix: Some(found["title"].as_str().unwrap_or("Fix All").to_string()),
            },
            Ok(_) => Incoming::Failed(String::from("The language server has nothing to fix all at once now.")),
            Err(err) => Incoming::Failed(err),
        });
    }

    /// The open files' texts' revisions, which edits worked out now are for.
    fn open_revisions(&self) -> std::collections::HashMap<String, u64> {
        self.tabs.iter().filter_map(|tab| Some((tab.path.clone(), tab.editor.as_ref()?.revision()))).collect()
    }

    /// Writes the fix asked for once its file is open and shown.
    pub fn fix_when_open(&mut self) {
        let Some((path, _)) = &self.ai.fix else { return };
        let shown = self.active.and_then(|at| self.tabs.get(at)).is_some_and(|tab| tab.path == *path && tab.editor.is_some());
        if !shown {
            return;
        }
        let Some((_, asked)) = self.ai.fix.take() else { return };
        self.ai.asked = asked;
        self.write_with_ai();
    }

    /// Sends the file shown, with what was asked, to the model chosen.
    pub fn write_with_ai(&mut self) {
        let Some(at) = self.active.filter(|at| *at < self.tabs.len()) else {
            return;
        };
        let Some(project) = self.project.clone() else {
            return;
        };
        let asked = self.ai.asked.trim().to_string();
        if asked.is_empty() {
            self.note = Some(String::from("Say what to write first."));
            return;
        }
        let tab = &self.tabs[at];
        let Some(editor) = tab.editor.as_ref() else {
            self.note = Some(String::from("Open a text file to write it with AI."));
            return;
        };
        let path = tab.path.clone();
        let integration = integration(&path);
        let Some(model) = self.ai_model(integration) else {
            self.note = Some(String::from(
                "Set up an AI provider in Settings' AI tab first.",
            ));
            return;
        };
        // A provider that runs in the project's folder can be steered by the project's own files, so it asks first,
        // as the web side does.
        if model.command && !self.project_trusted() {
            self.ai.trust = true;
            return;
        }
        let from = editor.text();
        let (request, context) = prompt(&path, &from, &asked);
        let id = format!(
            "ai-native-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|since| since.as_nanos())
                .unwrap_or_default()
        );
        self.ai.job = Some(AiJob {
            id: id.clone(),
            project,
            path,
            from,
            saved: tab.saved.clone(),
            hash: tab.hash.clone(),
        });
        self.note = None;
        let request = json!({
            "requestId": id,
            "integration": integration,
            "model": { "provider": model.provider, "model": model.model },
            "instructions": crate::ai::instructions_for(&self.app, integration),
            "request": request,
            "context": context,
        });
        self.call("ai_write", json!({ "request": request }), move |result| {
            Incoming::Written {
                id,
                result: result.map(|draft| draft.as_str().unwrap_or_default().to_string()),
            }
        });
    }

    /// Stops the request being written; what it would have written is never used.
    pub fn cancel_ai(&mut self) {
        if let Some(job) = self.ai.job.take() {
            self.call("ai_cancel", json!({ "requestId": job.id }), |_| {
                Incoming::Wake
            });
            self.note = Some(String::from("Cancelled writing with AI."));
        }
    }

    /// Trusts the project, then writes.
    pub fn trust_and_write(&mut self) {
        self.ai.trust = false;
        self.ai.after_trust = true;
        self.trust_project();
    }

    pub(super) fn after_trust(&mut self) {
        if std::mem::take(&mut self.ai.after_trust) {
            self.write_with_ai();
        }
    }

    pub(super) fn written(&mut self, id: String, result: Result<String, String>) {
        if self.ai.job.as_ref().is_none_or(|job| job.id != id) {
            return;
        }
        if let Some(job) = self.ai.job.take() {
            self.use_draft(job, result);
        }
    }

    /// Puts a draft that came back in its file: in its tab as one undoable edit, or kept with the file's drafts when
    /// its tab was closed meanwhile.
    pub fn use_draft(&mut self, job: AiJob, result: Result<String, String>) {
        let draft = match result {
            Ok(draft) => draft,
            Err(err) => {
                self.note = Some(err);
                return;
            }
        };
        if draft.trim().is_empty() {
            self.note = Some(String::from(
                "The AI answer was empty, so the file was left as it was. Try again, or with another model.",
            ));
            return;
        }
        if self.project.as_deref() != Some(job.project.as_str()) {
            self.note = Some(format!(
                "Another project was opened while AI wrote {}, so its draft wasn't kept.",
                job.path
            ));
            return;
        }
        let text = draft.replace("\r\n", "\n");
        let name = job.path.rsplit('/').next().unwrap_or(&job.path).to_string();
        let changed = format!(
            "{name} changed while AI was writing, so the draft wasn't used, to keep your changes. Write with AI again to start from the file as it is now."
        );
        if let Some(tab) = self.tab_mut(&job.path)
            && let Some(editor) = tab.editor.as_mut()
        {
            if editor.text() != job.from {
                self.note = Some(changed);
                return;
            }
            let last = editor.line_count().saturating_sub(1);
            let end = Pos::new(last, editor.line(last).map(str::len).unwrap_or(0));
            editor.apply_edit(
                vec![Change::new(Pos::new(0, 0), end, text)],
                Vec::new(),
                0.0,
            );
            tab.dirty = editor.text() != tab.saved;
        } else {
            // Closed meanwhile: the draft waits with the file's other changes, for when it opens again.
            let now = self
                .drafts
                .get(&job.path)
                .and_then(|kept| kept["text"].as_str());
            if now.is_some_and(|now| now != job.from) {
                self.note = Some(changed);
                return;
            }
            self.drafts.insert(
                job.path.clone(),
                json!({ "text": text, "saved": job.saved, "hash": job.hash }),
            );
        }
        self.note = Some(String::from(
            "Written with AI, and not saved yet. Check it, then Save it, or Revert.",
        ));
        self.unsynced = Some(Instant::now());
        self.wake_after(DRAFT_DELAY);
    }

    /// The row to write the file shown with AI, when its integration is on in Settings.
    pub(super) fn ai_ui(&mut self, ui: &mut Ui, at: usize) {
        let path = self.tabs[at].path.clone();
        let integration = integration(&path);
        if !crate::ai::is_on(&self.app, integration)
            || self.tabs[at]
                .editor
                .as_ref()
                .is_none_or(|editor| editor.read_only)
        {
            return;
        }
        let Some(models) = self.ai.models.clone() else {
            self.load_ai_models();
            return;
        };
        if models.is_empty() {
            ui.weak("Set up an AI provider in Settings' AI tab to write files with AI.");
            return;
        }
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        let hint = if integration == "scripts" {
            String::from("What should the script do? Describe it, or how to change it.")
        } else {
            format!("What should change in {name}? Describe it.")
        };
        let current = self.ai_model(integration);
        let mut chosen = current
            .as_ref()
            .and_then(|current| models.iter().position(|model| model == current))
            .unwrap_or(0);
        let labels: Vec<&str> = models.iter().map(|model| model.label.as_str()).collect();
        let mut write = false;
        let mut cancel = false;
        ui.horizontal_wrapped(|ui| {
            ui.text_edit(&mut self.ai.asked, &hint);
            if ui.combo("Model", &mut chosen, &labels).changed()
                && let Some(model) = models.get(chosen)
            {
                self.ai.chosen = Some((model.provider.clone(), model.model.clone()));
            }
            let (busy, other) = match &self.ai.job {
                Some(job) => (job.path == path, (job.path != path).then(|| job.path.clone())),
                None => (false, None),
            };
            // (One file is written at a time: another's waits until it's done)
            match crate::ai_instructions::action_ui(ui, &crate::ai_instructions::WRITE, crate::ai_instructions::State::of(busy, other.is_some()), &mut self.ai.instructions, &self.app, &self.wake, integration) {
                Some(crate::ai_instructions::Pressed::Write) => write = true,
                Some(crate::ai_instructions::Pressed::Cancel) => cancel = true,
                None => {}
            }
            if let Some(other) = other {
                ui.weak(&format!("Writing {other} with AI…"));
            }
        });
        if cancel {
            self.cancel_ai();
        }
        if write {
            self.write_with_ai();
        }
        if self.ai.trust {
            let provider = current.map(|model| model.label).unwrap_or_default();
            // Asked in a dialog: Cancel at the left, the action at the right
            let mut open = true;
            let project = crate::trust::project_name(&self.app);
            let answer = crate::layout::DialogForm::new("Trust This Project?", &[crate::widgets::Action::new("Trust Project & Continue", "primary")]).width(520.0).show(ui, &mut open, |ui| {
                ui.wrapped_label(&format!("{provider} runs as a command in {project}'s folder, where the project's own files, such as its settings for that tool, can change what it does, with everything your user account can do. Only continue if you trust {project}."));
            });
            if answer.cancelled {
                self.ai.trust = false;
            }
            if answer.pressed == Some(0) {
                self.trust_and_write();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_sent_in_a_fence_it_cant_end_and_an_empty_one_is_named() {
        let (request, context) = prompt("tools/build.ps1", "Write-Host ```hi```", "Add a param");
        assert_eq!(
            request,
            "Add a param\n\nReply with the whole file as it should be."
        );
        assert_eq!(
            context,
            "The file tools/build.ps1 now:\n\n````powershell\nWrite-Host ```hi```\n````"
        );
        let (_, context) = prompt("a.rs", "fn a() {}", "x");
        assert_eq!(context, "The file a.rs now:\n\n```\nfn a() {}\n```");
        assert_eq!(
            prompt("notes.md", "  \n", "Start it"),
            (
                String::from("Start it"),
                String::from("The file is notes.md, and it is empty.")
            )
        );
    }

    #[test]
    fn models_come_from_each_provider_without_those_hidden() {
        let view = json!({ "providers": [
            { "id": "p1", "name": "Claude Code", "kind": "command", "hidden": ["haiku"],
              "models": [{ "id": "opus", "name": "Opus" }, { "id": "haiku", "name": "Haiku" }] },
            { "id": "p2", "name": "Ollama", "kind": "openAi", "models": [{ "id": "qwen", "name": "" }] },
        ] });
        assert_eq!(
            models_of(&view),
            vec![
                AiModel {
                    provider: "p1".into(),
                    model: "opus".into(),
                    label: "Claude Code: Opus".into(),
                    command: true
                },
                AiModel {
                    provider: "p2".into(),
                    model: "qwen".into(),
                    label: "Ollama: qwen".into(),
                    command: false
                },
            ]
        );
    }
}
