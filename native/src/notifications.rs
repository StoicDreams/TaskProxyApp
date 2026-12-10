//! Plugins' notifications, in the Alerts tool, as `pluginAlerts` in app.js has them: asked for every two minutes (and
//! when a plugin or the project changes), new ones popping up (except those found as the app starts, which only join
//! the list), one the plugin stops listing removed, and closing one telling the plugin it was read. A notification's
//! text links to the plugin's pages it names.

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

const EVERY: Duration = Duration::from_secs(120);

/// Text that links to a plugin page: the text, the page, and its params.
pub type Link = (String, String, Map<String, Value>);

/// A notification shown: its plugin and id, title, what's under it (plugin and time), text, theme, and links.
#[derive(Clone, Debug, PartialEq)]
pub struct Notification {
    pub plugin: String,
    pub id: String,
    pub title: String,
    pub meta: String,
    pub text: String,
    pub theme: &'static str,
    /// Text that links to a plugin page: the text, the page, and its params.
    pub links: Vec<Link>,
}

/// What an answer changes: notifications to add (and pop up unless it's the first answer), and keys to remove.
pub fn changes(shown: &BTreeMap<String, Notification>, lists: &[Value]) -> (Vec<Notification>, Vec<String>) {
    let mut added = Vec::new();
    let mut gone = Vec::new();
    let listed: Vec<&str> = lists.iter().filter_map(|l| l["id"].as_str()).collect();
    for list in lists {
        let plugin = list["id"].as_str().unwrap_or_default();
        // A plugin that failed keeps what it showed
        let Some(items) = list["items"].as_array().filter(|_| list["error"].is_null()) else { continue };
        let mut current = Vec::new();
        for item in items {
            let Some(id) = item["id"].as_str().filter(|i| !i.is_empty()) else { continue };
            let key = format!("{plugin}:{id}");
            current.push(key.clone());
            if shown.contains_key(&key) {
                continue;
            }
            let theme = match item["theme"].as_str() {
                Some("success") => "success",
                Some("warning") => "warning",
                Some("danger") => "danger",
                _ => "info",
            };
            let meta = [list["name"].as_str().unwrap_or_default(), item["time"].as_str().unwrap_or_default()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
            let links = item["links"].as_array().into_iter().flatten().filter_map(|l| Some((l["text"].as_str().filter(|t| !t.is_empty())?.to_string(), l["page"].as_str().filter(|p| !p.is_empty())?.to_string(), l["params"].as_object().cloned().unwrap_or_default()))).collect();
            added.push(Notification { plugin: plugin.to_string(), id: id.to_string(), title: item["title"].as_str().unwrap_or_default().to_string(), meta, text: item["text"].as_str().unwrap_or_default().to_string(), theme, links });
        }
        gone.extend(shown.keys().filter(|k| k.starts_with(&format!("{plugin}:")) && !current.contains(k)).cloned());
    }
    // A plugin turned off, or removed
    gone.extend(shown.keys().filter(|k| !listed.contains(&k.split(':').next().unwrap_or_default())).cloned());
    gone.sort();
    gone.dedup();
    (added, gone)
}

/// Text split where links' texts appear: each part, and the link it is when it is one.
pub fn linked<'a>(text: &'a str, links: &'a [Link]) -> Vec<(&'a str, Option<&'a Link>)> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let found = links.iter().filter_map(|l| rest.find(l.0.as_str()).map(|at| (at, l))).min_by_key(|(at, _)| *at);
        match found {
            Some((at, link)) => {
                if at > 0 {
                    out.push((&rest[..at], None));
                }
                out.push((&rest[at..at + link.0.len()], Some(link)));
                rest = &rest[at + link.0.len()..];
            }
            None => {
                out.push((rest, None));
                break;
            }
        }
    }
    out
}

/// An ask's answer: the project (its path) open when it was asked, and each plugin's list (None when the ask failed).
type Answer = (Option<String>, Option<Vec<Value>>);

pub struct Notifications {
    app: AppCtx,
    /// Its listener for plugins changing, let go with it (a remote screen's shell comes and goes).
    listener: u64,
    /// An ask's answer, with the project (its path) open when it was asked.
    inbox: Arc<Mutex<Option<Answer>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub shown: BTreeMap<String, Notification>,
    /// New ones to pop up.
    pub popups: Vec<Notification>,
    asked: Option<Instant>,
    asking: bool,
    started: bool,
    project: Option<String>,
    stale: Arc<Mutex<bool>>,
    /// The ask a waker is already waiting out, so `tick` (every frame) starts one per ask, not one per frame.
    waking_for: Option<Instant>,
    /// Why a plugin couldn't be told one closed was read, for the app's alerts (`take_unread`).
    unread: Arc<Mutex<Vec<String>>>,
}

#[cfg(test)]
thread_local! {
    /// How many wakers `wake_when_due` started on this thread.
    pub static WAKERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Drop for Notifications {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl Notifications {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Notifications {
        let stale = Arc::new(Mutex::new(false));
        let listener = {
            let (stale, wake) = (stale.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, _| {
                if event == "plugins-changed" {
                    if let Ok(mut s) = stale.lock() {
                        *s = true;
                    }
                    wake();
                }
            })
        };
        Notifications { listener, app, inbox: Arc::default(), wake, shown: BTreeMap::new(), popups: Vec::new(), asked: None, asking: false, started: false, project: None, stale, waking_for: None, unread: Arc::default() }
    }

    /// Asks again when it's time, or a plugin or the project changed; takes in an answer.
    pub fn tick(&mut self) {
        let project = taskproxy::shell_view::open_project_path(&self.app);
        if let Some((asked_in, lists)) = self.inbox.lock().ok().and_then(|mut i| i.take()) {
            self.asking = false;
            // (One asked in a project left since is dropped: the next ask is for the project open now. A failed ask
            // changes nothing: taken as an empty list it removed every one shown, and all popped up again as new on
            // the next answer, 2026-12-09)
            if let (true, Some(lists)) = (asked_in == project, lists) {
                self.take(&lists);
            }
        }
        if !taskproxy::shell_view::app_data_loaded(&self.app) {
            return;
        }
        // Read, and taken only when an ask starts: a change heard while asking is asked for once that answer lands
        // (2026-12-09: taken every frame, one heard while asking was lost until the next ask was due)
        let stale = self.stale.lock().map(|s| *s).unwrap_or(false);
        let due = self.asked.is_none_or(|at| at.elapsed() >= EVERY) || stale || project != self.project;
        if due && !self.asking {
            if let Ok(mut s) = self.stale.lock() {
                *s = false;
            }
            self.asking = true;
            self.asked = Some(Instant::now());
            self.project = project.clone();
            let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
            taskproxy::app::spawn(async move {
                let lists = match Args::new(json!({})) {
                    Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "plugin_notifications", args).await.ok(),
                    Err(_) => None,
                };
                if let Ok(mut i) = inbox.lock() {
                    *i = Some((project, lists.and_then(|l| l.as_array().cloned())));
                }
                wake();
            });
        } else if !self.asking {
            self.wake_when_due();
        }
    }

    /// Takes in an answer for the project open: new ones added (and popped up after the first answer), gone ones
    /// removed.
    fn take(&mut self, lists: &[Value]) {
        let (added, gone) = changes(&self.shown, lists);
        for key in gone {
            self.shown.remove(&key);
        }
        for n in added {
            if self.started {
                self.popups.push(n.clone());
            }
            self.shown.insert(format!("{}:{}", n.plugin, n.id), n);
        }
        self.started = true;
    }

    /// Wakes the window when the next ask is due: one waker for each ask.
    fn wake_when_due(&mut self) {
        let Some(asked) = self.asked else { return };
        if self.waking_for == Some(asked) {
            return;
        }
        let left = EVERY.saturating_sub(asked.elapsed());
        if left.is_zero() {
            return;
        }
        self.waking_for = Some(asked);
        #[cfg(test)]
        WAKERS.with(|n| n.set(n.get() + 1));
        let wake = self.wake.clone();
        taskproxy::app::spawn(async move {
            tokio::time::sleep(left).await;
            wake();
        });
    }

    /// Closes one: it's read, so its plugin is told. When it can't be, that's said in the alerts, since the plugin
    /// still lists it and it comes back (2026-12-09: the answer was dropped, and it came back without a word).
    pub fn close(&mut self, key: &str) {
        if let Some(n) = self.shown.remove(key) {
            let (app, unread, wake) = (self.app.clone(), self.unread.clone(), self.wake.clone());
            taskproxy::app::spawn(async move {
                let told = match Args::new(json!({ "id": n.plugin, "notification": n.id })) {
                    Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "plugin_notification_read", args).await.map(|_| ()),
                    Err(err) => Err(err),
                };
                if let (Err(err), Ok(mut unread)) = (told, unread.lock()) {
                    unread.push(format!("{} couldn't be told \"{}\" was read, so it may show again: {err}", n.meta.split(" · ").next().unwrap_or(&n.plugin), n.title));
                    drop(unread);
                    wake();
                }
            });
        }
    }

    /// Why plugins couldn't be told the notifications closed were read, since last taken.
    pub fn take_unread(&mut self) -> Vec<String> {
        self.unread.lock().map(|mut u| std::mem::take(&mut *u)).unwrap_or_default()
    }

    /// Closes them all, each read.
    pub fn clear(&mut self) {
        let keys: Vec<String> = self.shown.keys().cloned().collect();
        for key in keys {
            self.close(&key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_add_new_notifications_keep_a_failed_plugins_and_drop_what_is_gone() {
        let first = vec![json!({ "id": "jira", "name": "Jira", "items": [{ "id": "1", "title": "A-1 assigned", "time": "now", "theme": "warning", "links": [{ "text": "A-1", "page": "issue", "params": { "key": "A-1" } }] }] })];
        let (added, gone) = changes(&BTreeMap::new(), &first);
        assert_eq!((added.len(), gone.len()), (1, 0));
        assert_eq!((added[0].meta.as_str(), added[0].theme), ("Jira · now", "warning"));
        let mut shown = BTreeMap::new();
        shown.insert(String::from("jira:1"), added[0].clone());
        // A failed plugin keeps its own
        let (added, gone) = changes(&shown, &[json!({ "id": "jira", "error": "offline" })]);
        assert!(added.is_empty() && gone.is_empty());
        // One no longer listed, and a plugin turned off
        let (_, gone) = changes(&shown, &[json!({ "id": "jira", "items": [] })]);
        assert_eq!(gone, ["jira:1"]);
        let (_, gone) = changes(&shown, &[]);
        assert_eq!(gone, ["jira:1"]);
        let parts = linked("Issue A-1 was assigned", &shown["jira:1"].links);
        assert_eq!(parts.iter().map(|p| (p.0, p.1.is_some())).collect::<Vec<_>>(), [("Issue ", false), ("A-1", true), (" was assigned", false)]);
    }

    /// Let go (a remote screen's shell closing), it stops listening for plugins changing.
    #[test]
    fn notifications_let_go_stop_listening() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let notifications = Notifications::new(app.clone(), Arc::new(|| {}));
        let stale = notifications.stale.clone();
        assert_eq!(Arc::strong_count(&stale), 3, "its own, its listener's and this one");
        drop(notifications);
        assert_eq!(Arc::strong_count(&stale), 1, "only this one, the app still running");
        drop(app);
    }

    /// Waiting for the next ask starts one waker for it, not one each frame `tick` runs (thousands of timers).
    #[test]
    fn one_waker_waits_for_each_ask_however_many_frames_draw() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut notifications = Notifications::new(app, Arc::new(|| {}));
        let before = WAKERS.with(|n| n.get());
        notifications.asked = Some(Instant::now());
        for _ in 0..5 {
            notifications.wake_when_due();
        }
        assert_eq!(WAKERS.with(|n| n.get()) - before, 1);
        // The next ask gets a waker of its own
        notifications.asked = Some(Instant::now() + Duration::from_millis(1));
        notifications.wake_when_due();
        assert_eq!(WAKERS.with(|n| n.get()) - before, 2);
    }

    /// An answer to an ask made in a project left since is dropped, never shown or popped up in the project open now;
    /// one for the project open is taken.
    #[test]
    fn an_answer_for_a_project_left_is_dropped() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut notifications = Notifications::new(app, Arc::new(|| {}));
        let lists = vec![json!({ "id": "jira", "name": "Jira", "items": [{ "id": "1", "title": "A-1 assigned" }] })];
        notifications.started = true;
        notifications.asking = true;
        *notifications.inbox.lock().unwrap() = Some((Some(String::from("/left")), Some(lists.clone())));
        notifications.tick();
        assert!(notifications.shown.is_empty() && notifications.popups.is_empty(), "dropped");
        // (No project is open)
        *notifications.inbox.lock().unwrap() = Some((None, Some(lists)));
        notifications.tick();
        assert_eq!(notifications.shown.len(), 1);
    }

    /// A notification closed whose plugin can't be told it was read (here, a plugin not installed) says so for the
    /// alerts (2026-12-09: the answer was dropped, and it came back without a word).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_notification_whose_plugin_cant_be_told_its_read_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut notifications = Notifications::new(app, Arc::new(|| {}));
        let lists = vec![json!({ "id": "jira", "name": "Jira", "items": [{ "id": "1", "title": "A-1 assigned" }] })];
        notifications.take(&lists);
        let key = notifications.shown.keys().next().unwrap().clone();
        notifications.close(&key);
        let deadline = Instant::now() + Duration::from_secs(60);
        let said = loop {
            let said = notifications.take_unread();
            if !said.is_empty() {
                break said;
            }
            assert!(Instant::now() < deadline, "never said");
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        assert!(said[0].starts_with("Jira couldn't be told \"A-1 assigned\" was read"), "{said:?}");
    }

    /// A failed ask leaves the notifications shown as they were, rather than removing them all (to pop up again as
    /// new on the next answer).
    #[test]
    fn a_failed_ask_keeps_the_notifications_shown() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut notifications = Notifications::new(app, Arc::new(|| {}));
        let lists = vec![json!({ "id": "jira", "name": "Jira", "items": [{ "id": "1", "title": "A-1 assigned" }] })];
        notifications.asking = true;
        *notifications.inbox.lock().unwrap() = Some((None, Some(lists.clone())));
        notifications.tick();
        assert_eq!(notifications.shown.len(), 1);
        notifications.asking = true;
        *notifications.inbox.lock().unwrap() = Some((None, None));
        notifications.tick();
        assert!(!notifications.asking, "the ask is over");
        assert_eq!(notifications.shown.len(), 1, "still shown");
        // The next answer brings nothing new to pop up
        notifications.asking = true;
        *notifications.inbox.lock().unwrap() = Some((None, Some(lists)));
        notifications.tick();
        assert!(notifications.popups.is_empty(), "nothing popped up again");
    }

    /// Plugins changing while an ask is out are asked about once its answer lands, not left until the next ask is due.
    #[tokio::test(flavor = "multi_thread")]
    async fn plugins_changed_while_asking_are_asked_for_after_the_answer() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_app_data", Args::new(json!({})).unwrap()).await.unwrap();
        let mut notifications = Notifications::new(app.clone(), Arc::new(|| {}));
        // An ask is out, just made, in the project open (none)
        let asked = Instant::now();
        (notifications.asked, notifications.asking, notifications.project) = (Some(asked), true, taskproxy::shell_view::open_project_path(&app));
        // (As its listener marks it on hearing "plugins-changed")
        *notifications.stale.lock().unwrap() = true;
        notifications.tick();
        assert!(*notifications.stale.lock().unwrap(), "heard, kept for after the answer");
        *notifications.inbox.lock().unwrap() = Some((notifications.project.clone(), Some(Vec::new())));
        notifications.tick();
        assert!(notifications.asking && notifications.asked != Some(asked), "asked again");
        assert!(!*notifications.stale.lock().unwrap(), "taken by the ask");
    }
}
