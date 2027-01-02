//! A plugin's page, drawn natively as `wc/plugin-page.js` draws it: the plugin describes its screens as data (the
//! SDK's `ui.rs`), and they're built from Task Proxy's own widgets, so no plugin code runs in the window. Plugin text
//! is only ever drawn as text; markdown is drawn by Fabric UI's parser (no HTML), and its images come only from the
//! node's own `data:image/...` URIs.
//!
//! A page is `/plugin/{id}/{page}?params`. Actions go to the plugin (`plugin_action`) or are Task Proxy's own (`host`):
//! their answers say a message by the button that ran them, move to another page (or open it beside this one),
//! open or close a dialog, draw the page or dialog again, or refresh it. Sections' and panels' open state, the split's
//! ratio and the page left open beside another are kept in `app-plugin-sections`, as the web page keeps them.

use base64::Engine;
use fabric_ui::{Color, Rect, Response, Sense, Ui, vec2};
use serde_json::{Map, Value, json};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

const SECTIONS_KEY: &str = "app-plugin-sections";

#[cfg(test)]
thread_local! {
    /// Pictures' data URIs checked on this thread, for tests: each once, when it's first seen.
    static URIS_CHECKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}
const THEMES: [&str; 7] = ["primary", "secondary", "tertiary", "info", "success", "warning", "danger"];
/// Pages drawn before, kept to show at once when gone back to while loaded again.
const CACHE_SIZE: usize = 40;

/// The nav's part for plugins, as `pluginNav` in app.js builds it: a folder for each enabled plugin the open project
/// is set up for, with its pages (those not hidden).
pub fn plugin_nav(plugins: &Value) -> Vec<taskproxy::shell_view::NavLink> {
    plugins
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["enabled"].as_bool().unwrap_or(false) && p["manifest"].is_object() && p["configured"] == true)
        .filter_map(|p| {
            let m = &p["manifest"];
            let icon = m["icon"].as_str().unwrap_or("puzzle-piece").to_string();
            let children: Vec<taskproxy::shell_view::NavLink> = m["pages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|page| !page["hidden"].as_bool().unwrap_or(false))
                .map(|page| taskproxy::shell_view::NavLink {
                    name: page["name"].as_str().unwrap_or_default().to_string(),
                    icon: page["icon"].as_str().map(String::from).unwrap_or_else(|| icon.clone()),
                    url: Some(format!("/plugin/{}/{}", m["id"].as_str().unwrap_or_default(), page["id"].as_str().unwrap_or_default())),
                    children: Vec::new(),
                })
                .collect();
            (!children.is_empty()).then(|| taskproxy::shell_view::NavLink { name: m["name"].as_str().unwrap_or_default().to_string(), icon, url: None, children })
        })
        .collect()
}

/// What the page beside another asks of it while it's drawn, done once it's back in its place.
enum SideChange {
    /// Another of the plugin's pages, beside.
    Open(String, Map<String, Value>),
    /// Its state saved again (it covers the page now, or no longer does).
    Save,
    Close,
}

/// The most of a selection a page opened from it is sent, as its `text` param (in the plugin spec).
pub const FROM_TEXT_MAX: usize = 64 * 1024;

/// A page a plugin offers where text is selected (the plugin spec's `fromText`): what it's called ("GitHub: New issue") and
/// its address without params.
#[derive(Clone, Debug, PartialEq)]
pub struct TextPage {
    pub label: String,
    pub plugin: String,
    pub page: String,
}

impl TextPage {
    /// The page's address with `selection` as its `text` param, cut to `FROM_TEXT_MAX` bytes on a character's edge.
    pub fn url(&self, selection: &str) -> String {
        let mut end = selection.len().min(FROM_TEXT_MAX);
        while !selection.is_char_boundary(end) {
            end -= 1;
        }
        let mut params = Map::new();
        params.insert(String::from("text"), Value::String(selection[..end].to_string()));
        page_url(&self.plugin, &self.page, &params)
    }
}

/// The pages offered where text is selected: each with `fromText` of an enabled plugin the open project is set up
/// for, hidden ones too, since they're opened from elsewhere.
pub fn text_pages(plugins: &Value) -> Vec<TextPage> {
    plugins
        .as_array()
        .into_iter()
        .flatten()
        .filter(|p| p["enabled"].as_bool().unwrap_or(false) && p["manifest"].is_object() && p["configured"] == true)
        .flat_map(|p| {
            let m = &p["manifest"];
            let name = m["name"].as_str().unwrap_or_default().to_string();
            let id = m["id"].as_str().unwrap_or_default().to_string();
            m["pages"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|page| page["fromText"].as_bool().unwrap_or(false))
                .map(move |page| TextPage {
                    label: format!("{}: {}", name, page["name"].as_str().unwrap_or_default()),
                    plugin: id.clone(),
                    page: page["id"].as_str().unwrap_or_default().to_string(),
                })
                .collect::<Vec<_>>()
        })
        .collect()
}

/// What was listed, for the project it was asked in.
type Listed = (Option<String>, Vec<taskproxy::shell_view::NavLink>, Vec<TextPage>);

/// The plugins' part of the nav, listed again when the project changes, a plugin changes, or its settings do; and
/// the pages they offer where text is selected.
pub struct PluginNav {
    app: AppCtx,
    /// The plugin that last synced the project, whose page is drawn again.
    synced: Arc<Mutex<Option<String>>>,
    /// Its listener for plugins changing, let go with it (a remote screen's shell comes and goes).
    listener: u64,
    listed: Arc<Mutex<Option<Listed>>>,
    stale: Arc<Mutex<bool>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    for_project: Option<String>,
    pub links: Vec<taskproxy::shell_view::NavLink>,
    pub text_pages: Vec<TextPage>,
}

impl Drop for PluginNav {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl PluginNav {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> PluginNav {
        let stale = Arc::new(Mutex::new(true));
        let synced: Arc<Mutex<Option<String>>> = Arc::default();
        let listener = {
            let (stale, synced, wake) = (stale.clone(), synced.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                if event == "plugins-changed" {
                    if let Ok(mut s) = stale.lock() {
                        *s = true;
                    }
                    wake();
                } else if event == taskproxy::plugins::sync::CHANGED && payload["running"] == false {
                    if let Ok(mut synced) = synced.lock() {
                        *synced = payload["plugin"].as_str().map(String::from);
                    }
                    wake();
                }
            })
        };
        PluginNav { app, synced, listener, listed: Arc::default(), stale, wake, for_project: None, links: Vec::new(), text_pages: Vec::new() }
    }

    /// The plugin that synced the project since this was last asked.
    pub fn take_synced(&mut self) -> Option<String> {
        self.synced.lock().ok()?.take()
    }

    /// Lists them again now.
    pub fn refresh(&mut self) {
        if let Ok(mut s) = self.stale.lock() {
            *s = true;
        }
    }

    /// The links as they are now, asking again when they may have changed.
    pub fn links(&mut self) -> &[taskproxy::shell_view::NavLink] {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        // (Only a list asked in the project open now: one asked before another opened can answer after its own)
        if let Some((_, links, text_pages)) = self.listed.lock().ok().and_then(|mut l| l.take()).filter(|(asked_in, _, _)| *asked_in == project) {
            self.links = links;
            self.text_pages = text_pages;
        }
        let stale = self.stale.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or(false);
        if stale || project != self.for_project {
            self.for_project = project.clone();
            if project.is_none() {
                self.links.clear();
                self.text_pages.clear();
            } else {
                let (app, listed, wake) = (self.app.clone(), self.listed.clone(), self.wake.clone());
                taskproxy::app::spawn(async move {
                    if let Ok(list) = taskproxy::commands::from_window(&app, crate::host::WINDOW, "plugin_list", Args::new(json!({})).expect("args")).await
                        && taskproxy::shell_view::open_project_path(&app) == project
                        && let Ok(mut l) = listed.lock()
                    {
                        *l = Some((project, plugin_nav(&list), text_pages(&list)));
                    }
                    wake();
                });
            }
        }
        &self.links
    }
}

/// A theme a plugin named, when it's one there is.
pub fn theme(value: &Value) -> Option<&'static str> {
    let name = value.as_str()?;
    THEMES.iter().find(|t| **t == name).copied()
}

/// Whether what a plugin drew has a form in it.
fn has_form(node: &Value) -> bool {
    match node {
        Value::Object(map) => map.get("type").is_some_and(|kind| kind == "form") || map.values().any(has_form),
        Value::Array(list) => list.iter().any(has_form),
        _ => false,
    }
}

/// A plugin page's address, as `pageUrl` makes it.
pub fn page_url(plugin: &str, page: &str, params: &Map<String, Value>) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in params {
        let text = match value {
            Value::Null => continue,
            Value::String(s) if s.is_empty() => continue,
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        query.append_pair(key, &text);
    }
    let query = query.finish();
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>().replace('+', "%20");
    format!("/plugin/{}/{}{}", enc(plugin), enc(page), if query.is_empty() { String::new() } else { format!("?{query}") })
}

/// The plugin, page and params of a plugin page's address.
pub fn parse_url(path: &str) -> Option<(String, String, Map<String, Value>)> {
    let url = url::Url::parse(&format!("http://local{path}")).ok()?;
    let mut parts = url.path_segments()?;
    if parts.next()? != "plugin" {
        return None;
    }
    let decode = |s: &str| url::form_urlencoded::parse(format!("a={s}").as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default();
    let plugin = decode(parts.next()?);
    let page = decode(parts.next()?);
    if plugin.is_empty() || page.is_empty() {
        return None;
    }
    let params = url.query_pairs().map(|(k, v)| (k.into_owned(), Value::String(v.into_owned()))).collect();
    Some((plugin, page, params))
}

/// Text cut to `max` characters with "...", and the tooltip of up to `tip`, as a Clip node shows it.
pub fn clip(text: &str, max: usize, tip: usize) -> (String, Option<String>) {
    let chars: Vec<char> = text.chars().collect();
    let max = max.max(1);
    let tip = tip.max(max);
    if chars.len() <= max {
        return (text.to_string(), None);
    }
    let shown = format!("{}...", chars[..max].iter().collect::<String>().trim_end());
    let title = if chars.len() > tip { format!("{}...", chars[..tip].iter().collect::<String>().trim_end()) } else { text.to_string() };
    (shown, Some(title))
}

/// The `@` and letters being typed at the end of a mention field: where the `@` is (in bytes) and the letters.
pub fn mention_query(text: &str) -> Option<(usize, String)> {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?:^|[\s(])@([^\s@]{0,30}(?: [^\s@]{0,30})?)$").expect("pattern"));
    let re = &*RE;
    let m = re.captures(text)?;
    let q = m.get(1)?;
    Some((q.start() - 1, q.as_str().to_string()))
}

/// Every field among a form's children (Inputs nodes, not those of a form inside), for checking required ones.
fn collect_fields(nodes: &Value) -> Vec<Value> {
    let mut found = Vec::new();
    for node in nodes.as_array().into_iter().flatten() {
        match node["type"].as_str() {
            Some("inputs") => found.extend(node["fields"].as_array().cloned().unwrap_or_default()),
            Some("form") => {}
            _ => found.extend(collect_fields(&node["children"])),
        }
    }
    found
}

/// A table column's title: its text, or its `label`.
fn title_of(c: &Value) -> String {
    c.as_str().map(String::from).unwrap_or_else(|| c["label"].as_str().unwrap_or_default().to_string())
}

/// The plain text a cell shows, for sizing a table's columns.
fn plain(node: &Value) -> String {
    match node["type"].as_str() {
        Some("link") => node["text"].as_str().unwrap_or_default().to_string(),
        Some("button") => node["action"]["label"].as_str().unwrap_or_default().to_string(),
        Some("clip") => clip(node["text"].as_str().unwrap_or_default(), node["max"].as_u64().unwrap_or(30) as usize, 100).0,
        Some("select") => format!("{} ▾", node["text"].as_str().unwrap_or_default()),
        Some("row") | Some("stack") | Some("toolbar") => node["children"].as_array().into_iter().flatten().map(plain).collect::<Vec<_>>().join(" "),
        _ => node["text"].as_str().unwrap_or_default().to_string(),
    }
}

/// Web UI's spacing between the parts of a stack, a row, or a form (`var(--padding)`).
const GAP: f32 = crate::widgets::PADDING;
/// The most rows a field's raw markdown starts with: it scrolls past them, until its box is made taller.
const RAW_ROWS: usize = 12;

/// How wide a node is drawn on one line, for sizing a table's columns as the web table's are (as wide as their
/// values): its text, and what a pill, badge, button, or a row of them adds round it. Rounded up, with a point to
/// spare, so a cell's own room is never a hair narrower than its text (which wrapped it).
fn node_width(ui: &mut Ui, node: &Value) -> f32 {
    let t = ui.theme().clone();
    let text = node["text"].as_str().unwrap_or_default();
    let w = match node["type"].as_str() {
        Some("select") => {
            let size = t.text_size * 0.9;
            ui.layout_text(&format!("{text} ▾"), size, None).size.x + size
        }
        Some("badge") => ui.layout_text(text, t.text_size, None).size.x + 10.0,
        Some("button") => {
            let action = &node["action"];
            let label = action["label"].as_str().unwrap_or_default();
            if node["on"].is_boolean() {
                ui.layout_text(label, t.text_size, None).size.x + t.row_height * 2.0 + t.item_spacing.x
            } else {
                match action["icon"].as_str() {
                    Some(icon) => crate::widgets::Action::icon(label, icon, "secondary").width(ui),
                    None => crate::widgets::Action::new(label, "secondary").width(ui),
                }
            }
        }
        Some("row") | Some("toolbar") => {
            let parts: Vec<f32> = node["children"].as_array().into_iter().flatten().map(|c| node_width(ui, c)).collect();
            parts.iter().sum::<f32>() + GAP * parts.len().saturating_sub(1) as f32
        }
        Some("stack") => node["children"].as_array().into_iter().flatten().map(|c| node_width(ui, c)).fold(0.0, f32::max),
        Some("text") if node["strong"].as_bool().unwrap_or(false) => ui.layout_text(text, t.text_size, None).size.x + 0.6,
        Some("clip") if theme(&node["theme"]).is_some() => ui.layout_text(&plain(node), t.text_size, None).size.x + 0.6,
        _ => ui.layout_text(&plain(node), t.text_size, None).size.x,
    };
    w.ceil() + 1.0
}

/// Bold text, its whole text the label (a `<strong>`, a table's or a property's title): wrapped when `wrap`, else on
/// one line, cut with "…" and its whole text the tooltip where there's no room.
fn strong_text(ui: &mut Ui, text: &str, wrap: bool) -> Response {
    if wrap {
        let ink = ui.theme().strong_text;
        ui.rich_label(&fabric_ui::RichText::new().bold(text).color(ink)).response
    } else {
        crate::widgets::strong(ui, text)
    }
}

/// Text that runs an action, as the web page's links are: in the text's own colour (white or black, whichever the
/// page is drawn for), underlined, `dotted` for a clip that opens all of it. A link to a screen reader.
fn text_link(ui: &mut Ui, text: &str, ink: Color, dotted: bool, bold: bool) -> Response {
    let t = ui.theme().clone();
    let room = ui.available_width();
    let (g, cut) = if room.is_finite() && room > 0.0 { ui.layout_text_fitted(text, t.text_size, room) } else { (ui.layout_text(text, t.text_size, None), false) };
    let extra = if bold { 0.6 } else { 0.0 };
    let rect = ui.allocate(vec2(g.size.x + extra, g.size.y));
    let id = ui.next_id();
    let r = ui.interact(rect, id, Sense::CLICK);
    ui.paint_galley(rect.min, &g, ink);
    if bold {
        ui.paint_galley(rect.min + vec2(0.6, 0.0), &g, ink);
    }
    let y = rect.max.y - 1.0;
    if dotted {
        let mut x = rect.min.x;
        while x < rect.max.x {
            ui.paint_rect(Rect::from_min_max(vec2(x, y), vec2((x + 1.5).min(rect.max.x), y + 1.0)), ink, 0.0);
            x += 3.0;
        }
    } else {
        ui.paint_rect(Rect::from_min_max(vec2(rect.min.x, y), rect.max), ink, 0.0);
    }
    if r.hovered {
        ui.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
    }
    ui.access(&r, fabric_ui::Role::Link, text);
    if cut {
        ui.tooltip(&r, text);
    }
    r
}

/// A clip's colour for its `theme`, as the web page's `.plugin-clip[data-theme]`: three quarters the theme's colour,
/// a quarter the text's, so it reads on the page.
fn tinted(ui: &Ui, name: &str) -> Option<Color> {
    let text = ui.theme().text;
    crate::widgets::color(ui, name).map(|c| c.lerp(text, 0.25))
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Ctx {
    Page,
    Dialog,
}

/// An action to run, from what was clicked this frame.
#[derive(Debug)]
struct Run {
    action: Value,
    form: Option<Map<String, Value>>,
    ctx: Ctx,
    trigger: String,
}

impl Run {
    /// What's asked before it runs, if anything: `confirmForm` with the form's values as typed in place of its
    /// `{field}`s, else `confirm`.
    fn question(&self) -> Option<String> {
        let text = |key: &str| self.action[key].as_str().filter(|q| !q.is_empty());
        match (text("confirmForm"), &self.form) {
            (Some(template), Some(form)) => Some(filled(template, form)),
            _ => text("confirm").map(String::from),
        }
    }

    /// The branch it creates, when that's what it does: as typed in its form, else as the plugin named it.
    fn new_branch(&self) -> Option<String> {
        let host = &self.action["host"];
        if host["type"] != "git.createBranch" {
            return None;
        }
        let name = self.form.as_ref().and_then(|form| form.get("name")).unwrap_or(&host["name"]);
        Some(name.as_str().unwrap_or_default().trim().to_string())
    }
}

/// `template` with each `{field}` the form has replaced by its value, once: braces in a value stay as typed.
fn filled(template: &str, form: &Map<String, Value>) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        rest = &rest[start..];
        let value = rest.find('}').and_then(|end| Some((end, form.get(&rest[1..end])?)));
        match value {
            Some((end, value)) => {
                match value {
                    Value::String(text) => out.push_str(text.trim()),
                    Value::Null => {}
                    other => out.push_str(&other.to_string()),
                }
                rest = &rest[end + 1..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// What creating the branch `name` asks, with the branch checked out now (None when none is, or it can't be read).
fn branch_question(name: &str, from: Option<&str>) -> String {
    match from {
        Some(from) => format!("Create the branch {name} from {from} and switch to it?"),
        None => format!("Create the branch {name} from the commit checked out now and switch to it?"),
    }
}

/// A form's values as typed, what it was drawn with, and the mentions picked in its fields.
#[derive(Default, Clone)]
struct Form {
    values: Map<String, Value>,
    drawn: Map<String, Value>,
    mentions: HashMap<String, Map<String, Value>>,
}

/// An open list of choices: under which control, the choices (value, label), the one current, and what picking runs.
struct Menu {
    owner: String,
    anchor: Rect,
    choices: Vec<(String, String)>,
    current: Option<usize>,
    pick: Pick,
}

enum Pick {
    /// A Select node's action, with the choice as `value`.
    Select(Value, Ctx),
    /// A mention: the form and field it's written into.
    Mention(String, String),
}

enum Image {
    Decoding,
    Decoded(fabric_ui::images::DecodedImage),
    Shown { texture: fabric_ui::TextureId, width: f32, height: f32 },
    Failed,
}

enum Incoming {
    Listed(u64, Result<Value, String>),
    Rendered(u64, String, Result<Value, String>),
    /// An action's answer, for the page it was run on (`here`'s address then).
    Answered { result: Result<Value, String>, ctx: Ctx, trigger: String, at: String },
    Host { result: Result<Value, String>, trigger: String, at: String },
    Options { result: Result<Value, String>, owner: String, anchor: Rect, current: String, pick: Pick, at: String },
    Suggested { result: Result<Value, String>, ask: u64, form: String, field: String, anchor: Rect },
    Copied(String, Result<Value, String>),
    /// The branch checked out as `run` asked to create one, for its question.
    CheckedOut { run: Run, branch: Option<String>, at: String },
    /// A link in a markdown node (by its path) that couldn't be opened, and why.
    NotOpened(String, String),
    /// A section's, panel's, the split's or the side page's state saved (save `save` of the plugin's `key`), or why it
    /// couldn't be kept, by the control that changed it (None: nothing near).
    Kept { plugin: String, key: String, save: u64, result: Result<(), (Option<String>, String)> },
    Image(String, Option<fabric_ui::images::DecodedImage>),
}

/// What the page asks of the shell: a page to go to, an alert with nothing near it, or the plugin's settings.
#[derive(Default)]
pub struct Asks {
    pub navigate: Option<String>,
    pub alerts: Vec<(String, String)>,
    pub open_settings: Option<String>,
}

pub struct PluginPage {
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub plugin: String,
    pub page: String,
    pub params: Map<String, Value>,
    /// The plugin as listed: its name, pages, whether it's set up for this project.
    info: Option<Value>,
    /// What shows: None while loading.
    /// (Shared, so drawing it each frame copies nothing: a plugin's tree can carry its pictures as data URIs)
    pub shown: Option<Result<Rc<Value>, String>>,
    shown_key: Option<String>,
    needs_setup: bool,
    load: u64,
    cache: Vec<(String, Value)>,
    forms: HashMap<String, Form>,
    /// Property values switched to their editors, markdown shown as written, by path.
    editing: HashSet<String>,
    raw: HashSet<String>,
    running: bool,
    busy: Option<String>,
    /// Every control whose click started a call, in order, for tests: `busy` is cleared as soon as the call answers,
    /// which can be within the frames a Harness click draws.
    #[cfg(test)]
    started: Vec<String>,
    /// What an action said, by the control that ran it: the page's, in the project open then (`notes_for`).
    pub notes: HashMap<String, (String, &'static str)>,
    notes_for: Option<String>,
    /// (Shared, as `shown` is)
    pub dialog: Option<(String, Rc<Value>)>,
    confirm: Option<(String, Run)>,
    menu: Option<Menu>,
    images: HashMap<String, Image>,
    /// Images no longer on the page or its dialog, to free from the context when next drawn.
    unused_textures: Vec<fabric_ui::TextureId>,
    /// Frees the images of the context they were loaded in once this page is dropped: a card another screen let go
    /// of is never drawn again to free them.
    freer: Option<fabric_ui::ImageFreer>,
    /// The image opened larger.
    pub large: Option<(String, String)>,
    /// A mention field's last ask, and when typing in it last changed what's asked.
    mention_ask: u64,
    mention_due: Option<(Instant, String, String, String, Rect)>,
    /// The inline form whose field had focus when last drawn, and that field (where Enter sends from).
    typed_in: Option<(String, fabric_ui::Id)>,
    /// Reorder lists as moved here, by path, the item to focus again once drawn, and an order waiting to be sent.
    reorders: HashMap<String, Vec<String>>,
    refocus: Option<String>,
    reorder_due: Option<(Instant, String, Value, Ctx, Vec<String>)>,
    /// Heights of table rows drawn last frame, for their backgrounds.
    row_heights: HashMap<String, f32>,
    /// Drawing a table's cell, whose text stays on one line as the web table's does.
    in_cell: bool,
    /// The page beside this one, whether it covers this one, and the side it belongs to (when this is a side page).
    pub side: Option<Box<PluginPage>>,
    pub cover: bool,
    is_side: bool,
    /// Kept for a side page's parent to act on: navigate the parent, or refresh it.
    parent_navigate: Option<(String, Map<String, Value>)>,
    parent_refresh: bool,
    /// A card a plugin gave for another screen (the Git Controller's branch cards): one node, no page of its own, so
    /// a refresh is handed to that screen and a page it opens is navigated to.
    card: bool,
    asks: Asks,
    /// States saved to `SECTIONS_KEY` that haven't landed yet, by plugin and key: the latest save of each and its
    /// value, shown meanwhile (`section`).
    kept: std::cell::RefCell<HashMap<(String, String), (u64, Value)>>,
    kept_saves: std::cell::Cell<u64>,
}

impl Drop for PluginPage {
    /// Its images are freed with the context's next frame (a side page frees its own as it drops).
    fn drop(&mut self) {
        let Some(freer) = &self.freer else { return };
        for texture in self.unused_textures.drain(..) {
            freer.free(texture);
        }
        for image in self.images.values() {
            if let Image::Shown { texture, .. } = image {
                freer.free(*texture);
            }
        }
    }
}

/// A plugin's markdown, in the order drawn: its text, and each picture (its alt text and its key in the node's images).
#[derive(Debug, PartialEq)]
enum Piece {
    Text(String),
    Image(String, String),
}

/// Splits markdown at the lines with pictures, each drawn in its line's place. What's left of a picture's line is kept
/// unless it's only a list item's number or bullet, and text after a picture loses its indent: a list item 4 or more
/// spaces in, cut off from its list, would read as code (2026-12-18: a Jira description's nested `1. ![shot](media-0)`
/// left `1.` drawn as a code block under each picture).
fn image_pieces(text: &str) -> Vec<Piece> {
    static IMAGE_LINE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"!\[([^\]]*)\]\(([^)\s]+)\)").expect("pattern"));
    static MARKER_ONLY: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"^\s*(?:[-*+]|\d+[.)])?\s*$").expect("pattern"));
    let mut pieces = Vec::new();
    let mut chunk: Vec<&str> = Vec::new();
    let mut rests: Vec<String> = Vec::new();
    let mut after_image = false;
    let flush = |chunk: &mut Vec<&str>, rests: &mut Vec<String>, after_image: bool, pieces: &mut Vec<Piece>| {
        let mut lines: Vec<String> = std::mem::take(rests);
        lines.extend(chunk.drain(..).map(String::from));
        if lines.iter().all(|l| l.trim().is_empty()) {
            return;
        }
        if after_image {
            let indent = lines.iter().find(|l| !l.trim().is_empty()).map(|l| l.len() - l.trim_start().len()).unwrap_or(0);
            for line in &mut lines {
                let strip = (line.len() - line.trim_start().len()).min(indent);
                line.drain(..strip);
            }
        }
        pieces.push(Piece::Text(lines.join("\n") + "\n"));
    };
    for line in text.lines() {
        if IMAGE_LINE.is_match(line) {
            flush(&mut chunk, &mut rests, after_image, &mut pieces);
            for found in IMAGE_LINE.captures_iter(line) {
                pieces.push(Piece::Image(found[1].to_string(), found[2].to_string()));
            }
            after_image = true;
            let rest = IMAGE_LINE.replace_all(line, "");
            if !MARKER_ONLY.is_match(&rest) {
                rests.push(rest.trim_start().to_string());
            }
        } else {
            chunk.push(line);
        }
    }
    flush(&mut chunk, &mut rests, after_image, &mut pieces);
    pieces
}

impl PluginPage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> PluginPage {
        PluginPage {
            app,
            inbox: Arc::default(),
            wake,
            plugin: String::new(),
            page: String::new(),
            params: Map::new(),
            info: None,
            shown: None,
            shown_key: None,
            needs_setup: false,
            load: 0,
            cache: Vec::new(),
            forms: HashMap::new(),
            editing: HashSet::new(),
            raw: HashSet::new(),
            running: false,
            busy: None,
            #[cfg(test)]
            started: Vec::new(),
            notes: HashMap::new(),
            notes_for: None,
            dialog: None,
            confirm: None,
            menu: None,
            images: HashMap::new(),
            unused_textures: Vec::new(),
            freer: None,
            large: None,
            mention_ask: 0,
            mention_due: None,
            typed_in: None,
            reorders: HashMap::new(),
            refocus: None,
            reorder_due: None,
            row_heights: HashMap::new(),
            in_cell: false,
            side: None,
            cover: false,
            is_side: false,
            parent_navigate: None,
            parent_refresh: false,
            card: false,
            asks: Asks::default(),
            kept: Default::default(),
            kept_saves: Default::default(),
        }
    }

    /// A plugin's card (`node`, a node of the plugin spec) shown by another screen, as the web app's
    /// `app-plugin-page`'s `showNode` shows one.
    pub fn card(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>, plugin: &str, node: Value) -> PluginPage {
        let mut page = PluginPage::new(app, wake);
        page.plugin = plugin.to_string();
        page.card = true;
        page.draw(node, None);
        page
    }

    /// Draws a card (`card`) at its own height; what it asks of the screen, and whether that screen should read its
    /// cards again (an action answered with a refresh).
    pub fn card_ui(&mut self, ui: &mut Ui) -> (Asks, bool) {
        self.take_incoming();
        self.free_images(ui);
        let mut runs = Vec::new();
        if let Some(Ok(node)) = self.shown.as_ref().map(|shown| shown.as_ref().map(Rc::clone)) {
            self.node_ui(ui, &node, "p", Ctx::Page, None, &mut runs);
        }
        self.overlays_ui(ui, &mut runs);
        for run in runs {
            self.start(run);
        }
        (std::mem::take(&mut self.asks), std::mem::take(&mut self.parent_refresh))
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Option<Incoming> + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Some(item) = then(result)
                && let Ok(mut inbox) = inbox.lock()
            {
                inbox.push(item);
            }
            wake();
        });
    }

    /// The address of the page shown, which an action's answer is for.
    fn here(&self) -> String {
        page_url(&self.plugin, &self.page, &self.params)
    }

    /// An answer for a page no longer shown (`at`, the page it was asked on): the page waits no more, and what it said
    /// goes to the alerts, since nothing it would change is shown.
    fn answered_elsewhere(&mut self, at: &str, result: &Result<Value, String>) -> bool {
        if at == self.here() {
            return false;
        }
        self.running = false;
        self.busy = None;
        match result {
            Ok(answer) => {
                if let Some(text) = answer["message"]["text"].as_str().filter(|t| !t.is_empty()) {
                    self.asks.alerts.push((text.to_string(), theme(&answer["message"]["theme"]).unwrap_or("info").to_string()));
                }
            }
            Err(err) => self.asks.alerts.push((err.clone(), String::from("danger"))),
        }
        true
    }

    fn cache_key(&self) -> String {
        let project = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        let mut params: Vec<(&String, &Value)> = self.params.iter().collect();
        params.sort_by(|a, b| a.0.cmp(b.0));
        json!([project, self.plugin, self.page, params]).to_string()
    }

    /// Opens a page: from the cache at once when it was drawn before, then as the plugin draws it now.
    pub fn open(&mut self, plugin: &str, page: &str, params: Map<String, Value>) {
        let same_plugin = plugin == self.plugin;
        if !same_plugin || page != self.page {
            self.close_side_state();
            // (What the page before said, and asked about, was that page's)
            self.notes.clear();
            self.confirm = None;
        }
        self.plugin = plugin.to_string();
        self.page = page.to_string();
        self.params = params;
        self.dialog = None;
        self.menu = None;
        self.load_page(false);
    }

    /// Another project opened: what the page said and asked about there stays with it (2026-12-20: alerts stayed with
    /// the screen, not the project they were for).
    fn forget_other_projects(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if project != self.notes_for {
            self.notes_for = project;
            self.notes.clear();
            self.confirm = None;
        }
    }

    fn close_side_state(&mut self) {
        self.side = None;
        self.cover = false;
    }

    /// The plugin synced the project: its page is drawn again, unless a form or a question on it is being answered.
    pub fn synced(&mut self, plugin: &str) {
        let answering = self.dialog.is_some() || self.confirm.is_some() || self.running || matches!(&self.shown, Some(Ok(node)) if has_form(node));
        if self.plugin == plugin && !answering {
            self.load_page(false);
        }
    }

    /// Loads the page; `fresh` (a search or refresh the user asked for) shows nothing from before first.
    pub fn load_page(&mut self, fresh: bool) {
        self.load += 1;
        let load = self.load;
        let key = self.cache_key();
        if !fresh && let Some((_, node)) = self.cache.iter().find(|(k, _)| *k == key) {
            if self.shown_key.as_deref() != Some(key.as_str()) {
                let node = node.clone();
                self.draw(node, Some(key.clone()));
            }
        } else if (self.shown_key.as_deref() != Some(key.as_str()) || fresh) && (!fresh || self.shown.is_none()) {
            self.shown = None;
            self.shown_key = None;
        }
        self.call("plugin_list", json!({}), move |r| Some(Incoming::Listed(load, r)));
    }

    fn render(&mut self) {
        let load = self.load;
        let key = self.cache_key();
        self.call("plugin_render", json!({ "id": self.plugin, "page": self.page, "params": self.params }), move |r| Some(Incoming::Rendered(load, key, r)));
    }

    fn draw(&mut self, node: Value, key: Option<String>) {
        self.forms.clear();
        self.reorders.clear();
        self.editing.clear();
        self.shown = Some(Ok(Rc::new(node)));
        self.shown_key = key;
        self.forget_images();
    }

    /// Lets go of the images neither the page nor its dialog has any more (nor the one opened larger), their
    /// textures freed when next drawn: each page drawn again with others kept every one before.
    fn forget_images(&mut self) {
        if self.images.is_empty() {
            return;
        }
        let page = match &self.shown {
            Some(Ok(node)) => node.to_string(),
            _ => String::new(),
        };
        let dialog = self.dialog.as_ref().map(|(_, node)| node.to_string()).unwrap_or_default();
        let large = self.large.as_ref().map(|(uri, _)| uri.clone());
        let gone: Vec<String> = self.images.keys().filter(|uri| large.as_ref() != Some(*uri) && !page.contains(uri.as_str()) && !dialog.contains(uri.as_str())).cloned().collect();
        for uri in gone {
            if let Some(Image::Shown { texture, .. }) = self.images.remove(&uri) {
                self.unused_textures.push(texture);
            }
        }
    }

    /// Frees the textures of images let go of.
    fn free_images(&mut self, ui: &mut Ui) {
        self.freer.get_or_insert_with(|| ui.ctx().image_freer());
        for texture in self.unused_textures.drain(..) {
            ui.ctx().free_image(texture);
        }
    }

    /// The plugin's `key` in `SECTIONS_KEY`: as changed here while that change's save is on its way, else as kept
    /// (2026-12-10: read back from app data meanwhile, a section clicked open showed closed until its save landed,
    /// and a second click before then saved it open again).
    fn section(&self, key: &str) -> Value {
        if let Some((_, value)) = self.kept.borrow().get(&(self.plugin.clone(), key.to_string())) {
            return value.clone();
        }
        taskproxy::shell_view::app_value(&self.app, SECTIONS_KEY)[&self.plugin][key].clone()
    }

    /// Whether a section or panel is open: as the user left it, or as the plugin starts it.
    fn saved_open(&self, key: &str, fallback: bool) -> bool {
        self.section(key).as_bool().unwrap_or(fallback)
    }

    /// Keeps `value` as the plugin's `key` in `SECTIONS_KEY`. Read and changed in its turn, once the changes sent
    /// before it have landed (2026-12-09: built on app data as the frame saw it, a second section opened before the
    /// first's save had landed closed the first again). Why it couldn't be kept is said by the control at `near`, or
    /// as an alert when nothing is near.
    fn save_section(&self, key: &str, value: Value, near: Option<&str>) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        let (plugin, key, near) = (self.plugin.clone(), key.to_string(), near.map(String::from));
        // (Shown as changed until this save lands)
        let save = self.kept_saves.get() + 1;
        self.kept_saves.set(save);
        self.kept.borrow_mut().insert((plugin.clone(), key.clone()), (save, value.clone()));
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let mut all = taskproxy::shell_view::app_value(&app, SECTIONS_KEY);
            if !all.is_object() {
                all = json!({});
            }
            if !all[&plugin].is_object() {
                all[&plugin] = json!({});
            }
            if value.is_null() {
                all[&plugin].as_object_mut().map(|o| o.remove(&key));
            } else {
                all[&plugin][&key] = value;
            }
            let kept = match Args::new(json!({ "patch": { "set": { SECTIONS_KEY: all } }, "screen": "native-plugin" })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await.map(|_| ()),
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Kept { plugin, key, save, result: kept.map_err(|err| (near, err)) });
            }
            wake();
        });
    }

    fn side_key(&self) -> String {
        let project = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        format!("side:{project}:{}", self.page)
    }

    /// The page's title and subtitle: the plugin's name, then the page's, as the web page handler sets them.
    pub fn title(&self) -> (String, String) {
        let plugin = self.info.as_ref().and_then(|i| i["manifest"]["name"].as_str().map(String::from)).unwrap_or_else(|| self.plugin.clone());
        (plugin, self.page_name(&self.page))
    }

    fn page_name(&self, page: &str) -> String {
        self.info.as_ref().and_then(|i| i["manifest"]["pages"].as_array().cloned()).unwrap_or_default().iter().find(|p| p["id"] == page).and_then(|p| p["name"].as_str().map(String::from)).unwrap_or_else(|| page.to_string())
    }

    /// Shows another of the plugin's pages beside this one.
    fn show_side(&mut self, page: &str, params: Map<String, Value>, cover: Option<bool>) {
        let side = self.side.get_or_insert_with(|| {
            let mut side = Box::new(PluginPage::new(self.app.clone(), self.wake.clone()));
            side.is_side = true;
            side
        });
        side.plugin = self.plugin.clone();
        side.page = page.to_string();
        // A page beside another has no address, so its params are as its address would carry them.
        side.params = parse_url(&page_url(&self.plugin, page, &params)).map(|p| p.2).unwrap_or_default();
        side.dialog = None;
        side.load_page(false);
        if let Some(cover) = cover {
            self.cover = cover;
        }
        self.save_side();
    }

    fn save_side(&self) {
        let value = match &self.side {
            Some(side) => {
                let mut state = json!({ "page": side.page, "params": side.params });
                if self.cover {
                    state["cover"] = json!(true);
                }
                state
            }
            None => Value::Null,
        };
        if self.section(&self.side_key()) != value {
            self.save_section(&self.side_key(), value, None);
        }
    }

    /// Does what the page beside asked while it was drawn (`side_ui`), now that it's back in `self.side`.
    fn change_side(&mut self, changes: Vec<SideChange>) {
        for change in changes {
            match change {
                SideChange::Open(page, params) => self.show_side(&page, params, None),
                SideChange::Save => self.save_side(),
                SideChange::Close => self.close_side(),
            }
        }
    }

    pub fn close_side(&mut self) {
        self.side = None;
        self.cover = false;
        self.save_side();
    }

    fn take_incoming(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Listed(load, result) => {
                    if load != self.load {
                        continue;
                    }
                    let info = result.ok().and_then(|list| list.as_array().and_then(|l| l.iter().find(|p| p["id"] == self.plugin).cloned()));
                    self.needs_setup = info.as_ref().is_some_and(|i| !i["configured"].as_bool().unwrap_or(true));
                    self.info = info;
                    if self.needs_setup {
                        continue;
                    }
                    // The page left open beside this one opens again.
                    if !self.is_side && self.side.is_none() {
                        let saved = self.section(&self.side_key());
                        if let Some(page) = saved["page"].as_str().filter(|p| !p.is_empty()) {
                            let params = saved["params"].as_object().cloned().unwrap_or_default();
                            self.show_side(page, params, Some(saved["cover"].as_bool().unwrap_or(false)));
                        }
                    }
                    self.render();
                }
                Incoming::Rendered(load, key, result) => {
                    if load != self.load {
                        continue;
                    }
                    match result {
                        Ok(node) => {
                            let same = self.shown_key.as_deref() == Some(key.as_str()) && matches!(&self.shown, Some(Ok(n)) if **n == node);
                            self.cache.retain(|(k, _)| *k != key);
                            self.cache.push((key.clone(), node.clone()));
                            if self.cache.len() > CACHE_SIZE {
                                self.cache.remove(0);
                            }
                            if !same {
                                self.draw(node, Some(key));
                            }
                        }
                        Err(err) => {
                            if self.shown_key.as_deref() == Some(key.as_str()) {
                                // A page shown from before stays, and says it couldn't be brought up to date.
                                self.asks.alerts.push((err, String::from("danger")));
                            } else {
                                self.shown = Some(Err(err));
                                self.shown_key = None;
                            }
                        }
                    }
                }
                // (An answer for a page left meanwhile is that page's: drawn here, it would draw over this one)
                Incoming::Answered { result, at, .. } | Incoming::Host { result, at, .. } if self.answered_elsewhere(&at, &result) => {}
                Incoming::Options { result, at, .. } if self.answered_elsewhere(&at, &result) => {}
                Incoming::Answered { result, ctx, trigger, .. } => {
                    self.running = false;
                    self.busy = None;
                    match result {
                        Ok(answer) => self.apply(answer, ctx, &trigger),
                        Err(err) => {
                            self.notes.insert(trigger, (err, "danger"));
                        }
                    }
                }
                Incoming::Host { result, trigger, .. } => {
                    self.running = false;
                    self.busy = None;
                    match result {
                        Ok(message) => {
                            if let Some(text) = message.as_str().filter(|t| !t.is_empty()) {
                                self.notes.insert(trigger, (text.to_string(), "success"));
                            }
                        }
                        Err(err) => {
                            self.notes.insert(trigger, (err, "danger"));
                        }
                    }
                }
                Incoming::Options { result, owner, anchor, current, pick, .. } => {
                    self.running = false;
                    self.busy = None;
                    match result {
                        Ok(answer) => {
                            let choices: Vec<(String, String)> = answer["options"].as_array().into_iter().flatten().map(|o| (value_text(&o["value"]), o["label"].as_str().unwrap_or_default().to_string())).collect();
                            if choices.is_empty() {
                                self.notes.insert(owner, (String::from("There is nothing to change it to."), "info"));
                            } else {
                                let current = choices.iter().position(|c| c.1 == current);
                                self.menu = Some(Menu { owner, anchor, choices, current, pick });
                            }
                        }
                        Err(err) => {
                            self.notes.insert(owner, (err, "danger"));
                        }
                    }
                }
                Incoming::Suggested { result, ask, form, field, anchor } => {
                    if ask != self.mention_ask {
                        continue;
                    }
                    let choices: Vec<(String, String)> = result.ok().map(|a| a["options"].as_array().into_iter().flatten().map(|o| (value_text(&o["value"]), o["label"].as_str().unwrap_or_default().to_string())).collect()).unwrap_or_default();
                    self.menu = (!choices.is_empty()).then(|| Menu { owner: format!("{form}/{field}"), anchor, choices, current: None, pick: Pick::Mention(form, field) });
                }
                Incoming::NotOpened(path, err) => {
                    self.notes.insert(path, (format!("The link couldn't be opened: {err}"), "danger"));
                }
                Incoming::Kept { plugin, key, save, result } => {
                    // (Landed: read from app data again, unless a later change to it is on its way)
                    let at = (plugin, key);
                    if self.kept.borrow().get(&at).is_some_and(|(newest, _)| *newest == save) {
                        self.kept.borrow_mut().remove(&at);
                    }
                    if let Err((near, err)) = result {
                        let said = format!("This couldn't be kept for next time: {err}");
                        match near {
                            Some(path) => {
                                self.notes.insert(path, (said, "warning"));
                            }
                            None => self.asks.alerts.push((said, String::from("warning"))),
                        }
                    }
                }
                Incoming::CheckedOut { run, branch, at } => {
                    if at == self.here() && self.confirm.is_none() {
                        self.confirm = Some((branch_question(&run.new_branch().unwrap_or_default(), branch.as_deref()), run));
                    }
                }
                Incoming::Copied(trigger, result) => {
                    self.notes.insert(
                        trigger,
                        match result {
                            Ok(_) => (String::from("Copied."), "success"),
                            Err(err) => (format!("It couldn't be copied: {err}"), "danger"),
                        },
                    );
                }
                // (Unless the image was let go of while it was decoded)
                Incoming::Image(uri, decoded) => {
                    if let Some(image) = self.images.get_mut(&uri) {
                        *image = decoded.map(Image::Decoded).unwrap_or(Image::Failed);
                    }
                }
            }
        }
    }

    /// Acts on what the plugin answered.
    fn apply(&mut self, result: Value, ctx: Ctx, trigger: &str) {
        let in_dialog = ctx == Ctx::Dialog && self.dialog.is_some();
        if let Some(text) = result["message"]["text"].as_str().filter(|t| !t.is_empty()) {
            let leaves = !result["navigate"].is_null() || result["closeDialog"].as_bool().unwrap_or(false) || !result["ui"].is_null() || (result["refresh"].as_bool().unwrap_or(false) && !in_dialog) || !result["dialog"].is_null();
            let variant = theme(&result["message"]["theme"]).unwrap_or("info");
            if leaves {
                self.asks.alerts.push((text.to_string(), variant.to_string()));
            } else {
                self.notes.insert(trigger.to_string(), (text.to_string(), variant));
            }
        }
        if result["closeDialog"].as_bool().unwrap_or(false) || (!result["navigate"].is_null() && self.dialog.is_some()) {
            self.dialog = None;
        }
        if result["navigate"].is_object() {
            let target = &result["navigate"];
            let page = target["page"].as_str().unwrap_or_default().to_string();
            let params = target["params"].as_object().cloned().unwrap_or_default();
            if self.is_side {
                self.parent_navigate = Some((page, params));
                return;
            }
            if target["side"].as_bool() == Some(true) && !self.card {
                self.show_side(&page, params, target["cover"].as_bool());
                return;
            }
            let url = page_url(&self.plugin, &page, &params);
            let here = page_url(&self.plugin, &self.page, &self.params);
            if url == here {
                self.load_page(true);
            } else {
                self.asks.navigate = Some(url);
            }
            return;
        }
        if result["dialog"].is_object() {
            self.dialog = Some((result["dialog"]["title"].as_str().unwrap_or_default().to_string(), Rc::new(result["dialog"]["ui"].clone())));
            self.forms.retain(|k, _| !k.starts_with('d'));
        }
        if !result["ui"].is_null() {
            if in_dialog && !result["closeDialog"].as_bool().unwrap_or(false) {
                if let Some(dialog) = &mut self.dialog {
                    dialog.1 = Rc::new(result["ui"].clone());
                }
                self.forms.retain(|k, _| !k.starts_with('d'));
            } else if !in_dialog {
                self.draw(result["ui"].clone(), None);
                return;
            }
        }
        if let Some(cover) = result["cover"].as_bool() {
            if self.is_side {
                self.parent_navigate = None;
            }
            self.cover = cover;
        }
        if result["refresh"].as_bool().unwrap_or(false) {
            if self.card {
                self.parent_refresh = true;
                return;
            }
            self.load_page(true);
            if self.is_side {
                self.parent_refresh = true;
            }
        }
    }

    fn start(&mut self, run: Run) {
        if self.running {
            return;
        }
        if self.confirm.is_none()
            && let Some(question) = run.question()
        {
            // A new branch is asked about by its name as typed and the branch it starts from, read now, whatever the
            // plugin's question says (2026-12-28: it asked to "create this branch from the current branch")
            if run.new_branch().is_some() {
                let (app, inbox, wake, at) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), self.here());
                taskproxy::app::spawn_blocking(move || {
                    let branch = taskproxy::shell_view::checked_out_branch(&app).map(|(_, branch)| branch);
                    if let Ok(mut inbox) = inbox.lock() {
                        inbox.push(Incoming::CheckedOut { run, branch, at });
                    }
                    wake();
                });
                return;
            }
            self.confirm = Some((question, run));
            return;
        }
        self.notes.remove(&run.trigger);
        if run.action["host"].is_object() {
            let mut host = run.action["host"].clone();
            // A form submitted with a host action fills that action's own fields of the same name.
            if let Some(form) = &run.form {
                let keys: Vec<String> = host.as_object().map(|o| o.keys().filter(|k| *k != "type").cloned().collect()).unwrap_or_default();
                for key in keys {
                    if let Some(v) = form.get(&key) {
                        host[&key] = v.clone();
                    }
                }
            }
            self.run_host(host, run.ctx, run.trigger);
            return;
        }
        self.begin(&run.trigger);
        let request = json!({ "page": self.page, "pageParams": self.params, "action": run.action["id"], "params": run.action["params"].as_object().cloned().unwrap_or_default(), "form": run.form.unwrap_or_default() });
        let (ctx, trigger, at) = (run.ctx, run.trigger, self.here());
        self.call("plugin_action", json!({ "id": self.plugin, "request": request }), move |result| Some(Incoming::Answered { result, ctx, trigger, at }));
    }

    /// A call started by the control `trigger`: the page waits for it, and the control shows it's loading.
    fn begin(&mut self, trigger: &str) {
        self.running = true;
        self.busy = Some(trigger.to_string());
        #[cfg(test)]
        self.started.push(trigger.to_string());
    }

    fn run_host(&mut self, host: Value, ctx: Ctx, trigger: String) {
        match host["type"].as_str() {
            Some("toggle") => {
                let key = format!("panel:{}", host["key"].as_str().unwrap_or_default());
                let fallback = self.panel_defaults(ctx).get(&key).copied().unwrap_or(false);
                let open = !self.saved_open(&key, fallback);
                self.save_section(&key, json!(open), Some(&trigger));
            }
            Some("openSettings") => self.asks.open_settings = Some(self.plugin.clone()),
            // (The plugin spec's timer: the header's timer on one of the plugin's tickets, logged to it through the plugin)
            Some("timer.start") => {
                let (key, title) = (host["key"].as_str().unwrap_or_default().trim(), host["title"].as_str().unwrap_or_default().trim());
                if !key.is_empty() {
                    crate::ticket_timer::start(&self.app, &self.plugin, key, title);
                }
            }
            Some("copy") => {
                let text = host["text"].as_str().unwrap_or_default().to_string();
                self.call("copy_text", json!({ "text": text }), move |r| Some(Incoming::Copied(trigger, r)));
            }
            _ => {
                self.begin(&trigger);
                let at = self.here();
                self.call("plugin_host_action", json!({ "id": self.plugin, "action": host }), move |result| Some(Incoming::Host { result, trigger, at }));
            }
        }
    }

    /// The panels' keys and whether each starts open, in the page or dialog.
    fn panel_defaults(&self, ctx: Ctx) -> HashMap<String, bool> {
        fn walk(node: &Value, out: &mut HashMap<String, bool>) {
            if node["type"] == "panel" {
                out.insert(format!("panel:{}", node["key"].as_str().unwrap_or_default()), node["open"].as_bool().unwrap_or(false));
            }
            for key in ["children", "buttons"] {
                for child in node[key].as_array().into_iter().flatten() {
                    walk(child, out);
                }
            }
            for item in node["items"].as_array().into_iter().flatten() {
                walk(&item["value"], out);
                walk(&item["edit"], out);
                for child in item["children"].as_array().into_iter().flatten() {
                    walk(child, out);
                }
            }
            for row in node["rows"].as_array().into_iter().flatten() {
                for cell in row["cells"].as_array().into_iter().flatten() {
                    walk(cell, out);
                }
            }
        }
        let mut out = HashMap::new();
        match ctx {
            Ctx::Page => {
                if let Some(Ok(node)) = &self.shown {
                    walk(node, &mut out);
                }
            }
            Ctx::Dialog => {
                if let Some((_, node)) = &self.dialog {
                    walk(node, &mut out);
                }
            }
        }
        out
    }

    /// Draws the page, with the plugin's settings (from `plugins`) when it isn't set up for this project. Returns
    /// what it asks of the shell.
    pub fn ui(&mut self, ui: &mut Ui, plugins: &mut crate::plugins::Plugins) -> Asks {
        // (The keymap's actions, as bound now, for drawing on its own too)
        crate::keys::apply(ui, &self.app);
        self.take_incoming();
        self.forget_other_projects();
        self.free_images(ui);
        let mut runs = Vec::new();
        if self.side.is_some() && !self.is_side {
            let ratio = self.section("split:ratio").as_f64().filter(|r| *r > 0.0 && *r < 1.0).unwrap_or(0.5) as f32;
            let width = ui.available_width();
            let narrow = width < 700.0 || self.cover;
                if narrow {
                // The page beside covers this one; a button switches back to it
                ui.horizontal_wrapped(|ui| {
                    if crate::widgets::button(ui, &format!("Back to {}", self.page_name(&self.page)), "secondary").clicked() {
                        self.close_side();
                    }
                });
                if let Some(mut side) = self.side.take() {
                    let changes = self.side_ui(ui, &mut side, plugins);
                    self.side = Some(side);
                    self.change_side(changes);
                }
            } else {
                let options = fabric_ui::widgets::SplitOptions::horizontal("Page and the page beside it", width * ratio);
                let mut side = self.side.take();
                let mut main_runs = Vec::new();
                let id = self.plugin.clone();
                // (Each pane drawn in turn, so the page and the plugins are each borrowed once at a time)
                let this = std::cell::RefCell::new(&mut *self);
                let tools = std::cell::RefCell::new(&mut *plugins);
                let mut changes = Vec::new();
                let out = ui.split(("plugin-split", &id), options, |ui| ui.scroll_area("plugin-main", f32::INFINITY, |ui| this.borrow_mut().page_ui(ui, &mut tools.borrow_mut(), &mut main_runs)), |ui| {
                    if let Some(side) = side.as_mut() {
                        changes = this.borrow_mut().side_ui(ui, side, &mut tools.borrow_mut());
                    }
                });
                if out.changed && width > 0.0 {
                    let first = out.size / width;
                    this.borrow().save_section("split:ratio", json!(first), None);
                }
                self.side = side;
                self.change_side(changes);
                runs.extend(main_runs);
            }
        } else {
            ui.scroll_area(("plugin-page", self.is_side), f32::INFINITY, |ui| self.page_ui(ui, plugins, &mut runs));
        }
        self.overlays_ui(ui, &mut runs);
        for run in runs {
            self.start(run);
        }
        std::mem::take(&mut self.asks)
    }

    /// Draws the page beside this one, taken out of `self.side` while it's drawn: what it changes about the page
    /// beside (another page, closed, saved) is returned, to be done once it's back.
    fn side_ui(&mut self, ui: &mut Ui, side: &mut PluginPage, plugins: &mut crate::plugins::Plugins) -> Vec<SideChange> {
        let mut changes = Vec::new();
        let mut close = false;
        let mut own = false;
        // Its tools at the top right, above the page, as the web page's `.plugin-split-tools`
        let size = (ui.theme().text_size * 2.0).round();
        let (start, width) = (ui.cursor(), ui.available_width());
        let tools_w = size * 2.0 + 4.0;
        {
            let mut c = ui.child_ui(Rect::from_min_size(vec2(start.x + (width - tools_w).max(0.0), start.y), vec2(tools_w, size)), fabric_ui::Direction::Horizontal { wrap: false });
            if crate::icons::button(&mut c, "expand", size, "Open as its own page").clicked() {
                own = true;
            }
            c.add_space(4.0);
            if crate::icons::button(&mut c, "xmark", size, "Close").clicked() {
                close = true;
            }
        }
        ui.allocate(vec2(width, size));
        let asks = side.ui(ui, plugins);
        self.asks.alerts.extend(asks.alerts);
        if asks.open_settings.is_some() {
            self.asks.open_settings = asks.open_settings;
        }
        if let Some((page, params)) = side.parent_navigate.take() {
            // What a page beside this one navigates to opens beside it, except this page itself.
            if page == self.page {
                self.params = params;
                self.load_page(true);
            } else {
                changes.push(SideChange::Open(page, params));
            }
        }
        if std::mem::take(&mut side.parent_refresh) {
            self.load_page(true);
        }
        if side.cover != self.cover {
            self.cover = side.cover;
            changes.push(SideChange::Save);
        }
        if own {
            self.asks.navigate = Some(page_url(&self.plugin, &side.page, &side.params));
            changes.push(SideChange::Close);
        } else if close {
            changes.push(SideChange::Close);
        }
        changes
    }

    fn page_ui(&mut self, ui: &mut Ui, plugins: &mut crate::plugins::Plugins, runs: &mut Vec<Run>) {
        if self.needs_setup {
            let info = self.info.clone().unwrap_or(Value::Null);
            let name = info["manifest"]["name"].as_str().or(info["id"].as_str()).unwrap_or_default().to_string();
            let project = taskproxy::shell_view::open_project(&self.app).map(|p| p.name).unwrap_or_else(|| String::from("this project"));
            crate::layout::screen_header(ui, &format!("Set up {name} for {project}"), None, &[]);
            let needs_settings = info["manifest"]["permissions"]["variables"].as_array().is_some_and(|v| !v.is_empty());
            ui.wrapped_label(&if !needs_settings {
                format!("{name} is not turned on for this project.")
            } else if info["signIns"].as_u64().unwrap_or(0) > 0 {
                format!("{name} is not set up for this project yet. Use the settings from another project, or enter new ones for this one.")
            } else {
                format!("{name} needs a few settings before it can connect. They are kept for this project only.")
            });
            if plugins.setup_ui(ui, &self.plugin) {
                self.load_page(true);
            }
            return;
        }
        // (The tree shared, not copied: a frame copied it whole, pictures and all, 2026-12-09)
        match self.shown.as_ref().map(|shown| shown.as_ref().map(Rc::clone).map_err(String::clone)) {
            None => {
                ui.weak("Loading Content");
            }
            Some(Err(err)) => {
                crate::widgets::alert(ui, &err, "danger", false);
                if crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon("Try again", "refresh", "secondary")]).1[0].clicked() {
                    self.load_page(true);
                }
            }
            Some(Ok(node)) => self.node_ui(ui, &node, "p", Ctx::Page, None, runs),
        }
    }

    /// The dialog, the question before an action, the image opened larger, and the open list of choices.
    fn overlays_ui(&mut self, ui: &mut Ui, runs: &mut Vec<Run>) {
        if let Some((title, node)) = self.dialog.as_ref().map(|(title, node)| (title.clone(), Rc::clone(node))) {
            let mut open = true;
            ui.dialog(&mut open, &title, |ui| {
                ui.scroll_area("plugin-dialog", 480.0, |ui| self.node_ui(ui, &node, "d", Ctx::Dialog, None, runs));
            });
            if !open {
                self.dialog = None;
                self.menu = None;
            }
        }
        if let Some((question, run)) = &self.confirm {
            let question = question.clone();
            let mut open = true;
            // (Named for what it does, as every other question's dialog and button are)
            let act = run.action["label"].as_str().filter(|l| !l.trim().is_empty()).unwrap_or("Confirm").to_string();
            let form = crate::layout::DialogForm::new(&act, &[crate::widgets::Action::new(&act, "primary")]).width(480.0).show(ui, &mut open, |ui| {
                ui.wrapped_label(&question);
            });
            let answer = if form.pressed == Some(0) { Some(true) } else { form.cancelled.then_some(false) };
            if !open || answer.is_some() {
                let (_, run) = self.confirm.take().expect("asked");
                if answer == Some(true) {
                    let mut action = run.action;
                    action["confirm"] = Value::Null;
                    action["confirmForm"] = Value::Null;
                    runs.push(Run { action, ..run });
                }
            }
        }
        if let Some((uri, alt)) = self.large.clone() {
            let mut open = true;
            let title = if alt.is_empty() { String::from("Image") } else { alt };
            // Close at the left, Copy Image at the right, what copying said above them
            let said = self.notes.get("large-image").cloned();
            let mut copy_asked = false;
            let form = crate::layout::DialogForm::new(&title, &[crate::widgets::Action::icon("Copy image", "copy", "secondary")])
                .width(940.0)
                .cancel("Close")
                .alert(said.as_ref().map(|(text, variant)| (text.as_str(), *variant)))
                .show(ui, &mut open, |ui| {
                    if let Some(Image::Shown { texture, width, height }) = self.images.get(&uri) {
                        let scale = (900.0 / width).min(600.0 / height).min(1.0);
                        let r = ui.image_labeled(*texture, vec2(width * scale, height * scale), &title);
                        // (Right-clicked: Copy Image, as a browser's picture has)
                        let r = ui.interact(r.rect, ui.make_id("large-image-menu"), Sense::CLICK);
                        if let Some(true) = ui.context_menu(&r, |ui| ui.menu_item("Copy Image").clicked()) {
                            copy_asked = true;
                        }
                    }
                });
            if form.pressed == Some(0) || copy_asked {
                self.copy_image(&uri, "large-image");
            }
            if form.alert_closed {
                self.notes.remove("large-image");
            }
            if !open {
                self.large = None;
            }
        }
        if let Some(menu) = &self.menu {
            let labels: Vec<&str> = menu.choices.iter().map(|c| c.1.as_str()).collect();
            let keys = matches!(menu.pick, Pick::Mention(..));
            let out = ui.choice_popup(("plugin-menu", &menu.owner), menu.anchor, &labels, menu.current, keys);
            if let Some(i) = out.picked {
                let menu = self.menu.take().expect("open");
                let (value, label) = menu.choices[i].clone();
                match menu.pick {
                    Pick::Select(action, ctx) => {
                        let mut form = Map::new();
                        form.insert(String::from("value"), json!(value));
                        runs.push(Run { action, form: Some(form), ctx, trigger: menu.owner });
                    }
                    Pick::Mention(form, field) => {
                        let state = self.forms.entry(form).or_default();
                        let text = state.values.get(&field).and_then(Value::as_str).unwrap_or_default().to_string();
                        if let Some((start, _)) = mention_query(&text) {
                            let written = format!("@{label}");
                            state.values.insert(field.clone(), json!(format!("{}{written} ", &text[..start])));
                            state.mentions.entry(field).or_default().insert(written, json!(value));
                        }
                    }
                }
            } else if out.closed {
                self.menu = None;
            }
        }
        self.send_reorder(ui, runs);
        // A mention's letters, asked once typing pauses (a frame asked for then, not a waker spawned each frame)
        if let Some((at, form, field, query, anchor)) = self.mention_due.clone() {
            let wait = Duration::from_millis(200);
            if at.elapsed() >= wait {
                self.mention_due = None;
                self.ask_mentions(&form, &field, &query, anchor);
            } else {
                ui.ctx().request_repaint_after((wait - at.elapsed()).as_secs_f64());
            }
        }
    }

    fn ask_mentions(&mut self, form: &str, field: &str, query: &str, anchor: Rect) {
        let suggest = self.field_suggest(form, field);
        let Some(mut action) = suggest else { return };
        if !action["params"].is_object() {
            action["params"] = json!({});
        }
        action["params"]["query"] = json!(query);
        self.mention_ask += 1;
        let ask = self.mention_ask;
        let request = json!({ "page": self.page, "pageParams": self.params, "action": action["id"], "params": action["params"], "form": {} });
        let (form, field) = (form.to_string(), field.to_string());
        self.call("plugin_action", json!({ "id": self.plugin, "request": request }), move |result| Some(Incoming::Suggested { result, ask, form, field, anchor }));
    }

    /// A field's `suggest` action, found by the form it's in.
    fn field_suggest(&self, form: &str, field: &str) -> Option<Value> {
        self.forms.get(form).and_then(|f| f.drawn.get(&format!("{field}.suggest"))).cloned()
    }

    /// Copies the picture at `uri` to the clipboard, what that said kept under note `note`.
    fn copy_image(&mut self, uri: &str, note: &str) {
        let bytes = uri.split_once(',').and_then(|(_, data)| base64::engine::general_purpose::STANDARD.decode(data).ok());
        let Some(bytes) = bytes else { return };
        let (app, inbox, wake, note) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), note.to_string());
        taskproxy::app::spawn(async move {
            let result = taskproxy::commands::from_window(&app, crate::host::WINDOW, "copy_image", Args::raw(bytes, HashMap::new())).await;
            if let Ok(mut i) = inbox.lock() {
                i.push(Incoming::Copied(note, result.map(|_| Value::Null)));
            }
            wake();
        });
    }

    fn note_ui(&mut self, ui: &mut Ui, path: &str) {
        if let Some((text, variant)) = self.notes.get(path).cloned()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.notes.remove(path);
        }
    }

    /// Draws a node. `form` is the form whose fields an Inputs node among its children adds to.
    fn node_ui(&mut self, ui: &mut Ui, node: &Value, path: &str, ctx: Ctx, form: Option<&str>, runs: &mut Vec<Run>) {
        ui.push_id(path, |ui| self.node_inner(ui, node, path, ctx, form, runs));
    }

    /// Children one after another: down a stack with Web UI's padding between them, as the web page's
    /// `webui-flex column gap: var(--padding)`, or along a row with the same between them.
    fn children_ui(&mut self, ui: &mut Ui, children: &Value, path: &str, ctx: Ctx, form: Option<&str>, runs: &mut Vec<Run>) {
        let along = !matches!(ui.direction(), fabric_ui::Direction::Vertical);
        let between = (GAP - if along { ui.theme().item_spacing.x } else { ui.theme().item_spacing.y }).max(0.0);
        for (i, child) in children.as_array().into_iter().flatten().enumerate() {
            if i > 0 && between > 0.0 && !child["type"].as_str().is_some_and(|t| t == "panel" && !self.saved_open(&format!("panel:{}", child["key"].as_str().unwrap_or_default()), child["open"].as_bool().unwrap_or(false))) {
                ui.add_space(between);
            }
            self.node_ui(ui, child, &format!("{path}/{i}"), ctx, form, runs);
        }
    }

    fn node_inner(&mut self, ui: &mut Ui, node: &Value, path: &str, ctx: Ctx, form: Option<&str>, runs: &mut Vec<Run>) {
        let text = node["text"].as_str().unwrap_or_default();
        match node["type"].as_str().unwrap_or_default() {
            "stack" => self.children_ui(ui, &node["children"], path, ctx, form, runs),
            "row" | "toolbar" => {
                ui.horizontal_wrapped(|ui| self.children_ui(ui, &node["children"], path, ctx, form, runs));
            }
            "heading" => {
                let level = node["level"].as_u64().unwrap_or(2).clamp(1, 4);
                if level <= 2 {
                    // The theme's heading where it fits; wrapped, larger and bold, where it doesn't
                    let wide = ui.layout_heading(text).size.x;
                    let room = ui.max_rect().width();
                    if wide <= room + 0.5 || !room.is_finite() {
                        ui.heading(text);
                    } else {
                        let size = ui.theme().heading_size;
                        let ink = ui.theme().strong_text;
                        ui.rich_label(&fabric_ui::RichText::new().bold(text).size(size).color(ink));
                    }
                } else {
                    strong_text(ui, text, true);
                }
            }
            "text" => {
                let wrap = !self.in_cell;
                if node["strong"].as_bool().unwrap_or(false) {
                    strong_text(ui, text, wrap);
                } else if node["muted"].as_bool().unwrap_or(false) {
                    let ink = ui.theme().text.alpha(0.75);
                    if wrap {
                        ui.rich_label(&fabric_ui::RichText::new().text(text).color(ink));
                    } else {
                        ui.colored_label(ink, text);
                    }
                } else {
                    ui.wrapped_label(text);
                }
            }
            "markdown" => self.markdown_ui(ui, node, path),
            "badge" => {
                crate::widgets::badge(ui, text, theme(&node["theme"]).unwrap_or("secondary"));
            }
            "link" => {
                let ink = ui.theme().text;
                if text_link(ui, text, ink, false, false).clicked() {
                    runs.push(Run { action: node["action"].clone(), form: None, ctx, trigger: path.to_string() });
                }
                self.note_ui(ui, path);
            }
            "button" => self.button_ui(ui, node, path, ctx, runs),
            "properties" => self.properties_ui(ui, node, path, ctx, form, runs),
            "table" => self.table_ui(ui, node, path, ctx, runs),
            "select" => {
                let r = ui.add_enabled(!self.running, |ui| crate::widgets::select_pill(ui, text, theme(&node["theme"])));
                if r.clicked() {
                    self.notes.remove(path);
                    self.begin(path);
                    let options = node["options"].clone();
                    let request = json!({ "page": self.page, "pageParams": self.params, "action": options["id"], "params": options["params"].as_object().cloned().unwrap_or_default(), "form": {} });
                    let (owner, anchor, current, pick, at) = (path.to_string(), r.rect, text.to_string(), Pick::Select(node["action"].clone(), ctx), self.here());
                    self.call("plugin_action", json!({ "id": self.plugin, "request": request }), move |result| Some(Incoming::Options { result, owner, anchor, current, pick, at }));
                }
                self.note_ui(ui, path);
            }
            "clip" => {
                let (shown, tip) = clip(text, node["max"].as_u64().unwrap_or(30) as usize, node["tip"].as_u64().unwrap_or(100) as usize);
                let opens = !node["action"].is_null() && (tip.is_some() || node["always"].as_bool().unwrap_or(false));
                // On one line, as the web page's `.plugin-clip` (white-space: nowrap): in the text's colour, a
                // theme's tint and bold, or dimmed when muted; dotted underneath when it opens all of it
                let tint = theme(&node["theme"]).and_then(|t| tinted(ui, t));
                let ink = match tint {
                    Some(c) => c,
                    None if node["muted"].as_bool().unwrap_or(false) => ui.theme().text.alpha(0.75),
                    None => ui.theme().text,
                };
                let r = if opens {
                    text_link(ui, &shown, ink, true, tint.is_some())
                } else if tint.is_some() {
                    let r = crate::widgets::strong(ui, &shown);
                    let at = r.rect;
                    // (Bold in the tint: drawn over in its colour)
                    let g = ui.layout_text(&shown, ui.theme().text_size, None);
                    if g.size.x <= at.width() {
                        ui.paint_galley(at.min, &g, ink);
                        ui.paint_galley(at.min + vec2(0.6, 0.0), &g, ink);
                    }
                    r
                } else {
                    ui.colored_label(ink, &shown)
                };
                if let Some(tip) = &tip {
                    ui.tooltip(&r, tip);
                }
                if opens && r.clicked() {
                    runs.push(Run { action: node["action"].clone(), form: None, ctx, trigger: path.to_string() });
                }
                self.note_ui(ui, path);
            }
            "section" => {
                let key = node["key"].as_str().unwrap_or_default();
                let fallback = node["open"].as_bool().unwrap_or(false);
                let open = self.saved_open(key, fallback);
                let title = node["title"].as_str().unwrap_or_default();
                let header = format!("{} {title}", if open { "▾" } else { "▸" });
                // As the web page's `.plugin-section`: a box with a faint border, its summary the title in bold with
                // the subtitle dimmed after it, clicked to open or close it
                let clear = ui.theme().panel_bg.alpha(0.0);
                let ((), _) = crate::widgets::bordered(ui, clear, None, |ui| {
                    let r = ui.horizontal_wrapped(|ui| {
                        let ink = ui.theme().strong_text;
                        let r = text_link(ui, &header, ink, false, true);
                        if let Some(sub) = node["subtitle"].as_str() {
                            let dim = ui.theme().text.alpha(0.75);
                            ui.colored_label(dim, sub);
                        }
                        r
                    });
                    if r.clicked() {
                        self.save_section(key, json!(!open), Some(path));
                    }
                    self.note_ui(ui, path);
                    if open {
                        ui.add_space(GAP);
                        self.children_ui(ui, &node["children"], path, ctx, form, runs);
                    }
                });
            }
            "panel" => {
                let key = format!("panel:{}", node["key"].as_str().unwrap_or_default());
                if self.saved_open(&key, node["open"].as_bool().unwrap_or(false)) {
                    self.children_ui(ui, &node["children"], path, ctx, form, runs);
                }
            }
            "inputs" => {
                let into = form.map(String::from).unwrap_or_else(|| path.to_string());
                let fields = node["fields"].as_array().map(Vec::as_slice).unwrap_or_default();
                let mut at = 0;
                while at < fields.len() {
                    // Each run of choices as framed boxes side by side, as the web page's `.plugin-inputs` lays them
                    // out: at least 14em wide each, a row's boxes sharing its width, wrapping onto more rows
                    let run = fields[at..].iter().take_while(|f| f["kind"] == "multiselect").count();
                    if run == 0 {
                        self.field_ui(ui, &fields[at], &into, ctx);
                        at += 1;
                        continue;
                    }
                    self.choice_boxes_ui(ui, &fields[at..at + run], &into, ctx);
                    at += run;
                }
            }
            "form" => self.form_ui(ui, node, path, ctx, runs),
            "reorder" => self.reorder_ui(ui, node, path, ctx, runs),
            "notice" => {
                crate::widgets::alert(ui, text, theme(&node["theme"]).unwrap_or("info"), false);
            }
            "empty" => {
                // As the web page's `.plugin-empty`: italic, dimmed
                let ink = ui.theme().text.alpha(0.75);
                ui.rich_label(&fabric_ui::RichText::new().italic(text).color(ink));
            }
            other => {
                ui.weak(&format!("(This version of Task Proxy cannot show \"{other}\".)"));
            }
        }
    }

    /// Labels and values as the web page's `.plugin-properties` grid: each label in bold, in a column as wide as the
    /// longest (at least 8em, at most two fifths of the width), its value beside it an em along, rows half an em
    /// apart. A label with `edit` switches its value and its editor when clicked.
    fn properties_ui(&mut self, ui: &mut Ui, node: &Value, path: &str, ctx: Ctx, form: Option<&str>, runs: &mut Vec<Run>) {
        let items = node["items"].as_array().map(Vec::as_slice).unwrap_or_default();
        let t = ui.theme().clone();
        let width = ui.available_width();
        let gap = t.text_size;
        let longest = items.iter().map(|i| ui.layout_text(i["label"].as_str().unwrap_or_default(), t.text_size, None).size.x.ceil() + 1.6).fold(0.0, f32::max);
        let label_w = longest.max(t.text_size * 8.0).min((width * 0.4).max(0.0)).floor();
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                ui.add_space((t.text_size * 0.5 - t.item_spacing.y).max(0.0));
            }
            let at = format!("{path}/{i}");
            let label = item["label"].as_str().unwrap_or_default();
            let editing = self.editing.contains(&at);
            let top = ui.cursor();
            let (switched, label_bottom) = {
                let mut c = ui.child_ui(Rect::from_min_size(top, vec2(label_w, 1e5)), fabric_ui::Direction::Vertical);
                let switched = if !item["edit"].is_null() {
                    let ink = c.theme().strong_text;
                    let r = text_link(&mut c, label, ink, false, true);
                    c.tooltip(&r, &format!("Edit {label}"));
                    r.clicked()
                } else if item["action"].is_object() {
                    // In the plugin spec, a label with an action runs it, as a link does.
                    let ink = c.theme().strong_text;
                    let r = text_link(&mut c, label, ink, false, true);
                    if let Some(about) = item["action"]["label"].as_str().filter(|about| !about.is_empty()) {
                        c.tooltip(&r, about);
                    }
                    if r.clicked() {
                        runs.push(Run { action: item["action"].clone(), form: None, ctx, trigger: format!("{at}/label") });
                    }
                    false
                } else {
                    strong_text(&mut c, label, true);
                    false
                };
                (switched, c.used_rect().max.y)
            };
            if switched {
                if editing {
                    self.editing.remove(&at);
                } else {
                    self.editing.insert(at.clone());
                }
            }
            let value_bottom = {
                let mut c = ui.child_ui(Rect::from_min_max(vec2(top.x + label_w + gap, top.y), vec2(top.x + width.max(label_w + gap), top.y + 1e5)), fabric_ui::Direction::Vertical);
                if editing {
                    self.node_ui(&mut c, &item["edit"], &format!("{at}/edit"), ctx, form, runs);
                } else {
                    self.node_ui(&mut c, &item["value"], &format!("{at}/value"), ctx, form, runs);
                }
                c.used_rect().max.y
            };
            ui.allocate(vec2(width, (label_bottom.max(value_bottom) - top.y).max(0.0)));
        }
    }

    fn button_ui(&mut self, ui: &mut Ui, node: &Value, path: &str, ctx: Ctx, runs: &mut Vec<Run>) {
        let action = &node["action"];
        let label = action["label"].as_str().unwrap_or_default();
        let busy = self.busy.as_deref() == Some(path);
        let r = if let Some(on) = node["on"].as_bool() {
            let mut value = on;
            let r = ui.add_enabled(!self.running, |ui| ui.toggle(&mut value, label));
            r.clicked() || r.changed()
        } else {
            let is_toggle = action["host"]["type"] == "toggle";
            let pressed = is_toggle && {
                let key = format!("panel:{}", action["host"]["key"].as_str().unwrap_or_default());
                let fallback = self.panel_defaults(ctx).get(&key).copied().unwrap_or(false);
                self.saved_open(&key, fallback)
            };
            let theme_name = if pressed { "primary" } else { theme(&node["theme"]).unwrap_or("secondary") };
            let text = if busy { "Loading Content" } else { label };
            // The icon inside the button, before its text, as a `webui-button` with a `start-icon`
            let r = ui.add_enabled(!self.running, |ui| match action["icon"].as_str() {
                Some(icon) => crate::widgets::icon_button(ui, icon, text, theme_name),
                None => crate::widgets::button(ui, text, theme_name),
            });
            r.clicked()
        };
        if r {
            runs.push(Run { action: action.clone(), form: None, ctx, trigger: path.to_string() });
        }
        self.note_ui(ui, path);
    }

    fn markdown_ui(&mut self, ui: &mut Ui, node: &Value, path: &str) {
        let text = node["text"].as_str().unwrap_or_default().to_string();
        if node["toggle"].as_bool().unwrap_or(false) {
            let raw = self.raw.contains(path);
            // At the right, above the text, as the web page's `.plugin-markdown-mode`
            let label = if raw { "Show rendered" } else { "Show raw" };
            let t = ui.theme().clone();
            let g = ui.layout_text(label, t.text_size, None);
            let (start, width) = (ui.cursor(), ui.available_width());
            let w = (g.size.x.ceil() + 1.0).min(width);
            let clicked = {
                let mut c = ui.child_ui(Rect::from_min_size(vec2(start.x + width - w, start.y), vec2(w, g.size.y)), fabric_ui::Direction::Vertical);
                text_link(&mut c, label, t.text, false, false).clicked()
            };
            ui.allocate(vec2(width, g.size.y));
            if clicked {
                if raw {
                    self.raw.remove(path);
                } else {
                    self.raw.insert(path.to_string());
                }
            }
            if raw {
                let rows = text.lines().count().clamp(3, RAW_ROWS);
                ui.push_id(("raw", path), |ui| ui.text_view_multiline(&text, "Markdown", rows));
            } else {
                // (Its text selected apart from what's round it, so Ctrl+A takes the field's text alone)
                ui.text_region(("markdown", path), |ui| self.markdown_body_ui(ui, node, &text, path));
            }
            return;
        }
        self.markdown_body_ui(ui, node, &text, path);
    }

    /// A markdown node's text rendered, with its images.
    fn markdown_body_ui(&mut self, ui: &mut Ui, node: &Value, text: &str, path: &str) {
        // Images come only from the node's own data URIs, each drawn where its line is
        // (Borrowed: copied, every frame copied each picture's data)
        let empty = Map::new();
        let images = node["images"].as_object().unwrap_or(&empty);
        for piece in image_pieces(text) {
            match piece {
                Piece::Text(chunk) => self.follow_links(ui, &chunk, path),
                Piece::Image(alt, key) => {
                    if let Some(uri) = images.get(&key).and_then(Value::as_str) {
                        self.image_ui(ui, uri, &alt);
                    }
                }
            }
        }
        self.note_ui(ui, path);
    }

    /// Markdown, its links opened in the browser (web addresses only); one that can't be opened says why below the
    /// node at `path` (2026-12-09: the failure was dropped, so the click did nothing and said nothing).
    fn follow_links(&mut self, ui: &mut Ui, text: &str, path: &str) {
        if let Some(url) = crate::webui_md::markdown_ui(ui, text)
            && (url.starts_with("https://") || url.starts_with("http://"))
        {
            let path = path.to_string();
            self.call("open_url", json!({ "url": url }), move |result| result.err().map(|err| Incoming::NotOpened(path, err)));
        }
    }

    /// An image from a data URI, decoded off the window's thread; larger while hovered, and opened in a dialog
    /// (where it can be copied) when clicked.
    /// Only a picture's data URI is drawn, checked once when it's first seen (2026-12-09: checked every frame, the
    /// pattern ran over every picture's data each time); any other is left out.
    fn image_ui(&mut self, ui: &mut Ui, uri: &str, alt: &str) {
        static ALLOWED: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)^data:image/(png|jpe?g|gif|webp|bmp|avif);base64,[a-z0-9+/=]+$").expect("pattern"));
        if !self.images.contains_key(uri) {
            #[cfg(test)]
            URIS_CHECKED.with(|n| n.set(n.get() + 1));
            if !ALLOWED.is_match(uri) {
                self.images.insert(uri.to_string(), Image::Failed);
                return;
            }
            self.images.insert(uri.to_string(), Image::Decoding);
            let (inbox, wake, uri) = (self.inbox.clone(), self.wake.clone(), uri.to_string());
            taskproxy::app::spawn_blocking(move || {
                let decoded = uri.split_once(',').and_then(|(_, data)| base64::engine::general_purpose::STANDARD.decode(data).ok()).and_then(|bytes| fabric_ui::images::decode(&bytes).ok());
                if let Ok(mut i) = inbox.lock() {
                    i.push(Incoming::Image(uri, decoded));
                }
                wake();
            });
        }
        if let Some(Image::Decoded(_)) = self.images.get(uri)
            && let Some(Image::Decoded(image)) = self.images.remove(uri)
        {
            let (w, h) = (image.width as f32, image.height as f32);
            self.freer.get_or_insert_with(|| ui.ctx().image_freer());
            let shown = match ui.ctx().load_image(image.width, image.height, image.rgba) {
                Some(texture) => Image::Shown { texture, width: w, height: h },
                None => Image::Failed,
            };
            self.images.insert(uri.to_string(), shown);
        }
        match self.images.get(uri) {
            Some(Image::Shown { texture, width, height }) => {
                let scale = (160.0 / height).min(ui.available_width() / width).min(1.0);
                let r = ui.image_labeled(*texture, vec2(width * scale, height * scale), if alt.is_empty() { "Image" } else { alt });
                let r = ui.interact(r.rect, ui.make_id(("plugin-image", uri.len(), alt)), Sense::CLICK);
                ui.tooltip(&r, "Open the image larger. Right-click to copy it");
                // (Right-clicked: Copy Image and Open Larger, as a browser's picture has its menu)
                let chosen = ui.context_menu(&r, |ui| {
                    if ui.menu_item("Copy Image").clicked() {
                        Some(true)
                    } else if ui.menu_item("Open Larger").clicked() {
                        Some(false)
                    } else {
                        None
                    }
                });
                let note = image_note(uri);
                match chosen.flatten() {
                    Some(true) => self.copy_image(uri, &note),
                    Some(false) => self.open_large(uri, alt),
                    None if r.clicked() => self.open_large(uri, alt),
                    None => {}
                }
                self.note_ui(ui, &note);
            }
            Some(Image::Failed) => {}
            _ => {
                ui.weak("Loading image…");
            }
        }
    }

    /// Opens the picture at `uri` larger, in a dialog.
    fn open_large(&mut self, uri: &str, alt: &str) {
        self.large = Some((uri.to_string(), alt.to_string()));
        self.notes.remove("large-image");
    }

    fn table_ui(&mut self, ui: &mut Ui, node: &Value, path: &str, ctx: Ctx, runs: &mut Vec<Run>) {
        let columns = node["columns"].as_array().map(Vec::as_slice).unwrap_or_default();
        let rows = node["rows"].as_array().map(Vec::as_slice).unwrap_or_default();
        if columns.is_empty() {
            return;
        }
        let theme_now = ui.theme().clone();
        // The web table's cell padding (0.4em 0.6em)
        let pad = vec2((theme_now.text_size * 0.6).round(), (theme_now.text_size * 0.4).round());
        let angled = node["angled"].as_bool().unwrap_or(false);
        // Each column as wide as its widest title or value (`node_width`: rounded up with room to spare, as a cell
        // a hair narrower than its text wrapped it, in some frames and not others as the table moved by fractions of
        // a point), and at most 360 points
        let widths: Vec<f32> = columns
            .iter()
            .enumerate()
            .map(|(i, c)| {
                // (Angled titles lean over their columns, so a column is only as wide as its values)
                let mut w = if angled { 0.0 } else { ui.layout_text(&format!("{} ▲", title_of(c)), theme_now.text_size, None).size.x.ceil() + 1.6 };
                for row in rows {
                    w = w.max(node_width(ui, &row["cells"][i]));
                }
                (w + pad.x * 2.0).min(360.0)
            })
            .collect();
        // Across the width it has, as the web page's table (width: 100%), the room left shared by the columns in
        // proportion; wider than the room, it scrolls sideways, its columns keeping their widths
        let room = ui.available_width();
        let width: f32 = widths.iter().sum();
        if width > room {
            ui.side_scroll_area(("plugin-table", path), width, |ui| self.table_body(ui, node, path, ctx, runs, &widths, angled, pad));
        } else {
            let grow = if width > 0.0 && room.is_finite() { room / width } else { 1.0 };
            let wide: Vec<f32> = widths.iter().map(|w| (w * grow).floor()).collect();
            self.table_body(ui, node, path, ctx, runs, &wide, angled, pad);
        }
        self.note_ui(ui, path);
    }

    /// A table's header and rows, its columns `widths` wide, each cell `pad` inside its edges.
    #[allow(clippy::too_many_arguments)]
    fn table_body(&mut self, ui: &mut Ui, node: &Value, path: &str, ctx: Ctx, runs: &mut Vec<Run>, widths: &[f32], angled: bool, pad: fabric_ui::Vec2) {
        let columns = node["columns"].as_array().map(Vec::as_slice).unwrap_or_default();
        let rows = node["rows"].as_array().map(Vec::as_slice).unwrap_or_default();
        let theme_now = ui.theme().clone();
        let start = ui.cursor();
        let width: f32 = widths.iter().sum();
        // Each cell's bottom border, as the web table's (`currentColor` 15%)
        let rule = theme_now.text.alpha(0.15);
        // Header: the titles in bold, as a `th`; a sortable one underlined while hovered, a button to a screen reader
        let titles: Vec<String> = columns
            .iter()
            .map(|c| {
                format!("{}{}", title_of(c), match c["sort"].as_str() {
                    Some("asc") => " ▲",
                    Some("desc") => " ▼",
                    _ => "",
                })
            })
            .collect();
        let lean = std::f32::consts::FRAC_PI_4;
        let line = ui.layout_text("Ag", theme_now.text_size, None).size.y;
        let header_h = if angled {
            // As tall as the longest title leaned at 45 degrees
            let longest = titles.iter().map(|t| ui.layout_text(t, theme_now.text_size, None).size.x).fold(0.0, f32::max);
            (longest + theme_now.text_size) * lean.sin() + 8.0
        } else {
            line + pad.y * 2.0
        };
        let header = Rect::from_min_size(start, vec2(width, header_h));
        ui.allocate(vec2(width, header_h));
        let mut x = start.x;
        for (i, c) in columns.iter().enumerate() {
            let rect = Rect::from_min_size(vec2(x, start.y), vec2(widths[i], header_h));
            let title = &titles[i];
            let sortable = c["action"].is_object();
            let hit = ui.interact(rect, ui.make_id(("plugin-title", path, i)), if sortable { Sense::CLICK } else { Sense::HOVER });
            let ink = theme_now.strong_text;
            let g = ui.layout_text(title, theme_now.text_size, None);
            if angled {
                // Leaned up and to the right from the foot of its column, clicked anywhere over it
                let foot = vec2(rect.min.x + widths[i] / 2.0 - g.size.y * 0.35, rect.max.y - 4.0 - g.size.y * lean.cos());
                ui.paint_galley_turned(foot, &g, ink, -lean);
                ui.paint_galley_turned(foot + vec2(0.6, 0.0), &g, ink, -lean);
            } else {
                let room = (widths[i] - pad.x * 2.0).max(0.0);
                let (g, cut) = if g.size.x > room + 0.5 { ui.layout_text_fitted(title, theme_now.text_size, room) } else { (g, false) };
                let at = vec2(rect.min.x + pad.x, rect.min.y + pad.y);
                ui.paint_galley(at, &g, ink);
                ui.paint_galley(at + vec2(0.6, 0.0), &g, ink);
                if sortable && hit.hovered {
                    ui.paint_rect(Rect::from_min_size(vec2(at.x, at.y + g.size.y - 1.0), vec2(g.size.x + 0.6, 1.0)), ink, 0.0);
                }
                if cut {
                    ui.tooltip(&hit, title);
                }
            }
            if sortable && hit.hovered {
                ui.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
            }
            ui.access(&hit, if sortable { fabric_ui::Role::Button } else { fabric_ui::Role::Label }, title);
            if sortable && hit.clicked() {
                runs.push(Run { action: c["action"].clone(), form: None, ctx, trigger: path.to_string() });
            }
            x += widths[i];
        }
        ui.paint_rect(Rect::from_min_size(vec2(header.min.x, header.max.y - 1.0), vec2(width, 1.0)), rule, 0.0);
        // The page beside shows a row: the one whose action (or first link's) has its every param
        let shown_params: Vec<(String, Value)> = self.side.as_ref().map(|s| s.params.iter().map(|(k, v)| (k.clone(), v.clone())).collect()).unwrap_or_default();
        let (active, _) = crate::widgets::active(ui);
        for (r, row) in rows.iter().enumerate() {
            let at = format!("{path}/r{r}");
            let top = ui.cursor().y;
            let h = self.row_heights.get(&at).copied().unwrap_or(line + pad.y * 2.0);
            let rect = Rect::from_min_size(vec2(start.x, top), vec2(width, h));
            let clickable = row["action"].is_object();
            let id = ui.make_id(("plugin-row", &at));
            // (The row takes a click after its cells, so a cell's own control, such as a select's pill or a link,
            // takes a press on it first; its shading reads the pointer, as it's painted under the cells)
            let over = clickable && ui.pointer().is_some_and(|p| rect.contains(p));
            let opens = if row["action"].is_object() { row["action"]["params"].clone() } else { row["cells"].as_array().into_iter().flatten().find(|c| c["type"] == "link").map(|c| c["action"]["params"].clone()).unwrap_or(Value::Null) };
            let current = !shown_params.is_empty() && shown_params.iter().all(|(k, v)| value_text(&opens[k]) == value_text(v));
            // As the web table's rows: every second one striped, a themed one tinted over its stripe, the one shown
            // beside in the active colour with a bar down its left, a clickable one shaded while hovered
            if r % 2 == 1 {
                ui.paint_rect(rect, theme_now.text.alpha(0.05), 0.0);
            }
            if let Some(t) = theme(&row["theme"]).and_then(|t| crate::widgets::color(ui, t)) {
                ui.paint_rect(rect, t.alpha(0.22), 0.0);
            }
            if current {
                ui.paint_rect(rect, active.alpha(0.22), 0.0);
                ui.paint_rect(Rect::from_min_size(rect.min, vec2(4.0, rect.height())), active, 0.0);
            } else if over {
                ui.paint_rect(rect, theme_now.text.alpha(0.08), 0.0);
            }
            let before = runs.len();
            let mut x = start.x;
            let mut tallest: f32 = line;
            self.in_cell = true;
            for (i, cell) in row["cells"].as_array().into_iter().flatten().enumerate().take(widths.len()) {
                let rect = Rect::from_min_max(vec2(x + pad.x, top + pad.y), vec2(x + widths[i] - pad.x, top + 1e5));
                let mut c = ui.child_ui(rect, fabric_ui::Direction::Vertical);
                self.node_ui(&mut c, cell, &format!("{at}/{i}"), ctx, None, runs);
                tallest = tallest.max(c.used_rect().height());
                drop(c);
                x += widths[i];
            }
            self.in_cell = false;
            let measured = tallest + pad.y * 2.0;
            if (measured - h).abs() > 0.5 {
                self.row_heights.insert(at.clone(), measured);
                (self.wake)();
            }
            ui.paint_rect(Rect::from_min_size(vec2(start.x, top + measured - 1.0), vec2(width, 1.0)), rule, 0.0);
            ui.allocate(vec2(width, measured));
            let hit = if clickable { Some(ui.interact(Rect::from_min_size(rect.min, vec2(width, measured)), id, Sense::CLICK)) } else { None };
            if hit.as_ref().is_some_and(|h| h.hovered) {
                ui.set_cursor_icon(fabric_ui::CursorIcon::PointingHand);
            }
            if let Some(hit) = hit
                && hit.clicked()
                && runs.len() == before
            {
                runs.push(Run { action: row["action"].clone(), form: None, ctx, trigger: path.to_string() });
            }
        }
    }

    /// One field of a form, its value kept in the form's state; its id when it's a field typed in that has focus.
    fn field_ui(&mut self, ui: &mut Ui, field: &Value, form: &str, ctx: Ctx) -> Option<fabric_ui::Id> {
        let name = field["name"].as_str().unwrap_or_default().to_string();
        let label = field["label"].as_str().unwrap_or_default();
        let help = field["help"].as_str().unwrap_or_default();
        let placeholder = field["placeholder"].as_str().unwrap_or(label);
        let kind = field["kind"].as_str().unwrap_or("text");
        let state = self.forms.entry(form.to_string()).or_default();
        if !state.drawn.contains_key(&name) {
            let start = match kind {
                "checkbox" => json!(field["value"] == true || field["value"] == "true"),
                "multiselect" => json!(field["value"].as_array().cloned().unwrap_or_default().iter().map(value_text).collect::<Vec<_>>()),
                "select" => {
                    let v = value_text(&field["value"]);
                    json!(if v.is_empty() { field["options"][0]["value"].as_str().map(String::from).unwrap_or_else(|| value_text(&field["options"][0]["value"])) } else { v })
                }
                "hidden" => field["value"].clone(),
                _ => json!(value_text(&field["value"])),
            };
            state.drawn.insert(name.clone(), start.clone());
            state.values.insert(name.clone(), start);
            if field["suggest"].is_object() {
                state.drawn.insert(format!("{name}.suggest"), field["suggest"].clone());
            }
        }
        let value = state.values.entry(name.clone()).or_insert(Value::Null);
        let mut focused = None;
        match kind {
            "hidden" => {}
            "checkbox" => {
                let mut on = value.as_bool().unwrap_or(false);
                let r = ui.checkbox(&mut on, label);
                if r.changed() {
                    *value = json!(on);
                }
                if !help.is_empty() {
                    ui.tooltip(&r, help);
                }
            }
            "multiselect" => {
                ui.label(label);
                let mut chosen: Vec<String> = value.as_array().into_iter().flatten().map(value_text).collect();
                for option in field["options"].as_array().into_iter().flatten() {
                    let v = value_text(&option["value"]);
                    let mut on = chosen.contains(&v);
                    if ui.checkbox(&mut on, option["label"].as_str().unwrap_or_default()).changed() {
                        chosen.retain(|c| *c != v);
                        if on {
                            chosen.push(v);
                        }
                    }
                }
                *value = json!(chosen);
            }
            "select" => {
                let options: Vec<(String, String)> = field["options"].as_array().into_iter().flatten().map(|o| (value_text(&o["value"]), o["label"].as_str().unwrap_or_default().to_string())).collect();
                let labels: Vec<&str> = options.iter().map(|o| o.1.as_str()).collect();
                let mut at = options.iter().position(|o| Some(o.0.as_str()) == value.as_str()).unwrap_or(0);
                let r = crate::widgets::select(ui, label, &mut at, &labels);
                if r.changed() && let Some(o) = options.get(at) {
                    *value = json!(o.0);
                }
                if !help.is_empty() {
                    ui.tooltip(&r, help);
                }
            }
            _ => {
                let mut text = value.as_str().map(String::from).unwrap_or_else(|| value_text(value));
                // A one-line field as `webui-input-text`: its label before it, the input across the rest of the row
                let r = match kind {
                    "textarea" => {
                        if !label.is_empty() {
                            ui.label(label);
                        }
                        ui.text_edit_multiline(&mut text, placeholder, 4)
                    }
                    _ if label.is_empty() => {
                        if kind == "password" { ui.secret_edit(&mut text, placeholder) } else { ui.text_edit(&mut text, placeholder) }
                    }
                    _ => crate::widgets::text_field(ui, label, &mut text, placeholder, kind == "password"),
                };
                let changed = r.changed();
                // (A field of more than one line isn't one Enter sends from: it adds a line there)
                focused = (r.has_focus && kind != "textarea").then_some(r.id);
                *value = json!(text);
                if !help.is_empty() {
                    ui.small(help);
                }
                if changed && field["suggest"].is_object() {
                    match mention_query(&text) {
                        Some((_, query)) => self.mention_due = Some((Instant::now(), form.to_string(), name.clone(), query, r.rect)),
                        None => {
                            self.mention_due = None;
                            if self.menu.as_ref().is_some_and(|m| m.owner == format!("{form}/{name}")) {
                                self.menu = None;
                            }
                        }
                    }
                }
                let _ = ctx;
            }
        }
        focused
    }

    /// What a form sends: its fields' values, and each mention field's mentions still written in it.
    fn form_values(&self, form: &str) -> Map<String, Value> {
        let Some(state) = self.forms.get(form) else { return Map::new() };
        let mut values: Map<String, Value> = state.values.iter().filter(|(k, _)| !k.ends_with(".suggest")).map(|(k, v)| (k.clone(), v.clone())).collect();
        for (field, picked) in &state.mentions {
            let text = values.get(field).and_then(Value::as_str).unwrap_or_default().to_string();
            let used: Map<String, Value> = picked.iter().filter(|(written, _)| text.contains(written.as_str())).map(|(k, v)| (k.clone(), v.clone())).collect();
            values.insert(format!("{field}.mentions"), Value::Object(used));
        }
        for (key, v) in &state.drawn {
            if key.ends_with(".suggest") && !state.mentions.contains_key(key.trim_end_matches(".suggest")) {
                values.insert(format!("{}.mentions", key.trim_end_matches(".suggest")), json!({}));
            }
            let _ = v;
        }
        values
    }

    /// Sets of choices as framed boxes, wrapping: at least 14em wide, the boxes in a row sharing its width.
    fn choice_boxes_ui(&mut self, ui: &mut Ui, fields: &[Value], form: &str, ctx: Ctx) {
        let theme = ui.theme().clone();
        let (gap, pad) = (theme.item_spacing.x.max(8.0), 8.0);
        let least = theme.text_size * 14.0;
        let width = ui.available_width();
        let per_row = (((width + gap) / (least + gap)).floor() as usize).max(1);
        let start = ui.cursor();
        let mut y = start.y;
        for row in fields.chunks(per_row) {
            let each = (width - gap * (row.len() as f32 - 1.0)) / row.len() as f32;
            let mut bottom = y;
            for (i, field) in row.iter().enumerate() {
                let min = fabric_ui::vec2(start.x + i as f32 * (each + gap), y);
                let inner = fabric_ui::Rect::from_min_size(min + fabric_ui::vec2(pad, pad), fabric_ui::vec2((each - pad * 2.0).max(0.0), 100_000.0));
                let mut boxed = ui.child_ui(inner, fabric_ui::Direction::Vertical);
                self.field_ui(&mut boxed, field, form, ctx);
                let used = boxed.used_rect().max.y.max(inner.min.y);
                let frame = fabric_ui::Rect::from_min_max(min, fabric_ui::vec2(min.x + each, used + pad));
                ui.paint_stroke(frame, theme.text.alpha(0.2), theme.radius * 2.0, 1.0);
                bottom = bottom.max(frame.max.y);
            }
            y = bottom + gap;
        }
        ui.reserve(fabric_ui::Rect::from_min_max(start, fabric_ui::vec2(start.x + width, (y - gap).max(start.y))));
    }

    fn form_ui(&mut self, ui: &mut Ui, node: &Value, path: &str, ctx: Ctx, runs: &mut Vec<Run>) {
        let fields = node["fields"].as_array().map(Vec::as_slice).unwrap_or_default();
        let shown: Vec<&Value> = fields.iter().filter(|f| f["kind"] != "hidden").collect();
        let extra = node["buttons"].as_array().is_some_and(|b| !b.is_empty()) || node["children"].as_array().is_some_and(|c| !c.is_empty());
        let inline = node["inline"].as_bool().unwrap_or(false) || (!extra && shown.len() <= 1 && !shown.iter().any(|f| matches!(f["kind"].as_str(), Some("textarea" | "multiselect" | "checkbox")) || f["suggest"].is_object()));
        let mut submit_clicked = false;
        let mut cancel_clicked = false;
        let changed = {
            let state = self.forms.get(path);
            state.is_some_and(|s| s.values.iter().any(|(k, v)| !k.ends_with(".suggest") && s.drawn.get(k).is_some_and(|d| d != v)))
        };
        let submit = if changed && node["changed"].is_object() { node["changed"].clone() } else { node["submit"].clone() };
        let label = submit["label"].as_str().unwrap_or("Submit").to_string();
        let busy = self.busy.as_deref() == Some(path);
        // Enter in an inline form's one-line field sends the form, as the web form's submit does: taken before the
        // field (which would take it to end its edit), and only while that field has focus, so only the form typed in
        // is sent (it sent the first inline form on the page wherever Enter was pressed, and never from its field)
        let typed_here = self.typed_in.as_ref().is_some_and(|(form, id)| form == path && ui.ctx().has_focus(*id));
        let entered = inline && typed_here && ui.consume_plain_key(fabric_ui::Key::Enter);
        if inline {
            // One line, as the web page's inline form: the field (its label, then the input across the width left)
            // and then its buttons, the submit last, at the right; the buttons under the field, still at the right,
            // where the line has too little room for the field
            let t = ui.theme().clone();
            let sp = t.item_spacing.x;
            let buttons = node["buttons"].as_array().map(Vec::as_slice).unwrap_or_default();
            let submit_text = if busy { String::from("Loading Content") } else { label.clone() };
            let cancel_text = node["cancel"]["label"].as_str().unwrap_or("Cancel").to_string();
            let submit_action = match submit["icon"].as_str() {
                Some(icon) => crate::widgets::Action::icon(&submit_text, icon, "primary"),
                None => crate::widgets::Action::new(&submit_text, "primary"),
            };
            let mut parts: Vec<f32> = buttons.iter().map(|b| node_width(ui, b)).collect();
            if node["cancel"].is_object() {
                parts.push(crate::widgets::Action::new(&cancel_text, "secondary").width(ui).ceil());
            }
            parts.push(submit_action.width(ui).ceil());
            let right_w = parts.iter().sum::<f32>() + sp * parts.len().saturating_sub(1) as f32;
            let width = ui.available_width();
            let fields_w = width - right_w - GAP;
            let one_line = fields_w >= t.text_size * 12.0;
            let start = ui.cursor();
            let fields_bottom = {
                let mut c = ui.child_ui(Rect::from_min_size(start, vec2(if one_line { fields_w } else { width }, 1e5)), fabric_ui::Direction::Vertical);
                let mut focused = None;
                for field in fields {
                    focused = self.field_ui(&mut c, field, path, ctx).or(focused);
                }
                match focused {
                    Some(id) => self.typed_in = Some((path.to_string(), id)),
                    None if self.typed_in.as_ref().is_some_and(|(form, _)| form == path) => self.typed_in = None,
                    None => {}
                }
                c.used_rect().max.y.max(start.y)
            };
            let h = crate::widgets::button_height(ui);
            let at = if one_line { vec2(start.x + width - right_w, start.y + ((fields_bottom - start.y) - h).max(0.0) / 2.0) } else { vec2(start.x + (width - right_w).max(0.0), fields_bottom + GAP) };
            let bottom = {
                let mut c = ui.child_ui(Rect::from_min_size(at, vec2(right_w.min(width), 1e5)), fabric_ui::Direction::Horizontal { wrap: true });
                for (i, button) in buttons.iter().enumerate() {
                    self.node_ui(&mut c, button, &format!("{path}/b{i}"), ctx, Some(path), runs);
                }
                if node["cancel"].is_object() && crate::widgets::button(&mut c, &cancel_text, "secondary").clicked() {
                    cancel_clicked = true;
                }
                let running = self.running;
                let r = c.add_enabled(!running, |ui| match submit["icon"].as_str() {
                    Some(icon) => crate::widgets::icon_button(ui, icon, &submit_text, "primary"),
                    None => crate::widgets::button(ui, &submit_text, "primary"),
                });
                submit_clicked |= r.clicked();
                c.used_rect().max.y.max(fields_bottom)
            };
            ui.allocate(vec2(width, (bottom - start.y).max(0.0)));
        } else {
            // The form's cancel and its buttons, then its submit, last: in the form's own footer, the cancel at its left
            // edge and the submit at its right (Erik's standard)
            for field in fields {
                self.field_ui(ui, field, path, ctx);
            }
            let submit_text = if busy { String::from("Loading Content") } else { label.clone() };
            let submit_action = match submit["icon"].as_str() {
                Some(icon) => crate::widgets::Action::icon(&submit_text, icon, "primary"),
                None => crate::widgets::Action::new(&submit_text, "primary"),
            }
            .enabled(!self.running);
            let this = &mut *self;
            let left = |ui: &mut Ui| {
                let mut cancelled = false;
                if let Some(cancel) = node["cancel"].as_object() {
                    cancelled = crate::widgets::button(ui, cancel.get("label").and_then(Value::as_str).unwrap_or("Cancel"), "secondary").clicked();
                }
                for (i, button) in node["buttons"].as_array().into_iter().flatten().enumerate() {
                    this.node_ui(ui, button, &format!("{path}/b{i}"), ctx, Some(path), runs);
                }
                cancelled
            };
            let (cancelled, r) = crate::widgets::action_row(ui, left, &[submit_action]);
            cancel_clicked |= cancelled;
            submit_clicked |= r[0].clicked();
        }
        self.note_ui(ui, path);
        self.children_ui(ui, &node["children"], &format!("{path}/c"), ctx, Some(path), runs);
        let entered = entered && self.forms.contains_key(path);
        if submit_clicked || entered {
            let values = self.form_values(path);
            let all = fields.iter().cloned().chain(collect_fields(&node["children"]));
            let missing = all.into_iter().find(|f| f["required"].as_bool().unwrap_or(false) && f["kind"] != "checkbox" && value_text(values.get(f["name"].as_str().unwrap_or_default()).unwrap_or(&Value::Null)).trim().is_empty());
            if let Some(missing) = missing {
                let name = missing["label"].as_str().filter(|l| !l.is_empty()).or(missing["name"].as_str()).unwrap_or_default();
                self.notes.insert(path.to_string(), (format!("{name} is required."), "warning"));
            } else {
                runs.push(Run { action: submit, form: Some(values), ctx, trigger: path.to_string() });
            }
        }
        if cancel_clicked {
            runs.push(Run { action: node["cancel"].clone(), form: None, ctx, trigger: path.to_string() });
        }
    }

    /// Items put in order by dragging their handles, or with Alt+Up and Alt+Down on a focused one, as the web
    /// page's `webui-reorder`. Once the order settles (quick moves sent as one) its action runs with the ids as
    /// `order`, and the item moved keeps focus when the plugin draws the list again.
    fn reorder_ui(&mut self, ui: &mut Ui, node: &Value, path: &str, ctx: Ctx, runs: &mut Vec<Run>) {
        let _ = runs;
        let items = node["items"].as_array().map(Vec::as_slice).unwrap_or_default();
        let given: Vec<String> = items.iter().map(|i| value_text(&i["id"])).collect();
        // The order as moved here, until the plugin draws the list again
        let mut order = self.reorders.get(path).filter(|o| { let mut a = (*o).clone(); let mut b = given.clone(); a.sort(); b.sort(); a == b }).cloned().unwrap_or_else(|| given.clone());
        let mut moved: Option<(usize, usize)> = None;
        let theme_now = ui.theme().clone();
        // (The keys that move an item, as bound now)
        let keys = match (ui.ctx().keymap.label("list.moveUp"), ui.ctx().keymap.label("list.moveDown")) {
            (Some(up), Some(down)) => format!(", or press {up} or {down},"),
            _ => String::new(),
        };
        for (pos, id) in order.iter().enumerate() {
            let Some(item) = items.iter().find(|i| value_text(&i["id"]) == *id) else { continue };
            let label = item["children"].as_array().into_iter().flatten().find(|c| c["type"] == "text").and_then(|c| c["text"].as_str()).map(String::from).unwrap_or_else(|| id.clone());
            let row_start = ui.cursor();
            let width = ui.available_width();
            ui.horizontal_wrapped(|ui| {
                let side = theme_now.row_height;
                let rect = ui.allocate(vec2(side * 0.8, side));
                let hid = ui.make_id(("plugin-reorder", path, id.as_str()));
                let r = ui.interact(rect, hid, Sense::CLICK);
                let g = ui.layout_text("⠿", theme_now.text_size * 1.2, None);
                let ink = if r.hovered || r.has_focus { theme_now.accent } else { theme_now.text };
                ui.paint_galley(vec2(rect.center().x - g.size.x / 2.0, rect.center().y - g.size.y / 2.0), &g, ink);
                ui.access(&r, fabric_ui::Role::Button, &format!("{label}. Drag{keys} to move it."));
                ui.tooltip(&r, &format!("Drag{keys} to move"));
                if self.refocus.as_deref() == Some(id.as_str()) {
                    self.refocus = None;
                    ui.ctx().request_focus(hid);
                }
                ui.drag_source(&r, Reordering(path.to_string(), pos));
                if r.has_focus {
                    if pos > 0 && ui.action("list.moveUp") {
                        moved = Some((pos, pos - 1));
                    } else if pos + 1 < order.len() && ui.action("list.moveDown") {
                        moved = Some((pos, pos + 1));
                    }
                }
                self.children_ui(ui, &item["children"], &format!("{path}/{id}"), ctx, None, runs);
            });
            let row = Rect::from_min_max(row_start, vec2(row_start.x + width, ui.cursor().y));
            // (Where it was when the drag began: a list drawn again by the plugin meanwhile can have fewer items)
            if let Some(Reordering(list, from)) = ui.drop_target::<Reordering>(row)
                && list == path
                && from != pos
                && from < order.len()
            {
                moved = Some((from, pos));
            }
        }
        if let Some((from, to)) = moved {
            let id = order.remove(from);
            order.insert(to, id.clone());
            self.refocus = Some(id);
            self.reorders.insert(path.to_string(), order.clone());
            self.reorder_due = Some((Instant::now(), path.to_string(), node["action"].clone(), ctx, given));
        }
        self.note_ui(ui, path);
    }

    /// Sends a list's new order once moves have paused (400 ms), and not while another action runs.
    fn send_reorder(&mut self, ui: &mut Ui, runs: &mut Vec<Run>) {
        let Some((at, path, action, ctx, drawn)) = self.reorder_due.clone() else { return };
        let wait = Duration::from_millis(400);
        if at.elapsed() < wait || self.running {
            // (A frame asked for then, not a waker spawned each frame; an action's answer wakes the window itself)
            let left = wait.saturating_sub(at.elapsed()).max(Duration::from_millis(20));
            ui.ctx().request_repaint_after(left.as_secs_f64());
            return;
        }
        self.reorder_due = None;
        let order = self.reorders.get(&path).cloned().unwrap_or_default();
        if order == drawn {
            return;
        }
        let mut form = Map::new();
        form.insert(String::from("order"), json!(order));
        runs.push(Run { action, form: Some(form), ctx, trigger: path });
    }
}

/// A Reorder list's item being dragged: the list's path, and where the item is in it.
struct Reordering(String, usize);

/// A value as the text a field or param holds.
fn value_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        other => other.to_string(),
    }
}

/// The note a picture's copy says under it, by its address (a picture's address is its data, so by a hash of it).
fn image_note(uri: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    uri.hash(&mut h);
    format!("image-{:x}", h.finish())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ctrl+A in a field's markdown, raw or rendered, selects its text and nothing round it (2026-12-28: it did nothing
    /// in a Jira description).
    #[test]
    fn ctrl_a_selects_a_markdown_fields_text() {
        use fabric_ui::{Key, Modifiers, Role};
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let node = json!({ "type": "stack", "children": [{ "type": "text", "text": "Before it" }, { "type": "markdown", "toggle": true, "text": "First words\n\nLast words" }, { "type": "text", "text": "After it" }] });
        let mut page = PluginPage::card(app, Arc::new(|| {}), "jira", node);
        let mut h = fabric_ui::Harness::new(move |ui| {
            page.card_ui(ui);
        });
        h.set_size(vec2(600.0, 400.0)).steps(2);
        let click = |h: &mut fabric_ui::Harness<'_>, label: &str| {
            let node = h.tree().nodes().iter().find(|n| n.label == label).unwrap_or_else(|| panic!("no {label:?}: {}", h.tree().dump())).rect;
            h.click_at(vec2(node.min.x + 3.0, node.min.y + 5.0));
            h.shortcut(Modifiers::COMMAND, Key::A).shortcut(Modifiers::COMMAND, Key::C);
            h.take_copied()
        };
        assert_eq!(click(&mut h, "First words").as_deref(), Some("First words\nLast words"));
        // Raw, it's a box that's only read
        h.click(Role::Link, "Show raw").steps(2);
        assert!(h.get(Role::MultilineTextInput, "Markdown").read_only);
        assert_eq!(click(&mut h, "Markdown").as_deref(), Some("First words\n\nLast words"));
    }

    /// A page's images stayed loaded after the plugin drew the page without them, each new one adding a texture
    /// that was never freed.
    #[test]
    fn images_gone_from_a_redrawn_page_are_let_go_of() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::new(app, Arc::new(|| {}))));
        let (kept, gone) = (String::from("data:image/png;base64,AAAA"), String::from("data:image/png;base64,BBBB"));
        let drawn = page.clone();
        let (a, b) = (kept.clone(), gone.clone());
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let mut p = drawn.borrow_mut();
            if p.images.is_empty() {
                for uri in [&a, &b] {
                    let texture = ui.ctx().load_image(1, 1, vec![0; 4]).unwrap();
                    p.images.insert(uri.clone(), Image::Shown { texture, width: 1.0, height: 1.0 });
                }
            }
            let _ = p.card_ui(ui);
        });
        harness.step();
        page.borrow_mut().draw(json!({ "type": "markdown", "text": "![a](a)", "images": { "a": kept } }), None);
        assert!(page.borrow().images.contains_key(&kept));
        assert!(!page.borrow().images.contains_key(&gone), "the image the page no longer has");
        assert_eq!(page.borrow().unused_textures.len(), 1);
        harness.step();
        assert!(page.borrow().unused_textures.is_empty(), "its texture freed");
    }

    /// A picture in a nested list item leaves no list number behind to read as code, and the text after it keeps its
    /// list without its indent (2026-12-18: each Jira screenshot had a `1.` code block under it).
    #[test]
    fn pictures_in_a_nested_list_leave_no_code_blocks() {
        let text = "1. Screenshots:\n   1. From search\n      1. ![one](media-0)\n   2. From my team\n      1. ![two](media-1)\n      2. ![three](media-2) after\n";
        let pieces = image_pieces(text);
        let image = |alt: &str, key: &str| Piece::Image(alt.to_string(), key.to_string());
        assert_eq!(
            pieces,
            vec![
                Piece::Text(String::from("1. Screenshots:\n   1. From search\n")),
                image("one", "media-0"),
                Piece::Text(String::from("2. From my team\n")),
                image("two", "media-1"),
                image("three", "media-2"),
                Piece::Text(String::from("2.  after\n")),
            ]
        );
    }

    /// A link in a plugin's markdown that can't be opened says why below its text (2026-12-09: the failure was dropped,
    /// so the click did nothing and said nothing); one that opens goes to the browser.
    #[test]
    fn a_markdown_link_that_cant_be_opened_says_why() {
        use fabric_ui::Role;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let played = taskproxy::os::play(&app);
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::card(app, Arc::new(|| {}), "jira", json!({ "type": "markdown", "text": "See [Broken](https://) or [Docs](https://example.com/docs)." }))));
        let drawn = page.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let _ = drawn.borrow_mut().card_ui(ui);
        });
        harness.set_size(vec2(800.0, 400.0)).step();
        harness.click(Role::Link, "Docs");
        crate::ui::settle(&mut harness);
        assert_eq!(played.opened(), vec![String::from("https://example.com/docs")]);
        assert!(page.borrow().notes.is_empty(), "nothing to say");
        harness.click(Role::Link, "Broken");
        crate::ui::settle(&mut harness);
        let said = page.borrow().notes.get("p").cloned().expect("why it wasn't opened");
        assert_eq!(said.1, "danger");
        harness.get_label(&said.0);
    }

    /// A picture's data URI is checked once, when it's first seen, not every frame, and one that isn't a picture's is
    /// left out (2026-12-09: every frame ran the pattern over each picture's data).
    #[test]
    fn a_pictures_data_is_checked_once_not_every_frame() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let images = json!({ "a": "data:image/png;base64,AAAA", "b": "data:text/html;base64,AAAA" });
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::card(app, Arc::new(|| {}), "jira", json!({ "type": "markdown", "text": "![Shown](a)\n![Left out](b)", "images": images }))));
        let drawn = page.clone();
        let before = URIS_CHECKED.with(|n| n.get());
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let _ = drawn.borrow_mut().card_ui(ui);
        });
        harness.set_size(vec2(800.0, 400.0)).steps(4);
        assert_eq!(URIS_CHECKED.with(|n| n.get()) - before, 2, "each once");
        assert!(matches!(page.borrow().images.get("data:text/html;base64,AAAA"), Some(Image::Failed)), "not a picture's: left out");
    }

    /// A plugin's picture has a right-click menu, as a browser's has: Copy Image copies it (what that said under it)
    /// and Open Larger opens it in a dialog, whose picture has Copy Image too, and whose Close closes it.
    #[test]
    fn a_pictures_menu_copies_it_and_opens_it_larger() {
        use fabric_ui::Role;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let uri = String::from("data:image/png;base64,AAAA");
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::card(app, Arc::new(|| {}), "jira", json!({ "type": "markdown", "text": "![Screen](a)", "images": { "a": uri } }))));
        let drawn = page.clone();
        let shown = uri.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let mut p = drawn.borrow_mut();
            if !matches!(p.images.get(&shown), Some(Image::Shown { .. })) {
                let texture = ui.ctx().load_image(1, 1, vec![0; 4]).unwrap();
                p.images.insert(shown.clone(), Image::Shown { texture, width: 1.0, height: 1.0 });
            }
            let _ = p.card_ui(ui);
        });
        harness.set_size(vec2(1000.0, 700.0)).steps(2);
        let picture = harness.get(Role::Image, "Screen").rect;
        harness.right_click_at(picture.center()).steps(2);
        harness.click(Role::MenuItem, "Copy Image").steps(2);
        let until = Instant::now() + Duration::from_secs(60);
        while !page.borrow().notes.contains_key(&image_note(&uri)) {
            assert!(Instant::now() < until, "copying said nothing: {}", harness.tree().dump());
            std::thread::yield_now();
            harness.step();
        }
        harness.right_click_at(picture.center()).steps(2);
        harness.click(Role::MenuItem, "Open Larger").steps(2);
        assert!(page.borrow().large.is_some(), "opened larger");
        harness.pass_time(1.0).steps(2);
        let large = harness.all(Role::Image).into_iter().map(|i| i.rect).max_by(|a, b| a.width().total_cmp(&b.width())).expect("the larger picture");
        harness.right_click_at(large.center()).steps(2);
        assert!(harness.query(Role::MenuItem, "Copy Image").is_some(), "its own menu: {}", harness.tree().dump());
        harness.press(fabric_ui::Key::Escape).steps(2);
        // (The dialog's Close button, among its close buttons drawn as icons)
        let close = harness.all(Role::Button).into_iter().filter(|b| b.label == "Close").map(|b| b.rect).max_by(|a, b| a.width().total_cmp(&b.width())).expect("Close");
        harness.click_at(close.center()).steps(2);
        assert!(page.borrow().large.is_none(), "Close closes it");
    }

    /// A card another screen lets go of (the Git Controller's cards, read again) is never drawn again to free its
    /// images: they were kept in the context for as long as the app ran.
    #[test]
    fn a_dropped_cards_images_are_freed() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let card = std::rc::Rc::new(std::cell::RefCell::new(Some(PluginPage::card(app, Arc::new(|| {}), "jira", json!({ "type": "text", "text": "Card" })))));
        let drawn = card.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            if let Some(p) = drawn.borrow_mut().as_mut() {
                if p.images.is_empty() {
                    let texture = ui.ctx().load_image(1, 1, vec![0; 4]).unwrap();
                    p.images.insert(String::from("data:image/png;base64,AAAA"), Image::Shown { texture, width: 1.0, height: 1.0 });
                }
                let _ = p.card_ui(ui);
            }
        });
        harness.step();
        assert_eq!(harness.output().images.len(), 1, "its image loaded");
        *card.borrow_mut() = None;
        harness.step();
        assert!(harness.output().images.is_empty(), "freed once the card was let go of");
    }

    /// Waiting to ask for a mention's names, or to send a list's new order, asks for a frame then: it spawned a
    /// waker every frame it waited (hundreds of timers at 240 Hz).
    #[test]
    fn waiting_to_ask_asks_for_a_frame_rather_than_a_waker_each_frame() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::card(app, wake.clone(), "jira", json!({ "type": "text", "text": "Card" }))));
        {
            let mut p = page.borrow_mut();
            // (Typed "later" than now, so however slow the frames, neither is due while this runs)
            let later = Instant::now() + Duration::from_secs(600);
            let anchor = Rect::from_min_size(vec2(0.0, 0.0), vec2(10.0, 10.0));
            p.mention_due = Some((later, String::from("f"), String::from("to"), String::from("al"), anchor));
            p.reorder_due = Some((later, String::from("p/0"), json!({}), Ctx::Page, Vec::new()));
        }
        let drawn = page.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let _ = drawn.borrow_mut().card_ui(ui);
        });
        for _ in 0..5 {
            let asked = harness.step().repaint_after;
            assert!(asked.is_some_and(|after| after <= 0.4), "a frame asked for when it's due");
        }
        assert_eq!(Arc::strong_count(&wake), 2, "no waker spawned: only the page's and this one");
        assert!(page.borrow().mention_due.is_some() && page.borrow().reorder_due.is_some(), "still waiting");
    }

    /// A plugin's page is drawn again once it synced the project, but never under a form being filled in.
    #[test]
    fn a_synced_plugins_page_is_drawn_again_unless_it_has_a_form() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let loads = |node: Value, plugin: &str| {
            let mut page = PluginPage::card(app.clone(), Arc::new(|| {}), "story", node);
            page.synced(plugin);
            page.load
        };
        let text = json!({ "type": "stack", "children": [{ "type": "text", "text": "In step" }] });
        assert_eq!(loads(text.clone(), "story"), 1);
        assert_eq!(loads(text, "jira"), 0, "another plugin's");
        assert_eq!(loads(json!({ "type": "stack", "children": [{ "type": "form", "fields": [] }] }), "story"), 0);
    }

    /// An item dragged in a Reorder list the plugin draws again with fewer items before it's dropped is let go of:
    /// the place it was dragged from was past the new list's end, and moving it panicked.
    #[test]
    fn an_item_dropped_after_its_list_shrank_is_let_go_of() {
        use fabric_ui::Role;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let item = |id: &str| json!({ "id": id, "children": [{ "type": "text", "text": id }] });
        let list = |ids: &[&str]| json!({ "type": "reorder", "items": ids.iter().map(|id| item(id)).collect::<Vec<_>>(), "action": { "id": "order" } });
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::card(app, Arc::new(|| {}), "jira", list(&["first", "second", "third"]))));
        let drawn = page.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let _ = drawn.borrow_mut().card_ui(ui);
        });
        harness.set_size(vec2(600.0, 400.0)).steps(2);
        let handle = |harness: &fabric_ui::Harness, name: &str| harness.all(Role::Button).into_iter().find(|b| b.label.starts_with(&format!("{name}."))).expect("its handle").rect.center();
        let (from, to) = (handle(&harness, "third"), handle(&harness, "first"));
        harness.drag_hold(from, to);
        page.borrow_mut().draw(list(&["first"]), None);
        harness.release_at(to).steps(2);
        assert!(page.borrow().reorder_due.is_none(), "nothing moved");
        harness.get_label("first");
    }

    /// Let go (a remote screen's shell closing), the plugins' nav stops listening for plugins changing.
    #[test]
    fn the_plugin_nav_let_go_stops_listening() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let nav = PluginNav::new(app.clone(), Arc::new(|| {}));
        let stale = nav.stale.clone();
        assert_eq!(Arc::strong_count(&stale), 3, "its own, its listener's and this one");
        drop(nav);
        assert_eq!(Arc::strong_count(&stale), 1, "only this one, the app still running");
        drop(app);
    }

    async fn open_project(app: &AppCtx, root: &std::path::Path, name: &str) {
        std::fs::create_dir_all(root).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        let args = taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": name, "path": path } })).unwrap();
        taskproxy::commands::from_window(app, "taskproxy", "get_project_data", args).await.unwrap();
    }

    /// What a plugin's page said and asked about stays with the project and the page it was in (2026-12-20: its notes
    /// showed in the next project, and on the next plugin page).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_plugin_pages_notes_stay_with_their_project_and_page() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        open_project(&app, &dir.path().join("first"), "First").await;
        let mut page = PluginPage::new(app.clone(), Arc::new(|| {}));
        page.forget_other_projects();
        page.notes.insert(String::from("sync"), (String::from("Synced."), "success"));
        page.forget_other_projects();
        assert_eq!(page.notes.len(), 1, "kept in its own project");
        open_project(&app, &dir.path().join("second"), "Second").await;
        page.forget_other_projects();
        assert!(page.notes.is_empty(), "let go in the next project");
        page.notes.insert(String::from("sync"), (String::from("Synced."), "success"));
        page.open("jira", "issues", Map::new());
        page.notes.insert(String::from("sync"), (String::from("Synced."), "success"));
        page.open("jira", "boards", Map::new());
        assert!(page.notes.is_empty(), "let go on another page");
    }

    /// A plugin's page is titled with the plugin's name, then the page's, as the web page handler titles it.
    #[test]
    fn a_plugin_page_is_titled_by_its_plugin_then_its_page() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let mut page = PluginPage::new(app, Arc::new(|| {}));
        page.plugin = String::from("jira");
        page.page = String::from("issues");
        page.info = Some(json!({ "manifest": { "name": "Jira", "pages": [{ "id": "issues", "name": "My Issues" }] } }));
        assert_eq!(page.title(), (String::from("Jira"), String::from("My Issues")));
    }

    #[test]
    fn a_plugin_pages_address_carries_its_params_and_reads_back() {
        let mut params = Map::new();
        params.insert(String::from("q"), json!("a b&c"));
        params.insert(String::from("n"), json!(3));
        params.insert(String::from("empty"), json!(""));
        let url = page_url("jira", "issues", &params);
        assert!(url.starts_with("/plugin/jira/issues?"));
        assert!(!url.contains("empty"));
        let (plugin, page, back) = parse_url(&url).unwrap();
        assert_eq!((plugin.as_str(), page.as_str()), ("jira", "issues"));
        assert_eq!(back["q"], json!("a b&c"));
        assert_eq!(back["n"], json!("3"));
        assert_eq!(parse_url("/files"), None);
        assert_eq!(page_url("my plugin", "a/b", &Map::new()), "/plugin/my%20plugin/a%2Fb");
        assert_eq!(parse_url("/plugin/my%20plugin/a%2Fb").unwrap().0, "my plugin");
    }

    /// A plugin list asked in one project, answering after another opened, put the first project's plugins in the
    /// other's nav.
    #[test]
    fn a_plugin_list_asked_in_another_project_is_not_shown() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let mut nav = PluginNav::new(app, Arc::new(|| {}));
        assert!(nav.links().is_empty());
        let link = taskproxy::shell_view::NavLink { name: String::from("Jira"), icon: String::from("jira"), url: None, children: Vec::new() };
        *nav.listed.lock().unwrap() = Some((Some(String::from("/projects/other")), vec![link], Vec::new()));
        assert!(nav.links().is_empty(), "the other project's plugins");
    }

    #[test]
    fn the_nav_lists_the_pages_of_plugins_set_up_for_the_project_only() {
        let list = json!([
            { "id": "jira", "enabled": true, "configured": true, "manifest": { "id": "jira", "name": "Jira", "icon": "jira", "pages": [{ "id": "issues", "name": "Issues" }, { "id": "issue", "name": "Issue", "hidden": true }, { "id": "boards", "name": "Boards", "icon": "table" }] } },
            { "id": "off", "enabled": false, "configured": true, "manifest": { "id": "off", "name": "Off", "pages": [{ "id": "a", "name": "A" }] } },
            { "id": "unset", "enabled": true, "configured": false, "manifest": { "id": "unset", "name": "Unset", "pages": [{ "id": "a", "name": "A" }] } },
        ]);
        let nav = plugin_nav(&list);
        assert_eq!(nav.len(), 1);
        assert_eq!(nav[0].name, "Jira");
        let pages: Vec<(&str, &str, Option<&str>)> = nav[0].children.iter().map(|c| (c.name.as_str(), c.icon.as_str(), c.url.as_deref())).collect();
        assert_eq!(pages, vec![("Issues", "jira", Some("/plugin/jira/issues")), ("Boards", "table", Some("/plugin/jira/boards"))]);
    }

    /// Pages with `fromText` of plugins set up for the project are offered for selected text, hidden ones too, named
    /// by plugin and page, and opened with the selection, cut to 64 KB, as their `text`.
    #[test]
    fn pages_from_selected_text_are_offered_named_and_given_the_selection() {
        let list = json!([
            { "id": "github", "enabled": true, "configured": true, "manifest": { "id": "github", "name": "GitHub", "pages": [{ "id": "issues", "name": "Issues" }, { "id": "new-issue", "name": "New issue", "hidden": true, "fromText": true }] } },
            { "id": "unset", "enabled": true, "configured": false, "manifest": { "id": "unset", "name": "Unset", "pages": [{ "id": "a", "name": "A", "fromText": true }] } },
        ]);
        let pages = text_pages(&list);
        assert_eq!(pages.iter().map(|p| p.label.as_str()).collect::<Vec<_>>(), vec!["GitHub: New issue"]);
        let url = pages[0].url("error: it failed\nat line 2");
        assert_eq!(parse_url(&url), Some((String::from("github"), String::from("new-issue"), Map::from_iter([(String::from("text"), json!("error: it failed\nat line 2"))]))));
        // (Cut on a character's edge)
        let long = "é".repeat(FROM_TEXT_MAX);
        let (_, _, params) = parse_url(&pages[0].url(&long)).unwrap();
        let sent = params["text"].as_str().unwrap();
        assert!(sent.len() <= FROM_TEXT_MAX && sent.len() > FROM_TEXT_MAX - 2 && sent.chars().all(|c| c == 'é'));
    }

    #[test]
    fn clips_mentions_and_fields_read_as_the_web_page_reads_them() {
        assert_eq!(clip("short", 30, 100), (String::from("short"), None));
        let (shown, tip) = clip("a long piece of text that goes on", 6, 10);
        assert_eq!(shown, "a long...");
        assert_eq!(tip.as_deref(), Some("a long pie..."));
        assert_eq!(mention_query("Hi @Ja"), Some((3, String::from("Ja"))));
        assert_eq!(mention_query("(@Jane D"), Some((1, String::from("Jane D"))));
        assert_eq!(mention_query("mail@host"), None);
        let children = json!([{ "type": "stack", "children": [{ "type": "inputs", "fields": [{ "name": "a" }] }] }, { "type": "form", "fields": [{ "name": "b" }], "children": [{ "type": "inputs", "fields": [{ "name": "c" }] }] }]);
        let names: Vec<Value> = collect_fields(&children).iter().map(|f| f["name"].clone()).collect();
        assert_eq!(names, vec![json!("a")]);
        assert_eq!(theme(&json!("danger")), Some("danger"));
        assert_eq!(theme(&json!("<b>")), None);
    }

    #[tokio::test]
    async fn an_answer_says_its_message_by_the_button_or_in_the_alerts_and_moves_where_it_says() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = PluginPage::new(app, Arc::new(|| {}));
        page.plugin = String::from("jira");
        page.page = String::from("issues");
        page.apply(json!({ "message": { "text": "Saved", "theme": "success" } }), Ctx::Page, "p/0");
        assert_eq!(page.notes.get("p/0"), Some(&(String::from("Saved"), "success")));
        page.apply(json!({ "message": { "text": "Moved" }, "navigate": { "page": "issue", "params": { "key": "A-1" } } }), Ctx::Page, "p/1");
        assert_eq!(page.asks.alerts, vec![(String::from("Moved"), String::from("info"))]);
        assert_eq!(page.asks.navigate.as_deref(), Some("/plugin/jira/issue?key=A-1"));
        page.apply(json!({ "dialog": { "title": "Edit", "ui": { "type": "text", "text": "hi" } } }), Ctx::Page, "p/2");
        assert_eq!(page.dialog.as_ref().map(|d| d.0.as_str()), Some("Edit"));
        page.apply(json!({ "closeDialog": true }), Ctx::Dialog, "d/0");
        assert!(page.dialog.is_none());
        page.apply(json!({ "ui": { "type": "empty", "text": "Nothing" } }), Ctx::Page, "p/3");
        assert_eq!(page.shown, Some(Ok(std::rc::Rc::new(json!({ "type": "empty", "text": "Nothing" })))));
    }

    /// An action's answer that came once another page showed drew its page over that one (or opened its dialog
    /// there): it's the page it was run on's, and what it said goes to the alerts.
    #[tokio::test]
    async fn an_answer_for_a_page_left_meanwhile_is_not_drawn_here() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = PluginPage::new(app, Arc::new(|| {}));
        page.plugin = String::from("jira");
        page.page = String::from("issue");
        let left = page.here();
        page.page = String::from("board");
        page.shown = Some(Ok(std::rc::Rc::new(json!({ "type": "text", "text": "The board" }))));
        page.running = true;
        let answer = json!({ "message": { "text": "Moved to Done" }, "ui": { "type": "text", "text": "The issue" }, "dialog": { "title": "Edit", "ui": { "type": "text", "text": "hi" } } });
        page.inbox.lock().unwrap().push(Incoming::Answered { result: Ok(answer), ctx: Ctx::Page, trigger: String::from("p/0"), at: left });
        page.take_incoming();
        assert_eq!(page.shown, Some(Ok(std::rc::Rc::new(json!({ "type": "text", "text": "The board" })))), "the page shown now kept");
        assert!(page.dialog.is_none());
        assert!(!page.running, "no longer waiting");
        assert_eq!(page.asks.alerts, vec![(String::from("Moved to Done"), String::from("info"))]);
    }

    /// Enter in an inline form's field sends that form: it sent the first inline form on the page wherever Enter was
    /// pressed, and never from the field itself, which took it.
    #[tokio::test(flavor = "multi_thread")]
    async fn enter_sends_only_the_inline_form_typed_in() {
        use fabric_ui::Role;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::new(app.clone(), Arc::new(|| {}))));
        {
            let mut page = page.borrow_mut();
            page.plugin = String::from("jira");
            page.page = String::from("issue");
            page.shown = Some(Ok(std::rc::Rc::new(json!({ "type": "stack", "children": [
                { "type": "form", "inline": true, "fields": [{ "name": "q", "label": "Search", "kind": "text" }], "submit": { "id": "search", "label": "Search" } },
                { "type": "form", "inline": true, "fields": [{ "name": "c", "label": "Comment", "kind": "text" }], "submit": { "id": "comment", "label": "Add" } },
                { "type": "form", "inline": true, "fields": [{ "name": "n", "label": "Notes", "kind": "textarea", "placeholder": "Notes" }], "submit": { "id": "notes", "label": "Keep" } },
            ] }))));
        }
        let mut plugins = crate::plugins::Plugins::new(app.clone(), Arc::new(|| {}));
        let drawn = page.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui, &mut plugins);
        });
        harness.set_size(vec2(900.0, 600.0)).step();
        // Enter with no field typed in sends nothing
        harness.press(fabric_ui::Key::Enter).step();
        assert!(page.borrow().started.is_empty(), "{:?}", page.borrow().started);
        // Enter in a field of more than one line only adds a line, in an inline form too
        harness.focus(Role::MultilineTextInput, "Notes");
        harness.type_text("One");
        harness.press(fabric_ui::Key::Enter).step();
        harness.type_text("Two");
        harness.step();
        assert_eq!(harness.get(Role::MultilineTextInput, "Notes").value.as_deref(), Some("One\nTwo"));
        assert!(page.borrow().started.is_empty(), "{:?}", page.borrow().started);
        harness.focus(Role::TextInput, "Comment");
        harness.type_text("Looks good");
        harness.press(fabric_ui::Key::Enter).step();
        assert_eq!(page.borrow().started, vec![String::from("p/1")], "the comment's form only");
    }

    /// A property's label with an action runs it when clicked, as Jira's Comment label opens its comment
    /// dialog; a label with neither an action nor an editor is plain text.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_property_label_with_an_action_runs_it_when_clicked() {
        use fabric_ui::Role;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::new(app.clone(), Arc::new(|| {}))));
        {
            let mut page = page.borrow_mut();
            page.plugin = String::from("jira");
            page.page = String::from("issue");
            page.shown = Some(Ok(std::rc::Rc::new(json!({ "type": "properties", "items": [
                { "label": "Reporter", "value": { "type": "text", "text": "Priya Shah" } },
                { "label": "Comment", "value": { "type": "text", "text": "No comments yet" },
                  "action": { "id": "comment.write", "label": "Add a comment to P-1", "params": { "key": "P-1" } } },
            ] }))));
        }
        let mut plugins = crate::plugins::Plugins::new(app.clone(), Arc::new(|| {}));
        let drawn = page.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| { drawn.borrow_mut().ui(ui, &mut plugins); });
        harness.set_size(vec2(900.0, 600.0)).step();
        assert!(harness.query(Role::Link, "Reporter").is_none(), "a label with nothing to do isn't a link");
        harness.click(Role::Link, "Comment").step();
        assert_eq!(page.borrow().started, vec![String::from("p/1/label")]);
    }

    #[test]
    fn a_question_is_filled_with_the_forms_values_as_typed() {
        let form = Map::from_iter([(String::from("ref"), json!(" {tag} ")), (String::from("tag"), json!("v2")), (String::from("draft"), json!(true))]);
        assert_eq!(filled("Run {name} on {ref}, {tag}, {draft}, {", &form), "Run {name} on {tag}, v2, true, {");
        let run = |action: Value, form| Run { action, form, ctx: Ctx::Page, trigger: String::new() };
        let both = json!({ "confirm": "Create this?", "confirmForm": "Create {tag}?" });
        assert_eq!(run(both.clone(), Some(form)).question().as_deref(), Some("Create v2?"));
        assert_eq!(run(both, None).question().as_deref(), Some("Create this?"));
        assert_eq!(run(json!({ "confirm": "" }), None).question(), None);
        assert_eq!(branch_question("P-1", None), "Create the branch P-1 from the commit checked out now and switch to it?");
    }

    /// Creating a branch asks naming it as typed and the branch it starts from, whatever the plugin asks (2026-12-28:
    /// "Create this branch from the current branch and switch to it?").
    #[tokio::test(flavor = "multi_thread")]
    async fn creating_a_branch_asks_with_its_name_and_the_branch_it_starts_from() {
        use fabric_ui::Role;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("README.md"), "hi").unwrap();
        crate::repo_setup::TEST.init(&root).unwrap();
        crate::repo_setup::TEST.commit_all(&root, "Start").unwrap();
        let from = git2::Repository::open(&root).unwrap().head().unwrap().shorthand().unwrap().to_string();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::new(app.clone(), Arc::new(|| {}))));
        {
            let mut page = page.borrow_mut();
            page.plugin = String::from("jira");
            page.page = String::from("issue");
            page.shown = Some(Ok(std::rc::Rc::new(json!({
                "type": "form",
                "inline": true,
                "fields": [{ "name": "name", "label": "Branch name", "kind": "text", "value": "erik/P-1" }],
                "submit": { "id": "", "label": "Create branch", "confirm": "Create this branch from the current branch and switch to it?", "host": { "type": "git.createBranch", "name": "erik/P-1" } },
            }))));
        }
        let mut plugins = crate::plugins::Plugins::new(app.clone(), Arc::new(|| {}));
        let drawn = page.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| { drawn.borrow_mut().ui(ui, &mut plugins); });
        harness.set_size(vec2(1200.0, 700.0)).step();
        harness.focus(Role::TextInput, "Branch name");
        harness.press(fabric_ui::Key::End).type_text("-fix").step();
        harness.click(Role::Button, "Create branch").step();
        let started = std::time::Instant::now();
        while page.borrow().confirm.is_none() {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "never asked");
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        harness.steps(2);
        harness.get_label(&format!("Create the branch erik/P-1-fix from {from} and switch to it?"));
        harness.get(Role::Dialog, "Create branch");
    }

    /// A plugin's Start Timer (the `timer.start` host action) starts the header's timer on its ticket.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_plugins_start_timer_starts_the_headers_timer() {
        use fabric_ui::Role;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::new(app.clone(), Arc::new(|| {}))));
        {
            let mut page = page.borrow_mut();
            page.plugin = String::from("jira");
            page.page = String::from("issue");
            page.shown = Some(Ok(std::rc::Rc::new(json!({ "type": "button", "action": { "label": "Start Timer", "host": { "type": "timer.start", "key": "PROJ-1", "title": "Fix the login" } } }))));
        }
        let mut plugins = crate::plugins::Plugins::new(app.clone(), Arc::new(|| {}));
        let drawn = page.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| { drawn.borrow_mut().ui(ui, &mut plugins); });
        harness.set_size(vec2(1200.0, 700.0)).step();
        harness.click(Role::Button, "Start Timer").step();
        let started = std::time::Instant::now();
        while crate::ticket_timer::kept(&app).is_none() {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "never started");
            harness.step();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        let timer = crate::ticket_timer::kept(&app).unwrap();
        assert_eq!((timer.plugin.as_str(), timer.key.as_str(), timer.title.as_str()), ("jira", "PROJ-1", "Fix the login"));
    }

    /// A page beside another that goes to a third page shows that page beside, and Close closes it: both were lost,
    /// since the page beside is out of its place while it's drawn, and was put back over what they did.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_beside_another_goes_to_a_third_beside_it_and_closes() {
        use fabric_ui::Role;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::new(app.clone(), Arc::new(|| {}))));
        {
            let mut page = page.borrow_mut();
            page.plugin = String::from("github");
            page.page = String::from("actions");
            page.shown = Some(Ok(std::rc::Rc::new(json!({ "type": "text", "text": "Runs" }))));
            page.show_side("run", Map::from_iter([(String::from("run"), json!("8801"))]), None);
            let side = page.side.as_mut().unwrap();
            side.shown = Some(Ok(std::rc::Rc::new(json!({ "type": "text", "text": "CI #412" }))));
        }
        let mut plugins = crate::plugins::Plugins::new(app.clone(), Arc::new(|| {}));
        let drawn = page.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui, &mut plugins);
        });
        harness.set_size(vec2(1200.0, 700.0)).step();
        // The run's Show log answered: the job's log, beside the list in the run's place
        let answer = json!({ "navigate": { "page": "log", "params": { "job": "66001" } } });
        let at = page.borrow().side.as_ref().unwrap().here();
        page.borrow().side.as_ref().unwrap().inbox.lock().unwrap().push(Incoming::Answered { result: Ok(answer), ctx: Ctx::Page, trigger: String::from("p/0"), at });
        harness.step();
        harness.step();
        {
            let page = page.borrow();
            let side = page.side.as_ref().expect("a page beside");
            assert_eq!((side.page.as_str(), side.params.get("job")), ("log", Some(&json!("66001"))));
            assert_eq!(page.page, "actions");
        }
        harness.click(Role::Button, "Close");
        harness.step();
        assert!(page.borrow().side.is_none(), "closed");
    }

    /// A row that opens something opens it from a click on its text, and a cell's own control in it (a select's
    /// pill) takes a click on it: the row took every press first, so the pill could never be clicked.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_select_in_a_clickable_row_takes_its_own_click_and_the_row_takes_the_rest() {
        use fabric_ui::Role;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::new(app.clone(), Arc::new(|| {}))));
        {
            let mut page = page.borrow_mut();
            page.plugin = String::from("github");
            page.page = String::from("issues");
            page.shown = Some(Ok(std::rc::Rc::new(json!({ "type": "table", "columns": ["#", "Title", "Labels"], "rows": [
                { "cells": [{ "type": "text", "text": "#12" }, { "type": "text", "text": "Login times out" }, { "type": "select", "text": "bug", "options": { "id": "issue.labels.options" }, "action": { "id": "issue.labels.set" } }],
                  "action": { "id": "side", "label": "Open #12", "params": { "to": "issue", "number": "12" } } },
            ] }))));
        }
        let mut plugins = crate::plugins::Plugins::new(app.clone(), Arc::new(|| {}));
        let drawn = page.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui, &mut plugins);
        });
        harness.set_size(vec2(900.0, 400.0)).step();
        harness.click(Role::Label, "#12");
        let row = page.borrow().started.first().cloned().expect("the row's action started");
        assert!(!row.contains("/r0/"), "the row's own action: {row}");
        {
            // (Its call may still be waiting: the pill is only clickable once the page isn't)
            let mut page = page.borrow_mut();
            page.running = false;
            page.busy = None;
        }
        harness.step();
        harness.click(Role::Button, "bug ▾");
        let started = page.borrow().started.clone();
        assert_eq!(started.len(), 2, "the row's action, then the pill's options: {started:?}");
        assert!(started[1].ends_with("/r0/2"), "the pill's, not the row's: {started:?}");
    }

    /// A table wider than its pane keeps its columns' widths, so no cell is drawn over the next column's, and the
    /// columns past the pane scroll into view sideways (squeezed to fit, cells overlapped).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_table_wider_than_its_pane_scrolls_sideways_and_its_cells_never_overlap() {
        use fabric_ui::Role;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::new(app.clone(), Arc::new(|| {}))));
        {
            let mut page = page.borrow_mut();
            page.plugin = String::from("jira");
            page.page = String::from("issues");
            let link = |key: &str| json!({ "type": "link", "text": key, "action": { "id": "open", "params": { "key": key } } });
            page.shown = Some(Ok(std::rc::Rc::new(json!({ "type": "table", "columns": ["Key", "Summary", "Status", "Sprint"], "rows": [
                { "cells": [link("ATL-142"), { "type": "text", "text": "Show CI status on the dashboard" }, { "type": "select", "text": "In Progress", "options": { "id": "cell.options" }, "action": { "id": "cell.set" } }, { "type": "text", "text": "Atlas Sprint 14" }] },
            ] }))));
        }
        let mut plugins = crate::plugins::Plugins::new(app.clone(), Arc::new(|| {}));
        let drawn = page.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui, &mut plugins);
        });
        harness.set_size(vec2(300.0, 400.0)).step();
        harness.step();
        let (key, status) = (harness.get(Role::Link, "ATL-142").rect, harness.get(Role::Button, "In Progress ▾").rect);
        let summary = harness.get_label("Show CI status on the dashboard").rect;
        assert!(key.max.x <= summary.min.x && summary.max.x <= status.min.x, "cells overlap: {key:?} {summary:?} {status:?}");
        let sprint = harness.get_label("Atlas Sprint 14").rect;
        assert!(sprint.min.x > 300.0, "past the pane to start with: {sprint:?}");
        for _ in 0..20 {
            harness.scroll_at(vec2(150.0, 60.0), vec2(-80.0, 0.0));
        }
        assert!(harness.get_label("Atlas Sprint 14").rect.max.x <= 300.0, "scrolled into view");
    }

    /// A table's columns are as wide as their values, so a date stays on one line in every frame, wherever the table
    /// is drawn (a pane resized or scrolled sideways puts it at another fraction of a point), and its rows keep their
    /// height: a column a hair too narrow wrapped the date, doubling its row in some frames and not others.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tables_dates_stay_on_one_line_and_its_rows_keep_their_height_frame_after_frame() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::new(app.clone(), Arc::new(|| {}))));
        let dates = ["2026-12-03 22:50", "2026-11-28 09:05", "2026-12-01 17:41", "2026-10-30 11:11"];
        {
            let mut page = page.borrow_mut();
            page.plugin = String::from("jira");
            page.page = String::from("issues");
            let rows: Vec<Value> = dates
                .iter()
                .enumerate()
                .map(|(i, date)| {
                    json!({ "cells": [
                        { "type": "link", "text": format!("IR-89{i}5"), "action": { "id": "open", "params": { "key": format!("IR-89{i}5") } } },
                        { "type": "clip", "text": "Development", "max": 30, "action": { "id": "cell.open" } },
                        { "type": "clip", "text": date, "muted": true, "max": 30, "action": { "id": "cell.open" } },
                        { "type": "text", "text": "Sam Lee" },
                    ] })
                })
                .collect();
            page.shown = Some(Ok(std::rc::Rc::new(json!({ "type": "table", "columns": ["Key", "Summary", "Updated", "Assignee"], "rows": rows }))));
        }
        let mut plugins = crate::plugins::Plugins::new(app.clone(), Arc::new(|| {}));
        let drawn = page.clone();
        // Where the page is drawn, moved by a fraction of a point each frame
        let shift = std::rc::Rc::new(std::cell::Cell::new(0.0f32));
        let at = shift.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let size = ui.max_rect().size();
            let mut c = ui.child_ui(Rect::from_min_size(vec2(at.get(), 0.0), size), fabric_ui::Direction::Vertical);
            drawn.borrow_mut().ui(&mut c, &mut plugins);
        });
        harness.set_size(vec2(1000.0, 600.0)).step();
        let line = harness.get_label("Development").rect.height();
        let mut heights = Vec::new();
        for frame in 0..60 {
            shift.set(frame as f32 * 0.173 + 13.0);
            harness.step();
            for date in dates {
                let h = harness.get_label(date).rect.height();
                assert!(h <= line + 0.5, "{date} wrapped in frame {frame}: {h} tall, a line is {line}");
            }
            heights.push(page.borrow().row_heights.values().copied().fold(0.0, f32::max));
        }
        assert!(heights.windows(2).all(|w| (w[0] - w[1]).abs() < 0.5), "the rows changed height between frames: {heights:?}");
    }

    /// As the web page lays an issue out: each property's label beside its value, a one-field form on one line with
    /// its buttons after the field and the submit last, and a cell's links side by side.
    #[tokio::test(flavor = "multi_thread")]
    async fn labels_sit_beside_their_values_and_a_fields_buttons_and_a_cells_links_stay_on_its_line() {
        use fabric_ui::Role;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::new(app.clone(), Arc::new(|| {}))));
        {
            let mut page = page.borrow_mut();
            page.plugin = String::from("jira");
            page.page = String::from("issue");
            page.shown = Some(Ok(std::rc::Rc::new(json!({ "type": "stack", "children": [
                { "type": "form", "inline": true, "fields": [{ "name": "name", "label": "Branch name", "kind": "text", "value": "IR-8925-development" }],
                  "buttons": [{ "type": "button", "theme": "secondary", "action": { "id": "branches.open", "label": "Branch format", "icon": "gear" } }],
                  "submit": { "id": "branch.create", "label": "Create branch" } },
                { "type": "form", "fields": [{ "name": "transition", "label": "Move to", "kind": "select", "options": [{ "value": "1", "label": "Done" }] }], "submit": { "id": "move", "label": "Move" } },
                { "type": "properties", "items": [
                    { "label": "Status", "value": { "type": "select", "text": "Backlog", "options": { "id": "cell.options" }, "action": { "id": "cell.set" } } },
                    { "label": "Reporter", "value": { "type": "text", "text": "Priya Shah" } },
                ] },
                { "type": "table", "columns": ["View", ""], "rows": [{ "cells": [{ "type": "text", "text": "Team view" }, { "type": "row", "children": [
                    { "type": "link", "text": "Edit", "action": { "id": "views.edit" } }, { "type": "link", "text": "Delete", "action": { "id": "views.delete" } },
                ] }] }] },
            ] }))));
        }
        let mut plugins = crate::plugins::Plugins::new(app.clone(), Arc::new(|| {}));
        let drawn = page.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui, &mut plugins);
        });
        harness.set_size(vec2(900.0, 700.0)).step();
        harness.step();
        let same_line = |a: Rect, b: Rect| a.min.y < b.max.y && b.min.y < a.max.y;
        let field = harness.get(Role::TextInput, "Branch name").rect;
        let (format, create) = (harness.get(Role::Button, "Branch format").rect, harness.get(Role::Button, "Create branch").rect);
        assert!(same_line(field, format) && same_line(field, create), "the field and its buttons on one line: {field:?} {format:?} {create:?}");
        assert!(field.max.x <= format.min.x && format.max.x <= create.min.x, "the field, then its buttons, the submit last: {field:?} {format:?} {create:?}");
        let (pick, move_to) = (harness.get(Role::ComboBox, "Move to").rect, harness.get(Role::Button, "Move").rect);
        assert!(same_line(pick, move_to) && pick.max.x <= move_to.min.x, "the select, then its button: {pick:?} {move_to:?}");
        let (status, value) = (harness.get_label("Status").rect, harness.get(Role::Button, "Backlog ▾").rect);
        assert!(same_line(status, value) && status.max.x <= value.min.x, "a label beside its value: {status:?} {value:?}");
        let (reporter, who) = (harness.get_label("Reporter").rect, harness.get_label("Priya Shah").rect);
        assert!(same_line(reporter, who) && reporter.max.x <= who.min.x && who.min.x >= value.min.x - 0.5, "values in one column: {reporter:?} {who:?}");
        let (edit, delete) = (harness.get(Role::Link, "Edit").rect, harness.get(Role::Link, "Delete").rect);
        assert!(same_line(edit, delete) && edit.max.x <= delete.min.x, "a cell's links side by side: {edit:?} {delete:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_required_field_left_empty_is_said_by_the_button_and_a_section_opens_and_stays_open() {
        use fabric_ui::Role;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::new(app.clone(), Arc::new(|| {}))));
        {
            let mut page = page.borrow_mut();
            page.plugin = String::from("jira");
            page.page = String::from("issues");
            page.shown = Some(Ok(std::rc::Rc::new(json!({ "type": "stack", "children": [
                { "type": "form", "fields": [{ "name": "summary", "label": "Summary", "kind": "text", "required": true }], "submit": { "id": "create", "label": "Create" } },
                { "type": "section", "key": "more", "title": "More", "children": [{ "type": "text", "text": "Hidden part" }] },
            ] }))));
        }
        let mut plugins = crate::plugins::Plugins::new(app.clone(), Arc::new(|| {}));
        let drawn = page.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui, &mut plugins);
        });
        harness.set_size(vec2(900.0, 700.0)).step();
        harness.click(Role::Button, "Create").step();
        assert!(harness.query(Role::Button, "Create").is_some());
        assert_eq!(page.borrow().notes.get("p/0").map(|n| n.0.as_str()), Some("Summary is required."));
        assert!(harness.tree().find(Role::Label, "Hidden part").is_none(), "a section starts closed");
        harness.click_label("▸ More").step();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while taskproxy::shell_view::app_value(&app, SECTIONS_KEY)["jira"]["more"] != json!(true) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("kept open");
        harness.step();
        assert!(harness.get_label("Hidden part").label == "Hidden part");
    }

    /// A section clicked open shows open at once, before its save lands, and a second click closes it again: read
    /// back from app data meanwhile, it stayed closed until the save landed, and the second click saved it open.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_section_clicked_shows_as_clicked_before_its_save_lands() {
        use fabric_ui::Role;
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let page = std::rc::Rc::new(std::cell::RefCell::new(PluginPage::card(app.clone(), Arc::new(|| {}), "jira", json!({ "type": "section", "key": "more", "title": "More", "children": [{ "type": "text", "text": "Hidden part" }] }))));
        let drawn = page.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let _ = drawn.borrow_mut().card_ui(ui);
        });
        harness.set_size(vec2(800.0, 400.0)).step();
        // (The saves wait behind this until it's let go)
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        harness.click_label("▸ More").steps(2);
        assert!(harness.tree().find(Role::Label, "Hidden part").is_some(), "open before its save lands");
        harness.click_label("▾ More").steps(2);
        assert!(harness.tree().find(Role::Label, "Hidden part").is_none(), "closed again");
        release.send(()).unwrap();
        crate::ui::settle(&mut harness);
        assert!(page.borrow().kept.borrow().is_empty(), "both saves landed");
        assert_eq!(taskproxy::shell_view::app_value(&app, SECTIONS_KEY)["jira"]["more"], json!(false), "kept closed");
    }

    /// Two sections opened one after the other are both kept open (2026-12-09: each save was built on app data as
    /// the frame saw it, so the second, sent before the first had landed, closed the first again).
    #[tokio::test(flavor = "multi_thread")]
    async fn two_sections_opened_one_after_the_other_are_both_kept() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut page = PluginPage::new(app.clone(), Arc::new(|| {}));
        page.plugin = String::from("jira");
        // (The saves wait behind this until it's let go, so neither lands before both are sent)
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        page.save_section("more", json!(true), None);
        page.save_section("links", json!(true), None);
        release.send(()).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while taskproxy::shell_view::app_value(&app, SECTIONS_KEY)["jira"] != json!({ "more": true, "links": true }) {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("both kept: {}", taskproxy::shell_view::app_value(&app, SECTIONS_KEY)));
    }
}
