//! A tab set that remembers, with the open project, the tab last shown: read back when the project opens (after a
//! restart too) and kept in the project's data with `patch_project_data` when the person picks another.

use serde_json::json;
use taskproxy::app::AppCtx;
use taskproxy::shell_view;

/// Where a tab set keeps its tab: a key in the open project's data, holding the tab's name.
pub struct KeptTab {
    key: &'static str,
    /// The project the tab was read back for, so it's read again only when another opens.
    read_for: Option<String>,
}

impl KeptTab {
    pub const fn new(key: &'static str) -> Self {
        Self { key, read_for: None }
    }

    /// Sets `at` to the tab kept in the open project, once each time a project opens. Returns whether it did.
    pub fn restore(&mut self, app: &AppCtx, names: &[&str], at: &mut usize) -> bool {
        let project = shell_view::project_variables(app).map(|(id, _)| id).unwrap_or_default();
        if self.read_for.as_deref() == Some(project.as_str()) {
            return false;
        }
        self.read_for = Some(project);
        let Some((_, kept)) = shell_view::project_value(app, self.key) else { return false };
        match names.iter().position(|n| kept == json!(n)) {
            Some(i) if i != *at => {
                *at = i;
                true
            }
            _ => false,
        }
    }

    /// Keeps `name` as the tab shown in the open project.
    pub fn keep(&self, app: &AppCtx, name: &str) {
        let Some((id, _)) = shell_view::project_variables(app) else { return };
        if shell_view::project_value(app, self.key).is_some_and(|(_, v)| v == json!(name)) {
            return;
        }
        let args = json!({ "id": id, "patch": { "set": { self.key: name } }, "screen": "native-tabs" });
        let app = app.clone();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            if let Ok(args) = taskproxy::commands::Args::new(args) {
                let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await;
            }
        });
    }

    /// Draws `ui.tabs` for `names`, reading the kept tab back first and keeping the one picked. Returns whether the
    /// tab shown changed (read back or picked).
    pub fn tabs(&mut self, ui: &mut fabric_ui::Ui, app: &AppCtx, at: &mut usize, names: &[&str]) -> bool {
        let restored = self.restore(app, names, at);
        let picked = ui.tabs(at, names).changed();
        if let Some(name) = names.get(*at).filter(|_| picked) {
            self.keep(app, name);
        }
        restored || picked
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;
    use taskproxy::commands::Args;

    async fn project() -> (AppCtx, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let args = Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
        (app, dir)
    }

    /// A tab picked is kept with the project, and a new tab set (a restart) opens on it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tab_picked_is_kept_with_the_project_and_shown_again_after_a_restart() {
        let (app, _dir) = project().await;
        let names = ["One", "Two", "Three"];
        let shown = Arc::new(Mutex::new((KeptTab::new("_testTab"), 0usize)));
        let (drawn, at) = (shown.clone(), app.clone());
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let (kept, tab) = &mut *drawn.lock().unwrap();
            kept.tabs(ui, &at, tab, &names);
        });
        harness.set_size(fabric_ui::vec2(500.0, 200.0)).step();
        harness.click(fabric_ui::Role::Tab, "Three").step();
        tokio::time::timeout(Duration::from_secs(10), async {
            while shell_view::project_value(&app, "_testTab").map(|(_, v)| v) != Some(json!("Three")) {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("kept with the project");
        let again = Arc::new(Mutex::new((KeptTab::new("_testTab"), 0usize)));
        let (drawn, at) = (again.clone(), app.clone());
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let (kept, tab) = &mut *drawn.lock().unwrap();
            kept.tabs(ui, &at, tab, &names);
        });
        harness.set_size(fabric_ui::vec2(500.0, 200.0)).step();
        assert_eq!(again.lock().unwrap().1, 2);
    }
}
