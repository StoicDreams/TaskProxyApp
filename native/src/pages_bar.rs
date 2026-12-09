//! The page bar's Import, Export and Write with AI, as the web page bar has them (`openImport` and
//! `writePageWithAi` in `wc/page-handler.js`, `wc/page-export.js`):
//!
//! - **Import** adds one of the project's markdown files before or after the page's content and saves the page.
//! - **Export** saves the page, or copies it, as a PDF, a web page, Markdown, the page's own file, or plain text, made
//!   by `page_document` from what's shown (unsaved changes and all, `{VARIABLES}` as written). Saving goes through the
//!   desktop's save dialog (`export_save`), so the window never names a path.
//! - **Write with AI** rewrites the whole page from what's asked, unsaved, each part that didn't change still going
//!   back to the file's own.

use super::{Incoming, Pages};
use fabric_ui::Ui;
use serde_json::json;
use std::collections::HashMap;
use taskproxy::services::{page_document, page_format};

pub const PREPEND: &str = "Before this page's content";
pub const APPEND: &str = "After this page's content";

/// The export formats: id, name, and what copying it does.
pub const FORMATS: [(&str, &str); 5] = [("pdf", "PDF"), ("html", "HTML"), ("md", "Markdown"), ("webui", "Web UI Markdown"), ("txt", "Plain Text")];
/// Each format's icon, what saving it gives, and what copying it does, as the web Export's options say them.
const FORMAT_TIPS: [(&str, &str, &str); 5] = [
    ("pdf", "a PDF document, to print or send", "Copy the PDF as a file, to paste into a folder, an email, or a chat."),
    ("code", "a web page that opens in any browser", "Copy it formatted, to paste into a document or an email. Pasted where only text goes, it is the HTML."),
    ("file", "Markdown any editor reads, without Task Proxy's components", "Copy it as Markdown, without Task Proxy's components."),
    ("file", "this page's file as it is saved, with its components, for another project or a Web UI site", "Copy this page's file as it is saved, with its components."),
    ("clipboard-list", "just the text", "Copy just the text, for an email or a chat."),
];

/// The Export menu's choices: Export, then Save and Copy of each format.
pub fn export_choices() -> Vec<String> {
    std::iter::once(String::from("Export")).chain(FORMATS.iter().flat_map(|(_, name)| [format!("Save {name}"), format!("Copy {name}")])).collect()
}

/// Text as `encodeURIComponent` sends it in a header, which `page_export::decode_component` reads.
pub fn encode_component(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.!~*'()".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// What saving or copying a page as `format` sends: the bytes, and for a save the kind of file.
pub fn document(format: &str, title: &str, subtitle: &str, segments: &[String], file: &str) -> (Vec<u8>, &'static str) {
    match format {
        "pdf" => (page_document::pdf_document(title, subtitle, segments), "pdf"),
        "html" => (page_document::html_document(title, subtitle, segments).into_bytes(), "html"),
        "md" => (page_document::markdown_document(title, subtitle, segments).into_bytes(), "md"),
        "webui" => (file.as_bytes().to_vec(), "md"),
        _ => (page_document::text_document(title, subtitle, segments).into_bytes(), "txt"),
    }
}

/// A page's draft segments from a whole-page AI answer, each with what its Revert puts back: the file's own segment
/// it matches, or the file's at its place.
pub fn page_draft(answer: &str, saved: &[String]) -> Vec<(String, String)> {
    let segments = page_format::parse(answer.trim()).segments;
    let mut kept = std::collections::BTreeSet::new();
    segments
        .into_iter()
        .enumerate()
        .map(|(index, segment)| {
            let same = saved.iter().enumerate().position(|(at, s)| !kept.contains(&at) && s.trim() == segment.trim());
            let at = same.or((!kept.contains(&index)).then_some(index));
            let back = at.filter(|at| *at < saved.len()).map(|at| {
                kept.insert(at);
                saved[at].clone()
            });
            (segment, back.unwrap_or_default())
        })
        .collect()
}

/// The bar's state: Import's dialog and Export's menu.
#[derive(Default)]
pub struct BarState {
    /// Import's dialog, open: the file chosen and where it goes.
    pub import: Option<(usize, usize)>,
    /// What Import reads: 0 a markdown file, 1 an API description (OpenAPI or Swagger) as request blocks.
    pub import_kind: usize,
    /// The project's API descriptions, once listed (for the open dialog).
    pub api_files: Option<Result<Vec<String>, String>>,
    /// Write with AI for the whole page: what's asked, and the request being written (its id, the page's id, and its
    /// segments as sent).
    pub asking: Option<String>,
    pub page_job: Option<(String, String, Vec<String>)>,
    /// What was asked of the request going, given back to the dialog if it fails.
    pub asked_last: Option<String>,
    /// The model chosen in the bar's picker, when one was: `(provider, model)`.
    pub chosen: Option<(String, String)>,
}

impl Pages {
    /// Import, Export and Write with AI, on the page bar.
    pub(super) fn bar_tools_ui(&mut self, ui: &mut Ui) {
        if crate::widgets::button(ui, "Import", "secondary").clicked() {
            self.bar.import = Some((0, 1));
            self.bar.api_files = None;
            self.call("openapi_files", json!({}), |result| Some(Incoming::ApiFiles(result.map(|v| v.as_array().into_iter().flatten().filter_map(serde_json::Value::as_str).map(String::from).collect()))));
        }
        // Export: a select of what to save or copy, shown as Export, as the web page's (tiles 9 times the text size)
        let choices = export_choices();
        let labels: Vec<&str> = choices.iter().map(String::as_str).collect();
        let tips: Vec<String> = std::iter::once(String::from("Save or copy this page as a PDF, a web page, Markdown, or text"))
            .chain(FORMAT_TIPS.iter().flat_map(|(_, about, copy)| [format!("Save as a file: {about}."), copy.to_string()]))
            .collect();
        let titles: Vec<&str> = tips.iter().map(String::as_str).collect();
        let icons: Vec<&str> = std::iter::once("share-from-square").chain(FORMAT_TIPS.iter().flat_map(|(icon, _, _)| [*icon, *icon])).collect();
        let mut at = 0;
        let look = fabric_ui::TileSelect { item_size: Some(ui.theme().text_size * 9.0), titles: Some(&titles), ..Default::default() };
        let r = crate::widgets::select_with(ui, "", &mut at, &labels, &icons, look);
        ui.access(&r, fabric_ui::Role::ComboBox, "Export this page");
        if r.changed() && at > 0 {
            self.export(FORMATS[(at - 1) / 2].0, (at - 1) % 2 == 0);
        }
        // Page: this page's place in the project, a select shown as Page as Export is
        let web = taskproxy::services::web_media::allowed(&self.app);
        let web_item = if web {
            ("Hide Web Pictures", "images", "Stop this project's pages loading pictures and videos from the web")
        } else {
            ("Show Web Pictures", "images", "Let this project's pages load pictures and videos from the web: loading one tells its server this computer's address")
        };
        let pages = [("Page", "file", "Make, rename or delete pages"), ("New Page", "plus", "Make a page after this one in the navigation"), ("Rename Page", "pen", "Rename this page in the navigation and its title"), ("Delete Page", "trash", "Delete this page: its file goes to the system's trash"), ("Manage Navigation", "circle_list-tree", "Move pages and folders in the Navigation Manager"), web_item];
        let labels: Vec<&str> = pages.iter().map(|p| p.0).collect();
        let icons: Vec<&str> = pages.iter().map(|p| p.1).collect();
        let titles: Vec<&str> = pages.iter().map(|p| p.2).collect();
        let mut at = 0;
        let look = fabric_ui::TileSelect { item_size: Some(ui.theme().text_size * 9.0), titles: Some(&titles), ..Default::default() };
        let r = ui.push_id("page-menu", |ui| crate::widgets::select_with(ui, "", &mut at, &labels, &icons, look));
        ui.access(&r, fabric_ui::Role::ComboBox, "Page");
        if r.changed() && at == 5 {
            self.media.allow_web(!web);
        } else if r.changed() {
            self.page_action = [None, Some(super::PageAction::New), Some(super::PageAction::Rename), Some(super::PageAction::Delete), Some(super::PageAction::ManageNavigation)][at.min(4)];
        }
        if crate::ai::is_on(&self.app, "pages") {
            // As the web page bar's Write with AI: the model, the button, Cancel while writing, and its instructions
            if let Some(models) = self.ai.models.clone().filter(|m| !m.is_empty()) {
                let current = crate::ai::pick(&self.app, &models, self.bar.chosen.as_ref(), "pages");
                let mut at = current.as_ref().and_then(|c| models.iter().position(|m| m == c)).unwrap_or(0);
                let labels: Vec<&str> = models.iter().map(|m| m.label.as_str()).collect();
                if ui.push_id("page-ai-model", |ui| ui.combo("Model", &mut at, &labels)).changed()
                    && let Some(m) = models.get(at)
                {
                    self.bar.chosen = Some((m.provider.clone(), m.model.clone()));
                }
            }
            let busy = self.bar.page_job.is_some();
            match crate::ai_instructions::action_ui(ui, &crate::ai_instructions::WRITE, crate::ai_instructions::State::of(busy, false), &mut self.ai.instructions, &self.app, &self.wake, "pages") {
                Some(crate::ai_instructions::Pressed::Write) => self.bar.asking = Some(self.bar.asking.take().unwrap_or_default()),
                Some(crate::ai_instructions::Pressed::Cancel) => {
                    if let Some((id, _, _)) = self.bar.page_job.take() {
                        self.call("ai_cancel", json!({ "requestId": id }), |_| None);
                    }
                    self.note = Some((String::from("Cancelled writing with AI."), "info"));
                }
                None => {}
            }
        }
    }

    /// The dialogs the bar opens: Import's, and what to ask AI for the page.
    pub(super) fn bar_dialogs_ui(&mut self, ui: &mut Ui) {
        if let Some((mut file, mut place)) = self.bar.import {
            let mut kind = self.bar.import_kind;
            let docs = if kind == 0 { taskproxy::shell_view::project_docs(&self.app) } else { self.bar.api_files.clone().and_then(Result::ok).unwrap_or_default() };
            let has_content = self.loaded.as_ref().is_some_and(|l| l.now.segments.iter().any(|s| !s.trim().is_empty()));
            let mut open = true;
            let mut chosen = None;
            let answer = crate::layout::DialogForm::new("Import", &[crate::widgets::Action::new("Import", "primary").enabled(!docs.is_empty())])
                .width(640.0)
                .hint(Some("The file itself is left as it is."))
                .show(ui, &mut open, |ui| {
                if ui.segmented(&mut kind, &["Markdown File", "API Description"]).changed() {
                    file = 0;
                }
                if kind == 1 {
                    ui.wrapped_label("An OpenAPI or Swagger file (JSON or YAML) in the project: each operation becomes a segment with a request block, its {name}s filled from the page's, project's or global values.");
                }
                if docs.is_empty() {
                    ui.weak(match (kind, &self.bar.api_files) {
                        (0, _) => "This project has no markdown files to import.",
                        (_, None) => "Looking for the project's API descriptions…",
                        _ => "This project has no OpenAPI or Swagger files.",
                    });
                }
                let (shown, titles) = crate::widgets::file_options(&docs);
                let names: Vec<&str> = shown.iter().map(String::as_str).collect();
                let titles: Vec<&str> = titles.iter().map(String::as_str).collect();
                let icons = vec!["file"; names.len()];
                crate::widgets::select_with(ui, "Markdown file", &mut file, &names, &icons, fabric_ui::TileSelect { item_size: Some(ui.theme().text_size * 10.0), titles: Some(&titles), ..Default::default() });
                if has_content {
                    ui.label("Where it goes");
                    ui.segmented(&mut place, &[PREPEND, APPEND]);
                } else {
                    ui.wrapped_label("This page is empty, so the file becomes its content.");
                }
            });
            if answer.pressed == Some(0) {
                chosen = docs.get(file).cloned();
            }
            self.bar.import = if !answer.cancelled && chosen.is_none() { Some((file, place)) } else { None };
            self.bar.import_kind = kind;
            if let Some(name) = chosen {
                let before = place == 0 && has_content;
                let shown = name.clone();
                let page = self.loaded.as_ref().map(|l| l.id.clone()).unwrap_or_default();
                let command = if kind == 1 { "openapi_import" } else { "import_page_file" };
                self.call(command, json!({ "file": name }), move |result| {
                    Some(match result {
                        Ok(body) => Incoming::Imported { body: body.as_str().unwrap_or_default().to_string(), before, name: shown, page },
                        Err(err) => Incoming::Note(err, "danger"),
                    })
                });
            }
        }
        if let Some(mut asked) = self.bar.asking.take() {
            let mut open = true;
            let ready = !asked.trim().is_empty();
            let answer = crate::layout::DialogForm::new("Write the Page with AI", &[crate::widgets::Action::new("Write with AI", "primary").enabled(ready)])
                .width(640.0)
                .hint((!ready).then_some("Say what the page should say to write it."))
                .show(ui, &mut open, |ui| {
                    ui.text_edit_multiline(&mut asked, "What should this page say? Describe the page, or the changes to make to all of it.", 4);
                });
            if answer.pressed == Some(0) {
                self.write_page_with_ai(asked.trim());
            } else if !answer.cancelled {
                self.bar.asking = Some(asked);
            }
        }
    }

    /// Adds an imported file's segments before or after the page's, and saves the page.
    pub(super) fn imported(&mut self, body: &str, before: bool, name: &str) {
        let Some(l) = self.loaded.as_ref() else { return };
        let added = page_format::parse(body).segments;
        let mut next = l.now.clone();
        if before {
            next.segments.splice(0..0, added);
        } else {
            next.segments.extend(added);
        }
        next.segments.retain(|s| !s.trim().is_empty());
        let text = page_format::write(&next);
        let saved = text.clone();
        let (name, file, id, project) = (name.to_string(), l.file.clone(), l.id.clone(), self.project.clone());
        self.call("save_page_file", json!({ "filePath": file, "contents": text }), move |result| {
            Some(match result {
                Ok(_) => Incoming::ImportSaved { id, project, text: saved, name },
                Err(err) => Incoming::Note(err, "danger"),
            })
        });
    }

    /// Saves or copies the page as `format`.
    fn export(&mut self, format: &str, save: bool) {
        let Some(l) = &self.loaded else { return };
        let (bytes, kind) = document(format, &l.now.title, &l.now.subtitle, &l.now.segments, &l.base);
        let title = l.now.title.clone();
        let name = FORMATS.iter().find(|f| f.0 == format).map(|f| f.1).unwrap_or_default().to_string();
        let headers = HashMap::from([(String::from("x-export-title"), encode_component(&title)), (String::from("x-export-kind"), kind.to_string())]);
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        let format = format.to_string();
        taskproxy::app::spawn(async move {
            let run = |name: &'static str, args: taskproxy::commands::Args| {
                let app = app.clone();
                async move { taskproxy::commands::from_window(&app, crate::host::WINDOW, name, args).await }
            };
            let note = if save {
                match run("export_save", taskproxy::commands::Args::raw(bytes, headers)).await {
                    Ok(saved) => saved.as_str().map(|file| (format!("Saved the page as {file}."), "success")),
                    Err(err) => Some((format!("The page couldn't be exported: {err}"), "danger")),
                }
            } else {
                let result = match format.as_str() {
                    "pdf" => run("export_copy_file", taskproxy::commands::Args::raw(bytes, headers)).await,
                    "html" => {
                        let text = String::from_utf8_lossy(&bytes).into_owned();
                        match taskproxy::commands::Args::new(json!({ "html": text, "text": text })) {
                            Ok(args) => run("copy_html", args).await,
                            Err(err) => Err(err),
                        }
                    }
                    _ => match taskproxy::commands::Args::new(json!({ "text": String::from_utf8_lossy(&bytes) })) {
                        Ok(args) => run("copy_text", args).await,
                        Err(err) => Err(err),
                    },
                };
                Some(match result {
                    Ok(_) if format == "pdf" => (String::from("Copied the page as a PDF file, to paste where files go."), "success"),
                    Ok(_) => (format!("Copied the page as {name}."), "success"),
                    Err(err) => (format!("The page couldn't be exported: {err}"), "danger"),
                })
            };
            if let Some((text, variant)) = note
                && let Ok(mut inbox) = inbox.lock()
            {
                inbox.push(Incoming::Note(text, variant));
            }
            wake();
        });
    }

    /// Sends the whole page with what was asked.
    fn write_page_with_ai(&mut self, asked: &str) {
        self.write_page_with_ai_about(asked, "");
    }

    /// Sends the whole page with what was asked, and `more` to know (what changed in the files it names).
    pub(super) fn write_page_with_ai_about(&mut self, asked: &str, more: &str) {
        let Some(l) = &self.loaded else { return };
        let Some(model) = self.ai.models.as_deref().and_then(|models| crate::ai::pick(&self.app, models, self.bar.chosen.as_ref(), "pages")) else {
            self.note = Some((String::from("Set up an AI provider in Settings' AI tab first."), "warning"));
            // (What was typed kept, to send once one is; not a suggestion's ask, which would go without what it's about)
            if more.trim().is_empty() {
                self.bar.asking = Some(asked.to_string());
            }
            return;
        };
        self.bar.asked_last = Some(asked.to_string());
        let page = l.now.segments.join("\n\n<!-- segment -->\n\n");
        let title = if l.now.title.is_empty() { String::new() } else { format!(", \"{}\"", l.now.title) };
        let request = format!("{asked}\n\nReply with the whole page's markdown, as it should be once changed. Keep each part of the page that shouldn't change as it is, and the <!-- segment --> lines between its parts. Leave out the front matter that holds the page's title.");
        let mut context = format!("The page{title}, as it is now:\n\n{}", if page.trim().is_empty() { String::from("(The page is empty.)") } else { page });
        if !more.trim().is_empty() {
            context.push_str(&format!("\n\n{more}"));
        }
        let id = format!("ai-native-page-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default());
        self.bar.page_job = Some((id.clone(), l.id.clone(), l.now.segments.clone()));
        let request = json!({
            "requestId": id,
            "integration": "pages",
            "model": { "provider": model.provider, "model": model.model },
            "instructions": crate::ai::instructions_for(&self.app, "pages"),
            "request": request,
            "context": context,
        });
        self.call("ai_write", json!({ "request": request }), move |result| Some(Incoming::PageWritten { id, result: result.map(|d| d.as_str().unwrap_or_default().to_string()) }));
    }

    /// A whole-page draft that came back: the page's segments, unless the page changed meanwhile.
    pub(super) fn page_written(&mut self, id: String, result: Result<String, String>) {
        let Some((_, page, from)) = self.bar.page_job.take_if(|(job, _, _)| *job == id) else { return };
        let answer = match result {
            Ok(answer) => answer,
            Err(err) => {
                self.note = Some((err, "danger"));
                // (What was asked given back, to try again)
                self.bar.asking = self.bar.asked_last.take();
                return;
            }
        };
        self.bar.asked_last = None;
        let Some(l) = self.loaded.as_mut() else { return };
        // (Another page shown meanwhile, even one with the same text, such as two empty pages, is left alone)
        if l.id != page || l.now.segments != from {
            self.note = Some((String::from("This page changed while AI was writing, so the draft wasn't used, to keep your changes. Write with AI again to start from it as it is now."), "warning"));
            return;
        }
        let body = page_format::parse(answer.trim());
        if body.segments.iter().all(|s| s.trim().is_empty()) {
            self.note = Some((String::from("The AI answer was empty, so the page was left as it was. Try again, or with another model."), "warning"));
            return;
        }
        let draft = page_draft(&answer, &l.saved.segments);
        l.now.segments = draft.iter().map(|d| d.0.clone()).collect();
        l.segment_saved = draft.into_iter().map(|d| d.1).collect();
        self.editing.clear();
        self.note = Some((String::from("Written with AI, and not saved yet. Check it, then Save it, or Revert."), "success"));
        self.changed_now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_choices_and_headers_are_as_the_web_page_sends_them() {
        let choices = export_choices();
        assert_eq!(choices[0], "Export");
        assert_eq!(&choices[1..3], ["Save PDF", "Copy PDF"]);
        assert_eq!(choices.len(), 11);
        assert_eq!(encode_component("Dev notes/1 ü"), "Dev%20notes%2F1%20%C3%BC");
        let (bytes, kind) = document("webui", "T", "", &[], "---\ntitle: T\n---\n");
        assert_eq!((bytes.as_slice(), kind), (b"---\ntitle: T\n---\n".as_slice(), "md"));
        assert_eq!(document("pdf", "T", "", &[String::from("Hi")], "").1, "pdf");
    }

    #[test]
    fn a_page_draft_keeps_each_parts_revert_to_the_files_own() {
        let saved = vec![String::from("# Setup"), String::from("Old text")];
        let draft = page_draft("# Setup\n\n<!-- segment -->\n\nNew text\n\n<!-- segment -->\n\nMore", &saved);
        assert_eq!(draft, vec![(String::from("# Setup"), String::from("# Setup")), (String::from("New text"), String::from("Old text")), (String::from("More"), String::new())]);
    }

    /// A whole page written with AI on one empty page, answered once another empty page showed, went into that one.
    #[tokio::test]
    async fn a_page_written_with_ai_goes_only_into_the_page_it_was_asked_for() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut pages = Pages::new(app, std::sync::Arc::new(|| {}));
        pages.show_for_test(Vec::new(), Vec::new());
        pages.bar.page_job = Some((String::from("job"), String::from("an empty page before"), Vec::new()));
        pages.page_written(String::from("job"), Ok(String::from("Written for the page before")));
        assert!(pages.loaded.as_ref().is_some_and(|l| l.now.segments.is_empty()), "this page left as it was");
    }
}
