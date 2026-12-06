//! The Terminal Manager's Write with AI, as the web script runner has it (`writeWithAi` in `wc/script-runner.js`,
//! with `app-ai-action`'s button): the model beside the button, what to write asked in a dialog, and the script shown
//! sent with it. The draft replaces the script, not saved, for the user to check, and isn't used when the script
//! changed or another was shown while it was written, so nothing typed meanwhile is lost.

use super::{Incoming, Terminals};
use fabric_ui::Ui;
use serde_json::json;

pub use crate::ai::AiModel;

/// The ask in the dialog, as the web runner's.
pub const ASK: &str = "What should the script do? Describe it, or how to change the script that is open.";

/// A request being written: the script it's for, and its text as sent.
#[derive(Clone, Debug, PartialEq)]
pub struct AiJob {
    pub id: String,
    pub key: Option<super::Key>,
    pub from: String,
}

#[derive(Default)]
pub struct AiState {
    /// What to write is being asked (the dialog is open), and what's typed there.
    pub asking: Option<String>,
    /// The model chosen beside the button, when one was: `(provider, model)`.
    pub chosen: Option<(String, String)>,
    /// The models the providers have, once read.
    pub models: Option<Vec<AiModel>>,
    loading: bool,
    pub job: Option<AiJob>,
    /// Why it couldn't write, or that the draft isn't saved yet.
    pub note: Option<(String, &'static str)>,
    /// The project is being asked to be trusted, for a provider that runs in its folder.
    pub trust: bool,
    /// The Instructions for AI button and its dialog, for the Scripts integration.
    pub instructions: crate::ai_instructions::Instructions,
}

/// What is asked, and the script it is about, as the web runner sends them: the script in a fence longer than any run
/// of backticks in it, so it can't end its own fence.
pub fn prompt(file: &str, text: &str, asked: &str) -> (String, String) {
    if text.trim().is_empty() {
        let context = if file.is_empty() { String::new() } else { format!("The script will be saved as {file}.") };
        return (asked.to_string(), context);
    }
    let longest = text.split(|c| c != '`').map(str::len).max().unwrap_or(0);
    let fence = "`".repeat(longest.max(2) + 1);
    let named = if file.is_empty() { String::new() } else { format!(", {file}") };
    (format!("{asked}\n\nReply with the whole script as it should be."), format!("The script now{named}:\n\n{fence}powershell\n{text}\n{fence}"))
}

impl Terminals {
    fn ai_model(&self) -> Option<AiModel> {
        crate::ai::pick(&self.app, self.ai.models.as_deref()?, self.ai.chosen.as_ref(), "scripts")
    }

    fn load_ai_models(&mut self) {
        if self.ai.loading {
            return;
        }
        self.ai.loading = true;
        self.call("ai_settings", json!({}), |result| Some(Incoming::AiModels(result.map(|view| crate::ai::models_of(&view)))));
    }

    pub(super) fn ai_models_read(&mut self, result: Result<Vec<AiModel>, String>) {
        self.ai.loading = false;
        match result {
            Ok(models) => self.ai.models = Some(models),
            Err(err) => {
                self.ai.models = Some(Vec::new());
                self.ai.note = Some((format!("Your AI providers couldn't be read: {err}"), "warning"));
            }
        }
    }

    fn project_trusted(&self) -> bool {
        let Some(project) = taskproxy::shell_view::open_project(&self.app) else { return false };
        taskproxy::shell_view::app_value(&self.app, "app-trusted-projects")
            .as_array()
            .is_some_and(|trusted| trusted.iter().any(|known| known.as_str() == Some(project.path.as_str())))
    }

    /// Sends the script shown, with what was asked, to the model chosen.
    pub fn write_with_ai(&mut self, asked: &str) {
        let asked = asked.trim().to_string();
        if asked.is_empty() || self.runner.read_only || self.ai.job.is_some() {
            return;
        }
        let Some(model) = self.ai_model() else {
            self.ai.note = Some((String::from("Choose a model to write with. Models come from the AI providers set up in Settings, under AI."), "warning"));
            return;
        };
        // A provider that runs in the project's folder can be steered by the project's own files, so it asks first.
        if model.command && !self.project_trusted() {
            self.ai.trust = true;
            self.ai.asking = Some(asked);
            return;
        }
        let from = self.runner.text.clone();
        let file = self.runner.key.as_ref().map(|k| k.1.clone()).unwrap_or_default();
        let (request, context) = prompt(&file, &from, &asked);
        let id = format!("ai-native-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|since| since.as_nanos()).unwrap_or_default());
        self.ai.job = Some(AiJob { id: id.clone(), key: self.runner.key.clone(), from });
        self.ai.note = None;
        let request = json!({
            "requestId": id,
            "integration": "scripts",
            "model": { "provider": model.provider, "model": model.model },
            "instructions": crate::ai::instructions_for(&self.app, "scripts"),
            "request": request,
            "context": context,
        });
        self.call("ai_write", json!({ "request": request }), move |result| {
            Some(Incoming::Written { id, result: result.map(|draft| draft.as_str().unwrap_or_default().to_string()) })
        });
    }

    /// Stops the request being written; what it would have written is never used.
    pub fn cancel_ai(&mut self) {
        if let Some(job) = self.ai.job.take() {
            self.quiet("ai_cancel", json!({ "requestId": job.id }));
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

    /// Puts a draft that came back in the script, unsaved, when it's still the script it was asked for, as it was.
    pub fn use_draft(&mut self, job: AiJob, result: Result<String, String>) {
        let draft = match result {
            Ok(draft) => draft,
            Err(err) => {
                if err != "Cancelled." {
                    self.ai.note = Some((err, "warning"));
                }
                return;
            }
        };
        if self.runner.key != job.key || self.runner.read_only {
            return;
        }
        if self.runner.text != job.from {
            self.ai.note = Some((String::from("The script changed while AI was writing, so the draft wasn't used, to keep your changes. Write with AI again to start from the script as it is now."), "warning"));
            return;
        }
        if draft.trim().is_empty() {
            self.ai.note = Some((String::from("The AI answer was empty, so the script was left as it was. Try again, or with another model."), "warning"));
            return;
        }
        self.runner.text = draft.replace("\r\n", "\n");
        if self.runner.key.as_ref().is_some_and(|k| k.1 == "live") {
            self.live = self.runner.text.clone();
        }
        self.ai.note = Some((String::from("Not saved yet. Check the script, then Save it."), "warning"));
    }

    /// The model and Write with AI (Cancel while it writes), in the runner's button row, while the Scripts
    /// integration is on in Settings.
    pub(super) fn ai_button_ui(&mut self, ui: &mut Ui) {
        if !crate::ai::is_on(&self.app, "scripts") {
            return;
        }
        let Some(models) = self.ai.models.clone() else {
            self.load_ai_models();
            return;
        };
        let current = self.ai_model();
        let mut chosen = current.as_ref().and_then(|c| models.iter().position(|m| m == c)).unwrap_or(0);
        let labels: Vec<&str> = models.iter().map(|m| m.label.as_str()).collect();
        if !labels.is_empty() && ui.combo("AI model", &mut chosen, &labels).changed()
            && let Some(model) = models.get(chosen)
        {
            self.ai.chosen = Some((model.provider.clone(), model.model.clone()));
        }
        // Write with AI, Cancel while it writes, then Instructions for AI, as the web row has them
        let busy = self.ai.job.is_some();
        match crate::ai_instructions::action_ui(ui, &crate::ai_instructions::WRITE, crate::ai_instructions::State::of(busy, false), &mut self.ai.instructions, &self.app, &self.wake, "scripts") {
            Some(crate::ai_instructions::Pressed::Write) => {
                if current.is_none() {
                    self.ai.note = Some((String::from("Choose a model to write with. Models come from the AI providers set up in Settings, under AI."), "warning"));
                } else if self.ai.asking.is_none() {
                    self.ai.asking = Some(String::new());
                }
            }
            Some(crate::ai_instructions::Pressed::Cancel) => self.cancel_ai(),
            None => {}
        }
    }

    /// What Write with AI said, the question asked before writing, and trusting the project for a provider that runs
    /// in its folder.
    pub(super) fn ai_note_ui(&mut self, ui: &mut Ui) {
        if let Some((note, variant)) = self.ai.note.clone()
            && crate::widgets::alert(ui, &note, variant, true)
        {
            self.ai.note = None;
        }
        if self.ai.trust {
            let name = self.ai_model().map(|m| m.label).unwrap_or_default();
            crate::widgets::alert(ui, &format!("{name} runs as a command in this project's folder, where the project's own files, such as its settings for that tool, can change what it does, with everything your user account can do. Only continue if you trust this project."), "warning", false);
            let (cancel, trust) = crate::widgets::action_row(ui, |ui| crate::widgets::button(ui, "Cancel", "secondary").clicked(), &[crate::widgets::Action::new("Trust Project & Continue", "primary")]);
            let trust = trust[0].clicked();
            if cancel {
                self.ai.trust = false;
                self.ai.asking = None;
            }
            if trust {
                self.ai.trust = false;
                let asked = self.ai.asking.take().unwrap_or_default();
                self.trust_project_then_write(asked);
            }
            return;
        }
        let Some(mut asked) = self.ai.asking.clone() else { return };
        let mut open = true;
        let (mut write, mut cancelled) = (false, false);
        ui.dialog(&mut open, "Write with AI", |ui| {
            ui.wrapped_label(ASK);
            ui.text_edit_multiline(&mut asked, ASK, 5);
            let (cancel, written) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Cancel"), &[crate::widgets::Action::new("Write with AI", "primary")]);
            cancelled = cancel;
            // (Only spaces asks for nothing, so the dialog stays open)
            write = written[0].clicked() && !asked.trim().is_empty();
        });
        self.ai.asking = (open && !cancelled).then_some(asked.clone());
        if write {
            self.ai.asking = None;
            self.write_with_ai(&asked);
        }
    }

    /// Trusts the open project, then writes what was asked.
    fn trust_project_then_write(&mut self, asked: String) {
        let Some(project) = taskproxy::shell_view::open_project(&self.app) else { return };
        let mut trusted = taskproxy::shell_view::app_value(&self.app, "app-trusted-projects").as_array().cloned().unwrap_or_default();
        if !trusted.iter().any(|known| known.as_str() == Some(project.path.as_str())) {
            trusted.push(serde_json::Value::String(project.path));
        }
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        // (Written once the trust is saved, so the provider's check sees it)
        taskproxy::app::spawn(async move {
            let result = match taskproxy::commands::Args::new(json!({ "patch": { "set": { "app-trusted-projects": trusted } }, "screen": "native-terminals" })) {
                Ok(args) => taskproxy::commands::from_window(&app, super::WINDOW, "patch_app_data", args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(match result {
                    Ok(_) => Incoming::AiTrusted(asked),
                    Err(err) => Incoming::Note(err, fabric_ui::Variant::Warning),
                });
            }
            wake();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_is_sent_in_a_fence_it_cant_end_and_an_empty_one_says_where_it_will_be_saved() {
        let (request, context) = prompt("build.ps1", "Write-Host ```hi```", "Add a param");
        assert_eq!(request, "Add a param\n\nReply with the whole script as it should be.");
        assert_eq!(context, "The script now, build.ps1:\n\n````powershell\nWrite-Host ```hi```\n````");
        assert_eq!(prompt("a.ps1", " ", "Start it"), (String::from("Start it"), String::from("The script will be saved as a.ps1.")));
        assert_eq!(prompt("", "", "Start it").1, "");
    }
}
