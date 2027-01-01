//! What the Graphics quick setting shows and chooses: the graphics adapter the window draws with, which graphics API
//! it asks for (`BACKEND_KEY`, from the next start), whether frames wait for the screen to refresh (`WAIT_KEY`, at
//! once), and, only while measuring is turned on (`MEASURE_KEY`), how long its frames take, stage by stage, to find
//! where a slow computer's time goes (2026-12-20: a server reached over Remote Desktop showed a frame every few
//! seconds, with nothing to say why).

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Whether frames are measured (a bool), off unless turned on.
pub const MEASURE_KEY: &str = "app-graphics-measure";
/// The graphics API asked for: an id of `BACKENDS`, Automatic when unset.
pub const BACKEND_KEY: &str = "app-graphics-backend";
/// Whether frames wait for the screen to refresh (a bool), on unless turned off.
pub const WAIT_KEY: &str = "app-graphics-wait";

/// The frames of each part kept for the figures.
const KEPT: usize = 120;
/// How far back frames are counted for frames a second.
const RECENT: Duration = Duration::from_secs(5);

/// The graphics APIs that can be asked for on this system, Automatic first.
pub const BACKENDS: &[(&str, &str)] = if cfg!(windows) {
    &[("auto", "Automatic"), ("dx12", "DirectX 12"), ("vulkan", "Vulkan"), ("gl", "OpenGL")]
} else if cfg!(target_os = "macos") {
    &[("auto", "Automatic")]
} else {
    &[("auto", "Automatic"), ("vulkan", "Vulkan"), ("gl", "OpenGL")]
};

/// The backends a choice of `BACKENDS` asks wgpu for (None: wgpu's own choice).
pub fn backends_for(choice: &str) -> Option<wgpu::Backends> {
    match choice {
        "dx12" => Some(wgpu::Backends::DX12),
        "vulkan" => Some(wgpu::Backends::VULKAN),
        "gl" => Some(wgpu::Backends::GL),
        _ => None,
    }
}

/// The saved graphics API, as an id of `BACKENDS` (Automatic for anything else).
pub fn backend_choice(saved: &serde_json::Value) -> &'static str {
    BACKENDS.iter().find(|(id, _)| saved == *id).map_or("auto", |(id, _)| *id)
}

/// How frames are shown, waiting for the screen's refresh or not.
pub fn present_mode(wait: bool) -> wgpu::PresentMode {
    if wait { wgpu::PresentMode::AutoVsync } else { wgpu::PresentMode::AutoNoVsync }
}

/// The adapter a window draws with, as Graphics names it.
#[derive(Clone, Debug, PartialEq)]
pub struct Adapter {
    pub name: String,
    pub backend: String,
    pub kind: &'static str,
    pub driver: String,
    /// Whether the processor draws the frames (no graphics card).
    pub software: bool,
    /// Whether the window takes a choice of graphics API (the winit window does; the GTK window doesn't).
    pub choosable: bool,
    /// The API asked for that couldn't be used here, when Automatic was used in its place.
    pub fell_back: Option<&'static str>,
}

impl Adapter {
    pub fn of(info: &wgpu::AdapterInfo, choosable: bool, fell_back: Option<&'static str>) -> Adapter {
        let (kind, software) = match info.device_type {
            wgpu::DeviceType::DiscreteGpu => ("graphics card", false),
            wgpu::DeviceType::IntegratedGpu => ("built-in graphics", false),
            wgpu::DeviceType::VirtualGpu => ("virtual graphics", false),
            wgpu::DeviceType::Cpu => ("drawn by the processor", true),
            wgpu::DeviceType::Other => ("other graphics", false),
        };
        let driver = [info.driver.as_str(), info.driver_info.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" ");
        Adapter { name: info.name.clone(), backend: info.backend.to_string(), kind, driver, software, choosable, fell_back }
    }

    /// What Graphics says of it.
    pub fn line(&self) -> String {
        let driver = if self.driver.is_empty() { String::new() } else { format!(", driver {}", self.driver) };
        format!("Drawn with {} ({}, {}{driver}).", self.name, self.kind, self.backend)
    }
}

/// How long a frame's stages took, in milliseconds: laid out, waiting for a picture to draw into, drawn and
/// handed over, and shown.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Stages {
    pub layout: f64,
    pub acquire: f64,
    pub draw: f64,
    pub show: f64,
}

/// One frame measured: when it ended, how long it took (ms), its stages where the window can tell them, and how
/// long input waited for it (ms) where it had input.
#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub at: Instant,
    pub total: f64,
    pub stages: Option<Stages>,
    pub wait: Option<f64>,
}

/// An average and the slowest, in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stat {
    pub average: f64,
    pub slowest: f64,
}

impl Stat {
    fn of(values: impl Iterator<Item = f64>) -> Option<Stat> {
        let (mut sum, mut slowest, mut n) = (0.0, 0.0_f64, 0usize);
        for v in values {
            sum += v;
            slowest = slowest.max(v);
            n += 1;
        }
        (n > 0).then_some(Stat { average: sum / n as f64, slowest })
    }
}

/// The figures for one part of the window.
#[derive(Clone, Debug, PartialEq)]
pub struct Summary {
    pub part: &'static str,
    pub frames: usize,
    pub per_second: f64,
    pub total: Stat,
    pub layout: Option<Stat>,
    pub acquire: Option<Stat>,
    pub draw: Option<Stat>,
    pub show: Option<Stat>,
    pub wait: Option<Stat>,
}

impl Summary {
    /// What Graphics says of it, a line each.
    pub fn lines(&self) -> Vec<String> {
        let ms = |s: Stat| format!("{:.1} ms average, {:.1} ms slowest", s.average, s.slowest);
        let mut lines = vec![format!(
            "{}: {:.1} frames a second; each took {} (last {} frames).",
            self.part, self.per_second, ms(self.total), self.frames
        )];
        for (name, stat) in [
            ("Laying out", self.layout),
            ("Waiting for the screen", self.acquire),
            ("Drawing", self.draw),
            ("Showing", self.show),
            ("Input waiting for a frame", self.wait),
        ] {
            if let Some(stat) = stat {
                lines.push(format!("{name}: {}.", ms(stat)));
            }
        }
        lines
    }
}

/// The last frames of each part of the window.
#[derive(Default)]
pub struct Frames {
    parts: BTreeMap<&'static str, VecDeque<Sample>>,
}

impl Frames {
    pub fn record(&mut self, part: &'static str, sample: Sample) {
        let kept = self.parts.entry(part).or_default();
        if kept.len() == KEPT {
            kept.pop_front();
        }
        kept.push_back(sample);
    }


    /// Each part's figures, as of `now`.
    pub fn summary(&self, now: Instant) -> Vec<Summary> {
        self.parts
            .iter()
            .filter_map(|(part, kept)| {
                let total = Stat::of(kept.iter().map(|s| s.total))?;
                let stage = |f: fn(&Stages) -> f64| Stat::of(kept.iter().filter_map(|s| s.stages.as_ref().map(f)));
                let recent = kept.iter().filter(|s| now.saturating_duration_since(s.at) <= RECENT).count();
                Some(Summary {
                    part,
                    frames: kept.len(),
                    per_second: recent as f64 / RECENT.as_secs_f64(),
                    total,
                    layout: stage(|s| s.layout),
                    acquire: stage(|s| s.acquire),
                    draw: stage(|s| s.draw),
                    show: stage(|s| s.show),
                    wait: Stat::of(kept.iter().filter_map(|s| s.wait)),
                })
            })
            .collect()
    }
}

// The window's own: one window draws per process, and Graphics shows what it measured.
static MEASURING: AtomicBool = AtomicBool::new(false);
static WAIT: AtomicBool = AtomicBool::new(true);
static FRAMES: Mutex<Option<Frames>> = Mutex::new(None);
static ADAPTER: Mutex<Option<Adapter>> = Mutex::new(None);

pub fn measuring() -> bool {
    MEASURING.load(Ordering::Relaxed)
}

/// Starts or stops measuring; stopping forgets what was measured.
pub fn set_measuring(on: bool) {
    MEASURING.store(on, Ordering::Relaxed);
    if !on && let Ok(mut frames) = FRAMES.lock() {
        *frames = None;
    }
}

/// Whether frames wait for the screen to refresh.
pub fn waits() -> bool {
    WAIT.load(Ordering::Relaxed)
}

pub fn set_waits(on: bool) {
    WAIT.store(on, Ordering::Relaxed);
}

/// Keeps a frame of `part`, while measuring.
pub fn record(part: &'static str, sample: Sample) {
    if measuring() && let Ok(mut frames) = FRAMES.lock() {
        frames.get_or_insert_with(Frames::default).record(part, sample);
    }
}

/// What was measured, each part's figures.
pub fn summary() -> Vec<Summary> {
    FRAMES.lock().ok().and_then(|f| f.as_ref().map(|f| f.summary(Instant::now()))).unwrap_or_default()
}

pub fn set_adapter(adapter: Adapter) {
    if let Ok(mut kept) = ADAPTER.lock() {
        *kept = Some(adapter);
    }
}

pub fn adapter() -> Option<Adapter> {
    ADAPTER.lock().ok().and_then(|a| a.clone())
}

/// Reads the saved choices that take effect as the window opens.
pub fn load(app: &taskproxy::app::AppCtx) {
    set_measuring(taskproxy::shell_view::app_value(app, MEASURE_KEY).as_bool().unwrap_or(false));
    set_waits(taskproxy::shell_view::app_value(app, WAIT_KEY).as_bool().unwrap_or(true));
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample(at: Instant, total: f64, stages: Option<Stages>, wait: Option<f64>) -> Sample {
        Sample { at, total, stages, wait }
    }

    /// Each part's figures: the average and slowest of its frames and of each stage, and frames a second over the
    /// last 5 seconds only.
    #[test]
    fn frames_sum_up_per_part_and_stage() {
        let now = Instant::now();
        let mut frames = Frames::default();
        let stages = |layout| Some(Stages { layout, acquire: 1.0, draw: 2.0, show: 3.0 });
        frames.record("Window", sample(now - Duration::from_secs(10), 10.0, stages(4.0), None));
        frames.record("Window", sample(now - Duration::from_secs(1), 30.0, stages(8.0), Some(40.0)));
        frames.record("Page", sample(now, 5.0, None, None));
        let summary = frames.summary(now);
        assert_eq!(summary.len(), 2);
        let page = &summary[0];
        assert_eq!((page.part, page.frames, page.layout, page.wait), ("Page", 1, None, None));
        let window = &summary[1];
        assert_eq!(window.frames, 2);
        assert_eq!(window.total, Stat { average: 20.0, slowest: 30.0 });
        assert_eq!(window.layout, Some(Stat { average: 6.0, slowest: 8.0 }));
        assert_eq!(window.show, Some(Stat { average: 3.0, slowest: 3.0 }));
        assert_eq!(window.wait, Some(Stat { average: 40.0, slowest: 40.0 }));
        assert!((window.per_second - 0.2).abs() < 1e-9, "only the frame in the last 5 s counts");
    }

    /// Only the last frames are kept, so the figures follow what the window does now.
    #[test]
    fn only_the_last_frames_are_kept() {
        let now = Instant::now();
        let mut frames = Frames::default();
        frames.record("Window", sample(now, 1000.0, None, None));
        for _ in 0..KEPT {
            frames.record("Window", sample(now, 2.0, None, None));
        }
        let summary = frames.summary(now);
        assert_eq!(summary[0].frames, KEPT);
        assert_eq!(summary[0].total.slowest, 2.0);
    }

    /// The figures read as Graphics shows them, with only the stages the window could tell.
    #[test]
    fn a_summary_says_each_stage_it_has() {
        let stat = Stat { average: 1.25, slowest: 4.0 };
        let summary = Summary { part: "Window", frames: 3, per_second: 0.6, total: stat, layout: Some(stat), acquire: None, draw: None, show: Some(stat), wait: None };
        assert_eq!(
            summary.lines(),
            [
                "Window: 0.6 frames a second; each took 1.2 ms average, 4.0 ms slowest (last 3 frames).",
                "Laying out: 1.2 ms average, 4.0 ms slowest.",
                "Showing: 1.2 ms average, 4.0 ms slowest.",
            ]
        );
    }

    /// A saved choice of graphics API asks for that one; Automatic, or a choice this system doesn't offer, leaves
    /// it to wgpu.
    #[test]
    fn a_chosen_graphics_api_is_the_one_asked_for() {
        assert_eq!(backend_choice(&json!("auto")), "auto");
        assert_eq!(backend_choice(&json!("nonsense")), "auto");
        assert_eq!(backend_choice(&serde_json::Value::Null), "auto");
        for (id, _) in BACKENDS {
            assert_eq!(backend_choice(&json!(id)), *id);
        }
        assert_eq!(backends_for("auto"), None);
        assert_eq!(backends_for("vulkan"), Some(wgpu::Backends::VULKAN));
        assert_eq!(backends_for("gl"), Some(wgpu::Backends::GL));
        assert_eq!(backends_for("dx12"), Some(wgpu::Backends::DX12));
        assert_eq!(present_mode(true), wgpu::PresentMode::AutoVsync);
        assert_eq!(present_mode(false), wgpu::PresentMode::AutoNoVsync);
    }

    /// An adapter drawn by the processor says so, and its line names it, its kind, API and driver.
    #[test]
    fn an_adapter_says_what_draws_the_window() {
        let info = wgpu::AdapterInfo {
            name: "Microsoft Basic Render Driver".into(),
            driver: "WARP".into(),
            ..wgpu::AdapterInfo::new(wgpu::DeviceType::Cpu, wgpu::Backend::Dx12)
        };
        let adapter = Adapter::of(&info, true, None);
        assert!(adapter.software);
        assert_eq!(adapter.line(), format!("Drawn with Microsoft Basic Render Driver (drawn by the processor, {}, driver WARP).", wgpu::Backend::Dx12));
    }
}
