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
use winit::dpi::{LogicalPosition, LogicalSize};
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};
use wry::{WebContext, WebView};

struct ProxySender(Mutex<EventLoopProxy<UiMessage>>);

impl UiSender for ProxySender {
    fn send(&self, message: UiMessage) {
        if let Ok(proxy) = self.0.lock() {
            let _ = proxy.send_event(message);
        }
    }
}

struct Gpu {
    adapter: wgpu::Adapter,
    device: wgpu::Device,
    queue: wgpu::Queue,
}

struct Surface {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    renderer: fabric_ui::UiRenderer,
    ctx: Context,
    input: WinitInput,
}

impl Surface {
    /// The window's inner size in points.
    fn size(&self) -> Vec2 {
        let ppp = self.window.scale_factor() as f32;
        let size = self.window.inner_size();
        vec2(size.width as f32 / ppp, size.height as f32 / ppp)
    }

    fn resize(&mut self, gpu: &Gpu, width: u32, height: u32) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        self.surface.configure(&gpu.device, &self.config);
    }

    fn present(&mut self, gpu: &Gpu, out: &FrameOutput) {
        let frame = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(frame)
            | wgpu::CurrentSurfaceTexture::Suboptimal(frame) => frame,
            _ => {
                self.surface.configure(&gpu.device, &self.config);
                return;
            }
        };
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
        let clear = clear_color(self.ctx.theme.panel_bg, self.config.format.is_srgb());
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
        frame.present();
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
fn bounds(page: fabric_ui::Rect) -> wry::Rect {
    wry::Rect {
        position: LogicalPosition::new(page.min.x as f64, page.min.y as f64).into(),
        size: LogicalSize::new(page.width() as f64, page.height() as f64).into(),
    }
}

struct App {
    app: AppCtx,
    ui: Arc<dyn UiSender>,
    shell: Shell,
    gpu: Option<Gpu>,
    main: Option<Surface>,
    start: Instant,
    closing: bool,
    /// The isolated web views native pages show (websites in pages, HTML previews), and what asks for a frame.
    sites: crate::site_view::Hosted<WebView>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl App {
    fn draw(&mut self) {
        let (Some(gpu), Some(main)) = (&self.gpu, &mut self.main) else {
            return;
        };
        let ppp = main.window.scale_factor() as f32;
        main.ctx.set_pixels_per_point(ppp);
        main.input.pixels_per_point = ppp;
        let size = main.size();
        let input = main.input.take(self.start.elapsed().as_secs_f64());
        let shell = &mut self.shell;
        let out = main
            .ctx
            .run(input, Rect::from_min_size(vec2(0.0, 0.0), size), |ui| {
                shell.window_ui(ui, size)
            });
        main.present(gpu, &out);
        if out.needs_repaint {
            main.window.request_redraw();
        }
        self.sync_sites();
    }

    /// Makes, places, shows and hides the isolated web views as the native page asked this frame (in the window's
    /// coordinates, as it's drawn in the window), and runs what was asked of them.
    fn sync_sites(&mut self) {
        let Some(main) = &self.main else { return };
        let frame = self.shell.take_sites();
        for url in &frame.open {
            let _ = open::that_detached(url);
        }
        let _ = self.sites.stale(&frame.requests, 600);
        let data_dir = self.app.data_dir().unwrap_or_default();
        for request in &frame.requests {
            if self.sites.views.get(&request.key).is_some_and(|(_, shown)| *shown != request.content) {
                self.sites.views.remove(&request.key);
            }
            if !self.sites.views.contains_key(&request.key) {
                let crate::site_view::Hosted { contexts, views, .. } = &mut self.sites;
                let context = contexts.entry(request.data.clone()).or_insert_with(|| WebContext::new(Some(crate::site_view::data_folder(&data_dir, &request.data))));
                match crate::site_view::builder(context, &request.key, &request.content, frame.events.clone(), self.wake.clone()).with_bounds(bounds(request.rect)).build_as_child(&*main.window) {
                    Ok(view) => {
                        views.insert(request.key.clone(), (view, request.content.clone()));
                    }
                    Err(err) => eprintln!("A website couldn't be shown: {err}"),
                }
            }
            if let Some((view, _)) = self.sites.views.get(&request.key) {
                let _ = view.set_bounds(bounds(request.rect));
                let _ = view.set_visible(true);
            }
        }
        for (key, (view, _)) in &self.sites.views {
            if !frame.requests.iter().any(|r| r.key == *key) {
                let _ = view.set_visible(false);
            }
        }
        for (key, command) in &frame.commands {
            if let Some((view, _)) = self.sites.views.get(key) {
                crate::site_view::run(view, command);
            }
        }
    }

}

impl ApplicationHandler<UiMessage> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.main.is_some() {
            return;
        }
        let attributes = Window::default_attributes()
            .with_title("Task Proxy")
            .with_inner_size(LogicalSize::new(1600.0, 900.0));
        let window = match event_loop.create_window(attributes) {
            Ok(window) => Arc::new(window),
            Err(err) => {
                eprintln!("The window couldn't open: {err}");
                event_loop.exit();
                return;
            }
        };
        let instance = wgpu::Instance::default();
        let surface = instance
            .create_surface(window.clone())
            .expect("a surface for the window");
        let options = wgpu::RequestAdapterOptions {
            compatible_surface: Some(&surface),
            ..Default::default()
        };
        let adapter =
            pollster::block_on(instance.request_adapter(&options)).expect("no GPU adapter");
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default()))
                .expect("no GPU device");
        let gpu = Gpu {
            adapter,
            device,
            queue,
        };
        let caps = surface.get_capabilities(&gpu.adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            // (Not an sRGB one, so colours blend in sRGB values as a browser blends them, as the GTK
            // window's do; fabric_ui's offscreen `texture_format`)
            .find(|format| !format.is_srgb())
            .unwrap_or(caps.formats[0]);
        let size = window.inner_size();
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&gpu.device, &config);
        let mut ctx = Context::new();
        ctx.set_pixels_per_point(window.scale_factor() as f32);
        let main = Surface {
            renderer: fabric_ui::UiRenderer::new(&gpu.device, format),
            input: WinitInput::new(window.scale_factor() as f32),
            window,
            surface,
            config,
            ctx,
        };
        main.window.set_ime_allowed(true);
        self.gpu = Some(gpu);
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
            UiMessage::Show => {
                if let Some(main) = &self.main {
                    main.window.set_minimized(false);
                    main.window.focus_window();
                }
            }
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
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
                    taskproxy::app::spawn(async move {
                        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                        let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "close_ready", taskproxy::commands::Args::new(serde_json::json!({})).expect("args")).await;
                        taskproxy::lifecycle::save_on_close(&app).await;
                        ui.send(UiMessage::Closed);
                    });
                }
            }
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::Resized(size) => {
                if let Some(gpu) = &self.gpu {
                    main.resize(gpu, size.width, size.height);
                }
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
        // WebKitGTK runs on GTK's loop, so on Linux it's turned alongside winit's.
        #[cfg(target_os = "linux")]
        {
            while fabric_gtk::gtk::events_pending() {
                fabric_gtk::gtk::main_iteration_do(false);
            }
            event_loop.set_control_flow(winit::event_loop::ControlFlow::WaitUntil(
                Instant::now() + std::time::Duration::from_millis(10),
            ));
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
        let ui = ui.clone();
        crate::single::listen(listener, move || ui.send(UiMessage::Show));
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
    let mut window = App {
        shell,
        sites: crate::site_view::Hosted::default(),
        wake,
        app: app.clone(),
        ui,
        gpu: None,
        main: None,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::layout;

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

    #[test]
    fn a_web_view_goes_where_it_was_asked_in_logical_points() {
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
