//! What the app's window gives the services (`Host`): the desktop's dialogs and notifications, opening files in the
//! file manager, updates, the files built in, and closing.

use crate::ui::{UiMessage, UiSender};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use taskproxy::app::{AppUpdate, BoxFuture, Host, Installed};
use taskproxy::services::self_update;

/// The label the app's window goes by, which what the services keep per window is kept under.
pub const WINDOW: &str = "taskproxy";

#[derive(Clone, Default)]
pub struct NativeHost {
    /// The window, once it is made: the services start before it.
    pub ui: Arc<OnceLock<Arc<dyn UiSender>>>,
}

impl NativeHost {
    fn send(&self, message: UiMessage) {
        if let Some(ui) = self.ui.get() {
            ui.send(message);
        }
    }
}

impl Host for NativeHost {
    fn emit(&self, event: &str, _payload: &Value, _except: Option<&str>) {
        // (These come many times a second, and only the screen showing them changes: it listens, and draws itself)
        if matches!(event, "terminal-data" | "ai-chat-delta") {
            return;
        }
        // (The native screens hear events through `events::listen`.) What they show may have changed: a project
        // opened, or its pages saved.
        self.send(UiMessage::Redraw);
    }

    fn version(&self) -> String {
        crate::VERSION.to_string()
    }

    fn set_title(&self, _window: &str, title: &str) {
        self.send(UiMessage::Title(title.to_string()));
    }

    fn update_key(&self) -> Option<String> {
        Some(self_update::UPDATE_KEY.to_string()).filter(|key| !key.is_empty())
    }

    fn pick_folders(&self, many: bool) -> BoxFuture<'_, Option<Vec<PathBuf>>> {
        Box::pin(async move {
            let dialog = rfd::AsyncFileDialog::new();
            if many {
                dialog.pick_folders().await.map(|folders| {
                    folders
                        .into_iter()
                        .map(|folder| folder.path().to_path_buf())
                        .collect()
                })
            } else {
                dialog
                    .pick_folder()
                    .await
                    .map(|folder| vec![folder.path().to_path_buf()])
            }
        })
    }

    fn pick_file(&self, title: String, filter: (String, Vec<String>)) -> BoxFuture<'_, Option<PathBuf>> {
        Box::pin(async move {
            // (No extensions: any file, as an SSH key without one)
            let dialog = rfd::AsyncFileDialog::new().set_title(title);
            let dialog = if filter.1.is_empty() { dialog } else { dialog.add_filter(filter.0, &filter.1) };
            dialog.pick_file().await.map(|file| file.path().to_path_buf())
        })
    }

    fn pick_file_from(&self, title: String, filter: (String, Vec<String>), start: Option<PathBuf>) -> BoxFuture<'_, Option<PathBuf>> {
        Box::pin(async move {
            let dialog = rfd::AsyncFileDialog::new().set_title(title);
            let dialog = if filter.1.is_empty() { dialog } else { dialog.add_filter(filter.0, &filter.1) };
            // (Where it opens, when that folder is there)
            let dialog = match start.filter(|dir| dir.is_dir()) {
                Some(dir) => dialog.set_directory(dir),
                None => dialog,
            };
            dialog.pick_file().await.map(|file| file.path().to_path_buf())
        })
    }

    fn save_file(
        &self,
        name: String,
        filter: (String, Vec<String>),
    ) -> BoxFuture<'_, Option<PathBuf>> {
        Box::pin(async move {
            rfd::AsyncFileDialog::new()
                .set_title("Export the page")
                .set_file_name(name)
                .add_filter(filter.0, &filter.1)
                .save_file()
                .await
                .map(|file| file.path().to_path_buf())
        })
    }

    fn reveal(&self, path: &Path) -> Result<(), String> {
        reveal(path)
    }

    fn notify(&self, title: &str, body: &str) {
        let _ = notify_rust::Notification::new()
            .summary(title)
            .body(body)
            .show();
    }

    fn check_update(&self) -> BoxFuture<'_, Result<Option<AppUpdate>, String>> {
        Box::pin(async {
            let offer = self_update::check(
                self_update::UPDATE_ENDPOINT,
                &platform(),
                crate::VERSION,
            )
            .await?;
            Ok(offer.map(|offer| AppUpdate {
                version: offer.version,
                current_version: crate::VERSION.to_string(),
                notes: offer.notes,
            }))
        })
    }

    fn install_update(&self) -> BoxFuture<'_, Result<Installed, String>> {
        Box::pin(async {
            let Some(offer) = self_update::check(
                self_update::UPDATE_ENDPOINT,
                &platform(),
                crate::VERSION,
            )
            .await?
            else {
                return Ok(Installed::Nothing);
            };
            let key = self
                .update_key()
                .ok_or("This build of Task Proxy has no signing key, so it can't update itself.")?;
            let bytes = self_update::download(&offer, &key).await?;
            let version = offer.version.clone();
            let restart =
                taskproxy::app::spawn_blocking(move || self_update::install(&bytes, &version, for_everyone()))
                    .await
                    .map_err(|err| err.to_string())??;
            Ok(if restart {
                Installed::Restart
            } else {
                Installed::Exit
            })
        })
    }

    fn exit(&self, code: i32) {
        taskproxy::lifecycle::end_process(code);
    }
}

/// The native app's downloads in update.json, beside the Tauri app's: on Windows, the MSI's for a copy installed for
/// everyone.
fn platform() -> String {
    self_update::platform_for(&self_update::platform(), for_everyone())
}

/// Whether this copy was installed for everyone, in one of the computer's Program Files folders (the MSI's).
fn for_everyone() -> bool {
    if !cfg!(windows) {
        return false;
    }
    let os = taskproxy::os::process();
    let folders: Vec<String> = ["ProgramFiles", "ProgramW6432", "ProgramFiles(x86)"].iter().filter_map(|name| os.var(name)).collect();
    std::env::current_exe().is_ok_and(|exe| self_update::installed_for_everyone(&exe, &folders))
}

/// A program started for the desktop, waited for once it ends.
trait Ends: Send + 'static {
    fn wait_to_end(self);
}

impl Ends for std::process::Child {
    fn wait_to_end(mut self) {
        let _ = self.wait();
    }
}

/// Waits for `program` to end on a thread of its own: one never waited for stays a zombie as long as the app runs.
fn reap(program: impl Ends) {
    std::thread::spawn(move || program.wait_to_end());
}

/// Shows a file or folder in the system's file manager, selected where the file manager can.
fn reveal(path: &Path) -> Result<(), String> {
    let result = if cfg!(target_os = "macos") {
        std::process::Command::new("open")
            .arg("-R")
            .arg(path)
            .spawn()
            .map(reap)
    } else if cfg!(windows) {
        let mut select = std::ffi::OsString::from("/select,");
        select.push(path);
        std::process::Command::new("explorer")
            .arg(select)
            .spawn()
            .map(reap)
    } else {
        let folder = if path.is_dir() {
            path
        } else {
            path.parent().unwrap_or(path)
        };
        open::that_detached(folder)
    };
    result.map_err(|err| err.to_string())
}

/// The host the native app's tests build their apps with: it asks nothing of the desktop (no dialogs, notifications,
/// file manager, update check or exit), answering as a desktop where the person cancels each dialog and no update is
/// offered would, and records what it was asked so a test can check it.
#[cfg(test)]
#[derive(Clone, Default)]
pub struct TestHost {
    pub asked: Arc<std::sync::Mutex<Vec<String>>>,
}

#[cfg(test)]
impl TestHost {
    fn ask(&self, what: String) {
        if let Ok(mut asked) = self.asked.lock() {
            asked.push(what);
        }
    }
}

#[cfg(test)]
impl Host for TestHost {
    fn emit(&self, _event: &str, _payload: &Value, _except: Option<&str>) {}

    fn version(&self) -> String {
        crate::VERSION.to_string()
    }

    fn set_title(&self, _window: &str, title: &str) {
        self.ask(format!("title {title}"));
    }

    fn update_key(&self) -> Option<String> {
        None
    }

    fn pick_folders(&self, many: bool) -> BoxFuture<'_, Option<Vec<PathBuf>>> {
        self.ask(format!("pick folders {many}"));
        Box::pin(async { None })
    }

    fn pick_file(&self, title: String, _filter: (String, Vec<String>)) -> BoxFuture<'_, Option<PathBuf>> {
        self.ask(format!("pick file {title}"));
        Box::pin(async { None })
    }

    fn pick_file_from(&self, title: String, _filter: (String, Vec<String>), start: Option<PathBuf>) -> BoxFuture<'_, Option<PathBuf>> {
        self.ask(format!("pick file {title}"));
        if let Some(start) = start {
            self.ask(format!("pick file in {}", start.display()));
        }
        Box::pin(async { None })
    }

    fn save_file(&self, name: String, _filter: (String, Vec<String>)) -> BoxFuture<'_, Option<PathBuf>> {
        self.ask(format!("save {name}"));
        Box::pin(async { None })
    }

    fn reveal(&self, path: &Path) -> Result<(), String> {
        self.ask(format!("reveal {}", path.display()));
        Ok(())
    }

    fn notify(&self, title: &str, body: &str) {
        self.ask(format!("notify {title}: {body}"));
    }

    fn check_update(&self) -> BoxFuture<'_, Result<Option<AppUpdate>, String>> {
        self.ask(String::from("check update"));
        Box::pin(async { Ok(None) })
    }

    fn install_update(&self) -> BoxFuture<'_, Result<Installed, String>> {
        self.ask(String::from("install update"));
        Box::pin(async { Ok(Installed::Nothing) })
    }

    fn exit(&self, code: i32) {
        self.ask(format!("exit {code}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The file manager started to show a file is waited for once it ends, never left a zombie.
    #[test]
    fn a_program_started_for_the_desktop_is_waited_for() {
        struct Program(std::sync::mpsc::Sender<()>);
        impl Ends for Program {
            fn wait_to_end(self) {
                self.0.send(()).unwrap();
            }
        }
        let (ended, waited) = std::sync::mpsc::channel();
        reap(Program(ended));
        waited.recv_timeout(std::time::Duration::from_secs(60)).expect("waited for");
    }

    #[derive(Default)]
    struct Sent(Mutex<Vec<UiMessage>>);

    impl UiSender for Sent {
        fn send(&self, message: UiMessage) {
            self.0.lock().unwrap().push(message);
        }
    }

    #[test]
    fn each_event_has_the_shell_draw_again() {
        let host = NativeHost::default();
        let sent = Arc::new(Sent::default());
        host.ui.set(sent.clone()).ok().unwrap();
        host.emit("run-changed", &serde_json::json!({ "id": "a'b" }), None);
        host.emit("data-changed", &serde_json::json!(1), Some(WINDOW));
        // (What comes many times a second is drawn by the screen showing it, not by all of them)
        host.emit("terminal-data", &serde_json::json!({}), None);
        host.emit("ai-chat-delta", &serde_json::json!({}), None);
        assert_eq!(*sent.0.lock().unwrap(), vec![UiMessage::Redraw, UiMessage::Redraw]);
    }

    #[test]
    fn updates_come_from_the_cdns_list_for_this_platform() {
        assert!(["linux-", "windows-", "darwin-"].iter().any(|os| platform().starts_with(os)), "{}", platform());
        assert!(
            self_update::UPDATE_ENDPOINT.starts_with("https://"),
            "{}",
            self_update::UPDATE_ENDPOINT
        );
    }

    #[test]
    fn the_version_and_the_update_key_are_the_apps() {
        let host = NativeHost::default();
        assert_eq!(host.version(), env!("CARGO_PKG_VERSION"));
        assert!(host.update_key().is_some());
    }
}
