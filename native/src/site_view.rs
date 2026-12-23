//! The isolated web view: a website in a page (a `taskproxy-website` block) or an HTML file's preview, shown in a
//! wry web view of its own that can't reach Task Proxy: no IPC, no initialization script, no custom scheme, no
//! `file:` pages, its own data folder (per project, and per environment unless the project says otherwise), new
//! windows in the system's browser, downloads and permissions refused. HTML previews also run no scripts.
//!
//! A screen draws a site's chrome natively (back, forward, reload, its address, open in the browser) with
//! `Sites::ui`, which asks for the web view where its content goes this frame (`requests`). The window makes, moves,
//! shows and hides the web views as asked (`Hosted`), and tells what they did (`SiteEvent`) back.

use fabric_ui::{Rect, Ui, vec2};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// What a site view shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Content {
    /// A website (http or https).
    Url(String),
    /// An HTML file's text, with no scripts (shared, since it's asked for again each frame).
    Html(Arc<str>),
}

/// A web view wanted this frame: where (in the area's coordinates), showing what, kept in which data folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub key: String,
    pub content: Content,
    pub rect: Rect,
    pub data: String,
}

/// What the user asked of a site from its chrome.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Load(String),
    Back,
    Forward,
    Reload,
    /// Run a login's script (`site_logins`), its answer told as `SiteEvent::Login`. (The script holds the login.)
    Login(Secret),
}

/// Text never written to a log or a test's output: it may hold a password.
#[derive(Clone, Default, PartialEq)]
pub struct Secret(pub String);

impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("***")
    }
}

/// What a web view did.
#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(not(feature = "web-view"), allow(dead_code))]
pub enum SiteEvent {
    Loading(String),
    Loaded(String),
    /// The page's address changed with nothing loaded, as sites that change their pages themselves do.
    Moved(String),
    Title(String),
    /// What a login's script answered, as JSON.
    Login(Secret),
}

/// A site's state, as its chrome shows it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SiteState {
    /// The address being typed.
    pub address: String,
    /// The page it's on.
    pub url: String,
    pub title: String,
    pub loading: bool,
    /// When its address was last typed in, by the window's clock, until it's gone to or let go.
    pub typed_at: Option<f64>,
    /// Whether the address is to show the page it's on, once nobody is typing in it.
    pub follow: bool,
    /// While its bottom edge is dragged: where the pointer was pressed, and how tall it was then.
    pub dragged_from: Option<(f32, f32)>,
}

/// What the user did to a site's height, by the edge under it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Resize {
    /// This tall for now: the edge is still held.
    To(f32),
    /// Left this tall.
    Done(f32),
    /// Back to the height its block gives.
    Reset,
}

/// How long an address being typed is kept, in seconds from its last key, when the page goes elsewhere meanwhile. (Not
/// for as long as the field has focus: a click in the site doesn't take that.)
const TYPING: f64 = 4.0;

impl SiteState {
    /// It's on the page at `url`.
    fn on(&mut self, url: String) {
        self.url = url;
        self.follow = true;
    }

    /// Shows the page it's on in the address, unless one is being typed (`now`, by the window's clock): then how many
    /// seconds until it's to be asked again.
    fn follow_page(&mut self, now: f64) -> Option<f64> {
        if !self.follow {
            return None;
        }
        if let Some(left) = self.typed_at.map(|at| at + TYPING - now).filter(|left| *left > 0.0) {
            return Some(left);
        }
        self.address = self.url.clone();
        self.typed_at = None;
        self.follow = false;
        None
    }
}

/// Whether two addresses are of one site: the same scheme, host and port.
fn same_site(a: &str, b: &str) -> bool {
    matches!((url::Url::parse(a), url::Url::parse(b)), (Ok(a), Ok(b)) if a.origin().is_tuple() && a.origin() == b.origin())
}

/// The edge under a site, dragged to size it.
const SIZE_BAR: f32 = 10.0;
/// The side of each button after a site's address: its logins, and opening it in the browser.
const OPEN_SIDE: f32 = 26.0;

/// The least and most a site may be sized to, in points.
const LEAST_HEIGHT: f32 = 160.0;
const MOST_HEIGHT: f32 = 2000.0;

/// Whether an address may be shown in a site view: web pages only.
pub fn allowed(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower == "about:blank"
}

/// Whether a web view showing `content` keeps cookies a page's requests to another site set, as Chrome and Edge do.
/// A site that signs in through its own API on another domain (www.stoicdreams.com through api.myfi.ws) is kept
/// signed in only by them (2026-12-18: WebKitGTK refuses them unless told otherwise, so sign-in said it worked, then
/// found no session). Each view's cookies are its project's (and environment's) own, apart from the browser's. An
/// HTML preview goes nowhere, so it keeps none.
#[cfg_attr(not(all(feature = "web-view", target_os = "linux")), allow(dead_code))]
pub fn keeps_cross_site_cookies(content: &Content) -> bool {
    matches!(content, Content::Url(_))
}

/// The host of an https address on this computer itself (`localhost`, a name under it, or a loopback address), as the
/// address gives it; None for any other. A site a project runs here has a certificate made here, which nothing but
/// this computer vouches for, so its web view takes that certificate: nothing between the two could stand in for it.
/// Every other host's certificate must be trusted as usual.
#[cfg_attr(not(all(feature = "web-view", target_os = "linux")), allow(dead_code))]
pub fn own_host(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok().filter(|u| u.scheme() == "https")?;
    let own = match url.host()? {
        url::Host::Domain(name) => {
            let name = name.trim_end_matches('.');
            name == "localhost" || name.ends_with(".localhost")
        }
        url::Host::Ipv4(ip) => ip.is_loopback(),
        url::Host::Ipv6(ip) => ip.is_loopback(),
    };
    own.then(|| url.host_str().map(String::from)).flatten()
}

/// An address as typed, made one: `example.com` is `https://example.com`, `localhost:3000` is `http://localhost:3000`.
pub fn normalize(typed: &str) -> Option<String> {
    let t = typed.trim();
    if t.is_empty() || t.contains(char::is_whitespace) {
        return None;
    }
    if allowed(t) {
        return Some(t.to_string());
    }
    if t.contains("://") {
        return None;
    }
    // (A scheme with no slashes, `javascript:` or `data:`, isn't a host and its port: 2026-12-10, it was made
    // `https://javascript:alert(1)`)
    if !t.starts_with('[')
        && let Some((_, rest)) = t.split_once(':')
        && !rest.starts_with(|c: char| c.is_ascii_digit())
    {
        return None;
    }
    let local = t.starts_with("localhost") || t.starts_with("127.") || t.starts_with("[::1]");
    Some(format!("{}://{t}", if local { "http" } else { "https" }))
}

/// A website's height in a page: points, or a share of the window's height (`vh`, as on the web).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Height {
    Px(f32),
    Vh(f32),
}

/// The height a website has when its block gives none, until another is chosen in Settings.
pub const DEFAULT_HEIGHT: f32 = 900.0;
/// The app's value of the height chosen in Settings.
pub const DEFAULT_HEIGHT_KEY: &str = "app-website-height";

/// A website's height when its block gives none, as chosen in Settings (`saved`).
pub fn default_height(saved: &serde_json::Value) -> f32 {
    saved.as_f64().map_or(DEFAULT_HEIGHT, |h| h as f32).clamp(LEAST_HEIGHT, MOST_HEIGHT)
}

impl Height {
    /// `600px`, `80vh`, or (when `bare_is_px`, as a `taskproxy-website` block's `height:` setting) `600`.
    pub fn parse(text: &str, bare_is_px: bool) -> Option<Height> {
        let t = text.trim().to_ascii_lowercase();
        let number = |n: &str| n.trim().parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0);
        if let Some(n) = t.strip_suffix("vh") {
            number(n).map(Height::Vh)
        } else if let Some(n) = t.strip_suffix("px") {
            number(n).map(Height::Px)
        } else if bare_is_px {
            number(&t).map(Height::Px)
        } else {
            None
        }
    }

    /// In points, in a window `window` tall: at least 160 points (room for a page to show something), at most 2000
    /// points or the whole window.
    pub fn points(self, window: f32) -> f32 {
        let wanted = match self {
            Height::Px(px) => px,
            Height::Vh(share) => window * share.min(100.0) / 100.0,
        };
        wanted.clamp(LEAST_HEIGHT, MOST_HEIGHT)
    }
}

/// A `web:` block's title, after the language's colon: `<url>`, or `<url>:<height>` with the height ending in `px` or
/// `vh` (`https://example.com:80vh`). A last part with no unit is the address's port (`http://localhost:3000`). The
/// address is made whole as one typed (`example.com` is https), with no height when none is given; None when it isn't a
/// web page's.
pub fn web_block(title: &str) -> Option<(String, Option<Height>)> {
    let title = title.trim();
    let (url, height) = match title.rsplit_once(':') {
        Some((url, last)) => match Height::parse(last, false) {
            Some(height) => (url.trim(), Some(height)),
            None => (title, None),
        },
        None => (title, None),
    };
    Some((normalize(url).filter(|u| allowed(u) && u != "about:blank")?, height))
}

/// A `taskproxy-website` block's settings: `key: value` lines.
pub fn block_settings(code: &str) -> HashMap<String, String> {
    code.lines()
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_string()))
        .filter(|(k, _)| !k.is_empty() && !k.contains(char::is_whitespace))
        .collect()
}

/// The data folder a project's sites keep their data in: one per project, and per environment unless the project's
/// `_siteDataShared` is on.
pub fn data_name(app: &taskproxy::app::AppCtx) -> String {
    let project = taskproxy::shell_view::open_project_path(app).unwrap_or_default();
    let shared = taskproxy::shell_view::project_value(app, "_siteDataShared").is_some_and(|(_, v)| v == true);
    let environment = if shared { String::from("shared") } else { taskproxy::shell_view::project_value(app, "_activeEnvironment").and_then(|(_, v)| v.as_str().map(String::from)).unwrap_or_else(|| String::from("default")) };
    format!("{}/{}", folder_safe(&project), folder_safe(&environment))
}

/// A name made safe as one folder: a short hash, and the readable part of the name.
fn folder_safe(name: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in name.bytes() {
        hash ^= b as u64;
        hash = hash.wrapping_mul(0x100000001b3);
    }
    let readable: String = name.rsplit(['/', '\\']).next().unwrap_or_default().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(32).collect();
    format!("{readable}-{hash:016x}")
}

/// The folder in the app's data a data name is kept in.
#[cfg_attr(not(feature = "web-view"), allow(dead_code))]
pub fn data_folder(data_dir: &Path, name: &str) -> PathBuf {
    let mut path = data_dir.join("site-data");
    for part in name.split('/') {
        path.push(part);
    }
    path
}

/// What web views did, by key, from the window to the screens that show them.
pub type Events = Arc<Mutex<Vec<(String, SiteEvent)>>>;

/// The most events kept for web views no screen has taken yet.
const MOST_WAITING: usize = 200;

/// The sites a screen shows: their chrome's state, the web views wanted this frame, and what was asked of them.
#[derive(Default)]
pub struct Sites {
    pub states: HashMap<String, SiteState>,
    pub requests: Vec<Request>,
    pub commands: Vec<(String, Command)>,
    /// What the web views did, by key, from the window.
    pub events: Events,
    /// Addresses to open in the system's browser.
    pub open: Vec<String>,
    /// What logins' scripts answered, by key, until their site is drawn.
    answers: Vec<(String, Secret)>,
}

impl Sites {
    /// What this screen's web views did. Every page in the page area's panes tells its websites' events to one place
    /// (the window gives each web view one when it's made), so each takes only its own, by key, leaving the others'
    /// (at most `MOST_WAITING` of them) for theirs.
    fn take_events(&mut self) {
        let states = &self.states;
        let events = self
            .events
            .lock()
            .map(|mut e| {
                let (mine, mut others): (Vec<_>, Vec<_>) = std::mem::take(&mut *e).into_iter().partition(|(key, _)| states.contains_key(key));
                others.drain(..others.len().saturating_sub(MOST_WAITING));
                *e = others;
                mine
            })
            .unwrap_or_default();
        for (key, event) in events {
            if let SiteEvent::Login(answer) = event {
                self.answers.push((key, answer));
                continue;
            }
            let state = self.states.entry(key).or_default();
            match event {
                SiteEvent::Loading(url) => {
                    state.loading = true;
                    state.on(url);
                }
                SiteEvent::Loaded(url) => {
                    state.loading = false;
                    state.on(url);
                }
                // (Only within the site it's on, as a page can: another site's address is told as it's loading, before
                // its page is there, and the logins offered are the address's)
                SiteEvent::Moved(url) if same_site(&state.url, &url) => state.on(url),
                SiteEvent::Moved(_) => {}
                SiteEvent::Title(title) => state.title = title,
                SiteEvent::Login(_) => {}
            }
        }
    }

    /// A website `height` tall, starting at `start`, with its chrome above it and an edge under it that sizes it; its
    /// web view goes where it shows. Never taller than what shows of the page at once, as a web view shows only whole.
    /// What the user did to its height is returned, for the caller to draw it so and keep it. A key button after its
    /// address offers the `logins` kept for it.
    pub fn ui(&mut self, ui: &mut Ui, key: &str, start: &str, height: f32, data: &str, logins: &mut crate::site_logins::SiteLogins) -> Option<Resize> {
        let view = ui.clip_rect();
        let most = (view.height() - SIZE_BAR).clamp(LEAST_HEIGHT, MOST_HEIGHT);
        let height = height.min(most);
        self.take_events();
        let now = ui.ctx().input().time;
        let state = self.states.entry(key.to_string()).or_insert_with(|| SiteState { address: start.to_string(), url: start.to_string(), ..SiteState::default() });
        if let Some(left) = state.follow_page(now) {
            ui.request_repaint_after(left);
        }
        let state = state.clone();
        let mut command = None;
        // (A browser's screen shows no website to sign in to, and is given no logins)
        let offers_logins = !crate::remote_screens::is_remote();
        ui.horizontal(|ui| {
            if crate::icons::button(ui, "arrow|rotate:180", 26.0, "Back").clicked() {
                command = Some(Command::Back);
            }
            if crate::icons::button(ui, "arrow", 26.0, "Forward").clicked() {
                command = Some(Command::Forward);
            }
            if crate::icons::button(ui, if state.loading { "hourglass" } else { "refresh" }, 26.0, "Reload").clicked() {
                command = Some(Command::Reload);
            }
            // (Back to the block's own address, for when a link took it somewhere with no way back)
            if crate::icons::button_tip(ui, "house", 26.0, "Reset", &format!("Reset: back to {start}")).clicked() {
                command = Some(Command::Load(start.to_string()));
            }
            let mut address = state.address.clone();
            // (The field takes the row but the buttons after it: filling it all put them off the page's edge)
            let room = ui.available_width() - (OPEN_SIDE + ui.theme().item_spacing.x) * if offers_logins { 2.0 } else { 1.0 };
            let rect = ui.allocate(vec2(room.max(0.0), ui.theme().row_height));
            let (field, entered) = crate::widgets::entered(&mut ui.child_ui(rect, fabric_ui::Direction::Vertical), |ui| ui.text_edit(&mut address, "Address"));
            if field.changed() {
                let s = self.states.entry(key.to_string()).or_default();
                s.address = address.clone();
                s.typed_at = Some(now);
            }
            if entered
                && let Some(url) = normalize(&address)
            {
                command = Some(Command::Load(url));
            }
            if offers_logins {
                logins.button(ui, key, &state.url, OPEN_SIDE);
            }
            if crate::icons::button(ui, "arrow-corner-from-square", OPEN_SIDE, "Open in the browser").clicked() && allowed(&state.url) {
                self.open.push(state.url.clone());
            }
        });
        if !state.title.is_empty() {
            ui.small(&state.title);
        }
        let answers = std::mem::take(&mut self.answers);
        for (k, answer) in answers {
            if k == key {
                logins.answered(key, &answer);
            } else {
                self.answers.push((k, answer));
            }
        }
        if offers_logins {
            logins.ui(ui, key);
            self.commands.extend(logins.take_script(key).map(|script| (key.to_string(), Command::Login(script))));
        }
        if let Some(command) = command {
            self.states.entry(key.to_string()).or_default().typed_at = None;
            if let Command::Load(url) = &command {
                let s = self.states.entry(key.to_string()).or_default();
                // (The page it's on is still the last one, until the web view says the new one is there)
                s.address = url.clone();
                s.follow = false;
            }
            self.commands.push((key.to_string(), command));
        }
        let width = ui.available_width();
        let rect = ui.allocate(vec2(width, height));
        let bg = ui.theme().code_bg;
        ui.paint_rect(rect, bg, 0.0);
        // Only what shows of it: a web view out of sight is hidden
        let shown = rect.intersect(&ui.clip_rect());
        if crate::remote_screens::is_remote() {
            remote_note(ui, rect);
        } else if !web_view_ready(ui, rect) {
            // (A note says why, where it would go)
        } else if shown.width() > 1.0 && shown.height() > 1.0 && (shown.height() - rect.height()).abs() < 0.5 {
            self.want(Request { key: key.to_string(), content: Content::Url(start.to_string()), rect, data: data.to_string() });
        } else if shown.height() > 1.0 {
            ui.weak("Scroll to show the whole site.");
        }
        self.size_bar(ui, key, rect, most, view.max.y)
    }

    /// The edge under the site at `rect`: dragged (no further down than `bottom`, where the page stops showing), or
    /// moved with Up and Down while it has focus, it sizes the site, up to `most`; double-clicked, it goes back to the
    /// height its block gives.
    fn size_bar(&mut self, ui: &mut Ui, key: &str, rect: Rect, most: f32, bottom: f32) -> Option<Resize> {
        let height = rect.height();
        // (Right under it, over the space the layout leaves between widgets)
        let bar = ui.allocate(vec2(rect.width(), SIZE_BAR));
        let id = ui.make_id(("site-size", key));
        let r = ui.interact(bar, id, fabric_ui::Sense::DRAG_TAB);
        let lit = r.hovered || r.is_pointer_down || r.has_focus;
        if r.hovered || r.is_pointer_down {
            ui.set_cursor_icon(fabric_ui::CursorIcon::ResizeVertical);
        }
        let grip = Rect::from_min_size(bar.center() - vec2(24.0, 2.0), vec2(48.0, 4.0));
        let ink = if lit { ui.theme().accent } else { ui.theme().weak_text };
        ui.paint_rect(grip, ink, 2.0);
        ui.access(&r, fabric_ui::Role::Splitter, "Website height").value = Some(format!("{}", height.round()));
        ui.tooltip(&r, "Drag to change the website's height. Double-click for the page's own height.");
        let state = self.states.entry(key.to_string()).or_default();
        if r.double_clicked {
            state.dragged_from = None;
            return Some(Resize::Reset);
        }
        let at = ui.pointer().map(|p| p.y);
        if r.pressed {
            state.dragged_from = at.map(|y| (y, height));
        }
        // (By how far the pointer has gone, not by where the site is: a page scrolled to its end moves the site down as
        // it gets shorter, which would shorten it again)
        if let Some((from, was)) = state.dragged_from {
            let reach = (bottom - SIZE_BAR - rect.min.y).clamp(LEAST_HEIGHT, most);
            let to = at.map_or(height, |y| if y == from { was } else { (was + y - from).clamp(LEAST_HEIGHT, reach.max(height)) });
            if r.is_pointer_down {
                return (to != height).then_some(Resize::To(to));
            }
            state.dragged_from = None;
            return (to != was || height != was).then_some(Resize::Done(to));
        }
        if r.has_focus {
            let step = if ui.modifiers().shift { 2.0 } else { 20.0 };
            for (pressed, by) in [(fabric_ui::Key::Up, -step), (fabric_ui::Key::Down, step)] {
                if ui.consume_plain_key(pressed) {
                    return Some(Resize::Done((height + by).clamp(LEAST_HEIGHT, most)));
                }
            }
        }
        None
    }

    /// An HTML file's preview: its text drawn by the web view with no scripts, `height` tall.
    pub fn html_ui(&mut self, ui: &mut Ui, key: &str, html: impl Into<Arc<str>>, height: f32, data: &str) {
        self.take_events();
        let width = ui.available_width();
        let rect = ui.allocate(vec2(width, height));
        let shown = rect.intersect(&ui.clip_rect());
        if crate::remote_screens::is_remote() {
            remote_note(ui, rect);
        } else if !web_view_ready(ui, rect) {
            // (A note says why, where it would go)
        } else if (shown.height() - rect.height()).abs() < 0.5 && shown.width() > 1.0 {
            self.want(Request { key: key.to_string(), content: Content::Html(html.into()), rect, data: data.to_string() });
        }
    }

    /// A document the web view shows itself, such as a PDF from the local file server, `height` tall, with no
    /// address bar: its own viewer, as a browser shows one.
    pub fn document_ui(&mut self, ui: &mut Ui, key: &str, url: &str, height: f32, data: &str) {
        self.take_events();
        let width = ui.available_width();
        let rect = ui.allocate(vec2(width, height));
        let bg = ui.theme().code_bg;
        ui.paint_rect(rect, bg, 0.0);
        let shown = rect.intersect(&ui.clip_rect());
        if crate::remote_screens::is_remote() {
            remote_note(ui, rect);
        } else if !web_view_ready(ui, rect) {
            // (A note says why, where it would go)
        } else if (shown.height() - rect.height()).abs() < 0.5 && shown.width() > 1.0 {
            self.want(Request { key: key.to_string(), content: Content::Url(url.to_string()), rect, data: data.to_string() });
        }
    }

    /// Asks for a web view, in place of one asked for already under its key (a frame drawn again before the window
    /// took them).
    fn want(&mut self, request: Request) {
        self.requests.retain(|r| r.key != request.key);
        self.requests.push(request);
    }

    /// The web views wanted this frame, and what was asked of them, for the window.
    pub fn take(&mut self) -> (Vec<Request>, Vec<(String, Command)>) {
        (std::mem::take(&mut self.requests), std::mem::take(&mut self.commands))
    }
}

/// A builder for a locked-down web view showing `content`: no IPC, no initialization script, no custom scheme, web
/// pages only, new windows in the browser, downloads and permissions refused, and an HTML preview with no scripts.
/// What it does is told to `events` under `key`, and `wake` asks for a frame.
#[cfg(feature = "web-view")]
pub fn builder<'a>(context: &'a mut wry::WebContext, key: &str, content: &Content, events: Events, wake: Arc<dyn Fn() + Send + Sync>) -> wry::WebViewBuilder<'a> {
    // (A preview goes nowhere: only the HTML it was given)
    let preview = matches!(content, Content::Html(_));
    let builder = wry::WebViewBuilder::new_with_web_context(context)
        .with_navigation_handler(move |url| if preview { url.starts_with("data:") || url == "about:blank" } else { allowed(&url) })
        .with_new_window_req_handler(|url, _| {
            if allowed(&url) && url != "about:blank" {
                let _ = open::that_detached(&url);
            }
            wry::NewWindowResponse::Deny
        })
        .with_download_started_handler(|_, _| false)
        .with_permission_handler(|_| wry::PermissionResponse::Deny);
    let (k, e, w) = (key.to_string(), events.clone(), wake.clone());
    let builder = builder.with_on_page_load_handler(move |event, url| {
        if let Ok(mut list) = e.lock() {
            list.push((k.clone(), match event {
                wry::PageLoadEvent::Started => SiteEvent::Loading(url),
                wry::PageLoadEvent::Finished => SiteEvent::Loaded(url),
            }));
        }
        w();
    });
    let (k, e) = (key.to_string(), events);
    let builder = builder.with_document_title_changed_handler(move |title| {
        if let Ok(mut list) = e.lock() {
            list.push((k.clone(), SiteEvent::Title(title)));
        }
        wake();
    });
    match content {
        // (Its address waits for `load_address`)
        Content::Url(_) => builder,
        Content::Html(html) => builder.with_javascript_disabled().with_html(sealed_html(html)),
    }
}

/// Goes to a new view's website, once the window has set the view up: WebKit reads some settings as a page loads, so
/// those given after its address came too late for it (2026-12-23).
#[cfg(feature = "web-view")]
pub fn load_address(view: &wry::WebView, content: &Content) {
    if let Content::Url(url) = content
        && let Err(err) = view.load_url(if allowed(url) { url.as_str() } else { "about:blank" })
    {
        eprintln!("A website couldn't be opened: {err}");
    }
}

/// The rules an HTML preview is shown under: nothing loaded from anywhere but itself (`data:` pictures, fonts and
/// styles), so previewing a project's file never asks the web, or this computer's own servers and the network's.
#[cfg_attr(not(feature = "web-view"), allow(dead_code))]
pub const PREVIEW_POLICY: &str = "default-src 'none'; img-src data:; font-src data:; style-src 'unsafe-inline' data:; media-src data:";

/// `html` with [`PREVIEW_POLICY`] before anything else in it but a leading doctype (a policy in a page's `<meta>`
/// holds only from where it's read, so nothing that could load may come first: a `<head>` found by its text can sit
/// in a comment or after the body's content). A `<meta>` first makes the parser start the head with it.
#[cfg_attr(not(feature = "web-view"), allow(dead_code))]
pub fn sealed_html(html: &str) -> String {
    let meta = format!("<meta http-equiv=\"Content-Security-Policy\" content=\"{PREVIEW_POLICY}\">");
    let lead = html.len() - html.trim_start().len();
    let rest = &html[lead..];
    let doctype = rest.get(..9).is_some_and(|start| start.eq_ignore_ascii_case("<!doctype"));
    match rest.find('>').filter(|_| doctype) {
        Some(end) => {
            let at = lead + end + 1;
            format!("{}{meta}{}", &html[..at], &html[at..])
        }
        None => format!("{meta}{html}"),
    }
}

/// Whether something the app draws over the page covers part of `site`: a menu, a dialog or a drawer (`popups`, each
/// with the only parts of it that take the pointer when it isn't there all over, as the Help bubble's). Where web
/// views are the window's own children, they're over all it draws, so one covered is hidden meanwhile: a menu opened
/// over a website was out of sight under it.
#[cfg_attr(not(feature = "web-view"), allow(dead_code))]
pub fn covered(site: Rect, popups: &[(Rect, Option<Vec<Rect>>)]) -> bool {
    let over = |r: &Rect| {
        let both = r.intersect(&site);
        both.width() > 0.5 && both.height() > 0.5
    };
    popups.iter().any(|(rect, parts)| parts.as_ref().map_or_else(|| over(rect), |parts| parts.iter().any(over)))
}

/// Runs a command on the web view at `key`, telling what a login's script answered to `events`.
#[cfg(feature = "web-view")]
pub fn run(view: &wry::WebView, key: &str, command: &Command, events: &Events, wake: &Arc<dyn Fn() + Send + Sync>) {
    let _ = match command {
        Command::Load(url) if allowed(url) => view.load_url(url),
        Command::Load(_) => Ok(()),
        Command::Back => view.go_back(),
        Command::Forward => view.go_forward(),
        Command::Reload => view.reload(),
        Command::Login(script) => {
            let (key, events, wake) = (key.to_string(), events.clone(), wake.clone());
            view.evaluate_script_with_callback(&script.0, move |answer| {
                if let Ok(mut events) = events.lock() {
                    events.push((key.clone(), SiteEvent::Login(Secret(answer))));
                }
                wake();
            })
        }
    };
}

/// What each web view's address was last told as, for a window whose web views don't say when it changes: it's looked at
/// now and then instead.
#[cfg(any(test, feature = "web-view"))]
#[derive(Default)]
pub struct Addresses(HashMap<String, String>);

#[cfg(any(test, feature = "web-view"))]
impl Addresses {
    /// How often they're looked at.
    #[cfg_attr(not(feature = "web-view"), allow(dead_code))]
    pub const EVERY: std::time::Duration = std::time::Duration::from_millis(250);

    /// What to tell of the web views' addresses `now`, by key: each that isn't as last told.
    pub fn changed(&mut self, now: Vec<(String, String)>) -> Vec<(String, SiteEvent)> {
        self.0.retain(|key, _| now.iter().any(|(k, _)| k == key));
        now.into_iter().filter(|(key, url)| self.0.insert(key.clone(), url.clone()).as_ref() != Some(url)).map(|(key, url)| (key, SiteEvent::Moved(url))).collect()
    }
}

/// The web views a window holds (`V`), by key, with their data folders' contexts (`C`) and what each shows.
#[cfg(feature = "web-view")]
pub struct Hosted<V, C> {
    pub views: HashMap<String, (V, Content)>,
    pub contexts: HashMap<String, C>,
    /// Frames since each was last asked for: one not asked for a while is closed.
    pub unseen: HashMap<String, u32>,
}

#[cfg(feature = "web-view")]
impl<V, C> Default for Hosted<V, C> {
    fn default() -> Hosted<V, C> {
        Hosted { views: HashMap::new(), contexts: HashMap::new(), unseen: HashMap::new() }
    }
}

#[cfg(feature = "web-view")]
impl<V, C> Hosted<V, C> {
    /// The keys no longer asked for after `frames` frames, to close.
    pub fn stale(&mut self, asked: &[Request], frames: u32) -> Vec<String> {
        let mut gone = Vec::new();
        for key in self.views.keys() {
            let count = self.unseen.entry(key.clone()).or_default();
            if asked.iter().any(|r| r.key == *key) {
                *count = 0;
            } else {
                *count += 1;
                if *count > frames {
                    gone.push(key.clone());
                }
            }
        }
        for key in &gone {
            self.views.remove(key);
            self.unseen.remove(key);
        }
        gone
    }
}

/// In a remote browser's screen, where a web view would go: websites show on the computer, whose web view this is.
fn remote_note(ui: &mut Ui, rect: Rect) {
    note(ui, rect, "Websites and HTML previews show on the computer's own screen.");
}

/// Whether a web view can be made here. While that's being found out (once, off the window's thread), and when it
/// can't, a note goes where it would, in `rect`: WebKit aborts the whole app when its helper programs are missing.
fn web_view_ready(ui: &mut Ui, rect: Rect) -> bool {
    match web_view_problem() {
        Checked::Fine => true,
        Checked::Pending => {
            note(ui, rect, "Starting the web view…");
            ui.request_repaint_after(0.1);
            false
        }
        Checked::Problem(problem) => {
            note(ui, rect, &problem);
            false
        }
    }
}

/// What's known of whether this computer can show a web view.
#[derive(Clone, Debug, PartialEq)]
enum Checked {
    Pending,
    Fine,
    Problem(String),
}

static WEB_VIEW_PROBLEM: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
static CHECK_STARTED: std::sync::Once = std::sync::Once::new();

#[cfg(test)]
thread_local! {
    /// A test's answer in place of this computer's: web views can be made, unless a test says otherwise.
    static PLAYED_PROBLEM: std::cell::RefCell<Option<Option<String>>> = const { std::cell::RefCell::new(Some(None)) };
}

/// Whether a web view can be made here, found out once on a thread of its own (it reads the WebKit library).
fn web_view_problem() -> Checked {
    #[cfg(test)]
    if let Some(played) = PLAYED_PROBLEM.with(|p| p.borrow().clone()) {
        return played.map_or(Checked::Fine, Checked::Problem);
    }
    if let Some(known) = WEB_VIEW_PROBLEM.get() {
        return known.clone().map_or(Checked::Fine, Checked::Problem);
    }
    CHECK_STARTED.call_once(|| {
        start_check(&WEB_VIEW_PROBLEM, |check| std::thread::Builder::new().name(String::from("web view check")).spawn(check).map(drop));
    });
    Checked::Pending
}

/// Starts the check on a thread `spawn` makes, its answer kept in `known`. A check that fails to finish, or to
/// start, says nothing is wrong: the web view is made as before (2026-12-09: a thread that couldn't start left
/// "Starting the web view…" shown for good).
fn start_check(known: &'static std::sync::OnceLock<Option<String>>, spawn: impl FnOnce(Box<dyn FnOnce() + Send>) -> std::io::Result<()>) {
    let check = Box::new(move || {
        let found = std::panic::catch_unwind(crate::webkit_check::webkit_problem).unwrap_or(None);
        let _ = known.set(found);
    });
    if spawn(check).is_err() {
        let _ = known.set(None);
    }
}

/// `text` where a web view would go, in `rect`.
fn note(ui: &mut Ui, rect: Rect, text: &str) {
    let g = ui.layout_text(text, ui.theme().text_size, Some(rect.width() - 24.0));
    let ink = ui.theme().weak_text;
    ui.selectable_galley(rect.center() - g.size * 0.5, &g, ink, fabric_ui::Role::Label, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// When no thread can start for the check, it counts as found nothing wrong, rather than leaving the web view
    /// starting for good.
    #[test]
    fn a_check_that_cannot_start_lets_the_web_view_be_made() {
        static KNOWN: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
        start_check(&KNOWN, |_| Err(std::io::Error::other("no threads left")));
        assert_eq!(KNOWN.get(), Some(&None));
    }

    #[test]
    fn an_html_preview_loads_nothing_from_elsewhere() {
        let meta = "<meta http-equiv=\"Content-Security-Policy\"";
        let sealed = sealed_html("<!DOCTYPE html><HTML><Head lang=\"en\"><title>x</title></head><body><img src=\"http://192.168.1.1/a.png\"></body></HTML>");
        assert!(sealed.starts_with(&format!("<!DOCTYPE html>{meta}")), "after the doctype only: {sealed}");
        assert!(sealed.contains("default-src 'none'"));
        let bare = sealed_html("<header>x</header><p>hi</p><link rel=stylesheet href=https://example.com/a.css>");
        assert!(bare.starts_with(meta), "{bare}");
    }

    /// A `<head>` in a comment, or after content that has already opened the body, never gets the policy put after
    /// what could load: it always comes first.
    #[test]
    fn an_html_previews_policy_comes_before_anything_that_could_load() {
        let meta = "<meta http-equiv=\"Content-Security-Policy\"";
        let commented = sealed_html("<!--<head>--><img src=\"http://192.168.1.1/a.png\">");
        assert!(commented.starts_with(meta), "{commented}");
        let body_first = sealed_html("<img src=\"http://192.168.1.1/a.png\"><head><title>x</title></head>");
        assert!(body_first.starts_with(meta), "{body_first}");
        let doctype_then_comment = sealed_html("\n<!doctype html>\n<!--<head>--><img src=x>");
        assert!(doctype_then_comment.starts_with(&format!("\n<!doctype html>{meta}")), "{doctype_then_comment}");
    }

    #[test]
    fn on_a_browsers_screen_a_website_is_a_note_and_no_web_view() {
        std::thread::spawn(|| {
            crate::remote_screens::testing_mark_remote();
            let sites = std::rc::Rc::new(std::cell::RefCell::new(Sites::default()));
            let drawn = sites.clone();
            let mut harness = fabric_ui::Harness::new(move |ui| {
                drawn.borrow_mut().ui(ui, "k", "https://example.com", 200.0, "", &mut crate::site_logins::SiteLogins::for_test());
            });
            harness.step();
            assert!(harness.query(fabric_ui::Role::Label, "Websites and HTML previews show on the computer's own screen.").is_some());
            assert!(sites.borrow_mut().take().0.is_empty(), "no web view asked for");
        })
        .join()
        .unwrap();
    }

    /// An AppImage made on Ubuntu, run on Arch: its WebKit starts its helpers from a folder that isn't there, and making
    /// a web view aborted the app (a video or HTML previewed in Files or the Git Controller). A note goes in its place.
    #[test]
    fn without_webkits_helpers_a_note_shows_and_no_web_view_is_made() {
        let dir = tempfile::tempdir().unwrap();
        let helpers = dir.path().join("lib/x86_64-linux-gnu/webkit2gtk-4.1");
        let problem = crate::webkit_check::missing_helpers(&helpers).expect("helpers missing");
        assert!(problem.contains("WebKitNetworkProcess and WebKitWebProcess") && problem.contains(&helpers.display().to_string()), "{problem}");
        PLAYED_PROBLEM.with(|p| *p.borrow_mut() = Some(Some(problem.clone())));
        let sites = std::rc::Rc::new(std::cell::RefCell::new(Sites::default()));
        let drawn = sites.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let mut sites = drawn.borrow_mut();
            sites.html_ui(ui, "git:clip.mp4", "<video></video>", 200.0, "previews");
            sites.ui(ui, "dev", "http://localhost:3000", 200.0, "repo/default", &mut crate::site_logins::SiteLogins::for_test());
        });
        harness.set_size(vec2(600.0, 800.0)).step();
        assert!(sites.borrow_mut().take().0.is_empty(), "no web view asked for");
        assert_eq!(harness.all(fabric_ui::Role::Label).iter().filter(|l| l.label == problem).count(), 2, "{}", harness.tree().dump());
        // Once it's known they're there, the web views are asked for
        PLAYED_PROBLEM.with(|p| *p.borrow_mut() = Some(None));
        harness.step();
        assert_eq!(sites.borrow_mut().take().0.len(), 2);
    }

    /// A website keeps the cookies its sign-in on another site sets; an HTML preview keeps none.
    #[test]
    fn a_website_keeps_cookies_from_the_sites_it_signs_in_through() {
        assert!(keeps_cross_site_cookies(&Content::Url(String::from("https://www.stoicdreams.com/signin"))));
        assert!(!keeps_cross_site_cookies(&Content::Html(Arc::from("<p>x</p>"))));
    }

    #[test]
    fn only_web_pages_are_shown_and_addresses_typed_are_made_whole() {
        assert!(allowed("https://example.com") && allowed("HTTP://localhost:3000") && allowed("about:blank"));
        assert!(!allowed("file:///etc/passwd") && !allowed("taskproxy://localhost/") && !allowed("javascript:alert(1)"));
        assert_eq!(normalize("example.com").as_deref(), Some("https://example.com"));
        assert_eq!(normalize("localhost:3000/x").as_deref(), Some("http://localhost:3000/x"));
        assert_eq!(normalize("file:///etc"), None);
        assert_eq!(normalize("two words"), None);
        assert_eq!(normalize("javascript:alert(1)"), None);
        assert_eq!(normalize("data:text/html,hi"), None);
        assert_eq!(normalize("[::1]:8080").as_deref(), Some("http://[::1]:8080"));
        let settings = block_settings("url: http://localhost:3000\nheight: 600\nnot a setting");
        assert_eq!(settings.get("url").map(String::as_str), Some("http://localhost:3000"));
        assert_eq!(settings.get("height").map(String::as_str), Some("600"));
    }

    /// Only a site on this computer itself may show with a certificate nothing vouches for: never one whose address
    /// only looks like it, or one elsewhere on the network.
    #[test]
    fn only_this_computers_own_sites_may_use_a_certificate_of_their_own() {
        for (url, host) in [("https://localhost:6082/", "localhost"), ("https://LOCALHOST/x", "localhost"), ("https://admin.localhost:5001/", "admin.localhost"), ("https://127.0.0.1:8443/", "127.0.0.1"), ("https://[::1]:8443/", "[::1]")] {
            assert_eq!(own_host(url).as_deref(), Some(host), "{url}");
        }
        for url in ["https://localhost.example.com/", "https://notlocalhost/", "https://localhost@example.com/", "https://example.com/?https://localhost/", "https://192.168.1.10/", "https://10.0.0.1/", "https://0.0.0.0/", "http://localhost:3000/", "localhost:3000", ""] {
            assert_eq!(own_host(url), None, "{url}");
        }
    }

    /// A `web:` block's title is its address, then a height in px or vh after the last colon; a last part with no unit
    /// is the address's port, and an address that isn't a web page's gives nothing.
    #[test]
    fn a_web_blocks_title_gives_its_address_and_height() {
        assert_eq!(web_block("https://google.com:80vh"), Some((String::from("https://google.com"), Some(Height::Vh(80.0)))));
        assert_eq!(web_block("http://localhost:3000/admin:600px"), Some((String::from("http://localhost:3000/admin"), Some(Height::Px(600.0)))));
        assert_eq!(web_block("http://localhost:3000"), Some((String::from("http://localhost:3000"), None)));
        assert_eq!(web_block(" example.com/docs "), Some((String::from("https://example.com/docs"), None)));
        assert_eq!(web_block("localhost:5173:40VH"), Some((String::from("http://localhost:5173"), Some(Height::Vh(40.0)))));
        assert_eq!(web_block(""), None);
        assert_eq!(web_block("file:///etc/passwd:80vh"), None);
        assert_eq!(web_block("javascript:alert(1)"), None);
        assert_eq!(web_block("about:blank"), None);
        assert_eq!(Height::parse("600", true), Some(Height::Px(600.0)));
        assert_eq!(Height::parse("600", false), None);
        assert_eq!(Height::parse("-5vh", false), None);
    }

    /// vh is a share of the window's height; every height is kept between room to show something and the window.
    #[test]
    fn a_height_in_vh_is_a_share_of_the_window() {
        assert_eq!(Height::Vh(50.0).points(900.0), 450.0);
        assert_eq!(Height::Vh(500.0).points(900.0), 900.0);
        assert_eq!(Height::Vh(1.0).points(900.0), 160.0);
        assert_eq!(Height::Px(600.0).points(900.0), 600.0);
        assert_eq!(Height::Px(9000.0).points(900.0), 2000.0);
    }

    /// Dragging the edge under a site sizes it by as much as the pointer goes, no shorter than shows something and no
    /// further down than the page shows; let go, it's left so. The keys move it too, and a double-click puts it back.
    #[test]
    fn the_edge_under_a_site_sizes_it() {
        let sites = std::rc::Rc::new(std::cell::RefCell::new(Sites::default()));
        let height = std::rc::Rc::new(std::cell::Cell::new(200.0));
        let done = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let (drawn, tall, kept) = (sites.clone(), height.clone(), done.clone());
        let mut harness = fabric_ui::Harness::new(move |ui| match drawn.borrow_mut().ui(ui, "dev", "http://localhost:3000", tall.get(), "repo/default", &mut crate::site_logins::SiteLogins::for_test()) {
            Some(Resize::To(to)) => tall.set(to),
            Some(Resize::Done(to)) => {
                tall.set(to);
                kept.borrow_mut().push(to);
            }
            Some(Resize::Reset) => tall.set(200.0),
            None => {}
        });
        harness.set_size(vec2(600.0, 600.0)).step();
        let asked = || sites.borrow_mut().take().0.last().map(|r| r.rect.height());
        harness.drag(fabric_ui::Role::Splitter, "Website height", vec2(0.0, 100.0)).steps(2);
        assert_eq!((height.get(), asked()), (300.0, Some(300.0)), "its web view is as tall");
        assert_eq!(*done.borrow(), vec![300.0], "kept once, when it's let go");
        harness.drag(fabric_ui::Role::Splitter, "Website height", vec2(0.0, -290.0)).steps(2);
        assert_eq!(height.get(), LEAST_HEIGHT);
        // Dragged past the window's bottom, it all still shows
        harness.drag(fabric_ui::Role::Splitter, "Website height", vec2(0.0, 900.0)).steps(2);
        assert!(height.get() > 400.0 && height.get() < 600.0, "{}", height.get());
        sites.borrow_mut().take();
        harness.step();
        assert_eq!(asked(), Some(height.get()), "and its web view with it");
        harness.pass_time(2.0).double_click(fabric_ui::Role::Splitter, "Website height").steps(2);
        assert_eq!(height.get(), 200.0);
        harness.focus(fabric_ui::Role::Splitter, "Website height").press(fabric_ui::Key::Down).step();
        assert_eq!(height.get(), 220.0, "the keys move it");
    }

    type Shown = (std::rc::Rc<std::cell::RefCell<Sites>>, fabric_ui::Harness<'static>);

    /// A site at `http://localhost:3000/` with its bar, drawn once.
    fn shown_site() -> Shown {
        let sites = std::rc::Rc::new(std::cell::RefCell::new(Sites::default()));
        let drawn = sites.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui, "dev", "http://localhost:3000/", 200.0, "repo/default", &mut crate::site_logins::SiteLogins::for_test());
        });
        harness.set_size(vec2(600.0, 400.0)).step();
        (sites, harness)
    }

    fn told(sites: &std::cell::RefCell<Sites>, event: SiteEvent) {
        sites.borrow().events.lock().unwrap().push((String::from("dev"), event));
    }

    fn address(harness: &fabric_ui::Harness<'_>) -> String {
        harness.get(fabric_ui::Role::TextInput, "Address").value.clone().unwrap_or_default()
    }

    /// Enter in the address goes to it (2026-12-23: the field took the Enter, and nothing happened).
    #[test]
    fn enter_in_the_address_goes_to_it() {
        let (sites, mut harness) = shown_site();
        sites.borrow_mut().take();
        harness.focus(fabric_ui::Role::TextInput, "Address");
        harness.type_text("http://localhost:3000/games/gloop").step();
        assert!(sites.borrow_mut().take().1.is_empty(), "not before Enter");
        harness.press(fabric_ui::Key::Enter).steps(2);
        assert_eq!(sites.borrow_mut().take().1, vec![(String::from("dev"), Command::Load(String::from("http://localhost:3000/games/gloop")))]);
        assert_eq!(address(&harness), "http://localhost:3000/games/gloop");
    }

    /// The address follows a site that changes its pages itself, with nothing loaded (2026-12-23: it stayed at the
    /// first page), and never takes another site's before its page is there.
    #[test]
    fn the_address_follows_a_site_that_changes_its_own_pages() {
        let (sites, mut harness) = shown_site();
        told(&sites, SiteEvent::Moved(String::from("http://localhost:3000/games/puddles")));
        harness.steps(2);
        assert_eq!(address(&harness), "http://localhost:3000/games/puddles");
        for other in ["https://bank.example.com/", "http://localhost:4000/", "https://localhost:3000/", "about:blank"] {
            told(&sites, SiteEvent::Moved(String::from(other)));
            harness.steps(2);
            assert_eq!(sites.borrow().states["dev"].url, "http://localhost:3000/games/puddles", "{other}");
        }
        told(&sites, SiteEvent::Loading(String::from("https://bank.example.com/")));
        harness.steps(2);
        assert_eq!(address(&harness), "https://bank.example.com/");
    }

    /// An address being typed isn't replaced by the page going elsewhere, until its typing has stopped a while.
    #[test]
    fn an_address_being_typed_is_kept_a_while() {
        let (sites, mut harness) = shown_site();
        harness.focus(fabric_ui::Role::TextInput, "Address");
        harness.type_text("example.com").step();
        told(&sites, SiteEvent::Moved(String::from("http://localhost:3000/next")));
        harness.steps(2);
        assert_eq!(address(&harness), "example.com");
        harness.pass_time(TYPING + 1.0).steps(2);
        assert_eq!(address(&harness), "http://localhost:3000/next");
    }

    /// A window that looks at its web views' addresses tells each once as it changes, and again for one made anew.
    #[test]
    fn addresses_looked_at_are_told_as_they_change() {
        let mut addresses = Addresses::default();
        let at = |key: &str, url: &str| (String::from(key), String::from(url));
        let moved = |key: &str, url: &str| (String::from(key), SiteEvent::Moved(String::from(url)));
        assert_eq!(addresses.changed(vec![at("a", "1"), at("b", "1")]), vec![moved("a", "1"), moved("b", "1")]);
        assert!(addresses.changed(vec![at("a", "1"), at("b", "1")]).is_empty());
        assert_eq!(addresses.changed(vec![at("a", "2")]), vec![moved("a", "2")]);
        assert_eq!(addresses.changed(vec![at("a", "2"), at("b", "1")]), vec![moved("b", "1")]);
    }

    /// Reset loads the block's own address, wherever the site has gone since.
    #[test]
    fn reset_goes_back_to_the_blocks_own_address() {
        let sites = std::rc::Rc::new(std::cell::RefCell::new(Sites::default()));
        let drawn = sites.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui, "docs", "https://example.com/docs", 200.0, "repo/default", &mut crate::site_logins::SiteLogins::for_test());
        });
        harness.set_size(vec2(600.0, 400.0)).step();
        sites.borrow().events.lock().unwrap().push((String::from("docs"), SiteEvent::Loaded(String::from("https://elsewhere.example.org/"))));
        harness.step();
        sites.borrow_mut().take();
        harness.click(fabric_ui::Role::Button, "Reset").step();
        assert_eq!(sites.borrow_mut().take().1, vec![(String::from("docs"), Command::Load(String::from("https://example.com/docs")))]);
        assert_eq!(sites.borrow().states["docs"].address, "https://example.com/docs");
    }

    /// The button after the address is all on the page, to be clicked: the address takes only the rest of the row.
    #[test]
    fn the_button_that_opens_a_site_in_the_browser_is_on_the_page() {
        let sites = std::rc::Rc::new(std::cell::RefCell::new(Sites::default()));
        let drawn = sites.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui, "docs", "https://example.com/docs", 200.0, "repo/default", &mut crate::site_logins::SiteLogins::for_test());
        });
        harness.set_size(vec2(600.0, 400.0)).step();
        let button = harness.get(fabric_ui::Role::Button, "Open in the browser").rect;
        assert!(button.max.x <= 600.0, "{button:?}");
        let field = harness.get(fabric_ui::Role::TextInput, "Address").rect;
        assert!(field.width() > 0.0 && field.max.x <= button.min.x, "{field:?} {button:?}");
        harness.click(fabric_ui::Role::Button, "Open in the browser").step();
        assert_eq!(sites.borrow().open, vec![String::from("https://example.com/docs")]);
    }

    #[test]
    fn data_folders_are_kept_apart_by_project_and_environment() {
        let a = folder_safe("/home/me/repo");
        assert!(a.starts_with("repo-") && a != folder_safe("/other/repo"));
        assert_eq!(data_folder(Path::new("/d"), "repo-1/default"), PathBuf::from("/d/site-data/repo-1/default"));
    }

    #[test]
    fn a_site_asks_for_its_web_view_only_while_it_all_shows_and_says_what_it_did() {
        let sites = std::rc::Rc::new(std::cell::RefCell::new(Sites::default()));
        let drawn = sites.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            drawn.borrow_mut().ui(ui, "dev", "http://localhost:3000", 200.0, "repo/default", &mut crate::site_logins::SiteLogins::for_test());
        });
        harness.set_size(vec2(600.0, 400.0)).step();
        let (requests, _) = sites.borrow_mut().take();
        assert_eq!(requests.len(), 1);
        assert_eq!(requests[0].content, Content::Url(String::from("http://localhost:3000")));
        harness.click(fabric_ui::Role::Button, "Reload").step();
        assert_eq!(sites.borrow_mut().take().1, vec![(String::from("dev"), Command::Reload)]);
        sites.borrow().events.lock().unwrap().push((String::from("dev"), SiteEvent::Loaded(String::from("http://localhost:3000/about"))));
        harness.step();
        assert_eq!(sites.borrow().states["dev"].address, "http://localhost:3000/about");
        // Too short a window to show all of it: no web view (it would cover what's round it)
        harness.set_size(vec2(600.0, 120.0)).step();
        sites.borrow_mut().requests.clear();
        harness.step();
        assert!(sites.borrow_mut().take().0.is_empty());
    }

    /// Two pages in panes side by side tell their websites' events to one place: each takes only its own.
    #[test]
    fn sites_sharing_one_place_for_events_take_only_their_own() {
        let (mut a, mut b) = (Sites::default(), Sites::default());
        b.events = a.events.clone();
        a.states.insert(String::from("a#0"), SiteState::default());
        b.states.insert(String::from("b#0"), SiteState::default());
        a.events.lock().unwrap().extend([(String::from("b#0"), SiteEvent::Title(String::from("B"))), (String::from("a#0"), SiteEvent::Title(String::from("A")))]);
        a.take_events();
        b.take_events();
        assert_eq!((a.states["a#0"].title.as_str(), b.states["b#0"].title.as_str()), ("A", "B"));
        assert!(a.events.lock().unwrap().is_empty());
    }

    /// A website is hidden where web views are over all the window draws while a menu, dialog or drawer covers part of
    /// it, and shown on under what only passes over it: the Help bubble's page-wide area takes the pointer on the
    /// bubble alone.
    #[test]
    fn a_website_is_covered_by_what_opens_over_it() {
        let at = |x: f32, y: f32, w: f32, h: f32| Rect::from_min_size(vec2(x, y), vec2(w, h));
        let site = at(100.0, 100.0, 400.0, 300.0);
        assert!(!covered(site, &[]));
        assert!(covered(site, &[(at(450.0, 80.0, 200.0, 100.0), None)]), "a menu over its corner");
        assert!(!covered(site, &[(at(100.0, 40.0, 200.0, 60.0), None)]), "one that ends where it starts");
        let page = at(0.0, 0.0, 1000.0, 800.0);
        assert!(!covered(site, &[(page, Some(vec![at(700.0, 600.0, 60.0, 60.0)]))]));
        assert!(covered(site, &[(page, Some(vec![at(460.0, 360.0, 60.0, 60.0)]))]));
    }
}
