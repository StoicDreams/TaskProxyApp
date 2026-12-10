//! Managing a project's pages from where they are: New Page, Rename, Move Up and Down, and Delete Page (its file to
//! the system's trash), from the page bar's Page menu and a nav link's or folder's context menu, without going through
//! the Navigation Manager. Each asks first in a dialog (Cancel at the left, the action
//! at the right), then saves the navigation (`shell_view::save_navigation`, as the Navigation Manager's Save does) and
//! the page's file (its title kept in its front matter), and says what it did.

use crate::nav_manager::{At, get, shift};
use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::page_format::{self, Page};
use taskproxy::shell_view::NavLink;

/// What a new page is called until it's named.
pub const NEW_PAGE: &str = "New Page";
/// A new page's icon in the navigation.
const PAGE_ICON: &str = "file";

/// A navigation to save: as the shell reads it, or as the web app keeps it (JSON, an import's).
pub enum Navigation {
    Links(Vec<NavLink>),
    Value(Value),
}

/// What's said when another project was opened before a change made in one could be saved.
pub const ANOTHER_OPENED: &str = taskproxy::shell_view::ANOTHER_PROJECT;

/// The id of the project open now.
pub fn open_project_id(app: &AppCtx) -> Option<String> {
    taskproxy::shell_view::project_variables(app).map(|(id, _)| id)
}

/// Refuses (`ANOTHER_OPENED`) unless `project` is the one open now: a change made in one never lands in another.
pub fn require_open(app: &AppCtx, project: &str) -> Result<(), String> {
    if open_project_id(app).as_deref() == Some(project) { Ok(()) } else { Err(String::from(ANOTHER_OPENED)) }
}

/// Saves `navigation` as project `project`'s, in turn with the data patches sent before it (so two quick saves land
/// in the order made: `taskproxy::app::spawn_ordered`), and only while that project is the one open.
pub async fn save_navigation_in(app: &AppCtx, project: &str, navigation: Navigation) -> Result<String, String> {
    let (app, project) = (app.clone(), project.to_string());
    in_turn(app.turns(), async move {
        require_open(&app, &project)?;
        match navigation {
            Navigation::Links(nav) => taskproxy::shell_view::save_navigation(&app, &project, &nav).await,
            Navigation::Value(nav) => taskproxy::shell_view::save_navigation_value(&app, &project, nav).await,
        }
    })
    .await
}

/// Runs `work` in turn with the data patches sent before it (`taskproxy::app::spawn_ordered`), and gives its answer.
/// Never awaited from work that is itself in turn, which would wait for itself.
pub async fn in_turn<T: Send + 'static>(turns: std::sync::Arc<taskproxy::app::OrderedTurns>, work: impl std::future::Future<Output = Result<T, String>> + Send + 'static) -> Result<T, String> {
    let (said, heard) = tokio::sync::oneshot::channel();
    taskproxy::app::spawn_ordered(turns, async move {
        let _ = said.send(work.await);
    });
    heard.await.unwrap_or_else(|_| Err(String::from("The app is closing.")))
}

/// Where the first link to `url` is in the navigation.
pub fn find_url(nav: &[NavLink], url: &str) -> Option<At> {
    for (index, link) in nav.iter().enumerate() {
        if link.url.as_deref() == Some(url) {
            return Some(vec![index]);
        }
        if let Some(mut inner) = find_url(&link.children, url) {
            inner.insert(0, index);
            return Some(inner);
        }
    }
    None
}

fn list_at<'a>(nav: &'a mut Vec<NavLink>, parent: &[usize]) -> Option<&'a mut Vec<NavLink>> {
    let mut list = nav;
    for index in parent {
        list = &mut list.get_mut(*index)?.children;
    }
    Some(list)
}

/// Puts `link` in the navigation: after the item at `after` in its list, first in the folder at `into`, or (neither)
/// at the end. Where it is now.
pub fn insert(nav: &mut Vec<NavLink>, link: NavLink, after: Option<&[usize]>, into: Option<&[usize]>) -> At {
    if let Some(folder) = into
        && get(nav, folder).is_some_and(|f| f.url.is_none())
        && let Some(list) = list_at(nav, folder)
    {
        list.insert(0, link);
        let mut at = folder.to_vec();
        at.push(0);
        return at;
    }
    if let Some(after) = after
        && let Some((index, parent)) = after.split_last()
        && let Some(list) = list_at(nav, parent)
        && *index < list.len()
    {
        list.insert(index + 1, link);
        let mut at = parent.to_vec();
        at.push(index + 1);
        return at;
    }
    nav.push(link);
    vec![nav.len() - 1]
}

/// Names every link to `url` `name`; how many there were.
pub fn rename_url(nav: &mut [NavLink], url: &str, name: &str) -> usize {
    let mut count = 0;
    for link in nav.iter_mut() {
        if link.url.as_deref() == Some(url) {
            link.name = name.to_string();
            count += 1;
        }
        count += rename_url(&mut link.children, url, name);
    }
    count
}

/// Takes every link to `url` out of the navigation; how many there were.
pub fn remove_url(nav: &mut Vec<NavLink>, url: &str) -> usize {
    let before = nav.len();
    nav.retain(|link| link.url.as_deref() != Some(url));
    let mut count = before - nav.len();
    for link in nav.iter_mut() {
        count += remove_url(&mut link.children, url);
    }
    count
}

/// A page's file, from its route (`/id`).
pub fn page_file(url: &str) -> String {
    format!(".taskproxy/pages/{}.md", url.trim_start_matches('/'))
}

/// What's renamed: a page (by its route) or a folder (by its place).
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    Page(String),
    Folder(At),
}

/// A question asked before a page is made, renamed or deleted.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// A new page, named `name`, after the item at `after` or first in the folder at `into`.
    New { name: String, after: Option<At>, into: Option<At> },
    Rename { target: Target, name: String },
    /// Delete the page at this route, named this.
    Delete { url: String, name: String },
}

/// What was done, off the window's thread.
enum Done {
    /// A page made: go to it.
    Created(String),
    /// A page's title changed in its file (its id, the title, the file's text now).
    Renamed { id: String, title: String, text: String },
    /// A page deleted (its route).
    Deleted(String),
    Note(String, &'static str),
}

pub struct PageManage {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Done>>>,
    /// The question asked now.
    pub ask: Option<Ask>,
    /// What to say, for the shell's alerts.
    pub notes: Vec<(String, &'static str)>,
    /// A page to go to (one just made).
    pub follow: Option<String>,
    /// A page whose title changed in its file, for the page shown to take: its id, title and file's text.
    pub renamed: Option<(String, String, String)>,
    /// A page deleted (its route), for the shell to leave it when it's shown.
    pub deleted: Option<String>,
    /// The question was just asked: its Name field takes focus.
    focus_name: bool,
}

impl PageManage {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> PageManage {
        PageManage { app, wake, inbox: Arc::default(), ask: None, notes: Vec::new(), follow: None, renamed: None, deleted: None, focus_name: false }
    }

    fn nav(&self) -> Vec<NavLink> {
        taskproxy::shell_view::open_project(&self.app).map(|o| o.navigation).unwrap_or_default()
    }

    /// The project open now, which a change made now is saved in.
    fn project(&self) -> String {
        open_project_id(&self.app).unwrap_or_default()
    }

    /// Asks for a new page's name: after the page at `after_url`, first in the folder at `into`, or at the end.
    pub fn ask_new(&mut self, after_url: Option<&str>, into: Option<At>) {
        let after = after_url.and_then(|url| find_url(&self.nav(), url));
        self.ask = Some(Ask::New { name: String::new(), after, into });
        self.focus_name = true;
    }

    /// Asks for a page's new name (its route), or a folder's (its place).
    pub fn ask_rename(&mut self, target: Target) {
        let nav = self.nav();
        let name = match &target {
            Target::Page(url) => find_url(&nav, url).and_then(|at| get(&nav, &at).map(|l| l.name.clone())),
            Target::Folder(at) => get(&nav, at).map(|l| l.name.clone()),
        };
        self.ask = Some(Ask::Rename { target, name: name.unwrap_or_default() });
        self.focus_name = true;
    }

    /// Asks before deleting the page at `url`.
    pub fn ask_delete(&mut self, url: &str) {
        let nav = self.nav();
        let name = find_url(&nav, url).and_then(|at| get(&nav, &at).map(|l| l.name.clone())).filter(|n| !n.is_empty()).unwrap_or_else(|| String::from("this page"));
        self.ask = Some(Ask::Delete { url: url.to_string(), name });
    }

    /// Moves the item at `at` up or down its list, and saves the navigation.
    pub fn shift(&mut self, at: &[usize], up: bool) {
        let mut nav = self.nav();
        if shift(&mut nav, at, up).is_some() {
            self.save_nav(nav, None);
        }
    }

    /// Saves `nav` as the open project's navigation, then sends `then` (or says it couldn't).
    fn save_nav(&self, nav: Vec<NavLink>, then: Option<Done>) {
        let (app, inbox, wake, project) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), self.project());
        taskproxy::app::spawn(async move {
            let done = match save_navigation_in(&app, &project, Navigation::Links(nav)).await {
                Ok(_) => then,
                Err(err) => Some(Done::Note(err, "danger")),
            };
            if let (Some(done), Ok(mut inbox)) = (done, inbox.lock()) {
                inbox.push(done);
            }
            wake();
        });
    }

    fn run(&self, work: impl std::future::Future<Output = Result<Done, String>> + Send + 'static) {
        let (inbox, wake) = (self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let done = work.await.unwrap_or_else(|err| Done::Note(err, "danger"));
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(done);
            }
            wake();
        });
    }

    /// Makes a page named `name`: its file (the title in its front matter), then its link, then goes to it.
    fn create(&self, name: &str, after: Option<At>, into: Option<At>) {
        let url = format!("/{}", taskproxy::shell_view::new_page_id());
        let mut nav = self.nav();
        insert(&mut nav, NavLink { name: name.to_string(), icon: String::from(PAGE_ICON), url: Some(url.clone()), children: Vec::new() }, after.as_deref(), into.as_deref());
        let text = page_format::write(&Page { title: name.to_string(), ..Page::default() });
        let (app, project) = (self.app.clone(), self.project());
        self.run(async move {
            require_open(&app, &project)?;
            command(&app, "save_page_file", json!({ "filePath": page_file(&url), "contents": text })).await?;
            save_navigation_in(&app, &project, Navigation::Links(nav)).await?;
            Ok(Done::Created(url))
        });
    }

    /// Renames a page's links and its title (in its file, when it has one), or a folder.
    fn rename(&self, target: Target, name: &str) {
        let mut nav = self.nav();
        match target {
            Target::Folder(at) => {
                if let Some(folder) = list_at(&mut nav, &at[..at.len().saturating_sub(1)]).and_then(|list| list.get_mut(*at.last().unwrap_or(&usize::MAX))) {
                    folder.name = name.to_string();
                }
                self.save_nav(nav, Some(Done::Note(format!("Renamed the folder {name}."), "success")));
            }
            Target::Page(url) => {
                rename_url(&mut nav, &url, name);
                let (app, name, project) = (self.app.clone(), name.to_string(), self.project());
                self.run(async move {
                    save_navigation_in(&app, &project, Navigation::Links(nav)).await?;
                    let file = page_file(&url);
                    // (A page added to the navigation has no file until it's saved: its title waits for it)
                    let Ok(text) = command(&app, "get_project_file", json!({ "filePath": file })).await else {
                        return Ok(Done::Note(format!("Renamed the page {name}."), "success"));
                    };
                    let mut page = page_format::parse(text.as_str().unwrap_or_default());
                    page.title = name.clone();
                    let text = page_format::write(&page);
                    require_open(&app, &project)?;
                    command(&app, "save_page_file", json!({ "filePath": file, "contents": text })).await?;
                    Ok(Done::Renamed { id: url.trim_start_matches('/').to_string(), title: name, text })
                });
            }
        }
    }

    /// Deletes a page: its file to the system's trash (when it has one), its links out of the navigation, and its
    /// unsaved changes.
    fn delete(&self, url: &str) {
        let mut nav = self.nav();
        remove_url(&mut nav, url);
        let (app, url, project) = (self.app.clone(), url.to_string(), self.project());
        self.run(async move {
            require_open(&app, &project)?;
            let file = page_file(&url);
            if command(&app, "get_project_file", json!({ "filePath": file })).await.is_ok() {
                command(&app, "explorer_delete", json!({ "path": file })).await?;
            }
            save_navigation_in(&app, &project, Navigation::Links(nav)).await?;
            let id = url.trim_start_matches('/');
            if let Some((open, mut drafts)) = taskproxy::shell_view::project_value(&app, "_pageDrafts")
                && open == project
                && drafts.as_object_mut().is_some_and(|d| d.remove(id).is_some())
            {
                let patch = json!({ "id": project, "patch": { "set": { "_pageDrafts": drafts } }, "screen": "native-page-manage" });
                let app = app.clone();
                in_turn(app.turns(), async move { command(&app, "patch_project_data", patch).await }).await?;
            }
            Ok(Done::Deleted(url))
        });
    }

    fn take_done(&mut self) {
        let done = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in done {
            match item {
                Done::Created(url) => {
                    self.notes.push((String::from("Made a new page."), "success"));
                    self.follow = Some(url);
                }
                Done::Renamed { id, title, text } => {
                    self.notes.push((format!("Renamed the page {title}."), "success"));
                    self.renamed = Some((id, title, text));
                }
                Done::Deleted(url) => {
                    self.notes.push((String::from("Deleted the page. Its file is in the system's trash."), "success"));
                    self.deleted = Some(url);
                }
                Done::Note(text, variant) => self.notes.push((text, variant)),
            }
        }
    }

    /// The question asked, and what was done since the last frame.
    pub fn ui(&mut self, ui: &mut Ui) {
        self.take_done();
        let Some(ask) = self.ask.clone() else { return };
        let mut open = true;
        let (title, action, theme) = match &ask {
            Ask::New { .. } => ("New Page", "Make Page", "primary"),
            Ask::Rename { target: Target::Folder(_), .. } => ("Rename Folder", "Rename", "primary"),
            Ask::Rename { .. } => ("Rename Page", "Rename", "primary"),
            Ask::Delete { .. } => ("Delete Page?", "Delete Page", "danger"),
        };
        let mut go = false;
        let mut cancel = false;
        let mut name = match &ask {
            Ask::New { name, .. } | Ask::Rename { name, .. } => name.clone(),
            Ask::Delete { .. } => String::new(),
        };
        ui.dialog(&mut open, title, |ui| {
            match &ask {
                Ask::Delete { name, .. } => {
                    ui.wrapped_label(&format!("Delete {name}? Its file goes to the system's trash, where it can be restored, and its links leave the navigation."));
                }
                _ => {
                    ui.wrapped_label(if matches!(ask, Ask::New { .. }) { "The name shows in the navigation and as the page's title." } else { "The name shows in the navigation and, for a page, as its title." });
                    let r = ui.text_edit(&mut name, "Name");
                    // (Asked until it has it: a menu closing as the question opens gives focus back to its opener)
                    if self.focus_name {
                        if r.has_focus {
                            self.focus_name = false;
                        } else {
                            ui.ctx().request_focus(r.id);
                        }
                    }
                    if r.has_focus && ui.consume_plain_key(fabric_ui::Key::Enter) && !name.trim().is_empty() {
                        go = true;
                    }
                }
            }
            let named = matches!(ask, Ask::Delete { .. }) || !name.trim().is_empty();
            let (c, pressed) = crate::widgets::action_row(ui, |ui| crate::widgets::dialog_cancel(ui, "Cancel"), &[crate::widgets::Action::new(action, theme).enabled(named)]);
            cancel = c;
            go |= pressed[0].clicked();
        });
        // (The name typed is kept while the question is open)
        match self.ask.as_mut() {
            Some(Ask::New { name: kept, .. }) | Some(Ask::Rename { name: kept, .. }) => *kept = name.clone(),
            _ => {}
        }
        if cancel || !open {
            self.ask = None;
            return;
        }
        if !go {
            return;
        }
        self.ask = None;
        let name = name.trim().to_string();
        match ask {
            Ask::New { after, into, .. } => self.create(if name.is_empty() { NEW_PAGE } else { &name }, after, into),
            Ask::Rename { target, .. } => self.rename(target, &name),
            Ask::Delete { url, .. } => self.delete(&url),
        }
    }
}

/// Runs one of the app's commands as the window does.
async fn command(app: &AppCtx, name: &str, args: Value) -> Result<Value, String> {
    taskproxy::commands::from_window(app, crate::host::WINDOW, name, Args::new(args)?).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role, vec2};
    use std::time::Duration;

    fn link(name: &str, url: Option<&str>, children: Vec<NavLink>) -> NavLink {
        NavLink { name: name.into(), icon: String::from("star"), url: url.map(String::from), children }
    }

    /// Frames until `done`, while the services work.
    async fn wait(h: &mut Harness<'_>, manage: &std::rc::Rc<std::cell::RefCell<PageManage>>, done: impl Fn(&PageManage) -> bool) {
        tokio::time::timeout(Duration::from_secs(60), async {
            while !done(&manage.borrow()) {
                h.step();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("not done: {:?}", manage.borrow().notes));
    }

    fn names(nav: &[NavLink]) -> String {
        nav.iter().map(|l| if l.url.is_some() { l.name.clone() } else { format!("{}[{}]", l.name, names(&l.children)) }).collect::<Vec<_>>().join(",")
    }

    #[test]
    fn pages_are_found_put_after_or_into_renamed_and_taken_out_by_route() {
        let mut nav = vec![link("A", Some("/a"), vec![]), link("F", None, vec![link("C", Some("/c"), vec![])]), link("B", Some("/b"), vec![])];
        assert_eq!(find_url(&nav, "/c"), Some(vec![1, 0]));
        assert_eq!(find_url(&nav, "/none"), None);
        assert_eq!(insert(&mut nav, link("N", Some("/n"), vec![]), Some(&[1, 0]), None), vec![1, 1]);
        assert_eq!(insert(&mut nav, link("M", Some("/m"), vec![]), None, Some(&[1])), vec![1, 0]);
        assert_eq!(insert(&mut nav, link("E", Some("/e"), vec![]), None, None), vec![3]);
        // (Not into a page: at the end)
        assert_eq!(insert(&mut nav, link("Z", Some("/z"), vec![]), None, Some(&[0])), vec![4]);
        assert_eq!(names(&nav), "A,F[M,C,N],B,E,Z");
        assert_eq!(rename_url(&mut nav, "/c", "Cee"), 1);
        assert_eq!(remove_url(&mut nav, "/n") + remove_url(&mut nav, "/z"), 2);
        assert_eq!(names(&nav), "A,F[M,Cee],B,E");
        assert_eq!(page_file("/abc"), ".taskproxy/pages/abc.md");
    }

    /// A navigation change is saved in the project it was made in, after the patches sent before it, and in the order
    /// made: it was saved in whichever project was open when it landed, and two quick saves could land the older last.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_navigation_is_saved_only_in_its_own_project_and_in_turn() {
        taskproxy::shell_view::testing::use_throwaway_key();
        let dir = tempfile::tempdir().unwrap();
        let open = |app: &AppCtx, name: &str| {
            let root = dir.path().join(name);
            std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
            if !root.join(".taskproxy/Navigation.json").exists() {
                std::fs::write(root.join(".taskproxy/Navigation.json"), format!(r#"[{{"name":"{name}","icon":"star","url":"/{name}"}}]"#)).unwrap();
            }
            let (app, path) = (app.clone(), root.to_string_lossy().replace('\\', "/"));
            let name = name.to_string();
            async move { command(&app, "get_project_data", json!({ "project": { "name": name, "path": path } })).await.unwrap() }
        };
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let nav = || taskproxy::shell_view::open_project(&app).map(|o| names(&o.navigation)).unwrap_or_default();
        open(&app, "a").await;
        let a = open_project_id(&app).unwrap();
        // A patch sent before it, still going while another project opens: the save waits for it, then refuses
        let (release, released) = tokio::sync::oneshot::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = released.await;
        });
        let saving = {
            let (app, a) = (app.clone(), a.clone());
            tokio::spawn(async move { save_navigation_in(&app, &a, Navigation::Links(vec![link("Changed", Some("/x"), vec![])])).await })
        };
        open(&app, "b").await;
        release.send(()).unwrap();
        assert_eq!(saving.await.unwrap(), Err(String::from(ANOTHER_OPENED)));
        assert_eq!(nav(), "b", "the project opened since keeps its own");
        // Its own project open, two saves made one after the other land in that order
        open(&app, "a").await;
        assert_eq!(nav(), "a");
        let (first, second) = tokio::join!(
            save_navigation_in(&app, &a, Navigation::Links(vec![link("One", Some("/1"), vec![])])),
            save_navigation_in(&app, &a, Navigation::Value(json!([{ "name": "Two", "icon": "star", "url": "/2" }]))),
        );
        assert!(first.is_ok() && second.is_ok());
        assert_eq!(nav(), "Two");
    }

    /// A page made from the dialog has its file (titled as named) and its link, after the page it was made beside,
    /// and is gone to; renamed, its link and title change; deleted, its file goes and its link with it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_page_is_made_renamed_and_deleted_from_the_dialogs() {
        taskproxy::shell_view::testing::use_throwaway_key();
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::write(root.join(".taskproxy/Navigation.json"), r#"[{"name":"Home","icon":"star","url":"/home"},{"name":"Docs","icon":"star","children":[]}]"#).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let path = root.to_string_lossy().replace('\\', "/");
        command(&app, "get_project_data", json!({ "project": { "name": "Repo", "path": path } })).await.unwrap();
        let nav = || taskproxy::shell_view::open_project(&app).map(|o| names(&o.navigation)).unwrap_or_default();
        assert_eq!(nav(), "Home,Docs[]");
        let manage = std::rc::Rc::new(std::cell::RefCell::new(PageManage::new(app.clone(), Arc::new(|| {}))));
        let drawn = manage.clone();
        let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        h.set_size(vec2(800.0, 600.0)).step();
        // New Page after Home, named in the dialog; Cancel at the left keeps nothing
        manage.borrow_mut().ask_new(Some("/home"), None);
        h.step();
        h.step();
        h.get(Role::Dialog, "New Page");
        h.click(Role::Button, "Cancel").step();
        assert!(manage.borrow().ask.is_none());
        manage.borrow_mut().ask_new(Some("/home"), None);
        h.step();
        h.step();
        h.focus(Role::TextInput, "Name");
        h.type_text("Setup");
        h.click(Role::Button, "Make Page").step();
        wait(&mut h, &manage, |m| m.follow.is_some()).await;
        let url = manage.borrow_mut().follow.take().unwrap();
        assert_eq!(nav(), "Home,Setup,Docs[]");
        let file = root.join(page_file(&url));
        assert_eq!(page_format::parse(&std::fs::read_to_string(&file).unwrap()).title, "Setup");
        // Renamed: its link and its title
        manage.borrow_mut().ask_rename(Target::Page(url.clone()));
        h.step();
        h.step();
        h.focus(Role::TextInput, "Name");
        h.type_text("Getting Started");
        h.click(Role::Button, "Rename").step();
        wait(&mut h, &manage, |m| m.renamed.is_some()).await;
        assert_eq!(nav(), "Home,Getting Started,Docs[]");
        assert_eq!(page_format::parse(&std::fs::read_to_string(&file).unwrap()).title, "Getting Started");
        // Deleted: its links out (a page with no file yet: one with a file goes to the system's trash, which tests
        // leave alone, through Files' own delete)
        manage.borrow_mut().ask_delete("/home");
        h.step();
        h.step();
        h.get(Role::Dialog, "Delete Page?");
        h.click(Role::Button, "Delete Page").step();
        wait(&mut h, &manage, |m| m.deleted.is_some()).await;
        assert_eq!(nav(), "Getting Started,Docs[]");
        assert!(file.exists(), "another page's file stays");
    }
}
