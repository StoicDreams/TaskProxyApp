//! The Git Controller's tickets for a commit (a child of `git.rs`): set-up plugins' tickets (the plugin spec's
//! `tickets`, such as Jira's open issues assigned to you), searched and chosen beside the commit message. Choosing one
//! puts its reference at the start of the message (as `PROJ-12 …`), and the commit is sent with it, so the ticket gets
//! a note about the commit once it's pushed. Where the reference goes is the team's format, kept with the project in
//! `.taskproxy/tickets.json` (`Format`): at the start, at the end of the first line, as a trailer line, or a template.

use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// Where a ticket can move: `(id, name)`s.
pub type Moves = Vec<(String, String)>;

/// The project's file holding the team's format.
pub const FORMAT_FILE: &str = ".taskproxy/tickets.json";

/// How a commit message names a ticket: `place` is `start` (the default), `end` (of the first line), `trailer` (a
/// `{trailer}: REF` line after a blank line, `Refs` by default) or `template` (the first line made from `template`, whose
/// `{ref}` and `{message}` are the reference and the line typed).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Format {
    pub place: String,
    pub trailer: String,
    pub template: String,
}

/// The places, as `Format::place` and as shown.
const PLACES: [(&str, &str); 4] = [("start", "At the Start"), ("end", "At the End"), ("trailer", "Trailer Line"), ("template", "Template")];

/// The trailers offered, those teams name tickets with most.
const TRAILERS: [&str; 6] = ["Refs", "Fixes", "Closes", "Resolves", "Issue", "Ticket"];

/// The first lines offered for a template.
const TEMPLATES: [&str; 4] = ["[{ref}] {message}", "{ref}: {message}", "{ref} {message}", "{message} ({ref})"];

/// Whether `message` names `reference` already, as a word.
fn names(message: &str, reference: &str) -> bool {
    message.split_whitespace().any(|w| w.trim_matches([',', ':', ';', '(', ')', '[', ']']) == reference)
}

/// The team's `template` with its own `{message}` and `{ref}` filled in one pass, so what the message says (a
/// `{ref}` typed in it) is never filled too.
fn fill_template(template: &str, message: &str, reference: &str) -> String {
    let mut out = String::with_capacity(template.len() + message.len() + reference.len());
    let mut rest = template;
    while let Some(at) = rest.find('{') {
        out.push_str(&rest[..at]);
        let from = &rest[at..];
        if let Some(after) = from.strip_prefix("{message}") {
            out.push_str(message);
            rest = after;
        } else if let Some(after) = from.strip_prefix("{ref}") {
            out.push_str(reference);
            rest = after;
        } else {
            out.push('{');
            rest = &from[1..];
        }
    }
    out.push_str(rest);
    out
}

/// `message` naming `reference` in the team's `format` (once).
pub fn with_format(message: &str, reference: &str, format: &Format) -> String {
    if names(message, reference) {
        return message.to_string();
    }
    let (first, rest) = match message.split_once('\n') {
        Some((first, rest)) => (first, Some(rest)),
        None => (message, None),
    };
    let join = |first: String| match rest {
        Some(rest) => format!("{first}\n{rest}"),
        None => first,
    };
    match format.place.as_str() {
        "end" => join(if first.trim().is_empty() { format!("{reference} ") } else { format!("{} {reference}", first.trim_end()) }),
        "trailer" => {
            let key = if format.trailer.trim().is_empty() { "Refs" } else { format.trailer.trim() };
            let body = message.trim_end();
            // (A trailer block already ending the message gets the line too, not another block)
            let last_is_trailer = body.contains("\n\n")
                && body.rsplit('\n').next().is_some_and(|l| l.split_once(": ").is_some_and(|(k, _)| !k.is_empty() && !k.contains(' ')));
            if last_is_trailer { format!("{body}\n{key}: {reference}") } else { format!("{body}\n\n{key}: {reference}") }
        }
        "template" if format.template.contains("{ref}") => join(fill_template(&format.template, first.trim(), reference)),
        _ => with_reference(message, reference),
    }
}

/// The tickets listed (for the search they were asked with), or why not.
type Listed = Arc<Mutex<Option<(String, Result<Vec<Value>, String>)>>>;

/// What the services answered about the team's format.
enum FormatAnswer {
    /// The format read, with its file's hash.
    Read(Result<(Format, String), String>),
    /// A save's answer: the file's new hash, or why not.
    Saved(Result<String, String>),
}

#[derive(Default)]
pub struct Tickets {
    pub search: String,
    /// What the plugins answered, for the search asked.
    pub listed: Option<(String, Result<Vec<Value>, String>)>,
    answer: Listed,
    asking: bool,
    /// The project they were listed for.
    project: Option<String>,
    /// The tickets chosen for the next commit: `{plugin, key, reference, title}`.
    pub chosen: Vec<Value>,
    pub open: bool,
    /// The team's format, as being changed here (unsaved while it differs from `format_read`, the project's).
    pub format: Format,
    pub format_read: Format,
    format_answer: Arc<Mutex<Vec<FormatAnswer>>>,
    /// The format file's saves, against the copy read (`save_conflict`), and the format on its way.
    saves: crate::save_conflict::Saves<Format>,
    sending: Option<Format>,
    /// What saving the format said.
    pub format_note: Option<(String, &'static str)>,
    /// Where each chosen ticket can move once its commit is pushed (`ticket_moves`), by `plugin|key`.
    pub moves: std::collections::HashMap<String, Moves>,
    moves_answer: Arc<Mutex<Vec<(String, Moves)>>>,
}

/// `message` with `reference` at its start (once), as a service reads it to link the commit.
pub fn with_reference(message: &str, reference: &str) -> String {
    let message = message.trim_start();
    if names(message, reference) {
        return message.to_string();
    }
    if message.is_empty() { format!("{reference} ") } else { format!("{reference} {message}") }
}

impl Tickets {
    /// Asks the plugins for their tickets again when next shown; those chosen stay.
    pub fn refresh(&mut self) {
        if !self.asking {
            self.listed = None;
        }
    }

    fn ask(&mut self, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>) {
        self.asking = true;
        let (app, answer, wake, search) = (app.clone(), self.answer.clone(), wake.clone(), self.search.trim().to_string());
        crate::ui::spawn_command(app.turns(), false, async move {
            let got = match Args::new(json!({ "search": search })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "tickets_list", args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut answer) = answer.lock() {
                *answer = Some((search, got.map(|v| v.as_array().cloned().unwrap_or_default())));
            }
            wake();
        });
    }

    /// Reads the team's format (none kept, or one that can't be read: the default), with its file's hash.
    fn read_format(&self, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>) {
        let (app, answer, wake) = (app.clone(), self.format_answer.clone(), wake.clone());
        crate::ui::spawn_command(app.turns(), false, async move {
            let got = match Args::new(json!({})) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "tickets_format", args).await,
                Err(err) => Err(err),
            };
            let read = got.map(|v| (serde_json::from_value::<Format>(v["format"].clone()).unwrap_or_default(), v["hash"].as_str().unwrap_or_default().to_string()));
            if let Ok(mut answer) = answer.lock() {
                answer.push(FormatAnswer::Read(read));
            }
            wake();
        });
    }

    /// Saves the format being changed to the project's file, for the team, against the file as read: one save at a
    /// time, a refusal kept as the conflict.
    fn save_format(&mut self, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>) {
        if let Some(next) = self.saves.save(self.format.clone()) {
            self.send_format(app, wake, next);
        }
    }

    /// Sends a save: the format, the hash of the file it was made from, and whether to write over a newer one.
    fn send_format(&mut self, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, (format, base, force): (Format, String, bool)) {
        self.sending = Some(format.clone());
        let (app, answer, wake) = (app.clone(), self.format_answer.clone(), wake.clone());
        crate::ui::spawn_command(app.turns(), false, async move {
            let got = match Args::new(json!({ "format": format, "base": base, "force": force })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "tickets_format_save", args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut answer) = answer.lock() {
                answer.push(FormatAnswer::Saved(got.map(|v| v.as_str().unwrap_or_default().to_string())));
            }
            wake();
        });
    }

    /// What the services answered about the format, taken in.
    fn take_format_answers(&mut self, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>) {
        let answers = self.format_answer.lock().map(|mut a| std::mem::take(&mut *a)).unwrap_or_default();
        for got in answers {
            match got {
                // (While a save is on its way, or refused, what's changed here stays as it is)
                FormatAnswer::Read(_) if self.saves.saving() || self.saves.conflict.is_some() => {}
                FormatAnswer::Read(Ok((format, hash))) => {
                    self.saves.read(&hash);
                    // (What's changed here is replaced only when nothing was)
                    if self.format == self.format_read {
                        self.format = format.clone();
                    }
                    self.format_read = format;
                }
                FormatAnswer::Read(Err(err)) => self.format_note = Some((format!("The team's format couldn't be read: {err}"), "danger")),
                FormatAnswer::Saved(result) => {
                    let sent = self.sending.take();
                    match self.saves.answered(result) {
                        crate::save_conflict::Answered::Saved(next) => {
                            if let Some(sent) = sent {
                                self.format_read = sent;
                            }
                            match next {
                                Some(next) => self.send_format(app, wake, next),
                                None => self.format_note = Some((String::from("Saved for the team, with the project's files."), "success")),
                            }
                        }
                        crate::save_conflict::Answered::Conflict => self.format_note = None,
                        crate::save_conflict::Answered::Failed(err) => self.format_note = Some((format!("The format couldn't be saved: {err}"), "danger")),
                    }
                }
            }
        }
    }

    /// Where the reference goes, changed and saved for the team.
    fn format_ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>) {
        crate::layout::section(ui, "Where the reference goes", Some("The team's format, saved with the project for everyone."), |_| {});
        ui.horizontal_wrapped(|ui| {
            crate::widgets::row_label(ui, "Name tickets");
            let mut at = PLACES.iter().position(|(p, _)| *p == self.format.place).unwrap_or(0);
            let labels: Vec<&str> = PLACES.iter().map(|(_, l)| *l).collect();
            if ui.segmented(&mut at, &labels).changed() {
                self.format.place = PLACES[at].0.to_string();
            }
        });
        match self.format.place.as_str() {
            "trailer" => {
                // The trailers teams use offered, another typed
                let offered: Vec<String> = TRAILERS.iter().map(|t| t.to_string()).collect();
                crate::pickers::choose(ui, "Trailer", "Refs", &offered, &mut self.format.trailer);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Or another");
                    ui.text_edit(&mut self.format.trailer, "Refs");
                });
            }
            "template" => {
                let offered: Vec<String> = TEMPLATES.iter().map(|t| t.to_string()).collect();
                crate::pickers::choose(ui, "First line", "[{ref}] {message}", &offered, &mut self.format.template);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Or your own");
                    ui.text_edit(&mut self.format.template, "[{ref}] {message}");
                });
                if !self.format.template.contains("{ref}") {
                    ui.weak("A template names the ticket with {ref}, and the line typed with {message}.");
                }
            }
            _ => {}
        }
        // (Unsaved changes said plainly, Save Format at the right; what saving said under it)
        let changed = self.format != self.format_read;
        let (_, pressed) = crate::widgets::action_row(
            ui,
            |ui| {
                if changed {
                    crate::widgets::row_label(ui, "Not saved yet: the team's format changes once it's saved.");
                }
            },
            &[crate::widgets::Action::icon("Save Format", "check", "success").enabled(changed)],
        );
        if changed && pressed[0].clicked() {
            self.save_format(app, wake);
        }
        // A save refused as the file changed since it was read: Reload (the change here dropped) or Save Anyway
        match self.saves.ui(ui, FORMAT_FILE) {
            Some(crate::save_conflict::Choice::Reload) => {
                self.format = self.format_read.clone();
                self.read_format(app, wake);
            }
            Some(crate::save_conflict::Choice::SaveAnyway) => {
                if let Some(next) = self.saves.save_anyway() {
                    self.send_format(app, wake, next);
                }
            }
            None => {}
        }
        if let Some((text, variant)) = self.format_note.clone()
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.format_note = None;
        }
    }

    /// Asks where a chosen ticket can move (nothing, when its plugin can't say).
    fn ask_moves(&self, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, plugin: &str, key: &str) {
        let (app, answer, wake) = (app.clone(), self.moves_answer.clone(), wake.clone());
        let (plugin, key) = (plugin.to_string(), key.to_string());
        crate::ui::spawn_command(app.turns(), false, async move {
            let got = match Args::new(json!({ "plugin": plugin, "key": key })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "ticket_moves", args).await,
                Err(err) => Err(err),
            };
            let moves = got
                .ok()
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .filter_map(|m| Some((m["id"].as_str()?.to_string(), m["name"].as_str()?.to_string())))
                .collect();
            if let Ok(mut answer) = answer.lock() {
                answer.push((format!("{plugin}|{key}"), moves));
            }
            wake();
        });
    }

    /// The tickets sent with a commit: `[{plugin, key, moveTo?}]`.
    pub fn for_commit(&self) -> Value {
        Value::Array(
            self.chosen
                .iter()
                .map(|t| match t["moveTo"].as_str() {
                    Some(to) => json!({ "plugin": t["plugin"], "key": t["key"], "moveTo": to }),
                    None => json!({ "plugin": t["plugin"], "key": t["key"] }),
                })
                .collect(),
        )
    }

    /// For each chosen ticket its plugin can move: where to, once the commit is pushed.
    fn moves_ui(&mut self, ui: &mut Ui) {
        for (i, t) in self.chosen.iter_mut().enumerate() {
            let id = format!("{}|{}", t["plugin"].as_str().unwrap_or_default(), t["key"].as_str().unwrap_or_default());
            let Some(moves) = self.moves.get(&id).filter(|m| !m.is_empty()) else { continue };
            let mut names: Vec<&str> = vec!["Leave It"];
            names.extend(moves.iter().map(|(_, name)| name.as_str()));
            let mut at = t["moveTo"].as_str().and_then(|to| moves.iter().position(|(id, _)| id == to)).map_or(0, |p| p + 1);
            let label = format!("Once pushed, move {} to", t["reference"].as_str().unwrap_or_default());
            if ui.push_id(("ticket-move", i), |ui| ui.combo(&label, &mut at, &names)).changed() {
                t["moveTo"] = if at == 0 { Value::Null } else { json!(moves[at - 1].0) };
                if at == 0 && let Some(t) = t.as_object_mut() {
                    t.remove("moveTo");
                }
            }
        }
    }

    /// The picker: shown once a plugin lists tickets. Choosing one changes `message`; true when it did.
    pub fn ui(&mut self, ui: &mut Ui, app: &AppCtx, wake: &Arc<dyn Fn() + Send + Sync>, message: &mut String) -> bool {
        let project = taskproxy::shell_view::open_project_path(app);
        if project != self.project {
            self.project = project;
            self.listed = None;
            self.chosen.clear();
            self.format = Format::default();
            self.format_read = Format::default();
            self.saves.reset();
            self.sending = None;
            // (Answers still on their way are the last project's: they go to mailboxes no longer read)
            self.answer = Listed::default();
            self.format_answer = Arc::default();
            self.moves_answer = Arc::default();
            self.moves.clear();
            self.format_note = None;
            self.ask(app, wake);
            self.read_format(app, wake);
        }
        self.take_format_answers(app, wake);
        for (id, moves) in self.moves_answer.lock().map(|mut a| std::mem::take(&mut *a)).unwrap_or_default() {
            self.moves.insert(id, moves);
        }
        if let Some(got) = self.answer.lock().ok().and_then(|mut a| a.take()) {
            self.asking = false;
            self.listed = Some(got);
        }
        // (No plugin lists tickets here: nothing shown)
        let any = self.listed.as_ref().is_some_and(|(search, l)| !search.is_empty() || l.as_ref().map_or(true, |l| !l.is_empty()));
        if !any && self.chosen.is_empty() {
            return false;
        }
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            let label = if self.chosen.is_empty() { String::from("Tickets") } else { format!("Tickets ({})", self.chosen.len()) };
            if ui.small_button(&label).clicked() {
                self.open = !self.open;
            }
            // (Each chosen as a chip, its remove button leaving it out of the commit)
            let mut drop = None;
            for (i, t) in self.chosen.iter().enumerate() {
                let shown = format!("{} {}", t["reference"].as_str().unwrap_or_default(), t["title"].as_str().unwrap_or_default());
                if ui.push_id(("ticket-chip", i), |ui| crate::pickers::chip(ui, "ticket", shown.trim())) {
                    drop = Some(i);
                }
            }
            if let Some(i) = drop {
                self.chosen.remove(i);
            }
        });
        self.moves_ui(ui);
        if !self.open {
            return false;
        }
        let (_, pressed) = crate::layout::toolbar(
            ui,
            |ui| {
                ui.text_edit(&mut self.search, "Find a ticket");
            },
            &[crate::widgets::Action::icon("Search", "filter", "secondary").enabled(!self.asking)],
        );
        if pressed[0].clicked() && !self.asking {
            self.ask(app, wake);
        }
        self.format_ui(ui, app, wake);
        match &self.listed {
            None => {
                ui.weak("Asking your ticket plugins…");
            }
            Some((_, Err(err))) => {
                ui.weak(err);
            }
            Some((_, Ok(list))) => {
                let list = list.clone();
                for (i, t) in list.iter().enumerate() {
                    if let Some(err) = t["error"].as_str() {
                        ui.weak(&format!("{}: {err}", t["name"].as_str().unwrap_or_default()));
                        continue;
                    }
                    let key = t["key"].as_str().unwrap_or_default();
                    let taken = self.chosen.iter().any(|c| c["key"] == key && c["plugin"] == t["plugin"]);
                    let label = format!("{} {}", t["reference"].as_str().unwrap_or(key), t["title"].as_str().unwrap_or_default());
                    ui.horizontal_wrapped(|ui| {
                        if ui.push_id(("ticket", i), |ui| ui.add_enabled(!taken, |ui| ui.small_button(&label))).clicked() {
                            *message = with_format(message, t["reference"].as_str().unwrap_or(key), &self.format);
                            self.chosen.push(t.clone());
                            crate::ticket_timer::link_branch(app, t["plugin"].as_str().unwrap_or_default(), key, t["title"].as_str().unwrap_or_default());
                            self.ask_moves(app, wake, t["plugin"].as_str().unwrap_or_default(), key);
                            changed = true;
                        }
                        // (A timer on it, in the header, logged to it when stopped)
                        let r = ui.push_id(("ticket-time", i), |ui| crate::icons::button(ui, "clock", 24.0, &format!("Time {key}")));
                        if r.clicked() {
                            crate::ticket_timer::start(app, t["plugin"].as_str().unwrap_or_default(), key, t["title"].as_str().unwrap_or_default());
                            crate::ticket_timer::link_branch(app, t["plugin"].as_str().unwrap_or_default(), key, t["title"].as_str().unwrap_or_default());
                        }
                    });
                }
                if list.is_empty() {
                    ui.weak("No open tickets of yours match.");
                }
                // (The timer moved to a branch's ticket when that branch is checked out)
                let mut follow = taskproxy::shell_view::app_value(app, crate::ticket_timer::FOLLOW_KEY) == true;
                let r = ui.checkbox(&mut follow, "Move the timer with the branch");
                ui.tooltip(&r, "Checking out a branch you chose or timed another ticket on moves the timer to that ticket.");
                if r.changed() {
                    crate::ticket_timer::set_follow(app, follow);
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reference_goes_at_the_messages_start_once() {
        assert_eq!(with_reference("Fix the login", "PROJ-12"), "PROJ-12 Fix the login");
        assert_eq!(with_reference("PROJ-12: Fix the login", "PROJ-12"), "PROJ-12: Fix the login");
        assert_eq!(with_reference("", "AB#3"), "AB#3 ");
        assert_eq!(with_reference("PROJ-12 Fix", "PROJ-13"), "PROJ-13 PROJ-12 Fix");
    }

    #[test]
    fn the_teams_format_places_the_reference() {
        let format = |place: &str, trailer: &str, template: &str| Format { place: place.into(), trailer: trailer.into(), template: template.into() };
        assert_eq!(with_format("Fix the login", "PROJ-12", &Format::default()), "PROJ-12 Fix the login");
        assert_eq!(with_format("Fix the login\n\nWhy.", "PROJ-12", &format("end", "", "")), "Fix the login PROJ-12\n\nWhy.");
        assert_eq!(with_format("Fix the login", "PROJ-12", &format("trailer", "", "")), "Fix the login\n\nRefs: PROJ-12");
        let once = with_format("Fix the login", "PROJ-12", &format("trailer", "Jira", ""));
        assert_eq!(with_format(&once, "PROJ-13", &format("trailer", "Jira", "")), "Fix the login\n\nJira: PROJ-12\nJira: PROJ-13", "one trailer block");
        assert_eq!(with_format("Fix the login\nmore", "PROJ-12", &format("template", "", "[{ref}] {message}")), "[PROJ-12] Fix the login\nmore");
        assert_eq!(with_format("[PROJ-12] Fix", "PROJ-12", &format("template", "", "[{ref}] {message}")), "[PROJ-12] Fix", "named already");
        // A template that names no ticket would lose it: the start is used.
        assert_eq!(with_format("Fix", "PROJ-12", &format("template", "", "{message}")), "PROJ-12 Fix");
        // What the person typed is never filled: only the template's own places
        assert_eq!(with_format("Show {ref} and {message} as typed", "PROJ-12", &format("template", "", "[{ref}] {message} {x}")), "[PROJ-12] Show {ref} and {message} as typed {x}");
    }

    /// The team's format saved after its file changed on disk (a pull) is refused and shown as a conflict by Save
    /// Format, the file left as it is; Reload (asked first) shows the file's format, and Save Anyway writes over it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_format_saved_over_a_file_changed_since_is_a_conflict_until_reloaded_or_saved_anyway() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::write(root.join(FORMAT_FILE), r#"{"place":"end"}"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let tickets = std::rc::Rc::new(std::cell::RefCell::new(Tickets::default()));
        tickets.borrow().read_format(&app, &wake);
        let drawn = tickets.clone();
        let mut h = fabric_ui::Harness::new(move |ui| {
            let mut t = drawn.borrow_mut();
            t.take_format_answers(&app, &wake);
            t.format_ui(ui, &app, &wake);
        });
        h.set_size(fabric_ui::vec2(900.0, 800.0)).step();
        let until = |h: &mut fabric_ui::Harness<'_>, what: &str, done: &dyn Fn(&fabric_ui::Harness<'_>) -> bool| {
            let started = std::time::Instant::now();
            while !done(h) {
                assert!(started.elapsed() < std::time::Duration::from_secs(60), "{what}: {}", h.tree().dump());
                crate::ui::settle(h);
            }
            crate::ui::settle(h);
        };
        until(&mut h, "read", &|_| tickets.borrow().format_read.place == "end");
        let file = root.join(FORMAT_FILE);
        std::fs::write(&file, r#"{"place":"trailer"}"#).unwrap();
        tickets.borrow_mut().format.place = String::from("start");
        h.step();
        h.click(fabric_ui::Role::Button, "Save Format").step();
        until(&mut h, "the conflict", &|h| h.query(fabric_ui::Role::Button, "Save Anyway").is_some());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), r#"{"place":"trailer"}"#, "nothing written over it");
        assert_eq!(tickets.borrow().format.place, "start", "the change kept until chosen");
        h.click(fabric_ui::Role::Button, "Reload").step();
        h.pass_time(1.0).steps(2);
        h.click(fabric_ui::Role::Button, "Discard My Change").step();
        until(&mut h, "read again", &|h| h.query(fabric_ui::Role::Button, "Save Anyway").is_none() && tickets.borrow().format.place == "trailer");
        std::fs::write(&file, r#"{"place":"end"}"#).unwrap();
        tickets.borrow_mut().format.place = String::from("start");
        h.step();
        h.click(fabric_ui::Role::Button, "Save Format").step();
        until(&mut h, "the conflict again", &|h| h.query(fabric_ui::Role::Button, "Save Anyway").is_some());
        h.click(fabric_ui::Role::Button, "Save Anyway").step();
        until(&mut h, "saved anyway", &|_| tickets.borrow().format_note.as_ref().is_some_and(|n| n.1 == "success"));
        let saved: Format = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
        assert_eq!((saved.place.as_str(), tickets.borrow().format_read.place.as_str()), ("start", "start"));
    }

    /// A trailer and a template are chosen from those teams use, not typed.
    #[test]
    fn the_teams_trailer_and_template_are_chosen() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {});
        let tickets = std::rc::Rc::new(std::cell::RefCell::new(Tickets { format: Format { place: String::from("trailer"), ..Format::default() }, ..Tickets::default() }));
        let drawn = tickets.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().format_ui(ui, &app, &wake));
        h.set_size(fabric_ui::vec2(900.0, 600.0)).step();
        h.click(fabric_ui::Role::ComboBox, "Trailer").steps(2);
        h.click(fabric_ui::Role::ListBoxOption, "Fixes").step();
        assert_eq!(tickets.borrow().format.trailer, "Fixes");
        tickets.borrow_mut().format.place = String::from("template");
        h.step();
        h.click(fabric_ui::Role::ComboBox, "First line").steps(2);
        h.click(fabric_ui::Role::ListBoxOption, "{ref}: {message}").step();
        assert_eq!(tickets.borrow().format.template, "{ref}: {message}");
    }
}
