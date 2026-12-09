//! A page segment's Write with AI, as the web segment editor has it (`writeWithAi` in `wc/markdown-segment.js`): the
//! whole page is sent as context with a marker where the part goes, and the draft replaces the segment's text in its
//! editor, unsaved, for the user to check. It isn't used when the segment changed while it was written (what was
//! typed meanwhile is kept), when its editor was closed, or when it would break the page (a segment marker in it).

use super::{Incoming, Pages, kind_of, segment_of};
use crate::ai::{AiModel, models_of};
use fabric_ui::Ui;
use serde_json::{Value, json};

const MARKER: &str = "[THE PART TO WRITE]";

/// A segment being written: which page and segment, and the segment as it was sent.
#[derive(Clone, Debug, PartialEq)]
pub struct AiJob {
    pub id: String,
    pub page: String,
    pub at: usize,
    pub from: String,
}

#[derive(Default)]
pub struct AiState {
    /// What the user asked for, by segment.
    pub asked: String,
    pub chosen: Option<(String, String)>,
    pub models: Option<Vec<AiModel>>,
    loading: bool,
    pub job: Option<AiJob>,
    /// The project is being asked to be trusted, for a provider that runs in its folder; then write.
    pub trust: Option<usize>,
    /// The page whose segment is written once the project is trusted (another page shown by then is left alone).
    pub trusting: Option<String>,
    /// What the last request did, by its segment.
    pub note: Option<(usize, String, &'static str)>,
    /// Instructions for AI, for the page bar's row and each segment's.
    pub instructions: crate::ai_instructions::Instructions,
}

/// What is asked and the page around the part, as the web segment editor sends them.
pub fn prompt(segments: &[String], at: usize, title: &str, asked: &str) -> (String, String) {
    let page: Vec<String> = segments.iter().enumerate().map(|(i, s)| if i == at { MARKER.to_string() } else { s.clone() }).filter(|s| !s.trim().is_empty()).collect();
    let named = if title.is_empty() { String::new() } else { format!(", \"{title}\"") };
    let context = format!("The page{named}, with {MARKER} where the part goes:\n\n{}", page.join("\n\n"));
    let (kind, current) = kind_of(&segments[at]);
    let heading = (1..=6).contains(&kind);
    let what = if heading { "It is a heading: reply with the heading text only, on one line." } else { "Reply with the markdown for that part only, without the <webui-page-segment> tags around it." };
    let now = if current.trim().is_empty() { String::new() } else { format!("\n\nWhat the part says now:\n\n{current}") };
    (format!("{asked}\n\n{what}{now}"), context)
}

/// The segment a draft makes, or why it can't be used.
pub fn draft_segment(segment: &str, draft: &str) -> Result<String, &'static str> {
    let (kind, _) = kind_of(segment);
    let text = unwrap(draft);
    let line = text.lines().map(|l| l.trim_start_matches('#').trim()).find(|l| !l.is_empty());
    let heading = (1..=6).contains(&kind);
    if text.trim().is_empty() || (heading && line.is_none()) {
        return Err("The AI answer was empty, so this part was left as it was. Try again, or with another model.");
    }
    let lower = text.to_lowercase();
    if lower.contains("<webui-page-segment") || lower.contains("</webui-page-segment") || lower.contains("<!-- segment -->") {
        return Err("The AI answer held page segment markers, which would break the page when saved, so this part was left as it was. Try again, or with another model.");
    }
    Ok(if heading { segment_of(kind, line.unwrap_or_default()) } else { segment_of(0, &text) })
}

/// An answer wrapped whole in `<webui-page-segment>` tags, without them.
fn unwrap(text: &str) -> String {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?is)^\s*<webui-page-segment\b[^>]*>(.*)</webui-page-segment>\s*$").expect("pattern"));
    let re = &*RE;
    match re.captures(text) {
        Some(inner) if !inner[1].to_lowercase().contains("webui-page-segment") => inner[1].trim().to_string(),
        _ => text.to_string(),
    }
}

impl Pages {
    pub(super) fn load_ai_models(&mut self) {
        if self.ai.loading {
            return;
        }
        self.ai.loading = true;
        self.call("ai_settings", json!({}), |result| Some(Incoming::AiModels(result.map(|view| models_of(&view)))));
    }

    pub(super) fn ai_models_read(&mut self, result: Result<Vec<AiModel>, String>) {
        self.ai.loading = false;
        self.ai.models = Some(result.unwrap_or_default());
    }

    fn trusted(&self) -> bool {
        let Some(project) = taskproxy::shell_view::open_project(&self.app) else { return false };
        taskproxy::shell_view::app_value(&self.app, "app-trusted-projects").as_array().is_some_and(|t| t.iter().any(|k| k.as_str() == Some(project.path.as_str())))
    }

    /// Sends segment `at` with what was asked.
    pub fn write_with_ai(&mut self, at: usize) {
        // (A segment gone meanwhile, as after trusting the project or opening another page, is left alone)
        let Some(l) = self.loaded.as_ref().filter(|l| at < l.now.segments.len()) else { return };
        let asked = self.ai.asked.trim().to_string();
        if asked.is_empty() {
            self.ai.note = Some((at, String::from("Say what to write first."), "warning"));
            return;
        }
        if kind_of(&l.now.segments[at]).0 == 7 {
            self.ai.note = Some((at, String::from("A line break has no text to write. Choose Segment or a heading first."), "warning"));
            return;
        }
        let Some(model) = self.ai.models.as_deref().and_then(|models| crate::ai::pick(&self.app, models, self.ai.chosen.as_ref(), "pages")) else {
            self.ai.note = Some((at, String::from("Set up an AI provider in Settings' AI tab first."), "warning"));
            return;
        };
        if model.command && !self.trusted() {
            self.ai.trust = Some(at);
            return;
        }
        let (request, context) = prompt(&l.now.segments, at, &l.now.title, &asked);
        let id = format!("ai-native-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default());
        self.ai.job = Some(AiJob { id: id.clone(), page: l.id.clone(), at, from: l.now.segments[at].clone() });
        self.ai.note = None;
        let request = json!({
            "requestId": id,
            "integration": "pages",
            "model": { "provider": model.provider, "model": model.model },
            "instructions": crate::ai::instructions_for(&self.app, "pages"),
            "request": request,
            "context": context,
        });
        self.call("ai_write", json!({ "request": request }), move |result| Some(Incoming::Written { id, result: result.map(|d| d.as_str().unwrap_or_default().to_string()) }));
    }

    pub fn cancel_ai(&mut self) {
        if let Some(job) = self.ai.job.take() {
            self.call("ai_cancel", json!({ "requestId": job.id }), |_| None);
            self.ai.note = Some((job.at, String::from("Cancelled writing with AI."), "info"));
        }
    }

    /// Trusts the project (`app-trusted-projects`), then writes once that's saved.
    fn trust_and_write(&mut self, at: usize) {
        self.ai.trust = None;
        self.ai.trusting = self.loaded.as_ref().map(|l| l.id.clone());
        let Some(project) = taskproxy::shell_view::open_project(&self.app) else { return };
        let mut trusted: Vec<Value> = taskproxy::shell_view::app_value(&self.app, "app-trusted-projects").as_array().cloned().unwrap_or_default();
        if !trusted.iter().any(|k| k.as_str() == Some(project.path.as_str())) {
            trusted.push(Value::String(project.path));
        }
        self.call("patch_app_data", json!({ "patch": { "set": { "app-trusted-projects": trusted } }, "screen": "native-pages" }), move |result| {
            Some(match result {
                Ok(_) => Incoming::Trusted(at),
                Err(err) => Incoming::Note(err, "danger"),
            })
        });
    }

    /// A draft that came back: into its segment's editor, unless that changed or closed meanwhile.
    pub(super) fn written(&mut self, id: String, result: Result<String, String>) {
        let Some(job) = self.ai.job.take_if(|job| job.id == id) else { return };
        let at = job.at;
        let draft = match result {
            Ok(draft) => draft,
            Err(err) => {
                self.ai.note = Some((at, err, "danger"));
                return;
            }
        };
        let Some(l) = self.loaded.as_mut().filter(|l| l.id == job.page) else { return };
        if !self.editing.contains(&at) || at >= l.now.segments.len() {
            self.ai.note = Some((at, String::from("The editor was closed before AI finished, so the draft wasn't used. Edit the part and Write with AI again."), "warning"));
            return;
        }
        if l.now.segments[at] != job.from {
            self.ai.note = Some((at, String::from("This part changed while AI was writing, so the draft wasn't used, to keep your changes. Write with AI again to start from it as it is now."), "warning"));
            return;
        }
        match draft_segment(&job.from, &draft) {
            Ok(segment) => {
                l.now.segments[at] = segment;
                self.ai.note = Some((at, String::from("Written with AI, and not saved yet. Check it, then Save the page, or Revert the part."), "success"));
                self.changed_now();
            }
            Err(why) => self.ai.note = Some((at, why.to_string(), "warning")),
        }
    }

    pub(super) fn trusted_then_write(&mut self, at: usize) {
        // (Only into the page it was asked on: segment `at` of another is another part)
        let asked_on = self.ai.trusting.take();
        if asked_on.is_none() || asked_on != self.loaded.as_ref().map(|l| l.id.clone()) {
            return;
        }
        self.write_with_ai(at);
    }

    /// The row under a segment's editor to write it with AI, while the Pages integration is on.
    pub(super) fn ai_ui(&mut self, ui: &mut Ui, at: usize) {
        if !crate::ai::is_on(&self.app, "pages") {
            return;
        }
        let Some(models) = self.ai.models.clone() else {
            self.load_ai_models();
            return;
        };
        if models.is_empty() {
            ui.weak("Set up an AI provider in Settings' AI tab to write pages with AI.");
            return;
        }
        let current = crate::ai::pick(&self.app, &models, self.ai.chosen.as_ref(), "pages");
        let mut chosen = current.as_ref().and_then(|c| models.iter().position(|m| m == c)).unwrap_or(0);
        let labels: Vec<&str> = models.iter().map(|m| m.label.as_str()).collect();
        let (mut write, mut cancel) = (false, false);
        ui.horizontal_wrapped(|ui| {
            ui.text_edit(&mut self.ai.asked, "What should this part of the page say? Describe it, or how to change what is there now.");
            if ui.combo("Model", &mut chosen, &labels).changed()
                && let Some(model) = models.get(chosen)
            {
                self.ai.chosen = Some((model.provider.clone(), model.model.clone()));
            }
            let (busy, other) = match &self.ai.job {
                Some(job) => (job.at == at, job.at != at),
                None => (false, false),
            };
            // (One part is written at a time: another's waits until it's done)
            match crate::ai_instructions::action_ui(ui, &crate::ai_instructions::WRITE, crate::ai_instructions::State::of(busy, other), &mut self.ai.instructions, &self.app, &self.wake, "pages") {
                Some(crate::ai_instructions::Pressed::Write) => write = true,
                Some(crate::ai_instructions::Pressed::Cancel) => cancel = true,
                None => {}
            }
            if other {
                ui.weak("Writing another part with AI…");
            }
        });
        if self.ai.trust == Some(at) {
            let name = current.as_ref().map(|m| m.label.clone()).unwrap_or_default();
            // Asked in a dialog: Cancel at the left, the action at the right
            let mut open = true;
            let answer = crate::layout::DialogForm::new("Trust This Project?", &[crate::widgets::Action::new("Trust Project & Continue", "primary")]).width(520.0).show(ui, &mut open, |ui| {
                ui.wrapped_label(&format!("{name} runs as a command in this project's folder, where the project's own files, such as its settings for that tool, can change what it does, with everything your user account can do. Only continue if you trust this project."));
            });
            if answer.cancelled {
                self.ai.trust = None;
            }
            if answer.pressed == Some(0) {
                self.trust_and_write(at);
            }
        }
        if let Some((on, text, variant)) = self.ai.note.clone()
            && on == at
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.ai.note = None;
        }
        if write {
            self.write_with_ai(at);
        }
        if cancel {
            self.cancel_ai();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_goes_as_context_with_a_marker_where_the_part_goes() {
        let segments = vec![String::from("# Setup"), String::from("Install it first."), String::from("## Run")];
        let (request, context) = prompt(&segments, 1, "Dev", "Say how to install it");
        assert_eq!(context, "The page, \"Dev\", with [THE PART TO WRITE] where the part goes:\n\n# Setup\n\n[THE PART TO WRITE]\n\n## Run");
        assert!(request.starts_with("Say how to install it\n\nReply with the markdown"));
        assert!(request.ends_with("What the part says now:\n\nInstall it first."));
        let (request, _) = prompt(&segments, 2, "", "Name it");
        assert!(request.contains("It is a heading"));
    }

    #[test]
    fn a_draft_becomes_the_segment_unless_it_would_break_the_page() {
        assert_eq!(draft_segment("Old text", "<webui-page-segment>\n\nNew **text**\n\n</webui-page-segment>"), Ok(String::from("New **text**")));
        assert_eq!(draft_segment("## Old", "\n## New title\nmore"), Ok(String::from("## New title")));
        assert!(draft_segment("Old", "  ").is_err());
        assert!(draft_segment("Old", "a\n<!-- segment -->\nb").is_err());
    }

    /// Writing a segment that's gone (the project trusted after another page with fewer segments opened) panicked.
    #[tokio::test]
    async fn writing_a_segment_no_longer_on_the_page_does_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut pages = Pages::new(app, std::sync::Arc::new(|| {}));
        pages.show_for_test(vec![String::from("Only one")], vec![String::from("Only one")]);
        pages.ai.asked = String::from("Say more");
        pages.ai.trusting = Some(String::from("p"));
        pages.trusted_then_write(3);
        assert!(pages.ai.job.is_none());
    }

    /// The project trusted after another page opened: the segment of that page at the same place was written with
    /// what was asked on the first.
    #[tokio::test]
    async fn trusting_the_project_writes_only_into_the_page_it_was_asked_on() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut pages = Pages::new(app, std::sync::Arc::new(|| {}));
        pages.show_for_test(vec![String::from("Another page's part")], vec![String::from("Another page's part")]);
        pages.ai.asked = String::from("Say more");
        pages.ai.models = Some(Vec::new());
        pages.ai.trusting = Some(String::from("the page asked on"));
        pages.trusted_then_write(0);
        assert!(pages.ai.note.is_none(), "nothing asked of this page: {:?}", pages.ai.note);
        assert!(pages.ai.trusting.is_none());
    }
}
