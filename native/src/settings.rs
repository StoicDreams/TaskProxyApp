//! Two parts of the native Settings (`home.rs`), as the web Settings has them: Performance (`app-script-performance`,
//! the priority and CPU threads scripts started from now on may use) and the Application Updates card (check, install,
//! and checking every 6 hours, `app-update-auto-check`).

use fabric_ui::{Ui, Variant};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

const PERFORMANCE: &str = "app-script-performance";
const PRIORITIES: [(&str, &str); 3] = [("normal", "Normal"), ("low", "Low"), ("lowest", "Lowest")];

/// The saved performance choices: a priority offered (else Normal), and the threads (0 for every one).
pub fn performance(saved: &Value) -> (&'static str, u64) {
    let priority = PRIORITIES
        .iter()
        .find(|(id, _)| saved["priority"] == *id)
        .map_or("normal", |(id, _)| *id);
    (priority, saved["threads"].as_u64().unwrap_or(0))
}

/// What a priority means here, as the web one says it.
pub fn priority_note(priority: &str, idle: bool) -> &'static str {
    match priority {
        "low" => {
            "Scripts run below your other programs, so the computer stays responsive while they work."
        }
        "lowest" if idle => {
            "Scripts only use CPU time nothing else wants. A busy computer can slow them a lot."
        }
        "lowest" => "Scripts run at the lowest priority this computer offers.",
        _ => "Scripts run as any program you start does.",
    }
}

enum Incoming {
    Info(Value),
    Update(Result<Value, String>),
    Installed(Result<Value, String>),
}

pub struct Settings {
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// What this computer offers scripts: its threads, and whether they and the idle priority can be used.
    pub info: Option<Value>,
    asked: bool,
    /// The update found, when one was.
    pub update: Option<Value>,
    pub note: Option<(String, Variant)>,
}


impl Settings {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Settings {
        Settings {
            app,
            inbox: Arc::default(),
            wake,
            info: None,
            asked: false,
            update: None,
            note: None,
        }
    }

    fn call(
        &self,
        name: &str,
        args: Value,
        then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static,
    ) {
        let (app, inbox, wake, name) = (
            self.app.clone(),
            self.inbox.clone(),
            self.wake.clone(),
            name.to_string(),
        );
        taskproxy::app::spawn(async move {
            let result = match Args::new(args) {
                Ok(args) => {
                    taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await
                }
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    fn save(&self, key: &str, value: Value) {
        self.call(
            "patch_app_data",
            json!({ "patch": { "set": { key: value } }, "screen": "native-settings" }),
            |_| Incoming::Info(Value::Null),
        );
    }

    /// Takes in what the services answered, and asks what this computer offers scripts the first time.
    pub fn take_incoming(&mut self) {
        let items = self
            .inbox
            .lock()
            .map(|mut i| std::mem::take(&mut *i))
            .unwrap_or_default();
        for item in items {
            match item {
                Incoming::Info(info) if !info.is_null() => self.info = Some(info),
                Incoming::Info(_) => {}
                Incoming::Update(Ok(Value::Null)) => {
                    self.update = None;
                    self.note = Some((String::from("App is up to date."), Variant::Info));
                }
                Incoming::Update(Ok(update)) => {
                    self.note = Some((
                        format!(
                            "Version {} is available. Click Install Updates to proceed.",
                            update["version"].as_str().unwrap_or_default()
                        ),
                        Variant::Success,
                    ));
                    self.update = Some(update);
                }
                Incoming::Installed(Ok(message)) => {
                    self.update = None;
                    self.note = Some((
                        message.as_str().unwrap_or("Installed.").to_string(),
                        Variant::Success,
                    ));
                }
                Incoming::Update(Err(err)) | Incoming::Installed(Err(err)) => {
                    self.note = Some((err, Variant::Error))
                }
            }
        }
        if !self.asked {
            self.asked = true;
            self.call("script_performance_info", json!({}), |r| {
                Incoming::Info(r.unwrap_or(Value::Null))
            });
        }
    }

    pub(crate) fn performance_ui(&mut self, ui: &mut Ui) {
        self.take_incoming();
        ui.wrapped_label("These limits apply to the scripts Task Proxy runs: in the Terminal Manager, from pages, and favorites, along with everything those scripts start. A script running now keeps the limits it started with. Scripts opened in a separate terminal window are started by that window, so these can't reach them.");
        let Some(info) = self.info.clone() else {
            ui.weak("Reading what this computer offers…");
            return;
        };
        let saved = taskproxy::shell_view::app_value(&self.app, PERFORMANCE);
        let (priority, threads) = performance(&saved);
        ui.heading("Priority");
        let mut at = PRIORITIES
            .iter()
            .position(|(id, _)| *id == priority)
            .unwrap_or(0);
        let labels: Vec<&str> = PRIORITIES.iter().map(|(_, l)| *l).collect();
        if ui.segmented(&mut at, &labels).changed() {
            self.save(
                PERFORMANCE,
                json!({ "priority": PRIORITIES[at].0, "threads": threads }),
            );
        }
        ui.wrapped_label(priority_note(
            priority,
            info["hasIdlePriority"].as_bool().unwrap_or(false),
        ));
        ui.heading("CPU threads");
        let all = info["threads"].as_u64().unwrap_or(1).max(1);
        let can = info["canLimitThreads"].as_bool().unwrap_or(false) && all >= 2;
        let mut shown = if threads > 0 && threads < all {
            threads as f32
        } else {
            all as f32
        };
        let count = if shown.round() as u64 >= all {
            format!("All {all} threads")
        } else {
            format!("{} of {all} threads", shown.round())
        };
        // A track with a thumb landing on whole threads, the count beside it, as the web one has it (what it is in
        // its tooltip and for a screen reader)
        let r = ui.horizontal(|ui| {
            let count_w = ui.layout_text(&format!("All {all} threads"), ui.theme().text_size, None).size.x + ui.theme().item_spacing.x;
            let w = (ui.available_width() - count_w).max(80.0);
            let r = ui.add_enabled(can, |ui| ui.range_slider(&mut shown, 1.0..=all as f32, 1.0, w, "CPU threads scripts may use"));
            ui.tooltip(&r, "CPU threads scripts may use");
            ui.label(&count);
            r
        });
        if r.changed() {
            let value = shown.round() as u64;
            self.save(
                PERFORMANCE,
                json!({ "priority": priority, "threads": if value >= all { 0 } else { value } }),
            );
        }
        ui.wrapped_label(if info["canLimitThreads"].as_bool().unwrap_or(false) {
            "Tools that size themselves to the computer, such as cargo, see only these threads and start fewer jobs."
        } else {
            "This computer can't keep scripts to some CPU threads, so only their priority can be lowered."
        });
    }

    /// Asks whether there's a newer app, saying so while it does.
    pub fn check_updates(&mut self) {
        self.note = Some((String::from("Checking for updates..."), Variant::Info));
        self.call("check_update", json!({}), Incoming::Update);
    }

    pub(crate) fn updates_ui(&mut self, ui: &mut Ui) {
        self.take_incoming();
        let version = taskproxy::shell_view::app_value(&self.app, "app-version");
        ui.horizontal_wrapped(|ui| {
            if crate::widgets::button(ui, "Check for Updates", "primary").clicked() {
                self.check_updates();
            }
            if ui
                .add_enabled(self.update.is_some(), |ui| crate::widgets::button(ui, "Install Updates", "success"))
                .clicked()
            {
                self.note = Some((
                    String::from("Downloading and installing update... Please wait."),
                    Variant::Info,
                ));
                self.call("install_update", json!({}), Incoming::Installed);
            }
        });
        crate::widgets::badge(
            ui,
            &format!("Current Version: v{}", version.as_str().unwrap_or(env!("CARGO_PKG_VERSION"))),
            "info",
        );
        if let Some((note, variant)) = self.note.clone() {
            let variant = match variant {
                Variant::Success => "success",
                Variant::Error => "danger",
                Variant::Warning => "warning",
                _ => "info",
            };
            if crate::widgets::alert(ui, &note, variant, true) {
                self.note = None;
            }
        }
        let mut auto = taskproxy::shell_view::app_value(&self.app, "app-update-auto-check")
            .as_bool()
            .unwrap_or(false);
        if ui
            .checkbox(&mut auto, "Check for app and plugin updates every 6 hours")
            .changed()
        {
            self.save("app-update-auto-check", Value::Bool(auto));
        }
    }

    /// The tray icon's switch (`app-tray`, off until turned on), and why it isn't shown when it couldn't be. Only the
    /// computer's own window turns it on.
    pub(crate) fn tray_ui(&mut self, ui: &mut Ui) {
        if !crate::tray::supported() {
            ui.wrapped_label("The tray icon isn't on this system yet.");
            return;
        }
        ui.wrapped_label("Task Proxy's icon in the system tray, whose menu runs the open project's favorite scripts.");
        let mut on = taskproxy::shell_view::app_value(&self.app, crate::tray::KEY).as_bool().unwrap_or(false);
        let r = ui.add_enabled(!crate::remote_screens::is_remote(), |ui| ui.checkbox(&mut on, "Show Task Proxy in the system tray"));
        if r.changed() {
            self.save(crate::tray::KEY, Value::Bool(on));
        }
        if on && let Some(problem) = crate::tray::problem() {
            crate::widgets::alert(ui, &problem, "warning", false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};
    use std::cell::RefCell;
    use std::rc::Rc;

    #[tokio::test(flavor = "multi_thread")]
    async fn the_tray_switch_saves_app_tray_and_says_why_when_it_couldnt_show() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::NativeHost::default());
        let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        {
            let heard = heard.clone();
            taskproxy::events::listen(&app, move |event, payload| {
                if event == "data-changed" {
                    heard.lock().unwrap().push(payload.clone());
                }
            });
        }
        let settings = Rc::new(RefCell::new(Settings::new(app.clone(), std::sync::Arc::new(|| {}))));
        let drawn = settings.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().tray_ui(ui));
        harness.step();
        if !crate::tray::supported() {
            assert!(harness.query(Role::Label, "The tray icon isn't on this system yet.").is_some());
            return;
        }
        harness.click(Role::CheckBox, "Show Task Proxy in the system tray").step();
        tokio::time::timeout(std::time::Duration::from_secs(10), async {
            while !heard.lock().unwrap().iter().any(|p| p.to_string().contains("\"app-tray\":true")) {
                harness.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("app-tray saved as on");
    }

    #[test]
    fn saved_choices_read_as_the_web_one_keeps_them() {
        assert_eq!(
            performance(&json!({ "priority": "low", "threads": 4 })),
            ("low", 4)
        );
        assert_eq!(performance(&json!({ "priority": "fast" })), ("normal", 0));
        assert_eq!(
            priority_note("lowest", true),
            "Scripts only use CPU time nothing else wants. A busy computer can slow them a lot."
        );
    }

    /// The CPU threads slider only ever shows whole threads, while it's dragged as well as once let go.
    #[test]
    fn the_cpu_threads_slider_shows_whole_threads_while_it_is_dragged() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::NativeHost::default());
        let settings = Rc::new(RefCell::new(Settings::new(app, Arc::new(|| {}))));
        settings.borrow_mut().info = Some(json!({ "threads": 12, "canLimitThreads": true, "hasIdlePriority": true }));
        settings.borrow_mut().asked = true;
        let drawn = settings.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().performance_ui(ui));
        harness.set_size(fabric_ui::vec2(600.0, 400.0)).step();
        let track = harness.get(Role::Slider, "CPU threads scripts may use").rect;
        // Held part way along, between two whole threads
        harness.drag_hold(fabric_ui::vec2(track.max.x - 2.0, track.center().y), fabric_ui::vec2(track.min.x + track.width() * 0.61, track.center().y));
        let node = harness.get(Role::Slider, "CPU threads scripts may use");
        let value = node.numeric.as_ref().map(|n| n.value).unwrap();
        assert_eq!(value.fract(), 0.0, "{value}");
        assert!(node.value.as_deref().is_none_or(|v| !v.contains('.')), "{:?}", node.value);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_priority_and_auto_check_are_saved_as_the_web_settings_keep_them() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(
            Ok(dir.path().join("data")),
            crate::host::NativeHost::default(),
        );
        let settings = Rc::new(RefCell::new(Settings::new(app.clone(), Arc::new(|| {}))));
        let drawn = settings.clone();
        let mut harness = Harness::new(move |ui| {
            let mut settings = drawn.borrow_mut();
            settings.performance_ui(ui);
            settings.updates_ui(ui);
        });
        let until = |harness: &mut Harness<'_>, done: &dyn Fn() -> bool| {
            for _ in 0..2000 {
                if done() {
                    return;
                }
                harness.step();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            panic!("the services answered");
        };
        until(&mut harness, &|| settings.borrow().info.is_some());
        harness.step();
        harness.click(Role::RadioButton, "Low").step();
        until(&mut harness, &|| {
            taskproxy::shell_view::app_value(&app, PERFORMANCE)["priority"] == "low"
        });
        harness
            .click(
                Role::CheckBox,
                "Check for app and plugin updates every 6 hours",
            )
            .step();
        until(&mut harness, &|| {
            taskproxy::shell_view::app_value(&app, "app-update-auto-check") == json!(true)
        });
    }
}
