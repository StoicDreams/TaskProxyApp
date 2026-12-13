//! A page's script block's Favorite and Trigger buttons, beside its Run button (a child of `pages.rs`): Favorite opens
//! a dialog saving the block as one of this computer's favorite scripts (`app-favorite-scripts`, as Tools' Favorites
//! keeps them), named and shown in this project or every one, or removing it when it already is one (its star filled);
//! Trigger opens the Triggers page's own Add Trigger dialog (`triggers_edit.rs`) with the block as what it runs, or Edit
//! Trigger on the block's trigger when it has one (its bolt filled). Both find the block on the page as saved
//! (`favorite_candidates`): its place among the page's script blocks and its text, which a favorite and a trigger
//! keep to find it again after the page changes.

use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;
use taskproxy::services::triggers::{PageScript, Trigger, same_script};

/// Which button was pressed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wanted {
    Favorite,
    Trigger,
}

/// A block asked about: the page's id, the block's code, the name it's given (its title, else the words above it,
/// else the page's title), and the project open then.
#[derive(Clone, Debug)]
pub struct Asked {
    pub wanted: Wanted,
    pub page: String,
    pub code: String,
    pub name: String,
    pub project: String,
}

/// The block found on the page as saved: its place among the page's script blocks, how many there are, and the
/// page's blocks as `favorite_candidates` lists them.
#[derive(Clone, Debug)]
pub struct Located {
    pub at: usize,
    pub blocks: Vec<Value>,
}

enum Incoming {
    Located(Asked, Result<Located, String>),
    /// The open project's triggers read (for the bolts): its folder, and the triggers.
    Triggers(String, Vec<Trigger>),
    Saved(Result<Value, String>),
}

/// The favorite dialog, open on a block.
struct FavoriteForm {
    asked: Asked,
    found: Located,
    /// The favorite it already is (its id), else None for a new one.
    existing: Option<String>,
    name: String,
    /// Shown in every project (else only in this one).
    every: bool,
    /// Remove pressed: asked first.
    removing: bool,
}

pub struct BlockActions {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    favorite: Option<FavoriteForm>,
    /// The Triggers page's dialog, while open on a block (made for it, dropped once it closes).
    trigger: Option<crate::triggers::TriggersPage>,
    /// The open project's triggers as last read, by its folder, for the bolts filled.
    triggers: Option<(String, Vec<Trigger>)>,
    /// The project whose triggers were asked for.
    triggers_asked: Option<String>,
    /// What to say on the page (saved, or why not).
    pub note: Option<(String, &'static str)>,
}

/// Where `code` (the block as the page shows it, its title or the words above it `name`) is among a saved page's
/// script blocks (`blocks`, as `favorite_candidates` lists them): the only one with its text, else the one with
/// its text named as it is, else the first with its text; None when the saved page doesn't have it (not saved yet).
pub fn locate(blocks: &[Value], code: &str, name: &str) -> Option<usize> {
    let same: Vec<usize> = blocks.iter().enumerate().filter(|(_, b)| same_script(b["text"].as_str().unwrap_or_default(), code)).map(|(at, _)| at).collect();
    match same.as_slice() {
        [] => None,
        [one] => Some(*one),
        many => many.iter().copied().find(|at| blocks[*at]["label"].as_str().is_some_and(|l| l.trim() == name.trim())).or(Some(many[0])),
    }
}

/// The block found as a trigger keeps it.
pub fn page_script(page: &str, found: &Located, name: &str) -> PageScript {
    let block = &found.blocks[found.at];
    let label = block["label"].as_str().map(str::trim).filter(|l| !l.is_empty()).unwrap_or(name).to_string();
    PageScript { page: page.to_string(), index: found.at, text: block["text"].as_str().unwrap_or_default().to_string(), count: Some(found.blocks.len()), label }
}

impl BlockActions {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> BlockActions {
        BlockActions { app, wake, inbox: Arc::default(), favorite: None, trigger: None, triggers: None, triggers_asked: None, note: None }
    }

    fn call(&self, name: &str, args: Value, then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static) {
        let (app, inbox, wake, name) = (self.app.clone(), self.inbox.clone(), self.wake.clone(), name.to_string());
        crate::ui::spawn_command(app.turns(), name.starts_with("patch_"), async move {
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

    /// A button pressed: the block found on the page as saved, then its dialog opened.
    pub fn ask(&mut self, asked: Asked) {
        let code = asked.code.clone();
        let name = asked.name.clone();
        self.call("favorite_candidates", json!({ "page": asked.page }), move |r| {
            let found = r.and_then(|c| {
                let blocks = c["blocks"].as_array().cloned().unwrap_or_default();
                locate(&blocks, &code, &name)
                    .map(|at| Located { at, blocks })
                    .ok_or_else(|| String::from("This script isn't on the page as saved yet: save the page first."))
            });
            Incoming::Located(asked, found)
        });
    }

    /// Whether this computer has a favorite of a block with `code` on page `page` (its star filled).
    pub fn is_favorite(&self, favorites: &[Value], page: &str, code: &str) -> bool {
        let project = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        crate::favorites::has_block(favorites, &project, page, code)
    }

    /// Whether the open project has a trigger running a block with `code` on page `page` (its bolt filled), the
    /// project's triggers read once (and again after a change).
    pub fn has_trigger(&mut self, page: &str, code: &str) -> bool {
        let project = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        if self.triggers_asked.as_deref() != Some(project.as_str()) {
            self.read_triggers(&project);
        }
        self.triggers.as_ref().filter(|(p, _)| *p == project).is_some_and(|(_, list)| list.iter().any(|t| t.page.as_ref().is_some_and(|b| b.page == page && same_script(&b.text, code))))
    }

    /// Reads the open project's triggers again (they changed: saved here, or the file changed).
    pub fn read_triggers(&mut self, project: &str) {
        self.triggers_asked = Some(project.to_string());
        let project = project.to_string();
        self.call("triggers_status", json!({}), move |r| {
            let listed = r.ok().and_then(|s| serde_json::from_value(s["triggers"].clone()).ok()).unwrap_or_default();
            Incoming::Triggers(project, listed)
        });
    }

    /// The triggers' file changed on disk: read again when next drawn.
    pub fn triggers_changed(&mut self) {
        self.triggers_asked = None;
    }

    fn receive(&mut self) {
        let items = self.inbox.lock().map(|mut i| std::mem::take(&mut *i)).unwrap_or_default();
        for item in items {
            match item {
                Incoming::Located(_, Err(err)) => self.note = Some((err, "warning")),
                Incoming::Located(asked, Ok(found)) => {
                    // (Another project opened meanwhile: not this one's)
                    if taskproxy::shell_view::open_project_path(&self.app).as_deref() != Some(asked.project.as_str()) {
                        continue;
                    }
                    match asked.wanted {
                        Wanted::Favorite => self.open_favorite(asked, found),
                        Wanted::Trigger => {
                            let mut page = crate::triggers::TriggersPage::new(self.app.clone(), self.wake.clone());
                            page.open_for_block(&asked.name, page_script(&asked.page, &found, &asked.name));
                            self.trigger = Some(page);
                        }
                    }
                }
                Incoming::Triggers(project, list) => self.triggers = Some((project, list)),
                Incoming::Saved(Ok(_)) => {}
                Incoming::Saved(Err(err)) => self.note = Some((format!("Your favorites couldn't be saved: {err}"), "danger")),
            }
        }
    }

    fn open_favorite(&mut self, asked: Asked, found: Located) {
        let list = favorites_now(&self.app);
        let text = found.blocks[found.at]["text"].as_str().unwrap_or_default().to_string();
        let existing = crate::favorites::for_block(&list, &asked.project, &asked.page, found.at, &text).cloned();
        let name = existing.as_ref().and_then(|f| f["name"].as_str().map(String::from)).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| asked.name.clone());
        let every = existing.as_ref().is_some_and(|f| f["projects"].as_array().is_none_or(Vec::is_empty));
        self.favorite = Some(FavoriteForm { existing: existing.and_then(|f| f["id"].as_str().map(String::from)), asked, found, name, every, removing: false });
    }

    /// Changes this computer's favorites as `change` says, on the list as it is in the change's turn, once the changes
    /// sent before it have landed (built on the list as the dialog saw it, a second change sent before the first had
    /// landed dropped the first, 2026-12-10).
    fn change_favorites(&mut self, change: impl FnOnce(&mut Vec<Value>) + Send + 'static) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let mut list = favorites_now(&app);
            change(&mut list);
            let result = match Args::new(json!({ "patch": { "set": { crate::favorites::KEY: list } }, "screen": "native-pages" })) {
                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await,
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Saved(result));
            }
            wake();
        });
    }

    /// The dialogs open, each frame.
    pub fn ui(&mut self, ui: &mut Ui) {
        self.receive();
        self.favorite_ui(ui);
        if let Some(page) = self.trigger.as_mut() {
            let open = page.block_dialog_ui(ui);
            if let Some(note) = page.note.take() {
                self.note = Some(note);
            }
            if !open {
                self.trigger = None;
                self.triggers_asked = None;
            }
        }
    }

    /// The favorite dialog: its name and where it shows, Cancel (and Remove Favorite, asked first, when it is one) at
    /// the left, Add to Favorites (or Save Favorite) at the right.
    fn favorite_ui(&mut self, ui: &mut Ui) {
        let Some(mut form) = self.favorite.take() else { return };
        if form.removing {
            let mut open = true;
            let answer = crate::layout::DialogForm::new("Remove Favorite?", &[crate::widgets::Action::new("Remove", "danger")]).width(480.0).show(ui, &mut open, |ui| {
                ui.wrapped_label(&format!("Remove {} from your favorites? The script stays on its page.", form.name.trim()));
            });
            if answer.pressed == Some(0) {
                let id = form.existing.clone().unwrap_or_default();
                self.change_favorites(move |list| list.retain(|f| f["id"] != id.as_str()));
                self.note = Some((format!("Removed {} from your favorites.", form.name.trim()), "success"));
                return;
            }
            if answer.cancelled {
                form.removing = false;
            }
            self.favorite = Some(form);
            return;
        }
        let mut open = true;
        let title = if form.existing.is_some() { "Favorite Script" } else { "Add to Favorites" };
        let primary = if form.existing.is_some() { "Save Favorite" } else { "Add to Favorites" };
        let named = !form.name.trim().is_empty();
        let answer = crate::layout::DialogForm::new(title, &[crate::widgets::Action::icon(primary, "star", "success").enabled(named)])
            .width(560.0)
            .danger(form.existing.is_some().then(|| crate::widgets::Action::icon("Remove Favorite", "trash", "danger")))
            .hint((!named).then_some("A favorite needs a name."))
            .show(ui, &mut open, |ui| {
                ui.wrapped_label("Run this script from the favorites bar at the bottom of the window, filled with its values as its Run button fills it. Set up its parameters and icon in Tools' Favorites.");
                crate::widgets::text_field(ui, "Name", &mut form.name, "Deploy", false);
                let mut every = usize::from(form.every);
                ui.horizontal_wrapped(|ui| {
                    ui.label("Shown in");
                    if ui.segmented(&mut every, &["This project", "Every project"]).changed() {
                        form.every = every == 1;
                    }
                });
            });
        if answer.danger {
            form.removing = true;
            self.favorite = Some(form);
            return;
        }
        if answer.pressed == Some(0) && named {
            let name = form.name.trim().to_string();
            let projects = if form.every { json!([]) } else { json!([form.asked.project]) };
            let made = form.existing.is_none().then(|| {
                let id = format!("fav-{}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or_default());
                let mut favorite = crate::favorites::page_favorite(&id, &name, &form.asked.project, &form.asked.page, form.found.at, &form.found.blocks);
                favorite["projects"] = projects.clone();
                favorite
            });
            let (existing, named) = (form.existing.clone(), name.clone());
            self.change_favorites(move |list| match (existing, made) {
                (Some(id), _) => {
                    if let Some(favorite) = list.iter_mut().find(|f| f["id"] == id.as_str()) {
                        favorite["name"] = json!(named);
                        favorite["projects"] = projects;
                    }
                }
                (None, Some(favorite)) => list.push(favorite),
                (None, None) => {}
            });
            self.note = Some((format!("{name} is one of your favorite scripts."), "success"));
            return;
        }
        if open && answer.stays_open() {
            self.favorite = Some(form);
        }
    }

    /// Whether a dialog is open (for tests).
    #[cfg(test)]
    pub fn open(&self) -> bool {
        self.favorite.is_some() || self.trigger.is_some()
    }

    /// The trigger dialog's title, once it's open on its trigger (for tests).
    #[cfg(test)]
    pub fn trigger_title(&self) -> Option<String> {
        let editing = self.trigger.as_ref()?.editing.as_ref()?;
        Some(String::from(if editing.at.is_some() { "Edit Trigger" } else { "Add Trigger" }))
    }
}

/// This computer's favorites now.
pub fn favorites_now(app: &AppCtx) -> Vec<Value> {
    taskproxy::shell_view::app_value(app, crate::favorites::KEY).as_array().cloned().unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A block is found among the saved page's blocks by its text (line ends aside), by its name when several share
    /// it; not at all when the page wasn't saved with it.
    #[test]
    fn a_block_is_found_on_the_saved_page_by_its_text_and_name() {
        let blocks = vec![json!({ "text": "npm ci\n", "label": "Install" }), json!({ "text": "Write-Host hi\r\n", "label": "Greet" }), json!({ "text": "Write-Host hi\n", "label": "Greet again" })];
        assert_eq!(locate(&blocks, "npm ci", "whatever"), Some(0));
        assert_eq!(locate(&blocks, "Write-Host hi", "Greet again"), Some(2));
        assert_eq!(locate(&blocks, "Write-Host hi", "Other"), Some(1));
        assert_eq!(locate(&blocks, "Write-Host new", "Greet"), None);
        let found = Located { at: 2, blocks: blocks.clone() };
        let script = page_script("dev", &found, "Fallback");
        assert_eq!((script.page.as_str(), script.index, script.text.as_str(), script.count, script.label.as_str()), ("dev", 2, "Write-Host hi\n", Some(3), "Greet again"));
    }

    /// Two favorites added before either's save lands are both kept: each is added to the list as it is in its turn
    /// (2026-12-10: each was built on the list as its dialog saw it, so the second dropped the first).
    #[tokio::test(flavor = "multi_thread")]
    async fn two_favorites_saved_before_either_lands_are_both_kept() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let mut actions = BlockActions::new(app.clone(), Arc::new(|| {}));
        let (release, held) = std::sync::mpsc::channel::<()>();
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        actions.change_favorites(|list| list.push(json!({ "id": "a" })));
        actions.change_favorites(|list| list.push(json!({ "id": "b" })));
        release.send(()).unwrap();
        let ids = || favorites_now(&app).iter().filter_map(|f| f["id"].as_str().map(String::from)).collect::<Vec<_>>();
        tokio::time::timeout(std::time::Duration::from_secs(60), async {
            while ids() != ["a", "b"] {
                tokio::time::sleep(std::time::Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("both kept: {:?}", ids()));
    }
}
