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
    /// An HTML file's text, with no scripts.
    Html(String),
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
}

/// What a web view did.
#[derive(Clone, Debug, PartialEq)]
pub enum SiteEvent {
    Loading(String),
    Loaded(String),
    Title(String),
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
}

/// Whether an address may be shown in a site view: web pages only.
pub fn allowed(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("https://") || lower.starts_with("http://") || lower == "about:blank"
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
    let local = t.starts_with("localhost") || t.starts_with("127.") || t.starts_with("[::1]");
    Some(format!("{}://{t}", if local { "http" } else { "https" }))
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
    let project = taskproxy::shell_view::open_project(app).map(|p| p.path).unwrap_or_default();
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
pub fn data_folder(data_dir: &Path, name: &str) -> PathBuf {
    let mut path = data_dir.join("site-data");
    for part in name.split('/') {
        path.push(part);
    }
    path
}

/// The sites a screen shows: their chrome's state, the web views wanted this frame, and what was asked of them.
#[derive(Default)]
pub struct Sites {
    pub states: HashMap<String, SiteState>,
    pub requests: Vec<Request>,
    pub commands: Vec<(String, Command)>,
    /// What the web views did, by key, from the window.
    pub events: Arc<Mutex<Vec<(String, SiteEvent)>>>,
    /// Addresses to open in the system's browser.
    pub open: Vec<String>,
}

impl Sites {
    fn take_events(&mut self) {
        let events = self.events.lock().map(|mut e| std::mem::take(&mut *e)).unwrap_or_default();
        for (key, event) in events {
            let state = self.states.entry(key).or_default();
            match event {
                SiteEvent::Loading(url) => {
                    state.loading = true;
                    state.url = url.clone();
                    state.address = url;
                }
                SiteEvent::Loaded(url) => {
                    state.loading = false;
                    state.url = url.clone();
                    state.address = url;
                }
                SiteEvent::Title(title) => state.title = title,
            }
        }
    }

    /// A website `height` tall, starting at `start`, with its chrome above it; its web view goes where it shows.
    pub fn ui(&mut self, ui: &mut Ui, key: &str, start: &str, height: f32, data: &str) {
        self.take_events();
        let state = self.states.entry(key.to_string()).or_insert_with(|| SiteState { address: start.to_string(), url: start.to_string(), ..SiteState::default() }).clone();
        let mut command = None;
        ui.horizontal(|ui| {
            if crate::icons::button(ui, "arrow-left", 26.0, "Back").clicked() {
                command = Some(Command::Back);
            }
            if crate::icons::button(ui, "arrow-right", 26.0, "Forward").clicked() {
                command = Some(Command::Forward);
            }
            if crate::icons::button(ui, if state.loading { "hourglass" } else { "refresh" }, 26.0, "Reload").clicked() {
                command = Some(Command::Reload);
            }
            let mut address = state.address.clone();
            let field = ui.text_edit(&mut address, "Address");
            if field.changed() {
                self.states.entry(key.to_string()).or_default().address = address.clone();
            }
            if field.has_focus && ui.consume_plain_key(fabric_ui::Key::Enter)
                && let Some(url) = normalize(&address)
            {
                command = Some(Command::Load(url));
            }
            if crate::icons::button(ui, "arrow-up-right-from-square", 26.0, "Open in the browser").clicked() && allowed(&state.url) {
                self.open.push(state.url.clone());
            }
        });
        if !state.title.is_empty() {
            ui.small(&state.title);
        }
        if let Some(command) = command {
            if let Command::Load(url) = &command {
                let s = self.states.entry(key.to_string()).or_default();
                s.url = url.clone();
                s.address = url.clone();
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
    }

    /// An HTML file's preview: its text drawn by the web view with no scripts, `height` tall.
    pub fn html_ui(&mut self, ui: &mut Ui, key: &str, html: &str, height: f32, data: &str) {
        self.take_events();
        let width = ui.available_width();
        let rect = ui.allocate(vec2(width, height));
        let shown = rect.intersect(&ui.clip_rect());
        if crate::remote_screens::is_remote() {
            remote_note(ui, rect);
        } else if !web_view_ready(ui, rect) {
            // (A note says why, where it would go)
        } else if (shown.height() - rect.height()).abs() < 0.5 && shown.width() > 1.0 {
            self.want(Request { key: key.to_string(), content: Content::Html(html.to_string()), rect, data: data.to_string() });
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
pub fn builder<'a>(context: &'a mut wry::WebContext, key: &str, content: &Content, events: Arc<Mutex<Vec<(String, SiteEvent)>>>, wake: Arc<dyn Fn() + Send + Sync>) -> wry::WebViewBuilder<'a> {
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
        Content::Url(url) => builder.with_url(if allowed(url) { url.as_str() } else { "about:blank" }),
        Content::Html(html) => builder.with_javascript_disabled().with_html(html.as_str()),
    }
}

/// Runs a command on a web view.
pub fn run(view: &wry::WebView, command: &Command) {
    let _ = match command {
        Command::Load(url) if allowed(url) => view.load_url(url),
        Command::Load(_) => Ok(()),
        Command::Back => view.go_back(),
        Command::Forward => view.go_forward(),
        Command::Reload => view.reload(),
    };
}

/// The web views a window holds, by key, with their data folders' contexts and what each shows.
pub struct Hosted<V> {
    pub views: HashMap<String, (V, Content)>,
    pub contexts: HashMap<String, wry::WebContext>,
    /// Frames since each was last asked for: one not asked for a while is closed.
    pub unseen: HashMap<String, u32>,
}

impl<V> Default for Hosted<V> {
    fn default() -> Hosted<V> {
        Hosted { views: HashMap::new(), contexts: HashMap::new(), unseen: HashMap::new() }
    }
}

impl<V> Hosted<V> {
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
        let _ = std::thread::Builder::new().name(String::from("web view check")).spawn(|| {
            // (A check that fails to finish says nothing is wrong: the web view is made as before)
            let found = std::panic::catch_unwind(webkit_problem).unwrap_or(None);
            let _ = WEB_VIEW_PROBLEM.set(found);
        });
    });
    Checked::Pending
}

/// Why WebKit can't start a web view in this process: its helper programs (WebKitNetworkProcess, WebKitWebProcess)
/// aren't where the WebKit library loaded here starts them from. An AppImage made on another distribution kept the
/// path of the computer it was made on, and WebKit aborted the app the first time it made a web view.
#[cfg(target_os = "linux")]
fn webkit_problem() -> Option<String> {
    let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
    let library = maps.lines().filter_map(|line| line.split_whitespace().nth(5)).find(|path| path.rsplit('/').next().is_some_and(|name| name.starts_with("libwebkit2gtk-")))?;
    problem_with(Path::new(library), &std::env::current_dir().ok()?)
}

#[cfg(not(target_os = "linux"))]
fn webkit_problem() -> Option<String> {
    None
}

/// Why the WebKit `library` can't start a web view from `working` (the folder the app runs in), when it can't.
fn problem_with(library: &Path, working: &Path) -> Option<String> {
    let bytes = std::fs::read(library).ok()?;
    let folder = helpers_folder(&bytes)?;
    // (A relative folder, as the AppImage's is, is found from where the app runs: AppRun starts it in $APPDIR/usr)
    missing_helpers(&working.join(&folder))
}

/// The folder a WebKitGTK library starts its helper programs from, as written into it: a string of its own ending in
/// `/webkit2gtk-4.1` (or 4.0).
fn helpers_folder(library: &[u8]) -> Option<String> {
    for ending in [&b"/webkit2gtk-4.1\0"[..], &b"/webkit2gtk-4.0\0"[..]] {
        let mut from = 0;
        while let Some(at) = library[from..].windows(ending.len()).position(|w| w == ending).map(|at| from + at) {
            let start = library[..at].iter().rposition(|b| *b == 0).map_or(0, |zero| zero + 1);
            let path = &library[start..at + ending.len() - 1];
            if path.first().is_some_and(|b| *b == b'/' || *b == b'.') && path.iter().all(|b| b.is_ascii_graphic()) {
                return String::from_utf8(path.to_vec()).ok();
            }
            from = at + 1;
        }
    }
    None
}

/// What's missing of WebKit's helper programs in `folder`, as a note for where a web view would go.
fn missing_helpers(folder: &Path) -> Option<String> {
    let missing: Vec<&str> = ["WebKitNetworkProcess", "WebKitWebProcess"].into_iter().filter(|helper| !folder.join(helper).is_file()).collect();
    (!missing.is_empty()).then(|| format!("Websites and previews can't be shown here: WebKit's {} isn't in {}. Installing Task Proxy's .deb, or a newer AppImage, puts it there.", missing.join(" and "), folder.display()))
}

/// `text` where a web view would go, in `rect`.
fn note(ui: &mut Ui, rect: Rect, text: &str) {
    let g = ui.layout_text(text, ui.theme().text_size, Some(rect.width() - 24.0));
    let ink = ui.theme().weak_text;
    ui.paint_galley(rect.center() - g.size * 0.5, &g, ink);
    ui.access_node(ui.make_id(("web view note", rect.min.x as i32, rect.min.y as i32)), rect, fabric_ui::Role::Label, text);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_a_browsers_screen_a_website_is_a_note_and_no_web_view() {
        std::thread::spawn(|| {
            crate::remote_screens::testing_mark_remote();
            let sites = std::rc::Rc::new(std::cell::RefCell::new(Sites::default()));
            let drawn = sites.clone();
            let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui, "k", "https://example.com", 200.0, ""));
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
        let problem = missing_helpers(Path::new("/nowhere/lib/x86_64-linux-gnu/webkit2gtk-4.1")).expect("helpers missing");
        assert!(problem.contains("WebKitNetworkProcess and WebKitWebProcess") && problem.contains("/nowhere/lib/x86_64-linux-gnu/webkit2gtk-4.1"), "{problem}");
        PLAYED_PROBLEM.with(|p| *p.borrow_mut() = Some(Some(problem.clone())));
        let sites = std::rc::Rc::new(std::cell::RefCell::new(Sites::default()));
        let drawn = sites.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let mut sites = drawn.borrow_mut();
            sites.html_ui(ui, "git:clip.mp4", "<video></video>", 200.0, "previews");
            sites.ui(ui, "dev", "http://localhost:3000", 200.0, "repo/default");
        });
        harness.set_size(vec2(600.0, 800.0)).step();
        assert!(sites.borrow_mut().take().0.is_empty(), "no web view asked for");
        assert_eq!(harness.all(fabric_ui::Role::Label).iter().filter(|l| l.label == problem).count(), 2, "{}", harness.tree().dump());
        // Once it's known they're there, the web views are asked for
        PLAYED_PROBLEM.with(|p| *p.borrow_mut() = Some(None));
        harness.step();
        assert_eq!(sites.borrow_mut().take().0.len(), 2);
    }

    #[test]
    fn webkits_helper_folder_is_read_from_its_library_and_checked() {
        let library = b"\x7fELF\0junk\0/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/injected-bundle/\0/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1\0more\0";
        assert_eq!(helpers_folder(library).as_deref(), Some("/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1"));
        // (As the AppImage's plugin leaves it: relative, from $APPDIR/usr)
        assert_eq!(helpers_folder(b"\0././/lib/x86_64-linux-gnu/webkit2gtk-4.1\0").as_deref(), Some("././/lib/x86_64-linux-gnu/webkit2gtk-4.1"));
        assert_eq!(helpers_folder(b"\0no folder here\0"), None);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("WebKitNetworkProcess"), b"").unwrap();
        assert!(missing_helpers(dir.path()).is_some_and(|p| p.contains("WebKitWebProcess") && !p.contains("WebKitNetworkProcess and")));
        std::fs::write(dir.path().join("WebKitWebProcess"), b"").unwrap();
        assert_eq!(missing_helpers(dir.path()), None);
        // A library as the AppImage's plugin leaves it, from where AppRun starts the app, and as an AppImage made
        // elsewhere had it (the computer that made it kept its helpers where this one has none)
        let usr = dir.path().join("usr");
        std::fs::create_dir_all(usr.join("lib/webkit2gtk-4.1")).unwrap();
        for helper in ["WebKitNetworkProcess", "WebKitWebProcess"] {
            std::fs::rename(dir.path().join(helper), usr.join("lib/webkit2gtk-4.1").join(helper)).unwrap();
        }
        std::fs::write(usr.join("lib/libwebkit2gtk-4.1.so.0"), b"\0././/lib/webkit2gtk-4.1\0").unwrap();
        assert_eq!(problem_with(&usr.join("lib/libwebkit2gtk-4.1.so.0"), &usr), None);
        assert!(problem_with(&usr.join("lib/libwebkit2gtk-4.1.so.0"), dir.path()).is_some(), "started elsewhere, it can't find them");
        std::fs::write(usr.join("lib/libwebkit2gtk-4.1.so.0"), b"\0/nowhere/lib/x86_64-linux-gnu/webkit2gtk-4.1\0").unwrap();
        assert!(problem_with(&usr.join("lib/libwebkit2gtk-4.1.so.0"), &usr).is_some());
        // This computer's own WebKit, where it's installed, can make web views
        if let Some(system) = ["/usr/lib/libwebkit2gtk-4.1.so.0", "/usr/lib/x86_64-linux-gnu/libwebkit2gtk-4.1.so.0", "/usr/lib64/libwebkit2gtk-4.1.so.0"].into_iter().map(Path::new).find(|p| p.exists()) {
            assert!(helpers_folder(&std::fs::read(system).unwrap()).is_some(), "{}", system.display());
            assert_eq!(problem_with(system, dir.path()), None);
        }
    }

    #[test]
    fn only_web_pages_are_shown_and_addresses_typed_are_made_whole() {
        assert!(allowed("https://example.com") && allowed("HTTP://localhost:3000") && allowed("about:blank"));
        assert!(!allowed("file:///etc/passwd") && !allowed("taskproxy://localhost/") && !allowed("javascript:alert(1)"));
        assert_eq!(normalize("example.com").as_deref(), Some("https://example.com"));
        assert_eq!(normalize("localhost:3000/x").as_deref(), Some("http://localhost:3000/x"));
        assert_eq!(normalize("file:///etc"), None);
        assert_eq!(normalize("two words"), None);
        let settings = block_settings("url: http://localhost:3000\nheight: 600\nnot a setting");
        assert_eq!(settings.get("url").map(String::as_str), Some("http://localhost:3000"));
        assert_eq!(settings.get("height").map(String::as_str), Some("600"));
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
            drawn.borrow_mut().ui(ui, "dev", "http://localhost:3000", 200.0, "repo/default");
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
}

