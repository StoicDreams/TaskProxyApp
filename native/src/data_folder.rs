//! Where the app keeps its data: the app-local data folder the Tauri app kept its files in, which the native app
//! shares, as it replaces that app. Only the standard library, so the end-to-end tests (e2e/) check it on the real
//! computer.

use std::ffi::OsString;
use std::path::PathBuf;

/// The bundle identifier the folder is named for.
pub const IDENTIFIER: &str = "com.stoic-dreams.task-proxy";

/// The data folder on this computer, from its environment.
pub fn data_dir() -> Result<PathBuf, String> {
    data_dir_in(|name| std::env::var_os(name))
}

/// The data folder, given the environment's variables by `var`: `%LOCALAPPDATA%` on Windows, `~/Library/Application
/// Support` on macOS, else `$XDG_DATA_HOME` (when set) or `~/.local/share`.
pub fn data_dir_in(var: impl Fn(&str) -> Option<OsString>) -> Result<PathBuf, String> {
    let base = if cfg!(windows) {
        var("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        var("HOME").map(|home| PathBuf::from(home).join("Library/Application Support"))
    } else {
        var("XDG_DATA_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .or_else(|| var("HOME").map(|home| PathBuf::from(home).join(".local/share")))
    };
    base.map(|base| base.join(IDENTIFIER)).ok_or_else(|| String::from("Could not find the app's data folder."))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<OsString> {
        let vars: Vec<(String, String)> = vars.iter().map(|(n, v)| (n.to_string(), v.to_string())).collect();
        move |name| vars.iter().find(|(n, _)| n == name).map(|(_, v)| OsString::from(v))
    }

    #[test]
    fn the_data_folder_is_the_tauri_apps() {
        let all = env(&[("HOME", "/home/sam"), ("XDG_DATA_HOME", "/data"), ("LOCALAPPDATA", "C:\\Users\\sam\\AppData\\Local")]);
        let dir = data_dir_in(all).unwrap();
        assert!(dir.ends_with(IDENTIFIER), "{}", dir.display());
        let expected = if cfg!(windows) {
            PathBuf::from("C:\\Users\\sam\\AppData\\Local")
        } else if cfg!(target_os = "macos") {
            PathBuf::from("/home/sam/Library/Application Support")
        } else {
            PathBuf::from("/data")
        };
        assert_eq!(dir, expected.join(IDENTIFIER));
        if cfg!(all(unix, not(target_os = "macos"))) {
            // An empty XDG_DATA_HOME is as none: the home folder's
            let home = data_dir_in(env(&[("HOME", "/home/sam"), ("XDG_DATA_HOME", "")])).unwrap();
            assert_eq!(home, PathBuf::from("/home/sam/.local/share").join(IDENTIFIER));
        }
        assert!(data_dir_in(env(&[])).is_err(), "no folder without the environment");
    }
}
