use super::*;
use fabric_ui::{Harness, Role, vec2};
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

const FEATURE_IDEAS: &str = "11111111-1111-4111-8111-111111111111";
const TASKS: &str = "22222222-2222-4222-8222-222222222222";

/// An app with a project open at `dir/repo`, its navigation naming a Feature Ideas and a Tasks page.
async fn project(dir: &Path) -> (AppCtx, PathBuf) {
    let root = dir.join("repo");
    std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
    let nav = json!([{ "name": "Feature Ideas", "icon": "lightbulb", "url": format!("/{FEATURE_IDEAS}"), "children": null }, { "name": "Tasks", "icon": "list-check", "url": format!("/{TASKS}"), "children": null }]);
    std::fs::write(root.join(".taskproxy/Navigation.json"), nav.to_string()).unwrap();
    std::fs::write(root.join(format!(".taskproxy/pages/{FEATURE_IDEAS}.md")), "# Feature Ideas\n\n## Dark mode\n\nPeople want it.\n").unwrap();
    std::fs::write(root.join(format!(".taskproxy/pages/{TASKS}.md")), "# Tasks\n\n## Add a theme switch\n\nIn Settings.\n").unwrap();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.join("data")), crate::host::TestHost::default());
    let path = root.to_string_lossy().replace('\\', "/");
    taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
    (app, root)
}

async fn call(app: &AppCtx, name: &str, args: Value) -> Value {
    taskproxy::commands::from_window(app, "taskproxy", name, Args::new(args).unwrap()).await.unwrap()
}

/// Steps the harness until `done`, failing with the tree after ten seconds.
fn until(h: &mut Harness<'_>, page: &Rc<RefCell<TasksPage>>, what: &str, done: &dyn Fn(&Harness<'_>, &TasksPage) -> bool) {
    let started = Instant::now();
    while !done(h, &page.borrow()) {
        assert!(started.elapsed() < Duration::from_secs(60), "{what}: {}", h.tree().dump());
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    crate::ui::settle(h);
}

/// A problem to make solutions and tasks under: each needs one.
async fn under_a_problem(app: &AppCtx, name: &str) -> Value {
    let problem = call(app, "tasks_new", json!({ "kind": "problem", "name": name })).await;
    json!({ "tags": [problem["ownTag"]] })
}

/// A problem and a solution for it, to make tasks under: a task belongs to a solution.
async fn under_a_solution(app: &AppCtx, name: &str) -> Value {
    let problem = under_a_problem(app, name).await;
    let solution = call(app, "tasks_new", json!({ "kind": "solution", "name": format!("Work on {name}"), "filter": problem })).await;
    json!({ "tags": [solution["ownTag"]] })
}

fn harness(app: &AppCtx) -> (Harness<'static>, Rc<RefCell<TasksPage>>) {
    let page = Rc::new(RefCell::new(TasksPage::new(app.clone(), Arc::new(|| {}))));
    let drawn = page.clone();
    let mut h = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
    // (Tall enough for an item's header and a field's editor together)
    h.set_size(vec2(1300.0, 1400.0)).step();
    (h, page)
}

/// Shows only `kinds` ("Problems", "Solutions" or "Tasks") on the dashboard.
/// (Clicked again until chosen: a note arriving above the toggles, "Added.", can move them under the click.)
fn show(h: &mut Harness<'_>, kinds: &str) {
    let started = Instant::now();
    while h.query(Role::RadioButton, kinds).is_none_or(|b| b.selected != Some(true)) {
        assert!(started.elapsed() < Duration::from_secs(60), "no Show {kinds}: {}", h.tree().dump());
        if h.query(Role::RadioButton, kinds).is_some() {
            h.click(Role::RadioButton, kinds);
        }
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn row(h: &Harness<'_>, label: &str) -> bool {
    h.query(Role::ToggleButton, label).is_some()
}

/// The toggles show and hide what they should: one type at a time (Problems first), by status (only the type's
/// own), by quick tag and by a tag chosen from the items', and they're kept for the project.
#[tokio::test(flavor = "multi_thread")]
async fn the_dashboards_toggles_show_and_hide_what_they_should() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = project(dir.path()).await;
    let problem = call(&app, "tasks_new", json!({ "kind": "problem", "name": "Slow start" })).await;
    call(&app, "tasks_new", json!({ "kind": "solution", "name": "Cache it", "filter": { "tags": [problem["ownTag"]], "statuses": ["status:planned"] } })).await;
    call(&app, "tasks_new", json!({ "kind": "solution", "name": "Load lazily", "filter": { "tags": [problem["ownTag"]] } })).await;
    let home = under_a_solution(&app, "Home").await;
    let task = call(&app, "tasks_new", json!({ "kind": "task", "name": "Water the plants", "filter": { "tags": home["tags"], "statuses": ["status:in-progress"] } })).await;
    call(&app, "tasks_tag", json!({ "id": task["id"], "tag": "bug", "on": true })).await;
    let (mut h, page) = harness(&app);
    until(&mut h, &page, "problems first", &|h, _| row(h, "Problem Slow start") && !row(h, "Solution Cache it") && !row(h, "Task Water the plants"));
    assert!(h.query(Role::ToggleButton, "Show Planned").is_none(), "problems have no status to show");
    h.click(Role::RadioButton, "Solutions").step();
    until(&mut h, &page, "only solutions", &|h, _| row(h, "Solution Cache it") && !row(h, "Problem Slow start"));
    h.click(Role::ToggleButton, "Show Planned").step();
    until(&mut h, &page, "only planned", &|h, _| row(h, "Solution Cache it") && !row(h, "Solution Load lazily"));
    h.click(Role::ToggleButton, "Show Planned").step();
    h.click(Role::ToggleButton, "Show Concept").step();
    until(&mut h, &page, "only proposals", &|h, _| row(h, "Solution Load lazily") && !row(h, "Solution Cache it"));
    h.click(Role::RadioButton, "Tasks").step();
    until(&mut h, &page, "only tasks", &|h, _| row(h, "Task Water the plants") && !row(h, "Solution Load lazily"));
    assert!(page.borrow().toggles.statuses.is_empty(), "Concept is a solution's status only; it went with them");
    assert!(h.query(Role::ToggleButton, "Show Concept").is_none(), "a task is never a Concept");
    h.click(Role::ToggleButton, "Show bug").step();
    until(&mut h, &page, "only bugs", &|h, _| row(h, "Task Water the plants"));
    h.click(Role::ToggleButton, "Show bug").step();
    h.click(Role::RadioButton, "Solutions").step();
    // A problem's tag, chosen from the items' tags: what's linked to it
    h.click(Role::ComboBox, "Show only items tagged").steps(2);
    h.click(Role::ListBoxOption, "Problem: Home").steps(2);
    until(&mut h, &page, "the problem's", &|h, _| !row(h, "Solution Cache it"));
    let kept = |app: &AppCtx| taskproxy::shell_view::project_value(app, FILTER_KEY).map(|(_, v)| v);
    until(&mut h, &page, "kept for the project", &|_, _| kept(&app).is_some_and(|v| v["tags"] == json!(["problem:home"]) && v["kinds"] == json!(["solution"])));
    // A page made again (the app restarted) reads them back
    let (mut again, page2) = harness(&app);
    until(&mut again, &page2, "read back", &|_, p| p.toggles.tags == vec![String::from("problem:home")] && p.toggles.shown() == Kind::Solution);
}

/// A new solution made while the dashboard shows a status and a problem's items gets both, so it's linked to the
/// problem.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_item_gets_the_toggles_tags() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = project(dir.path()).await;
    let problem = call(&app, "tasks_new", json!({ "kind": "problem", "name": "Slow start" })).await;
    let (mut h, page) = harness(&app);
    until(&mut h, &page, "listed", &|h, _| row(h, "Problem Slow start"));
    page.borrow_mut().toggles = Toggles { kinds: vec![String::from("solution")], statuses: vec![String::from("status:in-progress")], tags: vec![problem["ownTag"].as_str().unwrap().to_string()], ..Toggles::default() };
    h.step();
    // (The list asked with those toggles has come, so New Item offers their tags)
    let own = problem["ownTag"].clone();
    until(&mut h, &page, "the problem's", &|_, p| p.list.as_ref().and_then(|l| l.as_ref().ok()).is_some_and(|l| l["inherits"].as_array().is_some_and(|i| i.contains(&own))));
    h.click(Role::Button, "New Item").step();
    h.pass_time(1.0).steps(2);
    if let Some(dialogs::Dialog::NewItem { kind, .. }) = page.borrow_mut().dialog.as_mut() {
        *kind = LISTED.iter().position(|k| *k == Kind::Solution).unwrap();
    }
    h.step();
    h.focus(Role::TextInput, "Name");
    h.type_text("Cache it");
    h.step();
    assert!(!h.get(Role::Button, "Add Item").disabled, "it belongs to the problem shown");
    h.click(Role::Button, "Add Item").step();
    until(&mut h, &page, "added and chosen", &|h, _| row(h, "Solution Cache it"));
    let listed = call(&app, "tasks_list", json!({})).await;
    let made = listed["items"].as_array().unwrap().iter().find(|i| i["name"] == "Cache it").unwrap().clone();
    assert_eq!(made["status"], "status:in-progress");
    assert!(made["tags"].as_array().unwrap().contains(&problem["ownTag"]));
}

/// Dragging an item above another moves it there, writing only its own file.
#[tokio::test(flavor = "multi_thread")]
async fn dragging_an_item_reorders_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = project(dir.path()).await;
    let letters = under_a_problem(&app, "Letters").await;
    for name in ["A", "B", "C"] {
        call(&app, "tasks_new", json!({ "kind": "solution", "name": name, "filter": letters })).await;
    }
    let (mut h, page) = harness(&app);
    show(&mut h, "Solutions");
    until(&mut h, &page, "listed", &|h, _| row(h, "Solution C"));
    let files = |root: &Path| -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = std::fs::read_dir(root.join(".taskproxy/data")).unwrap().map(|e| e.unwrap().path()).map(|p| (p.file_name().unwrap().to_string_lossy().into_owned(), std::fs::read_to_string(&p).unwrap())).collect();
        out.sort();
        out
    };
    let before = files(&root);
    let c = h.get(Role::ToggleButton, "Solution C").rect.center();
    h.drag_hold(c, c - vec2(0.0, 10.0));
    let a = h.get(Role::ToggleButton, "Solution A").rect;
    h.release_at(vec2(a.center().x, a.min.y + 3.0));
    // (Read from the files themselves, as another tool would)
    let order = |root: &Path| -> Vec<String> {
        let store = taskproxy::services::tasks::items::Store::open(root.join(".taskproxy/data")).unwrap();
        store.of_kind(taskproxy::services::tasks::items::Kind::Solution).into_iter().map(|i| i.name.clone()).collect()
    };
    until(&mut h, &page, "C first", &|_, _| order(&root) == vec!["C", "A", "B"]);
    let after = files(&root);
    assert_eq!(before.iter().zip(&after).filter(|(b, a)| b != a).count(), 1, "only the moved item's file changed");
    until(&mut h, &page, "the list follows", &|h, _| h.get(Role::ToggleButton, "Solution C").rect.min.y < h.get(Role::ToggleButton, "Solution A").rect.min.y);
}

/// A problem whose solutions are done is published from its Details: the dialog previews the story, and publishing
/// writes it and removes the problem and its solutions.
#[tokio::test(flavor = "multi_thread")]
async fn a_problem_is_published_as_a_story_from_its_details() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = project(dir.path()).await;
    let problem = call(&app, "tasks_new", json!({ "kind": "problem", "name": "Slow start" })).await;
    let solution = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Cache it", "filter": { "tags": [problem["ownTag"]] } })).await;
    call(&app, "tasks_tag", json!({ "id": solution["id"], "tag": "status:done", "on": true })).await;
    let (mut h, page) = harness(&app);
    until(&mut h, &page, "listed", &|h, _| row(h, "Problem Slow start"));
    h.click(Role::ToggleButton, "Problem Slow start").step();
    until(&mut h, &page, "its details", &|h, _| h.query(Role::Button, "Publish Story").is_some());
    h.click(Role::Button, "Publish Story").step();
    h.pass_time(1.0).steps(2);
    until(&mut h, &page, "the preview", &|h, _| h.query(Role::Button, "Publish").is_some_and(|b| !b.disabled));
    // (The dialog grown to hold the preview, at rest)
    h.pass_time(1.0).steps(2);
    h.click(Role::Button, "Publish").step();
    until(&mut h, &page, "published", &|_, p| p.note.as_ref().is_some_and(|(n, _)| n.starts_with("Published")));
    let files: Vec<String> = std::fs::read_dir(root.join(".taskproxy/data")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(files.len(), 1);
    assert!(files[0].starts_with("story-"), "{files:?}");
    h.click(Role::Tab, "Stories").step();
    until(&mut h, &page, "listed apart", &|h, _| row(h, "Story Slow start"));
}

/// A long story scrolls in its own pane, so its end can be read (2026-12-09: the Stories tab drew the story under
/// the list with no scrolling, so its end was out of reach), and the list of every project's items scrolls too.
#[tokio::test(flavor = "multi_thread")]
async fn a_long_story_scrolls_to_its_end() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = project(dir.path()).await;
    let mut text = String::from("---\nid: \"longstory1\"\ntype: \"story\"\nname: \"A long story\"\norder: \"m\"\ncreated: \"2026-12-09T00:00:00Z\"\nupdated: \"2026-12-09T00:00:00Z\"\n---\n\n## Problem\n\n### Summary\n\n");
    for n in 0..80 {
        text.push_str(&format!("Paragraph {n} of the story.\n\n"));
    }
    text.push_str("The very end of the story.\n");
    std::fs::create_dir_all(root.join(".taskproxy/data")).unwrap();
    std::fs::write(root.join(".taskproxy/data/story-longstory1.md"), text).unwrap();
    let (mut h, page) = harness(&app);
    h.set_size(vec2(1300.0, 700.0)).step();
    h.click(Role::Tab, "Stories").step();
    until(&mut h, &page, "listed", &|h, _| row(h, "Story A long story"));
    h.click(Role::ToggleButton, "Story A long story").step();
    until(&mut h, &page, "shown", &|h, _| h.query(Role::Paragraph, "Paragraph 0 of the story.").is_some());
    let at = h.get(Role::Paragraph, "Paragraph 0 of the story.").rect.center();
    let in_view = |h: &Harness<'_>| h.query(Role::Paragraph, "The very end of the story.").is_some_and(|n| n.rect.max.y <= 700.0 && n.rect.min.y >= 0.0);
    assert!(!in_view(&h), "the end starts out of view");
    for _ in 0..40 {
        if in_view(&h) {
            break;
        }
        h.scroll_at(at, vec2(0.0, -400.0)).step();
    }
    assert!(in_view(&h), "the story scrolled to its end: {}", h.tree().dump());
}

/// Import Pages chooses the pages named so, previews their sections as items, a solution's problem is chosen, and
/// the items checked are saved, the pages kept.
#[tokio::test(flavor = "multi_thread")]
async fn pages_are_imported_after_a_preview() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = project(dir.path()).await;
    let (mut h, page) = harness(&app);
    until(&mut h, &page, "read", &|h, _| h.query(Role::Button, "Import Pages").is_some());
    h.click(Role::Button, "Import Pages").step();
    h.pass_time(1.0).steps(2);
    until(&mut h, &page, "the pages chosen for it", &|h, _| h.query(Role::Button, "Preview").is_some_and(|b| !b.disabled));
    h.pass_time(1.0).steps(2);
    h.click(Role::Button, "Preview").step();
    until(&mut h, &page, "the preview", &|h, _| h.query(Role::CheckBox, "Solution: Add a theme switch").is_some());
    assert!(h.query(Role::CheckBox, "Problem: Dark mode").is_some());
    h.pass_time(1.0).steps(2);
    h.click(Role::ComboBox, "Problem for Add a theme switch").steps(2);
    h.click(Role::ListBoxOption, "Dark mode").steps(2);
    h.click(Role::Button, "Import 2 Items").step();
    until(&mut h, &page, "imported", &|h, _| row(h, "Problem Dark mode"));
    show(&mut h, "Solutions");
    until(&mut h, &page, "its solution", &|h, _| row(h, "Solution Add a theme switch"));
    let listed = call(&app, "tasks_list", json!({ "filter": { "kinds": ["solution"] } })).await;
    assert_eq!(listed["items"][0]["problems"][0]["name"], "Dark mode");
    assert_eq!(listed["items"][0]["status"], "status:planned");
    assert!(root.join(format!(".taskproxy/pages/{TASKS}.md")).exists(), "the pages are kept");
}

/// A task's box in an item's details is ticked by a click, in the field that holds it, and saved at once: two in a row
/// both, with nothing left to save. With an edit not saved yet, it's one more change of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_box_clicked_in_an_items_details_is_ticked_in_its_file() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = project(dir.path()).await;
    let ours = under_a_problem(&app, "Ours").await;
    let item = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Mine", "filter": ours })).await;
    let id = item["id"].as_str().unwrap().to_string();
    let fields = json!([{ "name": "Summary", "value": "- [ ] One\n- [ ] Two" }, { "name": "Testing", "value": "- [x] Three" }]);
    call(&app, "tasks_save", json!({ "scope": "project", "item": { "id": id, "fields": fields }, "base": item["version"] })).await;
    let file = root.join(format!(".taskproxy/data/solution-{id}.md"));
    let (mut h, page) = harness(&app);
    show(&mut h, "Solutions");
    until(&mut h, &page, "listed", &|h, _| row(h, "Solution Mine"));
    h.click(Role::ToggleButton, "Solution Mine").step();
    until(&mut h, &page, "its details", &|h, _| h.query(Role::CheckBox, "Three").is_some());
    h.click(Role::CheckBox, "Two").step();
    h.click(Role::CheckBox, "Three").step();
    assert!(h.query(Role::Button, "Save Item").is_none(), "{}", h.tree().dump());
    until(&mut h, &page, "saved", &|_, page| !page.saving && page.draft.as_ref().is_some_and(|d| !d.changed()));
    let text = std::fs::read_to_string(&file).unwrap();
    assert!(text.contains("- [ ] One\n- [x] Two") && text.contains("- [ ] Three"), "{text}");
    page.borrow_mut().draft.as_mut().unwrap().fields.insert(String::from("Testing"), String::from("- [ ] Three, edited"));
    h.step();
    h.click(Role::CheckBox, "One").step();
    h.get(Role::Button, "Save Item");
    assert_eq!(page.borrow().draft.as_ref().unwrap().fields["Summary"], "- [x] One\n- [x] Two");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text, "saved with Save Item");
}

/// An item edited while its file changed on disk shows both when saved; Keep Mine saves the edit over it.
#[tokio::test(flavor = "multi_thread")]
async fn a_file_changed_on_disk_while_edited_is_shown_as_a_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = project(dir.path()).await;
    let ours = under_a_problem(&app, "Ours").await;
    let task = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Mine", "filter": ours })).await;
    let id = task["id"].as_str().unwrap().to_string();
    let (mut h, page) = harness(&app);
    show(&mut h, "Solutions");
    until(&mut h, &page, "listed", &|h, _| row(h, "Solution Mine"));
    h.click(Role::ToggleButton, "Solution Mine").step();
    until(&mut h, &page, "its tabs", &|h, _| h.query(Role::Tab, "Summary").is_some());
    h.click(Role::Tab, "Summary").step();
    h.focus(Role::MultilineTextInput, "What does this solution change?");
    h.type_text("My words");
    h.step();
    // Changed on disk meanwhile (the services' tests check the watcher reads it again)
    let file = root.join(format!(".taskproxy/data/solution-{id}.md"));
    let theirs = std::fs::read_to_string(&file).unwrap().replace("name: \"Mine\"", "name: \"Theirs\"");
    std::fs::write(&file, &theirs).unwrap();
    assert!(page.borrow().draft.as_ref().is_some_and(Draft::changed), "the edit is kept");
    h.click(Role::Button, "Save Item").step();
    until(&mut h, &page, "the conflict", &|h, _| h.query(Role::Button, "Keep Mine").is_some());
    // (The dialog grown from its middle, at rest)
    h.pass_time(1.0).steps(2);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs, "nothing written over it");
    h.click(Role::Button, "Keep Mine").step();
    until(&mut h, &page, "saved", &|_, _| std::fs::read_to_string(&file).unwrap().contains("My words"));
}

/// The header holds New Item at the title's right; an item's Edit dialog holds Delete beside Cancel, which asks before
/// deleting; and a field is written beside its live preview.
#[tokio::test(flavor = "multi_thread")]
async fn an_item_is_edited_beside_its_preview_and_deleted_from_its_edit_dialog_after_asking() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _root) = project(dir.path()).await;
    crate::layout::forget_markdown_view();
    let ours = under_a_solution(&app, "Ours").await;
    let task = call(&app, "tasks_new", json!({ "kind": "task", "name": "Mine", "filter": ours })).await;
    let id = task["id"].as_str().unwrap().to_string();
    let (mut h, page) = harness(&app);
    show(&mut h, "Tasks");
    until(&mut h, &page, "listed", &|h, _| row(h, "Task Mine"));
    let title = h.get(Role::Heading, "Tasks").rect;
    let new = h.get(Role::Button, "New Item").rect;
    assert!(new.min.x > title.max.x && new.min.y < title.max.y, "New Item on the title's row, at its right");
    h.click(Role::ToggleButton, "Task Mine").step();
    until(&mut h, &page, "its tabs", &|h, _| h.query(Role::Tab, "Summary").is_some());
    assert!(h.query(Role::Button, "Delete").is_none() && h.query(Role::Button, "Delete Item").is_none(), "no Delete beside the item: it's in Edit");
    // A field: the markdown and its preview, side by side
    h.click(Role::Tab, "Summary").step();
    h.focus(Role::MultilineTextInput, "What needs to be done?");
    h.type_text("## Plan");
    h.steps(2);
    assert!(h.query(Role::Heading, "Plan").is_some(), "the preview follows what's typed");
    // Edit, then Delete Item, asked first
    h.click(Role::Button, "Edit").step();
    h.pass_time(1.0).steps(2);
    let (cancel, delete, save) = (h.get(Role::Button, "Cancel").rect, h.get(Role::Button, "Delete Item").rect, h.get(Role::Button, "Save").rect);
    assert!(cancel.max.x <= delete.min.x && delete.max.x < save.min.x, "Cancel, Delete Item, then Save");
    h.click(Role::Button, "Delete Item").step();
    h.pass_time(1.0).steps(2);
    let (app, item) = (app.clone(), json!({ "scope": "project", "id": id }));
    assert_eq!(call(&app, "tasks_get", item.clone()).await["name"], "Mine", "nothing deleted before it's answered");
    h.click(Role::Button, "Delete").step();
    until(&mut h, &page, "deleted", &|h, _| !row(h, "Task Mine"));
    assert!(taskproxy::commands::from_window(&app, crate::host::WINDOW, "tasks_get", Args::new(item).unwrap()).await.is_err());
}

/// Tasks that are files in the project's folder are said so, and made private once the person confirms it: the question
/// names the folder.
#[tokio::test(flavor = "multi_thread")]
async fn tasks_in_the_projects_folder_are_made_private_after_asking() {
    let dir = tempfile::tempdir().unwrap();
    let (app, root) = project(dir.path()).await;
    let ours = under_a_solution(&app, "Ours").await;
    let tag = ours["tags"][0].as_str().unwrap();
    let file = root.join(".taskproxy/data/task-abcdefghjk.md");
    std::fs::write(&file, format!("---\nid: \"abcdefghjk\"\ntype: \"task\"\nname: \"Old one\"\ntags: [\"{tag}\"]\norder: \"zz\"\n---\n")).unwrap();
    call(&app, "tasks_make_private", json!({})).await;
    std::fs::write(&file, format!("---\nid: \"abcdefghjk\"\ntype: \"task\"\nname: \"Pulled again\"\ntags: [\"{tag}\"]\norder: \"zz\"\nupdated: \"2027-01-01T00:00:00Z\"\n---\n")).unwrap();
    let (mut h, page) = harness(&app);
    show(&mut h, "Tasks");
    until(&mut h, &page, "listed", &|h, _| row(h, "Task Old one"));
    h.click(Role::Button, "Make Tasks Private").step();
    h.pass_time(1.0).steps(2);
    let folder = format!("{}/.taskproxy/data", root.to_string_lossy().replace('\\', "/"));
    assert!(h.tree().dump().contains(&folder), "{}", h.tree().dump());
    assert!(file.exists(), "nothing moved before it's answered");
    h.click(Role::Button, "Make Private").step();
    until(&mut h, &page, "moved", &|h, _| h.query(Role::Button, "Make Tasks Private").is_none() && row(h, "Task Pulled again"));
    assert!(!file.exists());
}

/// Tasks is one of the project's screens, at `/tasks` with its help; the Tools' Processes (once `tasks`) is apart.
#[test]
fn tasks_is_a_projects_screen_with_its_help() {
    let dir = tempfile::tempdir().unwrap();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
    assert!(crate::shell::PROJECT_LINKS.iter().any(|(name, path, _)| *name == "Tasks" && *path == "/tasks"));
    let mut shell = crate::shell::Shell::new(app, Arc::new(|| {}));
    shell.go("/tasks");
    assert_eq!(shell.native_page, Some(crate::shell::NativePage::Tasks));
    assert_eq!(shell.help_of().map(|h| h.0), Some("Tasks Help"));
    assert!(crate::assets::page("d/help/tasks.md").is_some());
    assert_eq!(crate::shell::tool_id("tasks"), "processes");
}

/// Add Link's Any offers every item that can be linked, problems first, then solutions, however many
/// solutions come first in the list (2026-12-08: it showed the first two dozen, all solutions, and no problem).
#[test]
fn add_links_any_offers_every_item_problems_first() {
    let mut choices: Vec<Value> = (0..40).map(|n| json!({ "id": format!("s{n}"), "kind": "solution", "name": format!("Solution {n}"), "ownTag": format!("solution-{n}") })).collect();
    choices.push(json!({ "id": "p1", "kind": "problem", "name": "A problem", "ownTag": "problem-1" }));
    choices.push(json!({ "id": "t1", "kind": "task", "name": "A task", "ownTag": "task-1" }));
    let list = json!({ "choices": choices });
    let any = crate::tasks::dialogs::link_choices(&list, "s0", &[], 0, "");
    assert_eq!(any.len(), 40, "every one but itself and the task");
    assert_eq!((any[0]["id"].as_str(), any[1]["id"].as_str()), (Some("p1"), Some("s1")));
    assert_eq!(crate::tasks::dialogs::link_choices(&list, "s0", &[], 1, "").len(), 1);
    // (A task's Add Link is on Solutions alone)
    assert!(crate::tasks::dialogs::link_choices(&list, "t1", &[], 2, "").iter().all(|c| c["kind"] == "solution"));
}

/// A new task needs the solution it's work on: Add Item waits for one chosen in Belongs to, which offers only
/// solutions still being worked on (never a problem), unless the dashboard already shows one's items.
#[tokio::test(flavor = "multi_thread")]
async fn a_new_task_is_added_only_once_it_belongs_to_a_solution() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = project(dir.path()).await;
    let slow = under_a_problem(&app, "Slow start").await;
    call(&app, "tasks_new", json!({ "kind": "solution", "name": "Shipped long ago", "filter": { "tags": slow["tags"], "statuses": ["status:done"] } })).await;
    let home = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Home", "filter": slow })).await;
    let (mut h, page) = harness(&app);
    until(&mut h, &page, "listed", &|h, _| row(h, "Problem Slow start"));
    h.click(Role::Button, "New Item").step();
    h.pass_time(1.0).steps(2);
    if let Some(dialogs::Dialog::NewItem { kind, .. }) = page.borrow_mut().dialog.as_mut() {
        *kind = LISTED.iter().position(|k| *k == Kind::Task).unwrap();
    }
    h.step();
    h.focus(Role::TextInput, "Name");
    h.type_text("Water the plants");
    h.steps(2);
    assert!(h.get(Role::Button, "Add Item").disabled, "nothing chosen yet");
    h.click(Role::ComboBox, "Belongs to").steps(2);
    assert!(h.query(Role::ListBoxOption, "Problem: Slow start").is_none(), "a task belongs to a solution, never a problem");
    assert!(h.query(Role::ListBoxOption, "Solution: Shipped long ago").is_none(), "only solutions still being worked on");
    h.click(Role::ListBoxOption, "Solution: Home").steps(2);
    assert!(!h.get(Role::Button, "Add Item").disabled);
    h.click(Role::Button, "Add Item").step();
    show(&mut h, "Tasks");
    until(&mut h, &page, "added", &|h, _| row(h, "Task Water the plants"));
    let listed = call(&app, "tasks_list", json!({ "filter": { "kinds": ["task"] } })).await;
    assert!(listed["items"][0]["tags"].as_array().unwrap().contains(&home["ownTag"]));
}

/// A problem's details say what's left before it becomes a story, each thing with a link to its item, and list its
/// solutions in a table with each one's status and tags; a solution says the same of its problem.
#[tokio::test(flavor = "multi_thread")]
async fn an_items_details_say_whats_left_before_its_story_and_table_its_links() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = project(dir.path()).await;
    let problem = call(&app, "tasks_new", json!({ "kind": "problem", "name": "Slow start" })).await;
    let under = json!({ "tags": [problem["ownTag"]] });
    let cache = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Cache it", "filter": under })).await;
    call(&app, "tasks_tag", json!({ "id": cache["id"], "tag": "status:in-progress", "on": true })).await;
    call(&app, "tasks_tag", json!({ "id": cache["id"], "tag": "bug", "on": true })).await;
    let (mut h, page) = harness(&app);
    until(&mut h, &page, "listed", &|h, _| row(h, "Problem Slow start"));
    h.click(Role::ToggleButton, "Problem Slow start").step();
    until(&mut h, &page, "its story", &|h, _| h.query(Role::Link, "Open Cache it").is_some());
    assert!(h.tree().dump().contains("Cache it is In Progress"), "{}", h.tree().dump());
    // The table: its name a link, its status and its tags
    assert!(h.query(Role::Link, "Cache it").is_some());
    assert!(h.tree().dump().contains("bug") && h.tree().dump().contains("In Progress"));
    h.click(Role::Link, "Open Cache it").step();
    until(&mut h, &page, "the solution", &|_, p| p.chosen.as_deref() == cache["id"].as_str());
    // Another item's story is folded away, its title saying how much is left
    until(&mut h, &page, "its problem's story, folded", &|h, _| h.query(Role::Button, "The story of Slow start (1 left)").is_some_and(|b| b.expanded == Some(false)));
    assert!(h.query(Role::Link, "Open Slow start").is_none());
    h.click(Role::Button, "The story of Slow start (1 left)").step();
    until(&mut h, &page, "unfolded", &|h, _| h.query(Role::Link, "Open Slow start").is_some());
    call(&app, "tasks_tag", json!({ "id": cache["id"], "tag": "status:done", "on": true })).await;
    let shown = call(&app, "tasks_get", json!({ "id": problem["id"] })).await;
    assert_eq!(shown["story"]["ready"], true);
    assert_eq!(shown["publishable"], true);
}

/// The status of each item in a table is chosen there: a problem's solutions, and a solution's tasks (never Concept),
/// without leaving the item shown.
#[tokio::test(flavor = "multi_thread")]
async fn a_linked_items_status_is_changed_in_the_table() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = project(dir.path()).await;
    let problem = call(&app, "tasks_new", json!({ "kind": "problem", "name": "Slow start" })).await;
    let cache = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Cache it", "filter": { "tags": [problem["ownTag"]], "statuses": ["status:planned"] } })).await;
    let lazy = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Load lazily", "filter": { "tags": [problem["ownTag"]], "statuses": ["status:planned"] } })).await;
    let task = call(&app, "tasks_new", json!({ "kind": "task", "name": "Measure it", "filter": { "tags": [cache["ownTag"]], "statuses": ["status:planned"] } })).await;
    let (mut h, page) = harness(&app);
    let shows = |h: &Harness<'_>, name: &str, status: &str| h.query(Role::ComboBox, &format!("Status of {name}")).is_some_and(|c| c.value.as_deref() == Some(status));
    until(&mut h, &page, "listed", &|h, _| row(h, "Problem Slow start"));
    h.click(Role::ToggleButton, "Problem Slow start").step();
    until(&mut h, &page, "its solutions", &|h, _| shows(h, "Cache it", "Planned") && shows(h, "Load lazily", "Planned"));
    h.click(Role::ComboBox, "Status of Cache it").steps(2);
    h.click(Role::ListBoxOption, "In Review").steps(2);
    until(&mut h, &page, "in review", &|h, _| shows(h, "Cache it", "In Review"));
    assert!(shows(&h, "Load lazily", "Planned"), "the other as it was");
    assert_eq!(page.borrow().chosen.as_deref(), problem["id"].as_str(), "still on the problem");
    assert_eq!(call(&app, "tasks_get", json!({ "id": cache["id"] })).await["status"], "status:in-review");
    assert_eq!(call(&app, "tasks_get", json!({ "id": lazy["id"] })).await["status"], "status:planned");

    h.click(Role::Link, "Cache it").step();
    until(&mut h, &page, "the solution's tasks", &|h, _| shows(h, "Measure it", "Planned"));
    assert!(h.query(Role::ComboBox, "Status of Slow start").is_none(), "a problem has no status");
    h.click(Role::ComboBox, "Status of Measure it").steps(2);
    assert!(h.query(Role::ListBoxOption, "Concept").is_none(), "a task is never a Concept");
    h.click(Role::ListBoxOption, "Done").steps(2);
    until(&mut h, &page, "done", &|h, _| shows(h, "Measure it", "Done"));
    assert_eq!(call(&app, "tasks_get", json!({ "id": task["id"] })).await["status"], "status:done");
}

/// The Next Step box walks an item through the flow: a problem asks for a proposal (New Item made for it, a
/// Concept), a proposal is chosen (Planned, the other one Cancelled), and the chosen solution asks for its tasks
/// (a task made for it, Planned, carrying its problem too).
#[tokio::test(flavor = "multi_thread")]
async fn the_next_step_walks_a_problem_through_proposals_a_choice_and_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = project(dir.path()).await;
    let problem = call(&app, "tasks_new", json!({ "kind": "problem", "name": "Slow start" })).await;
    let other = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Load lazily", "filter": { "tags": [problem["ownTag"]] } })).await;
    call(&app, "tasks_tag", json!({ "id": other["id"], "tag": "status:concept", "on": true })).await;
    let (mut h, page) = harness(&app);
    until(&mut h, &page, "listed", &|h, _| row(h, "Problem Slow start"));
    h.click(Role::ToggleButton, "Problem Slow start").step();
    until(&mut h, &page, "its next step", &|h, _| h.query(Role::Button, PROPOSE).is_some());
    assert!(h.query(Role::Button, "Concept").is_none(), "a problem has no status of its own");
    h.click(Role::Button, PROPOSE).step();
    h.pass_time(1.0).steps(2);
    h.focus(Role::TextInput, "Name");
    h.type_text("Cache it");
    h.steps(2);
    assert!(!h.get(Role::Button, "Add Item").disabled, "made for the problem, nothing to choose");
    h.click(Role::Button, "Add Item").step();
    until(&mut h, &page, "proposed and chosen", &|h, _| h.query(Role::Button, CHOOSE).is_some());
    h.pass_time(1.0).steps(2);
    h.click(Role::Button, CHOOSE).step();
    until(&mut h, &page, "planned, asking for tasks", &|h, _| h.query(Role::Button, ADD_TASK).is_some());
    let list = call(&app, "tasks_list", json!({})).await;
    let status_of = |item: &str| list["items"].as_array().unwrap().iter().find(|i| i["name"] == item).map(|i| i["status"].clone()).unwrap();
    assert_eq!(status_of("Cache it"), "status:planned");
    assert_eq!(status_of("Load lazily"), "status:cancelled");
    h.click(Role::Button, ADD_TASK).step();
    h.pass_time(1.0).steps(2);
    h.focus(Role::TextInput, "Name");
    h.type_text("Measure the start");
    h.steps(2);
    h.click(Role::Button, "Add Item").step();
    show(&mut h, "Tasks");
    until(&mut h, &page, "the task", &|h, _| row(h, "Task Measure the start"));
    let task = call(&app, "tasks_list", json!({ "filter": { "kinds": ["task"] } })).await["items"][0].clone();
    assert_eq!(task["status"], "status:planned");
    assert!(task["tags"].as_array().unwrap().contains(&json!("solution:cache-it")));
    assert!(!task["tags"].as_array().unwrap().contains(&json!("problem:slow-start")), "its problem is its solution's");
}

/// The next step for each place in the flow, and the statuses each kind is offered.
#[test]
fn the_next_step_follows_the_flow() {
    let (said, actions) = next_step(&json!({ "kind": "problem", "solutions": [] }));
    assert!(said.starts_with("Propose") && actions == [PROPOSE]);
    let proposals = json!({ "kind": "problem", "solutions": [{ "name": "A", "status": "status:concept" }, { "name": "B", "status": "status:cancelled" }] });
    assert!(next_step(&proposals).0.contains("Choose one of its 1 proposal (A)"));
    let working = json!({ "kind": "problem", "solutions": [{ "name": "A", "status": "status:in-progress" }] });
    assert_eq!(next_step(&working), (String::from("Being worked on: A. Its tasks are on the solution."), vec![]));
    assert_eq!(next_step(&json!({ "kind": "solution", "status": "status:concept" })).1, [CHOOSE]);
    let tasks = json!({ "kind": "solution", "status": "status:planned", "tasks": [{ "status": "status:done" }, { "status": "status:planned" }] });
    assert_eq!(next_step(&tasks), (String::from("1 of 2 tasks finished."), vec![ADD_TASK]));
    assert!(next_step(&json!({ "kind": "task", "links": [] })).0.starts_with("Link it"));
    assert!(statuses_for(Kind::Problem).is_empty() && !statuses_for(Kind::Task).contains(&Status::Concept) && statuses_for(Kind::Solution).len() == 7);
}

/// A task's details show its problem and its solution together, each with its Summary and a link to it, and the
/// solution's other tasks as chips, one click switching to another.
#[tokio::test(flavor = "multi_thread")]
async fn a_task_shows_its_problem_and_solution_and_switches_to_the_solutions_other_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = project(dir.path()).await;
    let problem = call(&app, "tasks_new", json!({ "kind": "problem", "name": "Slow start" })).await;
    call(&app, "tasks_save", json!({ "item": { "id": problem["id"], "fields": [{ "name": "Summary", "value": "Opening takes ten seconds." }] }, "base": problem["version"] })).await;
    let solution = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Cache it", "filter": { "tags": [problem["ownTag"]] } })).await;
    call(&app, "tasks_save", json!({ "item": { "id": solution["id"], "fields": [{ "name": "Summary", "value": "Keep what was read last time." }] }, "base": solution["version"] })).await;
    let under = json!({ "tags": [solution["ownTag"]] });
    call(&app, "tasks_new", json!({ "kind": "task", "name": "Measure it", "filter": under })).await;
    let config = call(&app, "tasks_new", json!({ "kind": "task", "name": "Cache the config", "filter": under })).await;
    let (mut h, page) = harness(&app);
    show(&mut h, "Tasks");
    until(&mut h, &page, "listed", &|h, _| row(h, "Task Measure it"));
    h.click(Role::ToggleButton, "Task Measure it").step();
    until(&mut h, &page, "its place", &|h, _| h.query(Role::ToggleButton, "Go to task Cache the config").is_some());
    let dump = h.tree().dump();
    assert!(dump.contains("Opening takes ten seconds.") && dump.contains("Keep what was read last time."), "both summaries: {dump}");
    assert!(h.query(Role::Link, "Slow start").is_some() && h.query(Role::Link, "Cache it").is_some());
    assert_eq!(h.get(Role::ToggleButton, "Go to task Measure it").selected, Some(true));
    // (Settled: a summary's height is known a frame after it shows)
    h.steps(2);
    h.click(Role::ToggleButton, "Go to task Cache the config").step();
    until(&mut h, &page, "the other task", &|_, p| p.chosen.as_deref() == config["id"].as_str());
    until(&mut h, &page, "it chosen among its solution's", &|h, _| h.query(Role::ToggleButton, "Go to task Cache the config").is_some_and(|b| b.selected == Some(true)));
    h.click(Role::Link, "Cache it").step();
    until(&mut h, &page, "the solution", &|_, p| p.chosen.as_deref() == solution["id"].as_str());
}

/// Every Project's answer is taken only for the toggles asked last: an older answer arriving after the toggles changed
/// showed items they don't (2026-12-09: the list asked for by the dashboard was keyed, Every Project's wasn't).
#[test]
fn every_projects_answer_for_toggles_since_changed_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
    let mut page = TasksPage::new(app, Arc::new(|| {}));
    page.scope = 2;
    page.asked = Some(String::from("2|now"));
    page.list_floor = 2;
    page.inbox.lock().unwrap().push(Incoming::All(1, Ok(json!({ "projects": [{ "name": "Old" }] }))));
    page.receive();
    assert!(page.all.is_none(), "the older answer is left");
    page.inbox.lock().unwrap().push(Incoming::All(2, Ok(json!({ "projects": [] }))));
    page.receive();
    assert_eq!(page.all, Some(Ok(json!({ "projects": [] }).into())));
}

/// The list read again after a change (the same scope and toggles, so the same key) takes only the last read's answer:
/// the read asked before the change, landing after the one asked after it, is left (2026-12-09: the two had the same
/// key, so whichever landed last was shown, and an item just made could vanish from the list).
#[test]
fn an_older_lists_answer_landing_last_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
    let mut page = TasksPage::new(app, Arc::new(|| {}));
    let work = taskproxy::app::settle::here();
    page.ask();
    let first = page.asks;
    page.stale.store(true, Ordering::SeqCst);
    page.ask();
    let second = page.asks;
    assert_ne!(first, second, "read again");
    // (The reads' own answers let land and set aside, for answers given here in the order to check)
    let started = Instant::now();
    while work.going() > 0 {
        assert!(started.elapsed() < Duration::from_secs(60), "the reads never ended");
        std::thread::yield_now();
    }
    page.inbox.lock().unwrap().clear();
    page.inbox.lock().unwrap().push(Incoming::Listed(second, Ok(json!({ "items": [{ "id": "new" }] }))));
    page.inbox.lock().unwrap().push(Incoming::Listed(first, Ok(json!({ "items": [] }))));
    page.receive();
    assert_eq!(page.list, Some(Ok(json!({ "items": [{ "id": "new" }] }).into())), "the newer answer stays");
}

/// Answers keep landing while the list, an item and the stories are asked for again and again, as a stream of changes
/// asks (2026-12-09: only the answer to the last ask was taken, and each had been asked again before it landed, so
/// none ever was).
#[test]
fn answers_keep_landing_while_asks_keep_coming() {
    let dir = tempfile::tempdir().unwrap();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
    let mut page = TasksPage::new(app, Arc::new(|| {}));
    let work = taskproxy::app::settle::here();
    page.tab = 1;
    page.chosen = Some(String::from("t1"));
    let mut asked = Vec::new();
    for _ in 0..3 {
        page.stale.store(true, Ordering::SeqCst);
        page.ask();
        asked.push(page.asks);
    }
    // (The reads' own answers let land and set aside, for answers given here)
    let started = Instant::now();
    while work.going() > 0 {
        assert!(started.elapsed() < Duration::from_secs(60), "the reads never ended");
        std::thread::yield_now();
    }
    page.inbox.lock().unwrap().clear();
    // Each round asked the item, the list, then the stories: the answers to the first round land after the last was asked
    let (first_round, last_round) = (asked[0], asked[2]);
    page.inbox.lock().unwrap().push(Incoming::Item(first_round - 2, String::from("t1"), Ok(json!({ "id": "t1", "kind": "task", "title": "One" }))));
    page.inbox.lock().unwrap().push(Incoming::Listed(first_round - 1, Ok(json!({ "items": [{ "id": "t1" }] }))));
    page.inbox.lock().unwrap().push(Incoming::Stories(first_round, Ok(json!({ "stories": [] }))));
    page.receive();
    assert_eq!(page.item.clone().and_then(Result::ok).map(|i| i["title"].clone()), Some(json!("One")), "the item taken");
    assert_eq!(page.list, Some(Ok(json!({ "items": [{ "id": "t1" }] }).into())), "the list taken");
    assert_eq!(page.stories, Some(Ok(json!({ "stories": [] }).into())), "the stories taken");
    // And a newer one after it, but not an older one after that
    page.inbox.lock().unwrap().push(Incoming::Listed(last_round - 1, Ok(json!({ "items": [] }))));
    page.inbox.lock().unwrap().push(Incoming::Listed(first_round - 1, Ok(json!({ "items": [{ "id": "old" }] }))));
    page.receive();
    assert_eq!(page.list, Some(Ok(json!({ "items": [] }).into())));
}

/// An item read before it was saved, answering after the save, doesn't rebuild its edit from the item as it was
/// (2026-12-09: it did, and the edit showed the fields from before the save).
#[test]
fn an_items_read_from_before_its_save_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
    let mut page = TasksPage::new(app, Arc::new(|| {}));
    page.chosen = Some(String::from("t1"));
    // (A read asked before the save, still coming)
    page.asks = 1;
    let read = page.asks;
    let item = |title: &str, version: &str| json!({ "id": "t1", "kind": "task", "version": version, "title": title, "questions": [{ "name": "title" }] });
    // (Shown before its save, as an item saved is: one not shown is asked for, whose own answer could land here)
    page.item = Some(Ok(item("Before", "v1")));
    page.saved("t1", None, &item("After", "v2"));
    page.inbox.lock().unwrap().push(Incoming::Item(read, String::from("t1"), Ok(item("Before", "v1"))));
    page.receive();
    let draft = page.draft.clone().expect("the saved item's edit");
    assert_eq!(draft.base.as_deref(), Some("v2"), "{:?}", draft.fields);
    assert_eq!(page.item.clone().unwrap().unwrap()["title"], "After");
}

/// Each remote screen makes its own: dropping it removes its event listener, while the app lives on.
#[tokio::test(flavor = "multi_thread")]
async fn a_dropped_taskspage_stops_listening() {
    let dir = tempfile::tempdir().unwrap();
    let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
    let woken = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let wake: std::sync::Arc<dyn Fn() + Send + Sync> = {
        let woken = woken.clone();
        std::sync::Arc::new(move || {
            woken.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        })
    };
    let woken_now = || woken.load(std::sync::atomic::Ordering::SeqCst);
    let shown = crate::tasks::TasksPage::new(app.clone(), wake);
    let before = woken_now();
    taskproxy::shell_view::testing::send_event(&app, taskproxy::services::tasks::CHANGED, serde_json::json!({}));
    assert!(woken_now() > before, "heard while shown");
    drop(shown);
    let before = woken_now();
    taskproxy::shell_view::testing::send_event(&app, taskproxy::services::tasks::CHANGED, serde_json::json!({}));
    assert_eq!(woken_now(), before, "not heard once dropped");
}

/// A save's answer arriving after another item was chosen leaves that one shown: it showed the saved item, or its
/// conflict, in the place of the one chosen.
#[test]
fn a_saves_answer_for_an_item_no_longer_chosen_leaves_the_one_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
    let mut page = TasksPage::new(app, Arc::new(|| {}));
    let chosen = json!({ "id": "b", "kind": "solution", "name": "B", "version": "2", "questions": [{ "name": "Summary", "question": "What?" }], "fields": [] });
    page.chosen = Some(String::from("b"));
    page.item = Some(Ok(chosen.clone()));
    page.draft = Some(Draft::of(&chosen));
    page.inbox.lock().unwrap().push(Incoming::Saved(String::from("a"), Some(BTreeMap::new()), Ok(json!({ "saved": { "id": "a", "kind": "solution", "name": "A", "version": "5", "fields": [] } }))));
    page.receive();
    assert_eq!(page.item, Some(Ok(chosen.clone())), "the item chosen still shows");
    assert_eq!(page.draft.as_ref().map(|d| d.id.as_str()), Some("b"));
    page.inbox.lock().unwrap().push(Incoming::Saved(String::from("a"), None, Ok(json!({ "conflict": { "mine": {}, "theirs": null, "theirsVersion": "6" } }))));
    page.receive();
    assert!(page.conflict.is_none(), "another item's conflict isn't offered as this one's");
    assert!(page.note.as_ref().is_some_and(|(_, variant)| *variant == "warning"), "it's said instead");
}

/// What's typed while a save is on its way is kept as an edit still to save; with nothing typed since, the item reads
/// as saved, even when the store tidied the text sent.
#[test]
fn text_typed_while_an_item_saves_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
    let mut page = TasksPage::new(app, Arc::new(|| {}));
    let questions = json!([{ "name": "Summary", "question": "What?" }]);
    let item = json!({ "id": "a", "kind": "solution", "name": "A", "version": "1", "questions": questions, "fields": [] });
    page.chosen = Some(String::from("a"));
    page.item = Some(Ok(item.clone()));
    let mut draft = Draft::of(&item);
    let fields = |text: &str| BTreeMap::from([(String::from("Summary"), String::from(text))]);
    let saved = |text: &str| Ok(json!({ "saved": { "id": "a", "kind": "solution", "name": "A", "version": "2", "fields": [{ "name": "Summary", "value": text }] } }));
    draft.fields = fields("Cache it, and more");
    page.draft = Some(draft.clone());
    page.inbox.lock().unwrap().push(Incoming::Saved(String::from("a"), Some(fields("Cache it")), saved("Cache it")));
    page.receive();
    let kept = page.draft.clone().unwrap();
    assert_eq!(kept.fields, fields("Cache it, and more"), "what was typed since is kept");
    assert_eq!((kept.was.clone(), kept.base.as_deref()), (fields("Cache it"), Some("2")), "from the version saved");
    assert!(kept.changed());
    // Nothing typed since: saved, though the store tidied the end of the text
    draft.fields = fields("Cache it  ");
    page.draft = Some(draft);
    page.inbox.lock().unwrap().push(Incoming::Saved(String::from("a"), Some(fields("Cache it  ")), saved("Cache it")));
    page.receive();
    assert!(!page.draft.as_ref().unwrap().changed());
}

/// A Delete asked about in one project stayed asked once another opened, and Yes deleted the item with that id here.
#[test]
fn a_delete_asked_about_in_another_project_is_not_asked_here() {
    let dir = tempfile::tempdir().unwrap();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
    let mut page = TasksPage::new(app, Arc::new(|| {}));
    page.project = Some(String::from("/projects/before"));
    page.confirm_delete = Some(String::from("cache-it"));
    page.load();
    assert!(page.confirm_delete.is_none());
}

/// A page with item `a` chosen, read, and its Summary typed into and not saved.
fn editing_a(app: AppCtx) -> TasksPage {
    let mut page = TasksPage::new(app, Arc::new(|| {}));
    let item = json!({ "id": "a", "kind": "solution", "name": "A", "version": "1", "questions": [{ "name": "Summary", "question": "What?" }], "fields": [] });
    page.chosen = Some(String::from("a"));
    page.item = Some(Ok(item.clone()));
    let mut draft = Draft::of(&item);
    draft.fields.insert(String::from("Summary"), String::from("Typed, not saved"));
    page.draft = Some(draft);
    page
}

/// Another item (or scope) chosen while the one chosen has changes not saved asks first, instead of dropping them
/// (2026-12-10: they were dropped without a word); Keep Editing keeps them, Discard Changes goes on.
#[test]
fn choosing_another_item_with_changes_not_saved_asks_first() {
    let dir = tempfile::tempdir().unwrap();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
    let mut page = editing_a(app);
    page.pick(Some(String::from("b")));
    assert_eq!(page.chosen.as_deref(), Some("a"), "not before it's answered");
    assert_eq!(page.leave, Some(Leave::Item(Some(String::from("b")))));
    page.answer_leave(false);
    assert_eq!((page.chosen.as_deref(), page.leave.clone()), (Some("a"), None));
    assert!(page.draft.as_ref().is_some_and(Draft::changed), "Keep Editing keeps them");
    page.pick(Some(String::from("b")));
    page.answer_leave(true);
    assert_eq!(page.chosen.as_deref(), Some("b"));
    assert!(page.draft.is_none());
}

/// Switching scope reads the new scope's lists instead of showing the old scope's until they come (its items could
/// be dragged and linked as if they were the new scope's).
#[test]
fn another_scope_shows_none_of_the_scope_befores_items() {
    let dir = tempfile::tempdir().unwrap();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
    let mut page = TasksPage::new(app, Arc::new(|| {}));
    page.list = Some(Ok(json!({ "items": [{ "id": "project-item" }] }).into()));
    page.stories = Some(Ok(json!([{ "id": "project-story" }]).into()));
    page.set_scope(1);
    assert_eq!(page.scope, 1);
    assert!(page.list.is_none() && page.stories.is_none(), "{:?}", page.list);
    // An item made in the scope left, answered now, isn't chosen here
    page.inbox.lock().unwrap().push(Incoming::Changed(Some((0, String::from("made-there"))), Ok(json!({})), "Added."));
    page.receive();
    assert_eq!(page.chosen, None);
}

/// Keep Mine after a rename (or a new type) met a file changed on disk sends the rename again from the file's version,
/// never the item's fields as read before it changed (2026-12-10: the rename was lost and the file's newer fields
/// were written over); a fields edit sends the fields as typed now.
#[test]
fn keep_mine_sends_again_the_edit_that_met_the_change() {
    let dir = tempfile::tempdir().unwrap();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
    let mut page = editing_a(app);
    let renamed = json!({ "id": "a", "name": "A renamed", "kind": "solution" });
    page.inbox.lock().unwrap().push(Incoming::Saved(String::from("a"), None, Ok(json!({ "conflict": { "mine": {}, "theirs": {}, "theirsVersion": "7", "sent": renamed } }))));
    page.receive();
    let conflict = page.conflict.clone().expect("the conflict shown");
    let (args, fields) = page.kept_mine(&conflict).unwrap();
    assert_eq!((args["item"].clone(), args["base"].clone(), fields), (renamed, json!("7"), None));
    let typed = json!({ "conflict": { "theirsVersion": "8", "sent": { "id": "a", "fields": [] } } });
    let (args, fields) = page.kept_mine(&typed["conflict"]).unwrap();
    assert_eq!((args["item"]["fields"][0]["value"].clone(), args["base"].clone()), (json!("Typed, not saved"), json!("8")));
    assert!(fields.is_some());
}

/// A story previewed for one item, answered once Publish Story was opened on another, isn't shown above that one's
/// Publish; nor is a preview of pages asked by an Import dialog closed since.
#[test]
fn a_preview_asked_by_another_dialog_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
    let mut publish = dialogs::Dialog::publish("b");
    publish.receive(dialogs::Reply::Preview(String::from("a"), Ok(json!({ "story": { "name": "A's" } }))));
    assert!(matches!(&publish, dialogs::Dialog::Publish { preview: None, .. }), "another item's story");
    publish.receive(dialogs::Reply::Preview(String::from("b"), Ok(json!({ "story": { "name": "B's" } }))));
    assert!(matches!(&publish, dialogs::Dialog::Publish { preview: Some(Ok(_)), .. }));
    let mut import = dialogs::Dialog::import(&app);
    import.receive(dialogs::Reply::Import([None, None, None], Ok(json!({ "items": [] }))));
    assert!(matches!(&import, dialogs::Dialog::Import(i) if i.preview.is_none()), "not asked by this dialog");
}

/// The screen says how work moves through it (problems, then solutions, then the worker's own tasks) until folded.
#[tokio::test(flavor = "multi_thread")]
async fn the_screen_explains_the_flow_and_folds_it_away() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = project(dir.path()).await;
    let (mut h, page) = harness(&app);
    let says = |h: &Harness<'_>, text: &str| h.tree().dump().contains(text);
    until(&mut h, &page, "the explanation", &|h, _| says(h, "Define the problem."));
    assert!(says(&h, "only they see, add and update them") && says(&h, "isn't a way to assign work"));
    h.click(Role::Button, HOW_TITLE).step();
    h.step();
    assert!(!says(&h, "Define the problem."), "folded: {}", h.tree().dump());
}

/// A plugin that syncs the project says how it goes at the top, with its page about it and Sync Now.
#[tokio::test(flavor = "multi_thread")]
async fn a_plugin_syncing_the_project_says_how_it_goes() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = project(dir.path()).await;
    let (mut h, page) = harness(&app);
    until(&mut h, &page, "listed", &|_, p| matches!(p.list, Some(Ok(_))) && !p.syncs_stale.load(Ordering::SeqCst));
    assert!(h.query(Role::Button, "Sync Now").is_none());
    let sync = |state: &str, running: bool| json!({ "id": "task-story", "name": "Task Story", "icon": "book-open", "running": running, "state": state, "text": "2 items need you.", "page": "sync", "params": { "key": "a" } });
    page.borrow_mut().syncs = vec![sync("attention", false)];
    h.step();
    assert!(h.tree().dump().contains("2 items need you.") && h.tree().dump().contains("Needs You"));
    assert!(h.query(Role::Button, "Sync Now").is_some());
    h.click(Role::Button, "Open Task Story").step();
    assert_eq!(page.borrow_mut().open_page.take().as_deref(), Some("/plugin/task-story/sync?key=a"));
    page.borrow_mut().syncs = vec![sync("attention", true)];
    h.step();
    assert!(h.query(Role::Button, "Sync Now").is_none(), "not while it's syncing");
    h.click(Role::RadioButton, "This Computer").steps(2);
    assert!(h.query(Role::Button, "Open Task Story").is_none(), "it syncs the project's");
}

/// Of a long list, only the items near what's in view are drawn, and the one chosen wherever it is.
#[test]
fn only_the_items_near_the_view_are_drawn() {
    let dir = tempfile::tempdir().unwrap();
    let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().to_path_buf()), crate::host::TestHost::default());
    let items: Vec<Value> = (0..2000).map(|n| json!({ "id": format!("i{n}"), "name": format!("Item {n}"), "kind": "problem", "kindLabel": "Problem" })).collect();
    let page = Rc::new(RefCell::new(TasksPage::new(app, Arc::new(|| {}))));
    page.borrow_mut().chosen = Some(String::from("i1500"));
    let drawn = page.clone();
    let mut h = Harness::new(move |ui| {
        ui.scroll_area("list", 600.0, |ui| drawn.borrow_mut().list_ui(ui, &items));
    });
    // (Each is measured the first time)
    h.set_size(vec2(500.0, 600.0)).steps(3);
    let tree = h.tree().dump();
    assert!(tree.contains("Problem Item 3\"") && tree.contains("Problem Item 1500\""), "{tree}");
    assert!(tree.matches("Problem Item ").count() < 100, "{}", tree.matches("Problem Item ").count());
}
