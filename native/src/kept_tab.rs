//! A tab set that remembers, with the open project, the tab last shown: read back when the project opens (after a
//! restart too) and kept in the project's data with `patch_project_data` when the person picks another.

use serde_json::json;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::shell_view;

/// Where a tab set keeps its tab: a key in the open project's data, holding the tab's name.
pub struct KeptTab {
    key: &'static str,
    /// The project the tab was read back for, so it's read again only when another opens.
    read_for: Option<String>,
    /// Why the tab picked last couldn't be kept, said under the tabs (2026-12-09: the save's failure was dropped).
    failed: Arc<Mutex<Option<String>>>,
    /// How many tabs were picked, numbering each save, so only the latest one's failure is said.
    asked: Arc<AtomicU64>,
}

/// One pick's save, landing: its failure is said only while it's the latest pick's (2026-12-09: an earlier pick's
/// failure, landing once another was picked and kept, was said under the tab kept).
struct Landed {
    failed: Arc<Mutex<Option<String>>>,
    asked: Arc<AtomicU64>,
    this: u64,
}

impl Landed {
    fn said(&self, kept: Result<(), String>) {
        if let (Err(err), Ok(mut failed)) = (kept, self.failed.lock())
            && self.asked.load(Ordering::SeqCst) == self.this
        {
            *failed = Some(err);
        }
    }
}

impl KeptTab {
    pub fn new(key: &'static str) -> Self {
        Self { key, read_for: None, failed: Arc::default(), asked: Arc::default() }
    }

    /// Shows the tab `name` (one of `names`) as though picked, kept with the open project, and not read back over
    /// until another project opens: for a screen sent to one of its tabs from elsewhere.
    pub fn choose(&mut self, app: &AppCtx, names: &[&str], at: &mut usize, name: &str) {
        let Some(i) = names.iter().position(|n| *n == name) else { return };
        *at = i;
        self.read_for = Some(shell_view::project_variables(app).map(|(id, _)| id).unwrap_or_default());
        self.keep(app, name);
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

    /// Keeps `name` as the tab shown in the open project. Saved every time, even when it's the tab kept now: a save
    /// of another tab may still be on its way, and would otherwise be the last to land (2026-12-09: One, Two, then One
    /// again before Two's save landed kept Two).
    pub fn keep(&self, app: &AppCtx, name: &str) {
        let Some((id, _)) = shell_view::project_variables(app) else { return };
        let args = json!({ "id": id, "patch": { "set": { self.key: name } }, "screen": "native-tabs" });
        let (app, failed, asked) = (app.clone(), self.failed.clone(), self.asked.clone());
        let this = asked.fetch_add(1, Ordering::SeqCst) + 1;
        let landed = Landed { failed: failed.clone(), asked, this };
        if let Ok(mut failed) = failed.lock() {
            *failed = None;
        }
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let kept = match taskproxy::commands::Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await.map(|_| ()),
                Err(err) => Err(err),
            };
            landed.said(kept);
        });
    }

    /// Draws `ui.tabs` for `names`, reading the kept tab back first and keeping the one picked. Returns whether the
    /// tab shown changed (read back or picked).
    pub fn tabs(&mut self, ui: &mut fabric_ui::Ui, app: &AppCtx, at: &mut usize, names: &[&str]) -> bool {
        self.drawn(ui, app, at, names, |ui, at| ui.tabs(at, names).changed())
    }

    /// `tabs` along a row, or `vertical`, one to a row, for beside what they show; always by name.
    pub fn placed_tabs(&mut self, ui: &mut fabric_ui::Ui, app: &AppCtx, at: &mut usize, names: &[&str], vertical: bool) -> bool {
        let options = fabric_ui::widgets::TabBarOptions { vertical, ..Default::default() };
        self.drawn(ui, app, at, names, |ui, at| ui.tab_bar("placed", at, names, options).changed)
    }

    fn drawn(&mut self, ui: &mut fabric_ui::Ui, app: &AppCtx, at: &mut usize, names: &[&str], draw: impl FnOnce(&mut fabric_ui::Ui, &mut usize) -> bool) -> bool {
        let restored = self.restore(app, names, at);
        let picked = draw(ui, at);
        if let Some(name) = names.get(*at).filter(|_| picked) {
            self.keep(app, name);
        }
        let failed = self.failed.lock().ok().and_then(|f| f.clone());
        if let Some(err) = failed
            && crate::widgets::alert(ui, &format!("The tab shown couldn't be kept: {err}"), "warning", true)
            && let Ok(mut failed) = self.failed.lock()
        {
            *failed = None;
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

    /// The last tab picked is the one kept, when it's the one kept already and another's save is still on its way.
    /// On one thread, so no save lands until the test waits.
    #[tokio::test]
    async fn the_last_tab_picked_is_kept_over_a_save_still_on_its_way() {
        let (app, _dir) = project().await;
        let kept = KeptTab::new("_testTab");
        kept.keep(&app, "One");
        settled().await;
        assert_eq!(shell_view::project_value(&app, "_testTab").map(|(_, v)| v), Some(json!("One")));
        kept.keep(&app, "Two");
        kept.keep(&app, "One");
        settled().await;
        assert_eq!(shell_view::project_value(&app, "_testTab").map(|(_, v)| v), Some(json!("One")));
    }

    /// A tab that couldn't be kept says why under the tabs, until another is picked (2026-12-09: the save's failure
    /// was dropped, and the tab opened next time wasn't the one left).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tab_not_kept_says_why_until_another_is_picked() {
        let (app, _dir) = project().await;
        let names = ["One", "Two"];
        let shown = Arc::new(Mutex::new((KeptTab::new("_testTab"), 0usize)));
        let (drawn, at) = (shown.clone(), app.clone());
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let (kept, tab) = &mut *drawn.lock().unwrap();
            kept.tabs(ui, &at, tab, &names);
        });
        harness.set_size(fabric_ui::vec2(500.0, 300.0)).step();
        *shown.lock().unwrap().0.failed.lock().unwrap() = Some(String::from("The disk is full."));
        harness.step();
        harness.get_label("The tab shown couldn't be kept: The disk is full.");
        harness.click(fabric_ui::Role::Tab, "Two");
        crate::ui::settle(&mut harness);
        assert!(harness.query(fabric_ui::Role::Label, "The tab shown couldn't be kept: The disk is full.").is_none());
        assert_eq!(shell_view::project_value(&app, "_testTab").map(|(_, v)| v), Some(json!("Two")));
    }

    #[test]
    fn only_the_latest_picks_failure_is_said() {
        let kept = KeptTab::new("_testTab");
        let (first, second) = (
            Landed { failed: kept.failed.clone(), asked: kept.asked.clone(), this: 1 },
            Landed { failed: kept.failed.clone(), asked: kept.asked.clone(), this: 2 },
        );
        kept.asked.store(2, Ordering::SeqCst);
        first.said(Err(String::from("An earlier pick's failure.")));
        assert_eq!(*kept.failed.lock().unwrap(), None);
        second.said(Err(String::from("The disk is full.")));
        assert_eq!(kept.failed.lock().unwrap().as_deref(), Some("The disk is full."));
    }

    /// Waits until the saves this test started have landed. The limit only ends a test that would otherwise wait forever.
    async fn settled() {
        let work = taskproxy::app::settle::here();
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        while work.going() > 0 {
            assert!(std::time::Instant::now() < deadline, "the saves never landed");
            tokio::task::yield_now().await;
        }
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
        crate::ui::settle(&mut harness);
        assert_eq!(shell_view::project_value(&app, "_testTab").map(|(_, v)| v), Some(json!("Three")), "kept with the project");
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
