//! The Tools drawer's Account tab, as the web one is (`account-panel.js`, `account.js`): the Stoic Dreams sign-in at
//! the top (Sign In opens StoicDreams.com to approve a code shown on both; signed in, Your Account offers Sign Out),
//! then Remote Connections (`remote.rs`), which needs the account: signed in, its settings; signed out, what it is and
//! the sign-in. The copyright and Powered by are at the bottom.

use fabric_ui::{Rect, Ui, vec2};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// The account: None until read, then the account (its name, and whether Stoic Dreams can't be reached), or nothing.
type Read = Option<Option<(String, bool)>>;

enum Incoming {
    Account(Option<(String, bool)>),
    /// A sign-in started: the code to check and the page to approve it on, and whether the browser opened it.
    Started { code: String, url: String, opened: bool },
    /// The sign-in ended: signed in as, or why not (None: cancelled).
    Ended(Result<Option<(String, bool)>, String>),
    Note(String, &'static str),
}

/// The account as `myfi_account` answers it.
fn account_of(value: &Value) -> Option<(String, bool)> {
    let name = value["displayName"].as_str()?;
    Some((name.to_string(), value["offline"].as_bool().unwrap_or(false)))
}

/// The copyright, as the web Account tab says it: `© 2016-2026 Stoic Dreams All Rights Reserved`.
pub fn copyright(since: i32, now: i32, company: &str) -> String {
    let years = if since < now { format!("{since}-{now}") } else { now.to_string() };
    format!("© {years} {company} All Rights Reserved")
}

pub struct Account {
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    pub account: Read,
    asked: bool,
    /// A sign-in waiting to be approved: its code and page, and whether the browser opened it.
    pub signing_in: Option<(String, String, bool)>,
    /// Your Account is open.
    pub showing: bool,
    pub note: Option<(String, &'static str)>,
    /// Remote Connections, shown while signed in.
    pub remote: crate::remote::Remote,
}

/// What Remote Connections is, shown in its settings' place while signed out.
pub const REMOTE_EXPLAINED: [&str; 4] = [
    "Remote Connections lets you use this computer's Task Proxy from a browser on www.taskproxy.com, or from another of your computers running Task Proxy.",
    "A browser signed in to your account connects without asking. Another computer asks first, and connects only once you approve it here, after checking the code it shows. You choose what each may do: View, Work, or Commit.",
    "Variables can sync between your computers too. Their values pass only directly between your computers, never through Stoic Dreams' servers.",
    "It needs a Stoic Dreams account, signed in on each computer and browser.",
];

impl Account {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Account {
        let remote = crate::remote::Remote::new(app.clone(), wake.clone());
        Account { app, inbox: Arc::default(), wake, account: None, asked: false, signing_in: None, showing: false, note: None, remote }
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Option<Incoming> + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await,
                Err(err) => Err(err),
            };
            if let Some(item) = then(result)
                && let Ok(mut inbox) = inbox.lock()
            {
                inbox.push(item);
            }
            wake();
        });
    }

    fn read(&mut self) {
        self.asked = true;
        self.call("myfi_account", json!({}), |r| Some(Incoming::Account(r.ok().as_ref().and_then(account_of))));
    }

    /// Starts signing in: StoicDreams.com opens to approve it, and the code shows here until it's approved.
    pub fn sign_in(&mut self) {
        if self.signing_in.is_some() {
            return;
        }
        self.note = None;
        self.call("myfi_sign_in_start", json!({}), |r| {
            Some(match r {
                Ok(v) => Incoming::Started {
                    code: v["code"].as_str().unwrap_or_default().to_string(),
                    url: v["url"].as_str().unwrap_or_default().to_string(),
                    opened: v["opened"].as_bool().unwrap_or(false),
                },
                Err(err) => Incoming::Note(err, "warning"),
            })
        });
    }

    fn receive(&mut self, item: Incoming) {
        match item {
            Incoming::Account(account) => self.account = Some(account),
            Incoming::Started { code, url, opened } => {
                self.signing_in = Some((code, url, opened));
                self.call("myfi_sign_in_wait", json!({}), |r| Some(Incoming::Ended(r.map(|v| account_of(&v)))));
            }
            Incoming::Ended(result) => {
                if self.signing_in.take().is_none() {
                    return;
                }
                match result {
                    Ok(Some(account)) => {
                        self.note = Some((format!("Signed in as {}.", account.0), "success"));
                        self.account = Some(Some(account));
                    }
                    Ok(None) => {}
                    Err(err) => self.note = Some((err, "warning")),
                }
            }
            Incoming::Note(note, variant) => self.note = Some((note, variant)),
        }
    }

    pub fn ui(&mut self, ui: &mut Ui) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            self.receive(item);
        }
        if !self.asked {
            self.read();
        }
        let area = ui.max_rect();
        let theme = ui.theme().clone();
        // The sign-in, labelled, at the top
        let (spec, label) = match &self.account {
            Some(Some((name, offline))) => (
                format!("user-check|theme:{}|fill|backing|bordered", if *offline { "warning" } else { "success" }),
                if *offline { format!("Signed in as {name} (Stoic Dreams can't be reached right now)") } else { format!("Signed in as {name}") },
            ),
            _ => (String::from("user|theme:tertiary|backing|bordered"), String::from("Sign in to Stoic Dreams")),
        };
        ui.horizontal(|ui| {
            if crate::icons::button(ui, &spec, 40.0, &label).clicked() {
                self.open();
            }
            if crate::widgets::link(ui, &label).clicked() {
                self.open();
            }
        });
        if let Some((note, variant)) = self.note.clone()
            && crate::widgets::alert(ui, &note, variant, true)
        {
            self.note = None;
        }
        if let Some((code, url, opened)) = self.signing_in.clone() {
            self.sign_in_ui(ui, &code, &url, opened);
        } else if self.showing
            && let Some(Some((name, offline))) = self.account.clone()
        {
            self.account_ui(ui, &name, offline);
        }
        // Remote Connections, above the foot
        let foot = Rect::from_min_max(vec2(area.min.x, area.max.y - theme.row_height * 2.0), area.max);
        let room = (foot.min.y - ui.cursor().y - 8.0).max(theme.row_height * 3.0);
        let signed_in = matches!(self.account, Some(Some(_)));
        let reading = self.account.is_none();
        ui.add_space(8.0);
        ui.scroll_area("account-remote", room, |ui| {
            // Signed out: Sign In at the right of the section's title
            let actions: Vec<crate::widgets::Action> = if !signed_in && !reading && self.signing_in.is_none() { vec![crate::widgets::Action::icon("Sign In", "user", "primary")] } else { Vec::new() };
            let pressed = crate::layout::section_header(ui, "Remote Connections", &actions);
            if signed_in {
                self.remote.ui(ui);
            } else if !reading {
                for line in REMOTE_EXPLAINED {
                    ui.wrapped_label(line);
                }
            }
            if pressed.first().is_some_and(|r| r.clicked()) {
                self.sign_in();
            }
        });
        // The copyright and Powered by, at the bottom
        let mut f = ui.child_ui(foot, fabric_ui::Direction::Vertical);
        let now = taskproxy::shell_view::current_year();
        f.small(&copyright(2016, now, "Stoic Dreams"));
        f.horizontal(|ui| {
            ui.small("Powered by");
            if crate::widgets::link(ui, "Web UI").clicked() {
                self.call("open_url", json!({ "url": "https://webui.stoicdreams.com" }), |r| r.err().map(|err| Incoming::Note(format!("The page couldn't be opened: {err}"), "danger")));
            }
        });
    }

    fn open(&mut self) {
        match &self.account {
            Some(Some(_)) => self.showing = !self.showing,
            _ => self.sign_in(),
        }
    }

    /// Signing in: the code the page should show (copied when clicked), the page's address when the browser didn't
    /// open it, Cancel, and Open the Page.
    fn sign_in_ui(&mut self, ui: &mut Ui, code: &str, url: &str, opened: bool) {
        let bg = ui.theme().group_bg;
        ui.frame(bg, 10.0, |ui| {
            crate::widgets::strong(ui, "Sign In");
            ui.wrapped_label(if opened {
                "Your browser opened StoicDreams.com. Sign in there if it asks, then approve the sign-in if it shows this code:"
            } else {
                "Your browser didn't open, so open this page in it. Sign in there if it asks, then approve the sign-in if it shows this code:"
            });
            if !opened {
                ui.horizontal_wrapped(|ui| {
                    ui.label(url);
                    if ui.small_button("Copy Link").clicked() {
                        let url = url.to_string();
                        self.call("copy_text", json!({ "text": url }), |r| Some(match r {
                            Ok(_) => Incoming::Note(String::from("Copied the link."), "success"),
                            Err(err) => Incoming::Note(err, "danger"),
                        }));
                    }
                });
            }
            let r = crate::widgets::button(ui, code, "secondary");
            ui.tooltip(&r, "Copy the code");
            if r.clicked() {
                let code = code.to_string();
                self.call("copy_text", json!({ "text": code }), |r| Some(match r {
                    Ok(_) => Incoming::Note(String::from("Copied the code."), "success"),
                    Err(err) => Incoming::Note(err, "danger"),
                }));
            }
            ui.wrapped_label("Select the code to copy it. This closes by itself once you approve.");
            let open_page = crate::widgets::Action::new(if opened { "Open the Page Again" } else { "Open the Page" }, "primary");
            let (cancel, open) = crate::widgets::action_row(ui, |ui| ui.button("Cancel"), &[open_page]);
            if cancel.clicked() {
                self.signing_in = None;
                self.call("myfi_sign_in_cancel", json!({}), |_| None);
            }
            if open[0].clicked() {
                let url = url.to_string();
                self.call("open_url", json!({ "url": url }), |r| r.err().map(|err| Incoming::Note(format!("The page couldn't be opened: {err}. Copy its link to open it in a browser."), "danger")));
            }
        });
    }

    /// Your Account: who's signed in, and Sign Out.
    fn account_ui(&mut self, ui: &mut Ui, name: &str, offline: bool) {
        let bg = ui.theme().group_bg;
        ui.frame(bg, 10.0, |ui| {
            crate::widgets::strong(ui, "Your Account");
            ui.wrapped_label(&format!("Task Proxy is signed in as {name}."));
            if offline {
                ui.wrapped_label("Stoic Dreams can't be reached right now, so this is the account saved on this computer.");
            }
            ui.wrapped_label("Signing out forgets this sign-in on this computer.");
            let (close, out) = crate::widgets::action_row(ui, |ui| ui.button("Close"), &[crate::widgets::Action::new("Sign Out", "primary")]);
            if close.clicked() {
                self.showing = false;
            }
            if out[0].clicked() {
                self.showing = false;
                self.call("myfi_sign_out", json!({}), |r| {
                    Some(match r {
                        Ok(_) => Incoming::Account(None),
                        Err(err) => Incoming::Note(err, "danger"),
                    })
                });
                self.note = Some((String::from("Task Proxy is signed out of your Stoic Dreams account."), "info"));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copyright_and_the_account_read_as_the_web_tab_has_them() {
        assert_eq!(copyright(2016, 2026, "Stoic Dreams"), "© 2016-2026 Stoic Dreams All Rights Reserved");
        assert_eq!(copyright(2026, 2026, "Stoic Dreams"), "© 2026 Stoic Dreams All Rights Reserved");
        assert_eq!(account_of(&json!({ "displayName": "Sam", "offline": true })), Some((String::from("Sam"), true)));
        assert_eq!(account_of(&Value::Null), None);
    }

    #[test]
    fn signed_out_it_offers_to_sign_in() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let account = std::rc::Rc::new(std::cell::RefCell::new(Account::new(app, Arc::new(|| {}))));
        account.borrow_mut().asked = true;
        account.borrow_mut().account = Some(None);
        let drawn = account.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(400.0, 600.0)).step();
        assert!(harness.query(fabric_ui::Role::Button, "Sign in to Stoic Dreams").is_some());
        // Signed out, Remote Connections is explained, with none of its settings
        assert!(harness.query(fabric_ui::Role::Label, REMOTE_EXPLAINED[0]).is_some());
        assert!(harness.query(fabric_ui::Role::Button, "Sign In").is_some());
        assert!(harness.query(fabric_ui::Role::Button, "Turn On").is_none());
        // A code waiting for approval shows, and Cancel ends it
        account.borrow_mut().signing_in = Some((String::from("M7A-JQF"), String::from("https://www.stoicdreams.com/x"), true));
        harness.step();
        assert!(harness.query(fabric_ui::Role::Button, "M7A-JQF").is_some());
        harness.click(fabric_ui::Role::Button, "Cancel").step();
        assert!(account.borrow().signing_in.is_none());
    }

    /// Signed in, Remote Connections' settings show in the explanation's place, and signing out switches back at once.
    #[test]
    fn signed_in_it_shows_remote_connections_and_signing_out_explains_it_again() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let account = std::rc::Rc::new(std::cell::RefCell::new(Account::new(app, Arc::new(|| {}))));
        account.borrow_mut().asked = true;
        account.borrow_mut().account = Some(Some((String::from("Sam"), false)));
        let drawn = account.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(400.0, 900.0)).step();
        let started = std::time::Instant::now();
        while harness.query(fabric_ui::Role::Button, "Turn On").is_none() {
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "{}", harness.tree().dump());
            std::thread::sleep(std::time::Duration::from_millis(5));
            harness.step();
        }
        assert!(harness.query(fabric_ui::Role::Label, REMOTE_EXPLAINED[0]).is_none());
        account.borrow_mut().receive(Incoming::Account(None));
        harness.step();
        assert!(harness.query(fabric_ui::Role::Button, "Turn On").is_none());
        assert!(harness.query(fabric_ui::Role::Label, REMOTE_EXPLAINED[0]).is_some());
    }
}
