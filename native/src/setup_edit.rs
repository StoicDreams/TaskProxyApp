//! The Setup page's dialog for adding or editing a requirement (a child of `setup.rs`), made of choices: what kind it
//! is, a ready-made tool chosen from those Task Proxy knows (with its install steps), a variable chosen from the
//! project's and global ones, a file picked from the project's folders, a port chosen from those development servers
//! use, and the project's scripts that need it picked from its `.ps1` files. A program Task Proxy doesn't know is
//! the one typed. Saved with `setup_save`, as `.taskproxy/setup.json` the team shares.

use super::{Incoming, SetupPage};
use crate::pickers::{PathPicker, chip, chips, choose};
use fabric_ui::Ui;
use crate::layout::DialogForm;
use serde_json::json;
use taskproxy::services::setup_checks::{Requirement, Setup, known_tools};

/// The kinds of requirement, as offered.
pub const KINDS: [&str; 6] = ["A tool Task Proxy knows", "Another program", "A variable with a value", "A file", "A free port", "A PowerShell module"];

/// Each kind's icon, as offered.
const KIND_ICONS: [&str; 6] = ["toolbox", "terminal", "key", "file", "plug", "layers"];

/// A requirement as the dialog edits it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Editing {
    /// Which requirement it replaces; None for a new one.
    pub at: Option<usize>,
    /// The requirement as the dialog opened on it (None for a new one): requirements have no id, so it's found again
    /// as it was.
    pub was: Option<Requirement>,
    pub requirement: Requirement,
    /// An index of `KINDS`.
    pub kind: usize,
    /// The port as chosen or typed, and the arguments printing another program's version as typed.
    pub port: String,
    pub args: String,
}

/// `requirements` without `was` (found as it was, wherever it is now); None when it's gone or changed already.
pub fn without(requirements: &[Requirement], was: &Requirement) -> Option<Vec<Requirement>> {
    let at = crate::pickers::edited_at(requirements, Some(was), |_| "")?;
    let mut next = requirements.to_vec();
    next.remove(at);
    Some(next)
}

impl Editing {
    /// The dialog on `r`, at `at` in the list (None: a new one).
    pub fn of(at: Option<usize>, r: &Requirement) -> Editing {
        let kind = if !r.tool.is_empty() {
            0
        } else if !r.command.is_empty() {
            1
        } else if !r.variable.is_empty() {
            2
        } else if !r.file.is_empty() {
            3
        } else if r.port.is_some() {
            4
        } else if !r.module.is_empty() {
            5
        } else {
            0
        };
        Editing { at, was: at.map(|_| r.clone()), requirement: r.clone(), kind, port: r.port.map(|p| p.to_string()).unwrap_or_default(), args: r.args.join(" ") }
    }

    /// Where the requirement it edits is in `requirements` now (None: a new one, or gone or changed meanwhile).
    pub fn now_at(&self, requirements: &[Requirement]) -> Option<usize> {
        crate::pickers::edited_at(requirements, self.was.as_ref(), |_| "")
    }

    /// `requirements` with this one saved: in the place of the one it edits, wherever that is now, else added. Err
    /// says what's missing.
    pub fn saved_in(&self, requirements: &[Requirement]) -> Result<Vec<Requirement>, String> {
        Ok(crate::pickers::put(requirements, self.now_at(requirements), self.requirement()?))
    }

    /// The requirement saved: only what its kind uses kept. Err says what's missing.
    pub fn requirement(&self) -> Result<Requirement, String> {
        let r = &self.requirement;
        let mut out = Requirement { name: r.name.trim().to_string(), scripts: r.scripts.clone(), ..Requirement::default() };
        match self.kind {
            0 | 1 | 5 => {
                out.min = r.min.trim().to_string();
                out.max = r.max.trim().to_string();
                if self.kind == 5 {
                    out.module = r.module.trim().to_string();
                } else if self.kind == 0 {
                    out.tool = r.tool.clone();
                    // (Rust's toolchain, targets and components and .NET's workloads, as found in the project's files)
                    out.channel = r.channel.clone();
                    out.targets = r.targets.clone();
                    out.components = r.components.clone();
                    out.workloads = r.workloads.clone();
                } else {
                    out.command = r.command.trim().to_string();
                    out.args = self.args.split_whitespace().map(String::from).collect();
                    out.install = r.install.clone();
                }
            }
            2 => out.variable = r.variable.trim().to_string(),
            3 => out.file = r.file.trim().trim_start_matches("./").to_string(),
            _ => out.port = self.port.trim().parse::<u16>().ok().filter(|p| *p > 0),
        }
        let missing = match self.kind {
            0 => out.tool.is_empty().then_some("Choose the tool."),
            1 => (out.command.is_empty() || out.name.is_empty()).then_some("Give the program a name and its command."),
            2 => out.variable.is_empty().then_some("Choose the variable."),
            3 => out.file.is_empty().then_some("Choose the file."),
            5 => out.module.is_empty().then_some("Name the module."),
            _ => out.port.is_none().then_some("The port is a number from 1 to 65535."),
        };
        match missing {
            Some(why) => Err(why.to_string()),
            None => Ok(out),
        }
    }
}

/// What the dialog chooses from.
pub struct Form {
    file: PathPicker,
    scripts: PathPicker,
}

impl SetupPage {
    /// Opens the dialog on `r` (at `at`; None for a new one).
    pub(super) fn open_editor(&mut self, at: Option<usize>, r: &Requirement) {
        self.editing = Some(Editing::of(at, r));
        self.form = Some(Form { file: PathPicker::new(self.app.clone(), self.wake.clone()), scripts: PathPicker::new(self.app.clone(), self.wake.clone()).files_with(&[".ps1"]) });
    }

    /// Saves `requirements` (the dialogs build on them at once) against the setup file as read: one save at a time,
    /// a refusal kept as the conflict.
    pub(super) fn save(&mut self, requirements: Vec<Requirement>) {
        self.listed = requirements.clone();
        if let Some(next) = self.saves.save(requirements) {
            self.send(next);
        }
    }

    /// Sends a save: the requirements, the hash of the file they were made from, and whether to write over a newer.
    pub(super) fn send(&self, (requirements, base, force): (Vec<Requirement>, String, bool)) {
        let project = self.project.clone();
        self.call("setup_save", json!({ "setup": Setup { requirements }, "base": base, "force": force }), move |r| Incoming::Saved(project, r.map(|v| v.as_str().unwrap_or_default().to_string())));
    }

    /// The project's and global variables' names, for a variable requirement.
    fn variable_names(&self) -> Vec<String> {
        let (project, global) = taskproxy::shell_view::variable_values(&self.app);
        let mut names: Vec<String> = project.keys().chain(global.keys()).filter(|k| !k.starts_with('_') && !k.starts_with("app-") && !k.starts_with("session-")).cloned().collect();
        names.sort();
        names.dedup();
        names
    }

    /// The dialog, while a requirement is added or edited: its fields scrolling, Cancel (and Delete Requirement, asked
    /// first, when editing) at the left and Save Requirement at the right.
    pub(super) fn editor_ui(&mut self, ui: &mut Ui, requirements: &[Requirement]) {
        let Some(mut e) = self.editing.take() else { return };
        let Some(mut form) = self.form.take() else { return };
        let variables = self.variable_names();
        let tools = known_tools();
        let mut open = true;
        let made = e.requirement();
        let title = if e.at.is_some() { "Edit Requirement" } else { "Add Requirement" };
        let answer = DialogForm::new(title, &[crate::widgets::Action::icon("Save Requirement", "check", "success").enabled(made.is_ok())])
            .width(720.0)
            .danger(e.at.is_some().then(|| crate::widgets::Action::icon("Delete Requirement", "trash", "danger")))
            .hint(made.as_ref().err().map(String::as_str))
            .show(ui, &mut open, |ui| {
                crate::widgets::select_with(ui, "What the project needs", &mut e.kind, &KINDS, &KIND_ICONS, fabric_ui::TileSelect::default());
                ui.add_space(crate::layout::ROW_GAP);
                let r = &mut e.requirement;
                match e.kind {
                    0 => {
                        let names: Vec<&str> = tools.iter().map(|(_, n)| *n).collect();
                        let mut at = tools.iter().position(|(id, _)| *id == r.tool).unwrap_or(usize::MAX);
                        if at == usize::MAX {
                            at = 0;
                            r.tool = tools.first().map(|(id, _)| id.to_string()).unwrap_or_default();
                        }
                        if ui.combo("Tool", &mut at, &names).changed() {
                            r.tool = tools[at].0.to_string();
                        }
                        ui.small("Its version is read, and its install step offered for each system.");
                    }
                    1 => {
                        crate::widgets::text_field(ui, "Name", &mut r.name, "Terraform", false);
                        crate::widgets::text_field(ui, "Command", &mut r.command, "terraform", false);
                        crate::widgets::text_field(ui, "Arguments printing its version", &mut e.args, "--version", false);
                    }
                    2 => {
                        choose(ui, "Variable", "Choose one", &variables, &mut r.variable);
                        crate::widgets::text_field(ui, "Or a variable's name", &mut r.variable, "API_KEY", false);
                    }
                    3 => {
                        if !r.file.trim().is_empty() && chip(ui, "file", r.file.trim()) {
                            r.file.clear();
                        }
                        if let Some(picked) = form.file.ui(ui, "Find a file or folder", std::slice::from_ref(&r.file)) {
                            r.file = picked.path;
                        }
                        crate::widgets::text_field(ui, "Or one made later, by its path", &mut r.file, ".env", false);
                    }
                    5 => {
                        crate::widgets::text_field(ui, "Module", &mut r.module, "Pester", false);
                        ui.small("Checked with PowerShell, and installed for you alone with Install-Module.");
                    }
                    _ => {
                        let offered: Vec<String> = crate::pickers::PORTS.iter().map(u16::to_string).collect();
                        choose(ui, "Port", "Choose one", &offered, &mut e.port);
                        crate::widgets::text_field(ui, "Or another port", &mut e.port, "7000", false);
                    }
                }
                if e.kind <= 1 || e.kind == 5 {
                    ui.horizontal_wrapped(|ui| {
                        crate::widgets::text_field_above(ui, "Oldest version it takes", &mut r.min, "Any", false);
                        crate::widgets::text_field_above(ui, "Newest major it takes", &mut r.max, "Any", false);
                    });
                }
                if e.kind != 1 {
                    crate::widgets::text_field(ui, "Name shown (optional)", &mut r.name, "", false);
                }
                crate::layout::section(ui, "Scripts that need it", Some("One of these started while it's missing says so."), |_| {});
                if let Some(i) = chips(ui, "scripts", "file", &r.scripts, str::to_string) {
                    r.scripts.remove(i);
                }
                if let Some(picked) = form.scripts.ui(ui, "Find a script that needs it", &r.scripts) {
                    r.scripts.push(picked.path);
                }
            });
        // Delete: the dialog closes, and it's asked first
        if answer.danger {
            self.confirm_delete = e.was.clone();
            return;
        }
        let save = answer.pressed == Some(0);
        if save && let Ok(next) = e.saved_in(requirements) {
            self.save(next);
        }
        if open && answer.stays_open() && !save {
            self.editing = Some(e);
            self.form = Some(form);
        }
    }

    /// Asks before deleting the requirement asked to be (from its Edit dialog).
    pub(super) fn delete_ui(&mut self, ui: &mut Ui, requirements: &[Requirement]) {
        let Some(r) = self.confirm_delete.clone() else { return };
        let mut open = true;
        let name = if r.name.is_empty() { known_tools().iter().find(|(id, _)| *id == r.tool).map(|(_, n)| n.to_string()).unwrap_or_else(|| String::from("this requirement")) } else { r.name.clone() };
        if let Some(yes) = ui.confirm_dialog(&mut open, "Delete Requirement", &format!("Delete {name} from the project's setup? Nothing on this computer changes."), "Delete", "Cancel") {
            if yes && let Some(next) = without(requirements, &r) {
                self.save(next);
            }
            self.confirm_delete = None;
        } else if !open {
            self.confirm_delete = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dialog_reads_a_requirement_and_keeps_only_what_its_kind_uses() {
        let tool = Requirement { tool: String::from("node"), min: String::from("22"), scripts: vec![String::from("scripts/Build.ps1")], ..Requirement::default() };
        let e = Editing::of(Some(0), &tool);
        assert_eq!(e.kind, 0);
        assert_eq!(e.requirement(), Ok(tool.clone()));
        // Changed to a variable: the tool's left out
        let variable = Editing { kind: 2, requirement: Requirement { variable: String::from("API_KEY"), ..tool.clone() }, ..e.clone() };
        assert_eq!(variable.requirement().map(|r| (r.tool, r.variable, r.min)), Ok((String::new(), String::from("API_KEY"), String::new())));
        let program = Editing::of(None, &Requirement { name: String::from("Terraform"), command: String::from("terraform"), args: vec![String::from("-v")], ..Requirement::default() });
        assert_eq!((program.kind, program.args.as_str()), (1, "-v"));
        assert!(Editing { kind: 4, port: String::from("nope"), ..e }.requirement().is_err());
    }

    /// A module, and Rust's targets found in the project's files, are kept when the dialog saves them.
    #[test]
    fn the_dialog_keeps_a_module_and_a_toolchains_targets() {
        let module = Requirement { module: String::from("Pester"), min: String::from("5.5"), ..Requirement::default() };
        let e = Editing::of(Some(0), &module);
        assert_eq!((e.kind, e.requirement()), (5, Ok(module)));
        let rust = Requirement { tool: String::from("rust"), channel: String::from("nightly"), targets: vec![String::from("wasm32-unknown-unknown")], components: vec![String::from("clippy")], ..Requirement::default() };
        assert_eq!(Editing::of(Some(0), &rust).requirement(), Ok(rust));
        assert!(Editing { kind: 5, ..Editing::of(None, &Requirement::default()) }.requirement().is_err());
    }

    /// A requirement edited replaces itself even when the list changed while its dialog was open, never the one now
    /// at the place it had then.
    #[test]
    fn an_edited_requirement_replaces_itself_though_the_list_changed_meanwhile() {
        let tool = |t: &str| Requirement { tool: t.into(), ..Requirement::default() };
        let then = [tool("node"), tool("dotnet")];
        let mut e = Editing::of(Some(1), &then[1]);
        e.requirement.min = String::from("9");
        // A pull put "git" first since
        let now = vec![tool("git"), tool("node"), tool("dotnet")];
        let saved = e.saved_in(&now).unwrap();
        assert_eq!(saved.iter().map(|r| (r.tool.as_str(), r.min.as_str())).collect::<Vec<_>>(), [("git", ""), ("node", ""), ("dotnet", "9")]);
        assert_eq!(e.now_at(&now), Some(2));
        // Delete, asked about while a pull put "git" first: the requirement asked about goes
        let kept = without(&now, &then[1]).unwrap();
        assert_eq!(kept.iter().map(|r| r.tool.as_str()).collect::<Vec<_>>(), ["git", "node"]);
        assert_eq!(without(&now[..2], &then[1]), None, "gone already: nothing deleted");
        assert_eq!(e.saved_in(&now[..2]).unwrap().len(), 3, "removed meanwhile: kept as a new one");
    }
}
