//! The instructions sent with AI requests, as the web app's `app-ai-instructions` edits them, and the buttons every
//! Write with AI row has, as `app-ai-action` draws them after its model picker.
//!
//! - **`Editor`** edits the instruction blocks at both scopes: Global, for every project, and This Project. Settings'
//!   AI tab edits every block; a row's dialog only the shared block and its integration's, starting on its own. Each
//!   shows the built-in instructions first, then the boxes, saved once typing pauses (`SAVE_DELAY`), the project's
//!   saved into the project it was typed for, and says when this project's own box takes the global one's place.
//! - **`Instructions`** is the row's book button (secondary, "Instructions for AI") and the dialog it opens.
//! - **`action_ui`** draws a row's buttons after its model picker: its button in tertiary with its icon, or while
//!   busy its busy label with an hourglass and Cancel in warning with an xmark, then Instructions for AI.

use fabric_ui::Ui;
use fabric_ui::widgets::Dialog;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::shell_view::{app_value, open_project, project_value, project_variables};

/// The book button's name and tooltip, and its dialog's title.
pub const LABEL: &str = "Instructions for AI";
/// The instruction blocks: the tab's name, what it's for, and what's shown in an empty box.
pub const BLOCKS: [(&str, &str, &str, &str); 13] = [
    ("shared", "Shared", "Sent with every AI request, before the instructions for what is being written. Such as how you like things written, or what to avoid. A project's own replaces the global one there.", "For example: Write in plain English, and keep it short."),
    ("git", "Commit Messages", "Sent when writing a commit message, such as the form your messages take.", "For example: Start each change on its own line with Feature: or Bug:."),
    ("review", "Code Reviews", "Sent with every code review, such as your rules for code and what matters most to you.", "For example: Check that every public function has a doc comment."),
    ("pages", "Pages", "Sent when writing a part of a page, such as who reads your pages and how they are written.", "For example: Write for people new to the project, and explain any jargon."),
    ("scripts", "Scripts", "Sent when writing a script, such as tools to use or rules your scripts follow.", "For example: Use Write-Host for progress messages, and stop on the first error."),
    ("files", "Files", "Sent when writing a file open in Files, such as the style your code and docs follow.", "For example: Keep the file's existing style, and leave lines you weren't asked to change alone."),
    ("markdown", "Markdown Import", "Sent when suggesting titles, descriptions, and navigation for imported markdown files.", "For example: Keep titles under five words."),
    ("plugins", "Plugins", "Sent when a plugin writes with AI, such as a pull request's description.", "For example: Describe pull requests for reviewers, with the reason first."),
    ("tasks", "Tasks", "Sent when importing pages on the Tasks page, to suggest the problem each solution answers.", "For example: A solution answers a problem only when it names the same screen."),
    ("setup", "Setup", "Sent when the AI Guide builds a project's Setup requirements from its files, such as tools your team always needs.", "For example: Every project here needs Docker for its database."),
    ("ai-chat", "AI Chats", "Sent at the start of every chat in Tools' AI tab, such as how you like changes made.", "For example: Run the tests you change, and keep each change small."),
    ("ai-guide", "AI Guide", "Sent with the AI Guide's questions and its proposals of services, parts, triggers and agents, such as how your team works.", "For example: We run everything through the scripts in scripts/, never npm directly."),
    ("release", "Release Notes", "Sent when writing a release's notes, such as who reads them and what they leave out.", "For example: Write for people who aren't developers, and leave out changes to tests."),
];
pub const SAVE_DELAY: Duration = Duration::from_millis(400);

type Wake = Arc<dyn Fn() + Send + Sync>;
/// A box: its scope (`global` or `project`) and its block.
type Key = (&'static str, &'static str);

/// The instruction boxes for some blocks, global and the open project's.
pub struct Editor {
    app: AppCtx,
    wake: Wake,
    /// The blocks shown, as places in `BLOCKS`.
    blocks: Vec<usize>,
    /// The tab shown, a place in `blocks`.
    pub block: usize,
    pub boxes: HashMap<Key, String>,
    /// What each box was read as, or last saved as: a box that isn't has typing to save.
    saved: HashMap<Key, String>,
    /// Boxes saved whose change hasn't reached the app's data yet, not read again until it has.
    pending: HashSet<Key>,
    /// When typing last changed a box, while it waits to be saved.
    typed: Option<Instant>,
    /// The typing a waker is already waiting out, so a frame drawn meanwhile starts none (one per frame piled up).
    waking_for: Option<Instant>,
    /// The project the boxes were read for, once read.
    boxes_for: Option<Option<String>>,
    note: Option<String>,
    /// Why a save didn't land, for the note on the next frame.
    failed: Arc<std::sync::Mutex<Option<String>>>,
}

#[cfg(test)]
thread_local! {
    /// How many wakers `flush` started on this thread.
    static WAKERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Editor {
    /// Every block, as Settings' AI tab edits them, starting on the shared one.
    pub fn all(app: AppCtx, wake: Wake) -> Editor {
        Editor::with(app, wake, (0..BLOCKS.len()).collect(), 0)
    }

    /// The shared block and `integration`'s, starting on its own, as a Write with AI row's Instructions shows them.
    pub fn for_integration(app: AppCtx, wake: Wake, integration: &str) -> Editor {
        match BLOCKS.iter().position(|b| b.0 == integration).filter(|at| *at > 0) {
            Some(at) => Editor::with(app, wake, vec![0, at], 1),
            None => Editor::with(app, wake, vec![0], 0),
        }
    }

    fn with(app: AppCtx, wake: Wake, blocks: Vec<usize>, block: usize) -> Editor {
        Editor { app, wake, blocks, block, boxes: HashMap::new(), saved: HashMap::new(), pending: HashSet::new(), typed: None, waking_for: None, boxes_for: None, note: None, failed: Arc::default() }
    }

    /// The blocks' names, in their tabs' order.
    #[cfg(test)]
    pub fn block_names(&self) -> Vec<&'static str> {
        self.blocks.iter().map(|at| BLOCKS[*at].0).collect()
    }

    /// Saves `texts` (each block's, an empty one removed) into the global instructions (`project` None) or project
    /// `project`'s own, read and changed in its turn, once the saves sent before it have landed, so a change made
    /// meanwhile to another block, or to the project's models, is kept (2026-12-10: read as the frame saw it, a box
    /// saved before a model chosen had landed put the model back). Says in the note when it didn't land: refused, or
    /// for a project closed before it went in (2026-12-09: its answer was dropped, and what was typed was lost
    /// without a word), which never gets it.
    fn save_in_turn(&self, project: Option<String>, texts: Vec<(&'static str, String)>) {
        let (app, wake, failed) = (self.app.clone(), self.wake.clone(), self.failed.clone());
        crate::ui::spawn_command(app.turns(), true, async move {
            let set = |into: &mut Value| {
                if !into.is_object() {
                    *into = json!({});
                }
                for (block, text) in &texts {
                    if text.trim().is_empty() {
                        into.as_object_mut().map(|o| o.remove(*block));
                    } else {
                        into[*block] = json!(text);
                    }
                }
            };
            let (name, args) = match &project {
                None => {
                    let mut next = app_value(&app, "app-ai-instructions");
                    set(&mut next);
                    ("patch_app_data", json!({ "patch": { "set": { "app-ai-instructions": next } }, "screen": "native-ai" }))
                }
                Some(project) => match project_value(&app, "_ai").filter(|(id, _)| id == project) {
                    Some((id, mut ai)) => {
                        if !ai.is_object() {
                            ai = json!({});
                        }
                        set(&mut ai["instructions"]);
                        ("patch_project_data", json!({ "id": id, "patch": { "set": { "_ai": ai } }, "screen": "native-ai" }))
                    }
                    None => ("", Value::Null),
                },
            };
            let kept = match Args::new(args) {
                _ if name.is_empty() => Err(String::from("the project closed before it went in")),
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, name, args).await,
                Err(err) => Err(err),
            };
            // (A project closed before it went in keeps it in its saved values: the services refuse it only when they
            // can't)
            let why = kept.err();
            if let (Some(why), Ok(mut failed)) = (why, failed.lock()) {
                *failed = Some(format!("What you typed wasn't saved: {why}"));
            }
            wake();
        });
    }

    fn open_project_id(&self) -> Option<String> {
        project_variables(&self.app).map(|(id, _)| id)
    }

    /// The global instructions and the open project's own, as saved.
    fn stored(&self) -> (Value, Value) {
        let global = app_value(&self.app, "app-ai-instructions");
        let own = project_value(&self.app, "_ai").map(|(_, ai)| ai["instructions"].clone()).unwrap_or(Value::Null);
        (global, own)
    }

    /// The boxes as they are saved, for the project open now (read again when another one opens, and when what's
    /// saved changes elsewhere, such as in another Instructions, while nothing typed here waits to be saved).
    fn sync(&mut self) {
        let project = self.open_project_id();
        if self.boxes_for.as_ref() != Some(&project) {
            if self.boxes_for.is_some() {
                self.flush(true);
            }
            self.boxes_for = Some(project);
            self.boxes.clear();
            self.saved.clear();
            self.pending.clear();
        }
        if self.typed.is_some() {
            return;
        }
        let (global, own) = self.stored();
        for at in self.blocks.clone() {
            let block = BLOCKS[at].0;
            for (scope, set) in [("global", &global), ("project", &own)] {
                let key = (scope, block);
                let now = set[block].as_str().unwrap_or_default().to_string();
                if self.pending.contains(&key) {
                    if self.saved.get(&key).map(|s| s.trim()) == Some(now.trim()) {
                        self.pending.remove(&key);
                    }
                    continue;
                }
                if self.saved.get(&key) != Some(&now) {
                    self.boxes.insert(key, now.clone());
                    self.saved.insert(key, now);
                }
            }
        }
    }

    /// Saves what was typed once typing pauses, or now: only the boxes changed, so one edited elsewhere is kept.
    pub fn flush(&mut self, now: bool) {
        let Some(at) = self.typed else { return };
        if !now && at.elapsed() < SAVE_DELAY {
            if self.waking_for == Some(at) {
                return;
            }
            self.waking_for = Some(at);
            #[cfg(test)]
            WAKERS.with(|n| n.set(n.get() + 1));
            let wake = self.wake.clone();
            let left = SAVE_DELAY.saturating_sub(at.elapsed());
            taskproxy::app::spawn(async move {
                tokio::time::sleep(left).await;
                wake();
            });
            return;
        }
        self.typed = None;
        let changed: Vec<Key> = self.boxes.iter().filter(|(key, text)| self.saved.get(*key) != Some(*text)).map(|(key, _)| *key).collect();
        let globals = self.taken(&changed, "global");
        if !globals.is_empty() {
            self.save_in_turn(None, globals);
        }
        let Some(Some(project)) = self.boxes_for.clone() else { return };
        if !changed.iter().any(|k| k.0 == "project") {
            return;
        }
        // Typed for a project that is no longer open, so it must not go into the one that is.
        if self.open_project_id().as_deref() != Some(project.as_str()) {
            self.note = Some(String::from("What you typed for the project wasn't saved, as another project was opened first. Open it again to type it there."));
            return;
        }
        let owns = self.taken(&changed, "project");
        self.save_in_turn(Some(project), owns);
    }

    /// The boxes of `scope` among those `changed`, each block's text, now counted as saved and waiting to land.
    fn taken(&mut self, changed: &[Key], scope: &str) -> Vec<(&'static str, String)> {
        let mut texts = Vec::new();
        for key in changed.iter().copied().filter(|k| k.0 == scope) {
            let text = self.boxes[&key].clone();
            self.saved.insert(key, text.clone());
            self.pending.insert(key);
            texts.push((key.1, text));
        }
        texts
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        self.flush(false);
        self.sync();
        if let Some(failed) = self.failed.lock().ok().and_then(|mut f| f.take()) {
            self.note = Some(failed);
        }
        if let Some(note) = self.note.clone()
            && crate::widgets::alert(ui, &note, "warning", true)
        {
            self.note = None;
        }
        let names: Vec<&str> = self.blocks.iter().map(|at| BLOCKS[*at].1).collect();
        self.block = self.block.min(names.len() - 1);
        ui.tabs(&mut self.block, &names);
        let (block, _, about, example) = BLOCKS[self.blocks[self.block]];
        ui.wrapped_label(about);
        if let Some(text) = taskproxy::shell_view::ai_built_in(block) {
            let bg = ui.theme().code_bg;
            ui.frame(bg, 8.0, |ui| {
                ui.label("Always sent first, built in:");
                ui.wrapped_label(text);
                ui.small("What you write below is sent after this, adding to it or changing it, never replacing it. This project's box, when it has text, is used in place of the global box.");
            });
        }
        let project = open_project(&self.app).map(|o| o.name);
        let scopes: Vec<(&'static str, String)> = std::iter::once(("global", String::from("Global, for every project"))).chain(project.clone().map(|name| ("project", format!("This Project, only for {name}")))).collect();
        for (scope, label) in scopes {
            ui.label(&label);
            let text = self.boxes.entry((scope, block)).or_default();
            if crate::layout::markdown_editor(ui, &self.app, (scope, block), text, crate::layout::MarkdownEditor::new(example, 4)).changed {
                self.typed = Some(Instant::now());
            }
            if scope == "global"
                && let Some(name) = &project
                && self.boxes.get(&("project", block)).is_some_and(|t| !t.trim().is_empty())
            {
                ui.small(&format!("Not used in {name}, which has its own below."));
            }
        }
    }
}

impl Drop for Editor {
    /// What was typed and not saved yet is saved as it goes.
    fn drop(&mut self) {
        self.flush(true);
    }
}

/// A Write with AI row's Instructions for AI: its book button, and the dialog it opens with the shared instructions
/// and the integration's.
#[derive(Default)]
pub struct Instructions {
    editor: Option<Editor>,
}

impl Instructions {
    /// Whether its dialog is open.
    #[cfg(test)]
    pub fn is_open(&self) -> bool {
        self.editor.is_some()
    }

    /// Saves what's typed in its dialog now, as the window closes.
    pub fn flush(&mut self) {
        if let Some(editor) = self.editor.as_mut() {
            editor.flush(true);
        }
    }

    /// The button, and its dialog while open, for `integration`'s instructions.
    pub fn ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Wake, integration: &str) {
        if crate::widgets::icon_only_button(ui, "book", LABEL, "secondary").clicked() && self.editor.is_none() {
            self.editor = Some(Editor::for_integration(app.clone(), wake.clone(), integration));
        }
        self.dialog_ui(ui);
    }

    fn dialog_ui(&mut self, ui: &mut Ui) {
        let Some(editor) = self.editor.as_mut() else { return };
        let mut open = true;
        // (As wide as the web one's 48em, narrower when the window is)
        let width = 48.0 * ui.theme().text_size;
        Dialog::new(LABEL).width(width).show(ui, &mut open, |ui| {
            editor.ui(ui);
            ui.add_space(6.0);
            // (Done at the dialog's right, as Erik's standard has a panel's primary action)
            if crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::new("Done", "primary")]).1[0].clicked() {
                ui.close_dialog();
            }
        });
        if !open {
            // (Dropping it saves what's typed)
            self.editor = None;
        }
    }
}

/// How a row's button reads: its label and icon, and its label while busy.
pub struct Look {
    pub label: &'static str,
    pub icon: &'static str,
    pub busy: &'static str,
}

/// Write with AI, as most rows have it.
pub const WRITE: Look = Look { label: "Write with AI", icon: "sparkles", busy: "Writing" };

/// Whether a row's request can be sent: `Ready`, `Busy` (its own running, Cancel shown), or `Waiting` for another
/// request to finish (its button unavailable).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ready,
    Busy,
    Waiting,
}

impl State {
    /// Busy when this row's own request runs, waiting when another's does.
    pub fn of(busy: bool, other: bool) -> State {
        if busy {
            State::Busy
        } else if other {
            State::Waiting
        } else {
            State::Ready
        }
    }
}

/// What was pressed in a row's buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pressed {
    Write,
    Cancel,
}

/// A row's buttons after its model picker, as `app-ai-action` has them: `look`'s button in tertiary with its icon,
/// or while busy its busy label with an hourglass, unavailable, and Cancel in warning with an xmark; then
/// Instructions for AI for `integration`.
pub fn action_ui(ui: &mut Ui, look: &Look, state: State, instructions: &mut Instructions, app: &AppCtx, wake: &Wake, integration: &str) -> Option<Pressed> {
    let mut pressed = None;
    if state == State::Busy {
        ui.add_enabled(false, |ui| crate::widgets::icon_button(ui, "hourglass", look.busy, "tertiary"));
        if crate::widgets::icon_button(ui, "xmark", "Cancel", "warning").clicked() {
            pressed = Some(Pressed::Cancel);
        }
    } else if ui.add_enabled(state == State::Ready, |ui| crate::widgets::icon_button(ui, look.icon, look.label, "tertiary")).clicked() {
        pressed = Some(Pressed::Write);
    }
    instructions.ui(ui, app, wake, integration);
    pressed
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// An app with a project open (read without the keychain, as its files don't exist yet).
    async fn app() -> (AppCtx, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let args = Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap();
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_project_data", args).await.unwrap();
        (app, dir)
    }

    /// Steps the harness until `done`, as saving goes through the app's runtime, failing after 60 s (only to end a
    /// test that would hang).
    async fn until(harness: &mut Harness<'_>, mut done: impl FnMut() -> bool) {
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        loop {
            harness.step();
            if done() {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "never happened");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        crate::ui::settled(harness).await;
    }

    /// What's typed for the project, saved while a model chosen for it is still on its way, keeps the model: it's read
    /// in its turn (2026-12-10: read as the frame saw it, the box's save put the model back). The app's saves wait
    /// until the test lets them go.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_box_saved_while_a_model_is_on_its_way_keeps_the_model() {
        let (app, _dir) = app().await;
        let id = project_variables(&app).unwrap().0;
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        // (A model chosen for the project, read and saved in its turn as Settings' Default Models does)
        let (model_app, model_id) = (app.clone(), id.clone());
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let ai = json!({ "models": { "git": { "provider": "p", "model": "m" } } });
            let args = Args::new(json!({ "id": model_id, "patch": { "set": { "_ai": ai } }, "screen": "test" })).unwrap();
            taskproxy::commands::from_window(&model_app, crate::host::WINDOW, "patch_project_data", args).await.unwrap();
        });
        let mut editor = Editor::all(app.clone(), Arc::new(|| {}));
        editor.boxes_for = Some(Some(id));
        editor.boxes.insert(("project", "git"), String::from("Mine"));
        editor.typed = Some(Instant::now());
        editor.flush(true);
        drop(release);
        let work = taskproxy::app::settle::here();
        while work.going() > 0 {
            tokio::task::yield_now().await;
        }
        let ai = project_value(&app, "_ai").unwrap().1;
        assert_eq!(ai["instructions"]["git"], json!("Mine"));
        assert_eq!(ai["models"]["git"]["model"], json!("m"), "the model kept: {ai}");
    }

    /// A save that doesn't land, as for a project closed before it went in, says so in the note (2026-12-09: its
    /// answer was dropped, and what was typed was lost without a word).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_save_that_doesnt_land_says_so() {
        let (app, _dir) = app().await;
        let editor = Rc::new(RefCell::new(Editor::all(app.clone(), Arc::new(|| {}))));
        let drawn = editor.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(fabric_ui::vec2(1000.0, 900.0)).step();
        crate::ui::settled(&mut harness).await;
        editor.borrow().save_in_turn(Some(String::from("a closed project")), vec![("git", String::from("Mine"))]);
        crate::ui::settled(&mut harness).await;
        let note = editor.borrow().note.clone().unwrap_or_default();
        assert!(note.contains("wasn't saved") && note.contains("project closed"), "{note}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_rows_book_button_opens_its_integrations_instructions_and_saves_what_is_typed_in_each_scope() {
        let (app, _dir) = app().await;
        let wake: Wake = Arc::new(|| {});
        let row = Rc::new(RefCell::new(Instructions::default()));
        let drawn = row.clone();
        let (a, w) = (app.clone(), wake.clone());
        let mut harness = Harness::new(move |ui| {
            ui.horizontal(|ui| drawn.borrow_mut().ui(ui, &a, &w, "git"));
        });
        harness.set_size(fabric_ui::vec2(1000.0, 900.0)).step();
        assert!(harness.query(Role::Dialog, LABEL).is_none());
        harness.click(Role::Button, LABEL).step();
        assert!(harness.query(Role::Dialog, LABEL).is_some(), "the dialog opened");
        // The shared tab and the integration's, starting on its own, with its built-in instructions shown
        assert_eq!(row.borrow().editor.as_ref().unwrap().block_names(), vec!["shared", "git"]);
        assert_eq!(row.borrow().editor.as_ref().unwrap().block, 1);
        let built_in = taskproxy::shell_view::ai_built_in("git").unwrap();
        assert!(harness.query(Role::Label, built_in).is_some(), "its built-in instructions show");
        // Global, then This Project's, each typed and saved
        let example = BLOCKS[1].3;
        let boxes = harness.all(Role::MultilineTextInput).into_iter().filter(|n| n.label == example).collect::<Vec<_>>();
        assert_eq!(boxes.len(), 2, "a global box and the project's");
        harness.click_at(boxes[0].rect.center()).step();
        harness.type_text("One line each").step();
        harness.click_at(boxes[1].rect.center()).step();
        harness.type_text("Mine").step();
        assert!(harness.query(Role::Label, "Not used in repo, which has its own below.").is_some(), "says the project's replaces the global box");
        harness.click(Role::Button, "Done").step();
        assert!(!row.borrow().is_open(), "Done closes it");
        let checked = app.clone();
        // (Each scope is saved by its own request, which can land in either order)
        until(&mut harness, move || crate::ai::instructions_for(&checked, "git") == vec![String::from("Mine")] && app_value(&checked, "app-ai-instructions")["git"] == json!("One line each")).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_dialogs_done_button_is_at_its_bottom_right() {
        let (app, _dir) = app().await;
        let wake: Wake = Arc::new(|| {});
        let mut row = Instructions::default();
        let mut harness = Harness::new(move |ui| {
            ui.horizontal(|ui| row.ui(ui, &app, &wake, "git"));
        });
        harness.set_size(fabric_ui::vec2(1000.0, 900.0)).step();
        harness.click(Role::Button, LABEL).step();
        let dialog = harness.get(Role::Dialog, LABEL).rect;
        let done = harness.get(Role::Button, "Done").rect;
        assert!(done.center().x > dialog.center().x && done.max.x <= dialog.max.x, "Done at the dialog's right, inside it: {done:?} in {dialog:?}");
        let below = harness.all(Role::MultilineTextInput).into_iter().map(|n| n.rect.max.y).fold(f32::MIN, f32::max);
        assert!(done.min.y >= below, "below its instructions");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_box_shows_what_was_saved_elsewhere_and_saving_it_keeps_the_other_blocks() {
        let (app, _dir) = app().await;
        let editor = Rc::new(RefCell::new(Editor::for_integration(app.clone(), Arc::new(|| {}), "files")));
        let drawn = editor.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(fabric_ui::vec2(1000.0, 900.0)).step();
        // Saved by another editor (Settings' tab, say) after this one read the boxes
        let args = Args::new(json!({ "patch": { "set": { "app-ai-instructions": { "files": "Elsewhere", "git": "Kept" } } }, "screen": "test" })).unwrap();
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await.unwrap();
        harness.step();
        assert_eq!(editor.borrow().boxes.get(&("global", "files")).map(String::as_str), Some("Elsewhere"));
        let example = BLOCKS[5].3;
        harness.click(Role::MultilineTextInput, example).step();
        harness.type_text("!").step();
        editor.borrow_mut().flush(true);
        let checked = app.clone();
        until(&mut harness, move || app_value(&checked, "app-ai-instructions")["files"].as_str().is_some_and(|t| t.contains('!'))).await;
        assert_eq!(app_value(&app, "app-ai-instructions")["git"], json!("Kept"), "a block it doesn't show is kept");
    }

    #[tokio::test]
    async fn a_rows_buttons_are_its_action_then_cancel_while_busy_then_instructions() {
        let busy = Rc::new(RefCell::new(false));
        let pressed = Rc::new(RefCell::new(Vec::new()));
        let (b, p) = (busy.clone(), pressed.clone());
        let (app, _dir) = app().await;
        let wake: Wake = Arc::new(|| {});
        let mut instructions = Instructions::default();
        let mut harness = Harness::new(move |ui| {
            ui.horizontal(|ui| {
                if let Some(it) = action_ui(ui, &WRITE, State::of(*b.borrow(), false), &mut instructions, &app, &wake, "pages") {
                    p.borrow_mut().push(it);
                }
            });
        });
        harness.step();
        let labels = |h: &Harness| h.all(Role::Button).into_iter().map(|n| n.label).collect::<Vec<_>>();
        assert_eq!(labels(&harness), vec!["Write with AI", LABEL]);
        harness.click(Role::Button, "Write with AI").step();
        *busy.borrow_mut() = true;
        harness.step();
        assert_eq!(labels(&harness), vec!["Writing", "Cancel", LABEL]);
        assert!(harness.get(Role::Button, "Writing").disabled, "not pressed again while busy");
        harness.click(Role::Button, "Cancel").step();
        assert_eq!(*pressed.borrow(), vec![Pressed::Write, Pressed::Cancel]);
    }

    /// While typing waits to be saved, one waker waits for it, however many frames draw meanwhile (each frame started
    /// one, thousands of timers); typing again gets one of its own.
    #[tokio::test(flavor = "multi_thread")]
    async fn one_waker_waits_for_typing_however_many_frames_draw() {
        let (app, _dir) = app().await;
        let mut editor = Editor::all(app, Arc::new(|| {}));
        let before = WAKERS.with(|n| n.get());
        editor.typed = Some(Instant::now());
        for _ in 0..5 {
            editor.flush(false);
        }
        assert_eq!(WAKERS.with(|n| n.get()) - before, 1);
        editor.typed = Some(Instant::now() + Duration::from_millis(1));
        editor.flush(false);
        assert_eq!(WAKERS.with(|n| n.get()) - before, 2);
    }
}
