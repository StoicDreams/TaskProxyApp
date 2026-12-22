//! Parts' dialog for adding or editing a part (a child of `parts.rs`): its name, group and description, then its
//! code, docs, scripts, logs and tickets, each chosen from the project's own data rather than typed. Code is found
//! among the project's files and folders, docs among its pages by title and nav folder, and scripts among its `.ps1`
//! files, with the shared pickers (`pickers.rs`); a log search is built from the fields and values the log index knows (`logs_query`) with a live
//! count, a ticket search shows the open tickets it finds (`tickets_list`), and ticket links are the ticket plugins'
//! pages or the app's screens. A code folder chosen offers its name, the scripts inside it and the pages naming it
//! (`parts_suggest`), each added with a click of its own, never by itself. A pattern, a raw log search or a web
//! address can still be typed.

use super::{Incoming, PartsPage, id_for};
use crate::pickers::{Ask, PagePicker, PageChoice, PathPicker, chips};
use fabric_ui::Color;
use fabric_ui::Ui;
use crate::layout::DialogForm;
use serde_json::{Value, json};
use taskproxy::services::parts::{Part, PartLink, Parts};

/// The most values of a log field offered.
const VALUES_SHOWN: usize = 12;

/// An answer for the dialog, by what it was asked with.
pub(super) enum Reply {
    Suggest(String, Result<Value, String>),
    LogInfo(String, Result<Value, String>),
    LogValues(String, Result<Value, String>),
    LogCount(String, Result<Value, String>),
    Tickets(String, Result<Value, String>),
    Links(Result<Value, String>),
}

/// What a code folder chosen suggests that the part hasn't yet.
pub struct Suggestions {
    pub folder: String,
    /// A name from the folder's, when the part has another.
    pub name: Option<String>,
    pub scripts: Vec<String>,
    /// Pages naming it: route and title.
    pub docs: Vec<(String, String)>,
}

/// The part being added or edited, and what the dialog has found to choose from.
pub struct Editing {
    /// Which dialog this is, so an answer for one closed since is left out.
    pub serial: u64,
    /// Whether it edits a part (its place in the list when opened); None for a new one.
    pub at: Option<usize>,
    /// The part as the dialog opened on it (None for a new one): it's found again by its id, or as it was, since the
    /// list may have changed meanwhile.
    pub was: Option<Part>,
    pub part: Part,
    /// The pickers of its code, its scripts and its docs.
    pub code: PathPicker,
    /// A pattern typed for its code.
    pub code_pattern: String,
    pub scripts: PathPicker,
    pub docs: PagePicker,
    /// The log source and field whose values are offered ("" source: every indexed one).
    pub log_source: String,
    pub log_field: String,
    pub link_name: String,
    pub link_to: String,
    /// The code folder whose suggestions show.
    pub suggest_folder: Option<String>,
    pub saving: bool,
    pub error: Option<String>,
    suggest: Ask,
    log_info: Ask,
    /// How many times the log index's sources and fields were asked, and when last: the index may still be reading
    /// when the dialog opens, so an answer with no fields is asked again.
    log_info_round: u32,
    log_info_at: Option<std::time::Instant>,
    log_values: Ask,
    log_count: Ask,
    tickets: Ask,
    links: Ask,
}

/// A log search's term for `field` holding exactly `value`: Logs' own, so both drill in alike.
pub fn log_term(field: &str, value: &str) -> String {
    crate::logs::reports::term(field, value)
}

/// `search` with `term` added, unless it has it already.
pub fn with_term(search: &str, term: &str) -> String {
    if search.split_whitespace().any(|w| w == term) {
        return search.to_string();
    }
    let search = search.trim();
    if search.is_empty() { term.to_string() } else { format!("{search} {term}") }
}

/// The ticket links offered: the pages of the plugins that give tickets (`plugin_list`'s answer), then the app's
/// screens, each as (name, route).
pub fn link_choices(plugins: &Value) -> Vec<(String, String)> {
    let ticket_plugins: Vec<Value> = plugins.as_array().into_iter().flatten().filter(|p| p["manifest"]["contributes"].as_array().is_some_and(|c| c.iter().any(|c| c == "tickets"))).cloned().collect();
    let mut out: Vec<(String, String)> = Vec::new();
    for plugin in crate::plugin_page::plugin_nav(&Value::Array(ticket_plugins)) {
        for page in &plugin.children {
            if let Some(url) = &page.url {
                out.push((format!("{}: {}", plugin.name, page.name), url.clone()));
            }
        }
    }
    out.extend(crate::shell::PROJECT_LINKS.iter().map(|(name, path, _)| (format!("Task Proxy: {name}"), path.to_string())));
    out
}

/// How often the log index's fields are asked again while it has none.
const LOG_INFO_AGAIN: std::time::Duration = std::time::Duration::from_secs(1);

/// A section's heading and its hint, in muted text under it.
fn section(ui: &mut Ui, title: &str, hint: &str) {
    ui.add_space(10.0);
    crate::widgets::strong(ui, title);
    if !hint.is_empty() {
        ui.small(hint);
    }
}

/// `parts` with `part` saved, trimmed: in the place of the one the dialog opened on (`was`), wherever that is now,
/// else added (a new one given an id first); and whether it was added.
pub fn placed(parts: &Parts, was: Option<&Part>, mut part: Part) -> (Parts, bool) {
    part.name = part.name.trim().to_string();
    part.group = part.group.trim().to_string();
    part.description = part.description.trim().to_string();
    part.logs = part.logs.trim().to_string();
    part.ticket_search = part.ticket_search.trim().to_string();
    if part.id.is_empty() {
        part.id = id_for(&part.name, parts);
    }
    let at = crate::pickers::edited_at(&parts.parts, was, |p| p.id.as_str());
    let next = Parts { parts: crate::pickers::put(&parts.parts, at, part) };
    (next, at.is_none())
}

impl Editing {
    pub fn new(serial: u64, at: Option<usize>, part: Part, app: &taskproxy::app::AppCtx, wake: &std::sync::Arc<dyn Fn() + Send + Sync>) -> Editing {
        Editing {
            serial,
            at,
            was: at.map(|_| part.clone()),
            part,
            code: PathPicker::new(app.clone(), wake.clone()),
            code_pattern: String::new(),
            scripts: PathPicker::new(app.clone(), wake.clone()).files_with(&[".ps1"]).many(),
            docs: PagePicker::default(),
            log_source: String::new(),
            log_field: String::new(),
            link_name: String::new(),
            link_to: String::new(),
            suggest_folder: None,
            saving: false,
            error: None,
            suggest: Ask::default(),
            log_info: Ask::default(),
            log_info_round: 0,
            log_info_at: None,
            log_values: Ask::default(),
            log_count: Ask::default(),
            tickets: Ask::default(),
            links: Ask::default(),
        }
    }

    pub(super) fn receive(&mut self, reply: Reply) {
        match reply {
            Reply::Suggest(key, r) => self.suggest.answer(key, r),
            Reply::LogInfo(key, r) => self.log_info.answer(key, r),
            Reply::LogValues(key, r) => self.log_values.answer(key, r),
            Reply::LogCount(key, r) => self.log_count.answer(key, r),
            Reply::Tickets(key, r) => self.tickets.answer(key, r),
            Reply::Links(r) => self.links.answer(String::new(), r),
        }
    }

    /// Adds code path `path`; a folder's suggestions are asked for.
    fn add_code(&mut self, path: &str, folder: bool) {
        let path = path.trim().to_string();
        if !path.is_empty() && !self.part.code.contains(&path) {
            self.part.code.push(path.clone());
        }
        if folder {
            self.suggest_folder = Some(path);
        }
    }

    /// The suggestions of the folder chosen last that aren't in the part yet.
    pub fn suggestions(&self) -> Option<Suggestions> {
        let folder = self.suggest_folder.clone()?;
        let got = self.suggest.of(&folder)?.as_ref().ok()?;
        let name = got["name"].as_str().filter(|n| !n.is_empty() && self.part.name.trim() != *n).map(String::from);
        let scripts: Vec<String> = got["scripts"].as_array().into_iter().flatten().filter_map(Value::as_str).filter(|s| !self.part.scripts.iter().any(|p| p == s)).map(String::from).collect();
        let docs: Vec<(String, String)> = got["docs"].as_array().into_iter().flatten().filter_map(|d| Some((d["route"].as_str()?.to_string(), d["title"].as_str().unwrap_or_default().to_string()))).filter(|(route, _)| !self.part.docs.contains(route)).collect();
        (name.is_some() || !scripts.is_empty() || !docs.is_empty()).then_some(Suggestions { folder, name, scripts, docs })
    }

    /// Everything in the form: About, Code, Docs, Scripts, Logs and Tickets.
    fn form_ui(&mut self, ui: &mut Ui, app: &taskproxy::app::AppCtx, groups: &[String], pages: &[PageChoice]) {
        self.about_ui(ui, app, groups);
        self.code_ui(ui);
        self.suggestions_ui(ui);
        self.docs_ui(ui, pages);
        self.scripts_ui(ui);
        self.logs_ui(ui);
        self.tickets_ui(ui);
    }

    fn about_ui(&mut self, ui: &mut Ui, app: &taskproxy::app::AppCtx, groups: &[String]) {
        crate::widgets::strong(ui, "About");
        crate::widgets::text_field(ui, "Name", &mut self.part.name, "Contact form", false);
        crate::widgets::text_field(ui, "Group", &mut self.part.group, "Apps, Forms…", false);
        let others: Vec<&String> = groups.iter().filter(|g| **g != self.part.group.trim()).collect();
        if !others.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.small("Groups in use:");
                for g in others {
                    if ui.push_id(("group", g.as_str()), |ui| ui.selectable(false, g)).clicked() {
                        self.part.group = g.clone();
                    }
                }
            });
        }
        ui.label("Description");
        // (Files dropped in go into the project, in a folder named by the part)
        let context = format!("part-{}", if self.part.id.is_empty() { "new" } else { self.part.id.as_str() });
        crate::layout::markdown_editor(ui, app, "part-description", &mut self.part.description, crate::layout::MarkdownEditor::new("What it is, what it's for", 4).files(&context));
    }

    fn code_ui(&mut self, ui: &mut Ui) {
        section(ui, "Code", "Its files and folders: choose them from the project's, or type a pattern such as site/forms/contact*.");
        if let Some(i) = chips(ui, "code", "code", &self.part.code, str::to_string) {
            let gone = self.part.code.remove(i);
            if self.suggest_folder.as_deref() == Some(gone.as_str()) {
                self.suggest_folder = None;
            }
        }
        for picked in self.code.ui(ui, "Choose a File or Folder", &self.part.code) {
            self.add_code(&picked.path, picked.folder);
        }
        crate::widgets::text_field(ui, "Or a pattern", &mut self.code_pattern, "site/forms/contact*", false);
        let typed = self.code_pattern.trim().replace('\\', "/");
        if !typed.is_empty() && !self.part.code.contains(&typed) && crate::widgets::icon_button(ui, "plus", &format!("Add “{typed}”"), "secondary").clicked() {
            self.add_code(&typed, false);
            self.code_pattern.clear();
        }
    }

    fn suggestions_ui(&mut self, ui: &mut Ui) {
        let Some(Suggestions { folder, name, scripts, docs }) = self.suggestions() else { return };
        ui.add_space(6.0);
        let accent = crate::widgets::color(ui, "info");
        crate::widgets::bordered(ui, Color::TRANSPARENT, accent, |ui| {
            ui.horizontal(|ui| {
                crate::widgets::strong(ui, &format!("Suggested from {folder}"));
                ui.add_space((ui.available_width() - ui.theme().row_height).max(0.0));
                if crate::widgets::icon_only_button(ui, "xmark", "Dismiss the suggestions", "secondary").clicked() {
                    self.suggest_folder = None;
                }
            });
            ui.small("Add what fits, one at a time.");
            ui.horizontal_wrapped(|ui| {
                if let Some(name) = name
                    && crate::widgets::icon_button(ui, "lightbulb", &format!("Name it {name}"), "info").clicked()
                {
                    self.part.name = name;
                }
                for s in scripts {
                    if ui.push_id(("suggest-script", s.as_str()), |ui| crate::widgets::icon_button(ui, "terminal", &format!("Add script {s}"), "info")).clicked() {
                        self.part.scripts.push(s);
                    }
                }
                for (route, title) in docs {
                    if ui.push_id(("suggest-doc", route.as_str()), |ui| crate::widgets::icon_button(ui, "book", &format!("Add page {title}"), "info")).clicked() {
                        self.part.docs.push(route);
                    }
                }
            });
        });
    }

    fn docs_ui(&mut self, ui: &mut Ui, pages: &[PageChoice]) {
        section(ui, "Docs", "The project's pages about it.");
        let title_of = |route: &str| pages.iter().find(|p| p.route == route).map(|p| p.title.clone()).unwrap_or_else(|| route.to_string());
        if let Some(i) = chips(ui, "doc", "book", &self.part.docs, title_of) {
            self.part.docs.remove(i);
        }
        if let Some(route) = self.docs.ui(ui, "Find pages", pages, &self.part.docs) {
            self.part.docs.push(route);
        }
    }

    fn scripts_ui(&mut self, ui: &mut Ui) {
        section(ui, "Scripts", "The project's PowerShell scripts it's run with, each a button in its view.");
        if let Some(i) = chips(ui, "script", "terminal", &self.part.scripts, str::to_string) {
            self.part.scripts.remove(i);
        }
        for picked in self.scripts.ui(ui, "Choose Scripts", &self.part.scripts) {
            self.part.scripts.push(picked.path);
        }
    }

    fn logs_ui(&mut self, ui: &mut Ui) {
        section(ui, "Logs", "How its entries are found in the indexed logs: pick a field's value below, or type a search such as form=contact.");
        crate::widgets::text_field(ui, "Log search", &mut self.part.logs, "form=contact", false);
        let search = self.part.logs.trim().to_string();
        if !search.is_empty() {
            match self.log_count.of(&search) {
                None => ui.small("Counting…"),
                Some(Err(err)) => ui.small(err),
                Some(Ok(v)) => {
                    let n = v["total"].as_u64().unwrap_or(0);
                    ui.small(&format!("{} indexed entr{} match{}", fabric_ui::widgets::chart_number(n as f64), if n == 1 { "y" } else { "ies" }, if n == 1 { "es" } else { "" }))
                }
            };
        }
        let Some(info) = self.log_info.last().and_then(|r| r.as_ref().ok()).cloned() else {
            ui.small("Reading the log index…");
            return;
        };
        let sources: Vec<(String, String)> = info["sources"].as_array().into_iter().flatten().filter_map(|s| Some((s["source"].as_str()?.to_string(), s["name"].as_str().unwrap_or_default().to_string()))).collect();
        if sources.is_empty() && self.log_source.is_empty() {
            ui.small("No logs are indexed yet: mark a source Index for searches and reports on the Logs page. A search can still be typed.");
            return;
        }
        let fields: Vec<String> = info["fields"].as_array().into_iter().flatten().filter_map(Value::as_str).map(String::from).collect();
        ui.horizontal_wrapped(|ui| {
            let mut names: Vec<&str> = vec!["All sources"];
            names.extend(sources.iter().map(|(_, n)| n.as_str()));
            let mut at = if self.log_source.is_empty() { 0 } else { sources.iter().position(|(id, _)| *id == self.log_source).map_or(usize::MAX, |i| i + 1) };
            if ui.combo("Source", &mut at, &names).changed() {
                self.log_source = if at == 0 { String::new() } else { sources.get(at - 1).map(|(id, _)| id.clone()).unwrap_or_default() };
            }
            let names: Vec<&str> = fields.iter().map(String::as_str).collect();
            let mut at = fields.iter().position(|f| *f == self.log_field).unwrap_or(usize::MAX);
            if !fields.is_empty() && ui.combo("Field", &mut at, &names).changed() {
                self.log_field = fields.get(at).cloned().unwrap_or_default();
            }
        });
        if fields.is_empty() {
            ui.small("The entries indexed have no fields; type words to find in them.");
            return;
        }
        if self.log_field.is_empty() {
            ui.small("Choose a field to see its values.");
            return;
        }
        let key = format!("{}|{}", self.log_source, self.log_field);
        match self.log_values.of(&key) {
            None => {
                ui.small("Reading its values…");
            }
            Some(Err(err)) => {
                ui.small(&err.clone());
            }
            Some(Ok(v)) => {
                let values: Vec<(String, u64)> = v["groups"].as_array().into_iter().flatten().filter_map(|g| Some((g["key"].as_str()?.to_string(), g["count"].as_u64().unwrap_or(0)))).filter(|(k, _)| k != "(none)").take(VALUES_SHOWN).collect();
                let mut add = None;
                ui.horizontal_wrapped(|ui| {
                    for (value, count) in &values {
                        let term = log_term(&self.log_field, value);
                        if ui.push_id(("value", value.as_str()), |ui| crate::widgets::icon_button(ui, "plus", &format!("{term} ({count})"), "secondary")).clicked() {
                            add = Some(term);
                        }
                    }
                });
                if values.is_empty() {
                    ui.small("No values of it are indexed.");
                }
                if let Some(term) = add {
                    self.part.logs = with_term(&self.part.logs, &term);
                }
            }
        }
    }

    fn tickets_ui(&mut self, ui: &mut Ui) {
        section(ui, "Tickets", "Its open tickets: a search of the ticket plugins (everyone's tickets), listed in its view.");
        crate::widgets::text_field(ui, "Ticket search", &mut self.part.ticket_search, "checkout", false);
        let search = self.part.ticket_search.trim().to_string();
        if !search.is_empty() {
            match self.tickets.of(&search) {
                None => {
                    ui.small("Asking the ticket plugins…");
                }
                Some(Err(err)) => {
                    ui.small(&err.clone());
                }
                Some(Ok(list)) => {
                    let list = list.as_array().cloned().unwrap_or_default();
                    if list.is_empty() {
                        ui.small("No open tickets match, or no ticket plugin is set up here.");
                    }
                    for t in list.iter().take(5) {
                        match t["error"].as_str() {
                            Some(err) => ui.small(&format!("{}: {err}", t["name"].as_str().unwrap_or_default())),
                            None => ui.small(&format!("{} {}", t["reference"].as_str().or(t["key"].as_str()).unwrap_or_default(), t["title"].as_str().unwrap_or_default())),
                        };
                    }
                    if list.len() > 5 {
                        ui.small(&format!("and {} more", list.len() - 5));
                    }
                }
            }
        }
        ui.add_space(4.0);
        ui.small("Links to its tickets: a ticket plugin's page, a screen of the app, or a web address.");
        let shown: Vec<String> = self.part.tickets.iter().map(|l| format!("{} → {}", l.name, l.to)).collect();
        if let Some(i) = chips(ui, "link", "ticket", &shown, str::to_string) {
            self.part.tickets.remove(i);
        }
        let choices = self.links.last().and_then(|r| r.as_ref().ok()).map(link_choices).unwrap_or_default();
        let open: Vec<&(String, String)> = choices.iter().filter(|(_, to)| !self.part.tickets.iter().any(|l| l.to == *to)).collect();
        if !open.is_empty() {
            let names: Vec<&str> = open.iter().map(|(n, _)| n.as_str()).collect();
            let mut at = usize::MAX;
            if ui.combo("Add a link", &mut at, &names).changed()
                && let Some((name, to)) = open.get(at)
            {
                self.part.tickets.push(PartLink { name: name.clone(), to: to.clone() });
            }
        }
        crate::widgets::text_field(ui, "Link name", &mut self.link_name, "Shop board", false);
        crate::widgets::text_field(ui, "Web address", &mut self.link_to, "https://", false);
        let to = self.link_to.trim().to_string();
        let ok = to.starts_with("https://") || to.starts_with("http://") || to.starts_with('/');
        let (_, pressed) = crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon("Add Link", "link", "secondary").enabled(ok)]);
        if pressed[0].clicked() && ok {
            let name = if self.link_name.trim().is_empty() { to.clone() } else { self.link_name.trim().to_string() };
            self.part.tickets.push(PartLink { name, to });
            self.link_name.clear();
            self.link_to.clear();
        }
    }
}

impl PartsPage {
    fn edit_call(&self, serial: u64, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Reply + Send + 'static) {
        self.call(name, args, move |r| Incoming::Edit(serial, then(r)));
    }

    /// Asks for what the form shows that's changed since it was asked.
    fn ask_for(&self, e: &mut Editing) {
        let serial = e.serial;
        if let Some(folder) = e.suggest_folder.clone()
            && e.suggest.start(&folder)
        {
            self.edit_call(serial, "parts_suggest", json!({ "folder": folder.clone() }), move |r| Reply::Suggest(folder, r));
        }
        let sources: Vec<String> = if e.log_source.is_empty() { Vec::new() } else { vec![e.log_source.clone()] };
        // (Asked again while the index has no fields yet: it may still be reading the logs)
        if e.log_info.last().is_some_and(|r| r.as_ref().is_ok_and(|info| info["fields"].as_array().is_none_or(Vec::is_empty))) && e.log_info_at.is_some_and(|at| at.elapsed() >= LOG_INFO_AGAIN) {
            e.log_info_round += 1;
        }
        let key = format!("{}#{}", e.log_source, e.log_info_round);
        if e.log_info.start(&key) {
            e.log_info_at = Some(std::time::Instant::now());
            self.edit_call(serial, "logs_query", json!({ "query": { "search": "", "sources": sources.clone(), "limit": 0 } }), move |r| Reply::LogInfo(key, r));
        }
        if !e.log_field.is_empty() {
            let key = format!("{}|{}", e.log_source, e.log_field);
            if e.log_values.start(&key) {
                self.edit_call(serial, "logs_query", json!({ "query": { "search": "", "sources": sources, "group": e.log_field.clone(), "limit": 0 } }), move |r| Reply::LogValues(key, r));
            }
        }
        let logs = e.part.logs.trim().to_string();
        if !logs.is_empty() && e.log_count.start(&logs) {
            self.edit_call(serial, "logs_query", json!({ "query": { "search": logs.clone(), "limit": 0 } }), move |r| Reply::LogCount(logs, r));
        }
        let tickets = e.part.ticket_search.trim().to_string();
        if !tickets.is_empty() && e.tickets.start(&tickets) {
            self.edit_call(serial, "tickets_list", json!({ "search": tickets.clone(), "everyone": true }), move |r| Reply::Tickets(tickets, r));
        }
        if e.links.start("") {
            self.edit_call(serial, "plugin_list", json!({}), Reply::Links);
        }
    }

    /// Opens the dialog on `part` (at `at` in the list; None for a new one).
    pub(super) fn start_editing(&mut self, at: Option<usize>, part: Part) {
        self.edit_serial += 1;
        self.editing = Some(Editing::new(self.edit_serial, at, part, &self.app, &self.wake));
    }

    /// The dialog, while a part is added or edited: its form scrolling in what the window has room for, Cancel (and
    /// Delete Part, asked first, when editing) and Save Part always below it.
    pub(super) fn editor_ui(&mut self, ui: &mut Ui, parts: &Parts) {
        let Some(mut e) = self.editing.take() else { return };
        self.ask_for(&mut e);
        if e.log_info.last().is_some_and(|r| r.as_ref().is_ok_and(|info| info["fields"].as_array().is_none_or(Vec::is_empty))) {
            ui.ctx().request_repaint_after(LOG_INFO_AGAIN.as_secs_f64());
        }
        let pages = crate::pickers::project_pages(&self.app);
        let mut groups: Vec<String> = parts.parts.iter().map(|p| p.group.trim().to_string()).filter(|g| !g.is_empty()).collect();
        groups.sort_by_key(|g| g.to_lowercase());
        groups.dedup();
        let title = if e.at.is_some() { "Edit Part" } else { "Add Part" };
        let ready = !e.part.name.trim().is_empty() && !e.saving;
        let error = e.error.clone();
        let mut open = true;
        let delete = e.at.is_some().then(|| crate::widgets::Action::icon("Delete Part", "trash", "danger"));
        let answer = DialogForm::new(title, &[crate::widgets::Action::icon("Save Part", "check", "success").enabled(ready)])
            .width(760.0)
            .danger(delete)
            .alert(error.as_deref().map(|err| (err, "danger")))
            .hint(e.part.name.trim().is_empty().then_some("Give it a name to save it."))
            .show(ui, &mut open, |ui| e.form_ui(ui, &self.app, &groups, &pages));
        if answer.alert_closed {
            e.error = None;
        }
        // Delete: the dialog closes, and it's asked first
        if answer.danger {
            self.confirm_delete = crate::pickers::edited_at(&parts.parts, e.was.as_ref(), |p| p.id.as_str()).map(|at| parts.parts[at].id.clone());
            return;
        }
        let (save, cancel) = (answer.pressed == Some(0), !answer.stays_open());
        if save {
            let (next, added) = placed(parts, e.was.as_ref(), e.part.clone());
            // (A part added opens, to see it)
            if added && let Some(part) = next.parts.last() {
                self.choose(Some(part.id.clone()));
            }
            e.saving = true;
            e.error = None;
            self.save(next);
        }
        if open && !cancel {
            self.editing = Some(e);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A part edited replaces itself even when the list changed while its dialog was open, never the part now at the
    /// place it had then.
    #[test]
    fn an_edited_part_replaces_itself_though_the_list_changed_meanwhile() {
        let named = |id: &str, name: &str| Part { id: id.into(), name: name.into(), ..Part::default() };
        let was = named("cart", "Cart");
        // Opened on "cart" at 1; a pull put "login" first since
        let now = Parts { parts: vec![named("login", "Login"), named("home", "Home"), was.clone()] };
        let (saved, added) = placed(&now, Some(&was), named("cart", " Basket "));
        assert_eq!(saved.parts.iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["Login", "Home", "Basket"]);
        assert!(!added);
        // Removed meanwhile: kept as a new one; a new one gets an id
        let (kept, added) = placed(&Parts { parts: now.parts[..2].to_vec() }, Some(&was), named("cart", "Basket"));
        assert_eq!((kept.parts.len(), added), (3, true));
        let (made, _) = placed(&now, None, named("", "Home"));
        assert_eq!(made.parts[3].id, "home-2");
    }

    #[test]
    fn a_log_value_chosen_is_added_to_the_search_once() {
        assert_eq!(log_term("form", "contact"), "form=contact");
        assert_eq!(log_term("user", "Pat Lee"), "user=\"Pat Lee\"");
        // (Logs' own term, so a value with quotes drills in as it does from Logs' counts: its quotes written twice)
        assert_eq!(log_term("msg", r#"said "hi" there"#), r#"msg="said ""hi"" there""#);
        assert_eq!(with_term("", "form=contact"), "form=contact");
        assert_eq!(with_term("app:shop ", "form=contact"), "app:shop form=contact");
        assert_eq!(with_term("form=contact", "form=contact"), "form=contact");
    }

    #[test]
    fn ticket_links_offered_are_the_ticket_plugins_pages_then_the_apps_screens() {
        let plugin = |id: &str, contributes: Value| json!({ "enabled": true, "configured": true, "manifest": { "id": id, "name": id.to_uppercase(), "contributes": contributes, "pages": [{ "id": "search", "name": "Search" }, { "id": "create", "name": "Create", "hidden": true }] } });
        let offered = link_choices(&json!([plugin("jira", json!(["tickets"])), plugin("docs", json!([]))]));
        assert_eq!(offered[0], (String::from("JIRA: Search"), String::from("/plugin/jira/search")));
        assert!(!offered.iter().any(|(_, to)| to.starts_with("/plugin/docs")), "only plugins giving tickets");
        assert!(offered.iter().any(|(name, to)| name == "Task Proxy: Logs" && to == "/logs"));
    }
}
