//! Whether WebKit can start a web view here: its helper programs must be where the WebKit library loaded starts them
//! from. Only the standard library, so the end-to-end tests (e2e/) check this computer's own WebKit with it.

use std::path::{Path, PathBuf};

/// Why WebKit can't start a web view in this process: its helper programs (WebKitNetworkProcess, WebKitWebProcess)
/// aren't where the WebKit library loaded here starts them from. An AppImage made on another distribution kept the
/// path of the computer it was made on, and WebKit aborted the app the first time it made a web view.
#[cfg(target_os = "linux")]
pub fn webkit_problem() -> Option<String> {
    problem_with(&loaded_library()?, &std::env::current_dir().ok()?)
}

/// The WebKitGTK library loaded in this process.
#[cfg(target_os = "linux")]
fn loaded_library() -> Option<PathBuf> {
    let maps = std::fs::read_to_string("/proc/self/maps").ok()?;
    maps.lines().filter_map(|line| line.split_whitespace().nth(5)).find(|path| path.rsplit('/').next().is_some_and(|name| name.starts_with("libwebkit2gtk-"))).map(PathBuf::from)
}

/// Whether the WebKit loaded in this process has its graphics process (WebKitGPUProcess) where it starts it from,
/// which older versions and some distributions' packages leave out.
#[cfg(target_os = "linux")]
#[cfg_attr(not(feature = "web-view"), allow(dead_code))]
pub fn has_graphics_process() -> bool {
    static HAS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // (Read once: the library is large)
    *HAS.get_or_init(|| loaded_library().zip(std::env::current_dir().ok()).is_some_and(|(library, working)| graphics_process_of(&library, &working)))
}

/// Whether the WebKit `library` has its graphics process, started from `working` (the folder the app runs in).
#[cfg_attr(not(all(target_os = "linux", feature = "web-view")), allow(dead_code))]
pub fn graphics_process_of(library: &Path, working: &Path) -> bool {
    std::fs::read(library).ok().and_then(|bytes| helpers_folder(&bytes)).is_some_and(|folder| working.join(folder).join("WebKitGPUProcess").is_file())
}

#[cfg(not(target_os = "linux"))]
pub fn webkit_problem() -> Option<String> {
    None
}

/// Why the WebKit `library` can't start a web view from `working` (the folder the app runs in), when it can't.
pub fn problem_with(library: &Path, working: &Path) -> Option<String> {
    let bytes = std::fs::read(library).ok()?;
    let folder = helpers_folder(&bytes)?;
    // (A relative folder, as the AppImage's is, is found from where the app runs: AppRun starts it in $APPDIR/usr)
    missing_helpers(&working.join(&folder))
}

/// The folder a WebKitGTK library starts its helper programs from, as written into it: a string of its own ending in
/// `/webkit2gtk-4.1` (or 4.0).
pub fn helpers_folder(library: &[u8]) -> Option<String> {
    for ending in [&b"/webkit2gtk-4.1\0"[..], &b"/webkit2gtk-4.0\0"[..]] {
        let mut from = 0;
        while let Some(at) = library[from..].windows(ending.len()).position(|w| w == ending).map(|at| from + at) {
            let start = library[..at].iter().rposition(|b| *b == 0).map_or(0, |zero| zero + 1);
            let path = &library[start..at + ending.len() - 1];
            if path.first().is_some_and(|b| *b == b'/' || *b == b'.') && path.iter().all(|b| b.is_ascii_graphic()) {
                return String::from_utf8(path.to_vec()).ok();
            }
            from = at + 1;
        }
    }
    None
}

/// What's missing of WebKit's helper programs in `folder`, as a note for where a web view would go.
pub fn missing_helpers(folder: &Path) -> Option<String> {
    let missing: Vec<&str> = ["WebKitNetworkProcess", "WebKitWebProcess"].into_iter().filter(|helper| !folder.join(helper).is_file()).collect();
    (!missing.is_empty()).then(|| format!("Websites and previews can't be shown here: WebKit's {} isn't in {}. Installing Task Proxy's .deb, or a newer AppImage, puts it there.", missing.join(" and "), folder.display()))
}

/// Where an AppImage keeps GLib's TLS module (the webkit plugin, native/packaging, puts it there), when `exe` is the
/// app running from the AppImage unpacked at `appdir`. The GLib it bundles looks for the module only in the folder it
/// was built for, so without being told, no https site loads.
pub fn tls_modules(appdir: &Path, exe: &Path) -> Option<PathBuf> {
    // (APPDIR is also there in a program another AppImage started)
    if !exe.starts_with(appdir) {
        return None;
    }
    Some(appdir.join("usr/lib/gio/modules")).filter(|folder| folder.is_dir())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_appimage_gives_its_own_tls_modules_only_to_the_app_inside_it() {
        let dir = tempfile::tempdir().unwrap();
        let exe = dir.path().join("usr/bin/taskproxy-native");
        assert_eq!(tls_modules(dir.path(), &exe), None, "an AppImage without them");
        let modules = dir.path().join("usr/lib/gio/modules");
        std::fs::create_dir_all(&modules).unwrap();
        assert_eq!(tls_modules(dir.path(), &exe), Some(modules));
        assert_eq!(tls_modules(dir.path(), Path::new("/usr/bin/taskproxy-native")), None, "installed, and started from another AppImage");
    }

    #[test]
    fn webkits_helper_folder_is_read_from_its_library_and_checked() {
        let library = b"\x7fELF\0junk\0/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1/injected-bundle/\0/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1\0more\0";
        assert_eq!(helpers_folder(library).as_deref(), Some("/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1"));
        // (As the AppImage's plugin leaves it: relative, from $APPDIR/usr)
        assert_eq!(helpers_folder(b"\0././/lib/x86_64-linux-gnu/webkit2gtk-4.1\0").as_deref(), Some("././/lib/x86_64-linux-gnu/webkit2gtk-4.1"));
        assert_eq!(helpers_folder(b"\0no folder here\0"), None);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("WebKitNetworkProcess"), b"").unwrap();
        assert!(missing_helpers(dir.path()).is_some_and(|p| p.contains("WebKitWebProcess") && !p.contains("WebKitNetworkProcess and")));
        std::fs::write(dir.path().join("WebKitWebProcess"), b"").unwrap();
        assert_eq!(missing_helpers(dir.path()), None);
        // A library as the AppImage's plugin leaves it, from where AppRun starts the app, and as an AppImage made
        // elsewhere had it (the computer that made it kept its helpers where this one has none)
        let usr = dir.path().join("usr");
        std::fs::create_dir_all(usr.join("lib/webkit2gtk-4.1")).unwrap();
        for helper in ["WebKitNetworkProcess", "WebKitWebProcess"] {
            std::fs::rename(dir.path().join(helper), usr.join("lib/webkit2gtk-4.1").join(helper)).unwrap();
        }
        std::fs::write(usr.join("lib/libwebkit2gtk-4.1.so.0"), b"\0././/lib/webkit2gtk-4.1\0").unwrap();
        assert_eq!(problem_with(&usr.join("lib/libwebkit2gtk-4.1.so.0"), &usr), None);
        assert!(problem_with(&usr.join("lib/libwebkit2gtk-4.1.so.0"), dir.path()).is_some(), "started elsewhere, it can't find them");
        // Its graphics process isn't needed for web views, and is looked for in the same folder
        assert!(!graphics_process_of(&usr.join("lib/libwebkit2gtk-4.1.so.0"), &usr));
        std::fs::write(usr.join("lib/webkit2gtk-4.1/WebKitGPUProcess"), b"").unwrap();
        assert!(graphics_process_of(&usr.join("lib/libwebkit2gtk-4.1.so.0"), &usr));
        std::fs::write(usr.join("lib/libwebkit2gtk-4.1.so.0"), b"\0/nowhere/lib/x86_64-linux-gnu/webkit2gtk-4.1\0").unwrap();
        assert!(problem_with(&usr.join("lib/libwebkit2gtk-4.1.so.0"), &usr).is_some());
    }
}
