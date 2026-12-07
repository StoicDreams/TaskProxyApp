//! The screen saver on Linux's GTK window (`gtk_window.rs`): a borderless full-screen window on each monitor, kept
//! above the others, drawn by Fabric UI (`saver_art.rs`) with the pointer hidden. Any key, click, wheel turn or
//! real pointer move closes them all (`screen_saver::Wake`). It takes no grab and locks nothing.

use crate::saver_art::{self, Pace};
use crate::screen_saver::{self, Seen, Wake};
use fabric_gtk::gtk::{self, gdk, glib, prelude::*};
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::time::Instant;
use taskproxy::app::AppCtx;

/// What a GDK event in a saver's window is, for `Wake`: a press, the pointer somewhere on the screen, or nothing.
pub fn seen_of(kind: gdk::EventType, root: Option<(f64, f64)>) -> Option<Seen> {
    match kind {
        gdk::EventType::KeyPress | gdk::EventType::ButtonPress | gdk::EventType::Scroll | gdk::EventType::TouchBegin => Some(Seen::Press),
        gdk::EventType::MotionNotify => root.map(|(x, y)| Seen::Pointer(x as f32, y as f32)),
        _ => None,
    }
}

#[derive(Default)]
pub struct GtkSaver {
    windows: Vec<(gtk::Window, fabric_gtk::FabricArea)>,
    /// One GPU device for the savers' areas, made the first time and kept.
    device: Option<(wgpu::Device, wgpu::Queue)>,
    shown_at: Option<Instant>,
    wake: Wake,
}

/// Shows the saver over every monitor, unless it shows already.
pub fn show(saver: &Rc<RefCell<GtkSaver>>, app: &AppCtx) {
    if !saver.borrow().windows.is_empty() {
        return;
    }
    let Some(display) = gdk::Display::default() else { return };
    let kind = screen_saver::config(app).saver;
    if saver.borrow().device.is_none() {
        match fabric_ui::offscreen::headless_device() {
            Ok(device) => saver.borrow_mut().device = Some(device),
            Err(err) => {
                eprintln!("The screen saver can't be drawn: {err}");
                return;
            }
        }
    }
    let started = Instant::now();
    let blank = gdk::Cursor::for_display(&display, gdk::CursorType::BlankCursor);
    let mut windows = Vec::new();
    for n in 0..display.n_monitors() {
        let Some(monitor) = display.monitor(n) else { continue };
        let g = monitor.geometry();
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_title("Task Proxy Screen Saver");
        window.set_decorated(false);
        window.set_keep_above(true);
        window.set_skip_taskbar_hint(true);
        window.set_skip_pager_hint(true);
        window.move_(g.x(), g.y());
        window.set_default_size(g.width(), g.height());
        let area = {
            let s = saver.borrow();
            let (device, queue) = s.device.as_ref().expect("made above");
            fabric_gtk::FabricArea::with_device(device, queue, move |ui| {
                let rect = ui.max_rect();
                saver_art::paint(ui, kind, rect, started.elapsed().as_secs_f64(), Pace::Full, false);
            })
        };
        area.set_clear_color(Some(fabric_ui::Color::BLACK));
        // (The area sets its own pointer on its first frame: hidden again after each)
        area.on_output({
            let (widget, blank) = (area.widget().clone(), blank.clone());
            move |_| {
                if let Some(w) = widget.window() {
                    w.set_cursor(blank.as_ref());
                }
            }
        });
        let on_event = {
            let weak = Rc::downgrade(saver);
            move |_: &gtk::Widget, event: &gdk::Event| {
                if let Some(seen) = seen_of(event.event_type(), event.root_coords()) {
                    saw(&weak, seen);
                }
                glib::Propagation::Proceed
            }
        };
        // (Keys reach the window, the pointer its area)
        area.widget().connect_event({
            let on_event = on_event.clone();
            move |w, e| on_event(w.upcast_ref(), e)
        });
        window.connect_event(move |w, e| on_event(w.upcast_ref(), e));
        window.connect_delete_event({
            let weak = Rc::downgrade(saver);
            move |_, _| {
                later_hide(&weak);
                glib::Propagation::Stop
            }
        });
        window.add(area.widget());
        window.show_all();
        if let Some(screen) = gtk::prelude::GtkWindowExt::screen(&window) {
            window.fullscreen_on_monitor(&screen, n);
        } else {
            window.fullscreen();
        }
        window.present();
        area.widget().grab_focus();
        windows.push((window, area));
    }
    let mut s = saver.borrow_mut();
    s.windows = windows;
    s.shown_at = Some(started);
    s.wake = Wake::default();
    screen_saver::shown(true);
}

fn saw(weak: &Weak<RefCell<GtkSaver>>, seen: Seen) {
    let Some(saver) = weak.upgrade() else { return };
    let back = {
        let Ok(mut s) = saver.try_borrow_mut() else { return };
        let shown_for = s.shown_at.map(|at| at.elapsed()).unwrap_or_default();
        s.wake.seen(seen, shown_for)
    };
    if back {
        later_hide(weak);
    }
}

/// Hides it after the event being handled (its window can't go from inside its own handler).
fn later_hide(weak: &Weak<RefCell<GtkSaver>>) {
    let weak = weak.clone();
    glib::idle_add_local_once(move || {
        if let Some(saver) = weak.upgrade() {
            hide(&saver);
        }
    });
}

/// Closes the saver's windows, if it shows.
pub fn hide(saver: &Rc<RefCell<GtkSaver>>) {
    let windows = {
        let Ok(mut s) = saver.try_borrow_mut() else { return };
        s.shown_at = None;
        std::mem::take(&mut s.windows)
    };
    if windows.is_empty() {
        return;
    }
    for (window, _) in windows {
        // SAFETY: the window is ours, made in `show`, and nothing uses it after.
        unsafe { window.destroy() };
    }
    screen_saver::shown(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_clicks_the_wheel_and_touches_are_presses_and_motion_is_where_the_pointer_is() {
        for kind in [gdk::EventType::KeyPress, gdk::EventType::ButtonPress, gdk::EventType::Scroll, gdk::EventType::TouchBegin] {
            assert_eq!(seen_of(kind, None), Some(Seen::Press));
        }
        assert_eq!(seen_of(gdk::EventType::MotionNotify, Some((10.0, 20.0))), Some(Seen::Pointer(10.0, 20.0)));
        assert_eq!(seen_of(gdk::EventType::KeyRelease, None), None, "a key let go that was pressed before it showed");
        assert_eq!(seen_of(gdk::EventType::EnterNotify, Some((1.0, 1.0))), None);
    }
}
