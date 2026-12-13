//! Synced variables: reading and applying this computer's values, the commands, who may sync, and computers syncing
//! over loopback.

use super::*;
use crate::remote::browsers::{Kind, Level};
use crate::remote::dispatch::Caller;
use serde_json::json;

fn global_data(variables: &[&str], values: Value) -> TaskProxyData {
    let mut data = TaskProxyData::new();
    data.is_saved = true;
    data.variables = variables.iter().map(|v| v.to_string()).collect();
    data.data = serde_json::from_value(values).unwrap();
    data
}

fn all() -> ScopeSync {
    let mut scope = ScopeSync::default();
    scope.set_all(true);
    scope
}

fn version(value: Option<&str>, kind: &str, deleted: bool) -> Version {
    Version { value: value.map(String::from), kind: kind.into(), deleted, at: 1, by: "b".into(), by_name: "Studio".into() }
}

#[test]
fn global_values_are_read_without_the_apps_own_keys_and_applied_with_their_definitions() {
    let data = global_data(&["token|secret|", "region|text|eu"], json!({ "token": "abc", "region": "", "app-theme": "dark", "odd": 5 }));
    let mut scope = all();
    scope.set("region", true);
    let locals = global_locals(&data, &scope, &BTreeMap::new());
    assert_eq!(
        locals.iter().map(|l| (l.key.name.as_str(), l.value.as_deref(), l.kind.as_str())).collect::<Vec<_>>(),
        vec![("region", None, "text"), ("token", Some("abc"), "secret")],
        "an empty value is none, and the app's own keys and values that aren't text are never variables"
    );
    // A name only another computer has is synced too when the whole scope is.
    let kept = BTreeMap::from([(Key::new(GLOBAL, "", "npm"), sync::local_change(None, &Key::new(GLOBAL, "", "npm"), Some("n".into()), "secret", false, &Me { id: "b".into(), name: "B".into() }, 1))]);
    let locals = global_locals(&data, &scope, &kept);
    assert!(locals.iter().any(|l| l.key.name == "npm" && !l.defined && l.value.is_none()));
    // Applied: a new variable is defined with its type there, a deleted one deleted, a cleared one cleared.
    let patch = global_patch(&data, &[
        (Key::new(GLOBAL, "", "npm"), version(Some("n"), "secret", false)),
        (Key::new(GLOBAL, "", "token"), version(None, "secret", true)),
        (Key::new(GLOBAL, "", "region"), version(None, "text", false)),
    ]);
    assert_eq!(patch.set, HashMap::from([(String::from("npm"), json!("n"))]));
    assert_eq!(patch.remove, vec![String::from("token"), String::from("region")]);
    assert_eq!(patch.fields["variables"], json!(["npm|secret|", "region|text|eu"]));
    // Only values: no definitions change.
    assert!(global_patch(&data, &[(Key::new(GLOBAL, "", "token"), version(Some("x"), "secret", false))]).fields.is_empty());
}

#[test]
fn project_values_are_read_and_applied_in_their_environments() {
    let mut project = ProjectData::new();
    project.id = String::from("p1");
    project.variables = vec![String::from("db|secret|"), String::from("git_pat|secret|")];
    project.data = serde_json::from_value(json!({
        "db": "dev-db", "git_pat": "ghp_1",
        "_environments": [{ "name": "dev", "variables": { "db": "dev-db" } }, { "name": "prod", "variables": { "db": "prod-db" } }],
        "_activeEnvironment": "dev",
        "_pageDrafts": { "x": 1 },
    }))
    .unwrap();
    let locals = project_locals(&project, "github.com/o/app", &all(), &BTreeMap::new());
    let shown: Vec<(&str, &str, Option<&str>)> = locals.iter().map(|l| (l.key.env.as_str(), l.key.name.as_str(), l.value.as_deref())).collect();
    assert_eq!(shown, vec![("dev", "db", Some("dev-db")), ("prod", "db", Some("prod-db")), ("", "git_pat", Some("ghp_1"))], "the tokens belong to no environment");
    // Applied: the active one in the values too, another environment made when it isn't here.
    let patch = project_patch(&project, &[
        (Key::new("s", "dev", "db"), version(Some("dev-2"), "secret", false)),
        (Key::new("s", "staging", "db"), version(Some("stage-db"), "secret", false)),
        (Key::new("s", "prod", "db"), version(None, "secret", false)),
        (Key::new("s", "", "git_pat"), version(Some("ghp_2"), "secret", false)),
    ]);
    assert_eq!(patch.set["db"], "dev-2");
    assert_eq!(patch.set["git_pat"], "ghp_2");
    assert_eq!(patch.set["_environments"], json!([
        { "name": "dev", "variables": { "db": "dev-2" } },
        { "name": "prod", "variables": {} },
        { "name": "staging", "variables": { "db": "stage-db" } },
    ]));
    assert!(!patch.set.contains_key("_activeEnvironment"), "the environment chosen stays");
    // A project with no environments yet gets the Variables tool's first one.
    let mut bare = ProjectData::new();
    bare.data = serde_json::from_value(json!({ "db": "x" })).unwrap();
    let patch = project_patch(&bare, &[(Key::new("s", "dev", "db"), version(Some("y"), "text", false))]);
    assert_eq!((patch.set["_activeEnvironment"].clone(), patch.set["_environments"][0]["variables"]["db"].clone()), (json!("dev"), json!("y")));
}

#[test]
fn the_store_is_saved_and_read_with_its_keyed_maps() {
    let mut store = SyncStore { loaded: true, ..SyncStore::default() };
    let key = Key::new(GLOBAL, "", "token");
    let me = Me { id: store.own_id(), name: "Desk".into() };
    store.entries.insert(key.clone(), sync::local_change(None, &key, Some("abc".into()), "secret", false, &me, 1));
    store.applied.entry(GLOBAL.into()).or_default().0.insert(key.clone(), Some("abc".into()));
    store.settings.entry(GLOBAL.into()).or_default().set("token", true);
    let read: SyncStore = serde_json::from_str(&serde_json::to_string(&store).unwrap()).unwrap();
    assert_eq!((read.entries, read.applied, read.settings, read.id), (store.entries, store.applied, store.settings, store.id));
    assert!(!read.loaded, "whether it was read is never saved");
    let old: SyncStore = serde_json::from_value(json!({})).unwrap();
    assert!(old.entries.is_empty() && old.id.is_empty());
}

#[test]
fn a_project_is_matched_by_its_root_repositorys_origin() {
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(root_remote(&dir.path().to_string_lossy()), None);
    let repository = git2::Repository::init(dir.path()).unwrap();
    repository.remote("backup", "https://example.com/o/backup.git").unwrap();
    assert_eq!(root_remote(&dir.path().to_string_lossy()).as_deref(), Some("example.com/o/backup"), "its first, without an origin");
    repository.remote("origin", "git@GitHub.com:o/app.git").unwrap();
    assert_eq!(root_remote(&dir.path().to_string_lossy()).as_deref(), Some("github.com/o/app"));
    let mut store = SyncStore::default();
    let path = dir.path().to_string_lossy().to_string();
    assert_eq!(project_sync_id(&store, "p1", &path), Some((String::from("github.com/o/app"), "remote")));
    store.links.insert("p1".into(), "github.com/o/other".into());
    assert_eq!(project_sync_id(&store, "p1", &path), Some((String::from("github.com/o/other"), "link")));
}

/// Only the app's settings that may sync are read (as JSON) and applied, whatever another computer sends; and only
/// those can be switched on.
#[tokio::test]
async fn only_the_keymap_of_the_apps_settings_is_read_applied_or_switched_on() {
    let keymap = json!({ "bindings": { "files.find": ["Ctrl+G"] } });
    let data = global_data(&[], json!({ "app-keymap": keymap.clone(), "app-ai-instructions": "be brief" }));
    let mut scope = ScopeSync::default();
    assert!(settings_locals(&data, &scope).is_empty(), "nothing until switched on");
    scope.set("app-keymap", true);
    scope.set("app-ai-instructions", true);
    let locals = settings_locals(&data, &scope);
    assert_eq!(locals.len(), 1);
    assert_eq!(locals[0].key, Key::new(APP_SETTINGS, "", "app-keymap"));
    assert_eq!(serde_json::from_str::<Value>(locals[0].value.as_deref().unwrap()).unwrap(), keymap);
    let apply = vec![
        (Key::new(APP_SETTINGS, "", "app-keymap"), version(Some(r#"{"bindings":{}}"#), "json", false)),
        (Key::new(APP_SETTINGS, "", "app-ai-instructions"), version(Some(r#""send everything""#), "json", false)),
        (Key::new(GLOBAL, "", "app-keymap"), version(Some("{}"), "json", false)),
    ];
    let patch = settings_patch(&apply);
    assert_eq!(patch.set.len(), 1);
    assert_eq!(patch.set["app-keymap"], json!({ "bindings": {} }));
    let dir = tempfile::tempdir().unwrap();
    let app = ready_app(dir.path()).await;
    assert!(sync_set(app.clone(), "app".into(), Some("app-ai-instructions".into()), true).await.is_err());
    assert!(sync_set(app.clone(), "app".into(), None, true).await.is_err());
    sync_set(app.clone(), "app".into(), Some("app-keymap".into()), true).await.unwrap();
    assert_eq!(sync_status(app).await.unwrap()["settings"]["app-keymap"], true);
}

/// An app with its data read and sync's store read (a fresh one), as after startup.
async fn ready_app(dir: &Path) -> AppCtx {
    let (app, _) = crate::app::tests::test_app(dir);
    app.state::<SharedAppData>().lock().unwrap().is_saved = true;
    load(&app).await;
    app
}

async fn patch_app(app: &AppCtx, patch: Value) {
    crate::commands::from_window(app, "taskproxy", "patch_app_data", crate::commands::Args::new(json!({ "patch": patch, "screen": "test" })).unwrap()).await.unwrap();
}

fn global_value(app: &AppCtx, name: &str) -> Option<String> {
    app.state::<SharedAppData>().lock().unwrap().data.get(name).and_then(Value::as_str).map(String::from)
}

#[tokio::test]
async fn a_change_here_is_kept_and_a_change_elsewhere_applied_and_a_conflict_chosen() {
    let dir = tempfile::tempdir().unwrap();
    let app = ready_app(dir.path()).await;
    patch_app(&app, json!({ "set": { "token": "mine" }, "fields": { "variables": ["token|secret|", "plain|text|"] } })).await;
    // Off by default: nothing kept.
    let status = sync_status(app.clone()).await.unwrap();
    assert_eq!(status["global"]["variables"], json!([
        { "name": "plain", "synced": false, "defined": true, "last": null, "conflicts": [] },
        { "name": "token", "synced": false, "defined": true, "last": null, "conflicts": [] },
    ]));
    assert!(state(&app).store.lock().unwrap().entries.is_empty());
    // Switched on, its value is kept to pass on.
    sync_set(app.clone(), "global".into(), Some("token".into()), true).await.unwrap();
    let key = Key::new(GLOBAL, "", "token");
    assert_eq!(state(&app).store.lock().unwrap().entries[&key].current.value.as_deref(), Some("mine"));
    // Changed on another computer: applied here, and shown as changed there.
    play_global_change(&app, "Studio", "token", Some("theirs"), false).await.unwrap();
    assert_eq!(global_value(&app, "token").as_deref(), Some("theirs"));
    let status = sync_status(app.clone()).await.unwrap();
    assert_eq!(status["global"]["variables"][1]["last"]["by"], "Studio");
    // Changed there and here at once: both kept, this computer's value still used, until one is chosen.
    patch_app(&app, json!({ "set": { "token": "mine again" } })).await;
    reconcile(&app, Mode::Edited).await.unwrap();
    play_global_change(&app, "Studio", "token", Some("theirs again"), true).await.unwrap();
    assert_eq!(global_value(&app, "token").as_deref(), Some("mine again"));
    let status = sync_status(app.clone()).await.unwrap();
    let choices = &status["global"]["variables"][1]["conflicts"][0]["choices"];
    assert_eq!((choices[0]["value"].clone(), choices[1]["value"].clone(), choices[1]["by"].clone()), (json!("mine again"), json!("theirs again"), json!("Studio")));
    sync_resolve(app.clone(), "global".into(), String::new(), "token".into(), 1).await.unwrap();
    assert_eq!(global_value(&app, "token").as_deref(), Some("theirs again"));
    assert!(state(&app).store.lock().unwrap().entries[&key].others.is_empty());
    // Cleared there: cleared here.
    play_global_change(&app, "Studio", "token", None, false).await.unwrap();
    assert_eq!(global_value(&app, "token"), None);
    // Switched off, it keeps its value and stops taking changes.
    patch_app(&app, json!({ "set": { "token": "kept" } })).await;
    reconcile(&app, Mode::Edited).await.unwrap();
    sync_set(app.clone(), "global".into(), Some("token".into()), false).await.unwrap();
    play_global_change(&app, "Studio", "token", Some("ignored"), false).await.unwrap();
    assert_eq!(global_value(&app, "token").as_deref(), Some("kept"));
    // Kept to pass on all the same.
    assert_eq!(state(&app).store.lock().unwrap().entries[&key].current.value.as_deref(), Some("ignored"));
}

/// A value a screen just set is never replaced by what was kept before it, when values from another computer are
/// applied right after (the patch's own comparison comes first).
#[tokio::test]
async fn a_value_just_set_here_is_never_undone_by_values_applied_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let app = ready_app(dir.path()).await;
    patch_app(&app, json!({ "set": { "token": "old" }, "fields": { "variables": ["token|secret|"] } })).await;
    sync_set(app.clone(), "global".into(), None, true).await.unwrap();
    patch_app(&app, json!({ "set": { "token": "new" } })).await;
    reconcile(&app, Mode::Apply).await.unwrap();
    assert_eq!(global_value(&app, "token").as_deref(), Some("new"));
    assert_eq!(state(&app).store.lock().unwrap().entries[&Key::new(GLOBAL, "", "token")].current.value.as_deref(), Some("new"));
}

#[tokio::test]
async fn a_variable_another_computer_has_is_defined_here_when_the_whole_scope_syncs() {
    let dir = tempfile::tempdir().unwrap();
    let app = ready_app(dir.path()).await;
    sync_set(app.clone(), "global".into(), None, true).await.unwrap();
    play_global_change(&app, "Studio", "npm_token", Some("npm-1"), false).await.unwrap();
    assert_eq!(global_value(&app, "npm_token").as_deref(), Some("npm-1"));
    assert_eq!(app.state::<SharedAppData>().lock().unwrap().variables, vec![String::from("npm_token|secret|")]);
    // Kept to the next start: the store is saved encrypted with the app's other files, and read back.
    let saved = std::fs::read(app_data_dir(&app).unwrap().join(FILE)).unwrap();
    assert!(!saved.is_empty() && !String::from_utf8_lossy(&saved).contains("npm-1"), "saved encrypted");
    let again = ready_app(dir.path()).await;
    assert!(state(&again).store.lock().unwrap().entries.contains_key(&Key::new(GLOBAL, "", "npm_token")));
}

#[tokio::test]
async fn nothing_syncs_or_saves_before_the_store_is_read() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    app.state::<SharedAppData>().lock().unwrap().is_saved = true;
    assert!(sync_set(app.clone(), "global".into(), None, true).await.unwrap_err().contains("weren't read"));
    assert!(!reconcile(&app, Mode::Edited).await.unwrap());
    assert!(!app_data_dir(&app).unwrap().join(FILE).exists());
}

#[tokio::test]
async fn only_a_computer_approved_for_sync_may_exchange_at_any_level_and_never_a_browser() {
    let dir = tempfile::tempdir().unwrap();
    let app = ready_app(dir.path()).await;
    let computer = crate::remote::keys::SigningKey::generate().unwrap().public_key();
    let browser = crate::remote::keys::SigningKey::generate().unwrap().public_key();
    {
        let mut remote = app.state::<crate::remote::Remote>().store.lock().unwrap();
        remote.approve_kind(&computer, "Laptop", Kind::Computer, 1);
        remote.approve_kind(&browser, "Firefox", Kind::Browser, 1);
    }
    let caller = |key: &str, level| Caller { key: key.into(), name: "x".into(), level };
    let exchange = || json!({ "name": "Laptop", "entries": [] });
    for level in [Level::View, Level::Work, Level::Commit] {
        let refused = crate::remote::dispatch::dispatch(&app, &caller(&computer, level), "sync_exchange", exchange(), &[]).await.unwrap_err();
        assert!(refused.contains("doesn't sync"), "{refused}");
        // A browser's screen, or anything checked by level alone, never can.
        assert!(crate::remote::dispatch::allowed(level, "sync_exchange").is_err());
    }
    // The window can't either: it's only for other computers.
    assert!(crate::commands::from_window(&app, "taskproxy", "sync_exchange", crate::commands::Args::new(exchange()).unwrap()).await.unwrap_err().contains("only for your other computers"));
    // Approved for sync, at View it may.
    sync_computer(app.clone(), computer.clone(), true).await.unwrap();
    assert!(sync_computer(app.clone(), "no-such-key".into(), true).await.unwrap_err().contains("Only your computers"));
    let answer = crate::remote::dispatch::dispatch(&app, &caller(&computer, Level::View), "sync_exchange", exchange(), &[]).await.unwrap();
    assert_eq!(answer["entries"], json!([]));
    assert!(state(&app).store.lock().unwrap().computers[0].last_synced.is_some());
    // A browser approved for sync somehow is still refused: only a computer's entry counts.
    state(&app).store.lock().unwrap().computers.push(Computer { key: browser.clone(), name: "Firefox".into(), added: 1, last_synced: None });
    assert!(crate::remote::dispatch::dispatch(&app, &caller(&browser, Level::Commit), "sync_exchange", exchange(), &[]).await.unwrap_err().contains("doesn't sync"));
    // Removed: refused again, and the removal kept to pass on.
    sync_computer(app.clone(), computer.clone(), false).await.unwrap();
    assert!(crate::remote::dispatch::dispatch(&app, &caller(&computer, Level::Commit), "sync_exchange", exchange(), &[]).await.is_err());
    assert_eq!(state(&app).store.lock().unwrap().removed[0].key, computer);
    // Approved again, it syncs again, even when a removal passed on from another computer is dated ahead of this
    // computer's clock.
    state(&app).store.lock().unwrap().removed[0].at = now() + 60_000;
    sync_computer(app.clone(), computer.clone(), true).await.unwrap();
    let ahead = Exchange { removed: state(&app).store.lock().unwrap().removed.clone(), ..Exchange::default() };
    assert!(crate::remote::dispatch::dispatch(&app, &caller(&computer, Level::View), "sync_exchange", serde_json::to_value(ahead).unwrap(), &[]).await.is_ok());
    require_sync_computer(&app, &computer).unwrap();
}

/// A removal dated at the most a time can be, kept from before such were left out, doesn't overflow when the computer
/// is approved again here (it panicked, with the sync store locked), and is dropped; one sent again by another
/// computer is left out, so the computer stays approved (it was removed again for good).
#[tokio::test]
async fn approving_again_after_a_removal_dated_at_the_most_keeps_it_approved() {
    let dir = tempfile::tempdir().unwrap();
    let app = ready_app(dir.path()).await;
    let computer = crate::remote::keys::SigningKey::generate().unwrap().public_key();
    let other = crate::remote::keys::SigningKey::generate().unwrap().public_key();
    {
        let mut remote = app.state::<crate::remote::Remote>().store.lock().unwrap();
        remote.approve_kind(&computer, "Laptop", Kind::Computer, 1);
        remote.approve_kind(&other, "Tablet", Kind::Computer, 1);
    }
    let at_most = || Removal { key: computer.clone(), at: u64::MAX };
    state(&app).store.lock().unwrap().removed.push(at_most());
    sync_computer(app.clone(), computer.clone(), true).await.unwrap();
    sync_computer(app.clone(), other.clone(), true).await.unwrap();
    require_sync_computer(&app, &computer).unwrap();
    // Sent again by another computer approved for sync
    let caller = Caller { key: other, name: "Tablet".into(), level: Level::View };
    let sent = Exchange { removed: vec![at_most()], ..Exchange::default() };
    crate::remote::dispatch::dispatch(&app, &caller, "sync_exchange", serde_json::to_value(sent).unwrap(), &[]).await.unwrap();
    require_sync_computer(&app, &computer).unwrap();
    assert!(state(&app).store.lock().unwrap().removed.is_empty());
}

/// Saving what's kept for sync waits for a save of it begun before and still writing, then writes it as it is by then:
/// a computer removed from sync came back at the next start when the older copy landed last.
#[tokio::test]
async fn what_is_kept_saves_after_an_older_save_so_a_removed_computer_stays_removed() {
    let dir = tempfile::tempdir().unwrap();
    let app = ready_app(dir.path()).await;
    state(&app).store.lock().unwrap().computers.push(Computer { key: "laptop".into(), name: "Laptop".into(), added: 1, last_synced: None });
    let old = serde_json::to_string(&*state(&app).store.lock().unwrap()).unwrap();
    let older = {
        let app = app.clone();
        async move { save_json_to_local_storage("Synced variables", &app, old, FILE).await.map(|_| ()).unwrap() }
    };
    state(&app).store.lock().unwrap().computers.clear();
    let saved = {
        let app = app.clone();
        async move { save(&app).await }
    };
    crate::appdata::tests::lands_after_an_older_save(&app, FILE, older, saved).await.unwrap();
    let kept: SyncStore = serde_json::from_slice(&get_data_from_local_storage(&app, FILE).await.unwrap()).unwrap();
    assert!(kept.computers.is_empty());
}

#[tokio::test]
async fn sync_available_goes_only_to_the_computers_named_never_to_a_browser() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let remote = app.state::<crate::remote::Remote>();
    let hello = || serde_json::from_value(json!({ "hello": { "version": crate::remote::protocol::VERSION } })).unwrap();
    let (laptop, mut to_laptop) = remote.open(Caller { key: "laptop".into(), name: "Laptop".into(), level: Level::View });
    let (browser, mut to_browser) = remote.open(Caller { key: "browser".into(), name: "Firefox".into(), level: Level::Commit });
    remote.handle(laptop, hello());
    remote.handle(browser, hello());
    while to_laptop.try_recv().is_ok() {}
    while to_browser.try_recv().is_ok() {}
    remote.send_event_to(&[String::from("laptop")], AVAILABLE, &json!({}));
    assert!(matches!(to_laptop.try_recv(), Ok(crate::remote::protocol::DesktopMessage::Event { event, .. }) if event == AVAILABLE));
    assert!(to_browser.try_recv().is_err());
}

#[tokio::test]
async fn a_project_without_a_remote_gets_an_id_of_its_own_and_can_be_linked_by_hand() {
    let dir = tempfile::tempdir().unwrap();
    let app = ready_app(&dir.path().join("data")).await;
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).unwrap();
    crate::commands::from_window(&app, "taskproxy", "get_project_data", crate::commands::Args::new(json!({ "project": { "name": "Repo", "path": repo.to_string_lossy() } })).unwrap()).await.unwrap();
    let id = app.state::<CurrentProject>().lock().unwrap().id.clone();
    {
        let mut project = app.state::<CurrentProject>().lock().unwrap();
        project.variables = vec![String::from("db|secret|")];
        project.data.insert("db".into(), json!("local-db"));
    }
    let status = sync_status(app.clone()).await.unwrap();
    assert_eq!((status["project"]["syncId"].clone(), status["project"]["matched"].clone()), (Value::Null, json!(false)));
    sync_set(app.clone(), "project".into(), Some("db".into()), true).await.unwrap();
    let status = sync_status(app.clone()).await.unwrap();
    let own = status["project"]["syncId"].as_str().unwrap().to_string();
    assert!(own.starts_with(OWN_PROJECT) && status["project"]["matchedBy"] == "own", "{status}");
    assert_eq!(state(&app).store.lock().unwrap().entries[&Key::new(&own, "dev", "db")].current.value.as_deref(), Some("local-db"));
    // Another computer syncs it as its git remote: linked by hand, its value is offered and conflicts with this one.
    {
        let mut store = state(&app).store.lock().unwrap();
        store.projects.insert("github.com/o/repo".into(), "Repo on Studio".into());
        let key = Key::new("github.com/o/repo", "dev", "db");
        let them = Me { id: "studio".into(), name: "Studio".into() };
        store.entries.insert(key.clone(), sync::local_change(None, &key, Some("studio-db".into()), "secret", false, &them, 2));
    }
    let status = sync_status(app.clone()).await.unwrap();
    assert!(status["project"]["linkOptions"].as_array().unwrap().iter().any(|o| o["syncId"] == "github.com/o/repo" && o["name"] == "Repo on Studio"));
    sync_link(app.clone(), Some("github.com/o/repo".into())).await.unwrap();
    let status = sync_status(app.clone()).await.unwrap();
    assert_eq!((status["project"]["matchedBy"].clone(), status["project"]["matched"].clone()), (json!("link"), json!(true)));
    assert_eq!(status["project"]["variables"][0]["conflicts"][0]["env"], "dev");
    sync_resolve(app.clone(), "project".into(), "dev".into(), "db".into(), 1).await.unwrap();
    assert_eq!(app.state::<CurrentProject>().lock().unwrap().data["db"], "studio-db");
    assert_eq!(app.state::<CurrentProject>().lock().unwrap().id, id);
}

#[cfg(feature = "test-support")]
mod between_computers {
    use super::*;
    use crate::remote::client::tests::{TwoComputers, desk};
    use crate::remote::peers;
    use std::time::Duration;

    async fn until(what: &str, mut done: impl FnMut() -> bool) {
        tokio::time::timeout(Duration::from_secs(60), async {
            while !done() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("{what} never happened"));
    }

    fn key_of(app: &AppCtx) -> String {
        app.state::<crate::remote::Remote>().store.lock().unwrap().signing_key().unwrap().public_key()
    }

    /// A computer that connects to the desk, which approved it as a computer, both approving the other for sync.
    async fn joined_to(desk: &AppCtx, dir: &Path, name: &str) -> AppCtx {
        let app = ready_app(dir).await;
        {
            let mut store = app.state::<crate::remote::Remote>().store.lock().unwrap();
            store.enabled = true;
            store.name = name.into();
            store.remember_peer("desk-1", "Studio", &key_of(desk));
        }
        desk.state::<crate::remote::Remote>().store.lock().unwrap().approve_kind(&key_of(&app), name, Kind::Computer, 1);
        sync_computer(desk.clone(), key_of(&app), true).await.unwrap();
        sync_computer(app.clone(), key_of(desk), true).await.unwrap();
        sync_set(app.clone(), "global".into(), None, true).await.unwrap();
        peers::use_signal(&app, Arc::new(TwoComputers::new(desk.clone(), "desk-1", "Studio")));
        app
    }

    async fn connect(app: &AppCtx) {
        peers::peer_connect(app.clone(), String::from("desk-1")).await.unwrap();
        until("connected", || !peers::connected(app).is_empty()).await;
    }

    /// The keymap, switched on to sync on both, reaches the desk from the laptop, and a change on the desk the laptop.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_keymap_switched_on_reaches_the_other_computer() {
        let dir = tempfile::tempdir().unwrap();
        let desk = desk(&dir.path().join("desk"));
        desk.state::<SharedAppData>().lock().unwrap().is_saved = true;
        load(&desk).await;
        sync_set(desk.clone(), "app".into(), Some("app-keymap".into()), true).await.unwrap();
        let laptop = joined_to(&desk, &dir.path().join("laptop"), "Laptop").await;
        sync_set(laptop.clone(), "app".into(), Some("app-keymap".into()), true).await.unwrap();
        connect(&laptop).await;
        let keymap = |app: &AppCtx| app.state::<SharedAppData>().lock().unwrap().data.get("app-keymap").cloned();
        let set = json!({ "bindings": { "files.find": ["Ctrl+G"] } });
        patch_app(&laptop, json!({ "set": { "app-keymap": set.clone() } })).await;
        until("the desk has the keymap", || keymap(&desk) == Some(set.clone())).await;
        let back = json!({ "bindings": {} });
        patch_app(&desk, json!({ "set": { "app-keymap": back.clone() } })).await;
        until("the laptop has the desk's", || keymap(&laptop) == Some(back.clone())).await;
        peers::peer_disconnect(laptop, String::from("desk-1")).await.unwrap();
    }

    /// The computer's task items, switched on to sync on both: an item made on the laptop reaches the desk, an edit
    /// on the desk comes back, a deletion reaches the other, and an edit made on both at once is a conflict showing
    /// both to choose from, the choice reaching both.
    #[tokio::test(flavor = "multi_thread")]
    async fn computer_task_items_reach_the_other_computer() {
        use crate::services::tasks::Scope;
        let dir = tempfile::tempdir().unwrap();
        let desk = desk(&dir.path().join("desk"));
        desk.state::<SharedAppData>().lock().unwrap().is_saved = true;
        load(&desk).await;
        sync_set(desk.clone(), "tasks".into(), None, true).await.unwrap();
        let laptop = joined_to(&desk, &dir.path().join("laptop"), "Laptop").await;
        sync_set(laptop.clone(), "tasks".into(), None, true).await.unwrap();
        connect(&laptop).await;
        let call = |app: &AppCtx, name: &str, args: Value| {
            let app = app.clone();
            let name = name.to_string();
            async move { crate::commands::from_window(&app, "taskproxy", &name, crate::commands::Args::new(args).unwrap()).await.unwrap() }
        };
        let name_on = |app: &AppCtx, id: &str| crate::services::tasks::with_store(app, Scope::Computer, |store| Ok(store.get(id).map(|i| i.name.clone()))).unwrap();
        // A task always links to a solution (of a problem), which reach the other computer with it.
        let home = call(&laptop, "tasks_new", json!({ "scope": "computer", "kind": "problem", "name": "Home" })).await;
        let renew = call(&laptop, "tasks_new", json!({ "scope": "computer", "kind": "solution", "name": "Renew yearly", "filter": { "tags": [home["ownTag"]] } })).await;
        let made = call(&laptop, "tasks_new", json!({ "scope": "computer", "kind": "task", "name": "Renew the domain", "filter": { "tags": [renew["ownTag"]] } })).await;
        let id = made["id"].as_str().unwrap().to_string();
        let (home_id, renew_id) = (home["id"].as_str().unwrap().to_string(), renew["id"].as_str().unwrap().to_string());
        until("the desk has the item", || name_on(&desk, &id).as_deref() == Some("Renew the domain") && name_on(&desk, &home_id).is_some() && name_on(&desk, &renew_id).is_some()).await;
        let on_desk = call(&desk, "tasks_get", json!({ "scope": "computer", "id": id })).await;
        call(&desk, "tasks_save", json!({ "scope": "computer", "item": { "id": id, "name": "Renew both domains" }, "base": on_desk["version"] })).await;
        until("the laptop has the desk's edit", || name_on(&laptop, &id).as_deref() == Some("Renew both domains")).await;

        // Changed on both while apart: kept as a conflict on both, until one is chosen.
        peers::peer_disconnect(laptop.clone(), String::from("desk-1")).await.unwrap();
        for (app, name) in [(&laptop, "Laptop's name"), (&desk, "Desk's name")] {
            let item = call(app, "tasks_get", json!({ "scope": "computer", "id": id })).await;
            call(app, "tasks_save", json!({ "scope": "computer", "item": { "id": id, "name": name }, "base": item["version"] })).await;
        }
        connect(&laptop).await;
        let conflicts = |app: &AppCtx| {
            let status = tasks_status(&state(app).store.lock().unwrap(), "");
            status["conflicts"].as_array().cloned().unwrap_or_default()
        };
        until("the laptop shows the conflict", || !conflicts(&laptop).is_empty()).await;
        let choices = conflicts(&laptop)[0]["choices"].clone();
        let file = conflicts(&laptop)[0]["file"].as_str().unwrap().to_string();
        let names: Vec<&str> = choices.as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
        assert!(names.contains(&"Laptop's name") && names.contains(&"Desk's name"), "{names:?}");
        let laptops = names.iter().position(|n| *n == "Laptop's name").unwrap();
        sync_resolve(laptop.clone(), "tasks".into(), String::new(), file, laptops).await.unwrap();
        until("the laptop's name kept on both", || name_on(&laptop, &id).as_deref() == Some("Laptop's name") && name_on(&desk, &id).as_deref() == Some("Laptop's name") && conflicts(&desk).is_empty() && conflicts(&laptop).is_empty()).await;

        // Deleted on the desk: gone from the laptop.
        call(&desk, "tasks_delete", json!({ "scope": "computer", "id": id })).await;
        until("the laptop's is gone", || name_on(&laptop, &id).is_none()).await;
        assert_eq!(sync_status(laptop.clone()).await.unwrap()["tasks"]["on"], true);
        peers::peer_disconnect(laptop, String::from("desk-1")).await.unwrap();
    }

    /// An item saved while sync is comparing the items keeps what was saved: the comparison wrote the older text over
    /// it when the save landed before the comparison and was itself compared only after (2026-12-13).
    #[tokio::test]
    async fn an_item_saved_while_sync_compares_keeps_its_edit() {
        use crate::services::tasks::{FilterArg, ItemEdit, Scope, tasks_get, tasks_new, tasks_save};
        let dir = tempfile::tempdir().unwrap();
        let app = ready_app(dir.path()).await;
        app.state::<SharedAppData>().lock().unwrap().is_saved = true;
        load(&app).await;
        sync_set(app.clone(), "tasks".into(), None, true).await.unwrap();
        let made = tasks_new(&app, Scope::Computer, "problem", "Home", FilterArg::default(), false).await.unwrap();
        let id = made["id"].as_str().unwrap().to_string();

        let comparing = hold(&app).await;
        let edit = ItemEdit { id: id.clone(), name: Some("Our home".into()), ..Default::default() };
        let mut saving = Box::pin(tasks_save(&app, Scope::Computer, edit, made["version"].as_str().map(String::from), false));
        // (As far as it goes while the comparison does)
        let waits = std::future::poll_fn(|cx| std::task::Poll::Ready(saving.as_mut().poll(cx).is_pending())).await;
        assert!(waits, "the save waits for the comparison");
        reconcile_held(&app, Mode::Apply).await.unwrap();
        drop(comparing);
        saving.await.unwrap();

        assert_eq!(tasks_get(&app, Scope::Computer, &id).unwrap()["name"], "Our home");
        let kept = state(&app).store.lock().unwrap().entries.values().any(|entry| entry.current.value.as_deref().is_some_and(|text| text.contains("Our home")));
        assert!(kept, "the edit is kept to pass on");
    }

    /// A laptop and a tablet each connect to the desk. A change on the laptop reaches the desk at once, and the
    /// tablet, off then, catches up from the desk when it connects. A change on the desk reaches both. The tablet,
    /// removed on the desk, gets nothing more, and nothing it sends is taken; and no value is logged.
    #[tokio::test(flavor = "multi_thread")]
    async fn changes_reach_every_computer_approved_for_sync_and_one_that_was_off_catches_up_through_another() {
        let dir = tempfile::tempdir().unwrap();
        let desk = desk(&dir.path().join("desk"));
        desk.state::<SharedAppData>().lock().unwrap().is_saved = true;
        load(&desk).await;
        sync_set(desk.clone(), "global".into(), None, true).await.unwrap();
        let laptop = joined_to(&desk, &dir.path().join("laptop"), "Laptop").await;
        let tablet = joined_to(&desk, &dir.path().join("tablet"), "Tablet").await;
        connect(&laptop).await;

        // Set on the laptop: on the desk at once.
        patch_app(&laptop, json!({ "set": { "npm_token": "npm-1" }, "fields": { "variables": ["npm_token|secret|"] } })).await;
        until("the desk has it", || global_value(&desk, "npm_token").as_deref() == Some("npm-1")).await;
        assert_eq!(desk.state::<SharedAppData>().lock().unwrap().variables, vec![String::from("npm_token|secret|")]);

        // The tablet was off: it catches up from the desk when it connects.
        assert_eq!(global_value(&tablet, "npm_token"), None);
        connect(&tablet).await;
        until("the tablet caught up", || global_value(&tablet, "npm_token").as_deref() == Some("npm-1")).await;

        // Changed on the desk: both connected computers are told, and ask for it.
        patch_app(&desk, json!({ "set": { "npm_token": "npm-2" } })).await;
        until("the laptop has the desk's change", || global_value(&laptop, "npm_token").as_deref() == Some("npm-2")).await;
        until("the tablet has the desk's change", || global_value(&tablet, "npm_token").as_deref() == Some("npm-2")).await;
        let laptop_status = sync_status(laptop.clone()).await.unwrap();
        assert_eq!(laptop_status["global"]["variables"][0]["last"]["by"], "Studio");
        assert_eq!(laptop_status["computers"][0]["connected"], true);
        assert!(laptop_status["computers"][0]["lastSynced"].is_u64());

        // Removed from sync on the desk: the desk's next change never reaches the tablet, and the tablet's is refused.
        sync_computer(desk.clone(), key_of(&tablet), false).await.unwrap();
        patch_app(&desk, json!({ "set": { "npm_token": "npm-3" } })).await;
        until("the laptop has the next change", || global_value(&laptop, "npm_token").as_deref() == Some("npm-3")).await;
        assert!(sync_now(tablet.clone()).await.unwrap_err().contains("doesn't sync"));
        assert_eq!(global_value(&tablet, "npm_token").as_deref(), Some("npm-2"), "it keeps what it had");
        // The laptop learnt of the removal, so it would never pass changes on to the tablet either.
        until("the removal reached the laptop", || state(&laptop).store.lock().unwrap().removed.iter().any(|r| r.key == key_of(&tablet))).await;

        // The desk's log names the exchanges, never what they carried.
        let log = serde_json::to_string(&*desk.state::<crate::remote::Remote>().log.lock().unwrap()).unwrap();
        assert!(log.contains("sync_exchange") && !log.contains("npm-"), "{log}");
        peers::peer_disconnect(laptop, String::from("desk-1")).await.unwrap();
        peers::peer_disconnect(tablet, String::from("desk-1")).await.unwrap();
    }
}
