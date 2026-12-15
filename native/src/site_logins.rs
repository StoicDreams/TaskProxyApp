//! The logins offered for a page's websites: the key button after a site's address, whose menu fills a login into the
//! page shown, saves one from what's typed there, and changes or deletes them (the services' `site_logins` keeps
//! them). Nothing is filled or read but by choosing it there: each runs one script (`assets/site_logins.js`) in the
//! site's web view, which does nothing on any site but the login's own, and the site itself is told nothing.

use crate::site_view::Secret;
use crate::widgets::Action;
use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::site_logins::{MOST_TEXT, SaveLogin, SiteLogin, site_of};

const SCRIPT: &str = include_str!("../assets/site_logins.js");
/// The longest a login's text is in the menu, in characters.
const MOST_SHOWN: usize = 48;
/// The password's choice for one kept with the login.
const KEPT_HERE: &str = "This login (kept encrypted on this computer)";
const EVERY: &str = "Every environment";

enum Incoming {
    /// The logins of the site at this key, asked for as this site.
    Listed(String, String, Result<Vec<SiteLogin>, String>),
    /// What to fill into the site at this key.
    Fill(String, String, Result<(String, Secret), String>),
    Saved(Result<(), String>),
    Deleted(String, Result<(), String>),
}

/// The logins of the site whose menu was last opened.
struct Listed {
    key: String,
    site: String,
    /// (None while they're read)
    logins: Option<Result<Vec<SiteLogin>, String>>,
}

/// A login being made or changed in the dialog.
#[derive(Clone)]
struct Editing {
    /// The website it was opened from, whose messages it gives.
    key: String,
    login: SiteLogin,
    /// The password typed: none, and one being changed keeps the one it has.
    password: Secret,
    error: Option<String>,
}

pub struct SiteLogins {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    listed: Option<Listed>,
    /// A script to run in the site at this key.
    script: Option<(String, Secret)>,
    /// The site (by key) whose fields' text was asked for to save, and the site asked as.
    reading: Option<(String, String)>,
    editing: Option<Editing>,
    saving: bool,
    deleting: Option<(String, SiteLogin)>,
    /// What to tell under the address of the site at this key, and its colour.
    note: Option<(String, String, &'static str)>,
}

/// The script that does `how` (`fill` or `read`) on `site`.
fn script(how: &str, site: &str, user: &str, password: &str) -> Secret {
    let args: Vec<String> = [how, site, user, password].iter().map(|a| Value::from(*a).to_string()).collect();
    Secret(format!("({})({})", SCRIPT.trim_end(), args.join(", ")))
}

/// A login as the menu names it: its name, and who it signs in when the name doesn't say.
fn title(login: &SiteLogin) -> String {
    let full = if login.user.is_empty() || login.name.contains(&login.user) { login.name.clone() } else { format!("{} ({})", login.name, login.user) };
    if full.chars().count() <= MOST_SHOWN { full } else { full.chars().take(MOST_SHOWN - 1).collect::<String>() + "…" }
}

impl SiteLogins {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> SiteLogins {
        SiteLogins { app, wake, inbox: Arc::default(), listed: None, script: None, reading: None, editing: None, saving: false, deleting: None, note: None }
    }

    /// For tests of what's beside them: none kept, and nowhere to keep any.
    #[cfg(test)]
    pub fn for_test() -> SiteLogins {
        SiteLogins::new(taskproxy::app::with_app_states(AppCtx::builder()).build(Err(String::from("no data folder")), crate::host::TestHost::default()), Arc::new(|| {}))
    }

    /// Forgets what was under way (another page is shown).
    pub fn close(&mut self) {
        *self = SiteLogins::new(self.app.clone(), self.wake.clone());
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        crate::ui::spawn_command(app.turns(), false, async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Listed(key, site, result) => {
                    if let Some(listed) = self.listed.as_mut().filter(|l| l.key == key && l.site == site) {
                        listed.logins = Some(result);
                    }
                }
                Incoming::Fill(key, site, Ok((user, password))) => self.script = Some((key, script("fill", &site, &user, &password.0))),
                Incoming::Fill(key, _, Err(err)) | Incoming::Deleted(key, Err(err)) => self.note = Some((key, err, "danger")),
                Incoming::Deleted(_, Ok(())) => {}
                Incoming::Saved(result) => {
                    self.saving = false;
                    match (result, &mut self.editing) {
                        (Err(err), Some(editing)) => editing.error = Some(err),
                        (Ok(()), Some(editing)) => {
                            self.note = Some((editing.key.clone(), format!("Saved {}.", editing.login.name.trim()), "success"));
                            self.editing = None;
                        }
                        (_, None) => {}
                    }
                }
            }
        }
    }

    /// The key button of the website at `key`, now on the page `url`, `side` points a side, with its menu.
    pub fn button(&mut self, ui: &mut Ui, key: &str, url: &str, side: f32) {
        self.receive();
        let site = site_of(url);
        let r = crate::icons::button_tip(ui, "key", side, "Logins", "Logins: fill one into the site, or save the one typed there");
        if r.clicked() {
            self.note = None;
            if let Some(site) = &site {
                self.listed = Some(Listed { key: key.to_string(), site: site.clone(), logins: None });
                let (key, site) = (key.to_string(), site.clone());
                self.call("site_logins", json!({ "url": url }), move |result| Incoming::Listed(key, site, result.and_then(|v| serde_json::from_value(v).map_err(|err| err.to_string()))));
            }
        }
        let active = taskproxy::shell_view::project_value(&self.app, "_activeEnvironment").and_then(|(_, v)| v.as_str().map(String::from));
        let active = active.or_else(|| crate::pickers::environments(&self.app).into_iter().next()).unwrap_or_default();
        let list = self.listed.as_ref().filter(|l| l.key == key && Some(&l.site) == site.as_ref()).and_then(|l| l.logins.clone());
        enum Chosen {
            Fill(SiteLogin),
            Save,
            Edit(SiteLogin),
        }
        let mut chosen = None;
        ui.button_menu(&r, |ui| {
            let says = |ui: &mut Ui, text: &str| {
                ui.add_enabled(false, |ui| ui.menu_item(text));
            };
            let Some(site) = &site else {
                says(ui, "Open a website first");
                return;
            };
            match &list {
                None => says(ui, "Reading the logins…"),
                Some(Err(_)) => says(ui, "The logins couldn't be read"),
                Some(Ok(list)) => {
                    let here: Vec<&SiteLogin> = list.iter().filter(|l| l.environment.is_empty() || l.environment == active).collect();
                    if here.is_empty() {
                        says(ui, &if list.is_empty() { format!("No logins for {site}") } else { format!("No logins for {site} in {active}") });
                    }
                    for login in here {
                        if ui.push_id(("fill", &login.id), |ui| ui.menu_item(&title(login))).clicked() {
                            chosen = Some(Chosen::Fill(login.clone()));
                        }
                    }
                    ui.menu_separator();
                    if ui.menu_item("Save Login…").clicked() {
                        chosen = Some(Chosen::Save);
                    }
                    if !list.is_empty() {
                        ui.submenu("Edit Login", |ui| {
                            for login in list {
                                if ui.push_id(("edit", &login.id), |ui| ui.menu_item(&title(login))).clicked() {
                                    chosen = Some(Chosen::Edit(login.clone()));
                                }
                            }
                        });
                    }
                }
            }
        });
        // (Why the list couldn't be read is more than a menu's line holds)
        if let Some(Err(err)) = &list {
            self.note = Some((key.to_string(), err.clone(), "danger"));
            self.listed = None;
        }
        let (Some(chosen), Some(site)) = (chosen, site) else { return };
        match chosen {
            Chosen::Fill(login) => {
                let key = key.to_string();
                self.call("site_login_fill", json!({ "id": login.id, "url": url }), move |result| {
                    Incoming::Fill(key, site, result.map(|v| (v[0].as_str().unwrap_or_default().to_string(), Secret(v[1].as_str().unwrap_or_default().to_string()))))
                });
            }
            Chosen::Save => {
                self.script = Some((key.to_string(), script("read", &site, "", "")));
                self.reading = Some((key.to_string(), site));
            }
            Chosen::Edit(login) => self.editing = Some(Editing { key: key.to_string(), login, password: Secret::default(), error: None }),
        }
        ui.request_repaint();
    }

    /// The script asked for in the site at `key`, once.
    pub fn take_script(&mut self, key: &str) -> Option<Secret> {
        self.script.take_if(|(k, _)| k == key).map(|(_, script)| script)
    }

    /// What a script answered in the site at `key`. It's the site's own word, so only text for the dialog is taken
    /// from it, and never which site it is.
    pub fn answered(&mut self, key: &str, answer: &Secret) {
        let answer: Vec<String> = serde_json::from_str(&answer.0).unwrap_or_default();
        let text = |at: usize| answer.get(at).filter(|t| t.chars().count() <= MOST_TEXT).cloned().unwrap_or_default();
        let reading = self.reading.take_if(|(k, _)| k == key);
        let mut say = |text: &str| self.note = Some((key.to_string(), text.to_string(), "warning"));
        match (answer.first().map(String::as_str), reading) {
            (Some("site"), _) => say("The website has gone to another address since, so nothing was filled or read. Try again."),
            (Some("filled" | "name"), None) => {}
            (Some("none"), None) => say("No sign-in fields were found on this page. Some sites show theirs in a part of the page that can't be reached; copy the username and password there instead."),
            // (What's typed on the page, or nothing yet: the dialog takes it either way)
            (Some("typed") | None, Some((_, site))) => {
                let (user, password) = (text(1), text(2));
                let host = site.split_once("://").map_or(site.as_str(), |(_, host)| host).to_string();
                let name = if user.is_empty() { host } else { user.clone() };
                self.editing = Some(Editing { key: key.to_string(), login: SiteLogin { name, site, user, ..SiteLogin::default() }, password: Secret(password), error: None });
            }
            _ => say("The website didn't answer. Wait for it to load, then try again."),
        }
    }

    /// What was told, and the dialogs opened, from the website at `key`.
    pub fn ui(&mut self, ui: &mut Ui, key: &str) {
        if let Some((_, text, variant)) = self.note.clone().filter(|(k, _, _)| k == key)
            && crate::widgets::alert(ui, &text, variant, true)
        {
            self.note = None;
        }
        self.edit_ui(ui, key);
        self.delete_ui(ui, key);
    }

    fn edit_ui(&mut self, ui: &mut Ui, key: &str) {
        let Some(mut e) = self.editing.take_if(|e| e.key == key) else { return };
        let new = e.login.id.is_empty();
        let variables = crate::pickers::password_variables(&self.app);
        let environments = crate::pickers::environments(&self.app);
        // (One being changed keeps its password unless another is typed; one that was a variable's has none kept)
        let had_own = !new && e.login.variable.is_empty();
        let missing = if e.login.name.trim().is_empty() {
            Some("Give it a name to save it.")
        } else if e.login.variable.is_empty() && e.password.0.is_empty() && !had_own {
            Some("Type its password, or choose the variable that holds it.")
        } else {
            None
        };
        let mut open = true;
        let answer = crate::layout::DialogForm::new(if new { "Save Login" } else { "Edit Login" }, &[Action::icon("Save Login", "check", "success").enabled(missing.is_none() && !self.saving)])
            .danger((!new).then(|| Action::icon("Delete Login", "trash", "danger")))
            .hint(missing)
            .alert(e.error.as_deref().map(|err| (err, "danger")))
            .show(ui, &mut open, |ui| {
                ui.wrapped_label(&format!("For {} only.", e.login.site));
                crate::widgets::text_field(ui, "Name", &mut e.login.name, "Admin", false);
                crate::widgets::text_field(ui, "Username", &mut e.login.user, "pat@example.com", false);
                crate::pickers::choose(ui, "Password from", KEPT_HERE, &variables, &mut e.login.variable);
                if e.login.variable.is_empty() {
                    crate::widgets::text_field(ui, "Password", &mut e.password.0, if had_own { "Kept as it is" } else { "" }, true);
                }
                crate::pickers::choose(ui, "Offered in", EVERY, &environments, &mut e.login.environment);
            });
        if answer.alert_closed {
            e.error = None;
        }
        if answer.danger {
            self.deleting = Some((e.key, e.login));
            return;
        }
        if answer.pressed == Some(0) && missing.is_none() && !self.saving {
            e.error = None;
            self.saving = true;
            let password = (!e.password.0.is_empty()).then(|| e.password.0.clone());
            self.call("site_login_save", json!({ "login": SaveLogin { login: e.login.clone(), password } }), |result| Incoming::Saved(result.map(|_| ())));
        }
        if open && answer.stays_open() {
            self.editing = Some(e);
        }
    }

    fn delete_ui(&mut self, ui: &mut Ui, key: &str) {
        let Some((_, login)) = self.deleting.clone().filter(|(k, _)| k == key) else { return };
        let mut open = true;
        let answer = ui.confirm_dialog(&mut open, "Delete Login", &format!("Delete {} for {}? Its password can't be brought back. The account on the website is left as it is.", login.name, login.site), "Delete", "Cancel");
        if answer == Some(true) {
            let key = key.to_string();
            self.call("site_login_delete", json!({ "id": login.id }), move |result| Incoming::Deleted(key, result.map(|_| ())));
        }
        if answer.is_some() || !open {
            self.deleting = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::site_view::{Command, Sites};
    use fabric_ui::{Harness, Role};
    use std::cell::RefCell;
    use std::rc::Rc;

    const KEY: &str = "p#0";
    const SITE: &str = "https://shop.example.com";

    struct Shown {
        sites: Sites,
        logins: SiteLogins,
    }

    fn app(dir: &std::path::Path) -> AppCtx {
        taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.to_path_buf()), crate::host::TestHost::default())
    }

    /// A website on a page, with its key button.
    fn shown(app: AppCtx) -> (Rc<RefCell<Shown>>, Harness<'static>) {
        let shown = Rc::new(RefCell::new(Shown { sites: Sites::default(), logins: SiteLogins::new(app, Arc::new(|| {})) }));
        let drawn = shown.clone();
        let mut harness = Harness::new(move |ui| {
            let Shown { sites, logins } = &mut *drawn.borrow_mut();
            sites.ui(ui, KEY, "https://shop.example.com/login", 200.0, "repo/dev", logins);
        });
        harness.set_size(fabric_ui::vec2(900.0, 800.0));
        harness.step();
        (shown, harness)
    }

    async fn until(harness: &mut Harness<'_>, what: &str, done: impl Fn(&Harness<'_>) -> bool) {
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while !done(harness) {
                harness.step();
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("never: {what}\n{}", harness.tree().dump()));
        harness.step();
    }

    fn login_script(shown: &Rc<RefCell<Shown>>) -> Option<String> {
        shown.borrow_mut().sites.take().1.into_iter().find_map(|(key, command)| match command {
            Command::Login(script) if key == KEY => Some(script.0),
            _ => None,
        })
    }

    fn answer(shown: &Rc<RefCell<Shown>>, harness: &mut Harness<'_>, answer: &str) {
        shown.borrow().sites.events.lock().unwrap().push((KEY.to_string(), crate::site_view::SiteEvent::Login(Secret(answer.to_string()))));
        harness.steps(2);
    }

    /// Save Login keeps what was typed on the page (asked of it by a script that sends nothing but its site), then the
    /// menu offers it, and choosing it runs the script that fills it in, checked against its site.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_login_typed_on_the_page_is_saved_and_filled_in_again() {
        let dir = tempfile::tempdir().unwrap();
        let app = app(dir.path());
        let (shown, mut harness) = shown(app.clone());
        harness.click(Role::Button, "Logins").step();
        until(&mut harness, "listed", |h| h.query(Role::MenuItem, "No logins for https://shop.example.com").is_some()).await;
        harness.click(Role::MenuItem, "Save Login…").steps(2);
        let read = login_script(&shown).expect("the page is asked for what's typed");
        assert!(read.ends_with(r#"("read", "https://shop.example.com", "", "")"#), "{}", &read[read.len() - 80..]);
        answer(&shown, &mut harness, r#"["typed","pat@example.com","pa\"ss'word"]"#);
        harness.click(Role::Button, "Save Login").step();
        until(&mut harness, "saved", |h| h.tree().dump().contains("Saved pat@example.com.")).await;
        assert!(!harness.tree().dump().contains("ss'word"));
        harness.click(Role::Button, "Logins").step();
        until(&mut harness, "offered", |h| h.query(Role::MenuItem, "pat@example.com").is_some()).await;
        harness.click(Role::MenuItem, "pat@example.com").step();
        let filled = Rc::new(RefCell::new(None));
        until(&mut harness, "filled", |_| {
            if let Some(script) = login_script(&shown) {
                *filled.borrow_mut() = Some(script);
            }
            filled.borrow().is_some()
        })
        .await;
        let script = filled.take().unwrap();
        assert!(script.ends_with(r#"("fill", "https://shop.example.com", "pat@example.com", "pa\"ss'word")"#));
        answer(&shown, &mut harness, r#"["none"]"#);
        assert!(harness.tree().dump().contains("No sign-in fields were found"));
    }

    /// A login for another environment isn't offered to fill, but can be changed; it's deleted only once asked.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_login_of_another_environment_is_changed_but_not_offered() {
        let dir = tempfile::tempdir().unwrap();
        let app = app(dir.path());
        let save = SaveLogin { login: SiteLogin { name: String::from("Live admin"), site: String::from(SITE), environment: String::from("prod"), ..SiteLogin::default() }, password: Some(String::from("kept-password")) };
        taskproxy::services::site_logins::site_login_save(&app, save).unwrap();
        let (_shown, mut harness) = shown(app.clone());
        harness.click(Role::Button, "Logins").step();
        until(&mut harness, "listed", |h| h.query(Role::MenuItem, "No logins for https://shop.example.com in dev").is_some()).await;
        assert!(harness.query(Role::MenuItem, "Live admin").is_none());
        harness.click(Role::MenuItem, "Edit Login").steps(2);
        harness.click(Role::MenuItem, "Live admin").steps(2);
        harness.click(Role::Button, "Delete Login").steps(2);
        assert_eq!(taskproxy::services::site_logins::site_logins(&app, SITE).unwrap().len(), 1, "asked first");
        harness.click(Role::Button, "Delete").step();
        until(&mut harness, "deleted", |_| taskproxy::services::site_logins::site_logins(&app, SITE).unwrap().is_empty()).await;
    }

    /// A site that went to another address since, or never answered, opens no dialog and says so, and its answer is
    /// taken for nothing but what was typed.
    #[test]
    fn a_site_that_moved_on_or_never_answered_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let mut logins = SiteLogins::new(app(dir.path()), Arc::new(|| {}));
        for (says, told) in [(r#"["site"]"#, "another address"), ("", "didn't answer"), (r#"{"evil":1}"#, "didn't answer")] {
            logins.note = None;
            logins.answered(KEY, &Secret(says.to_string()));
            assert!(logins.note.as_ref().is_some_and(|(_, text, _)| text.contains(told)), "{says}");
            assert!(logins.editing.is_none());
        }
        logins.reading = Some((KEY.to_string(), SITE.to_string()));
        logins.answered(KEY, &Secret(format!(r#"["typed","pat","{}","https://other.example.com"]"#, "x".repeat(MOST_TEXT + 1))));
        let editing = logins.editing.as_ref().expect("its dialog");
        assert_eq!((editing.login.site.as_str(), editing.login.user.as_str(), editing.password.0.as_str()), (SITE, "pat", ""));
        assert_eq!(format!("{:?}", script("fill", SITE, "pat", "secret")), "***");
    }
}
