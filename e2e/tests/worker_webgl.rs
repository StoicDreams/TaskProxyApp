//! A website that draws with WebGL2 from a worker, as games do, in a web view of this computer's WebKit set up as the
//! native app sets it up. Its window opens on a headless display of its own, never the desktop. (One test: GTK is one
//! thread's.)
#![cfg(target_os = "linux")]

use gtk::prelude::*;
use std::cell::RefCell;
use std::io::{Read, Write};
use std::rc::Rc;
use std::time::{Duration, Instant};
use taskproxy_e2e::GUARD;
use wry::{WebViewBuilderExtUnix, WebViewExtUnix};

#[allow(dead_code)]
#[path = "../../native/src/webkit_check.rs"]
mod webkit_check;
#[path = "../../native/src/webkit_webgl.rs"]
mod webkit_webgl;

/// The page's title becomes what its worker drew and read back, or why it couldn't.
const PAGE: &str = "<!doctype html><canvas id=c width=100 height=100></canvas><script>const w=new Worker('/worker.js');w.onmessage=e=>document.title=e.data;w.onerror=e=>document.title='error '+e.message;const o=c.transferControlToOffscreen();w.postMessage(o,[o])</script>";
const WORKER: &str = "onmessage=e=>{const g=e.data.getContext('webgl2');if(!g)return postMessage('no WebGL2');requestAnimationFrame(()=>{g.clearColor(0,1,0,1);g.clear(g.COLOR_BUFFER_BIT);const p=new Uint8Array(4);g.readPixels(0,0,1,1,g.RGBA,g.UNSIGNED_BYTE,p);postMessage('drew '+p)})}";

/// Serves the page and its worker on this computer, and gives the site's address.
fn serve() -> String {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let site = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut asked = [0; 4096];
            let n = stream.read(&mut asked).unwrap_or(0);
            let (kind, body) = if asked[..n].starts_with(b"GET /worker.js") { ("text/javascript", WORKER) } else { ("text/html", PAGE) };
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    site
}

#[test]
fn a_website_draws_with_webgl2_from_a_worker() {
    taskproxy_e2e::private_display();
    gtk::init().expect("GTK starts");
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    let at = gtk::Fixed::new();
    window.add(&at);
    window.set_default_size(400, 300);
    window.show_all();
    let title: Rc<RefCell<String>> = Rc::default();
    let told = title.clone();
    let view = wry::WebViewBuilder::new()
        .with_bounds(wry::Rect { position: wry::dpi::LogicalPosition::new(0, 0).into(), size: wry::dpi::LogicalSize::new(400, 300).into() })
        .with_document_title_changed_handler(move |title| *told.borrow_mut() = title)
        .build_gtk(&at)
        .expect("a web view");
    // (As the app does: WebKit reads these settings as a page loads, so they come before the address)
    webkit_webgl::allow_in_workers(&view.webview());
    view.load_url(&serve()).unwrap();
    let start = Instant::now();
    loop {
        while gtk::events_pending() {
            gtk::main_iteration();
        }
        let title = title.borrow().clone();
        if title.starts_with("drew") || title.starts_with("no ") || title.starts_with("error") {
            assert_eq!(title, "drew 0,255,0,255");
            return;
        }
        assert!(start.elapsed() < GUARD, "the worker never answered (title {title:?})");
        std::thread::sleep(Duration::from_millis(5));
    }
}
