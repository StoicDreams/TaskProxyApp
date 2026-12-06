//! The window's size and place, kept between runs in `native-window.json` in the app's data folder.

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const FILE: &str = "native-window.json";
/// The smallest window the app opens at, as the Tauri app's.
pub const MIN_WIDTH: i32 = 800;
pub const MIN_HEIGHT: i32 = 600;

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
    let Ok(text) = std::fs::read_to_string(file(dir)) else {
        return WindowState::default();
    };
    let Ok(value) = serde_json::from_str::<Value>(&text) else {
        return WindowState::default();
    };
    let number = |name: &str| value.get(name).and_then(Value::as_i64).map(|n| n as i32);
    let fallback = WindowState::default();
    WindowState {
        position: number("x").zip(number("y")),
        width: number("width").unwrap_or(fallback.width).max(MIN_WIDTH),
        height: number("height").unwrap_or(fallback.height).max(MIN_HEIGHT),
        maximized: value
            .get("maximized")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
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

    #[test]
    fn a_window_saved_smaller_than_the_least_opens_at_the_least() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), r#"{"width":100,"height":50}"#).unwrap();
        let state = load(dir.path());
        assert_eq!((state.width, state.height), (MIN_WIDTH, MIN_HEIGHT));
    }
}
