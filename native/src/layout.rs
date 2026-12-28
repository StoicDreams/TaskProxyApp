//! The app's shared screen layout, so every screen, panel and dialog is laid out the same way (the UI Standards page
//! in `.taskproxy/pages/` says when to use each):
//!
//! - `screen_header`: a screen's title on the left, its main actions at the right of the same row (below it, still at
//!   the right, when there isn't room), an optional line under it saying what the screen is.
//! - `toolbar`: the row under the header: switches and filters at the left, actions at the right.
//! - `section` and `section_header`: a titled part of a screen, the same gap above each.
//! - `empty_state`: what a list would hold, and the action that adds the first.
//! - `list_detail`: a list beside the item chosen, one at a time when there isn't room for both.
//! - `rest_of_page`, `fill_rest` and `page_scroll_area`: a list, split or scrolled part filling the rest of a page,
//!   never less than `PAGE_FILL_LEAST`, so in a short window the shell's page scroll area takes what's above it out of
//!   the way instead of squeezing it to nothing.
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

/// The least height a part filling the rest of a page is given (its list, its split, its scrolled body). The shell
/// draws pages in a scroll area of its own, so in a window too short for that much under the page's header, filters
/// and forms, the page scrolls to it rather than leaving it a sliver, or nothing. Only that short: at 280, Tasks in a
/// 700-point window took more than was left, and the shell's scrollbar showed beside its own, 2026-12-11.
pub const PAGE_FILL_LEAST: f32 = 200.0;

/// The height left in sight under what's drawn so far, as the page sits unscrolled: what a part filling the rest of a
/// page takes, at least `least` where the page can be scrolled to it. `ui` is the page's own, as the shell gives it
/// (inside the shell's scroll area its room goes on a million points down, so the room left is what the area shows less
/// what's above, wherever it's scrolled to; drawn on its own, it's the height left).
pub fn rest_of_page(ui: &Ui, least: f32) -> f32 {
    FILLED.set(true);
    let (area, clip) = (ui.max_rect(), ui.clip_rect());
    let rest = clip.height().min(area.height()) - (ui.cursor().y - area.min.y);
    // (Only where what's past the bottom can be scrolled to: where the room ends at what's seen, more would be cut off)
    if area.max.y > clip.max.y + 0.5 { rest.max(least) } else { rest.max(0.0) }
}

/// Draws `f` in the rest of the page (`rest_of_page`), for a part that fills the room it's given from `max_rect` or
/// `available_height` (Git's tabs, the commit's files beside the file's two sides): the room is the page's rest, not
/// the million points of the shell's scroll area.
pub fn fill_rest<R>(ui: &mut Ui, least: f32, f: impl FnOnce(&mut Ui) -> R) -> R {
    let height = rest_of_page(ui, least);
    let rect = fabric_ui::Rect::from_min_size(ui.cursor(), fabric_ui::vec2(ui.available_width(), height));
    // (Its widgets' ids from its own, not from how many widgets are drawn above it: an alert shown over it never moves
    // them, and with them the focus and what its widgets keep)
    let r = ui.push_id("rest-of-page", |ui| f(&mut ui.child_ui(rect, fabric_ui::Direction::Vertical)));
    ui.reserve(rect);
    r
}

/// A page's scrolled body under its header and forms, filling the rest of the page (`rest_of_page`): as tall as the
/// room left in a window with room, and `PAGE_FILL_LEAST` in a short one, where the shell's page scroll area brings it
/// into sight. Room for the Help bubble is left after its end, so what's last can be scrolled clear of it (2026-12-21:
/// on a first run the bubble covered Save Key, with nothing to scroll).
pub fn page_scroll_area<R>(ui: &mut Ui, id: impl std::hash::Hash, f: impl FnOnce(&mut Ui) -> R) -> R {
    let height = rest_of_page(ui, PAGE_FILL_LEAST);
    scroll_clear_of_help(ui, id, height, f)
}

/// A scroll area `height` tall reaching a page's bottom right, where the Help bubble floats, with room for the bubble
/// after its end.
pub fn scroll_clear_of_help<R>(ui: &mut Ui, id: impl std::hash::Hash, height: f32, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scroll_area(id, height, |ui| {
        let r = f(ui);
        ui.add_space(help_bubble_height(ui) + HELP_MARGIN);
        r
    })
}

thread_local! {
    /// Whether what's being drawn took the rest of its page (`rest_of_page`), read by `whole_page_scroll_area`.
    static FILLED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The shell's scroll area round a whole page, with room for the Help bubble after the page's end. A page that fills
/// its rest scrolls its own body, which leaves that room itself, so none is added there (it would only scroll the page
/// a little for nothing).
pub fn whole_page_scroll_area<R>(ui: &mut Ui, id: impl std::hash::Hash, f: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scroll_area(id, f32::INFINITY, |ui| {
        FILLED.set(false);
        let r = f(ui);
        if !FILLED.get() {
            ui.add_space(help_bubble_height(ui) + HELP_MARGIN);
        }
        r
    })
}

/// How far the Help bubble is from its page's right and bottom until it's dragged elsewhere.
pub const HELP_MARGIN: f32 = 16.0;

/// The Help bubble's height.
pub fn help_bubble_height(ui: &Ui) -> f32 {
    ui.theme().row_height + 16.0
}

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

/// A list beside the item chosen, the splitter between them, filling the rest of the page (`rest_of_page`, so `ui` is
/// the page's own): one at a time, with a strip that shows the other, when there isn't room for both. `show` brings a pane forward while only one fits (the item
/// when one is chosen, the list when it's let go): pass it the frame the choice changes. Returns what each pane drew.
pub fn list_detail<A, B>(ui: &mut Ui, id: &str, layout: ListDetail, show: Option<SplitPane>, list: impl FnOnce(&mut Ui) -> A, detail: impl FnOnce(&mut Ui) -> B) -> (Option<A>, Option<B>) {
    if let Some(pane) = show {
        ui.show_split_pane(id, pane);
    }
    let initial = (ui.available_width() * layout.share).max(layout.min.0);
    let height = rest_of_page(ui, PAGE_FILL_LEAST);
    let options = SplitOptions::horizontal(layout.label, initial).min(layout.min.0, layout.min.1).height(height).alone_first(SplitPane::First);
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
    /// Files dragged in from a file manager are put into the project's `.taskproxy/files/<files>` folder (a task's
    /// id, say) and their markdown where they were let go, the preview showing their pictures and videos; None:
    /// dropping isn't offered (a pull request's text, read elsewhere).
    pub files: Option<&'a str>,
}

impl<'a> MarkdownEditor<'a> {
    pub fn new(hint: &'a str, rows: usize) -> MarkdownEditor<'a> {
        MarkdownEditor { hint, rows, theme: "", files: None }
    }

    pub fn theme(mut self, theme: &'a str) -> Self {
        self.theme = theme;
        self
    }

    /// Takes files dropped in, into `.taskproxy/files/<context>`.
    pub fn files(mut self, context: &'a str) -> Self {
        self.files = Some(context);
        self
    }
}

/// Files dropped into a markdown editor, as the services put them into the project: the markdown for each, and where
/// they were let go (None: on its preview, or the window system didn't say), or why they couldn't be.
#[derive(Clone, Debug, PartialEq)]
pub struct Dropped {
    pub markdown: Vec<String>,
    pub at: Option<fabric_ui::Vec2>,
    pub failed: Option<String>,
}

/// The drops the services have answered, by the markdown editor's id, for it to take when it's next drawn.
static DROPS: std::sync::LazyLock<Mutex<std::collections::HashMap<fabric_ui::Id, Vec<Dropped>>>> = std::sync::LazyLock::new(Mutex::default);

thread_local! {
    /// How tall each markdown editor's box was last drawn, by the screen it's on and its id, for those that aren't as
    /// tall as their rows.
    static FIELD_HEIGHTS: RefCell<std::collections::HashMap<(usize, fabric_ui::Id), f32>> = RefCell::default();
    /// What each markdown editor last said of files dropped into it (success or warning), by its id, until closed.
    static DROP_NOTES: RefCell<std::collections::HashMap<fabric_ui::Id, (String, &'static str)>> = RefCell::default();
}

/// The text `dropped` adds to a markdown field: each file's markdown in a paragraph of its own.
pub fn dropped_text(markdown: &[String]) -> String {
    format!("\n\n{}\n\n", markdown.join("\n\n"))
}

/// `text` with `markdown` added at its end, in a paragraph of its own.
pub fn appended(text: &str, markdown: &[String]) -> String {
    let body = text.trim_end();
    if body.is_empty() { markdown.join("\n\n") } else { format!("{body}\n\n{}\n", markdown.join("\n\n")) }
}

/// Puts files dropped on the editor `id` (`files`, let go at `at`) into the project's `.taskproxy/files/<context>`,
/// for the editor to take when the services answer.
fn import_dropped(app: &AppCtx, id: fabric_ui::Id, context: &str, files: Vec<std::path::PathBuf>, at: Option<fabric_ui::Vec2>) {
    let files: Vec<String> = files.iter().map(|f| f.to_string_lossy().into_owned()).collect();
    let args = json!({ "files": files, "context": context });
    let app = app.clone();
    crate::ui::spawn_command(app.turns(), false, async move {
        let result = match taskproxy::commands::Args::new(args) {
            Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "page_media_import", args).await,
            Err(err) => Err(err),
        };
        let dropped = match result {
            Ok(placed) => Dropped { markdown: placed.as_array().into_iter().flatten().filter_map(|p| p["markdown"].as_str().map(String::from)).collect(), at, failed: None },
            Err(err) => Dropped { markdown: Vec::new(), at, failed: Some(err) },
        };
        if let Ok(mut drops) = DROPS.lock() {
            drops.entry(id).or_default().push(dropped);
        }
        app.host().emit(crate::ui::REDRAW, &Value::Null, None);
    });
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
    let (mut link, mut ticked) = (None, None);
    let media = options.files.is_some();
    let mut edit = markdown_editor_with(ui, app, id, text, options, |ui, text| {
        (link, ticked) = crate::webui_md::with_tasks(|| if media { crate::page_media::markdown_ui(ui, app, text) } else { crate::webui_md::markdown_ui(ui, text) });
    });
    edit.link = link;
    // (A task ticked in the preview is ticked in the markdown)
    let toggled = ticked.and_then(|t| if media { crate::page_media::toggle_task(text, t.task) } else { crate::webui_md::toggle_markdown_task(text, t.task) });
    if let Some(toggled) = toggled {
        *text = toggled;
        edit.changed = true;
    }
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
        // (As tall as the markdown's box was last drawn, which is dragged or fits its text)
        let least = (line * options.rows.max(1) as f32 + t.button_padding.x.min(6.0) * 2.0).ceil();
        let field_key = (std::ptr::from_mut(ui.ctx()) as usize, ui.make_id("field"));
        let height = FIELD_HEIGHTS.with(|h| h.borrow().get(&field_key).copied()).unwrap_or(least);
        let single = view != MarkdownView::Both;
        match view {
            MarkdownView::Markdown => ui.show_split_pane("split", SplitPane::First),
            MarkdownView::Preview => ui.show_split_pane("split", SplitPane::Second),
            MarkdownView::Both => {}
        }
        // (Where files can be dropped: the markdown and its preview)
        let area = fabric_ui::Rect::from_min_size(ui.cursor(), fabric_ui::vec2(ui.available_width(), height));
        let drop_id = ui.make_id("dropped");
        let taken = options.files.and_then(|_| DROPS.lock().ok().and_then(|mut d| d.remove(&drop_id))).unwrap_or_default();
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
        if let Some(f) = r.first.as_ref()
            && (f.rect.height().ceil() - height).abs() > 0.5
        {
            FIELD_HEIGHTS.with(|h| h.borrow_mut().insert(field_key, f.rect.height().ceil()));
            ui.request_repaint();
        }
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
        let mut changed = r.first.as_ref().is_some_and(|f| f.changed());
        if let Some(context) = options.files {
            let field = r.first.as_ref().map(|f| (f.id, f.rect));
            changed |= take_dropped(ui, app, drop_id, context, area, field, taken, &mut text.borrow_mut());
        }
        MarkdownEdit { changed, field: r.first, link: None }
    })
}

/// A markdown editor's files dropped: those let go over it (`area`) this frame sent to the services, and those the
/// services put into the project (`taken`) written into `text`, where they were let go on the text `field` (its id
/// and place), else at its end; what came of them said under it. Whether `text` changed here.
#[allow(clippy::too_many_arguments)]
fn take_dropped(ui: &mut Ui, app: &AppCtx, id: fabric_ui::Id, context: &str, area: fabric_ui::Rect, field: Option<(fabric_ui::Id, fabric_ui::Rect)>, taken: Vec<Dropped>, text: &mut String) -> bool {
    let shown = area.intersect(&ui.clip_rect());
    let at = ui.ctx().input().events.iter().find_map(|e| match e {
        fabric_ui::InputEvent::Dropped { at: Some(p), .. } if shown.contains(*p) => Some(*p),
        _ => None,
    });
    let files = ui.take_dropped_files(area);
    if !files.is_empty() {
        // (Let go on the text: there; on the preview, at the end)
        let on_text = at.filter(|p| field.is_some_and(|(_, rect)| rect.contains(*p)));
        import_dropped(app, id, context, files, on_text);
    }
    let mut changed = false;
    for dropped in taken {
        if let Some(err) = dropped.failed {
            DROP_NOTES.with(|n| n.borrow_mut().insert(id, (format!("The files couldn't be put into the project: {err}"), "warning")));
            continue;
        }
        if dropped.markdown.is_empty() {
            continue;
        }
        match (dropped.at, field) {
            (Some(p), Some((field, _))) => ui.insert_in_text_field_at(field, &dropped_text(&dropped.markdown), p),
            _ => {
                *text = appended(text, &dropped.markdown);
                changed = true;
            }
        }
        let names = if dropped.markdown.len() == 1 { String::from("1 file") } else { format!("{} files", dropped.markdown.len()) };
        DROP_NOTES.with(|n| n.borrow_mut().insert(id, (format!("Put {names} into the project's {} folder and here.", taskproxy::services::page_media::context_dir(context)), "success")));
    }
    let note = DROP_NOTES.with(|n| n.borrow().get(&id).cloned());
    if let Some((note, variant)) = note
        && crate::widgets::alert(ui, &note, variant, true)
    {
        DROP_NOTES.with(|n| n.borrow_mut().remove(&id));
    }
    changed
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

    /// What a page ends with can be scrolled clear of the Help bubble at its bottom right corner (2026-12-21: the bubble
    /// covered Save Key on a first run, and the page just fit, so nothing scrolled), whether the page scrolls its own
    /// body or the shell scrolls all of it.
    #[test]
    fn a_pages_last_button_scrolls_clear_of_the_help_bubble() {
        for whole in [false, true] {
            last_button_scrolls_clear(whole);
        }
    }

    fn last_button_scrolls_clear(whole: bool) {
        let bubble = Rc::new(std::cell::Cell::new(0.0));
        let measured = bubble.clone();
        let mut h = Harness::new(move |ui| {
            measured.set(help_bubble_height(ui) + HELP_MARGIN);
            let body = |ui: &mut Ui| {
                ui.add_space(500.0);
                crate::widgets::button(ui, "Save Key", "primary");
            };
            if whole { whole_page_scroll_area(ui, "page", body) } else { page_scroll_area(ui, "page", body) }
        });
        let size = vec2(700.0, 540.0);
        h.set_size(size).steps(2);
        for _ in 0..20 {
            h.scroll_at(size * 0.5, vec2(0.0, -60.0));
        }
        h.steps(3);
        let save = h.get(Role::Button, "Save Key").rect;
        assert!(save.max.y <= size.y - bubble.get() + 0.5, "above the bubble: {save:?}");
        assert!(save.min.y >= 0.0, "still in sight: {save:?}");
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

    /// Files dropped on a markdown editor that takes them go into the project's `.taskproxy/files/<context>`, their
    /// markdown where they were let go on the text, or at its end when let go on the preview, and a message says so;
    /// an editor that doesn't take them leaves them.
    #[tokio::test(flavor = "multi_thread")]
    async fn files_dropped_on_a_markdown_editor_go_into_the_project_where_they_were_let_go() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let args = taskproxy::commands::Args::new(json!({ "project": { "name": "Repo", "path": root.to_string_lossy().replace('\\', "/") } })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
        let shot = dir.path().join("Shot 1.png");
        std::fs::write(&shot, b"png").unwrap();
        let notes = dir.path().join("notes.pdf");
        std::fs::write(&notes, b"pdf").unwrap();
        let drawn = app.clone();
        let mut h = Harness::new_state(
            move |ui, (text, takes): &mut (String, bool)| {
                let options = MarkdownEditor::new("Notes", 6);
                markdown_editor(ui, &drawn, "notes", text, if *takes { options.files("task-1") } else { options });
            },
            (String::from("First line.\nSecond line."), false),
        );
        h.set_size(vec2(1000.0, 500.0)).steps(2);
        let field = h.get(Role::MultilineTextInput, "Notes").rect;
        // Not taken by an editor that doesn't take files
        h.drop_files(std::slice::from_ref(&shot), Some(field.min + vec2(2.0, 8.0)));
        crate::ui::settle(&mut h);
        assert_eq!(h.state().0, "First line.\nSecond line.");
        // On the text, at its start: there
        h.state_mut().1 = true;
        h.step();
        h.drop_files(std::slice::from_ref(&shot), Some(field.min + vec2(2.0, 8.0)));
        crate::ui::settle(&mut h);
        h.steps(2);
        let text = h.state().0.clone();
        let at = text.find("![Shot-1](../files/task-1/Shot-1.png)").expect("its markdown");
        assert!(at < text.find("First line.").unwrap(), "where it was let go: {text:?}");
        assert_eq!(std::fs::read(root.join(".taskproxy/files/task-1/Shot-1.png")).unwrap(), b"png");
        assert!(h.query(Role::Label, "Put 1 file into the project's .taskproxy/files/task-1 folder and here.").is_some(), "said by the field");
        // On the preview: at the end, a link for a file that isn't a picture or video
        h.drop_files(std::slice::from_ref(&notes), Some(vec2(field.max.x + 60.0, field.center().y)));
        crate::ui::settle(&mut h);
        h.steps(2);
        assert!(h.state().0.ends_with("Second line.\n\n[notes.pdf](../files/task-1/notes.pdf)\n"), "{:?}", h.state().0);
        assert!(root.join(".taskproxy/files/task-1/notes.pdf").exists());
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

    /// A task ticked in an editor's preview is ticked in the markdown beside it, around pictures too, and says it
    /// changed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_task_ticked_in_a_preview_is_ticked_in_the_markdown() {
        const TEXT: &str = "- [ ] One\n\n![A](.taskproxy/files/a.png)\n\n- [x] Two";
        for files in [false, true] {
            let (app, _dir) = app();
            forget_markdown_view();
            let mut h = Harness::new_state(
                move |ui, (text, changed): &mut (String, usize)| {
                    let options = MarkdownEditor::new("Notes", 12);
                    let options = if files { options.files("task-1") } else { options };
                    *changed += usize::from(markdown_editor(ui, &app, "ticked", text, options).changed);
                },
                (String::from(TEXT), 0),
            );
            h.set_size(vec2(1000.0, 600.0)).steps(2);
            h.click(Role::CheckBox, "Two").steps(2);
            assert_eq!(h.state(), &(TEXT.replace("[x]", "[ ]"), 1), "with files: {files}");
        }
    }

    /// A markdown editor is as tall as its box, fitted to its text or not, and what's under it moves with it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_markdown_editor_is_as_tall_as_its_box() {
        let (app, _dir) = app();
        forget_markdown_view();
        let mut text = vec!["A line."; 30].join("\n");
        let mut h = Harness::new(move |ui| {
            markdown_editor(ui, &app, "tall", &mut text, MarkdownEditor::new("Notes", 4));
            ui.button("Under");
        });
        h.set_size(vec2(1000.0, 2000.0)).steps(3);
        let places = |h: &Harness<'_>| (h.get(Role::MultilineTextInput, "Notes").rect, h.get(Role::Button, "Under").rect.min.y);
        let (fixed, under) = places(&h);
        let gap = under - fixed.max.y;
        h.click(Role::Button, "Fit height to text").steps(4);
        let (fitted, under) = places(&h);
        assert!(fitted.height() > fixed.height() * 3.0, "{fitted:?} from {fixed:?}");
        assert!((under - fitted.max.y - gap).abs() <= 1.0, "right under it: {under} after {fitted:?}, {gap} before");
        h.click(Role::Button, "Fit height to text").steps(4);
        assert_eq!(places(&h).0, fixed);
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
