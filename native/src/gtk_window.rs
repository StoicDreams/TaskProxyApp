//! The window on Linux: a GTK window holding the native nav, page and bar (Fabric UI in GTK drawing areas,
//! `fabric_gtk`), with the isolated web views a native page shows over it, on X11 and Wayland alike. A webview can't be a child of a winit window on
//! Wayland, and gets no keys in one on X11 (the Hybrid Window Spike).

use crate::shell::{FAVORITES_H, NAV_W, PANEL_W, Shell};
use crate::ui::{UiMessage, UiSender};
use fabric_gtk::gtk::{self, glib, prelude::*};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex, mpsc};
use taskproxy::app::AppCtx;
#[cfg(feature = "web-view")]
use wry::{WebViewBuilderExtUnix, WebViewExtUnix};

/// Messages for the window's thread, which GTK is asked to drain there.
struct GtkSender(Mutex<mpsc::Sender<UiMessage>>);

impl UiSender for GtkSender {
    fn send(&self, message: UiMessage) {
        if let Ok(sender) = self.0.lock() {
            let _ = sender.send(message);
        }
        glib::MainContext::default().invoke(|| {
            DRAIN.with(|drain| {
                if let Some(drain) = drain.borrow().as_ref() {
                    drain();
                }
            })
        });
    }
}

thread_local! {
    /// Drains the messages on the window's thread.
    static DRAIN: RefCell<Option<Box<dyn Fn()>>> = const { RefCell::new(None) };
}

/// The areas' places in the window's list of them (`[nav, favorites, Tools, page]`).
const NAV: usize = 0;
const FAVORITES: usize = 1;
const TOOLS: usize = 2;
const PAGE: usize = 3;
/// The areas as Graphics names them, in order.
const PART_NAMES: [&str; 4] = ["Navigation", "Favorites bar", "Terminals", "Page"];

/// Whether area `at` draws again after a frame of area `from` (None: asked from elsewhere): only after a frame with
/// input (`changed`), never its own. What one area's input changes shows in the others at once: a nav link's new page
/// and its title in the bar (2026-12-08: the header kept the last page's title for seconds, until something else
/// drew it). Tools and the nav draw again only while shown, which the caller checks.
fn redraws_after(at: usize, from: Option<usize>, changed: bool) -> bool {
    changed && from != Some(at)
}

pub fn run(
    app: AppCtx,
    host: crate::host::NativeHost,
    listener: Option<std::net::TcpListener>,
) -> i32 {
    if let Err(err) = gtk::init() {
        eprintln!("GTK couldn't start: {err}");
        return 1;
    }
    let (sender, messages) = mpsc::channel::<UiMessage>();
    let ui: Arc<dyn UiSender> = Arc::new(GtkSender(Mutex::new(sender)));
    let _ = host.ui.set(ui.clone());
    crate::ui::close_on_signals(ui.clone());
    if let Some(listener) = listener {
        let ui = ui.clone();
        crate::single::listen(listener, move || ui.send(UiMessage::Show));
    }
    let wake: Arc<dyn Fn() + Send + Sync> = {
        let ui = ui.clone();
        Arc::new(move || ui.send(UiMessage::Redraw))
    };
    let shell = Rc::new(RefCell::new(Shell::new(app.clone(), wake.clone())));
    // The app's data and projects read, and the project last open opened, as app.js did
    shell.borrow_mut().core.start();
    // (The tray icon shows the window and closes it through these)
    shell.borrow_mut().window = Some(ui.clone());
    // (Help dragged past the window's edge opens in a window of its own: only where an app knows where its windows
    // are, which Wayland doesn't tell)
    shell.borrow_mut().help_drag_out_ok = !on_wayland();
    // The screen saver: shown when asked, and asked by its watcher when this computer is idle
    crate::screen_saver::attach(ui.clone());
    crate::screen_saver::watch(app.clone());
    let saver: Rc<RefCell<crate::gtk_saver::GtkSaver>> = Rc::default();

    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("Task Proxy");
    let state = app
        .data_dir()
        .map(|dir| crate::window_state::load(&dir))
        .unwrap_or_default();
    window.set_default_size(state.width, state.height);
    window.set_size_request(
        crate::window_state::MIN_WIDTH,
        crate::window_state::MIN_HEIGHT,
    );
    // (Only where enough of it lands on a monitor there now: one it was on may be gone since)
    if let Some((x, y)) = crate::window_state::place_on(&state, &gdk_monitors()) {
        window.move_(x, y);
    }
    if state.maximized {
        window.maximize();
    }
    // The nav down one side, the Tools drawer down the other, and between them the page over the bar (the favorites,
    // the page's title and the app's buttons).
    let columns = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
    // Over them all, a drawer that floats over the page rather than docking beside it, as Web UI's undocked drawers
    let floating = gtk::Overlay::new();
    floating.add(&columns);
    window.add(&floating);
    let area = |draw: fn(&mut Shell, &mut fabric_ui::Ui)| {
        let shell = shell.clone();
        fabric_gtk::FabricArea::new(move |ui| draw(&mut shell.borrow_mut(), ui))
    };
    let (nav, favorites, terminals) = match (area(Shell::nav_ui), area(Shell::favorites_ui), area(Shell::panel_ui)) {
        (Ok(n), Ok(f), Ok(t)) => (n, f, t),
        (Err(err), ..) | (_, Err(err), _) | (.., Err(err)) => {
            eprintln!("Task Proxy's window can't be drawn: {err}");
            return 1;
        }
    };
    // What draws the window, for Graphics (the areas share one GPU, which takes no choice of API)
    crate::graphics::load(&app);
    if let Ok(gpu) = fabric_gtk::Gpu::shared() {
        crate::graphics::set_adapter(crate::graphics::Adapter::of(&gpu.adapter.get_info(), false, None));
    }
    favorites.widget().set_size_request(-1, FAVORITES_H as i32);
    favorites.widget().set_vexpand(false);
    nav.widget().set_size_request(NAV_W as i32, -1);
    nav.widget().set_hexpand(false);
    nav.widget().set_no_show_all(true);
    nav.widget().set_visible(true);
    columns.pack_start(nav.widget(), false, false, 0);
    columns.pack_start(&rows, true, true, 0);

    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.set_hexpand(true);
    page.set_vexpand(true);
    rows.pack_start(&page, true, true, 0);
    rows.pack_end(favorites.widget(), false, false, 0);
    // The Tools drawer, beside the page while open.
    terminals.widget().set_size_request(PANEL_W as i32, -1);
    terminals.widget().set_hexpand(false);
    terminals.widget().set_no_show_all(true);
    columns.pack_start(terminals.widget(), false, false, 0);
    // Shows, hides and moves the nav and the Tools drawer as the shell has them. After a frame that had input in area
    // `from` (its place in `[nav, favorites, Tools, page]`), or a message (None), the drawers shown draw again
    // (but `from` itself): it may have changed what they show. Not after other frames (an animation's), or two areas
    // would draw each other without end.
    
    let shown_nav = Rc::new(std::cell::Cell::new(true));
    let sync_terminals = Rc::new({
        let (shell, terminals, nav, favorites, columns, rows, floating, shown_nav) = (shell.clone(), terminals.clone(), nav.clone(), favorites.clone(), columns.clone(), rows.clone(), floating.clone(), shown_nav.clone());
        move |from: Option<usize>, changed: bool| {
            let Ok((open, nav_open, nav_right, tools_left, tools_w, nav_docked, tools_docked, nav_want, tools_leaving, nav_leaving)) = shell.try_borrow().map(|shell| {
                (shell.panel.is_some(), shell.nav_open, shell.nav_right, shell.tools_left, shell.tools_w, shell.nav_docked, shell.tools_docked, shell.nav_w, shell.drawer_leaving(1), shell.drawer_leaving(0))
            }) else {
                return;
            };
            // Each drawer beside the page when docked, over it when not, at its side. Floating, its area is see-through
            // where it doesn't draw, so the page shows around the drawer as it slides in and out
            for (area, docked, right) in [(&nav, nav_docked, nav_right), (&terminals, tools_docked, !tools_left)] {
                let widget = area.widget().upcast_ref::<gtk::Widget>();
                let in_columns = widget.parent().is_some_and(|p| p == *columns.upcast_ref::<gtk::Widget>());
                if docked && !in_columns {
                    floating.remove(widget);
                    columns.pack_start(widget, false, false, 0);
                    area.set_clear_color(None);
                    area.paint_in_window(false);
                } else if !docked && in_columns {
                    columns.remove(widget);
                    floating.add_overlay(widget);
                    area.set_clear_color(Some(fabric_ui::Color::TRANSPARENT));
                    // (Over a page's website, which WebKit paints in the window: on a surface under the window the
                    // drawer was hidden behind the site, and still took the mouse there, 2026-12-15)
                    area.paint_in_window(true);
                }
                // (Only when they change: setting them asks GTK to lay the window out again, and draw it)
                let side = if right { gtk::Align::End } else { gtk::Align::Start };
                if !docked && (widget.halign() != side || widget.valign() != gtk::Align::Fill) {
                    widget.set_halign(side);
                    widget.set_valign(gtk::Align::Fill);
                }
            }
            // (As wide as it was sized by its edge, where the window has room, as `shell::layout` has it: a size asked
            // for past that would widen the window)
            let room = fabric_ui::vec2(columns.allocated_width() as f32, columns.allocated_height() as f32);
            let (tools_w, nav_w) = if room.x > 1.0 {
                let l = crate::shell::layout_docked(room, nav_open.then_some(nav_want), Some(tools_w), nav_right, tools_left, nav_docked, tools_docked);
                (l.tools.map_or(tools_w, |r| r.width()), l.nav.map_or(nav_want, |r| r.width()))
            } else {
                (tools_w, nav_want)
            };
            // (The nav as wide as its content, as the shell measures it)
            if nav_open && nav.widget().size_request().0 != nav_w.round() as i32 {
                nav.widget().set_size_request(nav_w.round() as i32, -1);
            }
            if terminals.widget().size_request().0 != tools_w.round() as i32 {
                terminals.widget().set_size_request(tools_w.round() as i32, -1);
            }
            // (Shown while a floating drawer slides out, too)
            let tools_shown = open || tools_leaving;
            if terminals.widget().is_visible() != tools_shown {
                terminals.widget().set_visible(tools_shown);
            }
            if nav.widget().is_visible() != (nav_open || nav_leaving) {
                nav.widget().set_visible(nav_open || nav_leaving);
            }
            // The title bar along the top or the bottom, as Settings has it
            let top = shell.try_borrow().map(|s| crate::shell::title_bar_top(&s.app)).unwrap_or(false);
            let pack = if top { gtk::PackType::Start } else { gtk::PackType::End };
            if rows.query_child_packing(favorites.widget()).3 != pack {
                rows.set_child_packing(favorites.widget(), false, false, 0, pack);
                rows.reorder_child(favorites.widget(), 0);
            }
            if nav_open != shown_nav.replace(nav_open) {
                // (The bar's logo shows while the nav doesn't)
                favorites.redraw();
            }
            // Left to right, as `shell::layout` places them
            let mut order: Vec<&gtk::Widget> = Vec::new();
            let (nav_w, tools_w, rows_w) = (nav.widget().upcast_ref::<gtk::Widget>(), terminals.widget().upcast_ref::<gtk::Widget>(), rows.upcast_ref::<gtk::Widget>());
            match (nav_right, tools_left) {
                (false, false) => order.extend([nav_w, rows_w, tools_w]),
                (true, true) => order.extend([tools_w, rows_w, nav_w]),
                (false, true) => order.extend([nav_w, tools_w, rows_w]),
                (true, false) => order.extend([rows_w, tools_w, nav_w]),
            }
            // (Only those docked are in the row)
            order.retain(|w| w.parent().is_some_and(|p| p == *columns.upcast_ref::<gtk::Widget>()));
            for (at, widget) in order.into_iter().enumerate() {
                if columns.child_property::<i32>(widget, "position") != at as i32 {
                    columns.reorder_child(widget, at as i32);
                }
            }
            if changed && tools_shown && from != Some(TOOLS) {
                terminals.redraw();
            }
            if changed && (nav_open || nav_leaving) && from != Some(NAV) {
                nav.redraw();
            }
        }
    });
    // The pages the native app draws itself, in the webview's place.
    let native_page = match fabric_gtk::FabricArea::new({
        let shell = shell.clone();
        move |ui| shell.borrow_mut().native_page_ui(ui)
    }) {
        Ok(area) => area,
        Err(err) => {
            eprintln!("Task Proxy's window can't be drawn: {err}");
            return 1;
        }
    };
    native_page.widget().set_no_show_all(true);
    // Over it, the isolated web views a native page shows (a website in a page), placed where it draws them
    let overlay = gtk::Overlay::new();
    overlay.set_no_show_all(true);
    overlay.add(native_page.widget());
    #[cfg(feature = "web-view")]
    let sites_layer = fabric_gtk::layer_over(&overlay);
    page.pack_end(&overlay, true, true, 0);
    #[cfg(feature = "web-view")]
    let hosted: Rc<RefCell<crate::site_view::Hosted<wry::WebView, wry::WebContext>>> = Rc::default();
    let sync_sites: Rc<dyn Fn()> = Rc::new({
        #[cfg(feature = "web-view")]
        let (hosted, layer, app, wake) = (hosted.clone(), sites_layer.clone(), app.clone(), wake.clone());
        let shell = shell.clone();
        move || {
            let Ok(frame) = shell.try_borrow_mut().map(|mut shell| shell.take_sites()) else { return };
            for url in &frame.open {
                let _ = open::that_detached(url);
            }
            #[cfg(feature = "web-view")]
            host_sites(&hosted, &layer, &app, &wake, &frame);
        }
    });

    // The page is always the native one, with the side panel beside it.
    native_page.widget().set_visible(true);
    overlay.set_visible(true);
    // Help detached into a borderless window of its own (`Shell::help_window_ui`), while the shell has it so
    let help_window: Rc<RefCell<Option<HelpWindow>>> = Rc::default();
    let sync_views = Rc::new({
        let (native_page, favorites, sync_terminals, shell, help_window) = (native_page.clone(), favorites.clone(), sync_terminals.clone(), shell.clone(), help_window.clone());
        move |from: Option<usize>, changed: bool| {
            sync_terminals(from, changed);
            if redraws_after(PAGE, from, changed) {
                native_page.redraw();
            }
            if redraws_after(FAVORITES, from, changed) {
                favorites.redraw();
            }
            sync_help(&shell, &help_window, &native_page, changed);
        }
    });
    // What the services, the page and the shell ask the window for.
    let drain = {
        let sync_views = sync_views.clone();
        let (window, nav, favorites, saver, app) = (
            window.clone(),
            nav.clone(),
            favorites.clone(),
            saver.clone(),
            app.clone(),
        );
        move || {
            let mut redraw = false;
            while let Ok(message) = messages.try_recv() {
                match message {
                    UiMessage::Redraw => redraw = true,
                    UiMessage::Title(title) => window.set_title(&title),
                    UiMessage::Closed => gtk::main_quit(),
                    UiMessage::Show => window.present(),
                    // (As the close button does: saving first)
                    UiMessage::CloseRequested => window.close(),
                    UiMessage::ScreenSaver(true) => crate::gtk_saver::show(&saver, &app),
                    UiMessage::ScreenSaver(false) => crate::gtk_saver::hide(&saver),
                    // (GTK's areas paste the clipboard themselves)
                    UiMessage::Paste(_) => {}
                }
            }
            // (Each drawn when its surface is next ready for a frame, however often asked)
            if redraw {
                nav.redraw();
                favorites.redraw();
                sync_views(None, true);
            }
        }
    };
    // Each area's popups (lists, menus, pickers, tooltips, dialogs, toasts) over the whole window, as the web app
    // showed them, not cut off at the area's own edges (the nav's project picker is a wide grid over the page).
    for area in [&nav, &favorites, &terminals, &native_page] {
        area.show_popups_over(Some(&floating));
    }
    // Once a frame is done, the Terminals panel shows or hides as the bar's button left it.
    for (at, area) in [&nav, &favorites, &terminals, &native_page].into_iter().enumerate() {
        let (sync_views, sync_sites, this, page, shell) = (sync_views.clone(), sync_sites.clone(), area.downgrade(), native_page.downgrade(), shell.clone());
        area.on_output(move |_| {
            let changed = this.upgrade().is_some_and(|a| a.last_frame_had_input());
            // (Each area's frame time, while Graphics measures frames: GTK lays out, draws and shows it in one)
            if crate::graphics::measuring()
                && let Some(area) = this.upgrade()
            {
                crate::graphics::record(PART_NAMES[at], crate::graphics::Sample { at: std::time::Instant::now(), total: area.last_frame_ms(), stages: None, wait: None });
            }
            sync_views(Some(at), changed);
            // A page dragged from the nav: the nav holds the pointer (GTK's grab), and its moves alone are no input
            // that draws the other areas, so the page area is asked to draw where it would go after each of its frames
            if page_follows_drag(at, changed, || shell.try_borrow().is_ok_and(|s| s.panes.follows_nav()))
                && let Some(page) = page.upgrade()
            {
                page.redraw();
            }
            // (The native page's websites go where it drew them)
            if at == PAGE {
                sync_sites();
            }
        });
    }
    DRAIN.with(|slot| *slot.borrow_mut() = Some(Box::new(drain)));
    // This computer is in use while its window has input, for the screen saver where the system can't say
    for area in [&nav, &favorites, &terminals, &native_page] {
        area.widget().connect_event(|_, event| {
            use gtk::gdk::EventType as E;
            if matches!(event.event_type(), E::KeyPress | E::ButtonPress | E::Scroll | E::MotionNotify | E::TouchBegin) {
                crate::screen_saver::local_input();
            }
            glib::Propagation::Proceed
        });
    }
    window.connect_is_active_notify({
        let native_page = native_page.clone();
        move |window| {
            crate::screen_saver::focus_changed(window.is_active());
            if window.is_active() {
                crate::files::window_focused();
                native_page.redraw();
            }
        }
    });

    // With nothing focused (what had it has gone, such as a page's website), keys go to the page
    window.connect_key_press_event({
        let native_page = native_page.clone();
        move |window, _| {
            if window.focused_widget().is_none() {
                native_page.widget().grab_focus();
            }
            glib::Propagation::Proceed
        }
    });

    window.connect_delete_event({
        let (app, ui, shell) = (app.clone(), ui.clone(), shell.clone());
        let closing = std::rc::Rc::new(std::cell::Cell::new(false));
        move |window, _| {
            // Once: a second close while it saves (the tray's Quit or a stop signal after the close button) waits for
            // the first, as the winit window's does (2026-12-09: it ran the close and its saves again at once)
            if !begin_close(&closing) {
                return glib::Propagation::Stop;
            }
            if let Ok(mut shell) = shell.try_borrow_mut() {
                shell.flush_for_close();
            }
            // Saves everything first, then ends.
            let app = app.clone();
            if let Ok(dir) = app.data_dir() {
                let maximized = window.is_maximized();
                let (width, height) = window.size();
                let (x, y) = window.position();
                // GTK on Wayland doesn't know where the window is, and says 0, 0.
                let position = (gtk::gdk::Display::default()
                    .is_some_and(|display| !display.type_().name().contains("Wayland")))
                .then_some((x, y));
                let saved = crate::window_state::WindowState {
                    position,
                    width,
                    height,
                    maximized,
                };
                if let Err(err) = crate::window_state::save(&dir, &saved) {
                    eprintln!("The window's size couldn't be kept: {err}");
                }
            }
            window.set_sensitive(false);
            let ui = ui.clone();
            // What the screens keep once typing pauses is sent first, then the backend is told it may save
            // (it waits for the window, as it did for the web page)
            crate::winit_window::after_sends(app.turns(), async move {
                let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "close_ready", taskproxy::commands::Args::new(serde_json::json!({})).expect("args")).await;
                taskproxy::lifecycle::save_on_close(&app).await;
                ui.send(UiMessage::Closed);
            });
            glib::Propagation::Stop
        }
    });
    window.show_all();
    gtk::main();
    taskproxy::lifecycle::shutdown(&app);
    0
}

/// Whether a close asked for starts closing: only the first does, while `closing` is unset (it's set by it).
fn begin_close(closing: &std::cell::Cell<bool>) -> bool {
    !closing.replace(true)
}

/// The display's monitors now, in GDK's coordinates (those the window's place is saved in).
fn gdk_monitors() -> Vec<crate::window_state::Monitor> {
    let Some(display) = gtk::gdk::Display::default() else { return Vec::new() };
    (0..display.n_monitors())
        .filter_map(|n| display.monitor(n))
        .map(|m| {
            let g = m.geometry();
            crate::window_state::Monitor { x: g.x(), y: g.y(), width: g.width().max(0) as u32, height: g.height().max(0) as u32 }
        })
        .collect()
}

/// Whether GTK runs on Wayland, where an app can't place its windows or know where they are.
fn on_wayland() -> bool {
    gtk::gdk::Display::default().is_some_and(|display| display.type_().name().contains("Wayland"))
}

/// The pointer: where it is on the desktop, and whether its first button is held.
fn pointer_now() -> Option<(i32, i32, bool)> {
    let display = gtk::gdk::Display::default()?;
    let device = display.default_seat()?.pointer()?;
    let (_, x, y) = device.position();
    let root = display.default_screen().root_window()?;
    let (_, _, _, mask) = root.device_position(&device);
    Some((x, y, mask.contains(gtk::gdk::ModifierType::BUTTON1_MASK)))
}

/// The detached Help window and the area drawing it.
struct HelpWindow {
    window: gtk::Window,
    area: fabric_gtk::FabricArea,
}

/// Opens the detached Help window when the shell has help detached, and closes it when not. Open, it's drawn again
/// after a frame of the app's with input (the page shown, so its help, may have changed). Borderless, sized from its
/// corner and moved by its header through the system (`help_window_grab`), and kept above other windows where the
/// system lets an app ask (X11); on Wayland the window menu's Keep Above Others does it.
fn sync_help(shell: &Rc<RefCell<Shell>>, slot: &Rc<RefCell<Option<HelpWindow>>>, page: &fabric_gtk::FabricArea, changed: bool) {
    let Ok((detached, size)) = shell.try_borrow().map(|s| (s.help_detached, s.help_window_size)) else { return };
    let Ok(mut open) = slot.try_borrow_mut() else { return };
    match (detached, open.is_some()) {
        (true, false) => {
            let area = match fabric_gtk::FabricArea::new({
                let shell = shell.clone();
                move |ui| {
                    if let Ok(mut shell) = shell.try_borrow_mut() {
                        shell.help_window_ui(ui);
                    }
                }
            }) {
                Ok(area) => area,
                Err(err) => {
                    eprintln!("Help's window can't be drawn: {err}");
                    return;
                }
            };
            let window = gtk::Window::new(gtk::WindowType::Toplevel);
            window.set_title("Task Proxy Help");
            window.set_decorated(false);
            window.set_keep_above(true);
            window.set_default_size(size.x.round() as i32, size.y.round() as i32);
            window.add(area.widget());
            // The header moves it and the corner sizes it, by the system, from the press itself
            area.widget().connect_button_press_event({
                let window = window.clone();
                move |widget, event| {
                    let (x, y) = event.position();
                    let at = fabric_ui::vec2(x as f32, y as f32);
                    let size = fabric_ui::vec2(widget.allocated_width() as f32, widget.allocated_height() as f32);
                    let (rx, ry) = event.root();
                    match (event.button(), crate::shell::help_window_grab(at, size)) {
                        (1, Some(crate::shell::HelpGrab::Move)) => window.begin_move_drag(1, rx as i32, ry as i32, event.time()),
                        (1, Some(crate::shell::HelpGrab::Resize)) => window.begin_resize_drag(gtk::gdk::WindowEdge::SouthEast, 1, rx as i32, ry as i32, event.time()),
                        _ => return glib::Propagation::Proceed,
                    }
                    glib::Propagation::Stop
                }
            });
            // Its size is kept with the app; moved, it's watched until it's let go, and let go over the app's window
            // it goes back into the page there (not on Wayland, where neither window's place is known)
            let watching = Rc::new(std::cell::Cell::new(false));
            let main = page.widget().toplevel().and_then(|w| w.downcast::<gtk::Window>().ok());
            window.connect_configure_event({
                let (shell, watching, main) = (shell.clone(), watching.clone(), main.clone());
                move |window, _| {
                    let (w, h) = window.size();
                    if let Ok(mut shell) = shell.try_borrow_mut() {
                        shell.help_window_size = fabric_ui::vec2(w as f32, h as f32);
                    }
                    if !watching.get() && !on_wayland() && let Some(main) = main.clone() {
                        follow_help(&shell, window, main, &watching, None);
                    }
                    false
                }
            });
            // Closed by the system (its window menu): as Close
            window.connect_delete_event({
                let shell = shell.clone();
                move |_, _| {
                    if let Ok(mut shell) = shell.try_borrow_mut() {
                        shell.close_help_window();
                    }
                    glib::Propagation::Proceed
                }
            });
            // A frame of its own that changed something (Attach, Close) shows in the app's window
            area.on_output({
                let (page, this) = (page.clone(), area.downgrade());
                move |_| {
                    if this.upgrade().is_some_and(|a| a.last_frame_had_input()) {
                        page.redraw();
                    }
                }
            });
            // Dragged out of the app's window: opened under the pointer, held where the panel was, and carried along
            // until it's let go. Carried here, not by the system: the window manager takes a window on only once it's
            // mapped, after the ask to carry it would come, and the window stayed where it opened (X11, 2026-12-10)
            let drag = shell.try_borrow_mut().ok().and_then(|mut s| s.help_drag_out.take()).zip(pointer_now());
            if let Some((g, (x, y, _))) = drag {
                window.move_(x - g.x.round() as i32, y - g.y.round() as i32);
            }
            window.show_all();
            if let (Some((g, (_, _, true))), Some(main)) = (drag, main) {
                follow_help(shell, &window, main, &watching, Some(g));
            }
            *open = Some(HelpWindow { window, area });
        }
        (false, true) => {
            if let Some(help) = open.take() {
                // (Its delete handler finds help no longer detached, and changes nothing)
                help.window.close();
            }
        }
        (true, true) => {
            if changed && let Some(help) = open.as_ref() {
                help.area.redraw();
            }
        }
        (false, false) => {}
    }
}

/// Follows help's window until the pointer's first button is let go (`carry`: moved along with the pointer, held there
/// from its corner; None: moved by the system, from a press on its header), then puts help back in the page if it was
/// let go over the app's window `main`. Only one follows at a time (`watching`).
fn follow_help(shell: &Rc<RefCell<Shell>>, window: &gtk::Window, main: gtk::Window, watching: &Rc<std::cell::Cell<bool>>, carry: Option<fabric_ui::Vec2>) {
    watching.set(true);
    let (shell, watching, window) = (shell.clone(), watching.clone(), window.clone());
    // (Carried, as often as frames are drawn, so it keeps up with the pointer)
    let every = std::time::Duration::from_millis(if carry.is_some() { 16 } else { 100 });
    glib::timeout_add_local(every, move || {
        let pointer = pointer_now();
        let at = match carry.map(|g| crate::shell::help_carry(pointer, g)) {
            Some(crate::shell::HelpCarry::MoveTo(x, y)) => {
                window.move_(x, y);
                return glib::ControlFlow::Continue;
            }
            Some(crate::shell::HelpCarry::LetGo(x, y)) => {
                window.move_(x, y);
                Some((x, y))
            }
            Some(crate::shell::HelpCarry::Lost) => None,
            None => match pointer {
                Some((_, _, true)) => return glib::ControlFlow::Continue,
                Some(_) => Some(window.position()),
                None => None,
            },
        };
        watching.set(false);
        // (From the app window's inside, where the page's points start, not the system's frame round it)
        let inside = main.window().map(|w| w.origin()).map(|(_, x, y)| (x, y));
        if let (Some((hx, hy)), Some((mx, my))) = (at, inside) {
            let ((hw, hh), (mw, mh)) = (window.size(), main.size());
            let rect = |x: i32, y: i32, w: i32, h: i32| fabric_ui::Rect::from_min_size(fabric_ui::vec2(x as f32, y as f32), fabric_ui::vec2(w as f32, h as f32));
            if let Some(place) = Shell::help_drop_place(rect(hx, hy, hw, hh), rect(mx, my, mw, mh))
                && let Ok(mut shell) = shell.try_borrow_mut()
            {
                shell.attach_help_at(place);
                main.queue_draw();
            }
        }
        glib::ControlFlow::Break
    });
}

/// Lets a web view show an https site this computer runs itself with the certificate it made for itself, as a
/// project's development server has (`site_view::own_host`). WebKitGTK has no page offering to go on, as browsers do:
/// it showed only "Unacceptable TLS certificate". The certificate is taken for that host only, and the page loaded
/// again; one refused even so isn't tried twice.
#[cfg(feature = "web-view")]
fn take_own_certificates(view: &webkit2gtk::WebView) {
    use webkit2gtk::{WebContextExt, WebViewExt};
    let taken = RefCell::new(std::collections::HashSet::new());
    view.connect_load_failed_with_tls_errors(move |view, url, certificate, _| {
        let (Some(host), Some(context)) = (crate::site_view::own_host(url), view.context()) else { return false };
        let pem = certificate.certificate_pem().map(String::from);
        if !taken.borrow_mut().insert((host.clone(), pem)) {
            return false;
        }
        context.allow_tls_certificate_for_host(certificate, &host);
        view.load_uri(url);
        true
    });
}

/// Lets a website keep the cookies its requests to another site set (`site_view::keeps_cross_site_cookies`), as
/// Chrome and Edge do; WebKitGTK refuses them by default.
#[cfg(feature = "web-view")]
fn keep_cross_site_cookies(view: &webkit2gtk::WebView, content: &crate::site_view::Content) {
    use webkit2gtk::{CookieManagerExt, WebContextExt, WebViewExt};
    if crate::site_view::keeps_cross_site_cookies(content)
        && let Some(cookies) = view.context().and_then(|c| c.cookie_manager())
    {
        cookies.set_accept_policy(webkit2gtk::CookieAcceptPolicy::Always);
    }
}

/// Makes, places, shows and hides the isolated web views as the native page asked this frame (in `layer`, over the
/// page), and runs what was asked of them.
#[cfg(feature = "web-view")]
fn host_sites(hosted: &RefCell<crate::site_view::Hosted<wry::WebView, wry::WebContext>>, layer: &gtk::Fixed, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, frame: &crate::shell::SiteFrame) {
    let mut hosted = hosted.borrow_mut();
    // (Those not asked for a while are closed)
    let _ = hosted.stale(&frame.requests, 600);
    let data_dir = app.data_dir().unwrap_or_default();
    for request in &frame.requests {
        // A view showing something else is made again
        if hosted.views.get(&request.key).is_some_and(|(_, shown)| *shown != request.content) {
            hosted.views.remove(&request.key);
        }
        let r = request.rect;
        let bounds = wry::Rect { position: wry::dpi::LogicalPosition::new(r.min.x as f64, r.min.y as f64).into(), size: wry::dpi::LogicalSize::new(r.width() as f64, r.height() as f64).into() };
        if !hosted.views.contains_key(&request.key) {
            let crate::site_view::Hosted { contexts, views, .. } = &mut *hosted;
            let context = contexts.entry(request.data.clone()).or_insert_with(|| wry::WebContext::new(Some(crate::site_view::data_folder(&data_dir, &request.data))));
            match crate::site_view::builder(context, &request.key, &request.content, frame.events.clone(), wake.clone()).with_bounds(bounds).build_gtk(layer) {
                Ok(view) => {
                    take_own_certificates(&view.webview());
                    keep_cross_site_cookies(&view.webview(), &request.content);
                    // (A preview runs no scripts)
                    if matches!(request.content, crate::site_view::Content::Url(_)) {
                        crate::webkit_webgl::allow_in_workers(&view.webview());
                    }
                    crate::site_view::load_address(&view, &request.content);
                    views.insert(request.key.clone(), (view, request.content.clone()));
                }
                Err(err) => eprintln!("A website couldn't be shown: {err}"),
            }
        }
        if let Some((view, _)) = hosted.views.get(&request.key) {
            let _ = view.set_bounds(bounds);
            let widget = view.webview();
            layer.move_(&widget, r.min.x.round() as i32, r.min.y.round() as i32);
            widget.set_size_request(r.width().round() as i32, r.height().round() as i32);
            let _ = view.set_visible(true);
        }
    }
    for (key, (view, _)) in &hosted.views {
        if !frame.requests.iter().any(|r| r.key == *key) {
            let _ = view.set_visible(false);
        }
    }
    for (key, command) in &frame.commands {
        if let Some((view, _)) = hosted.views.get(key) {
            crate::site_view::run(view, key, command, &frame.events, wake);
        }
    }
}

/// Whether the page area draws after a frame of area `at` (`changed`: that frame had input, which draws the others
/// anyway): while a nav link is dragged from the docked nav or from the start menu, which is the favorites bar's popup
/// (2026-12-20: only the docked nav's frames counted, so a page dragged from the start menu showed where it would go
/// only as it was let go of).
fn page_follows_drag(at: usize, changed: bool, follows_nav: impl FnOnce() -> bool) -> bool {
    matches!(at, NAV | FAVORITES) && !changed && follows_nav()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page dragged from the docked nav or from the start menu (the favorites bar's popup) draws the page area after
    /// each of that area's frames, so where it would go shows while it's dragged; no other area's frames, frames with
    /// input (they draw it anyway), or frames with nothing dragged do.
    #[test]
    fn a_page_dragged_from_the_nav_or_the_start_menu_shows_where_it_would_go() {
        assert!(page_follows_drag(NAV, false, || true));
        assert!(page_follows_drag(FAVORITES, false, || true), "from the start menu");
        assert!(!page_follows_drag(PAGE, false, || true));
        assert!(!page_follows_drag(FAVORITES, true, || true));
        assert!(!page_follows_drag(NAV, false, || false));
    }

    /// A frame with input in one area draws every other again, the bar included (a nav link's page title), and
    /// never itself; a frame without input (an animation's) draws none, so areas never draw each other for ever.
    #[test]
    fn a_frame_with_input_draws_the_other_areas_again() {
        for at in [FAVORITES, PAGE] {
            assert!(redraws_after(at, Some(NAV), true), "{at} after the nav's input");
            assert!(!redraws_after(at, Some(NAV), false), "{at} after the nav's animation");
            assert!(!redraws_after(at, Some(at), true), "{at} after its own");
        }
        assert!(redraws_after(FAVORITES, None, true));
    }

    /// Only the first close asked for closes (saving); one asked again while it saves is let wait.
    #[test]
    fn only_the_first_close_asked_for_closes() {
        let closing = std::cell::Cell::new(false);
        assert!(begin_close(&closing), "the first closes");
        assert!(!begin_close(&closing), "a second waits for it");
        assert!(!begin_close(&closing));
    }

    #[test]
    fn zz_probe() {
        let secs = |s: u64| std::time::Duration::from_secs(s);
        gtk::init().unwrap();
        let mode = std::env::var("MODE").unwrap_or_default();
        let window = gtk::Window::new(gtk::WindowType::Toplevel);
        window.set_default_size(1200, 900);
        let over = gtk::Overlay::new();
        let area = mode.contains("fabric").then(|| fabric_gtk::FabricArea::new(|ui| { ui.label("hi"); }).unwrap());
        if let Some(a) = &area { over.add(a.widget()); }
        let layer = gtk::Fixed::new();
        over.add_overlay(&layer);
        window.add(&over);
        window.show_all();
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let hosted = RefCell::new(crate::site_view::Hosted::default());
        let frame = crate::shell::SiteFrame { requests: vec![crate::site_view::Request { key: "a".into(), content: crate::site_view::Content::Url("http://10.168.168.154:8104/games/gloop".into()), rect: fabric_ui::Rect::from_min_size(fabric_ui::vec2(0.0, 0.0), fabric_ui::vec2(1100.0, 800.0)), data: "d".into() }], commands: vec![], open: vec![], events: Default::default() };
        let start = std::time::Instant::now();
        let mut next = 5;
        while start.elapsed() < secs(26) {
            while gtk::events_pending() { gtk::main_iteration(); }
            host_sites(&hosted, &layer, &app, &wake, &frame);
            if start.elapsed().as_secs() >= next {
                next += 6;
                if let Some((v, _)) = hosted.borrow().views.get("a") {
                    let _ = v.evaluate_script_with_callback("document.title+' | game '+(()=>{const f=r=>[...r.querySelectorAll('*')].flatMap(e=>[...(e.localName=='app-game'?[(e.shadowRoot||e).textContent.trim().slice(-120)]:[]),...(e.shadowRoot?f(e.shadowRoot):[])]);return f(document).join()})()", |r| println!("RES {r}"));
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        println!("RES gpu helper {} cwd {:?}", crate::webkit_check::has_graphics_process(), std::env::current_dir());
        let out = std::process::Command::new("sh").args(["-c", &format!("ps -o comm= --ppid {}", std::process::id())]).output().unwrap();
        println!("RES children {}", String::from_utf8_lossy(&out.stdout).replace('\n', " "));
    }
}
