//! `taskproxy-native --snapshot <file.ppm>`: draws the native window once, without a window or a webview, to compare
//! with the web app's screenshots as the native screens are made to match them. Its data folder is a new one of its
//! own (never the app's, and never the keychain), with `--project <folder>` opened in it.
//!
//! Options: `--size 1440x900`, `--project <folder>`, `--page <path>` (a route; native pages draw), `--tools <id>`
//! (the Tools drawer open on that tab), `--menu` (the start menu open, where it's shown), `--theme <name>`, `--open <file>` (a file of the project opened in Files).

use crate::shell::Shell;
use fabric_ui::{Color, Context, ImageFormat, OffscreenRenderer, Rect, UiInput, vec2};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;

/// The value after `name` in `args`.
fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2).find(|pair| pair[0] == name).map(|pair| pair[1].as_str())
}

/// `1440x900` as points.
fn size_of(text: &str) -> Option<(f32, f32)> {
    let (w, h) = text.split_once('x')?;
    Some((w.trim().parse().ok().filter(|w: &f32| *w >= 100.0)?, h.trim().parse().ok().filter(|h: &f32| *h >= 100.0)?))
}

/// Whether `args` ask for a snapshot.
pub fn asked(args: &[String]) -> bool {
    args.iter().any(|a| a == "--snapshot")
}

pub fn run(args: &[String]) -> i32 {
    let Some(path) = arg(args, "--snapshot").map(str::to_string) else {
        eprintln!("--snapshot needs a file to write.");
        return 2;
    };
    let (w, h) = arg(args, "--size").and_then(size_of).unwrap_or((1440.0, 900.0));
    let data = match tempfile::tempdir() {
        Ok(dir) => dir,
        Err(err) => {
            eprintln!("No data folder for the snapshot: {err}");
            return 1;
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread().enable_all().build() {
        Ok(runtime) => runtime,
        Err(err) => {
            eprintln!("No runtime for the snapshot: {err}");
            return 1;
        }
    };
    taskproxy::app::set_runtime(runtime.handle().clone());
    // (A key of its own, so nothing here reads or writes the OS keychain)
    taskproxy::shell_view::testing::use_throwaway_key();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(data.path().to_path_buf()), crate::host::NativeHost::default());
    // Icons are read from the app's own kept copies when it has them, so a snapshot needn't wait for the CDN
    if let Ok(kept) = crate::data_dir().map(|dir| dir.join("icons"))
        && let Ok(entries) = std::fs::read_dir(kept)
    {
        let to = data.path().join("icons");
        let _ = std::fs::create_dir_all(&to);
        for entry in entries.flatten() {
            let _ = std::fs::copy(entry.path(), to.join(entry.file_name()));
        }
    }
    if let Some(project) = arg(args, "--project") {
        let path = project.replace('\\', "/");
        let name = std::path::Path::new(project).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        let result = runtime.block_on(async {
            let args = taskproxy::commands::Args::new(serde_json::json!({ "project": { "name": name, "path": path } }))?;
            taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_project_data", args).await
        });
        if let Err(err) = result {
            eprintln!("The project didn't open: {err}");
            return 1;
        }
        let _entered = runtime.enter();
        taskproxy::shell_view::testing::remember_project(&app, &name, &path);
    }
    if let Some(theme) = arg(args, "--theme")
        && let Ok(patch) = taskproxy::commands::Args::new(serde_json::json!({ "patch": { "set": { "session-theme": theme } }, "screen": "snapshot" }))
    {
        let _ = runtime.block_on(taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", patch));
    }
    let woke = Arc::new(AtomicBool::new(true));
    let mut shell = {
        let _entered = runtime.enter();
        let woke = woke.clone();
        Shell::new(app.clone(), Arc::new(move || woke.store(true, Ordering::SeqCst)))
    };
    if let Some(page) = arg(args, "--page") {
        shell.go(page);
    }
    if let Some(tool) = arg(args, "--tools") {
        shell.open_screen(tool, None, None);
    }
    shell.start_menu = args.iter().any(|a| a == "--menu");
    let mut image = match OffscreenRenderer::headless([w as u32, h as u32], ImageFormat::Rgba8) {
        Ok(image) => image,
        Err(err) => {
            eprintln!("No GPU to draw with: {err:?}");
            return 1;
        }
    };
    let mut ctx = Context::new();
    let rect = Rect::from_min_size(vec2(0.0, 0.0), vec2(w, h));
    // Frames until nothing new arrives for a while (icons read, screens answered), at most a few seconds
    let started = Instant::now();
    let mut quiet = Instant::now();
    let mut out = None;
    let mut frame = 0.0;
    let _entered = runtime.enter();
    let mut to_open = arg(args, "--open");
    while started.elapsed() < Duration::from_secs(8) {
        if woke.swap(false, Ordering::SeqCst) {
            quiet = Instant::now();
        }
        // A file opened in Files once Files has read the project
        if frame > 1.0
            && let Some(path) = to_open.take()
        {
            shell.files.open(path);
            quiet = Instant::now();
        }
        out = Some(ctx.run(UiInput { time: frame, ..Default::default() }, rect, |ui| shell.window_ui(ui, vec2(w, h))));
        frame += 0.1;
        if quiet.elapsed() > Duration::from_millis(800) && frame > 1.0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(30));
    }
    let Some(out) = out else { return 1 };
    let rgba = match image.render(&mut ctx.fonts, &out, 1.0, Color::BLACK) {
        Ok(rgba) => rgba,
        Err(err) => {
            eprintln!("The frame wasn't drawn: {err:?}");
            return 1;
        }
    };
    let mut ppm = format!("P6\n{} {}\n255\n", w as u32, h as u32).into_bytes();
    for p in rgba.as_chunks::<4>().0 {
        ppm.extend_from_slice(&p[..3]);
    }
    if let Err(err) = std::fs::write(&path, ppm) {
        eprintln!("{path} wasn't written: {err}");
        return 1;
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_are_read_as_given() {
        let args: Vec<String> = ["x", "--snapshot", "a.ppm", "--size", "800x600"].iter().map(|s| s.to_string()).collect();
        assert!(asked(&args));
        assert_eq!(arg(&args, "--snapshot"), Some("a.ppm"));
        assert_eq!(arg(&args, "--size").and_then(size_of), Some((800.0, 600.0)));
        assert_eq!(size_of("10x10"), None);
        assert_eq!(arg(&args, "--project"), None);
    }
}
