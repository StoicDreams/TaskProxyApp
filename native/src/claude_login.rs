//! The warning that Claude Code's sign-in is about to end, or has: an alert once a day, with Sign In beside it
//! (`widgets::alert`), from a week before. It's checked each hour while the app runs, and often for a while after
//! signing in was started, so the warning goes once it's done.

use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::shell_view::CLAUDE_SIGNED_OUT;

/// How the warning that the sign-in is about to end starts.
pub const ENDS: &str = "Claude Code's sign-in ends";
/// How long before it ends it's warned of.
const AHEAD_DAYS: i64 = 7;
/// Where the day it was last warned of is kept, in the app's data.
const WARNED: &str = "app-claude-sign-in-warned";

/// After the app starts, so the check adds nothing to starting.
const FIRST: Duration = Duration::from_secs(20);
const EVERY: Duration = Duration::from_secs(60 * 60);
/// How often, and for how long, once signing in was started.
const SOON: Duration = Duration::from_secs(20);
const SOON_FOR: Duration = Duration::from_secs(10 * 60);

/// What an answer changes in the alerts.
pub enum Change {
    /// The warning, in place of any before it.
    Warn(String, &'static str),
    /// It's signed in with time left: no warning stays.
    Clear,
}

pub struct ClaudeLogin {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Option<Result<Value, String>>>>,
    asking: bool,
    next: Option<Instant>,
    soon_until: Option<Instant>,
}

/// Whether an alert is one of these warnings.
pub fn is_warning(text: &str) -> bool {
    text.starts_with(ENDS) || text.starts_with(CLAUDE_SIGNED_OUT)
}

/// The warning `said` (`ai_claude_login`) calls for at `now`, in milliseconds.
fn warning(said: &Value, now: i64) -> Option<(String, &'static str)> {
    let signed_in = said["signedIn"].as_bool()?;
    let left = said["ends"].as_i64().map(|ends| (ends, ends - now));
    if !signed_in || left.is_some_and(|(_, left)| left <= 0) {
        return Some((format!("{CLAUDE_SIGNED_OUT}, or its sign-in has ended. Sign in to write and chat with it."), "danger"));
    }
    let (ends, left) = left?;
    const DAY: i64 = 24 * 60 * 60 * 1000;
    if left > AHEAD_DAYS * DAY {
        return None;
    }
    let when = match left / DAY {
        0 => String::from("in less than a day"),
        1 => String::from("in 1 day"),
        days => format!("in {days} days"),
    };
    let at = chrono::DateTime::from_timestamp_millis(ends).map(|at| crate::clock::local(&at).format(", on %Y-%m-%d at %H:%M").to_string()).unwrap_or_default();
    Some((format!("{ENDS} {when}{at}. Sign in again before then, so writing and chatting with it don't stop."), "warning"))
}

impl ClaudeLogin {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self { app, wake, inbox: Arc::default(), asking: false, next: None, soon_until: None }
    }

    /// Signing in was started: it's checked often for a while.
    pub fn signing_in(&mut self) {
        let now = Instant::now();
        (self.next, self.soon_until) = (Some(now + SOON), Some(now + SOON_FOR));
    }

    /// Checks at the next `watch`.
    #[cfg(test)]
    pub fn check_now(&mut self) {
        self.next = Some(Instant::now());
    }

    /// Every frame, wherever the window is: an answer taken, and the check made when it's due.
    pub fn watch(&mut self) -> Option<Change> {
        let now = Instant::now();
        let answer = self.inbox.lock().ok().and_then(|mut slot| slot.take());
        if answer.is_some() {
            self.asking = false;
        }
        if !self.asking && now >= *self.next.get_or_insert(now + FIRST) {
            self.asking = true;
            self.next = Some(now + if self.soon_until.is_some_and(|until| now < until) { SOON } else { EVERY });
            self.ask();
        }
        // (One that couldn't be asked says nothing: what needs it says why when it's used)
        let said = answer?.ok().filter(|said| !said.is_null())?;
        let time = crate::clock::now();
        let Some((text, variant)) = warning(&said, time.timestamp_millis()) else {
            self.soon_until = None;
            return Some(Change::Clear);
        };
        let today = json!(time.format("%Y-%m-%d").to_string());
        if taskproxy::shell_view::app_value(&self.app, WARNED) == today {
            return None;
        }
        self.keep(today);
        Some(Change::Warn(text, variant))
    }

    fn ask(&self) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let said = match taskproxy::commands::Args::new(json!({})) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "ai_claude_login", args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut slot) = inbox.lock() {
                *slot = Some(said);
            }
            wake();
        });
    }

    fn keep(&self, today: Value) {
        let app = self.app.clone();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            if let Ok(args) = taskproxy::commands::Args::new(json!({ "patch": { "set": { WARNED: today } }, "screen": "native-shell" })) {
                let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await;
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: i64 = 24 * 60 * 60 * 1000;
    const NOW: i64 = 1_798_761_600_000;

    #[test]
    fn a_sign_in_is_warned_of_from_a_week_before_it_ends() {
        let said = |ends: Option<i64>| json!({ "signedIn": true, "ends": ends });
        assert!(warning(&said(Some(NOW + 8 * DAY)), NOW).is_none());
        assert!(warning(&said(None), NOW).is_none(), "an API key's doesn't end");
        assert!(warning(&Value::Null, NOW).is_none());
        let (text, variant) = warning(&said(Some(NOW + 3 * DAY + 60_000)), NOW).unwrap();
        assert!(text.starts_with("Claude Code's sign-in ends in 3 days, on 2027-01-04 at 00:01."), "{text}");
        assert_eq!(variant, "warning");
        assert!(warning(&said(Some(NOW + DAY)), NOW).unwrap().0.contains("in 1 day,"));
        assert!(warning(&said(Some(NOW + 60_000)), NOW).unwrap().0.contains("in less than a day"));
        for ended in [said(Some(NOW - 1)), json!({ "signedIn": false, "ends": null })] {
            let (text, variant) = warning(&ended, NOW).unwrap();
            assert!(is_warning(&text) && text.starts_with(CLAUDE_SIGNED_OUT) && variant == "danger");
        }
    }

    /// Warned of once a day, however often it's checked, and cleared once it's signed in again.
    #[tokio::test(flavor = "multi_thread")]
    async fn it_warns_once_a_day_and_clears_once_signed_in_again() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
        let mut login = ClaudeLogin::new(app.clone(), Arc::new(|| {}));
        let mut answer = |said: Value| {
            *login.inbox.lock().unwrap() = Some(Ok(said));
            login.watch()
        };
        assert!(matches!(answer(json!({ "signedIn": false, "ends": null })), Some(Change::Warn(..))));
        let until = Instant::now() + Duration::from_secs(60);
        while taskproxy::shell_view::app_value(&app, WARNED).is_null() {
            assert!(Instant::now() < until, "the day is kept");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(answer(json!({ "signedIn": false, "ends": null })).is_none());
        assert!(matches!(answer(json!({ "signedIn": true, "ends": i64::MAX })), Some(Change::Clear)));
    }
}
