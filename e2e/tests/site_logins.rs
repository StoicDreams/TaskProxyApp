//! The script that fills a website's login, and reads one typed, run as the native app runs it: by wry, in a web view
//! of this computer's WebKit, on sign-in pages served to it from this computer. Its window opens on a headless
//! display of its own, never the desktop. (One test: GTK is one thread's.)
#![cfg(target_os = "linux")]

use std::cell::RefCell;
use std::io::{Read, Write};
use std::rc::Rc;
use std::time::{Duration, Instant};
use wry::WebViewBuilderExtUnix;
use gtk::prelude::*;
use taskproxy_e2e::GUARD;

const SCRIPT: &str = include_str!("../../native/assets/site_logins.js");

/// The pages, by path. Each keeps what its fields' listeners heard, as a page's framework would take it.
const PAGES: &[(&str, &str)] = &[
    // A newsletter's field first, then the sign-in form, with a field hidden and a search after
    ("/plain", r#"<form><input id=news type=email name=email></form><form><input id=trap name=username style="display:none"><input id=who name=login><input id=pass type=password><input id=code autocomplete=one-time-code></form><input id=search>"#),
    // A change of password: only the current one is the login's
    ("/change", r#"<form><input id=who autocomplete=username><input id=fresh type=password autocomplete=new-password><input id=pass type=password autocomplete="section-a current-password"></form>"#),
    // The name asked for before the password
    ("/name-first", r#"<input id=search name=q><input id=who type=email>"#),
    ("/component", r#"<sign-in></sign-in><script>customElements.define('sign-in',class extends HTMLElement{connectedCallback(){this.attachShadow({mode:'open'}).innerHTML='<input id=who name=user><input id=pass type=password>'}})</script>"#),
    // The password shown as text by the page's eye button
    ("/shown", r#"<form><input id=who type=text><input id=pass type=text autocomplete=current-password></form>"#),
    ("/none", "<p>Nothing to sign in to.</p><input id=search name=q>"),
];
const LISTENS: &str = "<script>window.heard=[];for(const e of ['input','change'])addEventListener(e,x=>{const t=x.composedPath()[0];heard.push(e+' '+t.id+'='+t.value)})</script>";

/// Serves the pages on this computer, and gives the site's address.
fn serve() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let site = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut asked = [0; 4096];
            let n = stream.read(&mut asked).unwrap_or(0);
            let asked = String::from_utf8_lossy(&asked[..n]).into_owned();
            let path = asked.split_whitespace().nth(1).unwrap_or("/");
            let body = PAGES.iter().find(|(p, _)| *p == path).map(|(_, html)| format!("<!doctype html><title>{path}</title>{LISTENS}{html}")).unwrap_or_default();
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    site
}

/// A headless display for this process alone, ended once it is.
fn private_display() {
    use std::os::unix::process::CommandExt;
    let name = format!("taskproxy-e2e-{}", std::process::id());
    let runtime = std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR, where a display's socket goes"));
    let watched = format!("dbus-run-session -- kwin_wayland --virtual --socket {name} --width 1280 --height 800 --no-lockscreen --no-global-shortcuts & while kill -0 {} 2>/dev/null; do sleep 1; done; kill 0", std::process::id());
    let null = std::process::Stdio::null;
    // (Never waited for: it outlives this process to end the display after it)
    #[allow(clippy::zombie_processes)]
    std::process::Command::new("sh").args(["-c", &watched]).process_group(0).env_remove("WAYLAND_DISPLAY").env_remove("DISPLAY").stdin(null()).stdout(null()).stderr(null()).spawn().expect("sh");
    let start = Instant::now();
    while !runtime.join(&name).exists() {
        assert!(start.elapsed() < GUARD, "No headless display: these tests need KWin (kwin_wayland), so nothing shows on the desktop.");
        std::thread::sleep(Duration::from_millis(50));
    }
    // SAFETY: the process's one test, before anything that reads the environment on another thread
    unsafe {
        std::env::set_var("WAYLAND_DISPLAY", name);
        std::env::set_var("GDK_BACKEND", "wayland");
        std::env::remove_var("DISPLAY");
    }
}

/// Runs the main loop until `done` gives something.
fn wait<T>(what: &str, done: impl Fn() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        while gtk::events_pending() {
            gtk::main_iteration();
        }
        if let Some(got) = done() {
            return got;
        }
        assert!(start.elapsed() < GUARD, "never: {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

struct Page {
    view: wry::WebView,
    loaded: Rc<RefCell<Option<String>>>,
    site: String,
}

impl Page {
    fn open(&self, path: &str) {
        self.loaded.borrow_mut().take();
        let url = format!("{}{path}", self.site);
        self.view.load_url(&url).unwrap();
        wait(path, || self.loaded.borrow().clone().filter(|at| *at == url));
    }

    fn run(&self, script: &str) -> String {
        let answer = std::sync::Arc::new(std::sync::Mutex::new(None));
        let to = answer.clone();
        self.view.evaluate_script_with_callback(script, move |text| *to.lock().unwrap() = Some(text)).unwrap();
        wait("an answer", || answer.lock().unwrap().take())
    }

    fn login(&self, how: &str, site: &str, user: &str, password: &str) -> Vec<String> {
        let args: Vec<String> = [how, site, user, password].iter().map(|a| serde_json::Value::from(*a).to_string()).collect();
        let answer = self.run(&format!("({})({})", SCRIPT.trim_end(), args.join(", ")));
        serde_json::from_str(&answer).unwrap_or_else(|_| panic!("answered {answer:?}"))
    }

    /// What the page heard typed since it loaded.
    fn heard(&self) -> Vec<String> {
        serde_json::from_str(&self.run("window.heard")).unwrap()
    }
}

#[test]
fn a_login_is_filled_into_a_sites_sign_in_fields_and_read_back() {
    private_display();
    gtk::init().expect("GTK starts");
    let site = serve();
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    let at = gtk::Fixed::new();
    window.add(&at);
    window.set_default_size(900, 600);
    window.show_all();
    let loaded: Rc<RefCell<Option<String>>> = Rc::default();
    let told = loaded.clone();
    let view = wry::WebViewBuilder::new()
        .with_bounds(wry::Rect { position: wry::dpi::LogicalPosition::new(0, 0).into(), size: wry::dpi::LogicalSize::new(900, 600).into() })
        .with_on_page_load_handler(move |event, url| {
            if matches!(event, wry::PageLoadEvent::Finished) {
                *told.borrow_mut() = Some(url);
            }
        })
        .with_url("about:blank")
        .build_gtk(&at)
        .expect("a web view");
    let page = Page { view, loaded, site: site.clone() };
    // (What would end a script's text, or its string, in a password)
    let (user, password) = ("pat@example.com", "a\"b\\c'd`${e}</script>\u{2028}é");
    let typed = |who: &str, pass: &str| vec![format!("input {who}={user}"), format!("change {who}={user}"), format!("input {pass}={password}"), format!("change {pass}={password}")];

    for path in ["/plain", "/change", "/component", "/shown"] {
        page.open(path);
        assert_eq!(page.login("read", &site, "", ""), ["typed", "", ""], "{path}");
        assert_eq!(page.login("fill", &site, user, password), ["filled"], "{path}");
        assert_eq!(page.heard(), typed("who", "pass"), "{path}: those two fields alone, as if typed");
        assert_eq!(page.login("read", &site, "", ""), ["typed", user, password], "{path}");
    }

    page.open("/name-first");
    assert_eq!(page.login("fill", &site, user, password), ["name"]);
    assert_eq!(page.heard(), typed("who", "pass")[..2], "the password goes nowhere until it's asked for");

    page.open("/none");
    assert_eq!(page.login("fill", &site, user, password), ["none"]);
    assert!(page.heard().is_empty());

    // Another site's login: nothing filled, nothing read
    page.open("/plain");
    for other in ["https://example.com", &site.replace("http:", "https:"), "http://127.0.0.1"] {
        assert_eq!(page.login("fill", other, user, password), ["site"], "{other}");
        assert_eq!(page.login("read", other, "", ""), ["site"], "{other}");
    }
    assert!(page.heard().is_empty());
}
