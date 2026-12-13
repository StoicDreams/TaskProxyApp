//! The Setup page's part of the **AI Guide**, a tab of Tools (a child of `setup.rs`): building the requirements asks `setup_suggest` (AI reading the project's
//! manifests, CI workflows, scripts and README, secrets masked), then shows what it proposes in a dialog: each new or
//! changed requirement checked, with its kind, name, versions, why and from which file, and what a changed one
//! changes; those listed now that AI didn't find, unchecked, to remove. Apply saves the checked ones with
//! `setup_save` and checks again; Cancel leaves everything as it was. Nothing is saved without the dialog. The same
//! dialog shows what **Detect Requirements** found in the project's files without AI (`setup_detect`).

use super::{Incoming, SetupPage};
use crate::layout::DialogForm;
use fabric_ui::Ui;
use serde_json::{Value, json};
use taskproxy::services::setup_suggest::{Proposal, Status, applied};

/// The AI Guide's action building the requirements: its id, and what's shown while it works.
pub const BUILD: &str = "build";
pub const UPDATING: &str = "AI is reading the project's files for its requirements…";
/// The dialog's title.
pub const TITLE: &str = "Update Setup with AI";
/// Its title for what was found in the project's files.
pub const DETECTED_TITLE: &str = "Detected Requirements";

/// What AI proposed, and which of it is chosen.
pub struct Proposing {
    /// The project it was asked for.
    pub project: String,
    pub proposal: Proposal,
    /// For each of `proposal.items`: chosen (new and changed ones start chosen).
    pub take: Vec<bool>,
    /// For each of `proposal.not_found`: chosen to remove (none start chosen).
    pub remove: Vec<bool>,
    /// Found in the project's files without AI (Detect Requirements), rather than proposed by AI.
    pub from_files: bool,
}

impl Proposing {
    pub fn of(project: String, proposal: Proposal) -> Proposing {
        let take = proposal.items.iter().map(|i| i.status != Status::Unchanged).collect();
        let remove = vec![false; proposal.not_found.len()];
        Proposing { project, proposal, take, remove, from_files: false }
    }

    /// What Detect Requirements found in the project's files, chosen as AI's proposals are.
    pub fn found(project: String, proposal: Proposal) -> Proposing {
        Proposing { from_files: true, ..Proposing::of(project, proposal) }
    }

    /// How many requirements it adds or changes.
    pub fn offered(proposal: &Proposal) -> usize {
        proposal.items.iter().filter(|i| i.status != Status::Unchanged).count()
    }

    /// Whether anything chosen would change the requirements.
    pub fn changes_anything(&self) -> bool {
        self.proposal.items.iter().zip(&self.take).any(|(i, t)| *t && i.status != Status::Unchanged) || self.remove.iter().any(|r| *r)
    }
}

impl SetupPage {
    /// What the AI Guide (a tab of Tools) offers on this page: (id, label, one line on what it does). Nothing while no
    /// project is open.
    pub fn guide_actions(&self) -> Vec<(&'static str, String, String)> {
        if self.project.is_none() {
            return Vec::new();
        }
        vec![(BUILD, String::from("Build the requirements from the project"), String::from("AI reads the project's manifests, CI workflows, scripts and README, and proposes the requirements to add or change, saved only as you choose."))]
    }

    /// Runs one of `guide_actions` by its id.
    pub fn guide_run(&mut self, id: &str) {
        if id == BUILD {
            self.guide_build_requirements();
        }
    }

    /// Asks AI what the project needs, then shows what it proposes in the dialog (or what went wrong on the page).
    /// While it's asking, a second ask does nothing.
    pub fn guide_build_requirements(&mut self) {
        // (Called from the header, maybe before this page drew this frame: the open project read first)
        self.load();
        let Some(project) = self.project.clone() else { return };
        if self.suggesting {
            return;
        }
        if !crate::ai::is_on(&self.app, "setup") {
            self.note = Some((String::from(taskproxy::services::setup_suggest::SETUP_OFF), "warning"));
            return;
        }
        self.suggesting = true;
        self.note = None;
        self.call("setup_suggest", json!({}), move |r| Incoming::Suggested(project, r));
    }

    /// AI's answer: the dialog opens on it, or what went wrong is said by the button.
    pub(super) fn suggested(&mut self, project: String, result: Result<Value, String>) {
        if self.project.as_deref() != Some(project.as_str()) {
            return;
        }
        self.suggesting = false;
        match result.and_then(|v| serde_json::from_value::<Proposal>(v).map_err(|err| err.to_string())) {
            Ok(proposal) => self.proposing = Some(Proposing::of(project, proposal)),
            Err(err) => self.note = Some((format!("Building the requirements with AI didn't work: {err}"), "danger")),
        }
    }

    /// The dialog, while there's a proposal: its rows to choose from, Cancel at the left and Apply at the right.
    pub(super) fn proposal_ui(&mut self, ui: &mut Ui) {
        let Some(mut p) = self.proposing.take() else { return };
        let mut open = true;
        let offered: Vec<usize> = (0..p.proposal.items.len()).filter(|i| p.proposal.items[*i].status != Status::Unchanged).collect();
        let title = if p.from_files { DETECTED_TITLE } else { TITLE };
        let hint = if offered.is_empty() && p.proposal.not_found.is_empty() {
            Some(if p.from_files { "Nothing to add or change: every requirement the project's files show is listed already." } else { "AI found nothing to add or change: every requirement it found is listed already." })
        } else if !p.changes_anything() {
            Some("Check what to apply.")
        } else {
            None
        };
        let answer = DialogForm::new(title, &[crate::widgets::Action::icon("Apply", "check", "success").enabled(p.changes_anything())]).width(760.0).hint(hint).show(ui, &mut open, |ui| {
            ui.wrapped_label(if p.from_files {
                "What the project's files show it needs, read on this computer (nothing is sent anywhere). Check what to apply: nothing is saved until you choose Apply."
            } else {
                "What AI found the project needs, from its files. Check what to apply: nothing is saved until you choose Apply."
            });
            if !offered.is_empty() {
                crate::layout::section(ui, "New and changed", None, |_| {});
            }
            for (n, i) in offered.iter().enumerate() {
                let item = &p.proposal.items[*i];
                if n > 0 {
                    ui.add_space(crate::layout::ROW_GAP);
                }
                ui.push_id(("proposed", *i), |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(&mut p.take[*i], &item.name);
                        let (said, variant) = if item.status == Status::New { ("New", "success") } else { ("Changed", "warning") };
                        crate::widgets::badge(ui, said, variant);
                        let kind = kind_text(&item.kind);
                        ui.small(&if item.version.is_empty() { kind.to_string() } else { format!("{kind}, {}", item.version) });
                    });
                    if !item.changes.is_empty() {
                        ui.small(&format!("Changes: {}.", item.changes.join(", ")));
                    }
                    let from = if item.source.is_empty() { String::new() } else { format!(" (from {})", item.source) };
                    if !item.reason.is_empty() || !from.is_empty() {
                        ui.weak(&format!("{}{from}", item.reason));
                    }
                });
            }
            let unchanged: Vec<&str> = p.proposal.items.iter().filter(|i| i.status == Status::Unchanged).map(|i| i.name.as_str()).collect();
            if !unchanged.is_empty() {
                crate::layout::section(ui, "Already listed", None, |ui| {
                    ui.weak(&unchanged.join(", "));
                });
            }
            if !p.proposal.not_found.is_empty() {
                let (heading, why) = if p.from_files { ("Listed now, no longer found in the files", "Kept unless you check them: they may be needed for what the files don't show.") } else { ("Listed now, not found by AI", "Kept unless you check them: AI may have missed what they're for.") };
                crate::layout::section(ui, heading, Some(why), |_| {});
                for (i, gone) in p.proposal.not_found.iter().enumerate() {
                    ui.push_id(("not found", i), |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.checkbox(&mut p.remove[i], &format!("Remove {}", gone.name));
                            ui.small(kind_text(&gone.kind));
                        });
                    });
                }
            }
        });
        if answer.pressed == Some(0) && p.changes_anything() {
            if self.project.as_deref() == Some(p.project.as_str()) {
                // (Onto the requirements as they are now: one edited while the dialog was open isn't written over)
                let next = applied(&self.listed, &p.proposal, &p.take, &p.remove);
                self.save(next);
            }
            return;
        }
        if open && answer.stays_open() {
            self.proposing = Some(p);
        }
    }
}

/// A requirement's kind as people say it.
pub fn kind_text(kind: &str) -> &'static str {
    match kind {
        "variable" => "Variable",
        "file" => "File",
        "port" => "Port",
        "module" => "PowerShell module",
        _ => "Tool",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use taskproxy::services::setup_suggest::{NotFound, Proposed};

    #[test]
    fn new_and_changed_ones_start_chosen_and_removals_never_do() {
        let item = |status| Proposed { status, ..Proposed::default() };
        let proposal = Proposal { items: vec![item(Status::New), item(Status::Unchanged), item(Status::Changed)], not_found: vec![NotFound::default()], ..Proposal::default() };
        let mut p = Proposing::of(String::from("/repo"), proposal);
        assert_eq!((p.take.as_slice(), p.remove.as_slice()), (&[true, false, true][..], &[false][..]));
        assert!(p.changes_anything());
        p.take = vec![false, true, false];
        assert!(!p.changes_anything(), "an unchanged one changes nothing");
        p.remove[0] = true;
        assert!(p.changes_anything());
        assert_eq!(kind_text("tool"), "Tool");
        assert_eq!(kind_text("port"), "Port");
    }
}
