//! The window for Linux on Wayland, where a webview can't be a child of a winit window: a GTK window holds the
//! webview, and FabricUI frames are drawn with wgpu into an image that GTK shows under it. The menu is another
//! image, in a layer over the webview.

use crate::gpu::{self, Gpu, ImageTarget};
use crate::probe::Role;
use crate::shell::{Command, HEADER_H, MENU_POS, MENU_SIZE, NAV_W, Shell};
use fabric_ui::{ButtonState, Context, InputEvent, Key, UiInput, vec2};
use gtk::prelude::*;
use gtk::{cairo, gdk, glib};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};
use wry::{WebViewBuilder, WebViewBuilderExtUnix};

/// One FabricUI surface: its context, the input since its last frame, and the image it's drawn into.
struct Layer {
    ctx: Context,
    input: UiInput,
    image: ImageTarget,
    /// Milliseconds the last frame took to draw and read back.
    last_ms: f64,
}

impl Layer {
    fn new(gpu: &Gpu) -> Layer {
        Layer { ctx: Context::new(), input: UiInput::default(), image: ImageTarget::new(gpu), last_ms: 0.0 }
    }
}

struct State {
    shell: Shell,
    gpu: Gpu,
    main: Layer,
    menu: Layer,
    start: Instant,
    exit: i32,
}

/// Draws a layer's frame into the widget, at the widget's scale.
fn draw_layer(state: &mut State, area: &gtk::DrawingArea, cr: &cairo::Context, menu: bool) {
    let scale = area.scale_factor().max(1);
    let size = vec2(area.allocated_width() as f32, area.allocated_height() as f32);
    let pixels = [(size.x as i32 * scale) as u32, (size.y as i32 * scale) as u32];
    let State { shell, gpu, main, menu: menu_layer, start, .. } = state;
    let layer = if menu { menu_layer } else { main };
    let began = Instant::now();
    layer.ctx.set_pixels_per_point(scale as f32);
    let mut input = std::mem::take(&mut layer.input);
    input.time = start.elapsed().as_secs_f64();
    // What's held stays for the next frame, as winit's input does.
    layer.input.pointer = input.pointer;
    layer.input.modifiers = input.modifiers;
    layer.input.primary.down = input.primary.down;
    layer.input.secondary.down = input.secondary.down;
    let out = gpu::frame(&mut layer.ctx, input, size, |ui| if menu { shell.menu_ui(ui, size) } else { shell.ui(ui, size) });
    if !menu {
        shell.ppp = scale as f32;
    }
    let Ok(mut surface) = cairo::ImageSurface::create(cairo::Format::ARgb32, pixels[0] as i32, pixels[1] as i32) else { return };
    let to_stride = surface.stride() as usize;
    layer.image.draw(gpu, &mut layer.ctx, &out, pixels, |rows| {
        let from_stride = ImageTarget::stride(pixels[0]) as usize;
        let row_bytes = pixels[0] as usize * 4;
        if let Ok(mut data) = surface.data() {
            for y in 0..pixels[1] as usize {
                data[y * to_stride..y * to_stride + row_bytes].copy_from_slice(&rows[y * from_stride..y * from_stride + row_bytes]);
            }
        }
    });
    surface.set_device_scale(scale as f64, scale as f64);
    let _ = cr.set_source_surface(&surface, 0.0, 0.0);
    let _ = cr.paint();
    layer.last_ms = began.elapsed().as_secs_f64() * 1000.0;
    if menu {
        shell.menu_frames += 1;
    }
    if out.needs_repaint {
        let area = area.clone();
        glib::timeout_add_local_once(Duration::from_millis(30), move || area.queue_draw());
    }
}

fn modifiers(input: &mut UiInput, state: gdk::ModifierType) {
    input.modifiers.shift = state.contains(gdk::ModifierType::SHIFT_MASK);
    input.modifiers.command = state.contains(gdk::ModifierType::CONTROL_MASK);
    input.modifiers.alt = state.contains(gdk::ModifierType::MOD1_MASK);
}

fn pick(state: &mut State, menu: bool) -> &mut Layer {
    if menu { &mut state.menu } else { &mut state.main }
}

/// Feeds a widget's pointer events to a layer.
fn pointer_events(area: &gtk::DrawingArea, state: &Rc<RefCell<State>>, menu: bool) {
    area.add_events(
        gdk::EventMask::POINTER_MOTION_MASK
            | gdk::EventMask::BUTTON_PRESS_MASK
            | gdk::EventMask::BUTTON_RELEASE_MASK
            | gdk::EventMask::SCROLL_MASK
            | gdk::EventMask::SMOOTH_SCROLL_MASK
            | gdk::EventMask::LEAVE_NOTIFY_MASK
            | gdk::EventMask::KEY_PRESS_MASK
            | gdk::EventMask::FOCUS_CHANGE_MASK,
    );
    area.connect_motion_notify_event({
        let state = state.clone();
        move |area, event| {
            let (x, y) = event.position();
            let mut state = state.borrow_mut();
            pick(&mut state, menu).input.pointer = Some(vec2(x as f32, y as f32));
            area.queue_draw();
            glib::Propagation::Proceed
        }
    });
    area.connect_leave_notify_event({
        let state = state.clone();
        move |area, _| {
            pick(&mut state.borrow_mut(), menu).input.pointer = None;
            area.queue_draw();
            glib::Propagation::Proceed
        }
    });
    area.connect_button_press_event({
        let state = state.clone();
        move |area, event| {
            if event.event_type() != gdk::EventType::ButtonPress {
                return glib::Propagation::Proceed;
            }
            if !menu {
                area.grab_focus();
            }
            let mut state = state.borrow_mut();
            if !menu {
                state.shell.native_focused();
            }
            let input = &mut pick(&mut state, menu).input;
            let (x, y) = event.position();
            input.pointer = Some(vec2(x as f32, y as f32));
            let button = if event.button() == 3 { &mut input.secondary } else { &mut input.primary };
            *button = ButtonState { down: true, pressed: true, released: false };
            area.queue_draw();
            glib::Propagation::Stop
        }
    });
    area.connect_button_release_event({
        let state = state.clone();
        move |area, event| {
            let mut state = state.borrow_mut();
            let input = &mut pick(&mut state, menu).input;
            let button = if event.button() == 3 { &mut input.secondary } else { &mut input.primary };
            button.down = false;
            button.released = true;
            area.queue_draw();
            glib::Propagation::Stop
        }
    });
    area.connect_scroll_event({
        let state = state.clone();
        move |area, event| {
            let (dx, dy) = event.delta();
            let (dx, dy) = match event.direction() {
                gdk::ScrollDirection::Up => (0.0, 1.0),
                gdk::ScrollDirection::Down => (0.0, -1.0),
                _ => (-dx, -dy),
            };
            pick(&mut state.borrow_mut(), menu).input.wheel += vec2(dx as f32 * 40.0, dy as f32 * 40.0);
            area.queue_draw();
            glib::Propagation::Stop
        }
    });
}

/// The keys FabricUI knows, from GDK's.
fn key_of(key: gdk::keys::Key, command: bool) -> Option<Key> {
    use gdk::keys::constants as k;
    Some(match key {
        k::Left => Key::Left,
        k::Right => Key::Right,
        k::Up => Key::Up,
        k::Down => Key::Down,
        k::Home => Key::Home,
        k::End => Key::End,
        k::BackSpace => Key::Backspace,
        k::Delete => Key::Delete,
        k::Return | k::KP_Enter => Key::Enter,
        k::Escape => Key::Escape,
        k::Tab | k::ISO_Left_Tab => Key::Tab,
        _ if command => match key.to_lower().to_unicode()? {
            'a' => Key::A,
            'c' => Key::C,
            'v' => Key::V,
            'x' => Key::X,
            'z' => Key::Z,
            _ => return None,
        },
        _ => return None,
    })
}

pub fn run(check: bool) -> i32 {
    gtk::init().expect("GTK");
    let gpu = Gpu::new(wgpu::Instance::default(), None);
    let state = Rc::new(RefCell::new(State { shell: Shell::new("GTK", check), main: Layer::new(&gpu), menu: Layer::new(&gpu), gpu, start: Instant::now(), exit: 0 }));

    let window = gtk::Window::new(gtk::WindowType::Toplevel);
    window.set_title("Task Proxy hybrid window (GTK)");
    window.set_default_size(1100, 720);
    let overlay = gtk::Overlay::new();
    window.add(&overlay);

    // The native UI fills the window, under everything.
    let area = gtk::DrawingArea::new();
    area.set_can_focus(true);
    overlay.add(&area);

    // The page fills what the nav and header leave.
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    page.set_margin_start(NAV_W as i32);
    page.set_margin_top(HEADER_H as i32);
    page.set_halign(gtk::Align::Fill);
    page.set_valign(gtk::Align::Fill);
    overlay.add_overlay(&page);
    let (sender, messages) = mpsc::channel::<String>();
    let webview = WebViewBuilder::new()
        .with_html(crate::PAGE)
        .with_ipc_handler(move |request| {
            let _ = sender.send(request.body().clone());
        })
        .build_gtk(&page)
        .expect("the webview");

    // The menu, in a layer over the page.
    let menu = gtk::DrawingArea::new();
    menu.set_size_request(MENU_SIZE.x as i32, MENU_SIZE.y as i32);
    menu.set_halign(gtk::Align::Start);
    menu.set_valign(gtk::Align::Start);
    menu.set_margin_start(MENU_POS.x as i32);
    menu.set_margin_top(MENU_POS.y as i32);
    menu.set_no_show_all(true);
    overlay.add_overlay(&menu);

    area.connect_draw({
        let state = state.clone();
        move |area, cr| {
            draw_layer(&mut state.borrow_mut(), area, cr, false);
            glib::Propagation::Stop
        }
    });
    menu.connect_draw({
        let state = state.clone();
        move |area, cr| {
            draw_layer(&mut state.borrow_mut(), area, cr, true);
            glib::Propagation::Stop
        }
    });
    pointer_events(&area, &state, false);
    pointer_events(&menu, &state, true);

    // Keys, with IME through GTK's input method.
    let im = gtk::IMMulticontext::new();
    area.connect_realize({
        let im = im.clone();
        move |area| im.set_client_window(area.window().as_ref())
    });
    im.connect_commit({
        let (state, area) = (state.clone(), area.clone());
        move |_, text| {
            let mut state = state.borrow_mut();
            state.main.input.events.push(InputEvent::Text(text.to_string()));
            if !text.is_ascii() {
                state.shell.note(format!("IME typed in the native field: {text}"));
            }
            area.queue_draw();
        }
    });
    area.connect_focus_in_event({
        let im = im.clone();
        move |_, _| {
            im.focus_in();
            glib::Propagation::Proceed
        }
    });
    area.connect_focus_out_event({
        let im = im.clone();
        move |_, _| {
            im.focus_out();
            glib::Propagation::Proceed
        }
    });
    area.connect_key_press_event({
        let (state, im) = (state.clone(), im.clone());
        move |area, event| {
            let command = event.state().contains(gdk::ModifierType::CONTROL_MASK);
            if command && event.keyval().to_lower() == gdk::keys::constants::s {
                state.borrow_mut().shell.save("native UI");
                area.queue_draw();
                return glib::Propagation::Stop;
            }
            if !command && im.filter_keypress(event) {
                return glib::Propagation::Stop;
            }
            let mut state = state.borrow_mut();
            modifiers(&mut state.main.input, event.state());
            if event.keyval() == gdk::keys::constants::Escape && state.shell.menu_open {
                state.shell.set_menu(false);
            } else if let Some(key) = key_of(event.keyval(), command) {
                state.main.input.events.push(InputEvent::Key(key));
            }
            area.queue_draw();
            // Tab is FabricUI's: it hands focus to the page itself.
            glib::Propagation::Stop
        }
    });

    window.connect_delete_event(|_, _| {
        gtk::main_quit();
        glib::Propagation::Proceed
    });

    // Messages from the page, the checks, and what the shell asks for.
    glib::timeout_add_local(Duration::from_millis(16), {
        let (state, area, menu, window) = (state.clone(), area.clone(), menu.clone(), window.clone());
        let im = im.clone();
        move || {
            let commands = {
                let mut state = state.borrow_mut();
                let mut heard = false;
                while let Ok(message) = messages.try_recv() {
                    state.shell.page_message(&message);
                    heard = true;
                }
                state.shell.tick();
                if heard || state.shell.check.is_some() {
                    area.queue_draw();
                }
                if let Some(field) = state.shell.probe.find(Role::TextField, "Type here, IME too") {
                    let rect = field.rect;
                    im.set_cursor_location(&gdk::Rectangle::new(rect.min.x as i32, rect.min.y as i32, rect.width() as i32, rect.height() as i32));
                }
                std::mem::take(&mut state.shell.commands)
            };
            // Run with the state let go: focus changes call back into the handlers above.
            for command in commands {
                match command {
                    Command::Eval(script) => {
                        let _ = webview.evaluate_script(&script);
                    }
                    Command::FocusPage { last } => {
                        let _ = webview.focus();
                        let _ = webview.evaluate_script(&format!("hybrid.focusEdge('{}')", if last { "last" } else { "first" }));
                    }
                    Command::FocusNative => {
                        area.grab_focus();
                        area.queue_draw();
                    }
                    Command::Resize(size) => window.resize(size.x as i32, size.y as i32),
                    Command::Menu(open) => {
                        menu.set_visible(open);
                        menu.queue_draw();
                        area.queue_draw();
                    }
                    Command::Exit(code) => {
                        let mut state = state.borrow_mut();
                        state.exit = code;
                        println!("last frame drawn and read back in {:.1} ms", state.main.last_ms);
                        gtk::main_quit();
                    }
                }
            }
            glib::ControlFlow::Continue
        }
    });

    window.show_all();
    gtk::main();
    let exit = state.borrow().exit;
    drop(state);
    exit
}

#[cfg(test)]
mod tests {
    use super::*;
    use gdk::keys::constants as k;

    #[test]
    fn gtk_keys_become_fabric_uis() {
        assert_eq!((key_of(k::Tab, false), key_of(k::ISO_Left_Tab, false), key_of(k::Return, false)), (Some(Key::Tab), Some(Key::Tab), Some(Key::Enter)));
        assert_eq!((key_of(k::Left, false), key_of(k::BackSpace, false), key_of(k::Escape, false)), (Some(Key::Left), Some(Key::Backspace), Some(Key::Escape)));
        // Letters are shortcuts only with Ctrl, whichever case
        assert_eq!((key_of(k::c, true), key_of(k::C, true), key_of(k::c, false)), (Some(Key::C), Some(Key::C), None));
        assert_eq!(key_of(k::q, true), None);
    }

    #[test]
    fn gtk_modifiers_become_fabric_uis() {
        let mut input = UiInput::default();
        modifiers(&mut input, gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::CONTROL_MASK);
        assert!(input.modifiers.shift && input.modifiers.command && !input.modifiers.alt);
        modifiers(&mut input, gdk::ModifierType::MOD1_MASK);
        assert!(!input.modifiers.shift && input.modifiers.alt);
    }
}
