//! The app's shared screen layout, so every screen, panel and dialog is laid out the same way (the UI Standards page
//! in `.taskproxy/pages/` says when to use each):
//!
//! - `screen_header`: a screen's title on the left, its main actions at the right of the same row (below it, still at
//!   the right, when there isn't room), an optional line under it saying what the screen is.
//! - `toolbar`: the row under the header: switches and filters at the left, actions at the right.
//! - `section` and `section_header`: a titled part of a screen, the same gap above each.
//! - `empty_state`: what a list would hold, and the action that adds the first.
//! - `list_detail`: a list beside the item chosen, one at a time when there isn't room for both.
//! - `chip_toggles`: a labelled row of toggle chips (filters, statuses, tags).
//! - `DialogForm`: an add or edit dialog: fields scrolling, a hint or alert above the buttons, Cancel then a danger
//!   action at the left, the primary action at the right, always in sight.
//! - `markdown_editor`: markdown typed beside its live preview (`split_collapsing`, "Markdown" | "Preview"), both or
//!   either alone, the choice kept app-wide in `app-markdown-view`.

use crate::widgets::{Action, action_row};
use fabric_ui::widgets::{Dialog, SplitOptions, SplitPane};
use fabric_ui::{Response, Role, Ui};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::sync::{Arc, Mutex, Weak};
use taskproxy::app::{AppCtx, OrderedTurns};

/// The space above a section, and between a screen's header and what follows.
pub const SECTION_GAP: f32 = 12.0;
/// The space between rows inside a section.
pub const ROW_GAP: f32 = 6.0;

/// A screen's header: `title` as its heading at the left, `actions` (the primary one last) at the right of the same
/// row, or below it at the right when the row is too narrow, wrapping from the left when even they don't fit; then
/// `subtitle` (what the screen is) under it. Returns the actions' responses, in order.
pub fn screen_header(ui: &mut Ui, title: &str, subtitle: Option<&str>, actions: &[Action]) -> Vec<Response> {
    let (_, pressed) = action_row(
        ui,
        |ui| {
            ui.heading(title);
        },
        actions,
    );
    if let Some(subtitle) = subtitle.filter(|s| !s.is_empty()) {
        ui.wrapped_label(subtitle);
    }
    ui.add_space(ROW_GAP);
    pressed
}

/// The row under a screen's header: what `left` draws (a scope switch, a search, filters) from the left, and `actions`
/// at the right, as `action_row` places them. Returns what `left` returned and the actions' responses.
pub fn toolbar<R>(ui: &mut Ui, left: impl FnOnce(&mut Ui) -> R, actions: &[Action]) -> (R, Vec<Response>) {
    let r = action_row(ui, left, actions);
    ui.add_space(ROW_GAP);
    r
}

/// A titled part of a screen: `SECTION_GAP` above it, `title` in bold, `hint` in small text under it when given, then
/// what `f` draws.
pub fn section<R>(ui: &mut Ui, title: &str, hint: Option<&str>, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.add_space(SECTION_GAP);
    crate::widgets::strong(ui, title);
    if let Some(hint) = hint.filter(|h| !h.is_empty()) {
        ui.small(hint);
    }
    f(ui)
}

/// A section's title in bold with `actions` at the right of its row (an item's Edit, a list's Add). Returns the
/// actions' responses, in order.
pub fn section_header(ui: &mut Ui, title: &str, actions: &[Action]) -> Vec<Response> {
    ui.add_space(SECTION_GAP);
    action_row(
        ui,
        |ui| {
            crate::widgets::row_strong(ui, title);
        },
        actions,
    )
    .1
}

/// What a list shows while it's empty: `title` in bold, `what` (what it would hold, and why you'd want it), and
/// `action` (the one that adds the first) at the right, in a bordered card. Returns whether the action was clicked.
pub fn empty_state(ui: &mut Ui, title: &str, what: &str, action: Option<Action>) -> bool {
    let accent = crate::widgets::color(ui, "info");
    let (clicked, _) = crate::widgets::bordered(ui, fabric_ui::Color::TRANSPARENT, accent, |ui| {
        crate::widgets::strong(ui, title);
        ui.wrapped_label(what);
        match action {
            Some(action) => action_row(ui, |_| {}, &[action]).1[0].clicked(),
            None => false,
        }
    });
    clicked
}

/// How `list_detail` lays out a list and the item chosen.
#[derive(Clone, Copy, Debug)]
pub struct ListDetail<'a> {
    /// The splitter's name for a screen reader ("Items and the item chosen").
    pub label: &'a str,
    /// The panes' names, on the strip that shows the other when there's room for one ("Items", "Item").
    pub names: (&'a str, &'a str),
    /// The list's share of the width until the splitter is moved (0.42: 42%).
    pub share: f32,
    /// The least each pane is given: narrower than both, one shows at a time.
    pub min: (f32, f32),
}

impl<'a> ListDetail<'a> {
    pub fn new(label: &'a str, names: (&'a str, &'a str)) -> ListDetail<'a> {
        ListDetail { label, names, share: 0.42, min: (260.0, 320.0) }
    }
}

/// A list beside the item chosen, the splitter between them, down to the bottom of `ui`: one at a time, with a strip
/// that shows the other, when there isn't room for both. `show` brings a pane forward while only one fits (the item
/// when one is chosen, the list when it's let go): pass it the frame the choice changes. Returns what each pane drew.
pub fn list_detail<A, B>(ui: &mut Ui, id: &str, layout: ListDetail, show: Option<SplitPane>, list: impl FnOnce(&mut Ui) -> A, detail: impl FnOnce(&mut Ui) -> B) -> (Option<A>, Option<B>) {
    if let Some(pane) = show {
        ui.show_split_pane(id, pane);
    }
    let initial = (ui.available_width() * layout.share).max(layout.min.0);
    let options = SplitOptions::horizontal(layout.label, initial).min(layout.min.0, layout.min.1).alone_first(SplitPane::First);
    let r = ui.split_collapsing(id, options, layout.names, false, list, detail);
    (r.first, r.second)
}

/// A toggle chip in `chip_toggles`: what it says, what a screen reader calls it, and whether it's on.
#[derive(Clone, Debug)]
pub struct Chip<'a> {
    pub text: &'a str,
    pub access: &'a str,
    pub on: bool,
}

impl<'a> Chip<'a> {
    pub fn new(text: &'a str, on: bool) -> Chip<'a> {
        Chip { text, access: text, on }
    }

    /// Named `access` to a screen reader ("Show Features" for a chip saying "Features").
    pub fn named(mut self, access: &'a str) -> Chip<'a> {
        self.access = access;
        self
    }
}

/// `count` boxes side by side, each only as wide as what's in it, wrapping onto another row when the next doesn't
/// fit, each bordered on the group colour so what's in one clearly goes together; `f` draws box `at`.
pub fn boxes(ui: &mut Ui, id: &str, count: usize, f: impl FnMut(usize, &mut Ui)) {
    let (bg, line) = (ui.theme().group_bg, ui.theme().text.alpha(0.25));
    ui.fitted_boxes(id, count, bg, Some(line), f);
}

/// A row of toggle chips in small text after `label` (none for no label), wrapping, then what `after` draws on the
/// same row (a button that edits the chips offered). Returns which chip was clicked, and what `after` returned.
pub fn chip_toggles<R>(ui: &mut Ui, label: Option<&str>, chips: &[Chip], after: impl FnOnce(&mut Ui) -> R) -> (Option<usize>, R) {
    crate::widgets::small(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            if let Some(label) = label {
                crate::widgets::row_label(ui, label);
            }
            let mut clicked = None;
            for (at, chip) in chips.iter().enumerate() {
                let r = ui.push_id(("chip", at), |ui| ui.selectable(chip.on, chip.text));
                ui.access(&r, Role::ToggleButton, chip.access).selected = Some(chip.on);
                if r.clicked() {
                    clicked = Some(at);
                }
            }
            (clicked, after(ui))
        })
    })
}

/// An add or edit dialog, as every one in the app is laid out: its fields scrolling in what the window has room for,
/// then a hint or an alert, then its buttons, always in sight: Cancel, then a danger action (Delete) at the left, the
/// primary action at the right.
pub struct DialogForm<'a> {
    title: &'a str,
    most_width: f32,
    cancel: &'a str,
    danger: Option<Action<'a>>,
    actions: Vec<Action<'a>>,
    hint: Option<&'a str>,
    alert: Option<(&'a str, &'a str)>,
}

/// What happened in a `DialogForm` this frame.
#[derive(Debug, Default)]
pub struct FormAnswer<R> {
    /// What the fields returned (None while it's closed).
    pub fields: Option<R>,
    /// Cancel was clicked, or the dialog was closed (Escape, its close button).
    pub cancelled: bool,
    /// The danger action was clicked.
    pub danger: bool,
    /// Which of the actions was clicked (only one that's enabled).
    pub pressed: Option<usize>,
    /// The alert's close button was clicked.
    pub alert_closed: bool,
}

impl<R> FormAnswer<R> {
    /// Whether it stays open: nothing closed it (an action closes it when the app says so).
    pub fn stays_open(&self) -> bool {
        !self.cancelled
    }
}

impl<'a> DialogForm<'a> {
    /// A dialog titled `title` whose buttons are Cancel and `actions` (the primary one last).
    pub fn new(title: &'a str, actions: &[Action<'a>]) -> DialogForm<'a> {
        DialogForm { title, most_width: 640.0, cancel: "Cancel", danger: None, actions: actions.to_vec(), hint: None, alert: None }
    }

    /// At most `width` wide (narrower when the window is).
    pub fn width(mut self, width: f32) -> Self {
        self.most_width = width;
        self
    }

    /// Cancel's text ("Close", "Back").
    pub fn cancel(mut self, text: &'a str) -> Self {
        self.cancel = text;
        self
    }

    /// A danger action (Delete) at the left, after Cancel.
    pub fn danger(mut self, action: Option<Action<'a>>) -> Self {
        self.danger = action;
        self
    }

    /// Small text above the buttons (why Save isn't ready yet).
    pub fn hint(mut self, hint: Option<&'a str>) -> Self {
        self.hint = hint;
        self
    }

    /// An alert above the buttons (`text`, Web UI's `variant`), closable: what an action said.
    pub fn alert(mut self, alert: Option<(&'a str, &'a str)>) -> Self {
        self.alert = alert;
        self
    }

    /// The width it's given and the height its fields scroll in, for a window of `window`.
    fn room(&self, ui: &mut Ui) -> (f32, f32) {
        let window = ui.ctx().window_rect();
        let width = (window.map_or(self.most_width, |r| r.width()) - 32.0).clamp(280.0_f32.min(self.most_width), self.most_width);
        let room = (window.map_or(600.0, |r| r.height()) - 220.0).max(160.0);
        (width, room)
    }

    /// Draws it while `open`, `fields` drawing its fields.
    pub fn show<R>(self, ui: &mut Ui, open: &mut bool, fields: impl FnOnce(&mut Ui) -> R) -> FormAnswer<R> {
        let (width, room) = self.room(ui);
        let was_open = *open;
        let mut answer = FormAnswer { fields: None, cancelled: false, danger: false, pressed: None, alert_closed: false };
        let id = self.title.to_string();
        Dialog::new(self.title).width(width).show(ui, open, |ui| {
            // (As tall as its fields, up to the room the window leaves, 2026-12-08: a two-field dialog filled the window)
            answer.fields = Some(ui.scroll_area_fitted(("form", id.as_str()), room, fields));
            if let Some((text, variant)) = self.alert {
                answer.alert_closed = crate::widgets::alert(ui, text, variant, true);
            }
            if let Some(hint) = self.hint {
                ui.small(hint);
            }
            let ((cancel, danger), pressed) = action_row(
                ui,
                |ui| {
                    ui.horizontal(|ui| {
                        let cancel = crate::widgets::dialog_cancel(ui, self.cancel);
                        let danger = self.danger.as_ref().is_some_and(|d| d.ui(ui).clicked());
                        (cancel, danger)
                    })
                },
                &self.actions,
            );
            answer.cancelled = cancel;
            answer.danger = danger;
            answer.pressed = pressed.iter().zip(&self.actions).position(|(r, a)| r.clicked() && a.enabled);
        });
        // Cancel (Close) closes it, as its close button does (2026-12-09: a plugin's picture opened larger closed only
        // by its close button, its caller looking at `open` alone)
        if answer.cancelled {
            *open = false;
        }
        if was_open && !*open {
            answer.cancelled = true;
        }
        answer
    }
}

/// Opens a web or mail link clicked in drawn markdown (a description, a preview) in the browser; anything else is left.
/// `failed` is given why it couldn't be opened, for the screen to say by the link (2026-12-09: the failure was
/// dropped, and the link did nothing without a word).
pub fn open_link(app: &AppCtx, url: &str, failed: impl FnOnce(String) + Send + 'static) {
    if !["https://", "http://", "mailto:"].iter().any(|s| url.starts_with(s)) {
        return;
    }
    let (app, args) = (app.clone(), json!({ "url": url }));
    drop(taskproxy::app::spawn(async move {
        let opened = match taskproxy::commands::Args::new(args) {
            Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "open_url", args).await.map(|_| ()),
            Err(err) => Err(err),
        };
        if let Err(err) = opened {
            failed(err);
        }
    }));
}

/// Failures of saves started where nothing waits for their answer, kept per app (by its turns, `AppCtx::turns`, each
/// app's own) until a screen of that app takes them to say.
pub struct AppFailures(Mutex<Vec<(Weak<OrderedTurns>, String)>>);

impl AppFailures {
    pub const fn new() -> Self {
        AppFailures(Mutex::new(Vec::new()))
    }

    /// Keeps why one of `app`'s saves failed, letting go of those of apps that have ended.
    pub fn push(&self, app: &AppCtx, err: String) {
        if let Ok(mut failed) = self.0.lock() {
            failed.retain(|(turns, _)| turns.strong_count() > 0);
            failed.push((Arc::downgrade(&app.turns()), err));
        }
    }

    /// Why `app`'s saves failed since last asked.
    pub fn take(&self, app: &AppCtx) -> Vec<String> {
        let turns = app.turns();
        let Ok(mut failed) = self.0.lock() else { return Vec::new() };
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut *failed).into_iter().partition(|(t, _)| std::ptr::eq(t.as_ptr(), Arc::as_ptr(&turns)));
        *failed = rest;
        mine.into_iter().map(|(_, err)| err).collect()
    }
}

/// Markdown views chosen that couldn't be kept (`set_markdown_view`), said by the View switch.
static VIEW_FAILED: AppFailures = AppFailures::new();

/// The app data key the markdown editors' view is kept in: "both", "markdown" or "preview".
pub const MARKDOWN_VIEW_KEY: &str = "app-markdown-view";

/// How a markdown editor shows: the markdown and its preview side by side, or one of them alone.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkdownView {
    #[default]
    Both,
    Markdown,
    Preview,
}

impl MarkdownView {
    pub const NAMES: [&'static str; 3] = ["Both", "Markdown", "Preview"];
    const KEPT: [&'static str; 3] = ["both", "markdown", "preview"];

    fn at(self) -> usize {
        match self {
            MarkdownView::Both => 0,
            MarkdownView::Markdown => 1,
            MarkdownView::Preview => 2,
        }
    }

    fn of(at: usize) -> MarkdownView {
        [MarkdownView::Both, MarkdownView::Markdown, MarkdownView::Preview][at.min(2)]
    }

    /// As kept in app data (anything else is Both).
    pub fn read(value: &Value) -> MarkdownView {
        value.as_str().and_then(|s| Self::KEPT.iter().position(|k| *k == s)).map_or(MarkdownView::Both, Self::of)
    }

    pub fn kept(self) -> &'static str {
        Self::KEPT[self.at()]
    }
}

/// The view as this thread knows it: what app data said last, the view shown, and the views sent to app data that
/// haven't landed yet (in the order sent, as `spawn_ordered` sends them).
#[derive(Default)]
struct KnownView {
    read: Value,
    view: MarkdownView,
    sent: Vec<&'static str>,
    /// Why the view chosen couldn't be kept, said by the View switch until closed.
    failed: Option<String>,
}

thread_local! {
    /// A view chosen shows at once, before the patch keeping it lands, and isn't undone by an earlier choice's patch
    /// landing after it; a change to app data from elsewhere (another screen, a synced computer) is followed.
    static VIEW: RefCell<Option<KnownView>> = const { RefCell::new(None) };
}

/// The markdown editors' view now.
pub fn markdown_view(app: &AppCtx) -> MarkdownView {
    let kept = taskproxy::shell_view::app_value(app, MARKDOWN_VIEW_KEY);
    VIEW.with(|v| {
        let mut v = v.borrow_mut();
        let known = v.get_or_insert_with(|| KnownView { read: kept.clone(), view: MarkdownView::read(&kept), sent: Vec::new(), failed: None });
        if known.read != kept {
            match known.sent.iter().position(|s| kept.as_str() == Some(*s)) {
                // One of ours landed: those sent before it have too
                Some(at) => {
                    known.sent.drain(..=at);
                }
                // From elsewhere: followed
                None => {
                    known.sent.clear();
                    known.view = MarkdownView::read(&kept);
                }
            }
            known.read = kept;
        }
        known.view
    })
}

/// Sets the markdown editors' view, keeping it in app data.
pub fn set_markdown_view(app: &AppCtx, view: MarkdownView) {
    markdown_view(app);
    VIEW.with(|v| {
        if let Some(known) = v.borrow_mut().as_mut() {
            known.view = view;
            known.sent.push(view.kept());
        }
    });
    let args = json!({ "patch": { "set": { MARKDOWN_VIEW_KEY: view.kept() } }, "screen": "native-markdown" });
    let app = app.clone();
    taskproxy::app::spawn_ordered(app.turns(), async move {
        let kept = match taskproxy::commands::Args::new(args) {
            Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await.map(|_| ()),
            Err(err) => Err(err),
        };
        if let Err(err) = kept {
            VIEW_FAILED.push(&app, err);
        }
    });
}

/// Says, by the View switch, why the view chosen couldn't be kept (2026-12-09: the failure was dropped, and the view
/// came back as it was after a restart), until closed.
fn view_failed_ui(ui: &mut Ui, app: &AppCtx) {
    let taken = VIEW_FAILED.take(app).pop();
    let failed = VIEW.with(|v| {
        let mut v = v.borrow_mut();
        let known = v.as_mut()?;
        if taken.is_some() {
            known.failed = taken;
        }
        known.failed.clone()
    });
    if let Some(err) = failed
        && crate::widgets::alert(ui, &format!("The view chosen couldn't be kept: {err}"), "warning", true)
    {
        VIEW.with(|v| {
            if let Some(known) = v.borrow_mut().as_mut() {
                known.failed = None;
            }
        });
    }
}

/// Forgets the view chosen on this thread (a test starting as the app does).
#[cfg(test)]
pub fn forget_markdown_view() {
    VIEW.with(|v| *v.borrow_mut() = None);
}

/// How a `markdown_editor` is drawn.
#[derive(Clone, Copy, Debug)]
pub struct MarkdownEditor<'a> {
    /// What the text field is called (its hint, read by a screen reader): "Instructions".
    pub hint: &'a str,
    /// Its height in lines of text.
    pub rows: usize,
    /// Web UI's colour framing the field ("" for the page's line).
    pub theme: &'a str,
}

impl<'a> MarkdownEditor<'a> {
    pub fn new(hint: &'a str, rows: usize) -> MarkdownEditor<'a> {
        MarkdownEditor { hint, rows, theme: "" }
    }

    pub fn theme(mut self, theme: &'a str) -> Self {
        self.theme = theme;
        self
    }
}

/// What a `markdown_editor` did this frame.
#[derive(Debug, Default)]
pub struct MarkdownEdit {
    /// The text changed.
    pub changed: bool,
    /// The text field, while it shows (for its caret, focus, and a paste the screen handles itself).
    pub field: Option<Response>,
    /// A link clicked in the preview.
    pub link: Option<String>,
}

/// Markdown typed beside its live preview, drawn as `webui_md::markdown_ui` draws markdown.
pub fn markdown_editor(ui: &mut Ui, app: &AppCtx, id: impl std::hash::Hash, text: &mut String, options: MarkdownEditor) -> MarkdownEdit {
    let mut link = None;
    let mut edit = markdown_editor_with(ui, app, id, text, options, |ui, text| link = crate::webui_md::markdown_ui(ui, text));
    edit.link = link;
    edit
}

/// `markdown_editor` with its preview drawn by `preview` (a page's segment drawn as the page draws it). The View
/// switch above it chooses Both (side by side), Markdown or Preview alone, kept app-wide for every editor; with one
/// alone, the strip at its side shows the other (and keeps that). Narrower than both need, one shows at a time, the
/// markdown first.
pub fn markdown_editor_with(ui: &mut Ui, app: &AppCtx, id: impl std::hash::Hash, text: &mut String, options: MarkdownEditor, preview: impl FnOnce(&mut Ui, &str)) -> MarkdownEdit {
    ui.push_id(("markdown-editor", id), |ui| {
        let mut view = markdown_view(app);
        // The View switch, at the right above it
        let mut at = view.at();
        let switch = crate::widgets::small(ui, |ui| {
            let width = ui.available_width();
            let names_w: f32 = MarkdownView::NAMES.iter().map(|n| ui.layout_text(n, ui.theme().text_size, None).size.x + ui.theme().button_padding.x * 2.0).sum();
            ui.horizontal(|ui| {
                ui.add_space((width - names_w - 2.0).max(0.0));
                ui.segmented(&mut at, &MarkdownView::NAMES)
            })
        });
        ui.tooltip(&switch, "Show the markdown and its preview side by side, or one of them alone. Every markdown editor shows the same.");
        if MarkdownView::of(at) != view {
            view = MarkdownView::of(at);
            set_markdown_view(app, view);
        }
        view_failed_ui(ui, app);
        let t = ui.theme().clone();
        let line = ui.ctx().fonts.line_height(fabric_ui::FontId::DEFAULT, t.text_size);
        let height = (line * options.rows.max(1) as f32 + t.button_padding.y * 2.0).ceil();
        let single = view != MarkdownView::Both;
        match view {
            MarkdownView::Markdown => ui.show_split_pane("split", SplitPane::First),
            MarkdownView::Preview => ui.show_split_pane("split", SplitPane::Second),
            MarkdownView::Both => {}
        }
        let text = RefCell::new(text);
        let split = SplitOptions::horizontal("Markdown and its preview", (ui.available_width() * 0.5).max(160.0)).min(200.0, 200.0).height(height).alone_first(SplitPane::First);
        let r = ui.split_collapsing(
            "split",
            split,
            ("Markdown", "Preview"),
            single,
            |ui| {
                let mut text = text.borrow_mut();
                crate::widgets::message_field(ui, &mut text, None, options.hint, options.rows, options.theme)
            },
            |ui| {
                let shown = text.borrow().to_string();
                ui.scroll_area("preview", height, |ui| {
                    if shown.trim().is_empty() {
                        ui.weak("Nothing written yet: the preview shows here as you type.");
                    } else {
                        preview(ui, &shown);
                    }
                });
            },
        );
        // A strip switching what shows alone keeps it
        if single && r.changed {
            let next = match r.alone {
                Some(SplitPane::First) => MarkdownView::Markdown,
                _ => MarkdownView::Preview,
            };
            if next != view {
                set_markdown_view(app, next);
            }
        }
        let changed = r.first.as_ref().is_some_and(|f| f.changed());
        MarkdownEdit { changed, field: r.first, link: None }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, vec2};
    use std::rc::Rc;

    fn app() -> (AppCtx, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        (app, dir)
    }

    #[test]
    fn a_screens_actions_are_at_the_right_of_its_title_and_below_it_when_narrow() {
        let mut h = Harness::new(|ui| {
            screen_header(ui, "Tasks", Some("The project's work."), &[Action::new("Import Pages", "secondary"), Action::new("New Item", "success")]);
        });
        h.set_size(vec2(900.0, 400.0)).step();
        let title = h.get(Role::Heading, "Tasks").rect;
        let (import, new) = (h.get(Role::Button, "Import Pages").rect, h.get(Role::Button, "New Item").rect);
        assert!(import.min.x > title.max.x && new.min.x > import.max.x, "after the title, the primary action last");
        assert!(new.min.y < title.max.y, "on the title's row");
        assert!(h.query(Role::Label, "The project's work.").is_some_and(|l| l.rect.min.y >= title.max.y), "what it is, under it");
        // Too narrow for the row: below the title, the primary action still last
        h.set_size(vec2(200.0, 400.0)).steps(2);
        let title = h.get(Role::Heading, "Tasks").rect;
        let new = h.get(Role::Button, "New Item").rect;
        assert!(new.min.y >= title.max.y, "below the title: {new:?} {title:?}");
        assert!(new.max.x <= 200.0 + 0.5, "in sight");
    }

    /// A dialog is only as tall as its fields need: a field or two leave the buttons under them however tall the
    /// window, not at the window's bottom (2026-12-08: Edit Item's two fields filled the window).
    #[test]
    fn a_dialog_with_few_fields_is_only_as_tall_as_they_need() {
        let mut h = Harness::new(|ui| {
            let mut open = true;
            let mut name = String::from("A name");
            DialogForm::new("Short Thing", &[Action::new("Save Short", "success")]).show(ui, &mut open, |ui| {
                crate::widgets::text_field(ui, "Name", &mut name, "Name", false);
            });
        });
        // (The buttons as far under the field in a window twice as tall as in one that just holds the dialog)
        let below = |h: &mut Harness<'_>, height: f32| {
            h.set_size(vec2(900.0, height)).steps(2);
            h.pass_time(1.0).steps(3);
            let (field, save) = (h.get(Role::TextInput, "Name").rect, h.get(Role::Button, "Save Short").rect);
            assert!(save.min.y > field.max.y && save.max.y <= height, "under the field, in the window: {field:?} {save:?}");
            save.min.y - field.max.y
        };
        let short = below(&mut h, 700.0);
        assert_eq!(below(&mut h, 1400.0), short, "no taller in a taller window");
    }

    /// Its Cancel (here Close) closes it for a caller that looks only at whether it's still open, as its close button
    /// does (2026-12-09: a plugin's picture opened larger closed only by the close button).
    #[test]
    fn a_dialog_forms_cancel_closes_it() {
        let mut h = Harness::new_state(
            |ui, open: &mut bool| {
                DialogForm::new("Picture", &[Action::new("Copy image", "secondary")]).cancel("Close").show(ui, open, |ui| {
                    ui.label("A picture");
                });
            },
            true,
        );
        h.set_size(vec2(900.0, 700.0)).step();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Close").steps(2);
        assert!(!*h.state_mut(), "closed");
    }

    #[test]
    fn a_dialog_forms_buttons_are_cancel_then_delete_at_the_left_and_save_at_the_right() {
        #[derive(Default)]
        struct S {
            open: bool,
            name: String,
            answer: Option<FormAnswer<()>>,
        }
        let mut h = Harness::new_state(
            |ui, s: &mut S| {
                if ui.button("Edit").clicked() {
                    s.open = true;
                }
                let answer = DialogForm::new("Edit Thing", &[Action::new("Save Thing", "success").enabled(!s.name.is_empty())])
                    .danger(Some(Action::icon("Delete", "trash", "danger")))
                    .hint(s.name.is_empty().then_some("Give it a name to save it."))
                    .show(ui, &mut s.open, |ui| {
                        crate::widgets::text_field(ui, "Name", &mut s.name, "Name", false);
                    });
                if !answer.stays_open() || answer.pressed.is_some() {
                    s.open = false;
                }
                if s.answer.is_none() && (answer.cancelled || answer.danger || answer.pressed.is_some()) {
                    s.answer = Some(answer);
                }
            },
            S::default(),
        );
        h.set_size(vec2(900.0, 700.0)).step();
        h.click(Role::Button, "Edit").step();
        h.pass_time(1.0).steps(2);
        let (cancel, delete, save) = (h.get(Role::Button, "Cancel").rect, h.get(Role::Button, "Delete").rect, h.get(Role::Button, "Save Thing").rect);
        assert!(cancel.max.x <= delete.min.x && delete.max.x < save.min.x, "Cancel, Delete, then Save");
        assert!(h.query(Role::Label, "Give it a name to save it.").is_some(), "why it can't be saved yet");
        assert!(h.get(Role::Button, "Save Thing").disabled);
        h.click(Role::Button, "Save Thing").step();
        assert!(h.state().answer.is_none(), "nothing pressed while it can't be");
        h.focus(Role::TextInput, "Name");
        h.type_text("Thing");
        h.step();
        h.click(Role::Button, "Save Thing").step();
        assert_eq!(h.state().answer.as_ref().and_then(|a| a.pressed), Some(0));
        // Delete is told apart from Cancel
        h.state_mut().answer = None;
        h.click(Role::Button, "Edit").step();
        h.pass_time(1.0).steps(2);
        h.click(Role::Button, "Delete").step();
        assert!(h.state().answer.as_ref().is_some_and(|a| a.danger && !a.cancelled));
    }

    #[test]
    fn chip_toggles_say_which_was_clicked_and_whether_each_is_on() {
        let mut h = Harness::new_state(
            |ui, on: &mut [bool; 2]| {
                let chips = [Chip::new("Bugs", on[0]).named("Show Bugs"), Chip::new("Ideas", on[1]).named("Show Ideas")];
                if let (Some(at), _) = chip_toggles(ui, Some("Show"), &chips, |_| {}) {
                    on[at] = !on[at];
                }
            },
            [false, true],
        );
        h.step();
        assert_eq!(h.get(Role::ToggleButton, "Show Ideas").selected, Some(true));
        h.click(Role::ToggleButton, "Show Bugs").step();
        assert_eq!(*h.state(), [true, true]);
        assert_eq!(h.get(Role::ToggleButton, "Show Bugs").selected, Some(true));
    }

    #[test]
    fn an_empty_state_says_what_the_list_holds_and_offers_the_first() {
        let mut h = Harness::new_state(
            |ui, added: &mut bool| {
                if empty_state(ui, "No parts yet", "A part is an app or a form.", Some(Action::icon("Add Part", "plus", "success"))) {
                    *added = true;
                }
            },
            false,
        );
        h.step();
        assert!(h.query(Role::Label, "A part is an app or a form.").is_some());
        h.click(Role::Button, "Add Part").step();
        assert!(*h.state());
    }

    #[test]
    fn a_list_and_its_item_share_the_width_or_show_one_at_a_time() {
        let mut h = Harness::new_state(
            |ui, show: &mut Option<SplitPane>| {
                let show = show.take();
                list_detail(ui, "things", ListDetail::new("Things and the thing chosen", ("Things", "Thing")), show, |ui| ui.label("The list"), |ui| ui.label("The thing"));
            },
            None,
        );
        h.set_size(vec2(1000.0, 500.0)).step();
        assert!(h.query(Role::Label, "The list").is_some() && h.query(Role::Label, "The thing").is_some());
        // Narrow: the list asked for, then the item
        h.set_size(vec2(400.0, 500.0));
        *h.state_mut() = Some(SplitPane::First);
        h.steps(2);
        assert!(h.query(Role::Label, "The list").is_some() && h.query(Role::Label, "The thing").is_none());
        *h.state_mut() = Some(SplitPane::Second);
        h.steps(2);
        assert!(h.query(Role::Label, "The thing").is_some() && h.query(Role::Label, "The list").is_none());
        h.click(Role::Button, "Things").step();
        assert!(h.query(Role::Label, "The list").is_some(), "its strip goes back to the list");
    }

    /// Views chosen one after another show the last, whatever order their patches land in (an earlier choice's
    /// patch landing after a newer choice once undid it); a change from elsewhere is followed.
    #[test]
    fn a_views_patch_landing_late_never_undoes_a_newer_choice() {
        let (app, _dir) = app();
        forget_markdown_view();
        let set = |value: &str| {
            let app = app.clone();
            let args = taskproxy::commands::Args::new(json!({ "patch": { "set": { MARKDOWN_VIEW_KEY: value } }, "screen": "test" })).unwrap();
            taskproxy::app::block_on(taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", args)).unwrap();
        };
        assert_eq!(markdown_view(&app), MarkdownView::Both);
        // (Sent here, as the editor does, then landed by hand in their order, the second not yet)
        VIEW.with(|v| {
            let mut v = v.borrow_mut();
            let known = v.as_mut().unwrap();
            known.view = MarkdownView::Markdown;
            known.sent = vec!["preview", "markdown"];
        });
        set("preview");
        assert_eq!(markdown_view(&app), MarkdownView::Markdown, "the first choice's patch landing doesn't undo the second");
        set("markdown");
        assert_eq!(markdown_view(&app), MarkdownView::Markdown);
        set("both");
        assert_eq!(markdown_view(&app), MarkdownView::Both, "a change from elsewhere is followed");
    }

    /// A view chosen that couldn't be kept is said by the View switch until closed, and a failure of another app's
    /// isn't said here.
    #[test]
    fn a_view_not_kept_is_said_by_the_switch() {
        let (app, _dir) = app();
        let (other, _other_dir) = self::app();
        forget_markdown_view();
        let mut text = String::from("Notes");
        let a = app.clone();
        let mut h = Harness::new(move |ui| {
            markdown_editor(ui, &a, "notes", &mut text, MarkdownEditor::new("Notes", 4));
        });
        h.set_size(vec2(1000.0, 600.0)).step();
        VIEW_FAILED.push(&other, String::from("Another app's."));
        h.step();
        assert!(h.query(Role::Label, "The view chosen couldn't be kept: Another app's.").is_none());
        VIEW_FAILED.push(&app, String::from("The disk is full."));
        h.step();
        h.get_label("The view chosen couldn't be kept: The disk is full.");
        assert_eq!(VIEW_FAILED.take(&other), vec![String::from("Another app's.")]);
    }

    /// Narrower than both need, the markdown shows first, its strip showing the preview.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_narrow_markdown_editor_shows_the_markdown_first() {
        let (app, _dir) = app();
        forget_markdown_view();
        let mut text = String::from("# Title");
        let mut h = Harness::new(move |ui| {
            markdown_editor(ui, &app, "narrow", &mut text, MarkdownEditor::new("Notes", 4));
        });
        h.set_size(vec2(360.0, 400.0)).steps(2);
        assert!(h.query(Role::MultilineTextInput, "Notes").is_some() && h.query(Role::Heading, "Title").is_none());
        h.click(Role::Button, "Preview").steps(2);
        assert!(h.query(Role::Heading, "Title").is_some());
    }

    /// The markdown and its preview, side by side, then either alone, the choice kept in app data for every editor
    /// (and a new one, as after a restart).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_markdown_editor_shows_both_or_either_alone_and_remembers_it() {
        let (app, _dir) = app();
        forget_markdown_view();
        let text = Rc::new(RefCell::new(String::from("## Hello\n\nSome *words*.")));
        let (drawn, a) = (text.clone(), app.clone());
        let mut h = Harness::new(move |ui| {
            markdown_editor(ui, &a, "notes", &mut drawn.borrow_mut(), MarkdownEditor::new("Notes", 6));
        });
        h.set_size(vec2(1000.0, 600.0)).step();
        let field = || Role::MultilineTextInput;
        assert!(h.query(field(), "Notes").is_some(), "the markdown");
        assert!(h.query(Role::Heading, "Hello").is_some(), "and its preview");
        // Typed: the preview follows at once
        h.focus(field(), "Notes");
        h.press(fabric_ui::Key::End);
        h.type_text("\n\nMore");
        h.steps(2);
        assert!(text.borrow().ends_with("More"));
        assert!(h.query(Role::Paragraph, "More").is_some(), "the preview follows: {}", h.tree().dump());
        // The preview alone
        h.click(Role::RadioButton, "Preview").steps(2);
        assert!(h.query(field(), "Notes").is_none() && h.query(Role::Heading, "Hello").is_some());
        // Its strip shows the markdown alone, kept as the view
        h.click(Role::Button, "Markdown").steps(2);
        assert!(h.query(field(), "Notes").is_some() && h.query(Role::Heading, "Hello").is_none());
        crate::ui::settle(&mut h);
        assert_eq!(taskproxy::shell_view::app_value(&app, MARKDOWN_VIEW_KEY), json!("markdown"), "kept");
        // Another editor, as after a restart, shows the same
        forget_markdown_view();
        let mut other = String::from("# Other");
        let a = app.clone();
        let mut again = Harness::new(move |ui| {
            markdown_editor(ui, &a, "other", &mut other, MarkdownEditor::new("Other notes", 4));
        });
        again.set_size(vec2(1000.0, 600.0)).steps(2);
        assert!(again.query(field(), "Other notes").is_some() && again.query(Role::Heading, "Other").is_none());
        // Both again
        again.click(Role::RadioButton, "Both").steps(2);
        assert!(again.query(field(), "Other notes").is_some() && again.query(Role::Heading, "Other").is_some());
    }
}
