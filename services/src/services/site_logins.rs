//! Logins kept for websites shown in pages: for each, the site it's for (its exact scheme, host and port), a username,
//! and a password kept here or read from one of Task Proxy's variables. They're kept on this computer in an encrypted
//! file of their own, never in a project. Only this computer's window asks for them, and a password leaves here only to
//! be filled into its own site (`site_login_fill`): the list says nothing of it.

use crate::prelude::*;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

/// The file they're kept in, in the app's data folder.
const FILE: &str = "site-logins.enc";
/// The longest a name, username or password kept may be (a page gives what's typed in its fields).
pub const MOST_TEXT: usize = 2000;
/// One change at a time: each reads the file, changes it and writes it.
static CHANGING: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// A login as it's kept.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Kept {
    id: String,
    name: String,
    site: String,
    user: String,
    password: String,
    /// The variable its password is read from, in place of one kept here.
    variable: String,
    /// The only environment it's offered in, or empty for every one.
    environment: String,
}

/// A login as it's listed: everything but its password.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SiteLogin {
    pub id: String,
    pub name: String,
    pub site: String,
    pub user: String,
    pub variable: String,
    pub environment: String,
}

/// A login to save: an empty `id` makes one, and no `password` leaves the one kept as it is.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SaveLogin {
    #[serde(flatten)]
    pub login: SiteLogin,
    pub password: Option<String>,
}

/// The site an address is on, as logins are kept for it: its scheme, host and port (`https://example.com`,
/// `http://localhost:3000`). None for anything but a web address.
pub fn site_of(url: &str) -> Option<String> {
    let url = url::Url::parse(url.trim()).ok()?;
    (matches!(url.scheme(), "http" | "https") && url.host_str().is_some_and(|h| !h.is_empty())).then(|| url.origin().ascii_serialization())
}

fn file(app: &AppCtx) -> Result<PathBuf, String> {
    Ok(crate::appdata::app_data_dir(app)?.join(FILE))
}

/// The logins kept. A file that can't be read is an error, never taken for none, which a save would then replace.
fn read(app: &AppCtx) -> Result<Vec<Kept>, String> {
    let unread = |err: String| format!("The saved logins couldn't be read, so they were left as they are: {err}");
    match crate::appdata::read_encrypted_now(&file(app)?).map_err(unread)? {
        Some(bytes) => serde_json::from_slice(&bytes).map_err(|err| unread(err.to_string())),
        None => Ok(Vec::new()),
    }
}

fn write(app: &AppCtx, all: &[Kept]) -> Result<(), String> {
    crate::appdata::write_encrypted_now(&file(app)?, &serde_json::to_vec(all).map_err(|err| err.to_string())?)
}

fn listed(kept: &Kept) -> SiteLogin {
    SiteLogin { id: kept.id.clone(), name: kept.name.clone(), site: kept.site.clone(), user: kept.user.clone(), variable: kept.variable.clone(), environment: kept.environment.clone() }
}

/// The logins for `url`'s site, by name, without their passwords, in whichever environment (the one filled is checked,
/// `site_login_fill`).
pub fn site_logins(app: &AppCtx, url: &str) -> Result<Vec<SiteLogin>, String> {
    let Some(site) = site_of(url) else { return Ok(Vec::new()) };
    let mut found: Vec<SiteLogin> = read(app)?.iter().filter(|k| k.site == site).map(listed).collect();
    found.sort_by_key(|l| l.name.to_lowercase());
    Ok(found)
}

/// Saves a login, and answers it as kept.
pub fn site_login_save(app: &AppCtx, save: SaveLogin) -> Result<SiteLogin, String> {
    let SaveLogin { login, password } = save;
    let site = site_of(&login.site).ok_or("A login needs its website's address, such as https://example.com.")?;
    let name = login.name.trim();
    if name.is_empty() {
        return Err(String::from("Give the login a name."));
    }
    let long = |text: &str| text.chars().count() > MOST_TEXT;
    if long(name) || long(&login.user) || password.as_deref().is_some_and(long) {
        return Err(format!("A login's name, username and password may be {MOST_TEXT} characters at most."));
    }
    let _changing = CHANGING.lock().map_err(|err| err.to_string())?;
    let mut all = read(app)?;
    let at = all.iter().position(|k| !login.id.is_empty() && k.id == login.id);
    if at.is_none() && !login.id.is_empty() {
        return Err(String::from("That login was deleted."));
    }
    // (Read from a variable, none is kept here)
    let kept_password = match (&login.variable, password, at) {
        (variable, _, _) if !variable.is_empty() => String::new(),
        (_, Some(password), _) => password,
        (_, None, Some(at)) => all[at].password.clone(),
        (_, None, None) => String::new(),
    };
    if login.variable.is_empty() && kept_password.is_empty() {
        return Err(String::from("Type the login's password, or choose the variable that holds it."));
    }
    let kept = Kept {
        id: if login.id.is_empty() { uuid::Uuid::now_v7().simple().to_string() } else { login.id.clone() },
        name: name.to_string(),
        site,
        user: login.user.clone(),
        password: kept_password,
        variable: login.variable.clone(),
        environment: login.environment.clone(),
    };
    let answer = listed(&kept);
    match at {
        Some(at) => all[at] = kept,
        None => all.push(kept),
    }
    write(app, &all)?;
    Ok(answer)
}

pub fn site_login_delete(app: &AppCtx, id: &str) -> Result<(), String> {
    let _changing = CHANGING.lock().map_err(|err| err.to_string())?;
    let mut all = read(app)?;
    all.retain(|k| k.id != id);
    write(app, &all)
}

/// The username and password of login `id`, to fill into the page at `url`: refused on any site but its own, and in
/// an environment it isn't for.
pub fn site_login_fill(app: &AppCtx, id: &str, url: &str) -> Result<(String, String), String> {
    let kept = read(app)?.into_iter().find(|k| k.id == id).ok_or("That login was deleted.")?;
    if site_of(url).as_deref() != Some(kept.site.as_str()) {
        return Err(format!("{} is only for {}.", kept.name, kept.site));
    }
    let (_, project, _, global) = super::page_requests::current(app)?;
    let active = crate::remote::variable_sync::environments(&project).1;
    if !kept.environment.is_empty() && kept.environment != active {
        return Err(format!("{} is only for {}, and {active} is active.", kept.name, kept.environment));
    }
    let password = if kept.variable.is_empty() {
        kept.password
    } else {
        super::variable_names::value_named(&kept.variable, &project, &global)
            .filter(|value| !value.is_empty())
            .ok_or_else(|| format!("{}'s password variable {} has no value here: set it in Variables.", kept.name, kept.variable))?
    };
    // (Known as a secret from now on, so it's masked wherever one would be)
    crate::services::secrets::remember_filled([password.clone()]);
    Ok((kept.user, password))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn login(site: &str, name: &str, password: Option<&str>) -> SaveLogin {
        SaveLogin { login: SiteLogin { name: name.into(), site: site.into(), user: String::from("pat@example.com"), ..SiteLogin::default() }, password: password.map(String::from) }
    }

    #[test]
    fn a_site_is_its_scheme_host_and_port() {
        assert_eq!(site_of("https://Example.com:443/sign-in?x=1").as_deref(), Some("https://example.com"));
        assert_eq!(site_of("http://localhost:3000/a").as_deref(), Some("http://localhost:3000"));
        for not in ["about:blank", "file:///etc/passwd", "javascript:alert(1)", "data:text/html,x", "example.com", ""] {
            assert_eq!(site_of(not), None, "{not}");
        }
        // (What's before an @ is a username, not the host)
        assert_eq!(site_of("https://example.com@evil.test/").as_deref(), Some("https://evil.test"));
    }

    /// A login is listed only for its own site, without its password, filled only there, and its password is kept
    /// through a change that gives none; the file on disk holds none of it as plain text.
    #[test]
    fn a_login_is_given_only_to_its_own_site() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let saved = site_login_save(&app, login("https://shop.example.com/login", "Admin", Some("hunter2-long"))).unwrap();
        assert_eq!(saved.site, "https://shop.example.com");
        let listed = site_logins(&app, "https://shop.example.com/other").unwrap();
        assert_eq!(listed, vec![saved.clone()]);
        assert!(!serde_json::to_string(&listed).unwrap().contains("hunter2"));
        for other in ["http://shop.example.com/", "https://shop.example.com:8443/", "https://example.com/", "https://shop.example.com.evil.test/", "about:blank"] {
            assert!(site_logins(&app, other).unwrap().is_empty(), "{other}");
            assert!(site_login_fill(&app, &saved.id, other).unwrap_err().contains("is only for https://shop.example.com"), "{other}");
        }
        let mut renamed = login("https://shop.example.com", "Owner", None);
        renamed.login.id = saved.id.clone();
        site_login_save(&app, renamed).unwrap();
        assert_eq!(site_login_fill(&app, &saved.id, "https://shop.example.com/login").unwrap(), (String::from("pat@example.com"), String::from("hunter2-long")));
        assert_eq!(site_logins(&app, "https://shop.example.com").unwrap()[0].name, "Owner");
        let bytes = std::fs::read(file(&app).unwrap()).unwrap();
        assert!(!bytes.windows(7).any(|w| w == b"hunter2") && !bytes.windows(4).any(|w| w == b"shop"));
        site_login_delete(&app, &saved.id).unwrap();
        assert!(site_login_fill(&app, &saved.id, "https://shop.example.com").unwrap_err().contains("deleted"));
    }

    /// A login's password can be a variable's, read as it's filled, and a login can be for one environment only.
    #[test]
    fn a_login_reads_its_password_from_a_variable_in_its_environment() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let mut save = login("http://localhost:3000", "Test user", Some("never kept"));
        save.login.variable = String::from("SITE_PASSWORD");
        save.login.environment = String::from("dev");
        let id = site_login_save(&app, save).unwrap().id;
        assert!(site_login_fill(&app, &id, "http://localhost:3000").unwrap_err().contains("SITE_PASSWORD has no value here"));
        app.state::<crate::datatypes::SharedAppData>().lock().unwrap().data.insert(String::from("sitePassword"), json!("from-variable"));
        assert_eq!(site_login_fill(&app, &id, "http://localhost:3000").unwrap().1, "from-variable");
        {
            let mut project = app.state::<crate::datatypes::CurrentProject>().lock().unwrap();
            project.data.insert(String::from("_environments"), json!([{ "name": "dev" }, { "name": "prod" }]));
            project.data.insert(String::from("_activeEnvironment"), json!("prod"));
        }
        assert!(site_login_fill(&app, &id, "http://localhost:3000").unwrap_err().contains("is only for dev"));
    }

    /// The variable chosen is the one filled, beside one spelled alike (2026-12-15: `admin_pw` was filled with
    /// `adminPW`'s).
    #[test]
    fn a_login_fills_the_variable_chosen_not_one_spelled_alike() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        {
            let mut project = app.state::<crate::datatypes::CurrentProject>().lock().unwrap();
            project.data.insert(String::from("admin_pw"), json!("first-password"));
            project.data.insert(String::from("adminPW"), json!("second-password"));
        }
        for (variable, password) in [("admin_pw", "first-password"), ("adminPW", "second-password")] {
            let mut save = login("http://localhost:3000", variable, None);
            save.login.variable = String::from(variable);
            let id = site_login_save(&app, save).unwrap().id;
            assert_eq!(site_login_fill(&app, &id, "http://localhost:3000").unwrap().1, password);
        }
    }

    #[test]
    fn a_login_needs_a_site_a_name_and_a_password() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        assert!(site_login_save(&app, login("not a site", "A", Some("x"))).unwrap_err().contains("website's address"));
        assert!(site_login_save(&app, login("https://example.com", " ", Some("x"))).unwrap_err().contains("name"));
        assert!(site_login_save(&app, login("https://example.com", "A", None)).unwrap_err().contains("password"));
        assert!(site_login_save(&app, login("https://example.com", "A", Some(&"x".repeat(MOST_TEXT + 1)))).unwrap_err().contains("at most"));
        assert!(site_logins(&app, "https://example.com").unwrap().is_empty());
    }

    /// Logins the key can't open are never taken for none and replaced.
    #[test]
    fn logins_that_cannot_be_read_are_left_as_they_are() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let path = file(&app).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"encrypted with another key altogether").unwrap();
        assert!(site_login_save(&app, login("https://example.com", "A", Some("x"))).unwrap_err().contains("left as they are"));
        assert_eq!(std::fs::read(&path).unwrap(), b"encrypted with another key altogether");
    }
}
