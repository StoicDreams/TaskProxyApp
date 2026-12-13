//! Files' Convert to Proxy Terminal (a child of `files.rs`): a `.ps1` file's right-click menu translates it to Proxy
//! Terminal's language and writes `name.proxsh` beside it (`explorer_to_proxy`), chosen in the tree once written. One
//! already there is replaced only once asked (Cancel at the left, Replace at the right); a script that can't be
//! translated says why, line by line, in the alert by the tree, and nothing is written.

use super::{Files, Incoming, parent_of};
use fabric_ui::Ui;
use serde_json::{Value, json};

/// Whether Files' menu offers Convert to Proxy Terminal for `path`: a PowerShell script (`.ps1`), not a folder.
pub fn convertible(path: &str, dir: bool) -> bool {
    let name = path.rsplit('/').next().unwrap_or_default();
    !dir && name.len() > 4 && name.to_ascii_lowercase().ends_with(".ps1")
}

/// What Files says of an answer from `explorer_to_proxy` for the script `from`: the file written, the one already
/// there (to ask about), or why it can't be converted.
#[derive(Debug, PartialEq)]
pub enum Converted {
    Written(String),
    Exists(String),
    Refused(String),
}

/// `explorer_to_proxy`'s answer for `from`, read.
pub fn converted(from: &str, result: Result<Value, String>) -> Converted {
    match result {
        Err(err) => Converted::Refused(err),
        Ok(answer) => {
            if let Some(to) = answer["written"].as_str() {
                Converted::Written(to.to_string())
            } else if let Some(to) = answer["exists"].as_str() {
                Converted::Exists(to.to_string())
            } else {
                let problems: Vec<&str> = answer["refused"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                Converted::Refused(format!("{from} can't be converted to Proxy Terminal, so nothing was written:\n{}", problems.join("\n")))
            }
        }
    }
}

impl Files {
    /// Convert to Proxy Terminal chosen for `path` (or Replace pressed, `overwrite`): translated and written beside it.
    pub(super) fn convert_to_proxy(&mut self, path: &str, overwrite: bool) {
        let from = path.to_string();
        self.call("explorer_to_proxy", json!({ "path": path, "overwrite": overwrite, "project": self.project }), move |result| Incoming::ToProxy { from, result });
    }

    /// What converting `from` did: the new file listed and chosen in the tree, a question before replacing one
    /// already there, or why it can't be converted.
    pub(super) fn converted(&mut self, from: &str, result: Result<Value, String>) {
        match converted(from, result) {
            Converted::Written(to) => {
                self.note = Some(format!("Converted {from} to Proxy Terminal in {to}."));
                self.list(&parent_of(&to));
                self.reveal(&to);
            }
            Converted::Exists(to) => self.replacing_proxy = Some((from.to_string(), to)),
            Converted::Refused(why) => self.note = Some(why),
        }
    }

    /// Replace the `.proxsh` file there already? Cancel at the left, Replace at the right.
    pub(super) fn replace_proxy_ui(&mut self, ui: &mut Ui) {
        let Some((from, to)) = self.replacing_proxy.clone() else { return };
        let mut open = true;
        let answer = crate::layout::DialogForm::new("Replace?", &[crate::widgets::Action::new("Replace", "primary")]).width(480.0).show(ui, &mut open, |ui| {
            ui.wrapped_label(&format!("{to} is there already. Replace it with {from} converted to Proxy Terminal?"));
        });
        if answer.pressed == Some(0) {
            self.replacing_proxy = None;
            self.convert_to_proxy(&from, true);
        } else if answer.cancelled || !open {
            self.replacing_proxy = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::time::{Duration, Instant};
    use taskproxy::app::AppCtx;
    use taskproxy::commands::Args;

    #[test]
    fn only_a_powershell_script_is_offered_for_converting() {
        assert!(convertible("tools/build.ps1", false) && convertible("Build.PS1", false));
        assert!(!convertible("tools/build.ps1", true) && !convertible("notes.txt", false) && !convertible("tools/.ps1", false));
    }

    async fn wait(files: &Rc<RefCell<Files>>, harness: &mut Harness<'_>, what: &str, done: impl Fn(&Files) -> bool) {
        let started = Instant::now();
        loop {
            harness.step();
            if done(&files.borrow()) {
                break;
            }
            assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", harness.tree().dump());
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        crate::ui::settled(harness).await;
    }

    /// The menu of a `.ps1` file converts it to `name.proxsh` beside it, chosen in the tree; again, it asks before
    /// replacing that file (Cancel keeps it, Replace writes it); a script that can't be converted says why, line by
    /// line, and writes nothing; a file of another kind has no such item.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_menu_converts_a_script_to_a_proxsh_file_asking_before_replacing_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("build.ps1"), "$Target = 'debug'\nWrite-Host \"Building $Target\"\n").unwrap();
        std::fs::write(root.join("test.ps1"), "Write-Host 'a'\nGet-AzVM\n").unwrap();
        std::fs::write(root.join("notes.txt"), "words").unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
        let files = Rc::new(RefCell::new(Files::new(app.clone(), Arc::new(|| {}))));
        let drawn = files.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1100.0, 800.0));
        wait(&files, &mut harness, "the tree", |f| f.folders.contains_key("")).await;
        crate::ui::settle(&mut harness);
        // Another kind of file: no such item
        harness.right_click(Role::TreeItem, "notes.txt").step();
        assert!(harness.query(Role::MenuItem, "Convert to Proxy Terminal").is_none());
        harness.press(fabric_ui::Key::Escape).step();
        // Converted: build.proxsh written beside it, and chosen
        harness.right_click(Role::TreeItem, "build.ps1").step();
        harness.click(Role::MenuItem, "Convert to Proxy Terminal").step();
        let prox = root.join("build.proxsh");
        wait(&files, &mut harness, "build.proxsh written and chosen", |f| f.chosen.as_deref() == Some("build.proxsh")).await;
        let written = std::fs::read_to_string(&prox).unwrap();
        assert!(written.contains("let target = \"debug\""), "{written}");
        crate::ui::settle(&mut harness);
        assert!(harness.query(Role::TreeItem, "build.proxsh").is_some(), "{}", harness.tree().dump());
        // Again: asked first; Cancel keeps it
        std::fs::write(&prox, "mine").unwrap();
        harness.right_click(Role::TreeItem, "build.ps1").step();
        harness.click(Role::MenuItem, "Convert to Proxy Terminal").step();
        wait(&files, &mut harness, "asked", |f| f.replacing_proxy.is_some()).await;
        harness.step();
        harness.get(Role::Dialog, "Replace?");
        harness.click(Role::Button, "Cancel").step();
        assert!(files.borrow().replacing_proxy.is_none());
        crate::ui::settle(&mut harness);
        assert_eq!(std::fs::read_to_string(&prox).unwrap(), "mine");
        // Replace writes it
        harness.right_click(Role::TreeItem, "build.ps1").step();
        harness.click(Role::MenuItem, "Convert to Proxy Terminal").step();
        wait(&files, &mut harness, "asked again", |f| f.replacing_proxy.is_some()).await;
        harness.step();
        harness.click(Role::Button, "Replace").step();
        wait(&files, &mut harness, "replaced", |_| std::fs::read_to_string(&prox).unwrap() == written).await;
        // Can't be converted: why, by the tree, and nothing written
        harness.right_click(Role::TreeItem, "test.ps1").step();
        harness.click(Role::MenuItem, "Convert to Proxy Terminal").step();
        wait(&files, &mut harness, "said why", |f| f.note.as_ref().is_some_and(|n| n.contains("Line 2: the cmdlet Get-AzVM isn't translated"))).await;
        harness.step();
        assert!(harness.tree().dump().contains("test.ps1 can't be converted to Proxy Terminal"), "{}", harness.tree().dump());
        assert!(!root.join("test.proxsh").exists());
    }
}
