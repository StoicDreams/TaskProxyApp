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

pub struct Notifications {
    app: AppCtx,
    inbox: Arc<Mutex<Option<Vec<Value>>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub shown: BTreeMap<String, Notification>,
    /// New ones to pop up.
    pub popups: Vec<Notification>,
    asked: Option<Instant>,
    asking: bool,
    started: bool,
    project: Option<String>,
    stale: Arc<Mutex<bool>>,
}

impl Notifications {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Notifications {
        let stale = Arc::new(Mutex::new(false));
        {
            let (stale, wake) = (stale.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, _| {
                if event == "plugins-changed" {
                    if let Ok(mut s) = stale.lock() {
                        *s = true;
                    }
                    wake();
                }
            });
        }
        Notifications { app, inbox: Arc::default(), wake, shown: BTreeMap::new(), popups: Vec::new(), asked: None, asking: false, started: false, project: None, stale }
    }

    /// Asks again when it's time, or a plugin or the project changed; takes in an answer.
    pub fn tick(&mut self) {
        if let Some(lists) = self.inbox.lock().ok().and_then(|mut i| i.take()) {
            self.asking = false;
            let (added, gone) = changes(&self.shown, &lists);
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
        if !taskproxy::shell_view::app_data_loaded(&self.app) {
            return;
        }
        let project = taskproxy::shell_view::open_project(&self.app).map(|p| p.path);
        let stale = self.stale.lock().map(|mut s| std::mem::take(&mut *s)).unwrap_or(false);
        let due = self.asked.is_none_or(|at| at.elapsed() >= EVERY) || stale || project != self.project;
        if due && !self.asking {
            self.asking = true;
            self.asked = Some(Instant::now());
            self.project = project;
            let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
            taskproxy::app::spawn(async move {
                let lists = match Args::new(json!({})) {
                    Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "plugin_notifications", args).await.ok(),
                    Err(_) => None,
                };
                if let Ok(mut i) = inbox.lock() {
                    *i = Some(lists.and_then(|l| l.as_array().cloned()).unwrap_or_default());
                }
                wake();
            });
        } else if !self.asking {
            // Woken when the next ask is due
            let (wake, left) = (self.wake.clone(), EVERY.saturating_sub(self.asked.map(|a| a.elapsed()).unwrap_or_default()));
            if left > Duration::ZERO && left < EVERY {
                taskproxy::app::spawn(async move {
                    tokio::time::sleep(left).await;
                    wake();
                });
            }
        }
    }

    /// Closes one: it's read, so its plugin is told.
    pub fn close(&mut self, key: &str) {
        if let Some(n) = self.shown.remove(key) {
            let app = self.app.clone();
            taskproxy::app::spawn(async move {
                if let Ok(args) = Args::new(json!({ "id": n.plugin, "notification": n.id })) {
                    let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "plugin_notification_read", args).await;
                }
            });
        }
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
}
