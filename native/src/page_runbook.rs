//! A page marked a runbook (`runbook: true` in its front matter), run step by step (a child of `pages.rs`): Start
//! Runbook, then each segment is a step with Done and its notes, marked done as its script finishes, and Finish
//! Runbook keeps the run as a record with the project (`taskproxy::services::runbooks`).
//!
//! A `taskproxy-tell` block says who to tell and how (`who`, `how`: `channel`, `email` or `copy`, `to` for an email,
//! and `message`): the message drafted from the page's values, edited in place, then sent to the project's channel
//! (Team Notifications' webhook, secrets masked), opened as an email, or copied. In a runbook's run, its step notes
//! who was told.

use super::{Incoming, Pages, Part, every_part};
use fabric_ui::Ui;
use serde_json::json;
use taskproxy::services::runbooks::{Record, Step};

/// A `taskproxy-tell` block: who, how (`channel`, `email`, `copy`), an email's address, and the message.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tell {
    pub who: String,
    pub how: String,
    pub to: String,
    pub message: String,
}

/// A `taskproxy-tell` block read: `key: value` lines, `message:` taking the rest of the block.
pub fn read_tell(code: &str) -> Tell {
    let mut tell = Tell::default();
    let mut lines = code.lines();
    while let Some(line) = lines.next() {
        let Some((key, value)) = line.split_once(':') else { continue };
        let value = value.trim().to_string();
        match key.trim().to_lowercase().as_str() {
            "who" => tell.who = value,
            "how" => tell.how = value.to_lowercase(),
            "to" => tell.to = value,
            "message" => {
                let rest: Vec<&str> = lines.by_ref().collect();
                tell.message = std::iter::once(value.as_str()).chain(rest).collect::<Vec<_>>().join("\n").trim().to_string();
            }
            _ => {}
        }
    }
    if !matches!(tell.how.as_str(), "channel" | "email" | "copy") {
        tell.how = String::from(if tell.to.contains('@') { "email" } else { "channel" });
    }
    tell
}

/// A `mailto:` address for `to`, its subject and body.
pub fn mail_to(to: &str, subject: &str, body: &str) -> String {
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>().replace('+', "%20");
    format!("mailto:{}?subject={}&body={}", enc(to.trim()).replace("%40", "@"), enc(subject), enc(body))
}

/// A runbook's run going on: what's kept as its record.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Running(pub Record);

/// This computer's time, as records say it.
fn now() -> String {
    crate::clock::now().format("%Y-%m-%d %H:%M").to_string()
}

/// A segment's first line, as a step's title: its heading's text, else its first words.
pub fn step_title(segment: &str) -> String {
    // (Code in a fence isn't a title)
    let mut fenced = false;
    let line = segment
        .lines()
        .map(str::trim)
        .find(|l| {
            if l.starts_with("```") {
                fenced = !fenced;
                return false;
            }
            !fenced && !l.is_empty() && !l.starts_with("<!--")
        })
        .unwrap_or_default();
    let line = line.trim_start_matches('#').trim();
    let mut title: String = line.chars().take(80).collect();
    if line.chars().count() > 80 {
        title.push('…');
    }
    title
}

impl Pages {
    /// Whether the page shown is a runbook.
    pub(super) fn is_runbook(&self) -> bool {
        self.loaded.as_ref().is_some_and(|l| taskproxy::services::runbooks::is_runbook(&l.now.fields))
    }

    /// The runbook's run going on, when it's the page shown's.
    fn running_here(&mut self) -> Option<&mut Running> {
        let id = self.loaded.as_ref()?.id.clone();
        self.runbook.as_mut().filter(|r| r.0.page == id)
    }

    /// The segment holding the page's `index`th code block, as `code_ui` numbers them: from 1 (counted from 0 here, a
    /// step's script was put down to the step after it).
    pub(super) fn segment_of_block(&mut self, index: usize) -> Option<usize> {
        let segments = self.loaded.as_ref()?.now.segments.clone();
        let mut seen = 0;
        for (at, segment) in segments.iter().enumerate() {
            let parts = self.parts(segment);
            for part in every_part(&parts[..]) {
                if let Part::Code { .. } = part {
                    seen += 1;
                    if seen == index {
                        return Some(at);
                    }
                }
            }
        }
        None
    }

    /// The runbook's bar: Start Runbook, or how far it's got and Finish Runbook.
    pub(super) fn runbook_bar_ui(&mut self, ui: &mut Ui) {
        if !self.is_runbook() {
            return;
        }
        match self.running_here().cloned() {
            None if self.runbook.is_some() => {
                ui.weak(&format!("A run of {} is going on: finish it there first.", self.runbook.as_ref().map(|r| r.0.title.clone()).unwrap_or_default()));
            }
            None => {
                let r = crate::widgets::button(ui, "Start Runbook", "danger");
                ui.tooltip(&r, "Walk through this runbook step by step, keeping a record of what was done");
                if r.clicked() {
                    self.start_runbook();
                }
            }
            Some(run) => {
                let done = run.0.steps.iter().filter(|s| !s.done.is_empty()).count();
                ui.weak(&format!("{done} of {} steps done", run.0.steps.len()));
                if crate::widgets::button(ui, "Finish Runbook", "success").clicked() {
                    self.finish_runbook();
                }
            }
        }
    }

    pub(super) fn start_runbook(&mut self) {
        let Some(l) = self.loaded.as_ref() else { return };
        let steps = l.now.segments.iter().map(|s| Step { title: step_title(s), ..Default::default() }).collect();
        self.runbook = Some(Running(Record { page: l.id.clone(), title: l.now.title.clone(), started: now(), ended: String::new(), steps }));
    }

    /// Keeps the run as a record with the project, and ends it.
    pub(super) fn finish_runbook(&mut self) {
        let Some(mut run) = self.runbook.take() else { return };
        run.0.ended = now();
        self.call("runbook_record", json!({ "record": run.0 }), |r| {
            Some(match r {
                Ok(path) => Incoming::Note(format!("The run was kept in {}.", path.as_str().unwrap_or_default()), "success"),
                Err(err) => Incoming::Note(err, "danger"),
            })
        });
    }

    /// A step's Done and notes, under its segment while the runbook runs.
    pub(super) fn step_ui(&mut self, ui: &mut Ui, at: usize) {
        let app = self.app.clone();
        let Some(run) = self.running_here() else { return };
        let Some(step) = run.0.steps.get_mut(at) else { return };
        ui.push_id(("runbook-step", at), |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut done = !step.done.is_empty();
                if ui.checkbox(&mut done, &format!("Step {} done", at + 1)).changed() {
                    step.done = if done { now() } else { String::new() };
                }
                for (terminal, exit) in &step.runs {
                    let (said, theme) = match exit {
                        Some(0) => ("finished", "success"),
                        Some(_) => ("failed", "danger"),
                        None => ("running", "info"),
                    };
                    let r = crate::widgets::badge(ui, said, theme);
                    ui.tooltip(&r, terminal);
                }
            });
            // (Files dropped in, a screenshot of what a step showed, go into the project with the run's records)
            crate::layout::markdown_editor(ui, &app, "notes", &mut step.notes, crate::layout::MarkdownEditor::new(&format!("Notes for step {}", at + 1), 3).files("runbooks"));
        });
    }

    /// A `taskproxy-tell` block: who and how, the message drafted from the page's values (kept as edited), and the
    /// button that sends, opens or copies it.
    pub(super) fn tell_ui(&mut self, ui: &mut Ui, code: &str, index: usize) {
        let tell = read_tell(code);
        let page = self.loaded.as_ref().map(|l| l.id.clone()).unwrap_or_default();
        let key = format!("{page}#{index}");
        // (Filled once for the values, as prose is, not every frame)
        let drafted = self.filled(&tell.message).to_string();
        let mut text = self.tells.get(&key).cloned().unwrap_or_else(|| drafted.clone());
        let who = if tell.who.is_empty() { String::from("the team") } else { tell.who.clone() };
        let how = match tell.how.as_str() {
            "email" => format!("by email{}", if tell.to.is_empty() { String::new() } else { format!(" to {}", tell.to) }),
            "copy" => String::from("with the message copied"),
            _ => String::from("in the project's channel"),
        };
        let bg = ui.theme().group_bg;
        let mut act = false;
        let mut again = false;
        ui.push_id(("tell", index), |ui| {
            ui.frame(bg, 6.0, |ui| {
                crate::terminals::bold_label(ui, &format!("Tell {who} {how}"));
                ui.text_edit_multiline(&mut text, &format!("Message to {who}"), 3);
                ui.horizontal_wrapped(|ui| {
                    let label = match tell.how.as_str() {
                        "email" => "Write the Email",
                        "copy" => "Copy the Message",
                        _ => "Send to the Channel",
                    };
                    act = crate::widgets::button(ui, label, "primary").clicked();
                    again = text != drafted && crate::widgets::button(ui, "Draft Again", "secondary").clicked();
                });
            });
        });
        if again {
            text = drafted.clone();
        }
        // (Kept only once edited: until then it's drafted again from the values as they are)
        if text == drafted {
            self.tells.remove(&key);
        } else {
            self.tells.insert(key, text.clone());
        }
        if !act {
            return;
        }
        let (who, how_kind) = (who.clone(), tell.how.clone());
        match tell.how.as_str() {
            "email" => {
                let subject = self.loaded.as_ref().map(|l| l.now.title.clone()).unwrap_or_default();
                let url = mail_to(&tell.to, &subject, &text);
                self.call("open_url", json!({ "url": url }), move |r| Some(Incoming::Told { index, who, how: how_kind, result: r.map(|_| ()) }));
            }
            "copy" => self.call("copy_text", json!({ "text": text }), move |r| Some(Incoming::Told { index, who, how: how_kind, result: r.map(|_| ()) })),
            _ => self.call("team_notify_send", json!({ "text": text }), move |r| Some(Incoming::Told { index, who, how: how_kind, result: r.map(|_| ()) })),
        }
    }

    /// A message went (or didn't): said, and in a runbook's run noted in the step holding the block.
    pub(super) fn told(&mut self, index: usize, who: &str, how: &str, result: Result<(), String>) {
        match result {
            Err(err) => self.note = Some((format!("{who} couldn't be told: {err}"), "danger")),
            Ok(()) => {
                let done = match how {
                    "email" => format!("The email to {who} is open in your mail app."),
                    "copy" => format!("The message to {who} is copied."),
                    _ => format!("{who} was told in the channel."),
                };
                self.note = Some((done, "success"));
                if self.running_here().is_some()
                    && let Some(at) = self.segment_of_block(index)
                    && let Some(step) = self.running_here().and_then(|r| r.0.steps.get_mut(at))
                {
                    let line = format!("Told {who} ({how}) at {}.", now());
                    step.notes = if step.notes.trim().is_empty() { line } else { format!("{}\n{line}", step.notes.trim_end()) };
                }
            }
        }
    }

    /// A script started from the page: its step keeps it, while the runbook runs.
    pub(super) fn runbook_ran(&mut self, index: usize, terminal: &str) {
        if self.running_here().is_none() {
            return;
        }
        let Some(at) = self.segment_of_block(index) else { return };
        if let Some(step) = self.running_here().and_then(|r| r.0.steps.get_mut(at)) {
            step.runs.push((terminal.to_string(), None));
        }
    }

    /// A run ended: the step that ran it says how, and is done when it finished.
    pub(super) fn runbook_ended(&mut self, terminal: &str, exit: i64) {
        let Some(run) = self.runbook.as_mut() else { return };
        for step in &mut run.0.steps {
            if let Some(found) = step.runs.iter_mut().rev().find(|(t, e)| t == terminal && e.is_none()) {
                found.1 = Some(exit);
                if exit == 0 && step.done.is_empty() {
                    step.done = now();
                }
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tell_block_says_who_how_and_what() {
        let tell = read_tell("who: #deploys\nhow: channel\nmessage: Deployed {VERSION}\nto production.");
        assert_eq!((tell.who.as_str(), tell.how.as_str(), tell.message.as_str()), ("#deploys", "channel", "Deployed {VERSION}\nto production."));
        assert_eq!(read_tell("who: Ops\nto: ops@example.com\nmessage: Done").how, "email", "an address: an email");
        assert_eq!(read_tell("who: Ops\nhow: carrier pigeon\nmessage: Done").how, "channel");
        assert_eq!(mail_to("ops@example.com", "Deploy & check", "Line 1\nLine 2"), "mailto:ops@example.com?subject=Deploy%20%26%20check&body=Line%201%0ALine%202");
    }

    #[test]
    fn a_steps_title_is_its_first_line() {
        assert_eq!(step_title("## Check the gateway\n\nThen..."), "Check the gateway");
        assert_eq!(step_title("```pwsh\nx\n```\nAfter"), "After");
        assert_eq!(step_title(""), "");
        assert!(step_title(&"x".repeat(100)).ends_with('…'));
    }
}
