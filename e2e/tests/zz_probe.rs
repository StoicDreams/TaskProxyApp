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
fn probe() {
    taskproxy_e2e::private_display();
    gtk::init().unwrap();
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    let at = gtk::Fixed::new();
    window.add(&at);
    window.set_default_size(1200, 900);
    window.show_all();
    let dir = tempfile::tempdir().unwrap();
    let mut ctx = wry::WebContext::new(if std::env::var_os("PLAIN").is_some() { None } else { Some(dir.path().to_path_buf()) });
    let mode = std::env::var("MODE").unwrap_or_default();
    let make = |ctx: &mut wry::WebContext, allow: bool| {
        let view = wry::WebViewBuilder::new_with_web_context(ctx)
            .with_navigation_handler(|_| true)
            .with_download_started_handler(|_, _| false)
            .with_permission_handler(|_| wry::PermissionResponse::Deny)
            .with_bounds(wry::Rect { position: wry::dpi::LogicalPosition::new(0, 0).into(), size: wry::dpi::LogicalSize::new(1200, 900).into() })
            .build_gtk(&at).unwrap();
        if allow { webkit_webgl::allow_in_workers(&view.webview()); }
        view
    };
    let t0 = Instant::now();
    let _ = webkit_check::has_graphics_process();
    println!("RES reading the library took {:?}", t0.elapsed());
    let root = "http://10.168.168.154:8104/";
    // Another view first: an HTML preview (without the settings), or another website
    let other = match mode.as_str() {
        "preview" => { let v = make(&mut ctx, false); v.load_html("<p>hi").unwrap(); Some(v) }
        "two" => { let v = make(&mut ctx, true); v.load_url(root).unwrap(); Some(v) }
        _ => None,
    };
    if other.is_some() { let s = Instant::now(); while s.elapsed().as_secs() < 4 { while gtk::events_pending() { gtk::main_iteration(); } std::thread::sleep(Duration::from_millis(5)); } }
    let view = make(&mut ctx, true);
    view.load_url(root).unwrap();
    let mut clicked = false;
    let start = Instant::now();
    let mut next = 2;
    while start.elapsed() < Duration::from_secs(32) {
        while gtk::events_pending() { gtk::main_iteration(); }
        if start.elapsed().as_secs() >= next {
            next += 4;
            if (mode != "reload" || !clicked) && next > 6 { clicked = true; let _ = view.evaluate_script(if mode == "reload" { "location.href='/games/gloop'" } else { "(()=>{const f=r=>[...r.querySelectorAll('*')].flatMap(e=>[...(e.localName=='a'&&/gloop/.test(e.getAttribute('href')||'')?[e]:[]),...(e.shadowRoot?f(e.shadowRoot):[])]);const l=f(document)[0];if(l&&!window.__c&&document.title.length>12){window.__c=1;l.click()}})()" }); }
            let at = start.elapsed();
            let _ = view.evaluate_script_with_callback("document.title+' '+isSecureContext+' '+crossOriginIsolated+' '+(document.body.innerText.match(/.{0,60}WebGL.*/)||['none'])[0]+' | game '+(()=>{const f=r=>[...r.querySelectorAll('*')].flatMap(e=>[...(e.localName=='app-game'?[(e.shadowRoot||e).textContent.trim().slice(-120)]:[]),...(e.shadowRoot?f(e.shadowRoot):[])]);return f(document).join()})()", move |r| println!("RES {at:?} {r}"));
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let me = std::process::id();
    let out = std::process::Command::new("sh").args(["-c", &format!("ps -o pid,comm --ppid {me} | tr '\\n' ' '")]).output().unwrap();
    println!("RES children {}", String::from_utf8_lossy(&out.stdout));
}
