//! The address over a website that changes its pages itself, with nothing loaded, in a web view of this computer's WebKit
//! as the native app listens to it. Its window opens on a headless display of its own, never the desktop. (One test: GTK
//! is one thread's.)
#![cfg(target_os = "linux")]

use gtk::prelude::*;
use std::cell::RefCell;
use std::io::{Read, Write};
use std::rc::Rc;
use std::time::{Duration, Instant};
use taskproxy_e2e::GUARD;
use wry::{WebViewBuilderExtUnix, WebViewExtUnix};

#[path = "../../native/src/webkit_address.rs"]
mod webkit_address;

/// Its page goes to `/games/gloop` itself.
const PAGE: &str = "<!doctype html><title>Home</title><script>onload=()=>setTimeout(()=>history.pushState({},'','/games/gloop'),50)</script>";

#[test]
fn a_site_that_changes_its_own_page_tells_its_address() {
    taskproxy_e2e::private_display();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let site = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let _ = stream.read(&mut [0; 4096]);
            let _ = write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{PAGE}", PAGE.len());
        }
    });
    gtk::init().expect("GTK starts");
    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    let at = gtk::Fixed::new();
    window.add(&at);
    window.show_all();
    let view = wry::WebViewBuilder::new().build_gtk(&at).expect("a web view");
    let told: Rc<RefCell<Vec<String>>> = Rc::default();
    let kept = told.clone();
    webkit_address::on_change(&view.webview(), move |url| kept.borrow_mut().push(url));
    view.load_url(&site).unwrap();
    let start = Instant::now();
    let wanted = format!("{site}/games/gloop");
    while told.borrow().last() != Some(&wanted) {
        while gtk::events_pending() {
            gtk::main_iteration();
        }
        assert!(start.elapsed() < GUARD, "never told: {:?}", told.borrow());
        std::thread::sleep(Duration::from_millis(5));
    }
}
