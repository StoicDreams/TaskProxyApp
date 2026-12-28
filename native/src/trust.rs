//! The question a screen asks before doing what only a trusted project may (running its tests, servers, services,
//! triggers, agents, setup steps, page queries and requests): a dialog naming the project, whose Trust Project button
//! trusts it and then does what was asked, so a refusal is never left as a message with nothing to do about it.

use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// The open project's name, for a question about it.
pub fn project_name(app: &AppCtx) -> String {
    taskproxy::shell_view::open_project(app).map(|p| p.name).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| String::from("this project"))
}

/// Whether `err` is the services' refusal of a project not trusted yet (each says it its own way).
pub fn is_refusal(err: &str) -> bool {
    ["before running its scripts", "is not trusted to", "before its agents run", "run only in a trusted project"].iter().any(|said| err.contains(said))
}

/// A trust's answer once it lands, with what waited for it.
type Landed<A> = Arc<Mutex<Option<(A, Result<Value, String>)>>>;

/// Asks to trust the open project, then hands back what was waiting for it (`A`, the screen's own action).
pub struct TrustAsk<A> {
    asked: Option<A>,
    /// The trust's answer once it lands, with what waited for it
    answer: Landed<A>,
    trusting: bool,
    error: Option<String>,
}

impl<A> Default for TrustAsk<A> {
    fn default() -> Self {
        TrustAsk { asked: None, answer: Arc::new(Mutex::new(None)), trusting: false, error: None }
    }
}

impl<A: Clone + Send + 'static> TrustAsk<A> {
    /// Asks to trust the open project, to do `then` once it is.
    pub fn ask(&mut self, then: A) {
        self.asked = Some(then);
        self.error = None;
    }

    /// Asks when `err` is a refusal of an untrusted project and the open project isn't trusted, to do `then` once it
    /// is. Whether it asked: a refusal naming another project (a favorite's), the open one trusted, is said instead.
    pub fn ask_if_refused(&mut self, app: &AppCtx, err: &str, then: A) -> bool {
        let refused = is_refusal(err) && !taskproxy::shell_view::open_project_trusted(app);
        if refused {
            self.ask(then);
        }
        refused
    }

    #[cfg(test)]
    pub fn asking(&self) -> bool {
        self.asked.is_some()
    }

    /// Draws the question while one's asked. What waited for the trust, once the project is trusted.
    pub fn ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>) -> Option<A> {
        let landed = self.answer.lock().ok().and_then(|mut answer| answer.take());
        if let Some((then, result)) = landed {
            self.trusting = false;
            match result {
                Ok(_) => {
                    self.asked = None;
                    return Some(then);
                }
                Err(err) => self.error = Some(format!("The project couldn't be trusted: {err}")),
            }
        }
        let then = self.asked.clone()?;
        let project = taskproxy::shell_view::open_project(app);
        let name = project_name(app);
        let mut open = true;
        let mut trust = false;
        let mut cancelled = false;
        ui.dialog(&mut open, "Trust This Project?", |ui| {
            ui.wrapped_label(&format!(
                "{name} runs its own scripts and tools here (its tests, servers, services, triggers, agents and setup steps), which can do anything your user account can do. Only trust a project you know."
            ));
            if let Some(err) = &self.error {
                crate::widgets::alert(ui, err, "danger", false);
            }
            let label = if self.trusting { "Trusting…" } else { "Trust Project" };
            let (cancel, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Cancel"), &[crate::widgets::Action::new(label, "primary").enabled(!self.trusting)]);
            cancelled = cancel;
            trust = pressed[0].clicked();
        });
        if !open || cancelled {
            self.asked = None;
            self.error = None;
            return None;
        }
        if trust && let Some(project) = project {
            self.trusting = true;
            self.error = None;
            let (app, answer, wake) = (app.clone(), self.answer.clone(), wake.clone());
            taskproxy::app::spawn_ordered(app.turns(), async move {
                // (Added to the trusted list by the services, not sent whole as this screen saw it)
                let result = match Args::new(json!({ "path": project.path, "screen": "native-trust" })) {
                    Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "trust_project", args).await,
                    Err(err) => Err(err),
                };
                if let Ok(mut slot) = answer.lock() {
                    *slot = Some((then, result));
                }
                wake();
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_services_refusals_of_an_untrusted_project_are_known() {
        assert!(is_refusal("Trust Fabric Highlighter before running its scripts."));
        assert!(is_refusal("This project is not trusted to run its pages' queries yet."));
        assert!(is_refusal("This project is not trusted to send its pages' requests yet."));
        assert!(is_refusal("Trust App before its agents run."));
        assert!(!is_refusal("cargo test failed with exit code 101."));
    }

    /// A refusal is asked about only while the open project isn't trusted: one naming another project (a favorite's),
    /// the open one trusted, isn't, as trusting the open one would change nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn only_a_refusal_of_the_open_untrusted_project_is_asked_about() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path.clone() } })).unwrap()).await.unwrap();
        let mut ask: TrustAsk<()> = TrustAsk::default();
        assert!(ask.ask_if_refused(&app, "Trust Repo before running its scripts.", ()));
        let trust = json!({ "patch": { "set": { "app-trusted-projects": [path] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", Args::new(trust).unwrap()).await.unwrap();
        let mut ask: TrustAsk<()> = TrustAsk::default();
        assert!(!ask.ask_if_refused(&app, "Shop is not trusted to run its scripts yet.", ()));
        assert!(!ask.asking());
    }
}
