//! The window on Windows and macOS: a winit window drawn with wgpu, holding the native header and nav, with the
//! isolated web views a native page shows (a website in a page, an HTML preview) as its children
//! (`build_as_child`), as the Hybrid Window Spike found works there.

use crate::shell::Shell;
use crate::ui::{UiMessage, UiSender};
use fabric_ui::winit_input::WinitInput;
use fabric_ui::{Context, FrameOutput, Rect, Vec2, vec2};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use taskproxy::app::AppCtx;
use winit::application::ApplicationHandler;
#[cfg(feature = "web-view")]
use winit::dpi::LogicalPosition;
use winit::dpi::LogicalSize;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::window::{Fullscreen, Window, WindowId, WindowLevel};
#[cfg(feature = "web-view")]
use wry::{WebContext, WebView};

struct ProxySender(Mutex<EventLoopProxy<UiMessage>>);

impl UiSender for ProxySender {
    fn send(&self, message: UiMessage) {
        if let Ok(proxy) = self.0.lock() {
            let _ = proxy.send_event(message);
        }
    }
}

/// What a frame asks of the system's clipboard.
#[derive(Debug, PartialEq)]
enum ClipboardAsk {
    /// Text copied or cut in the UI, to put on it.
    Copy(String),
    /// The paste shortcut was pressed: its text, to paste (`UiMessage::Paste`).
    Paste,
}

/// What the frame `out` asks of the clipboard: its text copied, and its text read when the paste shortcut wants it
/// (`WinitInput::wants_paste`).
fn clipboard_asks(out: &FrameOutput, wants_paste: bool) -> Vec<ClipboardAsk> {
    let mut asks: Vec<ClipboardAsk> = out.copied_text.iter().cloned().map(ClipboardAsk::Copy).collect();
    if wants_paste {
        asks.push(ClipboardAsk::Paste);
    }
    asks
}

struct Gpu {
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

/// What a window draws on: its view's size in pixels, and its scale. Read once for each frame, so what's laid out,
/// drawn and pressed all go by the same size. (2026-12-25, macOS: the page was laid out to the window's content area
/// and drawn as large as the last resize event said, while the view shown, which the pointer's places are in, was a
/// third size in full screen, with a tab bar, or after a change of monitor: room was left under the page, and presses
/// landed beside what was seen.)
#[derive(Clone, Copy, Debug, PartialEq)]
struct Canvas {
    pixels: [u32; 2],
    scale: f64,
}

impl Canvas {
    fn of(window: &Window) -> Canvas {
        let scale = window.scale_factor();
        #[cfg(target_os = "macos")]
        if let Some(points) = mac_view::size(window) {
            return Canvas::of_points(points, scale);
        }
        let size = window.inner_size();
        Canvas { pixels: [size.width.max(1), size.height.max(1)], scale }
    }

    /// A view `points` wide and tall, on a screen of `scale` pixels to a point.
    #[cfg_attr(not(target_os = "macos"), allow(dead_code))]
    fn of_points(points: (f64, f64), scale: f64) -> Canvas {
        let pixels = |v: f64| (v * scale).round().max(1.0) as u32;
        Canvas { pixels: [pixels(points.0), pixels(points.1)], scale }
    }

    /// Its size in points, which the UI is laid out in.
    fn points(&self) -> Vec2 {
        let scale = self.scale as f32;
        vec2(self.pixels[0] as f32 / scale, self.pixels[1] as f32 / scale)
    }
}

/// The size of the view winit draws and takes the pointer in, which its `inner_size` (the window's content area)
/// isn't always.
#[cfg(target_os = "macos")]
mod mac_view {
    use objc2::encode::{Encode, Encoding};
    use objc2::msg_send;
    use objc2::runtime::AnyObject;
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Pair(f64, f64);

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Point(Pair);

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Size(Pair);

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Bounds {
        origin: Point,
        size: Size,
    }

    // SAFETY: laid out as `CGPoint`.
    unsafe impl Encode for Point {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }

    // SAFETY: laid out as `CGSize`.
    unsafe impl Encode for Size {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }

    // SAFETY: laid out as `CGRect`.
    unsafe impl Encode for Bounds {
        const ENCODING: Encoding = Encoding::Struct("CGRect", &[Point::ENCODING, Size::ENCODING]);
    }

    /// The view's width and height in points.
    pub fn size(window: &winit::window::Window) -> Option<(f64, f64)> {
        // (winit gives the handle only on the main thread, where a view may be asked)
        let RawWindowHandle::AppKit(handle) = window.window_handle().ok()?.as_raw() else { return None };
        let view = handle.ns_view.as_ptr().cast::<AnyObject>();
        // SAFETY: the window's NSView, alive as long as the window borrowed here; `bounds` takes nothing and gives a
        // CGRect.
        let bounds: Bounds = unsafe { msg_send![&*view, bounds] };
        let Size(Pair(width, height)) = bounds.size;
        (width >= 1.0 && height >= 1.0).then_some((width, height))
    }
}

/// Why a frame wasn't shown.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Missed {
    /// The window can't be seen: it's drawn once it can (`WindowEvent::Occluded`, which only macOS sends).
    Hidden,
    /// There was no picture to draw into.
    NoPicture,
}

/// How long until a frame that was `missed` is drawn again (None: once the window says it's seen again, where the
/// system says so): what's on the screen is otherwise the last frame, maybe of another size.
fn again_in(missed: Missed, says_when_seen: bool) -> Option<std::time::Duration> {
    match missed {
        Missed::Hidden if says_when_seen => None,
        Missed::Hidden => Some(std::time::Duration::from_secs(1)),
        Missed::NoPicture => Some(std::time::Duration::from_millis(100)),
    }
}

/// When a window's next frame is due after `out`: when it asked, or sooner if it wasn't `shown`.
fn next_frame<T>(out: &FrameOutput, shown: &Result<T, Missed>, now: Instant) -> Option<Instant> {
    let again = shown.as_ref().err().and_then(|missed| again_in(*missed, cfg!(target_os = "macos")));
    [out.repaint_delay(), again].into_iter().flatten().min().map(|wait| now + wait)
}

struct Surface {
    window: Arc<Window>,
    canvas: Canvas,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: fabric_ui::UiRenderer,
    ctx: Context,
    input: WinitInput,
}

impl Surface {
    /// A surface for `window` on `gpu`, drawn in a format that blends as the GTK window's do.
    fn new(gpu: &Gpu, window: Arc<Window>, surface: wgpu::Surface<'static>) -> Surface {
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            // (Not an sRGB one, so colours blend in sRGB values as a browser blends them, as the GTK
            // window's do; fabric_ui's offscreen `texture_format`)
            .find(|format| !format.has_srgb_suffix())
            .unwrap_or(caps.formats[0]);
        let canvas = Canvas::of(&window);
        let config = wgpu::SurfaceConfiguration {
            color_space: wgpu::SurfaceColorSpace::Auto,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: canvas.pixels[0],
            height: canvas.pixels[1],
            present_mode: crate::graphics::present_mode(crate::graphics::waits()),
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&gpu.device, &config);
        let mut ctx = Context::new();
        ctx.set_pixels_per_point(canvas.scale as f32);
        Surface {
            renderer: fabric_ui::UiRenderer::new(&gpu.device, format),
            input: WinitInput::new(canvas.scale as f32),
            window,
            canvas,
            surface,
            config,
            ctx,
        }
    }

    /// The size it's drawn at, in points.
    fn size(&self) -> Vec2 {
        self.canvas.points()
    }

    /// Takes the window's size and scale as they are now, for the frame about to be laid out: whatever the last
    /// resize event said, or however the window changed without one.
    fn fit(&mut self, gpu: &Gpu) {
        self.canvas = Canvas::of(&self.window);
        let ppp = self.canvas.scale as f32;
        self.ctx.set_pixels_per_point(ppp);
        self.input.pixels_per_point = ppp;
        let [width, height] = self.canvas.pixels;
        if (self.config.width, self.config.height) != (width, height) {
            self.config.width = width;
            self.config.height = height;
            self.surface.configure(&gpu.device, &self.config);
        }
    }

    /// Draws `out` and shows it, saying how long it waited for a picture to draw into, drew, and showed it, or why
    /// it wasn't shown.
    fn present(&mut self, gpu: &Gpu, out: &FrameOutput, under: fabric_ui::Color) -> Result<[std::time::Duration; 3], Missed> {
        // (Waiting for the screen's refresh or not, as Graphics has it now)
        let mode = crate::graphics::present_mode(crate::graphics::waits());
        if self.config.present_mode != mode {
            self.config.present_mode = mode;
            self.surface.configure(&gpu.device, &self.config);
        }
        let began = Instant::now();
        let mut tried = false;
        let frame = loop {
            match self.surface.get_current_texture() {
                wgpu::CurrentSurfaceTexture::Success(frame) | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => break frame,
                wgpu::CurrentSurfaceTexture::Occluded => return Err(Missed::Hidden),
                wgpu::CurrentSurfaceTexture::Outdated if !tried => {
                    tried = true;
                    self.surface.configure(&gpu.device, &self.config);
                }
                _ => {
                    self.surface.configure(&gpu.device, &self.config);
                    return Err(Missed::NoPicture);
                }
            }
        };
        let acquired = Instant::now();
        let view = frame.texture.create_view(&Default::default());
        let target = [self.config.width, self.config.height];
        let ppp = self.ctx.pixels_per_point();
        self.renderer.prepare(
            &gpu.device,
            &gpu.queue,
            &mut self.ctx.fonts,
            out,
            target,
            ppp,
        );
        let clear = clear_color(under, self.config.format.has_srgb_suffix());
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                    depth_slice: None,
                })],
                ..Default::default()
            });
            self.renderer.paint(&mut pass, target);
        }
        gpu.queue.submit([encoder.finish()]);
        let drawn = Instant::now();
        gpu.queue.present(frame);
        Ok([acquired - began, drawn - acquired, drawn.elapsed()])
    }
}

/// The colour under the UI, as wgpu takes it: an sRGB surface takes linear values.
fn clear_color(color: fabric_ui::Color, srgb: bool) -> wgpu::Color {
    let channel = |c: f32| {
        let c = c as f64;
        if !srgb {
            c
        } else if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let [r, g, b, a] = color.0;
    wgpu::Color {
        r: channel(r),
        g: channel(g),
        b: channel(b),
        a: a as f64,
    }
}

/// A rect of the window, in logical points, as wry places a web view.
#[cfg(feature = "web-view")]
fn bounds(page: fabric_ui::Rect) -> wry::Rect {
    wry::Rect {
        position: LogicalPosition::new(page.min.x as f64, page.min.y as f64).into(),
        size: LogicalSize::new(page.width() as f64, page.height() as f64).into(),
    }
}

/// The screen saver's window on one monitor.
struct SaverSurface {
    surface: Surface,
    /// When its next frame is due, when it moves.
    next: Option<Instant>,
}

/// The screen saver while it shows: a window on each monitor, which saver, since when, and what decides someone's
/// back.
struct Saver {
    surfaces: Vec<SaverSurface>,
    kind: crate::screen_saver::Saver,
    started: Instant,
    wake: crate::screen_saver::Wake,
}

/// A key, button, wheel, touch or pointer move in a saver's window, for `Wake` (the pointer's place on the screen,
/// where the system says where the window is).
fn seen_of(event: &WindowEvent, window_at: Option<(f64, f64)>) -> Option<crate::screen_saver::Seen> {
    use crate::screen_saver::Seen;
    use winit::event::{ElementState, TouchPhase};
    match event {
        WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => Some(Seen::Press),
        WindowEvent::MouseInput { state: ElementState::Pressed, .. } | WindowEvent::MouseWheel { .. } => Some(Seen::Press),
        WindowEvent::Touch(touch) if touch.phase == TouchPhase::Started => Some(Seen::Press),
        WindowEvent::CursorMoved { position, .. } => {
            let (x, y) = window_at.unwrap_or_default();
            Some(Seen::Pointer((position.x + x) as f32, (position.y + y) as f32))
        }
        _ => None,
    }
}

/// Whether `event` in Task Proxy's own window is someone using this computer.
fn is_input(event: &WindowEvent) -> bool {
    matches!(event, WindowEvent::KeyboardInput { .. } | WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. } | WindowEvent::CursorMoved { .. } | WindowEvent::Touch(_))
}

/// How long help's window rests after a move before, over the main window, it goes back into the page.
const HELP_REST: std::time::Duration = std::time::Duration::from_millis(400);

struct App {
    app: AppCtx,
    ui: Arc<dyn UiSender>,
    shell: Shell,
    gpu: Option<Gpu>,
    instance: Option<wgpu::Instance>,
    main: Option<Surface>,
    /// When the main window asked for its next frame, with nothing happening (`FrameOutput::repaint_after`).
    main_next: Option<Instant>,
    saver: Option<Saver>,
    /// Help detached into a borderless window of its own (`Shell::help_window_ui`), when frames are next due in it,
    /// and where the pointer is in it (points).
    help: Option<Surface>,
    help_next: Option<Instant>,
    help_pointer: Vec2,
    /// Where the pointer was last seen over the main window (pixels), for help dragged out of it to open under it.
    main_pointer: Option<winit::dpi::PhysicalPosition<f64>>,
    /// When help's window last moved: once it rests over the main window, it goes back into the page there.
    help_moved: Option<Instant>,
    /// When the main window's first input since its last frame came (for Graphics' input waiting for a frame).
    input_since: Option<Instant>,
    start: Instant,
    closing: bool,
    /// The isolated web views native pages show (websites in pages, HTML previews), and what asks for a frame.
    #[cfg(feature = "web-view")]
    sites: crate::site_view::Hosted<WebView, WebContext>,
    /// Their addresses as last told, where that's told, and when they're next looked at (while any shows a website).
    #[cfg(feature = "web-view")]
    addresses: crate::site_view::Addresses,
    #[cfg(feature = "web-view")]
    site_events: Option<crate::site_view::Events>,
    #[cfg(feature = "web-view")]
    addresses_next: Option<Instant>,
    /// Asks for a frame (a web view's page loaded).
    #[cfg_attr(not(feature = "web-view"), allow(dead_code))]
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl App {
    fn draw(&mut self) {
        let (Some(gpu), Some(main)) = (&self.gpu, &mut self.main) else {
            return;
        };
        main.fit(gpu);
        let size = main.size();
        let began = Instant::now();
        let input = main.input.take(self.start.elapsed().as_secs_f64());
        let had_input = crate::ui::had_input(&input);
        let shell = &mut self.shell;
        let out = main
            .ctx
            .run(input, Rect::from_min_size(vec2(0.0, 0.0), size), |ui| {
                shell.window_ui(ui, size)
            });
        let laid_out = began.elapsed();
        let under = main.ctx.theme.panel_bg;
        let shown = main.present(gpu, &out, under);
        // (Measured only while Graphics measures frames)
        let input_since = self.input_since.take();
        if crate::graphics::measuring()
            && let Ok([acquire, draw, show]) = shown
        {
            let ms = |d: std::time::Duration| d.as_secs_f64() * 1000.0;
            crate::graphics::record("Window", crate::graphics::Sample {
                at: Instant::now(),
                total: ms(began.elapsed()),
                stages: Some(crate::graphics::Stages { layout: ms(laid_out), acquire: ms(acquire), draw: ms(draw), show: ms(show) }),
                wait: input_since.map(|at| ms(began.saturating_duration_since(at))),
            });
        }
        // The pointer's look and the input method follow the frame, and text copied or pasted goes through the
        // system's clipboard (2026-12-06: the winit window did neither, so nothing copied left the app and Ctrl+V
        // pasted nothing on Windows and macOS)
        let focused = main.ctx.focused();
        main.input.apply_output(&main.window, &out, focused);
        // Files dragged past the window's edge go on as the system's drag, the button's release with them
        if !out.files_dragged_out.is_empty() {
            fabric_ui::winit_drag::drag_files(&main.window, &out.files_dragged_out);
            main.input.let_go();
            main.window.request_redraw();
        }
        for ask in clipboard_asks(&out, main.input.wants_paste(&out)) {
            let (app, ui) = (self.app.clone(), self.ui.clone());
            taskproxy::app::spawn(async move {
                let (name, args) = match &ask {
                    ClipboardAsk::Copy(text) => ("copy_text", serde_json::json!({ "text": text })),
                    ClipboardAsk::Paste => ("read_clipboard_text", serde_json::json!({})),
                };
                let Ok(args) = taskproxy::commands::Args::new(args) else { return };
                let result = taskproxy::commands::from_window(&app, crate::host::WINDOW, name, args).await;
                if let (ClipboardAsk::Paste, Ok(text)) = (ask, result)
                    && let Some(text) = text.as_str().filter(|t| !t.is_empty())
                {
                    ui.send(UiMessage::Paste(text.to_string()));
                }
            });
        }
        if out.needs_repaint || had_input {
            main.window.request_redraw();
        }
        self.main_next = next_frame(&out, &shown, Instant::now());
        self.sync_sites();
        // (The page shown, so its help, may have changed)
        if let Some(help) = &self.help {
            help.window.request_redraw();
        }
    }

    /// Puts help back in the page when its window rests over the main window, at the place it rests (points from
    /// the main window's corner).
    fn attach_dropped_help(&mut self) {
        let (Some(help), Some(main)) = (&self.help, &self.main) else { return };
        let (Ok(h), Ok(m)) = (help.window.outer_position(), main.window.inner_position()) else { return };
        let (hs, ms) = (help.window.outer_size(), main.window.inner_size());
        let rect = |x: i32, y: i32, w: u32, h: u32| Rect::from_min_size(vec2(x as f32, y as f32), vec2(w as f32, h as f32));
        if crate::shell::Shell::help_dropped_on(rect(h.x, h.y, hs.width, hs.height), rect(m.x, m.y, ms.width, ms.height)) {
            let k = main.window.scale_factor() as f32;
            self.shell.attach_help_at(vec2((h.x - m.x) as f32 / k, (h.y - m.y) as f32 / k));
            main.window.request_redraw();
        }
    }

    /// Opens the detached Help window when the shell has help detached, and closes it when not: borderless, kept
    /// above other windows, sized as it was left.
    fn sync_help(&mut self, event_loop: &ActiveEventLoop) {
        match (self.shell.help_detached, self.help.is_some()) {
            (true, false) => {
                let (Some(gpu), Some(instance)) = (&self.gpu, &self.instance) else { return };
                let size = self.shell.help_window_size;
                // Dragged out of the main window: opened under the pointer, held where the panel was
                let drag = self.shell.help_drag_out.take();
                let under = match (drag, &self.main, self.main_pointer) {
                    (Some(g), Some(main), Some(p)) => main.window.inner_position().ok().map(|at| {
                        let k = main.window.scale_factor();
                        winit::dpi::PhysicalPosition::new(at.x as f64 + p.x - g.x as f64 * k, at.y as f64 + p.y - g.y as f64 * k)
                    }),
                    _ => None,
                };
                let attributes = with_app_icon(
                    Window::default_attributes()
                        .with_title("Task Proxy Help")
                        .with_decorations(false)
                        .with_window_level(WindowLevel::AlwaysOnTop)
                        .with_inner_size(LogicalSize::new(size.x as f64, size.y as f64)),
                );
                let attributes = match under {
                    Some(at) => attributes.with_position(at),
                    None => attributes,
                };
                let Ok(window) = event_loop.create_window(attributes).map(Arc::new) else { return };
                // (The drag carried on by the system, the button still held)
                if under.is_some() {
                    let _ = window.drag_window();
                }
                let Ok(surface) = instance.create_surface(window.clone()) else { return };
                window.request_redraw();
                self.help = Some(Surface::new(gpu, window, surface));
            }
            (false, true) => {
                self.help = None;
                self.help_next = None;
                if let Some(main) = &self.main {
                    main.window.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn draw_help(&mut self) {
        let (Some(gpu), Some(help)) = (&self.gpu, &mut self.help) else { return };
        help.fit(gpu);
        let size = help.size();
        let input = help.input.take(self.start.elapsed().as_secs_f64());
        let had_input = crate::ui::had_input(&input);
        let shell = &mut self.shell;
        let out = help.ctx.run(input, Rect::from_min_size(vec2(0.0, 0.0), size), |ui| shell.help_window_ui(ui));
        let under = help.ctx.theme.popup_bg;
        let shown = help.present(gpu, &out, under);
        let focused = help.ctx.focused();
        help.input.apply_output(&help.window, &out, focused);
        if out.needs_repaint || had_input {
            help.window.request_redraw();
        }
        self.help_next = next_frame(&out, &shown, Instant::now());
        // (Attach or Close shows in the app's window)
        if !self.shell.help_detached
            && let Some(main) = &self.main
        {
            main.window.request_redraw();
        }
    }

    /// An event in the detached Help window: drawn, sized, moved or sized by the system from its header or corner,
    /// closed (as Close), or its input.
    fn help_event(&mut self, event: WindowEvent) {
        let Some(help) = &mut self.help else { return };
        match &event {
            WindowEvent::RedrawRequested => return self.draw_help(),
            WindowEvent::Resized(_) | WindowEvent::Occluded(false) => {
                if let Some(gpu) = &self.gpu {
                    help.fit(gpu);
                }
                self.shell.help_window_size = help.size();
                help.window.request_redraw();
                return;
            }
            WindowEvent::CloseRequested => {
                self.shell.close_help_window();
                return;
            }
            WindowEvent::Moved(_) => {
                self.help_moved = Some(Instant::now());
                return;
            }
            WindowEvent::CursorMoved { position, .. } => {
                let ppp = help.window.scale_factor();
                self.help_pointer = vec2((position.x / ppp) as f32, (position.y / ppp) as f32);
            }
            WindowEvent::MouseInput { state: winit::event::ElementState::Pressed, button: winit::event::MouseButton::Left, .. } => {
                match crate::shell::help_window_grab(self.help_pointer, help.size()) {
                    Some(crate::shell::HelpGrab::Move) => {
                        let _ = help.window.drag_window();
                        return;
                    }
                    Some(crate::shell::HelpGrab::Resize) => {
                        let _ = help.window.drag_resize_window(winit::window::ResizeDirection::SouthEast);
                        return;
                    }
                    None => {}
                }
            }
            _ => {}
        }
        if help.input.on_event(&event) {
            help.window.request_redraw();
        }
    }

    /// Shows the screen saver over every monitor, unless it shows already.
    fn show_saver(&mut self, event_loop: &ActiveEventLoop) {
        let (Some(gpu), Some(instance)) = (&self.gpu, &self.instance) else { return };
        if self.saver.is_some() {
            return;
        }
        let mut surfaces = Vec::new();
        for monitor in event_loop.available_monitors() {
            let attributes = Window::default_attributes()
                .with_title("Task Proxy Screen Saver")
                .with_decorations(false)
                .with_window_level(WindowLevel::AlwaysOnTop)
                .with_position(monitor.position())
                .with_inner_size(monitor.size())
                .with_fullscreen(Some(Fullscreen::Borderless(Some(monitor))));
            let Ok(window) = event_loop.create_window(attributes).map(Arc::new) else { continue };
            let Ok(surface) = instance.create_surface(window.clone()) else { continue };
            window.set_cursor_visible(false);
            window.focus_window();
            window.request_redraw();
            surfaces.push(SaverSurface { surface: Surface::new(gpu, window, surface), next: None });
        }
        if surfaces.is_empty() {
            return;
        }
        self.saver = Some(Saver { surfaces, kind: crate::screen_saver::config(&self.app).saver, started: Instant::now(), wake: crate::screen_saver::Wake::default() });
        crate::screen_saver::shown(true);
    }

    fn hide_saver(&mut self) {
        if self.saver.take().is_some() {
            crate::screen_saver::shown(false);
        }
    }

    fn draw_saver(&mut self, at: usize) {
        let (Some(gpu), Some(saver)) = (&self.gpu, &mut self.saver) else { return };
        let (kind, t) = (saver.kind, saver.started.elapsed().as_secs_f64());
        let Some(s) = saver.surfaces.get_mut(at) else { return };
        let main = &mut s.surface;
        main.fit(gpu);
        let size = main.size();
        let input = main.input.take(self.start.elapsed().as_secs_f64());
        let out = main.ctx.run(input, Rect::from_min_size(vec2(0.0, 0.0), size), |ui| {
            let rect = ui.max_rect();
            crate::saver_art::paint(ui, kind, rect, t, crate::saver_art::Pace::Full, false);
        });
        let shown = main.present(gpu, &out, fabric_ui::Color::BLACK);
        s.next = next_frame(&out, &shown, Instant::now());
    }

    /// An event in a saver's window: drawn, sized, or someone back.
    fn saver_event(&mut self, at: usize, event: WindowEvent) {
        match &event {
            WindowEvent::RedrawRequested => return self.draw_saver(at),
            WindowEvent::Resized(_) | WindowEvent::Occluded(false) => {
                if let Some(s) = self.saver.as_mut().and_then(|s| s.surfaces.get_mut(at)) {
                    s.surface.window.request_redraw();
                }
                return;
            }
            WindowEvent::CloseRequested => return self.hide_saver(),
            _ => {}
        }
        let Some(saver) = &mut self.saver else { return };
        let window_at = saver.surfaces.get(at).and_then(|s| s.surface.window.inner_position().ok()).map(|p| (p.x as f64, p.y as f64));
        if let Some(seen) = seen_of(&event, window_at)
            && saver.wake.seen(seen, saver.started.elapsed())
        {
            self.hide_saver();
        }
    }

    /// Makes, places, shows and hides the isolated web views as the native page asked this frame (in the window's
    /// coordinates, as it's drawn in the window), and runs what was asked of them.
    fn sync_sites(&mut self) {
        let frame = self.shell.take_sites();
        for url in &frame.open {
            let _ = open::that_detached(url);
        }
        #[cfg(feature = "web-view")]
        self.host_sites(&frame);
    }

    #[cfg(feature = "web-view")]
    fn host_sites(&mut self, frame: &crate::shell::SiteFrame) {
        let Some(main) = &self.main else { return };
        let _ = self.sites.stale(&frame.requests, 600);
        let data_dir = self.app.data_dir().unwrap_or_default();
        let popups: Vec<_> = main.ctx.popup_rects().iter().map(|(id, rect)| (*rect, main.ctx.popup_hits(*id).map(<[Rect]>::to_vec))).collect();
        for request in &frame.requests {
            if self.sites.views.get(&request.key).is_some_and(|(_, shown)| *shown != request.content) {
                self.sites.views.remove(&request.key);
            }
            if !self.sites.views.contains_key(&request.key) {
                let crate::site_view::Hosted { contexts, views, .. } = &mut self.sites;
                let context = contexts.entry(request.data.clone()).or_insert_with(|| WebContext::new(Some(crate::site_view::data_folder(&data_dir, &request.data))));
                match crate::site_view::builder(context, &request.key, &request.content, frame.events.clone(), self.wake.clone()).with_bounds(bounds(request.rect)).build_as_child(&*main.window) {
                    Ok(view) => {
                        crate::site_view::load_address(&view, &request.content);
                        views.insert(request.key.clone(), (view, request.content.clone()));
                    }
                    Err(err) => eprintln!("A website couldn't be shown: {err}"),
                }
            }
            if let Some((view, _)) = self.sites.views.get(&request.key) {
                let _ = view.set_bounds(bounds(request.rect));
                // (The window's children are over all it draws: one under a menu, dialog or drawer is hidden for it)
                let _ = view.set_visible(!crate::site_view::covered(request.rect, &popups));
            }
        }
        for (key, (view, _)) in &self.sites.views {
            if !frame.requests.iter().any(|r| r.key == *key) {
                let _ = view.set_visible(false);
            }
        }
        for (key, command) in &frame.commands {
            if let Some((view, _)) = self.sites.views.get(key) {
                crate::site_view::run(view, key, command, &frame.events, &self.wake);
            }
        }
        self.site_events = Some(frame.events.clone());
        // (Only while one shows: nothing wakes the app for sites out of sight)
        if !frame.requests.iter().any(|r| matches!(r.content, crate::site_view::Content::Url(_))) {
            self.addresses_next = None;
        } else if self.addresses_next.is_none() {
            self.addresses_next = Some(Instant::now() + crate::site_view::Addresses::EVERY);
        }
    }

    /// Tells the websites' addresses that changed since they were last looked at: a site that changes its pages itself
    /// loads nothing that would tell it.
    #[cfg(feature = "web-view")]
    fn tell_addresses(&mut self) {
        let Some(events) = &self.site_events else { return };
        let now = self.sites.views.iter().filter(|(_, (_, content))| matches!(content, crate::site_view::Content::Url(_))).filter_map(|(key, (view, _))| Some((key.clone(), view.url().ok()?))).collect();
        let changed = self.addresses.changed(now);
        if !changed.is_empty() {
            if let Ok(mut events) = events.lock() {
                events.extend(changed);
            }
            (self.wake)();
        }
    }

}

/// The main window as it was left (`window_state`, which this window keeps in physical pixels): its size, place and
/// whether it was maximized, never smaller than the least; with nothing saved, 1600 by 900 points. Its place is kept
/// only when it lands on one of `monitors` (`window_state::place_on`). (2026-12-09: it was saved on close but never
/// read, so the window always opened at the same size and place.)
fn main_attributes(saved: Option<&crate::window_state::WindowState>, monitors: &[crate::window_state::Monitor]) -> winit::window::WindowAttributes {
    use crate::window_state::{MIN_HEIGHT, MIN_WIDTH};
    let attributes = Window::default_attributes()
        .with_title("Task Proxy")
        .with_min_inner_size(LogicalSize::new(MIN_WIDTH as f64, MIN_HEIGHT as f64));
    let Some(state) = saved else {
        return attributes.with_inner_size(LogicalSize::new(1600.0, 900.0));
    };
    let attributes = attributes
        .with_inner_size(winit::dpi::PhysicalSize::new(state.width.max(1) as u32, state.height.max(1) as u32))
        .with_maximized(state.maximized);
    match crate::window_state::place_on(state, monitors) {
        Some((x, y)) => attributes.with_position(winit::dpi::PhysicalPosition::new(x, y)),
        None => attributes,
    }
}

/// The monitors there are now, as `window_state` takes them.
fn monitors_of(event_loop: &ActiveEventLoop) -> Vec<crate::window_state::Monitor> {
    event_loop
        .available_monitors()
        .map(|m| {
            let (at, size) = (m.position(), m.size());
            crate::window_state::Monitor { x: at.x, y: at.y, width: size.width, height: size.height }
        })
        .collect()
}

/// The window and its taskbar button show the app's icon, from the exe's own (`win_resources::ICON_ID`): without it,
/// Windows shows the generic one. Elsewhere the bundle or the desktop entry gives it.
#[cfg(windows)]
fn with_app_icon(attributes: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    use winit::platform::windows::{IconExtWindows, WindowAttributesExtWindows};
    let icon = |size| winit::window::Icon::from_resource(crate::win_resources::ICON_ID, Some(size)).ok();
    attributes
        .with_window_icon(icon(winit::dpi::PhysicalSize::new(32, 32)))
        .with_taskbar_icon(icon(winit::dpi::PhysicalSize::new(256, 256)))
}

#[cfg(not(windows))]
fn with_app_icon(attributes: winit::window::WindowAttributes) -> winit::window::WindowAttributes {
    attributes
}

impl ApplicationHandler<UiMessage> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.main.is_some() {
            return;
        }
        let saved = self.app.data_dir().ok().and_then(|dir| crate::window_state::saved(&dir));
        let attributes = with_app_icon(main_attributes(saved.as_ref(), &monitors_of(event_loop)));
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(err) => {
                eprintln!("The window couldn't open: {err}");
                event_loop.exit();
                return;
            }
        };
        // The graphics API Graphics asked for, else (or where it can't be used here) wgpu's own choice
        crate::graphics::load(&self.app);
        let choice = crate::graphics::backend_choice(&taskproxy::shell_view::app_value(&self.app, crate::graphics::BACKEND_KEY));
        let found = |backends: Option<wgpu::Backends>| {
            let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
            if let Some(backends) = backends {
                descriptor.backends = backends;
            }
            let instance = wgpu::Instance::new(descriptor);
            let surface = instance.create_surface(window.clone()).ok()?;
            let options = wgpu::RequestAdapterOptions { compatible_surface: Some(&surface), ..Default::default() };
            let adapter = pollster::block_on(instance.request_adapter(&options)).ok()?;
            Some((instance, surface, adapter))
        };
        let chosen = crate::graphics::backends_for(choice);
        let (found, fell_back) = match chosen.and_then(|backends| found(Some(backends))) {
            Some(found) => (Some(found), None),
            None => (found(None), chosen.and_then(|_| crate::graphics::BACKENDS.iter().find(|(id, _)| *id == choice).map(|(_, name)| *name))),
        };
        let (instance, surface, adapter) = found.expect("no GPU adapter");
        crate::graphics::set_adapter(crate::graphics::Adapter::of(&adapter.get_info(), true, fell_back));
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .expect("no GPU device");
        let gpu = Gpu {
            adapter,
            device,
            queue,
        };
        let main = Surface::new(&gpu, window, surface);
        main.window.set_ime_allowed(true);
        self.gpu = Some(gpu);
        self.instance = Some(instance);
        main.window.request_redraw();
        self.main = Some(main);
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, message: UiMessage) {
        match message {
            UiMessage::Redraw => {
                if let Some(main) = &self.main {
                    main.window.request_redraw();
                }
            }
            UiMessage::Title(title) => {
                if let Some(main) = &self.main {
                    main.window.set_title(&title);
                }
            }
            UiMessage::Closed => event_loop.exit(),
            // (As the close button does: saving first)
            UiMessage::CloseRequested => {
                if let Some(id) = self.main.as_ref().map(|main| main.window.id()) {
                    self.window_event(event_loop, id, WindowEvent::CloseRequested);
                }
            }
            UiMessage::Paste(text) => {
                if let Some(main) = &mut self.main {
                    main.input.paste(text);
                    main.window.request_redraw();
                }
            }
            UiMessage::ScreenSaver(true) => self.show_saver(event_loop),
            UiMessage::ScreenSaver(false) => self.hide_saver(),
            UiMessage::Show => {
                if let Some(main) = &self.main {
                    main.window.set_minimized(false);
                    main.window.focus_window();
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if let Some(at) = self.saver.as_ref().and_then(|s| s.surfaces.iter().position(|s| s.surface.window.id() == id)) {
            return self.saver_event(at, event);
        }
        if self.help.as_ref().is_some_and(|h| h.window.id() == id) {
            return self.help_event(event);
        }
        if let WindowEvent::CursorMoved { position, .. } = &event {
            self.main_pointer = Some(*position);
        }
        // This computer is in use while its window has input, for the screen saver where the system can't say
        match &event {
            WindowEvent::Focused(focused) => {
                crate::screen_saver::focus_changed(*focused);
                if *focused {
                    crate::files::window_focused();
                    if let Some(main) = &self.main {
                        main.window.request_redraw();
                    }
                }
            }
            event if is_input(event) => {
                crate::screen_saver::local_input();
                if crate::graphics::measuring() {
                    self.input_since.get_or_insert_with(Instant::now);
                }
            }
            _ => {}
        }
        let Some(main) = &mut self.main else { return };
        match &event {
            WindowEvent::CloseRequested => {
                // Saves everything first, then ends.
                if !self.closing {
                    self.closing = true;
                    if let Ok(dir) = self.app.data_dir() {
                        let size = main.window.inner_size();
                        let saved = crate::window_state::WindowState {
                            position: main.window.outer_position().ok().map(|at| (at.x, at.y)),
                            width: size.width as i32,
                            height: size.height as i32,
                            maximized: main.window.is_maximized(),
                        };
                        if let Err(err) = crate::window_state::save(&dir, &saved) {
                            eprintln!("The window's size couldn't be kept: {err}");
                        }
                    }
                    self.shell.flush_for_close();
                    let (app, ui) = (self.app.clone(), self.ui.clone());
                    // What the screens keep once typing pauses is sent first, then the backend is told it may save
                    // (it waits for the window, as it did for the web page)
                    after_sends(app.turns(), async move {
                        let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "close_ready", taskproxy::commands::Args::new(serde_json::json!({})).expect("args")).await;
                        taskproxy::lifecycle::save_on_close(&app).await;
                        ui.send(UiMessage::Closed);
                    });
                }
            }
            WindowEvent::RedrawRequested => self.draw(),
            // (Each frame takes the window's size as it is then, `Surface::fit`. Seen again, it's drawn: a frame made
            // while it was hidden wasn't shown)
            WindowEvent::Resized(_) | WindowEvent::Occluded(false) => {
                main.window.request_redraw();
            }
            _ => {
                if main.input.on_event(&event) {
                    main.window.request_redraw();
                }
            }
        }
        let _ = event_loop;
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.sync_help(event_loop);
        // Frames asked for later (the screen saver's, a preview's, glyphs tried again) drawn when due
        let now = Instant::now();
        let mut soonest: Option<Instant> = None;
        if let (Some(due), Some(help)) = (self.help_next, &self.help) {
            if due <= now {
                self.help_next = None;
                help.window.request_redraw();
            } else {
                soonest = Some(due);
            }
        }
        if let (Some(due), Some(main)) = (self.main_next, &self.main) {
            if due <= now {
                self.main_next = None;
                main.window.request_redraw();
            } else {
                soonest = Some(soonest.map_or(due, |at| at.min(due)));
            }
        }
        #[cfg(feature = "web-view")]
        if let Some(due) = self.addresses_next {
            if due <= now {
                self.tell_addresses();
            }
            let due = if due <= now { now + crate::site_view::Addresses::EVERY } else { due };
            self.addresses_next = Some(due);
            soonest = Some(soonest.map_or(due, |at| at.min(due)));
        }
        // Help's window resting over the main window after a move: back in the page, where it was let go
        if let Some(moved) = self.help_moved {
            let due = moved + HELP_REST;
            if due <= now {
                self.help_moved = None;
                self.attach_dropped_help();
            } else {
                soonest = Some(soonest.map_or(due, |at| at.min(due)));
            }
        }
        for s in self.saver.iter_mut().flat_map(|s| s.surfaces.iter_mut()) {
            match s.next {
                Some(due) if due <= now => {
                    s.next = None;
                    s.surface.window.request_redraw();
                }
                Some(due) => soonest = Some(soonest.map_or(due, |at| at.min(due))),
                None => {}
            }
        }
        event_loop.set_control_flow(match soonest {
            Some(at) => winit::event_loop::ControlFlow::WaitUntil(at),
            None => winit::event_loop::ControlFlow::Wait,
        });
        // WebKitGTK runs on GTK's loop, so on Linux it's turned alongside winit's.
        #[cfg(target_os = "linux")]
        {
            while fabric_gtk::gtk::events_pending() {
                fabric_gtk::gtk::main_iteration_do(false);
            }
            let pump = Instant::now() + std::time::Duration::from_millis(10);
            event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(soonest.map_or(pump, |at| at.min(pump))));
        }
        let _ = event_loop;
    }
}

pub fn run(
    app: AppCtx,
    host: crate::host::NativeHost,
    listener: Option<std::net::TcpListener>,
) -> i32 {
    #[cfg(target_os = "linux")]
    {
        // Child webviews only work on X11, so GTK and winit both use it (through XWayland on a Wayland desktop).
        // SAFETY: set before the window's threads start; the services' threads don't read these.
        unsafe { std::env::set_var("GDK_BACKEND", "x11") };
        // WebKit's DMA-BUF renderer makes GLX errors on X11, which winit's X error handler panics on.
        if std::env::var_os("WEBKIT_DISABLE_DMABUF_RENDERER").is_none() {
            // SAFETY: as above.
            unsafe { std::env::set_var("WEBKIT_DISABLE_DMABUF_RENDERER", "1") };
        }
        if let Err(err) = fabric_gtk::gtk::init() {
            eprintln!("GTK couldn't start: {err}");
            return 1;
        }
    }
    let mut builder = EventLoop::<UiMessage>::with_user_event();
    #[cfg(target_os = "linux")]
    {
        use winit::platform::x11::EventLoopBuilderExtX11;
        builder.with_x11();
    }
    let event_loop = match builder.build() {
        Ok(event_loop) => event_loop,
        Err(err) => {
            eprintln!("The window couldn't open: {err}");
            return 1;
        }
    };
    let ui: Arc<dyn UiSender> = Arc::new(ProxySender(Mutex::new(event_loop.create_proxy())));
    let _ = host.ui.set(ui.clone());
    crate::ui::close_on_signals(ui.clone());
    if let Some(listener) = listener {
        crate::single::hear(listener, app.data_dir().ok(), ui.clone());
    }
    let wake: Arc<dyn Fn() + Send + Sync> = {
        let ui = ui.clone();
        Arc::new(move || ui.send(UiMessage::Redraw))
    };
    let mut shell = Shell::new(app.clone(), wake.clone());
    // The app's data and projects read, and the project last open opened, as app.js did
    shell.core.start();
    // (The tray icon shows the window and closes it through these)
    shell.window = Some(ui.clone());
    // (Help dragged past the window's edge opens in a window of its own, where the system carries the drag on: this
    // window runs on X11, Windows and macOS, never Wayland)
    shell.help_drag_out_ok = true;
    // The screen saver: shown when asked, and asked by its watcher when this computer is idle
    crate::screen_saver::attach(ui.clone());
    crate::screen_saver::watch(app.clone());
    let mut window = App {
        shell,
        #[cfg(feature = "web-view")]
        sites: crate::site_view::Hosted::default(),
        #[cfg(feature = "web-view")]
        addresses: crate::site_view::Addresses::default(),
        #[cfg(feature = "web-view")]
        site_events: None,
        #[cfg(feature = "web-view")]
        addresses_next: None,
        wake,
        app: app.clone(),
        ui,
        gpu: None,
        instance: None,
        main: None,
        main_next: None,
        saver: None,
        help: None,
        help_next: None,
        help_pointer: vec2(0.0, 0.0),
        main_pointer: None,
        help_moved: None,
        input_since: None,
        start: Instant::now(),
        closing: false,
    };
    let code = match event_loop.run_app(&mut window) {
        Ok(()) => 0,
        Err(err) => {
            eprintln!("The window stopped: {err}");
            1
        }
    };
    taskproxy::lifecycle::shutdown(&app);
    code
}

/// Runs `work` once every data patch the screens sent before it has landed (`taskproxy::app::spawn_ordered` runs
/// them in turn): as a window closes, the drafts `Shell::flush_for_close` sent go before `close_ready` and the save,
/// rather than a guessed wait standing in for them. The queue is let go of at once, so the work's own patches can't
/// wait on it.
pub(crate) fn after_sends(turns: std::sync::Arc<taskproxy::app::OrderedTurns>, work: impl std::future::Future<Output = ()> + Send + 'static) {
    let (sent, all_sent) = tokio::sync::oneshot::channel::<()>();
    taskproxy::app::spawn_ordered(turns, async move {
        let _ = sent.send(());
    });
    drop(taskproxy::app::spawn(async move {
        // (Dropped unsent only with the runtime, when nothing more runs)
        if all_sent.await.is_ok() {
            work.await;
        }
    }));
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A window closing waits for the drafts' patches sent before it, however long they take: it waited 50 ms and
    /// went on, so a slow patch landed after the save.
    #[test]
    fn closing_waits_for_the_patches_sent_before_it() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let order = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        let (done, closed) = std::sync::mpsc::channel();
        {
            let order = order.clone();
            taskproxy::app::spawn_ordered(app.turns(), async move {
                let _ = released.await;
                order.lock().unwrap().push("draft");
            });
        }
        {
            let order = order.clone();
            after_sends(app.turns(), async move {
                order.lock().unwrap().push("close");
                done.send(()).unwrap();
            });
        }
        // Still held back while the draft hasn't landed: nothing has closed, however long that takes
        assert!(closed.recv_timeout(std::time::Duration::from_millis(200)).is_err(), "it waits for the draft");
        release.send(()).unwrap();
        closed.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
        assert_eq!(*order.lock().unwrap(), ["draft", "close"]);
    }

    /// A Mac's view 1200 by 772 points on a 2x screen: the page is laid out over exactly the pixels drawn, and a
    /// press at the view's bottom edge is at the page's bottom edge, at any scale and after a change of it.
    #[test]
    fn a_page_is_laid_out_drawn_and_pressed_at_the_views_size() {
        let mut input = WinitInput::new(1.0);
        for (points, scale, pixels) in [((1200.0, 772.0), 2.0, [2400, 1544]), ((1200.0, 772.0), 1.0, [1200, 772]), ((1001.5, 700.25), 1.5, [1502, 1050])] {
            let canvas = Canvas::of_points(points, scale);
            assert_eq!(canvas.pixels, pixels);
            let size = canvas.points();
            assert!((size.x * scale as f32 - pixels[0] as f32).abs() < 0.01 && (size.y * scale as f32 - pixels[1] as f32).abs() < 0.01, "{size:?}");
            input.pixels_per_point = canvas.scale as f32;
            let corner = winit::dpi::LogicalPosition::new(points.0, points.1).to_physical(scale);
            input.on_event(&WindowEvent::CursorMoved { device_id: winit::event::DeviceId::dummy(), position: corner });
            let at = input.take(0.0).pointer.expect("the pointer");
            assert!((at.x - size.x).abs() < 1.0 && (at.y - size.y).abs() < 1.0, "{at:?} in {size:?}");
        }
        assert_eq!(Canvas::of_points((0.0, 0.0), 2.0).pixels, [1, 1], "never nothing to draw on");
    }

    /// A frame that couldn't be shown is drawn again (2026-12-25: it was dropped, leaving the last one, maybe of
    /// another size, on the screen until something else happened).
    #[test]
    fn a_frame_not_shown_is_drawn_again() {
        let mut ctx = Context::new();
        ctx.fonts.set_system_fonts(false);
        let still = ctx.run(Default::default(), Rect::from_min_size(vec2(0.0, 0.0), vec2(100.0, 100.0)), |_| {});
        let now = Instant::now();
        assert_eq!(next_frame(&still, &Ok(()), now), still.repaint_delay().map(|wait| now + wait), "shown: only when it asks");
        assert!(next_frame(&still, &Err::<(), _>(Missed::NoPicture), now).is_some_and(|at| at <= now + std::time::Duration::from_millis(100)));
        assert_eq!(again_in(Missed::Hidden, true), None, "macOS says when it's seen again");
        assert!(again_in(Missed::Hidden, false).is_some());
    }

    #[test]
    fn a_saver_window_sees_presses_and_where_the_pointer_is_on_the_screen() {
        use crate::screen_saver::Seen;
        let moved = WindowEvent::CursorMoved { device_id: winit::event::DeviceId::dummy(), position: winit::dpi::PhysicalPosition::new(10.0, 20.0) };
        assert_eq!(seen_of(&moved, Some((1920.0, 0.0))), Some(Seen::Pointer(1930.0, 20.0)), "on the second monitor");
        assert_eq!(seen_of(&moved, None), Some(Seen::Pointer(10.0, 20.0)));
        let wheel = WindowEvent::MouseWheel { device_id: winit::event::DeviceId::dummy(), delta: winit::event::MouseScrollDelta::LineDelta(0.0, 1.0), phase: winit::event::TouchPhase::Moved };
        assert_eq!(seen_of(&wheel, None), Some(Seen::Press));
        let released = WindowEvent::MouseInput { device_id: winit::event::DeviceId::dummy(), state: winit::event::ElementState::Released, button: winit::event::MouseButton::Left };
        assert_eq!(seen_of(&released, None), None, "the click that started it, let go");
        assert!(is_input(&wheel) && !is_input(&WindowEvent::Focused(true)));
    }

    /// Text copied in the window goes to the clipboard, and the paste shortcut reads it (2026-12-06: the winit
    /// window, on Windows and macOS, did neither).
    #[test]
    fn a_frame_copies_its_text_and_the_paste_shortcut_reads_the_clipboard() {
        let mut ctx = Context::new();
        ctx.fonts.set_system_fonts(false);
        let mut text = String::from("copy me");
        let mut frame = |ctx: &mut Context, events: Vec<fabric_ui::InputEvent>| {
            let input = fabric_ui::UiInput { events, modifiers: fabric_ui::Modifiers::COMMAND, ..Default::default() };
            ctx.run(input, Rect::from_min_size(vec2(0.0, 0.0), vec2(400.0, 200.0)), |ui| {
                ui.text_edit(&mut text, "Field");
            })
        };
        let id = frame(&mut ctx, Vec::new()).access.find(fabric_ui::Role::TextInput, "Field").expect("the field").id;
        ctx.request_focus(id);
        // (Focus arriving selects the whole text)
        frame(&mut ctx, Vec::new());
        let out = frame(&mut ctx, vec![fabric_ui::InputEvent::Key(fabric_ui::Key::C)]);
        assert_eq!(clipboard_asks(&out, false), vec![ClipboardAsk::Copy(String::from("copy me"))]);
        let out = frame(&mut ctx, Vec::new());
        assert_eq!(clipboard_asks(&out, true), vec![ClipboardAsk::Paste]);
        assert!(clipboard_asks(&out, false).is_empty());
    }

    /// The window opens as it was left: the size, place and maximized it was saved with on close, never smaller than
    /// the least, and at 1600 by 900 points the first time.
    #[test]
    fn the_window_opens_as_it_was_left() {
        use winit::dpi::{PhysicalPosition, PhysicalSize, Position, Size};
        let dir = tempfile::tempdir().unwrap();
        assert!(crate::window_state::saved(dir.path()).is_none());
        let fresh = main_attributes(None, &[]);
        assert_eq!(fresh.inner_size, Some(Size::from(LogicalSize::new(1600.0, 900.0))));
        assert_eq!((fresh.position, fresh.maximized), (None, false));
        let left = crate::window_state::WindowState { position: Some((-1200, 40)), width: 2000, height: 1300, maximized: true };
        crate::window_state::save(dir.path(), &left).unwrap();
        let monitors = [crate::window_state::Monitor { x: -1920, y: 0, width: 1920, height: 1080 }, crate::window_state::Monitor { x: 0, y: 0, width: 2560, height: 1440 }];
        let again = main_attributes(crate::window_state::saved(dir.path()).as_ref(), &monitors);
        assert_eq!(again.inner_size, Some(Size::from(PhysicalSize::new(2000u32, 1300u32))));
        assert_eq!(again.position, Some(Position::from(PhysicalPosition::new(-1200, 40))));
        assert!(again.maximized);
        assert_eq!(again.min_inner_size, Some(Size::from(LogicalSize::new(800.0, 600.0))));
        // Its monitors unplugged since, another there now: the system places it
        let elsewhere = [crate::window_state::Monitor { x: 5000, y: 0, width: 1920, height: 1080 }];
        let moved = main_attributes(crate::window_state::saved(dir.path()).as_ref(), &elsewhere);
        assert_eq!(moved.position, None);
    }

    #[test]
    fn the_clear_colour_is_the_themes_panel_in_the_surfaces_space() {
        let grey = fabric_ui::Color([0.5, 0.5, 0.5, 1.0]);
        assert_eq!(
            clear_color(grey, false),
            wgpu::Color {
                r: 0.5,
                g: 0.5,
                b: 0.5,
                a: 1.0
            }
        );
        let linear = clear_color(grey, true);
        assert!((linear.r - 0.214).abs() < 0.001, "{linear:?}");
        assert_eq!(clear_color(fabric_ui::Color::BLACK, true).r, 0.0);
    }

    #[cfg(feature = "web-view")]
    #[test]
    fn a_web_view_goes_where_it_was_asked_in_logical_points() {
        use crate::shell::layout;
        let page = layout(vec2(900.0, 600.0), true, false, false, false).page;
        let b = bounds(page);
        assert_eq!(
            b.position,
            LogicalPosition::new(page.min.x as f64, page.min.y as f64).into()
        );
        assert_eq!(
            b.size,
            LogicalSize::new(page.width() as f64, page.height() as f64).into()
        );
    }
}
