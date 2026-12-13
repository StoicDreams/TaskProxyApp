//! Synced variables in the native app (the services' `remote::variable_sync`): the Sync switches, matching and
//! conflicts in the Variables tool, and Sync Variables in the Account panel's Remote Connections (the computers approved
//! for sync, with when each last synced). What's shown is `sync_status`, read again on `sync-changed` and when the
//! variables' definitions or the open project change. A browser's remote screen shows none of it: syncing is the
//! computer's own.

use crate::remote::when;
use fabric_ui::Ui;
use serde_json::{Value, json};
use std::cell::Cell;
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

enum Incoming {
    /// A status, with the number of the ask it answers and the project it was read for.
    Status(u64, String, Value),
    Note(String, &'static str),
    Changed,
}

/// The sync state one screen shows.
pub struct SyncView {
    /// The event listener `new` added, removed when this is dropped (each remote screen makes its own).
    listener: u64,
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub status: Option<Value>,
    asked: bool,
    /// The project the status was read for.
    read_for: String,
    /// The number of the last call made (each may answer with a status), and of the newest status taken in: answers
    /// land in any order, so an older one landing last, or one read for a project left since, is dropped (2026-12-09:
    /// after a switch, the old project's status could land last and show).
    asks: Cell<u64>,
    taken: u64,
    /// What the last action said, shown by its buttons.
    pub note: Option<(String, &'static str)>,
    /// The computer whose removal is being asked about.
    pub confirm_remove: Option<String>,
    /// The project chosen to link the open one to.
    link_at: usize,
}

/// A scope's name, as the services know it.
pub fn scope_name(project: bool) -> &'static str {
    if project { "project" } else { "global" }
}

/// What a variable's sync icon says: whether it syncs, and when it last changed on another computer.
pub fn variable_tip(variable: &Value) -> String {
    let synced = variable["synced"].as_bool().unwrap_or(false);
    let last = variable["last"]["by"].as_str().map(|by| format!(" Last changed on {by}, {}.", when(variable["last"]["at"].as_i64())));
    match (synced, last) {
        (true, Some(last)) => format!("Synced with your computers.{last} Click to stop syncing it."),
        (true, None) => String::from("Synced with your computers. Click to stop syncing it."),
        (false, Some(last)) => format!("Not synced here.{last} Click to sync it."),
        (false, None) => String::from("Not synced. Click to sync it with your computers approved for sync."),
    }
}

/// A conflict's choice as a button shows it: its value hidden as Variables hides values, and where it's from.
pub fn choice_label(choice: &Value, first: bool) -> String {
    let value = match choice["value"].as_str() {
        Some(value) => crate::variables::masked(value),
        None if choice["deleted"] == true => String::from("deleted"),
        None => String::from("cleared"),
    };
    let from = if first { String::from("this computer's") } else { format!("{}'s", choice["by"].as_str().unwrap_or("another computer")) };
    format!("Keep {value} ({from})")
}

impl Drop for SyncView {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl SyncView {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> SyncView {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        let listener = {
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                // (Definitions changing add or remove rows; drafts and other values change nothing shown here)
                let relevant = event == "sync-changed" || (event == "data-changed" && payload["fields"].get("variables").is_some());
                if relevant && let Ok(mut i) = inbox.lock() {
                    i.push(Incoming::Changed);
                    wake();
                }
            })
        };
        SyncView { listener, app, inbox, wake, status: None, asked: false, read_for: String::new(), asks: Cell::new(0), taken: 0, note: None, confirm_remove: None, link_at: 0 }
    }

    fn call(&self, name: &str, args: Value) {
        self.asks.set(self.asks.get() + 1);
        let (ask, read_for) = (self.asks.get(), self.read_for.clone());
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            let item = match (name.as_str(), result) {
                ("sync_now", Ok(done)) => Incoming::Note(
                    match done["synced"].as_u64().unwrap_or(0) {
                        0 => String::from("No computer approved for sync is connected right now. It syncs when one is."),
                        1 => String::from("Synced with 1 computer."),
                        n => format!("Synced with {n} computers."),
                    },
                    "success",
                ),
                (_, Ok(status)) if status.get("ready").is_some() => Incoming::Status(ask, read_for, status),
                (_, Ok(_)) => Incoming::Changed,
                (_, Err(err)) => Incoming::Note(err, "danger"),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(item);
            }
            wake();
        });
    }

    fn load(&mut self) {
        self.asked = true;
        self.read_for = taskproxy::shell_view::project_variables(&self.app).map(|(id, _)| id).unwrap_or_default();
        self.call("sync_status", json!({}));
    }

    /// Takes in what arrived, and reads the state again when the open project changed. False on a browser's remote
    /// screen, which shows nothing of sync.
    pub fn refresh(&mut self) -> bool {
        if crate::remote_screens::is_remote() {
            return false;
        }
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        let mut reload = !self.asked;
        for item in items {
            match item {
                Incoming::Status(ask, read_for, status) => {
                    if ask > self.taken && read_for == self.read_for {
                        (self.taken, self.status) = (ask, Some(status));
                    }
                }
                Incoming::Note(text, variant) if !text.is_empty() => self.note = Some((text, variant)),
                Incoming::Note(..) => {}
                Incoming::Changed => reload = true,
            }
        }
        let project = taskproxy::shell_view::project_variables(&self.app).map(|(id, _)| id).unwrap_or_default();
        if reload || project != self.read_for {
            self.load();
        }
        true
    }

    fn scope(&self, project: bool) -> Option<&Value> {
        self.status.as_ref().map(|s| &s[if project { "project" } else { "global" }]).filter(|v| v.is_object())
    }

    /// A variable's sync state in its scope.
    pub fn variable(&self, project: bool, name: &str) -> Option<&Value> {
        self.scope(project)?["variables"].as_array()?.iter().find(|v| v["name"] == name)
    }

    /// A variable's Sync switch, as an icon in its row (`size` across): filled when it syncs.
    pub fn row_button(&mut self, ui: &mut Ui, project: bool, name: &str, size: f32) -> bool {
        let Some(variable) = self.variable(project, name).cloned() else {
            return false;
        };
        let synced = variable["synced"].as_bool().unwrap_or(false);
        let conflict = variable["conflicts"].as_array().is_some_and(|c| !c.is_empty());
        let theme = if conflict { "warning" } else if synced { "success" } else { "secondary" };
        let spec = format!("circle_refresh|backing|theme:{theme}");
        let label = format!("{} {name}", if synced { "Stop Syncing" } else { "Sync" });
        let clicked = crate::icons::button_tip(ui, &spec, size, &label, &variable_tip(&variable)).clicked();
        if clicked {
            self.note = None;
            self.call("sync_set", json!({ "scope": scope_name(project), "name": name, "on": !synced }));
        }
        true
    }

    /// Above a scope's variables: the switch for all of them, how the project is matched (or linking it by hand),
    /// and any conflicts, each value with a button to keep it.
    pub fn scope_ui(&mut self, ui: &mut Ui, project: bool) {
        if !self.refresh() {
            return;
        }
        let Some(scope) = self.scope(project).cloned() else {
            return;
        };
        let computers = self.status.as_ref().and_then(|s| s["computers"].as_array().map(Vec::len)).unwrap_or(0);
        let mut all = scope["all"].as_bool().unwrap_or(false);
        let label = if project { "Sync every project variable with your computers" } else { "Sync every global variable with your computers" };
        if ui.toggle(&mut all, label).changed() {
            self.note = None;
            self.call("sync_set", json!({ "scope": scope_name(project), "name": Value::Null, "on": all }));
        }
        if computers == 0 {
            ui.small("No computer is approved for sync yet: approve your other computers in Tools, Account, under Remote Connections. What's switched on here syncs once one is.");
        }
        if project {
            self.match_ui(ui, &scope);
        }
        for variable in scope["variables"].as_array().cloned().unwrap_or_default() {
            for conflict in variable["conflicts"].as_array().cloned().unwrap_or_default() {
                let name = variable["name"].as_str().unwrap_or_default();
                let env = conflict["env"].as_str().unwrap_or_default();
                let where_ = if env.is_empty() { String::new() } else { format!(" in {env}") };
                crate::widgets::alert(ui, &format!("{name}{where_} was changed on two computers at once. Both values are kept until you choose one; this computer uses its own until then."), "warning", false);
                let choices = conflict["choices"].as_array().cloned().unwrap_or_default();
                let labels: Vec<String> = choices.iter().enumerate().map(|(at, choice)| choice_label(choice, at == 0)).collect();
                let actions: Vec<crate::widgets::Action> = labels.iter().map(|label| crate::widgets::Action::new(label, "primary")).collect();
                let (_, clicked) = ui.push_id((name, env), |ui| crate::widgets::action_row(ui, |_| (), &actions));
                if let Some(choice) = clicked.iter().position(|r| r.clicked()) {
                    self.note = None;
                    self.call("sync_resolve", json!({ "scope": scope_name(project), "env": env, "name": name, "choice": choice }));
                }
            }
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
    }

    /// How the open project is matched with the same project on other computers, or a choice to link it by hand.
    fn match_ui(&mut self, ui: &mut Ui, scope: &Value) {
        let matched = scope["matched"].as_bool().unwrap_or(false);
        match (scope["matchedBy"].as_str(), scope["syncId"].as_str()) {
            (Some("remote"), Some(remote)) if matched => ui.small(&format!("Matched on your other computers by its git remote, {remote}.")),
            (Some("remote"), Some(remote)) => ui.small(&format!("Matched by its git remote, {remote}, once another computer syncs it.")),
            (Some("link"), Some(_)) => ui.small("Linked by hand to the same project on another computer."),
            (Some("own"), _) => ui.small("It has no git remote, so your other computers can link their copy of it by hand."),
            _ => ui.small("It has no git remote. Switch a variable's sync on, or link it to a project another computer syncs."),
        };
        let options = scope["linkOptions"].as_array().cloned().unwrap_or_default();
        let linked = scope["matchedBy"] == "link";
        if matched && !linked || options.is_empty() && !linked {
            return;
        }
        // The project chosen at the left; Unlink, then Link (the primary action) at the right
        let mut actions = Vec::new();
        if linked {
            actions.push(crate::widgets::Action::icon("Unlink", "xmark", ""));
        }
        if !options.is_empty() {
            actions.push(crate::widgets::Action::icon("Link", "link", "primary"));
        }
        let link_at = &mut self.link_at;
        let (_, pressed) = crate::widgets::action_row(
            ui,
            |ui| {
                if !options.is_empty() {
                    let labels: Vec<String> = options.iter().map(|o| o["name"].as_str().unwrap_or_default().to_string()).collect();
                    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
                    *link_at = (*link_at).min(labels.len() - 1);
                    crate::widgets::select(ui, "Same project on another computer", link_at, &labels);
                }
            },
            &actions,
        );
        let clicked = |text: &str| actions.iter().position(|a| a.text == text).is_some_and(|i| pressed[i].clicked());
        if clicked("Unlink") {
            self.call("sync_link", json!({ "syncId": Value::Null }));
        }
        if clicked("Link")
            && let Some(option) = options.get(self.link_at)
        {
            self.note = None;
            self.call("sync_link", json!({ "syncId": option["syncId"] }));
        }
    }

    /// Settings' Sync Variables: the computers approved for sync, and those that could be.
    pub fn settings_ui(&mut self, ui: &mut Ui) {
        // Sync Now (the section's primary action) at the right of its title, once a computer is approved
        let ready = self.refresh();
        let approved = self.status.as_ref().and_then(|s| s["computers"].as_array().map(|c| !c.is_empty())).unwrap_or(false);
        let actions: Vec<crate::widgets::Action> = if ready { vec![crate::widgets::Action::icon("Sync Now", "refresh", "primary").enabled(approved)] } else { Vec::new() };
        let pressed = crate::layout::section_header(ui, "Sync Variables", &actions);
        if pressed.first().is_some_and(|r| r.clicked()) && approved {
            self.note = None;
            self.call("sync_now", json!({}));
        }
        if !ready {
            ui.wrapped_label("Which computers sync variables is chosen on this computer itself.");
            return;
        }
        if let Some((text, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        ui.wrapped_label("Your computers approved here keep the variables you choose in sync with this one: switch Sync on for a variable, or a whole scope, in the Variables tool. Values go only directly between your computers while they're connected, never through Stoic Dreams' servers, and browsers never get them. Approve this computer on each other computer too.");
        let Some(status) = self.status.clone() else {
            ui.weak("Reading…");
            return;
        };
        if status["ready"] == false {
            crate::widgets::alert(ui, "Synced variables couldn't be read, so nothing syncs until Task Proxy starts again.", "warning", false);
        }
        let computers = status["computers"].as_array().cloned().unwrap_or_default();
        if computers.is_empty() {
            ui.wrapped_label("No computer is approved for sync. Approve one of your connected computers below.");
        }
        for computer in &computers {
            let key = computer["key"].as_str().unwrap_or_default().to_string();
            let name = computer["name"].as_str().unwrap_or_default().to_string();
            ui.push_id(("sync", key.as_str()), |ui| {
                ui.horizontal_wrapped(|ui| {
                    crate::widgets::term(ui, &name, "");
                    crate::widgets::badge(ui, computer["code"].as_str().unwrap_or_default(), "secondary");
                    if computer["connected"] == true {
                        crate::widgets::badge(ui, "Connected", "success");
                    }
                });
                // Its own action at the right of its last row, asking first
                let (_, remove) = crate::widgets::action_row(
                    ui,
                    |ui| {
                        ui.small(&format!("Last synced {}.", when(computer["lastSynced"].as_i64())));
                    },
                    &[crate::widgets::Action::icon("Remove from Sync", "trash", "")],
                );
                if remove[0].clicked() {
                    self.confirm_remove = Some(key.clone());
                }
                if self.confirm_remove.as_deref() == Some(key.as_str()) {
                    let mut open = true;
                    let answer = ui.confirm_dialog(&mut open, "Remove from Sync", &format!("Remove {name} from sync? Your computers stop sending it changes, and it keeps the values it has until you clear them there."), "Remove", "Cancel");
                    if answer == Some(true) {
                        self.note = None;
                        self.call("sync_computer", json!({ "key": key, "on": false }));
                    }
                    if answer.is_some() || !open {
                        self.confirm_remove = None;
                    }
                }
            });
        }
        let candidates = status["candidates"].as_array().cloned().unwrap_or_default();
        if !candidates.is_empty() {
            ui.wrapped_label("Your computers connected with Remote Connections, not approved for sync:");
        }
        for candidate in &candidates {
            let key = candidate["key"].as_str().unwrap_or_default().to_string();
            ui.push_id(("sync-candidate", key.as_str()), |ui| {
                ui.horizontal_wrapped(|ui| {
                    crate::widgets::term(ui, candidate["name"].as_str().unwrap_or_default(), "");
                    crate::widgets::badge(ui, candidate["code"].as_str().unwrap_or_default(), "secondary");
                });
                let (_, approve) = crate::widgets::action_row(ui, |_| (), &[crate::widgets::Action::new("Approve for Sync", "success")]);
                if approve[0].clicked() {
                    self.note = None;
                    self.call("sync_computer", json!({ "key": key, "on": true }));
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_variables_icon_says_whether_it_syncs_and_where_it_last_changed() {
        assert!(variable_tip(&json!({ "synced": false })).starts_with("Not synced."));
        let tip = variable_tip(&json!({ "synced": true, "last": { "by": "Studio", "at": 1_700_000_000_000u64 } }));
        assert!(tip.starts_with("Synced with your computers. Last changed on Studio, 2023-11-14 22:13:20"), "{tip}");
        assert_eq!(choice_label(&json!({ "value": "ghp_abcdef123", "by": "Studio" }), false), "Keep ghp***123 (Studio's)");
        assert_eq!(choice_label(&json!({ "value": null, "deleted": true }), true), "Keep deleted (this computer's)");
        assert_eq!((scope_name(true), scope_name(false)), ("project", "global"));
    }

    /// Draws until what the screen asked for has landed and `done`, failing after 60 s (only to end a test that would
    /// hang: an answer played from another computer isn't counted by `settle`).
    async fn until(harness: &mut fabric_ui::Harness<'_>, mut done: impl FnMut(&fabric_ui::Harness<'_>) -> bool) {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        loop {
            crate::ui::settle(harness);
            if done(harness) {
                break;
            }
            assert!(std::time::Instant::now() < deadline, "never happened");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        crate::ui::settled(harness).await;
    }

    /// Statuses landing out of order: an older one, or one read for a project left since, never replaces the newest
    /// taken in.
    #[test]
    fn an_older_status_or_one_for_a_project_left_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut view = SyncView::new(app, Arc::new(|| {}));
        view.refresh();
        let status = |n: u64| json!({ "ready": true, "n": n });
        let read_for = view.read_for.clone();
        view.inbox.lock().unwrap().extend([Incoming::Status(3, read_for.clone(), status(3)), Incoming::Status(2, read_for.clone(), status(2))]);
        view.refresh();
        assert_eq!(view.status.as_ref().unwrap()["n"], 3, "the newer kept");
        view.inbox.lock().unwrap().push(Incoming::Status(4, String::from("left"), status(4)));
        view.refresh();
        assert_eq!(view.status.as_ref().unwrap()["n"], 3, "the project left's dropped");
        view.inbox.lock().unwrap().push(Incoming::Status(5, read_for, status(5)));
        view.refresh();
        assert_eq!(view.status.as_ref().unwrap()["n"], 5, "a newer one taken");
    }

    /// A computer approved for sync is listed with when it last synced, and a conflict's values each have a button
    /// that keeps it.
    #[tokio::test(flavor = "multi_thread")]
    async fn settings_list_the_computers_and_variables_offer_each_value_of_a_conflict() {
        taskproxy::shell_view::testing::use_throwaway_key();
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_app_data", Args::default()).await.unwrap();
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", Args::new(json!({ "patch": { "set": { "token": "ghp_mine_123" }, "fields": { "variables": ["token|secret|"] } } })).unwrap()).await.unwrap();
        taskproxy::shell_view::testing::play_sync_computer(&app, "Studio").unwrap();
        let view = std::rc::Rc::new(std::cell::RefCell::new(SyncView::new(app.clone(), Arc::new(|| {}))));
        let drawn = view.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| {
            let mut view = drawn.borrow_mut();
            view.settings_ui(ui);
            view.scope_ui(ui, false);
        });
        harness.set_size(fabric_ui::vec2(900.0, 1400.0)).step();
        until(&mut harness, |h| h.query(fabric_ui::Role::Button, "Remove from Sync").is_some()).await;
        assert_eq!(view.borrow().status.as_ref().unwrap()["computers"][0]["name"], "Studio");
        // Removing a computer from sync asks in a dialog first
        harness.click(fabric_ui::Role::Button, "Remove from Sync");
        harness.steps(2);
        harness.get(fabric_ui::Role::AlertDialog, "Remove from Sync");
        harness.click(fabric_ui::Role::Button, "Cancel");
        harness.steps(2);
        assert!(view.borrow().confirm_remove.is_none());
        // The whole scope switched on, then the same variable changed there and here at once
        harness.click(fabric_ui::Role::Switch, "Sync every global variable with your computers");
        until(&mut harness, |_| view.borrow().variable(false, "token").is_some_and(|v| v["synced"] == true)).await;
        taskproxy::shell_view::testing::play_sync_change(&app, "Studio", "token", Some("ghp_theirs_456"), true).await.unwrap();
        until(&mut harness, |h| h.query(fabric_ui::Role::Button, "Keep ghp***456 (Studio's)").is_some()).await;
        assert!(harness.query(fabric_ui::Role::Button, "Keep ghp***123 (this computer's)").is_some());
        harness.click(fabric_ui::Role::Button, "Keep ghp***456 (Studio's)");
        until(&mut harness, |h| h.query(fabric_ui::Role::Button, "Keep ghp***456 (Studio's)").is_none()).await;
        assert_eq!(taskproxy::shell_view::app_value(&app, "token"), json!("ghp_theirs_456"));
    }

    /// Each remote screen makes its own: dropping it removes its event listener, while the app lives on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_syncview_stops_listening() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let woken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let wake: std::sync::Arc<dyn Fn() + Send + Sync> = {
            let woken = woken.clone();
            std::sync::Arc::new(move || {
                woken.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            })
        };
        let woken_now = || woken.load(std::sync::atomic::Ordering::SeqCst);
        let shown = crate::sync::SyncView::new(app.clone(), wake);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "sync-changed", serde_json::json!({}));
        assert!(woken_now() > before, "heard while shown");
        drop(shown);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "sync-changed", serde_json::json!({}));
        assert_eq!(woken_now(), before, "not heard once dropped");
    }
}
