//! Asking before running in a protected environment (Variables, Manage, Protected): a screen hands what it would run
//! to `Confirm::check`, which gives it straight back unless the open project's active environment is protected, and
//! otherwise keeps it until `Confirm::ui`'s question, naming the environment, is answered. What's confirmed is sent
//! with `confirmed: true`, which the services require there. What looks like it deletes data (`deletes_data`) is
//! asked with the environment's name typed.

use fabric_ui::Ui;
use regex::Regex;
use std::sync::LazyLock;
use taskproxy::app::AppCtx;

/// Words in a script or command that delete data: removing files or folders, dropping or emptying tables, deleting
/// rows, resources or cloud services, a DELETE request, and git changes that throw work away. What matches is asked
/// with the environment's name typed, not only a Yes.
static DELETES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?i)\b(remove-item|clear-content|format-volume|rmdir|rd\s+/s)\b",
        r"|(^|[\s;&|(])(rm|del)\s+-?\w*",
        r"|\b(drop|truncate)\s+(table|database|schema|index|view|collection)\b|\btruncate\s+\w|\bdelete\s+from\b",
        r"|-method\s+['\x22]?delete\b|-x\s*['\x22]?delete\b|^\s*delete\s+\S",
        r"|\bgit\s+(reset\s+--hard|clean\s+-\w*f|push\s+(.*\s)?(--force|-f)\b)",
        r"|\b(kubectl|helm)\s+(delete|uninstall)\b|\bdocker\s+(rm|rmi|volume\s+rm|system\s+prune)\b|\bterraform\s+destroy\b",
        r"|\b(az|aws|gcloud)\s+.*\b(delete|remove|terminate-instances)\b",
    ))
    .expect("the deleting words")
});

/// Whether `text` (a script, a command, a request) looks like it deletes data.
pub fn deletes_data(text: &str) -> bool {
    text.lines().any(|line| !line.trim_start().starts_with('#') && DELETES.is_match(line))
}

/// The environments a services refusal names (`PROTECTED` + names + `. Running here asks first.`), if it's one.
pub fn refused_env(err: &str) -> Option<String> {
    let rest = err.strip_prefix(taskproxy::shell_view::PROTECTED)?;
    Some(rest.strip_suffix(". Running here asks first.").unwrap_or(rest).to_string())
}

/// What's typed to confirm deleting data in `env`: the environments' names, without the projects they're in
/// (`live (shop), live (api)` is `live`).
pub fn name_to_type(env: &str) -> String {
    let mut names: Vec<&str> = Vec::new();
    for part in env.split(", ") {
        let name = part.rsplit_once(" (").map_or(part, |(name, _)| name).trim();
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names.join(", ")
}

/// Something waiting to run, and the protected environment it would run in.
pub struct Confirm<T> {
    pub pending: Option<(T, String)>,
    /// What waits deletes data: the environment's name must be typed.
    pub deletes: bool,
    pub typed: String,
}

impl<T> Default for Confirm<T> {
    fn default() -> Self {
        Confirm { pending: None, deletes: false, typed: String::new() }
    }
}

impl<T: Clone> Confirm<T> {
    /// `item` to run now, or None while it waits for the question (the active environment is protected).
    pub fn check(&mut self, app: &AppCtx, item: T) -> Option<T> {
        self.check_deleting(app, item, false)
    }

    /// As `check`, for something that may delete data (`deletes`), which is asked with the name typed.
    pub fn check_deleting(&mut self, app: &AppCtx, item: T, deletes: bool) -> Option<T> {
        match taskproxy::shell_view::protected_environment(app) {
            Some(env) => {
                self.ask(item, env, deletes);
                None
            }
            None => Some(item),
        }
    }

    /// Asks about `item` in `env` (from a refusal, say).
    pub fn ask(&mut self, item: T, env: String, deletes: bool) {
        self.pending = Some((item, env));
        self.deletes = deletes;
        self.typed.clear();
    }

    /// The question while something waits: what's waiting once it's confirmed (to run with `confirmed: true`).
    pub fn ui(&mut self, ui: &mut Ui, what: &str) -> Option<T> {
        let (item, env) = self.pending.clone()?;
        let mut open = true;
        let question = format!("The active environment, {env}, is protected. Are you sure you want to {what} there?");
        let answer = if self.deletes {
            // As every dialog asking for something: the field, a hint why it isn't ready, Cancel left, Yes right
            let name = name_to_type(&env);
            let typed = &mut self.typed;
            let yes_text = format!("Yes, in {env}");
            let ready = typed.trim() == name;
            let hint = format!("It looks like it deletes data. Type {name} to go ahead.");
            let title = format!("Use {env}?");
            let form = crate::layout::DialogForm::new(&title, &[crate::widgets::Action::new(&yes_text, "danger").enabled(ready)])
                .width(520.0)
                .hint((!ready).then_some(hint.as_str()))
                .show(ui, &mut open, |ui| {
                    ui.wrapped_label(&question);
                    crate::widgets::text_field(ui, "Environment name", typed, &name, false);
                });
            if form.pressed == Some(0) {
                Some(true)
            } else if form.cancelled {
                Some(false)
            } else {
                None
            }
        } else {
            ui.confirm_dialog(&mut open, &format!("Use {env}?"), &question, &format!("Yes, in {env}"), "Cancel")
        };
        if answer.is_some() || !open {
            self.pending = None;
            self.typed.clear();
        }
        (answer == Some(true)).then_some(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use serde_json::json;

    /// Nothing waits outside a protected environment; in one, it waits for Yes, and Cancel drops it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_run_waits_for_yes_only_in_a_protected_environment() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        let call = |name: &'static str, args: serde_json::Value| {
            let app = app.clone();
            async move { taskproxy::commands::from_window(&app, "taskproxy", name, taskproxy::commands::Args::new(args).unwrap()).await.unwrap() }
        };
        call("get_project_data", json!({ "project": { "name": "Repo", "path": root.to_string_lossy() } })).await;
        let mut confirm: Confirm<u32> = Confirm::default();
        assert_eq!(confirm.check(&app, 1), Some(1));
        let id = taskproxy::shell_view::open_project(&app).unwrap().id;
        call("patch_project_data", json!({ "id": id, "patch": { "set": { "_environments": [{ "name": "prod", "protected": true }] } }, "screen": "test" })).await;
        assert_eq!(confirm.check(&app, 2), None);
        let confirm = std::rc::Rc::new(std::cell::RefCell::new(confirm));
        let got = std::rc::Rc::new(std::cell::Cell::new(None));
        let (drawn, seen) = (confirm.clone(), got.clone());
        let mut h = Harness::new(move |ui| {
            if let Some(item) = drawn.borrow_mut().ui(ui, "run this script") {
                seen.set(Some(item));
            }
        });
        h.set_size(vec2(800.0, 600.0)).steps(2);
        h.get(Role::AlertDialog, "Use prod?");
        h.click(Role::Button, "Yes, in prod").step();
        assert_eq!(got.get(), Some(2));
        assert!(confirm.borrow().pending.is_none());
        assert_eq!(confirm.borrow_mut().check(&app, 3), None);
        h.steps(2);
        h.click(Role::Button, "Cancel").step();
        assert_eq!(got.get(), Some(2), "cancelled: nothing runs");
        assert!(confirm.borrow().pending.is_none());
    }

    #[test]
    fn deleting_data_is_told_from_other_work() {
        for deleting in ["Remove-Item -Recurse ./dist", "rm -rf build", "DROP TABLE users;", "psql -c 'delete from orders'", "TRUNCATE logs", "Invoke-RestMethod $url -Method Delete", "curl -X DELETE https://x", "DELETE https://api.example.com/users/1", "git reset --hard origin/main", "git push origin main --force", "kubectl delete pod web", "terraform destroy", "az group delete -n rg"] {
            assert!(deletes_data(deleting), "{deleting}");
        }
        for keeping in ["Write-Host 'deleted 3 files'", "dotnet build", "SELECT * FROM users", "git push origin main", "# Remove-Item is commented out", "GET https://api.example.com/delete-requests"] {
            assert!(!deletes_data(keeping), "{keeping}");
        }
        assert_eq!(refused_env("Protected environment: live (shop), prod. Running here asks first."), Some(String::from("live (shop), prod")));
        assert_eq!(refused_env("Something else"), None);
        assert_eq!(name_to_type("live (shop), live (api)"), "live");
        assert_eq!(name_to_type("prod"), "prod");
    }

    /// Something that deletes data waits for the environment's name typed, not only a Yes.
    #[test]
    fn deleting_data_waits_for_the_name_typed() {
        let confirm = std::rc::Rc::new(std::cell::RefCell::new(Confirm::<u32>::default()));
        confirm.borrow_mut().ask(7, String::from("prod"), true);
        let got = std::rc::Rc::new(std::cell::Cell::new(None));
        let (drawn, seen) = (confirm.clone(), got.clone());
        let mut h = Harness::new(move |ui| {
            if let Some(item) = drawn.borrow_mut().ui(ui, "run this script") {
                seen.set(Some(item));
            }
        });
        h.set_size(vec2(800.0, 600.0)).steps(2);
        assert!(h.get(Role::Button, "Yes, in prod").disabled, "not until the name is typed");
        h.focus(Role::TextInput, "Environment name");
        h.type_text("prod");
        h.step();
        h.click(Role::Button, "Yes, in prod").step();
        assert_eq!(got.get(), Some(7));
    }
}
