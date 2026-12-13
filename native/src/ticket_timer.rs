//! Time on tickets: a timer on the ticket being worked on, started from the Git Controller's tickets, shown in the
//! header with the ticket's key and its time (clicked to pause or go on), and logged to the ticket through its plugin
//! when stopped (the plugin spec's `ticket_time`), after the time and a comment are checked. Kept in app data
//! (`app-ticket-timer`), so it carries on across a restart. Away from the computer (no input for `AWAY`, as the
//! system says), it pauses from when the input stopped, and on return asks whether to keep the time away. Stopped
//! time can also be kept for later (`ENTRIES_KEY`): the day's entries are reviewed and edited in one list, sent
//! together, and what was sent (`LOG_KEY`) shows as the week's time per ticket and day, copied as a table.
//!
//! A ticket chosen or timed in the Git Controller is linked to the branch checked out (`BRANCHES_KEY`); with
//! `FOLLOW_KEY` on, checking out a branch linked to another ticket moves the timer to it (`follow_branch`). Logged time
//! lowers the ticket's remaining estimate unless turned off (`LOWER_REMAINING_KEY`, sent as the plugin spec's
//! `lowerRemaining`). A plugin's page can start the timer on a ticket too (the plugin spec's `timer.start` host action).
//!
//! Every change to what's kept is made in its turn, after the saves sent before it have landed, from what they left
//! (`change`), and a save that fails is said in the header (`take_failed`).

use fabric_ui::Ui;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// Where the timer is kept.
pub const KEY: &str = "app-ticket-timer";
/// Where time kept for later waits to be sent: `[Entry]`.
pub const ENTRIES_KEY: &str = "app-ticket-entries";
/// Where time sent is remembered, for the week's table: `[Logged]`, the last `LOG_DAYS` days'.
pub const LOG_KEY: &str = "app-ticket-log";
const LOG_DAYS: i64 = 60;
/// Each branch's ticket, linked when one was chosen or timed for it: `{"<project>\u{1}<branch>": {plugin, key, title}}`.
pub const BRANCHES_KEY: &str = "app-ticket-branches";
/// Whether checking out a branch linked to another ticket moves the timer to it.
pub const FOLLOW_KEY: &str = "app-ticket-follow-branch";
/// How often a frame looks for the answer to time logged or sent, while it's awaited (seconds).
const ANSWER_EVERY: f64 = 0.2;
/// How often the branch checked out is looked at, while following it.
const BRANCH_EVERY: std::time::Duration = std::time::Duration::from_secs(2);
pub use taskproxy::shell_view::LOWER_REMAINING_KEY;

/// A project's folder and the branch checked out there, when there is one.
type Branch = Option<(String, String)>;

/// The open project's folder and the branch checked out there (`shell_view::checked_out_branch`), or a stand-in's.
pub type BranchNow = Arc<dyn Fn(&AppCtx) -> Option<(String, String)> + Send + Sync>;

/// The ticket `branch` of the project at `root` is linked to: `(plugin, key, title)`.
pub fn linked(app: &AppCtx, root: &str, branch: &str) -> Option<(String, String, String)> {
    let all = taskproxy::shell_view::app_value(app, BRANCHES_KEY);
    let t = all.get(format!("{root}\u{1}{branch}"))?;
    Some((t["plugin"].as_str()?.to_string(), t["key"].as_str()?.to_string(), t["title"].as_str().unwrap_or_default().to_string()))
}

/// Turns following the branch on or off.
pub fn set_follow(app: &AppCtx, on: bool) {
    keep_value(app, FOLLOW_KEY, json!(on));
}

/// Links the branch checked out in the open project (read off the window's thread) to a ticket.
pub fn link_branch(app: &AppCtx, plugin: &str, key: &str, title: &str) {
    let (app, link) = (app.clone(), json!({ "plugin": plugin, "key": key, "title": title }));
    crate::ui::spawn_command(app.turns(), false, async move {
        let read = app.clone();
        let Ok(Some((root, branch))) = taskproxy::app::spawn_blocking(move || taskproxy::shell_view::checked_out_branch(&read)).await else { return };
        change(&app, move |app| {
            let mut all = taskproxy::shell_view::app_value(app, BRANCHES_KEY);
            if !all.is_object() {
                all = json!({});
            }
            all[format!("{root}\u{1}{branch}")] = link;
            Some(json!({ "set": { BRANCHES_KEY: all } }))
        });
    });
}

/// Time on a ticket kept for later.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Entry {
    pub plugin: String,
    pub key: String,
    pub title: String,
    pub seconds: u64,
    /// When the work started, in milliseconds since 1970.
    pub started: u64,
    pub comment: String,
}

/// Time sent to a ticket: its key, how long, and the day it was worked (`2026-12-08`, local).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Logged {
    pub key: String,
    pub seconds: u64,
    pub day: String,
}

/// The day `ms` (since 1970) falls on here.
fn day_of(ms: u64) -> String {
    chrono::DateTime::from_timestamp_millis(ms as i64).map(|t| crate::clock::local(&t).format("%Y-%m-%d").to_string()).unwrap_or_default()
}

/// The week (Monday to Sunday) holding `today`, as each day's `2026-12-08` and short name.
pub fn week_of(today: chrono::NaiveDate) -> Vec<(String, String)> {
    use chrono::Datelike;
    let monday = today - chrono::Duration::days(today.weekday().num_days_from_monday() as i64);
    (0..7).map(|d| monday + chrono::Duration::days(d)).map(|d| (d.format("%Y-%m-%d").to_string(), d.format("%a").to_string())).collect()
}

/// The week's time per ticket and day, as hours (`1.5`), tab-separated with a header row and a total column: a table
/// to paste into a timesheet.
pub fn week_table(log: &[Logged], week: &[(String, String)]) -> String {
    let mut keys: Vec<&str> = log.iter().filter(|l| week.iter().any(|(d, _)| *d == l.day)).map(|l| l.key.as_str()).collect();
    keys.sort();
    keys.dedup();
    let hours = |seconds: u64| if seconds == 0 { String::new() } else { format!("{}", (seconds as f64 / 3600.0 * 100.0).round() / 100.0) };
    let mut out = format!("Ticket\t{}\tTotal", week.iter().map(|(_, name)| name.as_str()).collect::<Vec<_>>().join("\t"));
    for key in keys {
        let per_day: Vec<u64> = week.iter().map(|(day, _)| log.iter().filter(|l| l.key == key && l.day == *day).map(|l| l.seconds).sum()).collect();
        out.push_str(&format!("\n{key}\t{}\t{}", per_day.iter().map(|s| hours(*s)).collect::<Vec<_>>().join("\t"), hours(per_day.iter().sum())));
    }
    out
}

/// The list kept at `key` in app data.
fn kept_list<T: serde::de::DeserializeOwned>(app: &AppCtx, key: &str) -> Vec<T> {
    serde_json::from_value(taskproxy::shell_view::app_value(app, key)).unwrap_or_default()
}

/// Saves of the timer's data that failed, until its header says them: saves are started from places that can't show
/// them (the Git Controller's tickets, a plugin's page).
static FAILED: crate::layout::AppFailures = crate::layout::AppFailures::new();

fn failed(app: &AppCtx, err: String) {
    FAILED.push(app, err);
}

/// Why `app`'s saves of the timer's data failed since last asked.
fn take_failed(app: &AppCtx) -> Vec<String> {
    FAILED.take(app)
}

/// Changes the timer's data in app data in its turn, once every save sent before it has landed, from what those
/// saves left: `patch_of` reads it then and gives the patch (`set`, `remove`), or None for no change. Never from
/// what was read before, which may lack a save still on its way (2026-12-09: each change read the entries or the
/// log, added or took away one and saved the whole list, so a change made before the last save landed undid it: an
/// entry's edits, saved as it was sent, were lost when another entry's answer came first). A save that fails is said
/// in the header.
fn change(app: &AppCtx, patch_of: impl FnOnce(&AppCtx) -> Option<Value> + Send + 'static) {
    let app = app.clone();
    taskproxy::app::spawn_ordered(app.turns(), async move {
        let Some(patch) = patch_of(&app) else { return };
        let saved = match Args::new(json!({ "patch": patch, "screen": "native-timer" })) {
            Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await.map(|_| ()),
            Err(err) => Err(err),
        };
        if let Err(err) = saved {
            failed(&app, err);
        }
    });
}

/// Keeps `value` at `key` in app data.
fn keep_value(app: &AppCtx, key: &str, value: Value) {
    let key = key.to_string();
    change(app, move |_| Some(json!({ "set": { key: value } })));
}

/// Whether `a` and `b` are the same entry, however edited.
fn same(a: &Entry, b: &Entry) -> bool {
    a.plugin == b.plugin && a.key == b.key && a.started == b.started
}

/// The time waiting to be sent.
pub fn entries(app: &AppCtx) -> Vec<Entry> {
    kept_list(app, ENTRIES_KEY)
}

/// Remembers time sent, for the week's table, letting go of what's older than `LOG_DAYS`.
fn remember(app: &AppCtx, sent: Vec<Logged>) {
    if sent.is_empty() {
        return;
    }
    let oldest = (crate::clock::now().date_naive() - chrono::Duration::days(LOG_DAYS)).format("%Y-%m-%d").to_string();
    change(app, move |app| {
        let mut log: Vec<Logged> = kept_list(app, LOG_KEY);
        log.extend(sent);
        log.retain(|l| l.day >= oldest);
        Some(json!({ "set": { LOG_KEY: log } }))
    });
}

/// A ticket's timer: whose, when work on it started, the time before the stretch going now, and when that began
/// (None while paused). Times in milliseconds since 1970.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Timer {
    pub plugin: String,
    pub key: String,
    pub title: String,
    pub started: u64,
    pub spent: u64,
    pub running_since: Option<u64>,
    /// Paused for being away, since then: asked about on return.
    pub away_from: Option<u64>,
}

impl Timer {
    /// Its time by `now`.
    pub fn elapsed(&self, now: u64) -> u64 {
        self.spent + self.running_since.map_or(0, |since| now.saturating_sub(since))
    }

    /// Paused for being away since `at` (when input stopped), if it was running.
    pub fn went_away(&self, at: u64) -> Timer {
        let mut t = self.clone();
        if let Some(since) = t.running_since.take() {
            t.spent += at.saturating_sub(since);
            t.away_from = Some(at.max(since));
        }
        t
    }

    /// Back at `now` from being away: going on, with the time away kept or left out.
    pub fn back(&self, now: u64, keep: bool) -> Timer {
        let mut t = self.clone();
        if let Some(from) = t.away_from.take() {
            if keep {
                t.spent += now.saturating_sub(from);
            }
            t.running_since = Some(now);
        }
        t
    }

    /// Paused, or going on, at `now`.
    pub fn toggled(&self, now: u64) -> Timer {
        let mut t = self.clone();
        match t.running_since.take() {
            Some(since) => t.spent += now.saturating_sub(since),
            None => t.running_since = Some(now),
        }
        t
    }
}

/// The most minutes one entry logs: a month's.
pub const MOST_MINUTES: u64 = 31 * 24 * 60;

/// Minutes typed, when they're a whole number from 1 to `MOST_MINUTES` (more was multiplied into seconds past what a
/// number holds, and panicked).
pub fn minutes_of(typed: &str) -> Option<u64> {
    typed.trim().parse::<u64>().ok().filter(|m| (1..=MOST_MINUTES).contains(m))
}

/// What the minutes' hint says when they aren't ones `minutes_of` takes.
const MINUTES_HINT: &str = "The minutes are a whole number from 1 to 44640 (a month).";

/// Whether `a` and `b` are the same timer (the same ticket's, started at the same time), however paused or timed.
fn same_timer(a: &Timer, b: &Timer) -> bool {
    a.plugin == b.plugin && a.key == b.key && a.started == b.started
}

/// The patch keeping the time of the timer stopped (`stopped`) with the entries (`list`, as kept then) as `entry`,
/// and taking the timer away only while it's still that one (`now`): one started on another ticket meanwhile stays
/// (it was taken away with the one kept, and its time lost).
fn kept_for_later(mut list: Vec<Entry>, entry: Entry, now: Option<&Timer>, stopped: &Timer) -> Value {
    list.push(entry);
    let mut patch = json!({ "set": { ENTRIES_KEY: list } });
    if now.is_some_and(|t| same_timer(t, stopped)) {
        patch["remove"] = json!([KEY]);
    }
    patch
}

/// How long without input counts as away.
pub const AWAY: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// A time as the header shows it: `0:25:09`.
pub fn clock_text(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

/// Now, in milliseconds since 1970.
fn now_ms() -> u64 {
    crate::clock::now().timestamp_millis().max(0) as u64
}

/// The timer kept, if one is going or paused.
pub fn kept(app: &AppCtx) -> Option<Timer> {
    let value = taskproxy::shell_view::app_value(app, KEY);
    serde_json::from_value::<Timer>(value).ok().filter(|t| !t.key.is_empty())
}

/// The patch keeping `timer` (None: none).
fn timer_patch(timer: Option<&Timer>) -> Value {
    match timer {
        Some(t) => json!({ "set": { KEY: t } }),
        None => json!({ "remove": [KEY] }),
    }
}

/// Keeps the timer (None: none), as a test starts with it.
#[cfg(test)]
fn keep(app: &AppCtx, timer: Option<&Timer>) {
    let patch = timer_patch(timer);
    change(app, move |_| Some(patch));
}

/// Changes the timer kept, in its turn (`change`): `to` gets it as kept then and gives it changed, or None to leave it.
fn change_timer(app: &AppCtx, to: impl FnOnce(Timer) -> Option<Timer> + Send + 'static) {
    change(app, move |app| kept(app).and_then(to).map(|t| timer_patch(Some(&t))));
}

/// Starts a timer on a ticket. One already going on another ticket isn't lost: its time (a minute or more) is kept
/// with the day's entries, to review and send.
pub fn start(app: &AppCtx, plugin: &str, key: &str, title: &str) {
    let now = now_ms();
    let (plugin, key, title) = (plugin.to_string(), key.to_string(), title.to_string());
    change(app, move |app| {
        let old = kept(app);
        if let Some(old) = old.as_ref().filter(|old| old.key == key && old.plugin == plugin) {
            // (The same ticket: going on, not started again)
            return old.running_since.is_none().then(|| timer_patch(Some(&old.toggled(now))));
        }
        let mut set = json!({ KEY: Timer { plugin, key, title, started: now, spent: 0, running_since: Some(now), away_from: None } });
        if let Some(old) = old
            && old.elapsed(now) / 1000 >= 60
        {
            let seconds = old.elapsed(now) / 1000;
            let mut list = entries(app);
            list.push(Entry { plugin: old.plugin, key: old.key, title: old.title, seconds: seconds / 60 * 60, started: old.started, comment: String::new() });
            set[ENTRIES_KEY] = json!(list);
        }
        Some(json!({ "set": set }))
    });
}

/// Whether logging lowers the ticket's remaining estimate: a switch kept in app data (on until turned off).
fn lower_remaining_ui(ui: &mut Ui, app: &AppCtx) {
    let mut lower = taskproxy::shell_view::app_value(app, LOWER_REMAINING_KEY) != false;
    if ui.checkbox(&mut lower, "Lower the remaining estimate").changed() {
        keep_value(app, LOWER_REMAINING_KEY, json!(lower));
    }
}

/// What sending the day's entries said, each sent (as remembered) or why not.
type SentEntries = Arc<Mutex<Option<Vec<Result<Logged, String>>>>>;

/// How long the computer has been idle, where known.
pub type IdleTime = Arc<dyn Fn() -> Option<std::time::Duration> + Send + Sync>;

/// The header's timer, and logging its time when stopped.
pub struct TimerView {
    /// Stopping: the minutes and comment to log, and the timer stopped (its dialog is that timer's alone).
    pub stopping: Option<(String, String)>,
    stopped: Option<Timer>,
    answer: Arc<Mutex<Option<Result<Value, String>>>>,
    pub logging: bool,
    /// What logging said, for the shell's alerts.
    pub said: Option<(String, String)>,
    /// The computer's idle time (the system's, as the screen saver's watcher reads it).
    pub idle: IdleTime,
    /// The day's entries, being reviewed (as edited: minutes and comment typed), and what sending them said.
    pub reviewing: Option<Vec<(Entry, String, String)>>,
    sent: SentEntries,
    pub sending: bool,
    /// The entries being sent, in order, for their answers.
    sending_list: Vec<Entry>,
    /// The last logged with Log Time, waiting for its answer: what's remembered once it's sent, and its timer.
    logging_one: Option<(Logged, Timer)>,
    /// Reads the branch checked out (the open project's, through git; a test's stand-in).
    pub branch: BranchNow,
    /// The branch last seen, when it was last asked for, and its answer once read.
    branch_seen: Option<(String, String)>,
    /// (On the frames' own clock, `input().time`, which tests move on)
    branch_asked: Option<f64>,
    branch_read: Arc<Mutex<Option<Branch>>>,
    /// What logging or sending said while its dialog stays open, shown in it.
    pub dialog_note: Option<(String, String)>,
    /// Discard was clicked in the Log Time dialog: asked before the time goes.
    pub confirm_discard: bool,
    /// The entries removed from the day's entries being reviewed, taken out of those kept when the edits are saved.
    review_removed: Vec<Entry>,
}

impl Default for TimerView {
    fn default() -> Self {
        TimerView { stopping: None, stopped: None, answer: Arc::default(), logging: false, said: None, idle: Arc::new(crate::screen_saver::system_idle), reviewing: None, sent: Arc::default(), sending: false, sending_list: Vec::new(), logging_one: None, branch: Arc::new(taskproxy::shell_view::checked_out_branch), branch_seen: None, branch_asked: None, branch_read: Arc::default(), dialog_note: None, confirm_discard: false, review_removed: Vec::new() }
    }
}

impl TimerView {
    /// The ticket's key and time, clicked to pause or go on, and Stop; nothing without a timer.
    pub fn header_ui(&mut self, ui: &mut Ui, app: &AppCtx) {
        self.await_answers(ui);
        // (Said in a dialog while one is open, else in the alerts)
        for err in take_failed(app) {
            let said = (format!("The ticket's time couldn't be saved: {err}"), String::from("danger"));
            if self.stopping.is_some() || self.reviewing.is_some() {
                self.dialog_note = Some(said);
            } else {
                self.said = Some(said);
            }
        }
        if let Some(answer) = self.answer.lock().ok().and_then(|mut a| a.take()) {
            self.logging = false;
            match answer {
                Ok(_) => {
                    // (The timer logged goes; one started meanwhile, on another ticket or again on this one, stays)
                    let logged = self.logging_one.take();
                    let key = logged.as_ref().map(|(l, _)| l.key.clone()).unwrap_or_default();
                    self.said = Some((format!("Time logged to {key}."), String::from("success")));
                    self.stopping = None;
                    self.stopped = None;
                    if let Some((logged, timer)) = logged {
                        change(app, move |app| kept(app).is_some_and(|t| same_timer(&t, &timer)).then(|| timer_patch(None)));
                        remember(app, vec![logged]);
                    }
                }
                // (Said in its dialog, still open; in the alerts once it's gone)
                Err(err) if self.stopping.is_some() => self.dialog_note = Some((format!("The time couldn't be logged: {err}"), String::from("danger"))),
                Err(err) => self.said = Some((format!("The time couldn't be logged: {err}"), String::from("danger"))),
            }
        }
        self.entries_ui(ui, app);
        self.follow_branch(ui, app);
        self.drop_stale_stop(kept(app).as_ref());
        let Some(mut timer) = kept(app) else { return };
        let now = now_ms();
        // Away: paused from when input stopped; back: asked about the time away
        let idle = (self.idle)();
        if timer.running_since.is_some() && idle.is_some_and(|i| i >= AWAY) {
            let idle_ms = idle.map_or(0, |i| i.as_millis() as u64);
            let at = now.saturating_sub(idle_ms);
            timer = timer.went_away(at);
            change_timer(app, move |t| t.running_since.is_some().then(|| t.went_away(at)));
        }
        if let Some(from) = timer.away_from
            && idle.is_none_or(|i| i < AWAY)
        {
            let minutes = now.saturating_sub(from) / 60_000;
            let mut open = true;
            let question = format!("{} was paused while you were away, for {minutes} minutes. Count that time on it?", timer.key);
            let back = match ui.confirm_dialog(&mut open, "Welcome Back", &question, "Count It", "Leave It Out") {
                Some(count) => Some(count),
                None if !open => Some(false),
                None => None,
            };
            if let Some(count) = back {
                timer = timer.back(now, count);
                change_timer(app, move |t| t.away_from.is_some().then(|| t.back(now, count)));
            }
        }
        let running = timer.running_since.is_some();
        // (A long key cut to fit the header, whole in the tooltip)
        let key: String = if timer.key.chars().count() > 10 { format!("{}…", timer.key.chars().take(9).collect::<String>()) } else { timer.key.clone() };
        let label = format!("{key} {}{}", clock_text(timer.elapsed(now)), if running { "" } else if timer.away_from.is_some() { " (away)" } else { " (paused)" });
        let r = crate::widgets::button(ui, &label, if running { "success" } else { "secondary" });
        ui.tooltip(&r, &format!("{} {}: {}", timer.key, timer.title, if running { "click to pause" } else { "click to go on" }));
        if r.clicked() {
            change_timer(app, move |t| Some(t.toggled(now)));
        }
        if crate::icons::button(ui, "stop", 30.0, "Stop the ticket's timer").clicked() {
            let minutes = (timer.elapsed(now) / 60_000).max(1);
            self.stopping = Some((minutes.to_string(), String::new()));
            self.stopped = Some(timer.clone());
        }
        if running {
            ui.ctx().request_repaint_after(1.0);
        }
        self.stop_ui(ui, app, &timer);
    }

    /// Closes the Log Time dialog once the timer kept (`now`) is no longer the one stopped: started on another ticket
    /// meanwhile (the branch checked out, a plugin's page), or gone. Its minutes were the old timer's, and Log Time
    /// logged them to the new one's ticket (2026-12-10). Said in the alerts.
    fn drop_stale_stop(&mut self, now: Option<&Timer>) {
        if self.stopping.is_none() || self.logging {
            return;
        }
        let Some(stopped) = self.stopped.as_ref() else { return };
        if now.is_some_and(|t| same_timer(t, stopped)) {
            return;
        }
        self.said = Some((format!("{}'s timer changed while it was being stopped: nothing was logged from that dialog.", stopped.key), String::from("info")));
        self.stopping = None;
        self.stopped = None;
        self.confirm_discard = false;
        self.dialog_note = None;
    }

    /// Frames asked for while logging or sending waits for its answer, which comes off the window's thread with
    /// nothing to wake it: without them, "Sent" and "Time logged" waited for the next input (no timer runs then to
    /// ask for frames).
    fn await_answers(&self, ui: &mut Ui) {
        if self.logging || self.sending {
            ui.ctx().request_repaint_after(ANSWER_EVERY);
        }
    }

    /// With `FOLLOW_KEY` on, looks at the branch checked out every `BRANCH_EVERY` (off the window's thread), and when it
    /// changed to one linked to another ticket, moves the timer there (the time so far kept with the day's entries).
    fn follow_branch(&mut self, ui: &mut Ui, app: &AppCtx) {
        if taskproxy::shell_view::app_value(app, FOLLOW_KEY) != true {
            self.branch_seen = None;
            return;
        }
        if let Some(now) = self.branch_read.lock().ok().and_then(|mut r| r.take()) {
            let changed = self.branch_seen.is_some() && now != self.branch_seen;
            if changed
                && let Some((root, branch)) = &now
                && let Some((plugin, key, title)) = linked(app, root, branch)
                && kept(app).is_none_or(|t| t.key != key || t.plugin != plugin)
            {
                start(app, &plugin, &key, &title);
                self.said = Some((format!("The timer moved to {key} with the branch {branch}."), String::from("info")));
            }
            self.branch_seen = now;
        }
        let time = ui.ctx().input().time;
        if self.branch_asked.is_none_or(|at| time - at >= BRANCH_EVERY.as_secs_f64()) {
            self.branch_asked = Some(time);
            let (app, read, answer) = (app.clone(), self.branch.clone(), self.branch_read.clone());
            crate::ui::spawn_command(app.turns(), false, async move {
                let got = taskproxy::app::spawn_blocking(move || read(&app)).await.unwrap_or(None);
                if let Ok(mut answer) = answer.lock() {
                    *answer = Some(got);
                }
            });
        }
        ui.ctx().request_repaint_after(BRANCH_EVERY.as_secs_f64());
    }

    /// Stopping: the minutes (as timed) and a comment, then Log Time, Discard, or going back.
    fn stop_ui(&mut self, ui: &mut Ui, app: &AppCtx, timer: &Timer) {
        let Some((mut minutes, mut comment)) = self.stopping.clone() else { return };
        if self.confirm_discard {
            let mut open = true;
            let question = format!("Discard the time timed on {}? Nothing is logged or kept for later.", timer.key);
            if let Some(yes) = ui.confirm_dialog(&mut open, "Discard Time", &question, "Discard", "Cancel") {
                if yes {
                    self.stopping = None;
                    self.stopped = None;
                    self.dialog_note = None;
                    // (That timer alone: one started on another ticket meanwhile stays)
                    let stopped = timer.clone();
                    change(app, move |app| kept(app).is_some_and(|t| same_timer(&t, &stopped)).then(|| timer_patch(None)));
                }
                self.confirm_discard = false;
            } else if !open {
                self.confirm_discard = false;
            }
            return;
        }
        let mut open = true;
        let mut action = None;
        let typed = minutes_of(&minutes);
        let valid = typed.is_some();
        let log = crate::widgets::Action::icon("Log Time", "check", "success").enabled(valid && !self.logging);
        let later = crate::widgets::Action::icon("Keep for Later", "clock", "secondary").enabled(valid);
        let title = format!("Log Time to {}", timer.key);
        let note = self.dialog_note.clone();
        let answer = crate::layout::DialogForm::new(&title, &[later, log])
            .width(560.0)
            .cancel("Keep Timing")
            .danger(Some(crate::widgets::Action::icon("Discard", "trash", "danger")))
            .hint((!valid).then_some(MINUTES_HINT))
            .alert(note.as_ref().map(|(t, v)| (t.as_str(), v.as_str())))
            .show(ui, &mut open, |ui| {
                ui.wrapped_label(&timer.title);
                crate::widgets::text_field(ui, "Minutes", &mut minutes, "Minutes", false);
                ui.add_space(crate::layout::ROW_GAP);
                ui.label("What was done (optional)");
                ui.text_edit_multiline(&mut comment, "What was done", 3);
                lower_remaining_ui(ui, app);
            });
        if answer.alert_closed {
            self.dialog_note = None;
        }
        if answer.cancelled {
            action = Some(0);
        }
        if answer.danger {
            self.confirm_discard = true;
        }
        match answer.pressed {
            Some(0) => action = Some(3),
            Some(1) => action = Some(2),
            _ => {}
        }
        self.stopping = Some((minutes.clone(), comment.clone()));
        if action == Some(0) || !open {
            self.dialog_note = None;
        }
        match action {
            _ if !open => self.stopping = None,
            Some(0) => self.stopping = None,
            Some(3) if valid => {
                // Kept with the day's entries, to review and send together
                let seconds = typed.unwrap_or(1) * 60;
                let entry = Entry { plugin: timer.plugin.clone(), key: timer.key.clone(), title: timer.title.clone(), seconds, started: timer.started, comment: comment.trim().to_string() };
                let stopped = timer.clone();
                change(app, move |app| Some(kept_for_later(entries(app), entry, kept(app).as_ref(), &stopped)));
                self.stopping = None;
                self.stopped = None;
                self.said = Some((format!("{}'s time is kept with the day's entries.", timer.key), String::from("info")));
            }
            Some(2) if valid && !self.logging => {
                self.logging = true;
                self.dialog_note = None;
                let seconds = typed.unwrap_or(1) * 60;
                self.logging_one = Some((Logged { key: timer.key.clone(), seconds, day: day_of(timer.started) }, timer.clone()));
                let args = json!({ "plugin": timer.plugin, "key": timer.key, "seconds": seconds, "started": timer.started, "comment": comment.trim() });
                self.await_answers(ui);
                let (app, answer) = (app.clone(), self.answer.clone());
                crate::ui::spawn_command(app.turns(), false, async move {
                    let got = match Args::new(args) {
                        Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "ticket_log_time", args).await,
                        Err(err) => Err(err),
                    };
                    if let Ok(mut answer) = answer.lock() {
                        *answer = Some(got);
                    }
                });
            }
            _ => {}
        }
    }
}

impl TimerView {
    /// The day's entries: a button saying how many wait, and their list to edit, send together, or remove; and the
    /// week's time per ticket and day.
    fn entries_ui(&mut self, ui: &mut Ui, app: &AppCtx) {
        if let Some(results) = self.sent.lock().ok().and_then(|mut s| s.take()) {
            self.sending = false;
            let sent: Vec<Logged> = results.iter().filter_map(|r| r.as_ref().ok().cloned()).collect();
            let failed: Vec<String> = results.iter().filter_map(|r| r.as_ref().err().cloned()).collect();
            let count = sent.len();
            remember(app, sent);
            // (What was sent leaves the list; what failed stays, to try again)
            // (Each answer is its own entry's, as sent: those sent leave the list, whatever was edited since)
            let sent_entries: Vec<Entry> = std::mem::take(&mut self.sending_list).into_iter().zip(&results).filter(|(_, r)| r.is_ok()).map(|(e, _)| e).collect();
            // (Those left being reviewed keep what's typed in them)
            if let Some(reviewing) = self.reviewing.as_mut() {
                reviewing.retain(|(e, _, _)| !sent_entries.iter().any(|s| same(s, e)));
            }
            if !sent_entries.is_empty() {
                // (By which entry it is, not what it holds: those kept may hold it unedited. 2026-12-09: a quick
                // answer left the entry, unedited, in the list after it was sent)
                change(app, move |app| {
                    let mut left = entries(app);
                    left.retain(|l| !sent_entries.iter().any(|e| same(e, l)));
                    Some(json!({ "set": { ENTRIES_KEY: left } }))
                });
            }
            let said = if failed.is_empty() {
                (format!("Sent {count} entries."), String::from("success"))
            } else {
                (format!("Sent {count} entries; {} couldn't be: {}", failed.len(), failed.join("; ")), String::from("danger"))
            };
            // (Said in its dialog while it's open, else in the alerts)
            if self.reviewing.is_some() {
                self.dialog_note = Some(said);
            } else {
                self.said = Some(said);
            }
        }
        let waiting = entries(app);
        // (Shown while no timer goes: the header's room holds one or the other)
        if !waiting.is_empty() && kept(app).is_none() && crate::widgets::button(ui, &format!("Entries ({})", waiting.len()), "info").clicked() {
            self.reviewing = Some(waiting.iter().map(|e| (e.clone(), (e.seconds / 60).to_string(), e.comment.clone())).collect());
            self.review_removed.clear();
        }
        let Some(mut reviewing) = self.reviewing.take() else { return };
        let mut open = true;
        let log: Vec<Logged> = kept_list(app, LOG_KEY);
        let week = week_of(crate::clock::now().date_naive());
        let valid = !reviewing.is_empty() && reviewing.iter().all(|(_, m, _)| minutes_of(m).is_some());
        let label = format!("Send {} Entries", reviewing.len());
        let note = self.dialog_note.clone();
        let review_removed = &mut self.review_removed;
        let hint = if reviewing.is_empty() {
            Some("No entries are left to send.")
        } else if !valid {
            Some("Each entry's minutes are a whole number from 1 to 44640 (a month).")
        } else {
            None
        };
        let answer = crate::layout::DialogForm::new("The Day's Entries", &[crate::widgets::Action::icon(&label, "upload", "success").enabled(valid && !self.sending)])
            .width(640.0)
            .cancel("Close")
            .hint(hint)
            .alert(note.as_ref().map(|(t, v)| (t.as_str(), v.as_str())))
            .show(ui, &mut open, |ui| {
                lower_remaining_ui(ui, app);
                let mut removed = None;
                for (i, (entry, minutes, comment)) in reviewing.iter_mut().enumerate() {
                    ui.push_id(("entry", i), |ui| {
                        ui.add_space(crate::layout::ROW_GAP);
                        let remove = format!("Remove {}", entry.key);
                        let (_, pressed) = crate::widgets::action_row(
                            ui,
                            |ui| {
                                crate::widgets::row_strong(ui, &entry.key);
                                crate::widgets::row_label(ui, &format!("{} · {}", entry.title, day_of(entry.started)));
                            },
                            &[crate::widgets::Action::icon(&remove, "xmark", "secondary")],
                        );
                        if pressed[0].clicked() {
                            removed = Some(i);
                        }
                        ui.text_edit(minutes, &format!("Minutes for {}", entry.key));
                        ui.text_edit(comment, &format!("What was done on {}", entry.key));
                    });
                }
                if let Some(i) = removed {
                    review_removed.push(reviewing.remove(i).0);
                }
                let table = week_table(&log, &week);
                let copy = crate::layout::section_header(ui, "This week, in hours", &[crate::widgets::Action::icon("Copy the Week", "copy", "secondary")]);
                if copy[0].clicked() {
                    ui.copy_text(&table);
                }
                for line in table.lines() {
                    ui.weak(&line.replace('\t', "   "));
                }
            });
        if answer.alert_closed {
            self.dialog_note = None;
        }
        let send = answer.pressed == Some(0);
        if !answer.stays_open() {
            open = false;
            self.dialog_note = None;
        }
        // (Edits kept once closed or sent, each into its own entry as kept then: entries kept meanwhile stay)
        let left: Vec<Entry> = reviewing.iter().map(|(e, m, c)| Entry { seconds: minutes_of(m).unwrap_or(e.seconds / 60) * 60, comment: c.clone(), ..e.clone() }).collect();
        let edited = !self.review_removed.is_empty() || reviewing.iter().zip(&left).any(|((e, _, _), l)| e != l);
        if (!open || send) && edited {
            let (edits, removed) = (left.clone(), std::mem::take(&mut self.review_removed));
            change(app, move |app| {
                let mut list = entries(app);
                list.retain(|l| !removed.iter().any(|r| same(r, l)));
                for e in edits {
                    if let Some(l) = list.iter_mut().find(|l| same(l, &e)) {
                        *l = e;
                    }
                }
                Some(json!({ "set": { ENTRIES_KEY: list } }))
            });
        }
        if send {
            self.sending = true;
            self.await_answers(ui);
            self.sending_list = left.clone();
            let jobs: Vec<(Value, Logged)> = left
                .iter()
                .map(|e| (json!({ "plugin": e.plugin, "key": e.key, "seconds": e.seconds, "started": e.started, "comment": e.comment }), Logged { key: e.key.clone(), seconds: e.seconds, day: day_of(e.started) }))
                .collect();
            let (app, sent) = (app.clone(), self.sent.clone());
            crate::ui::spawn_command(app.turns(), false, async move {
                let mut results = Vec::new();
                for (args, logged) in jobs {
                    let got = match Args::new(args) {
                        Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "ticket_log_time", args).await,
                        Err(err) => Err(err),
                    };
                    results.push(got.map(|_| logged.clone()).map_err(|err| format!("{}: {err}", logged.key)));
                }
                if let Ok(mut sent) = sent.lock() {
                    *sent = Some(results);
                }
            });
        }
        // (Closed while sending: what's still sending is matched to its entry when it's answered, not to the list shown)
        if open {
            self.reviewing = Some(reviewing);
        } else {
            self.reviewing = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use std::time::{Duration, Instant};

    /// Starting a timer on another ticket keeps the one going's time with the day's entries, rather than losing it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_timer_started_over_another_keeps_its_time() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let started = now_ms() - 30 * 60_000;
        keep(&app, Some(&Timer { plugin: String::from("tracker"), key: String::from("PROJ-1"), title: String::from("One"), started, running_since: Some(started), ..Default::default() }));
        let wait = |what: &str, done: &dyn Fn() -> bool| {
            let at = Instant::now();
            while !done() {
                assert!(at.elapsed() < Duration::from_secs(60), "{what}");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait("kept", &|| kept(&app).is_some());
        start(&app, "tracker", "PROJ-2", "Two");
        wait("switched", &|| kept(&app).is_some_and(|t| t.key == "PROJ-2"));
        let list = entries(&app);
        assert_eq!((list.len(), list[0].key.as_str()), (1, "PROJ-1"));
        assert!(list[0].seconds >= 29 * 60, "{:?}", list[0]);
    }

    #[test]
    fn the_weeks_time_is_a_table_of_hours_per_ticket_and_day() {
        let week = week_of(chrono::NaiveDate::from_ymd_opt(2026, 12, 9).unwrap());
        assert_eq!((week[0].0.as_str(), week[0].1.as_str(), week[6].0.as_str()), ("2026-12-07", "Mon", "2026-12-13"));
        let log = vec![
            Logged { key: String::from("PROJ-2"), seconds: 5400, day: String::from("2026-12-07") },
            Logged { key: String::from("PROJ-1"), seconds: 1800, day: String::from("2026-12-08") },
            Logged { key: String::from("PROJ-1"), seconds: 1800, day: String::from("2026-12-08") },
            Logged { key: String::from("PROJ-9"), seconds: 3600, day: String::from("2026-11-30") },
        ];
        assert_eq!(week_table(&log, &week), "Ticket\tMon\tTue\tWed\tThu\tFri\tSat\tSun\tTotal\nPROJ-1\t\t1\t\t\t\t\t\t1\nPROJ-2\t1.5\t\t\t\t\t\t\t1.5");
    }

    #[test]
    fn a_timer_counts_while_it_runs_and_holds_while_paused() {
        let t = Timer { key: String::from("PROJ-1"), started: 1_000, spent: 0, running_since: Some(1_000), ..Default::default() };
        assert_eq!(t.elapsed(61_000), 60_000);
        let paused = t.toggled(61_000);
        assert_eq!((paused.running_since, paused.elapsed(999_000)), (None, 60_000));
        let again = paused.toggled(100_000);
        assert_eq!(again.elapsed(130_000), 90_000);
        assert_eq!(clock_text(3_909_000), "1:05:09");
    }

    #[test]
    fn time_away_is_paused_from_when_input_stopped_and_counted_only_if_asked() {
        let t = Timer { key: String::from("PROJ-1"), started: 0, spent: 0, running_since: Some(0), ..Default::default() };
        let away = t.went_away(600_000);
        assert_eq!((away.running_since, away.away_from, away.elapsed(5_000_000)), (None, Some(600_000), 600_000));
        let left_out = away.back(1_800_000, false);
        assert_eq!((left_out.away_from, left_out.elapsed(1_860_000)), (None, 660_000));
        let counted = away.back(1_800_000, true);
        assert_eq!(counted.elapsed(1_860_000), 1_860_000);
        // A paused timer isn't away
        assert_eq!(away.went_away(900_000), away);
    }

    /// While time logged or sent waits for its answer, frames are asked for, so the answer shows without input
    /// (2026-12-09: with no timer running, nothing asked for one, and "Sent" waited for the pointer to move).
    #[test]
    fn frames_are_asked_for_while_an_answer_is_awaited() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut view = TimerView { idle: Arc::new(|| None), ..TimerView::default() };
        view.sending = true;
        let view = std::rc::Rc::new(std::cell::RefCell::new(view));
        let drawn = view.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().header_ui(ui, &app));
        h.step();
        assert!(h.step().repaint_after.is_some(), "a frame asked for while sending");
        view.borrow_mut().sending = false;
        h.step();
        assert!(h.step().repaint_after.is_none(), "none once answered");
    }

    /// Idle past `AWAY`: the timer pauses as away; back, it asks, and Count It keeps the time away.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_timer_pauses_while_away_and_asks_on_return() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        // (Started half an hour ago)
        let started_at = now_ms() - 30 * 60_000;
        keep(&app, Some(&Timer { plugin: String::from("tracker"), key: String::from("PROJ-1"), title: String::from("Fix the login"), started: started_at, running_since: Some(started_at), ..Default::default() }));
        let idle_now: Arc<Mutex<Option<std::time::Duration>>> = Arc::new(Mutex::new(Some(std::time::Duration::from_secs(1))));
        let mut view = TimerView::default();
        let read = idle_now.clone();
        view.idle = Arc::new(move || *read.lock().unwrap());
        let view = std::rc::Rc::new(std::cell::RefCell::new(view));
        let (drawn, drawn_app) = (view.clone(), app.clone());
        let mut h = Harness::new(move |ui| ui.horizontal(|ui| drawn.borrow_mut().header_ui(ui, &drawn_app)));
        h.set_size(vec2(1000.0, 700.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        until(&mut h, "shown", &|_| kept(&app).is_some());
        // Away for the last 20 minutes: paused from then, the 10 minutes before kept
        *idle_now.lock().unwrap() = Some(std::time::Duration::from_secs(20 * 60));
        until(&mut h, "away", &|_| kept(&app).is_some_and(|t| t.away_from.is_some()));
        let away = kept(&app).unwrap();
        assert!(away.running_since.is_none() && (9 * 60_000..11 * 60_000).contains(&away.spent), "{away:?}");
        *idle_now.lock().unwrap() = Some(std::time::Duration::from_secs(1));
        until(&mut h, "asked", &|h| h.query(Role::Button, "Count It").is_some());
        h.get_label("PROJ-1 was paused while you were away, for 20 minutes. Count that time on it?");
        h.steps(2);
        h.click(Role::Button, "Count It").step();
        until(&mut h, "going again", &|_| kept(&app).is_some_and(|t| t.away_from.is_none() && t.running_since.is_some()));
        assert!(kept(&app).unwrap().spent >= 29 * 60_000, "the time away counted");
    }

    /// A timer started on a ticket shows in the header; stopped, its time is logged through the ticket's plugin and
    /// the timer goes.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tickets_time_is_logged_when_stopped() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
        let heard = asked.clone();
        let manifest = json!({ "id": "tracker", "name": "Tracker", "version": "2.3.0", "apiVersion": 1, "description": "", "category": "issue-tracking", "icon": "ticket", "permissions": {}, "pages": [], "contributes": ["tickets"] });
        taskproxy::shell_view::testing::show_plugins(&app, vec![manifest], |_, _, _| Value::Null, move |_, r| {
            heard.lock().unwrap().push(r.clone());
            json!({})
        }, |_| Vec::new(), json!([]))
        .unwrap();
        start(&app, "tracker", "PROJ-1", "Fix the login");
        let view = std::rc::Rc::new(std::cell::RefCell::new(TimerView::default()));
        let (drawn, drawn_app) = (view.clone(), app.clone());
        let mut h = Harness::new(move |ui| ui.horizontal(|ui| drawn.borrow_mut().header_ui(ui, &drawn_app)));
        h.set_size(vec2(1000.0, 700.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        until(&mut h, "shown", &|h| h.tree().dump().contains("PROJ-1 0:00:"));
        h.click(Role::Button, "Stop the ticket's timer").steps(2);
        h.focus(Role::TextInput, "Minutes");
        h.type_text("5");
        h.click(Role::Button, "Log Time").step();
        until(&mut h, "logged", &|_| kept(&app).is_none());
        let logged = asked.lock().unwrap().iter().find_map(|r| r.get("ticketTime").cloned()).unwrap();
        assert_eq!((logged["key"].as_str(), logged["seconds"].as_u64()), (Some("PROJ-1"), Some(5 * 60)), "the minutes typed over those timed");
        assert_eq!(logged["lowerRemaining"], true, "the remaining estimate lowered, unless turned off");
        assert_eq!(view.borrow().said.as_ref().map(|s| s.0.as_str()), Some("Time logged to PROJ-1."));
        // Turned off: logged without lowering it
        start(&app, "tracker", "PROJ-2", "Tidy up");
        until(&mut h, "shown", &|h| h.tree().dump().contains("PROJ-2 0:00:"));
        h.click(Role::Button, "Stop the ticket's timer").steps(2);
        h.click(Role::CheckBox, "Lower the remaining estimate").step();
        until(&mut h, "turned off", &|_| taskproxy::shell_view::app_value(&app, LOWER_REMAINING_KEY) == false);
        h.click(Role::Button, "Log Time").step();
        until(&mut h, "logged", &|_| kept(&app).is_none());
        let logged = asked.lock().unwrap().iter().filter_map(|r| r.get("ticketTime").cloned()).find(|t| t["key"] == "PROJ-2").unwrap();
        assert_eq!(logged["lowerRemaining"], false);
    }

    /// Following the branch: checking out a branch linked to another ticket moves the timer there, keeping the time
    /// so far; a branch linked to none, or following turned off, leaves it.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_timer_moves_with_the_branch_checked_out() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let branch = Arc::new(Mutex::new(String::from("feature-a")));
        let mut view = TimerView::default();
        let now = branch.clone();
        view.branch = Arc::new(move |_| Some((String::from("/repo"), now.lock().unwrap().clone())));
        set_follow(&app, true);
        keep_value(&app, BRANCHES_KEY, json!({ "/repo\u{1}feature-b": { "plugin": "tracker", "key": "PROJ-2", "title": "B" } }));
        start(&app, "tracker", "PROJ-1", "A");
        let view = std::rc::Rc::new(std::cell::RefCell::new(view));
        let (drawn, drawn_app) = (view.clone(), app.clone());
        let mut h = Harness::new(move |ui| ui.horizontal(|ui| drawn.borrow_mut().header_ui(ui, &drawn_app)));
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn() -> bool| {
            let started = Instant::now();
            while !done() {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}");
                h.pass_time(BRANCH_EVERY.as_secs_f64());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        until(&mut h, "the branch seen", &|| view.borrow().branch_seen.is_some());
        assert_eq!(kept(&app).map(|t| t.key), Some(String::from("PROJ-1")));
        *branch.lock().unwrap() = String::from("feature-b");
        until(&mut h, "moved", &|| kept(&app).is_some_and(|t| t.key == "PROJ-2"));
        // A branch linked to nothing leaves it
        *branch.lock().unwrap() = String::from("main");
        until(&mut h, "main seen", &|| view.borrow().branch_seen.as_ref().is_some_and(|b| b.1 == "main"));
        assert_eq!(kept(&app).map(|t| t.key), Some(String::from("PROJ-2")));
    }

    /// An entry sent leaves the list even when the plugin answers before its edits, saved as it was sent, have
    /// landed: the list then still holds it unedited (2026-12-09: it stayed, unedited, after being sent).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_entry_sent_leaves_the_list_before_its_edits_have_landed() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let unedited = Entry { plugin: String::from("tracker"), key: String::from("PROJ-1"), title: String::from("Fix the login"), seconds: 60, started: 1_765_000_000_000, comment: String::new() };
        let edited = Entry { seconds: 600, comment: String::from("Login fix"), ..unedited.clone() };
        let patch = json!({ "patch": { "set": { ENTRIES_KEY: [unedited] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", Args::new(patch).unwrap()).await.unwrap();
        // Sent as edited, answered while the list holds it as it was
        let mut view = TimerView { idle: Arc::new(|| None), ..TimerView::default() };
        view.sending = true;
        view.sending_list = vec![edited];
        *view.sent.lock().unwrap() = Some(vec![Ok(Logged { key: String::from("PROJ-1"), seconds: 600, day: String::from("2026-12-09") })]);
        let view = std::rc::Rc::new(std::cell::RefCell::new(view));
        let (drawn, drawn_app) = (view.clone(), app.clone());
        let mut h = Harness::new(move |ui| ui.horizontal(|ui| drawn.borrow_mut().header_ui(ui, &drawn_app)));
        h.step();
        let started = Instant::now();
        while !entries(&app).is_empty() {
            assert!(started.elapsed() < Duration::from_secs(60), "left: {:?}", entries(&app));
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// An entry edited and sent keeps its edits when another entry's answer comes before the edits' save has landed
    /// and it couldn't be sent (2026-12-09: the answer read the entries kept, still unedited, took the one sent out and
    /// saved them over the edits). On one thread, so nothing lands until the test waits.
    #[tokio::test]
    async fn an_entry_not_sent_keeps_its_edits_when_another_is_answered_first() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let one = Entry { plugin: String::from("tracker"), key: String::from("PROJ-1"), title: String::from("One"), seconds: 60, started: 1_765_000_000_000, comment: String::new() };
        let two = Entry { key: String::from("PROJ-2"), title: String::from("Two"), started: 1_765_000_100_000, ..one.clone() };
        let patch = json!({ "patch": { "set": { ENTRIES_KEY: [one, two.clone()] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", Args::new(patch).unwrap()).await.unwrap();
        let view = std::rc::Rc::new(std::cell::RefCell::new(TimerView { idle: Arc::new(|| None), ..TimerView::default() }));
        let (drawn, drawn_app) = (view.clone(), app.clone());
        let mut h = Harness::new(move |ui| ui.horizontal(|ui| drawn.borrow_mut().header_ui(ui, &drawn_app)));
        h.set_size(vec2(1000.0, 1200.0)).step();
        crate::ui::settled(&mut h).await;
        h.click(Role::Button, "Entries (2)").steps(2);
        h.focus(Role::TextInput, "Minutes for PROJ-2");
        h.type_text("10");
        h.step();
        h.click(Role::Button, "Send 2 Entries").step();
        // PROJ-1 sent and PROJ-2 refused, answered before the edits' save has landed
        *view.borrow().sent.lock().unwrap() = Some(vec![Ok(Logged { key: String::from("PROJ-1"), seconds: 60, day: String::from("2026-12-09") }), Err(String::from("PROJ-2: refused"))]);
        h.step();
        crate::ui::settled(&mut h).await;
        assert_eq!(entries(&app), vec![Entry { seconds: 600, ..two }], "PROJ-2 left, as edited");
        assert_eq!(view.borrow().reviewing.as_ref().map(|r| r.iter().map(|(e, m, _)| (e.key.clone(), m.clone())).collect::<Vec<_>>()), Some(vec![(String::from("PROJ-2"), String::from("10"))]));
    }

    /// A timer started while another start's save is still on its way keeps the time of the one it replaces, as
    /// that save left it (2026-12-09: each start read the timer and entries kept before the saves landed). On one
    /// thread, so nothing lands until the test waits.
    #[tokio::test]
    async fn timers_started_one_after_the_other_keep_each_ones_time() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let started = now_ms() - 30 * 60_000;
        keep(&app, Some(&Timer { plugin: String::from("tracker"), key: String::from("PROJ-1"), title: String::from("One"), started, running_since: Some(started), ..Default::default() }));
        let mut entry = Entry { plugin: String::from("tracker"), key: String::from("PROJ-0"), title: String::from("Zero"), seconds: 60, started: 1, comment: String::new() };
        let patch = json!({ "patch": { "set": { ENTRIES_KEY: [entry.clone()] } }, "screen": "test" });
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", Args::new(patch).unwrap()).await.unwrap();
        start(&app, "tracker", "PROJ-2", "Two");
        start(&app, "tracker", "PROJ-3", "Three");
        let mut h = Harness::new(|_| {});
        crate::ui::settled(&mut h).await;
        assert_eq!(kept(&app).map(|t| t.key), Some(String::from("PROJ-3")));
        let list = entries(&app);
        assert_eq!(list.iter().map(|e| e.key.as_str()).collect::<Vec<_>>(), vec!["PROJ-0", "PROJ-1"], "PROJ-2's under a minute isn't kept");
        entry.seconds = list[0].seconds;
        assert_eq!(list[0], entry);
        assert!(list[1].seconds >= 29 * 60, "{:?}", list[1]);
    }

    /// A save of the timer's data that fails is said: in the alerts, or in the dialog open (2026-12-09: the save's
    /// result was dropped, so time kept for later could be lost without a word).
    #[test]
    fn a_save_that_fails_is_said() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let other = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("other")), crate::host::TestHost::default());
        failed(&app, String::from("The disk is full."));
        failed(&other, String::from("Another app's."));
        let view = std::rc::Rc::new(std::cell::RefCell::new(TimerView { idle: Arc::new(|| None), ..TimerView::default() }));
        let (drawn, drawn_app) = (view.clone(), app.clone());
        let mut h = Harness::new(move |ui| ui.horizontal(|ui| drawn.borrow_mut().header_ui(ui, &drawn_app)));
        h.step();
        assert_eq!(view.borrow().said, Some((String::from("The ticket's time couldn't be saved: The disk is full."), String::from("danger"))));
        assert_eq!(take_failed(&other), vec![String::from("Another app's.")], "another app's failure is its own");
        view.borrow_mut().reviewing = Some(Vec::new());
        failed(&app, String::from("Still full."));
        h.step();
        assert_eq!(view.borrow().dialog_note.as_ref().map(|n| n.0.as_str()), Some("The ticket's time couldn't be saved: Still full."));
    }

    /// Minutes typed past what a number of seconds holds never overflow (they panicked): they aren't taken, and Send
    /// waits for minutes that are.
    #[test]
    fn minutes_typed_past_a_month_are_refused_never_overflowing() {
        assert_eq!((minutes_of(" 25 "), minutes_of("0"), minutes_of("x")), (Some(25), None, None));
        assert_eq!((minutes_of(&MOST_MINUTES.to_string()), minutes_of(&(MOST_MINUTES + 1).to_string())), (Some(MOST_MINUTES), None));
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let entry = Entry { plugin: String::from("tracker"), key: String::from("PROJ-1"), title: String::from("One"), seconds: 60, started: 1, comment: String::new() };
        let mut view = TimerView { idle: Arc::new(|| None), ..TimerView::default() };
        view.reviewing = Some(vec![(entry, String::from("999999999999999999"), String::new())]);
        let mut h = Harness::new(move |ui| ui.horizontal(|ui| view.header_ui(ui, &app)));
        h.set_size(vec2(1000.0, 1200.0)).step();
        h.step();
        assert!(h.get(Role::Button, "Send 1 Entries").disabled);
    }

    /// The Log Time dialog is the stopped timer's alone: once another takes its place (the branch checked out moved
    /// it, a plugin's page started one), it closes and says so, instead of logging the old one's minutes to the new
    /// one's ticket; Keep for Later takes away only the timer it kept, never one started since.
    #[test]
    fn stopping_a_timer_replaced_meanwhile_logs_nothing_to_the_new_one() {
        let timer = |key: &str, started: u64| Timer { plugin: String::from("tracker"), key: key.to_string(), title: String::new(), started, running_since: Some(started), ..Default::default() };
        let (one, two) = (timer("PROJ-1", 1), timer("PROJ-2", 2));
        let mut view = TimerView { idle: Arc::new(|| None), ..TimerView::default() };
        view.stopping = Some((String::from("30"), String::new()));
        view.stopped = Some(one.clone());
        view.drop_stale_stop(Some(&one.toggled(5)));
        assert!(view.stopping.is_some(), "paused or going on, it's the same timer");
        view.drop_stale_stop(Some(&two));
        assert!(view.stopping.is_none() && view.said.as_ref().is_some_and(|(s, _)| s.starts_with("PROJ-1's timer changed")), "{:?}", view.said);
        let entry = Entry { key: String::from("PROJ-1"), seconds: 1800, ..Entry::default() };
        let patch = kept_for_later(Vec::new(), entry.clone(), Some(&two), &one);
        assert!(patch.get("remove").is_none(), "the new timer stays: {patch}");
        assert_eq!(patch["set"][ENTRIES_KEY], json!([entry]));
        assert_eq!(kept_for_later(Vec::new(), entry, Some(&one), &one)["remove"], json!([KEY]));
    }

    /// Time kept for later waits in the day's entries; reviewed, edited and sent together, it's logged through the
    /// plugin, leaves the list, and counts in the week's table.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_days_entries_are_kept_edited_and_sent_together() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let asked: Arc<Mutex<Vec<Value>>> = Arc::default();
        let heard = asked.clone();
        let manifest = json!({ "id": "tracker", "name": "Tracker", "version": "2.3.0", "apiVersion": 1, "description": "", "category": "issue-tracking", "icon": "ticket", "permissions": {}, "pages": [], "contributes": ["tickets"] });
        taskproxy::shell_view::testing::show_plugins(&app, vec![manifest], |_, _, _| Value::Null, move |_, r| {
            heard.lock().unwrap().push(r.clone());
            json!({})
        }, |_| Vec::new(), json!([]))
        .unwrap();
        start(&app, "tracker", "PROJ-1", "Fix the login");
        let view = std::rc::Rc::new(std::cell::RefCell::new(TimerView { idle: Arc::new(|| None), ..TimerView::default() }));
        let (drawn, drawn_app) = (view.clone(), app.clone());
        let mut h = Harness::new(move |ui| ui.horizontal(|ui| drawn.borrow_mut().header_ui(ui, &drawn_app)));
        h.set_size(vec2(1000.0, 1200.0)).step();
        let until = |h: &mut Harness<'_>, what: &str, done: &dyn Fn(&Harness<'_>) -> bool| {
            let started = Instant::now();
            while !done(h) {
                assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
                h.step();
                std::thread::sleep(Duration::from_millis(5));
            }
            crate::ui::settle(h);
        };
        until(&mut h, "shown", &|h| h.tree().dump().contains("PROJ-1 0:00:"));
        h.click(Role::Button, "Stop the ticket's timer").steps(2);
        h.click(Role::Button, "Keep for Later").step();
        until(&mut h, "kept", &|_| kept(&app).is_none() && entries(&app).len() == 1);
        until(&mut h, "its button", &|h| h.query(Role::Button, "Entries (1)").is_some());
        h.click(Role::Button, "Entries (1)").steps(2);
        h.focus(Role::TextInput, "Minutes for PROJ-1");
        h.type_text("10");
        h.focus(Role::TextInput, "What was done on PROJ-1");
        h.type_text("Login fix");
        h.step();
        h.click(Role::Button, "Send 1 Entries").step();
        until(&mut h, "sent", &|_| entries(&app).is_empty() && !kept_list::<Logged>(&app, LOG_KEY).is_empty());
        let logged = asked.lock().unwrap().iter().find_map(|r| r.get("ticketTime").cloned()).unwrap();
        assert_eq!((logged["seconds"].as_u64(), logged["comment"].as_str()), (Some(10 * 60), Some("Login fix")), "the minutes and comment as edited");
        assert_eq!(kept_list::<Logged>(&app, LOG_KEY)[0].seconds, 600);
    }
}
