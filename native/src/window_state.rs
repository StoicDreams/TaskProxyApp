//! The window's size and place, kept between runs in `native-window.json` in the app's data folder.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const FILE: &str = "native-window.json";
/// The smallest window the app opens at, as the Tauri app's.
pub const MIN_WIDTH: i32 = 800;
pub const MIN_HEIGHT: i32 = 600;
/// The most a saved size or place may be, in pixels: X11's limit, past every desktop's monitors. A file edited by
/// hand or left half-written can say anything, and a window asked for at billions of pixels is one no system makes.
const MOST: i64 = 32_767;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WindowState {
    /// Where the window was, in the desktop's coordinates. None where the desktop doesn't say (Wayland).
    pub position: Option<(i32, i32)>,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        WindowState {
            position: None,
            width: 1600,
            height: 900,
            maximized: false,
        }
    }
}

fn file(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// The state saved in `dir`, or the default when there is none or it can't be read.
pub fn load(dir: &Path) -> WindowState {
    saved(dir).unwrap_or_default()
}

/// The state saved in `dir`, when there is one that can be read.
pub fn saved(dir: &Path) -> Option<WindowState> {
    let text = std::fs::read_to_string(file(dir)).ok()?;
    let value = serde_json::from_str::<Value>(&text).ok()?;
    // (A number past what a window can be is as none: cut to 32 bits, a huge one came back any size at all)
    let number = |name: &str| value.get(name).and_then(Value::as_i64).filter(|n| n.abs() <= MOST).map(|n| n as i32);
    let fallback = WindowState::default();
    Some(WindowState {
        position: number("x").zip(number("y")),
        width: number("width").unwrap_or(fallback.width).clamp(MIN_WIDTH, MOST as i32),
        height: number("height").unwrap_or(fallback.height).clamp(MIN_HEIGHT, MOST as i32),
        maximized: value
            .get("maximized")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    })
}

/// How much of a window's top edge must be on a monitor for its saved place to be kept, in pixels: enough of its
/// title bar to see it and drag it.
const ON_SCREEN_WIDTH: i64 = 100;
const ON_SCREEN_HEIGHT: i64 = 40;

/// A monitor's place and size, in the desktop's pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Monitor {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// The place to open the window at: where it was saved, only when enough of its top edge (`ON_SCREEN_WIDTH` by
/// `ON_SCREEN_HEIGHT`) lands on one of `monitors`, else None (the system places it). A monitor it was on may be gone
/// since (unplugged, or another arrangement), which would open it where nobody sees it. With no monitors known it's
/// kept, since nothing says it's off them.
pub fn place_on(state: &WindowState, monitors: &[Monitor]) -> Option<(i32, i32)> {
    let (x, y) = state.position?;
    if monitors.is_empty() {
        return Some((x, y));
    }
    let (left, top) = (i64::from(x), i64::from(y));
    let right = left + i64::from(state.width.max(1));
    let bottom = top + ON_SCREEN_HEIGHT.min(i64::from(state.height.max(1)));
    let shows = monitors.iter().any(|m| {
        let (m_left, m_top) = (i64::from(m.x), i64::from(m.y));
        let (m_right, m_bottom) = (m_left + i64::from(m.width), m_top + i64::from(m.height));
        let across = right.min(m_right) - left.max(m_left);
        let down = bottom.min(m_bottom) - top.max(m_top);
        across >= ON_SCREEN_WIDTH.min(right - left) && down >= ON_SCREEN_HEIGHT.min(bottom - top)
    });
    shows.then_some((x, y))
}

/// Saves the state in `dir`.
pub fn save(dir: &Path, state: &WindowState) -> Result<(), String> {
    let mut value =
        json!({ "width": state.width, "height": state.height, "maximized": state.maximized });
    if let Some((x, y)) = state.position {
        value["x"] = json!(x);
        value["y"] = json!(y);
    }
    std::fs::create_dir_all(dir).map_err(|err| err.to_string())?;
    std::fs::write(file(dir), value.to_string()).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_state_is_read_back_and_a_missing_or_broken_one_is_the_default() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), WindowState::default());
        let state = WindowState {
            position: Some((-1200, 40)),
            width: 1000,
            height: 700,
            maximized: true,
        };
        save(dir.path(), &state).unwrap();
        assert_eq!(load(dir.path()), state);
        save(
            dir.path(),
            &WindowState {
                position: None,
                ..state
            },
        )
        .unwrap();
        assert_eq!(load(dir.path()).position, None);
        std::fs::write(dir.path().join(FILE), "not json").unwrap();
        assert_eq!(load(dir.path()), WindowState::default());
    }

    /// A saved place is kept only when the window's top edge lands on a monitor there now: one left on a monitor
    /// unplugged since, or mostly past every monitor's edge, is placed by the system instead.
    #[test]
    fn a_saved_place_is_kept_only_on_a_monitor_there_now() {
        let at = |x, y| WindowState { position: Some((x, y)), width: 1000, height: 700, maximized: false };
        let left = Monitor { x: -1920, y: 0, width: 1920, height: 1080 };
        let main = Monitor { x: 0, y: 0, width: 2560, height: 1440 };
        assert_eq!(place_on(&at(-1200, 40), &[left, main]), Some((-1200, 40)), "on the left monitor");
        assert_eq!(place_on(&at(-1200, 40), &[main]), None, "that monitor's gone");
        assert_eq!(place_on(&at(-850, 40), &[main]), Some((-850, 40)), "enough of it on the main one");
        assert_eq!(place_on(&at(2500, 40), &[main]), None, "only a sliver past the right edge");
        assert_eq!(place_on(&at(100, 1420), &[main]), None, "its title bar below the bottom");
        assert_eq!(place_on(&at(100, -300), &[main]), None, "its title bar above the top");
        assert_eq!(place_on(&at(100, 100), &[]), Some((100, 100)), "no monitors known: kept");
        assert_eq!(place_on(&WindowState::default(), &[main]), None, "none saved");
    }

    #[test]
    fn a_window_saved_smaller_than_the_least_opens_at_the_least() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), r#"{"width":100,"height":50}"#).unwrap();
        let state = load(dir.path());
        assert_eq!((state.width, state.height), (MIN_WIDTH, MIN_HEIGHT));
    }

    /// A size or place no window can have (a file edited by hand) opens at one it can: the size within the most a
    /// window may be, a place past it left to the system.
    #[test]
    fn a_window_saved_bigger_than_any_opens_at_a_size_it_can_have() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), r#"{"width":2147483647,"height":4294968196,"x":9000000000,"y":40}"#).unwrap();
        let state = load(dir.path());
        assert!(state.width <= MOST as i32 && state.height <= MOST as i32, "{state:?}");
        assert!(state.height >= MIN_HEIGHT, "{state:?}");
        assert_eq!(state.position, None);
    }
}
