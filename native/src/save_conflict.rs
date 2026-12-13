//! Saving a whole project file a screen shows (Setup's `.taskproxy/setup.json`, Parts' `parts.json`, the logs'
//! sources, formats and reports, the team's ticket format...) against the copy the screen read (services'
//! `whole_files`). `Saves` keeps the hash the screen's copy was read with (`base`), sends one save at a time with it
//! (a save asked while one is on its way waits, the newest kept, and goes with the hash the first one answered), and
//! keeps a save refused because the file changed meanwhile (a pull, another screen, computer or agent) as the
//! conflict: `ui` says so in an alert by the screen's Save button, with Reload (asked first: the screen's changes are
//! lost) at the left and Save Anyway (written over the newer file) at the right. Nothing the screen changed is dropped
//! until the person chooses.

use fabric_ui::Ui;
pub use taskproxy::services::whole_files::{NO_FILE, is_conflict};

/// What the person chose in a conflict.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    /// Read the file again (asked, and said yes to): the screen's changes are dropped.
    Reload,
    /// Write the screen's copy over the newer file: send what `Saves::save_anyway` gives.
    SaveAnyway,
}

/// What a save's answer means for the screen.
#[derive(Clone, Debug, PartialEq)]
pub enum Answered<T> {
    /// Saved; the save that waited for it, to send now (`(value, base, force)`), if any.
    Saved(Option<(T, String, bool)>),
    /// Refused, as the file changed since it was read: shown by `ui` until the person chooses.
    Conflict,
    /// Failed for another reason, said.
    Failed(String),
}

/// One screen's saves of one file (`T`: what it sends).
#[derive(Clone, Debug)]
pub struct Saves<T> {
    /// The hash of the file as last read, or as this screen last saved it.
    pub base: String,
    /// The save on its way, and the one waiting for it (the newest asked).
    sending: Option<T>,
    waiting: Option<T>,
    /// A save refused because the file changed since it was read, kept until the person chooses.
    pub conflict: Option<T>,
    /// Reload asked: its confirmation is open.
    asking_reload: bool,
}

impl<T> Default for Saves<T> {
    fn default() -> Self {
        Saves { base: NO_FILE.to_string(), sending: None, waiting: None, conflict: None, asking_reload: false }
    }
}

impl<T: Clone> Saves<T> {
    /// Everything forgotten, as when another project opens.
    pub fn reset(&mut self) {
        *self = Saves::default();
    }

    /// A read of the file answered with `hash`: what the screen shows now. One answered while a save is on its way
    /// may be older than it, so the save's answer sets the base then.
    pub fn read(&mut self, hash: &str) {
        if self.sending.is_none() && self.waiting.is_none() {
            self.base = hash.to_string();
        }
    }

    /// Whether a save is on its way.
    pub fn saving(&self) -> bool {
        self.sending.is_some()
    }

    /// Saving `value`: what to send now (`(value, base, force)`), or None when another is on its way (this one waits
    /// for it, replacing any waiting).
    pub fn save(&mut self, value: T) -> Option<(T, String, bool)> {
        self.conflict = None;
        self.asking_reload = false;
        if self.sending.is_some() {
            self.waiting = Some(value);
            return None;
        }
        self.sending = Some(value.clone());
        Some((value, self.base.clone(), false))
    }

    /// Save Anyway: the conflict's value, to send forced (None when there's none, or a save is on its way).
    pub fn save_anyway(&mut self) -> Option<(T, String, bool)> {
        if self.sending.is_some() {
            return None;
        }
        let value = self.conflict.take()?;
        self.asking_reload = false;
        self.sending = Some(value.clone());
        Some((value, self.base.clone(), true))
    }

    /// The answer to the save on its way: Ok with the file's new hash, or why not.
    pub fn answered(&mut self, result: Result<String, String>) -> Answered<T> {
        let sent = self.sending.take();
        match result {
            Ok(hash) => {
                self.base = hash;
                Answered::Saved(self.waiting.take().map(|value| {
                    self.sending = Some(value.clone());
                    (value, self.base.clone(), false)
                }))
            }
            Err(err) if is_conflict(&err) => {
                // (What waited was made from the same old copy: it's the newest of the screen's changes)
                self.conflict = self.waiting.take().or(sent);
                Answered::Conflict
            }
            Err(err) => {
                // (One that waited goes on its own: it may not fail as this one did)
                self.waiting = None;
                Answered::Failed(err)
            }
        }
    }

    /// Save Anyway with `value` (a dialog's change as it is now, made from the same old copy): sent forced, the
    /// conflict dropped (None while a save is on its way).
    pub fn save_anyway_with(&mut self, value: T) -> Option<(T, String, bool)> {
        if self.sending.is_some() {
            return None;
        }
        self.conflict = None;
        self.asking_reload = false;
        self.sending = Some(value.clone());
        Some((value, self.base.clone(), true))
    }

    /// Reload pressed: asked first, by `reload_question`.
    pub fn ask_reload(&mut self) {
        self.asking_reload = true;
    }

    /// The Reload question, while asked: true once answered yes (the conflict dropped: the screen reads the file
    /// again, its change lost).
    pub fn reload_question(&mut self, ui: &mut Ui, file: &str) -> bool {
        if !self.asking_reload {
            return false;
        }
        let mut open = true;
        if let Some(yes) = ui.confirm_dialog(&mut open, "Reload", &format!("Read {file} again? Your change here is lost."), "Discard My Change", "Cancel") {
            self.asking_reload = false;
            if yes {
                self.conflict = None;
                return true;
            }
        } else if !open {
            self.asking_reload = false;
        }
        false
    }

    /// The conflict's alert, by the Save button (nothing without one): what happened, Reload at the left (asked
    /// first) and Save Anyway at the right. `file` names the file as the person knows it.
    pub fn ui(&mut self, ui: &mut Ui, file: &str) -> Option<Choice> {
        if self.conflict.is_none() {
            return self.reload_question(ui, file).then_some(Choice::Reload);
        }
        let mut chose = None;
        crate::widgets::alert(ui, &conflict_text(file), "warning", false);
        let saving = self.sending.is_some();
        let (reload, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::button(ui, "Reload", "secondary"), &[crate::widgets::Action::icon("Save Anyway", "save", "danger").enabled(!saving)]);
        if reload.clicked() {
            self.ask_reload();
        }
        if pressed[0].clicked() && !saving {
            chose = Some(Choice::SaveAnyway);
        }
        if self.reload_question(ui, file) {
            chose = Some(Choice::Reload);
        }
        chose
    }
}

/// What a conflict says, for `file`.
pub fn conflict_text(file: &str) -> String {
    format!("{file} changed since this screen read it (a pull, another screen, computer or agent), so your change wasn't saved. Reload to see what it holds now, or Save Anyway to write your change over it.")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn refused() -> String {
        taskproxy::services::whole_files::conflict(".taskproxy/x.json")
    }

    #[test]
    fn one_save_goes_at_a_time_with_the_hash_the_last_answered() {
        let mut saves = Saves::<u32>::default();
        saves.read("a");
        assert_eq!(saves.save(1), Some((1, String::from("a"), false)));
        assert_eq!(saves.save(2), None, "waits for the first");
        assert_eq!(saves.save(3), None, "the newest waits");
        saves.read("stale");
        assert_eq!(saves.answered(Ok(String::from("b"))), Answered::Saved(Some((3, String::from("b"), false))));
        assert_eq!(saves.answered(Ok(String::from("c"))), Answered::Saved(None));
        assert_eq!(saves.base, "c");
        saves.read("d");
        assert_eq!(saves.base, "d", "a read with nothing on its way is the base");
    }

    #[test]
    fn a_refused_save_is_kept_until_saved_anyway() {
        let mut saves = Saves::<u32>::default();
        saves.read("a");
        saves.save(1);
        saves.save(2);
        assert_eq!(saves.answered(Err(refused())), Answered::Conflict);
        assert_eq!(saves.conflict, Some(2), "the newest change kept");
        assert_eq!(saves.save_anyway(), Some((2, String::from("a"), true)));
        assert_eq!(saves.conflict, None);
        assert_eq!(saves.answered(Ok(String::from("b"))), Answered::Saved(None));
        assert_eq!(saves.answered(Err(String::from("disk full"))), Answered::Failed(String::from("disk full")));
    }
}
