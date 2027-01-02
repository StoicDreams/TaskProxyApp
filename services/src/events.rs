//! The app's one event bus. Each event goes to:
//! - the app's window, through the `Host`;
//! - the native UI, through the listeners added with `listen`;
//! - every connected remote browser, when the event is one listed in `BROWSER_EVENTS`. An event carrying secrets
//!   reaches browsers redacted (`send_redacted`), and so do the listeners of a browser's screen run on this computer
//!   (added with an app context made by `AppCtx::for_browser`), which hear only what a browser is sent.

use crate::prelude::*;
use crate::remote::Remote;
use std::sync::atomic::AtomicU64;

/// The events a browser is sent. Each needs only the View level.
pub(crate) const BROWSER_EVENTS: &[&str] = &[
    "run-changed",
    "terminal-data",
    "commit-jobs-changed",
    // Git Across Repos' rows: statuses and results, which carry no variable value
    crate::services::across_repos::RESULT,
    crate::services::across_repos::STATUS,
    "data-changed",
    // (Redacted: each provider's name and models only, `ai::for_browser`)
    "ai-settings-changed",
    crate::remote::service::CHANGED,
    // (The project's folder, which View can list)
    crate::services::projects::PROJECT_SWITCHED,
    crate::services::project_watch::CHANGED,
    // (Paths in the project, which View can list)
    crate::services::project_watch::OPEN_CHANGED,
    // (The repo's path in the project)
    crate::services::project_watch::HEAD_CHANGED,
    // (Which items changed, by id: no text)
    crate::services::tasks::CHANGED,
    // (The project's and the plugin's ids)
    crate::plugins::sync::CHANGED,
    // (The project and what ran, or why it couldn't: no values)
    crate::services::test_runner::CHANGED,
];

/// A native listener: called with each event's name and payload, on the thread that sent it.
pub(crate) type Listener = Arc<dyn Fn(&str, &Value) + Send + Sync>;

/// The native UI's listeners.
#[derive(Default)]
pub(crate) struct Listeners {
    next: AtomicU64,
    /// Each listener, and whether it's a remote browser's screen's.
    list: Mutex<Vec<(u64, bool, Listener)>>,
}

/// Adds a listener for every event, and returns the id that removes it.
pub fn listen(app: &AppCtx, listener: impl Fn(&str, &Value) + Send + Sync + 'static) -> u64 {
    let listeners = app.state::<Listeners>();
    let id = listeners.next.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut list) = listeners.list.lock() {
        list.push((id, app.browser_key().is_some(), Arc::new(listener)));
    }
    id
}

/// Removes the listener `listen` gave `id`.
pub fn unlisten(app: &AppCtx, id: u64) {
    if let Ok(mut list) = app.state::<Listeners>().list.lock() {
        list.retain(|(listening, _, _)| *listening != id);
    }
}

/// Whether any browser is connected, so work done only for browsers can be skipped.
pub(crate) fn has_browsers(app: &AppCtx) -> bool {
    app.try_state::<Remote>()
        .is_some_and(|remote| remote.has_connections())
}

/// Sends an event to the app's windows, the native UI, and every browser.
pub(crate) fn send<S: Serialize>(app: &AppCtx, event: &str, payload: S) {
    let Ok(payload) = serde_json::to_value(payload) else {
        return;
    };
    to_app(app, event, &payload, None);
    if has_browsers(app) {
        to_browsers(app, event, payload);
    }
}

/// Sends an event to the app's windows and the native UI, and `for_browsers` in its place to every browser, as for
/// a change carrying secrets. `for_browsers` is only made when a browser is connected.
pub(crate) fn send_redacted<S: Serialize>(
    app: &AppCtx,
    event: &str,
    payload: S,
    for_browsers: impl FnOnce() -> Option<Value>,
) {
    send_redacted_from(app, event, payload, for_browsers, None);
}

/// As `send_redacted`, leaving out the window labeled `except`, which sent the change and has it already: sending a
/// large change back, such as a page draft, only to be parsed and dropped, slowed typing.
pub(crate) fn send_redacted_except<S: Serialize>(
    app: &AppCtx,
    event: &str,
    payload: S,
    for_browsers: impl FnOnce() -> Option<Value>,
    except: &str,
) {
    send_redacted_from(app, event, payload, for_browsers, Some(except));
}

fn send_redacted_from<S: Serialize>(
    app: &AppCtx,
    event: &str,
    payload: S,
    for_browsers: impl FnOnce() -> Option<Value>,
    except: Option<&str>,
) {
    if let Ok(payload) = serde_json::to_value(payload) {
        to_app(app, event, &payload, except);
    }
    if has_browsers(app)
        && let Some(payload) = for_browsers()
    {
        to_browsers(app, event, payload);
    }
}

fn to_app(app: &AppCtx, event: &str, payload: &Value, except: Option<&str>) {
    app.host().emit(event, payload, except);
    // Called outside the lock, so a listener may add or remove listeners.
    for listener in listeners(app, false) {
        listener(event, payload);
    }
}

/// The listeners of the app's own screens, or of remote browsers' (`for_browsers`).
fn listeners(app: &AppCtx, for_browsers: bool) -> Vec<Listener> {
    app.try_state::<Listeners>()
        .and_then(|listeners| {
            listeners.list.lock().ok().map(|list| {
                list.iter()
                    .filter(|(_, browser, _)| *browser == for_browsers)
                    .map(|(_, _, listener)| listener.clone())
                    .collect()
            })
        })
        .unwrap_or_default()
}

fn to_browsers(app: &AppCtx, event: &str, payload: Value) {
    if !BROWSER_EVENTS.contains(&event) {
        return;
    }
    if let Some(remote) = app.try_state::<Remote>() {
        remote.send_event(event, &payload);
    }
    for listener in listeners(app, true) {
        listener(event, &payload);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_event_reaches_the_windows_and_every_native_listener_until_it_stops_listening() {
        let dir = tempfile::tempdir().unwrap();
        let (app, host) = crate::app::tests::test_app(dir.path());
        let heard = Arc::new(Mutex::new(Vec::new()));
        let first = {
            let heard = heard.clone();
            listen(&app, move |event, payload| {
                heard.lock().unwrap().push(format!("1 {event} {payload}"))
            })
        };
        {
            let heard = heard.clone();
            listen(&app, move |event, payload| {
                heard.lock().unwrap().push(format!("2 {event} {payload}"))
            });
        }
        send(&app, "run-changed", json!({ "id": "a" }));
        unlisten(&app, first);
        send_redacted_except(
            &app,
            "data-changed",
            json!(5),
            || Some(json!(0)),
            "taskproxy",
        );
        assert_eq!(
            *heard.lock().unwrap(),
            vec![
                r#"1 run-changed {"id":"a"}"#,
                r#"2 run-changed {"id":"a"}"#,
                "2 data-changed 5",
            ]
        );
        assert_eq!(
            *host.events.lock().unwrap(),
            vec![
                (String::from("run-changed"), json!({ "id": "a" }), None),
                (
                    String::from("data-changed"),
                    json!(5),
                    Some(String::from("taskproxy"))
                ),
            ]
        );
    }

    #[test]
    fn a_browsers_screen_hears_only_what_a_browser_is_sent_and_secrets_hidden() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        // A browser connected, so events go to browsers
        let (_id, _receiver) = app.state::<Remote>().open(crate::remote::dispatch::Caller { key: "browser".into(), name: "Firefox".into(), level: crate::remote::browsers::Level::View });
        let heard = Arc::new(Mutex::new(Vec::new()));
        let (desktop, browser) = (app.clone(), app.for_browser("browser"));
        for (app, who) in [(&desktop, "desktop"), (&browser, "browser")] {
            let heard = heard.clone();
            listen(app, move |event, payload| heard.lock().unwrap().push(format!("{who} {event} {payload}")));
        }
        send_redacted(&app, "data-changed", json!({ "token": "real" }), || Some(json!({ "token": "hidden" })));
        send(&app, "not-for-browsers", json!(1));
        let heard = heard.lock().unwrap().clone();
        assert_eq!(heard, vec![r#"desktop data-changed {"token":"real"}"#, r#"browser data-changed {"token":"hidden"}"#, "desktop not-for-browsers 1"]);
    }

    #[test]
    fn a_listener_can_stop_listening_while_it_hears_an_event() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let count = Arc::new(AtomicU64::new(0));
        let id = Arc::new(AtomicU64::new(u64::MAX));
        {
            let (app2, count, id) = (app.clone(), count.clone(), id.clone());
            id.clone().store(
                listen(&app, move |_, _| {
                    count.fetch_add(1, Ordering::Relaxed);
                    unlisten(&app2, id.load(Ordering::Relaxed));
                }),
                Ordering::Relaxed,
            );
        }
        send(&app, "one", 1);
        send(&app, "two", 2);
        assert_eq!(count.load(Ordering::Relaxed), 1);
    }
}
