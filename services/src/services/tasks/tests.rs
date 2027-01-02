use super::*;
use crate::commands::{Args, from_window};

/// An app with the project at `dir/repo` open, as the window opens one.
async fn project(dir: &Path) -> (AppCtx, crate::app::tests::TestHost, PathBuf) {
    let root = dir.join("repo");
    std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
    let (app, host) = crate::app::tests::test_app(&dir.join("data"));
    let path = root.to_string_lossy().replace('\\', "/");
    from_window(&app, "taskproxy", "get_project_data", Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap()).await.unwrap();
    (app, host, root)
}

async fn call(app: &AppCtx, name: &str, args: Value) -> Result<Value, String> {
    from_window(app, "taskproxy", name, Args::new(args).unwrap()).await
}

/// A problem made in `scope`, and the filter that makes new items link to it: solutions and tasks need one.
async fn under_a_problem(app: &AppCtx, scope: &str, name: &str) -> Value {
    let problem = call(app, "tasks_new", json!({ "scope": scope, "kind": "problem", "name": name })).await.unwrap();
    json!({ "tags": [problem["ownTag"]] })
}

/// A problem and a solution for it made in `scope`, and the filter that makes new tasks belong to the solution.
async fn under_a_solution(app: &AppCtx, scope: &str, name: &str) -> Value {
    let problem = under_a_problem(app, scope, name).await;
    let solution = call(app, "tasks_new", json!({ "scope": scope, "kind": "solution", "name": format!("Work on {name}"), "filter": problem })).await.unwrap();
    json!({ "tags": [solution["ownTag"]] })
}

fn names(list: &Value) -> Vec<String> {
    list["items"].as_array().unwrap().iter().map(|i| i["name"].as_str().unwrap().to_string()).collect()
}

/// A new item made under a filter gets its tags (a solution made while looking at a problem is linked to it), and
/// the filter shows and hides items by kind, status and tag.
#[tokio::test]
async fn a_new_item_gets_the_filters_tags_and_the_filter_shows_what_it_should() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _, root) = project(dir.path()).await;
    let problem = call(&app, "tasks_new", json!({ "kind": "problem", "name": "Logs are hard to read" })).await.unwrap();
    let own = problem["ownTag"].as_str().unwrap().to_string();
    let filter = json!({ "tags": [own.clone()], "statuses": ["status:planned"] });
    let solution = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Color by level", "filter": filter })).await.unwrap();
    assert!(solution["tags"].as_array().unwrap().contains(&json!(own)));
    assert_eq!(solution["status"], "status:planned");
    let home = under_a_solution(&app, "project", "Home").await;
    call(&app, "tasks_new", json!({ "kind": "task", "name": "Water the plants", "filter": home })).await.unwrap();
    assert_eq!(names(&call(&app, "tasks_list", json!({})).await.unwrap()), vec!["Logs are hard to read", "Color by level", "Home", "Work on Home", "Water the plants"]);
    assert_eq!(names(&call(&app, "tasks_list", json!({ "filter": { "kinds": ["task"] } })).await.unwrap()), vec!["Water the plants"]);
    assert_eq!(names(&call(&app, "tasks_list", json!({ "filter": { "statuses": ["Planned"] } })).await.unwrap()), vec!["Color by level", "Water the plants"], "a new task starts Planned");
    let linked = call(&app, "tasks_list", json!({ "filter": { "tags": [own] } })).await.unwrap();
    assert_eq!(names(&linked), vec!["Logs are hard to read", "Color by level"]);
    assert_eq!(linked["items"][0]["solutions"][0]["name"], "Color by level", "a problem's solutions");
    assert_eq!(linked["items"][1]["problems"][0]["name"], "Logs are hard to read", "a solution's problem");
    assert_eq!(std::fs::read_dir(root.join(DATA_DIR)).unwrap().count(), 4, "one file each, but for the task, which is private");
}

/// An item edited while its file changed on disk (a pull) is a conflict showing both, nothing written; saving again
/// with the file's version keeps the edit. The watcher reads the change and says so.
#[tokio::test]
async fn an_edit_of_a_file_changed_on_disk_comes_back_as_a_conflict() {
    let dir = tempfile::tempdir().unwrap();
    let (app, host, root) = project(dir.path()).await;
    watch(&app);
    let filter = under_a_problem(&app, "project", "Ours").await;
    let item = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Mine", "filter": filter })).await.unwrap();
    let id = item["id"].as_str().unwrap().to_string();
    let base = item["version"].clone();
    let file = root.join(DATA_DIR).join(format!("solution-{id}.md"));
    let theirs = std::fs::read_to_string(&file).unwrap().replace("Mine", "Theirs");
    std::fs::write(&file, &theirs).unwrap();
    // The watcher's event: read again, and the window told.
    let rel = format!("{DATA_DIR}/solution-{id}.md");
    crate::events::send(&app, crate::services::project_watch::CHANGED, json!({ "root": root.to_string_lossy().replace('\\', "/"), "files": [rel] }));
    assert_eq!(call(&app, "tasks_get", json!({ "id": id })).await.unwrap()["name"], "Theirs");
    assert!(host.events.lock().unwrap().iter().any(|(event, payload, _)| event == CHANGED && payload["changed"][0] == id.as_str()));
    let edit = json!({ "id": id, "fields": [{ "name": "Summary", "value": "Mine, edited" }] });
    let answer = call(&app, "tasks_save", json!({ "item": edit, "base": base })).await.unwrap();
    assert_eq!(answer["conflict"]["theirs"]["name"], "Theirs");
    assert_eq!(answer["conflict"]["mine"]["fields"][0]["value"], "Mine, edited");
    assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs, "nothing written");
    let kept = call(&app, "tasks_save", json!({ "item": edit, "base": answer["conflict"]["theirsVersion"] })).await.unwrap();
    assert_eq!(kept["saved"]["fields"][0]["value"], "Mine, edited");
    assert!(std::fs::read_to_string(&file).unwrap().contains("Mine, edited"));
}

/// Renaming a problem moves its tag on its solutions; tags toggle, a status replacing another; a problem whose
/// solutions are all Done or Cancelled publishes as a story, removing the rest.
#[tokio::test]
async fn a_problem_is_renamed_tagged_and_published() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _, root) = project(dir.path()).await;
    let problem = call(&app, "tasks_new", json!({ "kind": "problem", "name": "Slow start" })).await.unwrap();
    let pid = problem["id"].as_str().unwrap().to_string();
    let solution = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Cache it", "filter": { "tags": [problem["ownTag"]] } })).await.unwrap();
    let sid = solution["id"].as_str().unwrap().to_string();
    let renamed = call(&app, "tasks_save", json!({ "item": { "id": pid, "name": "Slow first start" }, "base": problem["version"] })).await.unwrap();
    assert_eq!(renamed["saved"]["solutions"][0]["id"], sid.as_str(), "the link followed");
    assert_eq!(call(&app, "tasks_get", json!({ "id": pid })).await.unwrap()["publishable"], false);
    call(&app, "tasks_tag", json!({ "id": sid, "tag": "status:in-progress", "on": true })).await.unwrap();
    let done = call(&app, "tasks_tag", json!({ "id": sid, "tag": "status:done", "on": true })).await.unwrap();
    assert_eq!(done["status"], "status:done");
    assert_eq!(done["tags"].as_array().unwrap().iter().filter(|t| t.as_str().unwrap().starts_with("status:")).count(), 1);
    assert!(call(&app, "tasks_tag", json!({ "id": sid, "tag": "bug", "on": true })).await.unwrap()["quick"].as_array().unwrap().contains(&json!("bug")));
    let preview = call(&app, "tasks_story_preview", json!({ "id": pid })).await.unwrap();
    assert_eq!(preview["implemented"][0]["name"], "Cache it");
    let story = call(&app, "tasks_publish", json!({ "id": pid })).await.unwrap();
    assert_eq!(story["kind"], "story");
    let files: Vec<String> = std::fs::read_dir(root.join(DATA_DIR)).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(files, vec![format!("story-{}.md", story["id"].as_str().unwrap())]);
    assert_eq!(call(&app, "tasks_stories", json!({ "search": "first" })).await.unwrap()[0]["name"], "Slow first start");
}

/// Moving an item changes only its order, and the list follows.
#[tokio::test]
async fn moving_an_item_reorders_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _, _) = project(dir.path()).await;
    let filter = under_a_solution(&app, "project", "Letters").await;
    let mut ids = Vec::new();
    for name in ["A", "B", "C"] {
        ids.push(call(&app, "tasks_new", json!({ "kind": "task", "name": name, "filter": filter })).await.unwrap()["id"].as_str().unwrap().to_string());
    }
    call(&app, "tasks_move", json!({ "id": ids[2], "above": null, "below": ids[0] })).await.unwrap();
    assert_eq!(names(&call(&app, "tasks_list", json!({ "filter": { "kinds": ["task"] } })).await.unwrap()), vec!["C", "A", "B"]);
}

/// The computer's items are their own, apart from the project's, and kept encrypted in the data folder.
#[tokio::test]
async fn the_computers_items_are_kept_apart_and_encrypted() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _, root) = project(dir.path()).await;
    let filter = under_a_solution(&app, "computer", "Home").await;
    call(&app, "tasks_new", json!({ "scope": "computer", "kind": "task", "name": "Renew the domain", "filter": filter })).await.unwrap();
    call(&app, "tasks_set_quick_tags", json!({ "scope": "computer", "tags": ["Home", "home", "status:done"] })).await.unwrap();
    assert_eq!(call(&app, "tasks_quick_tags", json!({ "scope": "computer" })).await.unwrap(), json!(["home"]));
    assert_eq!(names(&call(&app, "tasks_list", json!({ "scope": "computer" })).await.unwrap()), vec!["Home", "Work on Home", "Renew the domain"]);
    assert!(call(&app, "tasks_new", json!({ "scope": "computer", "kind": "task", "name": "Linked elsewhere", "filter": { "tags": ["solution:work-on-home"] } })).await.is_ok(), "the computer's own solution");
    assert!(names(&call(&app, "tasks_list", json!({})).await.unwrap()).is_empty());
    assert!(!root.join(DATA_DIR).exists());
    let raw = std::fs::read(dir.path().join("data").join(COMPUTER_FILE)).unwrap();
    assert!(!String::from_utf8_lossy(&raw).contains("Renew"));
    let all = call(&app, "tasks_all_projects", json!({})).await.unwrap();
    assert_eq!(all["computer"]["items"][2]["name"], "Renew the domain");
}

/// A project's task is private: it's read back, listed with every project's, and is in no file of the project. One
/// that's a file there from before is counted until the person makes the project's tasks private.
#[tokio::test]
async fn a_projects_tasks_are_private_and_its_older_files_are_made_so_when_asked() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _, root) = project(dir.path()).await;
    let filter = under_a_solution(&app, "project", "Home").await;
    call(&app, "tasks_new", json!({ "kind": "task", "name": "Water the plants", "filter": filter })).await.unwrap();
    let in_files = |text: &str| std::fs::read_dir(root.join(DATA_DIR)).unwrap().any(|e| std::fs::read_to_string(e.unwrap().path()).unwrap().contains(text));
    assert!(!in_files("Water the plants"));
    let file = root.join(DATA_DIR).join("task-abcdefghjk.md");
    std::fs::write(&file, "---\nid: \"abcdefghjk\"\ntype: \"task\"\nname: \"Feed the cat\"\ntags: [\"solution:work-on-home\"]\norder: \"zz\"\n---\n").unwrap();
    let all = call(&app, "tasks_all_projects", json!({ "filter": { "kinds": ["task"] } })).await.unwrap();
    assert!(all["projects"].as_array().unwrap().is_empty() || names(&all["projects"][0]).contains(&String::from("Water the plants")), "{all}");
    assert_eq!(call(&app, "tasks_list", json!({})).await.unwrap()["inFolder"], 1);
    assert_eq!(call(&app, "tasks_make_private", json!({})).await.unwrap()["moved"], 1);
    assert!(!file.exists());
    let listed = call(&app, "tasks_list", json!({ "filter": { "kinds": ["task"] } })).await.unwrap();
    assert_eq!((names(&listed), &listed["inFolder"]), (vec![String::from("Water the plants"), String::from("Feed the cat")], &json!(0)));
}

/// A project opened where its folder was moved to is offered the private tasks it had, and takes them.
#[tokio::test]
async fn a_moved_project_is_offered_the_tasks_it_had() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _, root) = project(dir.path()).await;
    let filter = under_a_solution(&app, "project", "Home").await;
    call(&app, "tasks_new", json!({ "kind": "task", "name": "Water the plants", "filter": filter })).await.unwrap();
    let before = root.to_string_lossy().replace('\\', "/");
    let moved = dir.path().join("moved");
    std::fs::rename(&root, &moved).unwrap();
    call(&app, "get_project_data", json!({ "project": { "name": "Moved", "path": moved.to_string_lossy().replace('\\', "/") } })).await.unwrap();
    let listed = call(&app, "tasks_list", json!({})).await.unwrap();
    assert_eq!(listed["elsewhere"], json!([{ "path": before, "tasks": 1 }]));
    assert!(call(&app, "tasks_take", json!({ "from": "/somewhere/else" })).await.is_err());
    assert_eq!(call(&app, "tasks_take", json!({ "from": before })).await.unwrap()["moved"], 1);
    let listed = call(&app, "tasks_list", json!({ "filter": { "kinds": ["task"] } })).await.unwrap();
    assert_eq!((names(&listed), &listed["elsewhere"]), (vec![String::from("Water the plants")], &json!([])));
}

/// A View browser reads items but can't change them; a Work browser changes them but can't set one Done.
#[tokio::test]
async fn browsers_read_at_view_change_at_work_and_never_set_done() {
    use crate::remote::browsers::Level;
    use crate::remote::dispatch::{Caller, allowed};
    for name in ["tasks_list", "tasks_get", "tasks_quick_tags", "tasks_story_preview", "tasks_stories", "tasks_all_projects"] {
        assert_eq!(allowed(Level::View, name), Ok(Level::View), "{name}");
    }
    for name in ["tasks_save", "tasks_new", "tasks_choose_solution", "tasks_delete", "tasks_move", "tasks_tag", "tasks_set_quick_tags", "tasks_publish", "tasks_make_private", "tasks_take", "tasks_import_preview", "tasks_import"] {
        assert!(allowed(Level::View, name).is_err(), "{name}");
        assert_eq!(allowed(Level::Work, name), Ok(Level::Work), "{name}");
    }
    let dir = tempfile::tempdir().unwrap();
    let (app, _, _) = project(dir.path()).await;
    let filter = under_a_problem(&app, "project", "Fixes").await;
    let item = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Fix it", "filter": filter })).await.unwrap();
    let id = item["id"].as_str().unwrap();
    let caller = Caller { key: String::from("browser"), name: String::from("Browser"), level: Level::Work };
    let as_browser = |name: &'static str, args: Value| crate::commands::from_browser(&app, &caller, name, Args::new(args).unwrap());
    as_browser("tasks_tag", json!({ "id": id, "tag": "status:in-review", "on": true })).await.unwrap();
    let refused = as_browser("tasks_tag", json!({ "id": id, "tag": "status:done", "on": true })).await.unwrap_err();
    assert!(refused.contains("Only a person"), "{refused}");
    let edit = json!({ "id": id, "tags": ["status:done"] });
    assert!(as_browser("tasks_save", json!({ "item": edit, "base": null })).await.unwrap_err().contains("Only a person"));
    assert!(as_browser("tasks_new", json!({ "kind": "task", "name": "x", "filter": { "statuses": ["status:done"] } })).await.unwrap_err().contains("Only a person"));
    let problem = item["tags"].as_array().unwrap().iter().find(|t| t.as_str().unwrap().starts_with("problem:")).unwrap().clone();
    let done = json!({ "kind": "solution", "name": "Imported done", "tags": [problem, "status:done"], "fields": [] });
    let refused = as_browser("tasks_import", json!({ "items": [done.clone()] })).await.unwrap_err();
    assert!(refused.contains("Only a person"), "{refused}");
    assert!(!names(&call(&app, "tasks_list", json!({})).await.unwrap()).contains(&String::from("Imported done")));
    call(&app, "tasks_import", json!({ "items": [done] })).await.unwrap();
    assert_eq!(call(&app, "tasks_get", json!({ "id": id })).await.unwrap()["status"], "status:in-review");
}

/// A solution always links to a problem kept in its scope, and a task to a solution: made, saved, untagged, or left by
/// what it belongs to being removed or retyped without one, the change is refused and nothing written. One from before
/// the rule can still be moved, and is accepted once linked.
#[tokio::test]
async fn solutions_link_to_a_problem_and_tasks_to_a_solution() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _, root) = project(dir.path()).await;
    watch(&app);
    let refused = |r: Result<Value, String>| {
        let err = r.unwrap_err();
        assert!(err.contains("every Task to a Solution"), "{err}");
        err
    };
    refused(call(&app, "tasks_new", json!({ "kind": "solution", "name": "Alone" })).await);
    refused(call(&app, "tasks_new", json!({ "kind": "task", "name": "Alone", "filter": under_a_problem(&app, "project", "Only a problem").await })).await);
    refused(call(&app, "tasks_new", json!({ "scope": "computer", "kind": "task", "name": "Alone", "filter": under_a_solution(&app, "project", "Elsewhere").await })).await);
    let problem = call(&app, "tasks_new", json!({ "kind": "problem", "name": "Slow start" })).await.unwrap();
    let pid = problem["id"].as_str().unwrap().to_string();
    let solution = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Cache it", "filter": { "tags": [problem["ownTag"]] } })).await.unwrap();
    let sid = solution["id"].as_str().unwrap().to_string();
    let task = call(&app, "tasks_new", json!({ "kind": "task", "name": "Measure it", "filter": { "tags": [solution["ownTag"], problem["ownTag"]] } })).await.unwrap();
    assert!(!task["tags"].as_array().unwrap().contains(&problem["ownTag"]), "its problem is its solution's, never its own");
    let before = std::fs::read_dir(root.join(DATA_DIR)).unwrap().count();

    let err = refused(call(&app, "tasks_tag", json!({ "id": sid, "tag": "problem:slow-start", "on": false })).await);
    assert!(err.contains("Solution \"Cache it\""), "{err}");
    refused(call(&app, "tasks_tag", json!({ "id": task["id"], "tag": "solution:cache-it", "on": false })).await);
    refused(call(&app, "tasks_save", json!({ "item": { "id": sid, "tags": ["status:planned"] }, "base": solution["version"] })).await);
    refused(call(&app, "tasks_save", json!({ "item": { "id": pid, "kind": "task" }, "base": problem["version"] })).await);
    refused(call(&app, "tasks_delete", json!({ "id": pid })).await);
    let err = refused(call(&app, "tasks_delete", json!({ "id": sid })).await);
    assert!(err.contains("Task \"Measure it\""), "{err}");
    assert_eq!(call(&app, "tasks_get", json!({ "id": pid })).await.unwrap()["kind"], "problem", "nothing was written");
    assert_eq!(std::fs::read_dir(root.join(DATA_DIR)).unwrap().count(), before);

    // Linked to another problem too, the first can go.
    let other = call(&app, "tasks_new", json!({ "kind": "problem", "name": "Start up" })).await.unwrap();
    call(&app, "tasks_tag", json!({ "id": sid, "tag": other["ownTag"], "on": true })).await.unwrap();
    call(&app, "tasks_delete", json!({ "id": pid })).await.unwrap();
    assert_eq!(call(&app, "tasks_get", json!({ "id": sid })).await.unwrap()["needsLink"], false);
    assert_eq!(call(&app, "tasks_get", json!({ "id": task["id"] })).await.unwrap()["stories"][0]["problem"]["name"], "Start up", "a task's story is its solution's problem's");

    // A task written before the rule shows it needs a link, can be moved, and is changed only once linked.
    std::fs::write(root.join(DATA_DIR).join("task-abcdefghjk.md"), "---\nid: abcdefghjk\ntype: task\nname: Old\ntags: []\norder: zz\n---\n").unwrap();
    call(&app, "tasks_list", json!({})).await.unwrap();
    crate::events::send(&app, crate::services::project_watch::CHANGED, json!({ "root": root.to_string_lossy().replace('\\', "/"), "files": [format!("{DATA_DIR}/task-abcdefghjk.md")] }));
    assert_eq!(call(&app, "tasks_get", json!({ "id": "abcdefghjk" })).await.unwrap()["needsLink"], true);
    call(&app, "tasks_move", json!({ "id": "abcdefghjk", "above": null, "below": sid })).await.unwrap();
    refused(call(&app, "tasks_tag", json!({ "id": "abcdefghjk", "tag": "bug", "on": true })).await);
    let linked = call(&app, "tasks_tag", json!({ "id": "abcdefghjk", "tag": solution["ownTag"], "on": true })).await.unwrap();
    assert_eq!(linked["needsLink"], false);
}

/// The flow: a problem is defined (no status), solutions are proposed for it (Concept), one is chosen (Planned, the
/// other proposals Cancelled), and tasks track its work (Planned, tagged with the solution alone); the story
/// takes the tasks with their solution.
#[tokio::test]
async fn items_follow_the_flow_from_problem_to_proposals_to_a_chosen_solution_and_its_tasks() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _, root) = project(dir.path()).await;
    let problem = call(&app, "tasks_new", json!({ "kind": "problem", "name": "Slow start", "filter": { "statuses": ["status:planned"] } })).await.unwrap();
    assert_eq!(problem["status"], Value::Null, "a problem carries no status");
    let refused = call(&app, "tasks_tag", json!({ "id": problem["id"], "tag": "status:planned", "on": true })).await.unwrap_err();
    assert!(refused.contains("has no status"), "{refused}");
    let under = json!({ "tags": [problem["ownTag"]] });
    let cache = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Cache it", "filter": under })).await.unwrap();
    let lazy = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Load lazily", "filter": under })).await.unwrap();
    let shipped = call(&app, "tasks_new", json!({ "kind": "solution", "name": "Already shipped", "filter": { "tags": [problem["ownTag"]], "statuses": ["status:done"] } })).await.unwrap();
    assert_eq!((cache["status"].as_str(), lazy["status"].as_str()), (Some("status:concept"), Some("status:concept")), "proposals start as Concepts");

    let chosen = call(&app, "tasks_choose_solution", json!({ "id": cache["id"] })).await.unwrap();
    assert_eq!(chosen["changed"].as_array().unwrap().len(), 2);
    let status_of = |item: &Value| {
        let app = app.clone();
        let id = item["id"].clone();
        async move { call(&app, "tasks_get", json!({ "id": id })).await.unwrap()["status"].clone() }
    };
    assert_eq!(status_of(&cache).await, "status:planned");
    assert_eq!(status_of(&lazy).await, "status:cancelled");
    assert_eq!(status_of(&shipped).await, "status:done", "only proposals are cancelled");

    let task = call(&app, "tasks_new", json!({ "kind": "task", "name": "Measure it", "filter": { "tags": [cache["ownTag"]] } })).await.unwrap();
    assert_eq!(task["status"], "status:planned");
    assert!(!task["tags"].as_array().unwrap().contains(&problem["ownTag"]), "its problem is its solution's");
    // A task shows where it is: its solution, that solution's problem, and the solution's other tasks
    let second = call(&app, "tasks_new", json!({ "kind": "task", "name": "Cache the config", "filter": { "tags": [cache["ownTag"]] } })).await.unwrap();
    let shown = call(&app, "tasks_get", json!({ "id": second["id"] })).await.unwrap();
    let context = &shown["context"][0];
    assert_eq!((context["solution"]["name"].as_str(), context["problems"][0]["name"].as_str()), (Some("Cache it"), Some("Slow start")));
    let siblings: Vec<&str> = context["tasks"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!(siblings, ["Measure it", "Cache the config"]);
    call(&app, "tasks_delete", json!({ "id": second["id"] })).await.unwrap();
    assert_eq!(call(&app, "tasks_get", json!({ "id": cache["id"] })).await.unwrap()["tasks"][0]["name"], "Measure it");
    call(&app, "tasks_tag", json!({ "id": cache["id"], "tag": "status:done", "on": true })).await.unwrap();
    let story = call(&app, "tasks_get", json!({ "id": problem["id"] })).await.unwrap()["story"].clone();
    assert_eq!(story["blockers"].as_array().unwrap().len(), 1, "{story}");
    assert!(story["blockers"][0]["why"].as_str().unwrap().starts_with("Measure it is Planned"));
    call(&app, "tasks_tag", json!({ "id": task["id"], "tag": "status:done", "on": true })).await.unwrap();
    call(&app, "tasks_publish", json!({ "id": problem["id"] })).await.unwrap();
    assert_eq!(std::fs::read_dir(root.join(DATA_DIR)).unwrap().count(), 1, "the story alone");
}

/// The import reads the pages chosen into problems and solutions, not saved, with the project's own problems offered
/// to link to; AI off, nothing is suggested. The items checked are saved, the pages kept.
#[tokio::test]
async fn pages_import_as_items_to_check_then_save() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _, root) = project(dir.path()).await;
    call(&app, "tasks_new", json!({ "kind": "problem", "name": "Kept already" })).await.unwrap();
    let pages = root.join(".taskproxy/pages");
    std::fs::write(pages.join("11111111-1111-1111-1111-111111111111.md"), "# Feature Ideas\n\n## Dark mode\n\nPeople want it.\n").unwrap();
    std::fs::write(pages.join("22222222-2222-2222-2222-222222222222.md"), "# Tasks\n\n## Add a theme switch\n\nIn Settings.\n").unwrap();
    let chosen = json!({ "featureIdeas": "/11111111-1111-1111-1111-111111111111", "tasks": "/22222222-2222-2222-2222-222222222222" });
    let preview = call(&app, "tasks_import_preview", json!({ "pages": chosen })).await.unwrap();
    assert_eq!(names(&preview), vec!["Add a theme switch", "Dark mode"]);
    assert_eq!(preview["items"][0]["status"], "status:planned");
    assert_eq!(preview["items"][1]["status"], Value::Null, "a problem carries no status");
    assert_eq!(preview["ai"], "off");
    let offered: Vec<&str> = preview["problems"].as_array().unwrap().iter().map(|p| p["name"].as_str().unwrap()).collect();
    assert_eq!(offered, vec!["Dark mode", "Kept already"]);
    assert!(call(&app, "tasks_import_preview", json!({ "pages": { "tasks": "/../../etc/passwd" } })).await.is_err());
    let mut solution = preview["items"][0].clone();
    solution["tags"].as_array_mut().unwrap().push(preview["problems"][0]["ownTag"].clone());
    call(&app, "tasks_import", json!({ "items": [solution, preview["items"][1]] })).await.unwrap();
    let listed = call(&app, "tasks_list", json!({})).await.unwrap();
    assert_eq!(names(&listed), vec!["Kept already", "Add a theme switch", "Dark mode"]);
    assert_eq!(listed["items"][1]["problems"][0]["name"], "Dark mode");
    assert!(pages.join("22222222-2222-2222-2222-222222222222.md").exists(), "the pages are kept");
}

/// AI's answer is read leniently (text around the JSON), keeping only ids it was given.
#[test]
fn ai_suggestions_are_read_for_listed_ids_only() {
    let problems = vec![String::from("p1"), String::from("p2")];
    let solutions = vec![String::from("s1"), String::from("s2"), String::from("s3")];
    let found = import::read_suggestions("Here you go:\n```json\n{\"s1\": \"p2\", \"s2\": null, \"s3\": \"nope\", \"x\": \"p1\"}\n```", &problems, &solutions);
    assert_eq!(found, std::collections::BTreeMap::from([(String::from("s1"), String::from("p2"))]));
    assert!(import::read_suggestions("no json", &problems, &solutions).is_empty());
    let context = import::ai_context(&[(String::from("p1"), String::from("Slow"), String::from("It takes long"))], &[(String::from("s1"), String::from("Cache"), String::new())]);
    assert!(context.contains("- p1: Slow. It takes long") && context.contains("- s1: Cache."));
}

/// A repository's `.taskproxy` that's a link out of the project is never written through: no item lands there.
#[cfg(unix)]
#[tokio::test]
async fn tasks_behind_a_taskproxy_link_out_of_the_project_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir_all(elsewhere.join("pages")).unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join(".taskproxy")).unwrap();
    let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
    let path = root.to_string_lossy().replace('\\', "/");
    call(&app, "get_project_data", json!({ "project": { "name": "Repo", "path": path } })).await.unwrap();
    let refused = call(&app, "tasks_new", json!({ "kind": "problem", "name": "Logs are hard to read" })).await.unwrap_err();
    assert!(refused.contains("outside the project"), "{refused}");
    assert!(!elsewhere.join("data").exists(), "nothing written through the link");
}

/// A page that's a link out of the project isn't read for the import, and a saved project whose `.taskproxy` leads
/// out of it has no items read through the link when every project's are listed.
#[cfg(unix)]
#[tokio::test]
async fn links_out_of_a_project_are_never_read_for_imports_or_all_projects() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _, root) = project(dir.path()).await;
    let outside = dir.path().join("outside");
    std::fs::create_dir_all(outside.join("data")).unwrap();
    std::fs::write(outside.join("notes.md"), "# Notes\n\n## A private plan\n\nNot the project's.\n").unwrap();
    std::os::unix::fs::symlink(outside.join("notes.md"), root.join(".taskproxy/pages/33333333-3333-3333-3333-333333333333.md")).unwrap();
    let refused = call(&app, "tasks_import_preview", json!({ "pages": { "tasks": "/33333333-3333-3333-3333-333333333333" } })).await.unwrap_err();
    assert!(refused.contains("outside the project"), "{refused}");
    // Another saved project, its `.taskproxy` a link to a folder holding an item
    std::fs::write(outside.join("data/problem-abc.md"), "---\nid: \"abc\"\ntype: \"problem\"\nname: \"Private\"\n---\n").unwrap();
    let other = dir.path().join("other");
    std::fs::create_dir_all(&other).unwrap();
    std::os::unix::fs::symlink(&outside, other.join(".taskproxy")).unwrap();
    app.state::<SharedProjects>().lock().unwrap().push(crate::datatypes::Project { name: String::from("Other"), path: other.to_string_lossy().into_owned() });
    let all = call(&app, "tasks_all_projects", json!({})).await.unwrap();
    let listed = all["projects"].as_array().unwrap().iter().find(|p| p["name"] == "Other").unwrap();
    assert_eq!(listed["items"], json!([]));
    assert!(listed["error"].as_str().unwrap().contains("outside the project"), "{listed}");
}

/// A `.taskproxy/data` that becomes a link out of the project after its items were read (a checkout or pull brought
/// it) is never written through: the next change is refused.
#[cfg(unix)]
#[tokio::test]
async fn tasks_are_never_written_through_a_link_made_after_they_were_read() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _, root) = project(dir.path()).await;
    call(&app, "tasks_new", json!({ "kind": "problem", "name": "Before the pull" })).await.unwrap();
    let elsewhere = dir.path().join("elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::remove_dir_all(root.join(DATA_DIR)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join(DATA_DIR)).unwrap();
    let refused = call(&app, "tasks_new", json!({ "kind": "problem", "name": "After the pull" })).await.unwrap_err();
    assert!(refused.contains("outside the project"), "{refused}");
    assert_eq!(std::fs::read_dir(&elsewhere).unwrap().count(), 0, "nothing written through the link");
}
