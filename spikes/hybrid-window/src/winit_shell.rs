//! The window as a winit window drawn with wgpu, with the webview inside it as a child (`build_as_child`), and a
//! second winit window for the menu drawn over the page. This is the way for Windows and macOS.
//!
//! On Linux it only works on X11 (through XWayland on a Wayland desktop), and there keys never reach the page: wry
//! makes the page's X window itself, and GTK doesn't take key events for it even with X's focus on it. Linux uses
//! the GTK backend instead, on X11 and Wayland alike; this one is kept there to compare how they draw.

use crate::gpu::{self, Gpu, SurfaceTarget};
use crate::shell::{Command, MENU_POS, MENU_SIZE, Shell, page_rect};
use fabric_ui::winit_input::WinitInput;
use fabric_ui::{Context, Vec2, vec2};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition};
use winit::event::{ElementState, Ime, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key, NamedKey};
use winit::window::{Window, WindowAttributes, WindowId};
use wry::{WebView, WebViewBuilder};

/// Wakes the event loop when the page posts a message.
#[derive(Debug)]
pub struct Wake;

struct Surface {
    window: Arc<Window>,
    target: SurfaceTarget,
    ctx: Context,
    input: WinitInput,
}

impl Surface {
    fn new(gpu: &Gpu, window: Arc<Window>) -> Surface {
        let surface = gpu.instance.create_surface(window.clone()).expect("a surface for the window");
        let size = window.inner_size();
        let target = SurfaceTarget::new(gpu, surface, size.width, size.height);
        let mut ctx = Context::new();
        ctx.set_pixels_per_point(window.scale_factor() as f32);
        Surface { input: WinitInput::new(window.scale_factor() as f32), window, target, ctx }
    }

    /// The window's inner size in points.
    fn size(&self) -> Vec2 {
        let ppp = self.window.scale_factor() as f32;
        let size = self.window.inner_size();
        vec2(size.width as f32 / ppp, size.height as f32 / ppp)
    }
}

struct App {
    shell: Shell,
    gpu: Option<Gpu>,
    main: Option<Surface>,
    menu: Option<Surface>,
    webview: Option<WebView>,
    messages: mpsc::Receiver<String>,
    sender: mpsc::Sender<String>,
    proxy: EventLoopProxy<Wake>,
    start: Instant,
    command_key: bool,
    exit: i32,
}

fn bounds(window: Vec2) -> wry::Rect {
    let page = page_rect(window);
    wry::Rect { position: LogicalPosition::new(page.min.x as f64, page.min.y as f64).into(), size: LogicalSize::new(page.width() as f64, page.height() as f64).into() }
}

/// The menu's window, above the main window and moving with it.
fn menu_attributes(main: &Window) -> WindowAttributes {
    let attributes = Window::default_attributes()
        .with_title("Menu")
        .with_decorations(false)
        .with_resizable(false)
        .with_inner_size(LogicalSize::new(MENU_SIZE.x as f64, MENU_SIZE.y as f64))
        .with_position(menu_position(main));
    #[cfg(target_os = "windows")]
    {
        // An owned window floats above its owner, as a menu does, and isn't clipped by the webview's child window.
        use winit::platform::windows::WindowAttributesExtWindows;
        use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let mut attributes = attributes.with_skip_taskbar(true);
        if let Ok(handle) = main.window_handle()
            && let RawWindowHandle::Win32(handle) = handle.as_raw()
        {
            attributes = attributes.with_owner_window(handle.hwnd.get());
        }
        attributes
    }
    #[cfg(not(target_os = "windows"))]
    {
        use winit::raw_window_handle::HasWindowHandle;
        let parent = main.window_handle().expect("the main window's handle").as_raw();
        // SAFETY: the main window outlives the menu, which is closed before it.
        unsafe { attributes.with_parent_window(Some(parent)) }
    }
}

/// Where the menu goes: relative to the parent on X11, on the screen elsewhere.
fn menu_position(main: &Window) -> winit::dpi::Position {
    if cfg!(target_os = "linux") {
        LogicalPosition::new(MENU_POS.x as f64, MENU_POS.y as f64).into()
    } else {
        let scale = main.scale_factor();
        let origin = main.inner_position().unwrap_or_default();
        PhysicalPosition::new(origin.x + (MENU_POS.x as f64 * scale) as i32, origin.y + (MENU_POS.y as f64 * scale) as i32).into()
    }
}

impl App {
    fn draw_main(&mut self) {
        let (Some(gpu), Some(main)) = (&self.gpu, &mut self.main) else { return };
        let ppp = main.window.scale_factor() as f32;
        main.ctx.set_pixels_per_point(ppp);
        main.input.pixels_per_point = ppp;
        self.shell.ppp = ppp;
        let size = main.size();
        let input = main.input.take(self.start.elapsed().as_secs_f64());
        let shell = &mut self.shell;
        let out = gpu::frame(&mut main.ctx, input, size, |ui| shell.ui(ui, size));
        main.target.present(gpu, &mut main.ctx, &out);
        if out.needs_repaint {
            main.window.request_redraw();
        }
        // Where IME's candidate window goes: under the native field.
        if let Some(field) = self.shell.probe.find(crate::probe::Role::TextField, "Type here, IME too") {
            main.window.set_ime_cursor_area(LogicalPosition::new(field.rect.min.x as f64, field.rect.min.y as f64), LogicalSize::new(field.rect.width() as f64, field.rect.height() as f64));
        }
    }

    fn draw_menu(&mut self) {
        let (Some(gpu), Some(menu)) = (&self.gpu, &mut self.menu) else { return };
        let ppp = menu.window.scale_factor() as f32;
        menu.ctx.set_pixels_per_point(ppp);
        menu.input.pixels_per_point = ppp;
        let size = menu.size();
        let input = menu.input.take(self.start.elapsed().as_secs_f64());
        let shell = &mut self.shell;
        let out = gpu::frame(&mut menu.ctx, input, size, |ui| shell.menu_ui(ui, size));
        menu.target.present(gpu, &mut menu.ctx, &out);
        self.shell.menu_frames += 1;
        if out.needs_repaint {
            menu.window.request_redraw();
        }
    }

    fn run_commands(&mut self, event_loop: &ActiveEventLoop) {
        for command in std::mem::take(&mut self.shell.commands) {
            match command {
                Command::Eval(script) => {
                    if let Some(webview) = &self.webview {
                        let _ = webview.evaluate_script(&script);
                    }
                }
                Command::FocusPage { last } => {
                    if let Some(webview) = &self.webview {
                        let _ = webview.focus();
                        let _ = webview.evaluate_script(&format!("hybrid.focusEdge('{}')", if last { "last" } else { "first" }));
                    }
                }
                Command::FocusNative => {
                    if let Some(webview) = &self.webview {
                        let _ = webview.focus_parent();
                    }
                    if let Some(main) = &self.main {
                        main.window.focus_window();
                        main.window.request_redraw();
                    }
                }
                Command::Resize(size) => {
                    if let Some(main) = &self.main {
                        let _ = main.window.request_inner_size(LogicalSize::new(size.x as f64, size.y as f64));
                    }
                }
                Command::Menu(open) => {
                    if !open {
                        self.menu = None;
                    } else if let (Some(gpu), Some(main)) = (&self.gpu, &self.main) {
                        match event_loop.create_window(menu_attributes(&main.window)) {
                            Ok(window) => {
                                let menu = Surface::new(gpu, Arc::new(window));
                                menu.window.request_redraw();
                                self.menu = Some(menu);
                            }
                            Err(err) => self.shell.note(format!("the menu's window failed: {err}")),
                        }
                    }
                    if let Some(main) = &self.main {
                        main.window.request_redraw();
                    }
                }
                Command::Exit(code) => {
                    self.exit = code;
                    event_loop.exit();
                }
            }
        }
    }
}

impl ApplicationHandler<Wake> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.main.is_some() {
            return;
        }
        let attributes = Window::default_attributes().with_title("Task Proxy hybrid window (winit)").with_inner_size(LogicalSize::new(1100.0, 720.0));
        let window = Arc::new(event_loop.create_window(attributes).expect("the main window"));
        let instance = wgpu::Instance::default();
        let surface = instance.create_surface(window.clone()).expect("a surface for the window");
        let gpu = Gpu::new(instance, Some(&surface));
        let size = window.inner_size();
        let target = SurfaceTarget::new(&gpu, surface, size.width, size.height);
        let mut ctx = Context::new();
        ctx.set_pixels_per_point(window.scale_factor() as f32);
        let main = Surface { input: WinitInput::new(window.scale_factor() as f32), window, target, ctx };
        main.window.set_ime_allowed(true);
        let (sender, proxy) = (self.sender.clone(), self.proxy.clone());
        let webview = WebViewBuilder::new()
            .with_html(crate::PAGE)
            .with_bounds(bounds(main.size()))
            .with_ipc_handler(move |request| {
                let _ = sender.send(request.body().clone());
                let _ = proxy.send_event(Wake);
            })
            .build_as_child(&*main.window)
            .expect("the webview");
        self.webview = Some(webview);
        self.gpu = Some(gpu);
        main.window.request_redraw();
        self.main = Some(main);
    }

    fn user_event(&mut self, _: &ActiveEventLoop, _: Wake) {}

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        let is_menu = self.menu.as_ref().is_some_and(|menu| menu.window.id() == id);
        if is_menu {
            let menu = self.menu.as_mut().unwrap();
            match &event {
                WindowEvent::RedrawRequested => self.draw_menu(),
                WindowEvent::Resized(size) => {
                    if let Some(gpu) = &self.gpu {
                        menu.target.resize(gpu, size.width, size.height);
                    }
                    menu.window.request_redraw();
                }
                _ => {
                    if menu.input.on_event(&event) {
                        menu.window.request_redraw();
                    }
                }
            }
            self.run_commands(event_loop);
            return;
        }
        let Some(main) = &mut self.main else { return };
        match &event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => self.draw_main(),
            WindowEvent::Resized(size) => {
                if let Some(gpu) = &self.gpu {
                    main.target.resize(gpu, size.width, size.height);
                }
                if let Some(webview) = &self.webview {
                    let _ = webview.set_bounds(bounds(main.size()));
                }
                main.window.request_redraw();
            }
            WindowEvent::Moved(_) => {
                if let Some(menu) = &self.menu
                    && !cfg!(target_os = "linux")
                {
                    menu.window.set_outer_position(menu_position(&main.window));
                }
            }
            WindowEvent::Focused(true) => {
                self.shell.native_focused();
                main.window.request_redraw();
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                // FabricUI's winit input doesn't take IME yet (Phase 1): pasted, it's typed into the field.
                main.input.paste(text.clone());
                self.shell.note(format!("IME typed in the native field: {text}"));
                main.window.request_redraw();
            }
            WindowEvent::ModifiersChanged(modifiers) => {
                let state = modifiers.state();
                self.command_key = if cfg!(target_os = "macos") { state.super_key() } else { state.control_key() };
                main.input.on_event(&event);
            }
            WindowEvent::KeyboardInput { event: key, .. }
                if key.state == ElementState::Pressed && self.command_key && matches!(&key.logical_key, Key::Character(c) if c.eq_ignore_ascii_case("s")) =>
            {
                self.shell.save("native UI");
                main.window.request_redraw();
            }
            WindowEvent::KeyboardInput { event: key, .. } if key.state == ElementState::Pressed && key.logical_key == Key::Named(NamedKey::Escape) && self.shell.menu_open => {
                self.shell.set_menu(false);
            }
            _ => {
                if let WindowEvent::MouseInput { state: ElementState::Pressed, .. } = &event {
                    if self.shell.page_has_focus
                        && let Some(webview) = &self.webview
                    {
                        let _ = webview.focus_parent();
                    }
                    self.shell.native_focused();
                }
                if main.input.on_event(&event) {
                    main.window.request_redraw();
                }
            }
        }
        self.run_commands(event_loop);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let mut heard = false;
        while let Ok(message) = self.messages.try_recv() {
            self.shell.page_message(&message);
            heard = true;
        }
        self.shell.tick();
        if (heard || !self.shell.commands.is_empty() || self.shell.check.is_some())
            && let Some(main) = &self.main
        {
            main.window.request_redraw();
        }
        self.run_commands(event_loop);
        // webkit2gtk runs on GTK's loop, so on Linux it's turned alongside winit's.
        #[cfg(target_os = "linux")]
        while gtk::events_pending() {
            gtk::main_iteration_do(false);
        }
        let wake = if cfg!(target_os = "linux") || self.shell.check.is_some() { Some(Duration::from_millis(10)) } else { None };
        event_loop.set_control_flow(match wake {
            Some(after) => ControlFlow::WaitUntil(Instant::now() + after),
            None => ControlFlow::Wait,
        });
    }
}

pub fn run(check: bool) -> i32 {
    #[cfg(target_os = "linux")]
    {
        // Child webviews only work on X11, so GTK and winit both use it (through XWayland on a Wayland desktop).
        // SAFETY: set before any other thread starts.
        unsafe { std::env::set_var("GDK_BACKEND", "x11") };
        // WebKit's DMA-BUF renderer makes GLX errors on X11, which winit's error handler (for every X connection
        // in the process) reports as its own, and panics on.
        if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
            // SAFETY: as above.
            unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
        }
        gtk::init().expect("GTK");
    }
    let mut builder = EventLoop::<Wake>::with_user_event();
    #[cfg(target_os = "linux")]
    {
        use winit::platform::x11::EventLoopBuilderExtX11;
        builder.with_x11();
    }
    let event_loop = builder.build().expect("an event loop");
    let (sender, messages) = mpsc::channel();
    let mut app = App {
        shell: Shell::new("winit", check),
        gpu: None,
        main: None,
        menu: None,
        webview: None,
        messages,
        sender,
        proxy: event_loop.create_proxy(),
        start: Instant::now(),
        command_key: false,
        exit: 0,
    };
    event_loop.run_app(&mut app).expect("the event loop");
    app.exit
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_webviews_bounds_are_the_page_area_in_logical_points() {
        let b = bounds(vec2(900.0, 600.0));
        let page = page_rect(vec2(900.0, 600.0));
        assert_eq!(b.position, LogicalPosition::new(page.min.x as f64, page.min.y as f64).into());
        assert_eq!(b.size, LogicalSize::new(page.width() as f64, page.height() as f64).into());
    }
}
