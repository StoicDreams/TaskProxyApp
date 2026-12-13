//! "Run on" (Computer to Computer): where a page's script, a favorite or a saved script runs, this computer or another
//! of the account's computers connected in Remote Connections that has the open project too, matched by a shared git
//! remote (`peer_matches`). On another computer it runs as a browser's would there: only a block saved on a page of
//! the project open there, a favorite read from its own copy of the project, or one of the project's own `.ps1`
//! files, at the level that computer gave this one. Its output shows in Terminals as "<computer>: <terminal>"
//! (`terminals::Terminals::follow_remote`).

use fabric_ui::Ui;
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

/// Another computer with the open project too.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub peer: String,
    pub name: String,
    pub project_name: String,
    pub project_path: String,
    /// Whether that project is the one open there, as page scripts need.
    pub open: bool,
}

impl Match {
    pub fn from_value(value: &Value) -> Option<Match> {
        Some(Match {
            peer: value["peer"].as_str()?.to_string(),
            name: value["name"].as_str().unwrap_or_default().to_string(),
            project_name: value["project"]["name"].as_str().unwrap_or_default().to_string(),
            project_path: value["project"]["path"].as_str()?.to_string(),
            open: value["project"]["open"].as_bool().unwrap_or(false),
        })
    }
}

/// A run started on another computer, for Terminals to follow.
#[derive(Clone, Debug, PartialEq)]
pub struct RemoteRun {
    pub peer: String,
    pub name: String,
    pub project_id: String,
    pub terminal_id: String,
}

/// Sends `cmd` on to the computer `peer`.
pub async fn ask(app: &AppCtx, peer: &str, cmd: &str, args: Value) -> Result<Value, String> {
    let args = Args::new(json!({ "peer": peer, "cmd": cmd, "args": args }))?;
    taskproxy::commands::from_window(app, crate::host::WINDOW, "peer_request", args).await
}

/// The run another computer started, from its `RunInfo`.
fn started(target: &Match, run: &Value) -> RemoteRun {
    RemoteRun {
        peer: target.peer.clone(),
        name: target.name.clone(),
        project_id: run["projectId"].as_str().unwrap_or_default().to_string(),
        terminal_id: run["id"].as_str().unwrap_or_default().to_string(),
    }
}

/// Runs a page's script block on `target`, which must have the project open there.
pub async fn run_page_script(app: &AppCtx, target: &Match, terminal_id: &str, script: &str, language: taskproxy::shell_view::ScriptLanguage, page_values: Value, confirmed: bool) -> Result<RemoteRun, String> {
    if !target.open {
        return Err(format!("Open {} on {} first: a page's scripts run in the project open there.", target.project_name, target.name));
    }
    let run = ask(app, &target.peer, "run_page_script", json!({ "terminalId": terminal_id, "script": script, "language": language.arg(), "pageValues": page_values, "confirmed": confirmed })).await?;
    Ok(started(target, &run))
}

/// Runs one of the project's script files (`path`, from the project's folder) on `target`.
pub async fn run_script(app: &AppCtx, target: &Match, path: &str, args: Vec<String>, confirmed: bool) -> Result<RemoteRun, String> {
    let run = ask(app, &target.peer, "run_script", json!({ "terminalId": path, "project": target.project_path, "args": args, "queue": false, "confirmed": confirmed })).await?;
    Ok(started(target, &run))
}

/// Runs a favorite (`run_favorite`'s `favorite`) on `target`, from its own copy of the project.
pub async fn run_favorite(app: &AppCtx, target: &Match, favorite: &Value, confirmed: bool) -> Result<RemoteRun, String> {
    let mut favorite = favorite.clone();
    favorite["project"] = json!(target.project_path);
    let run = ask(app, &target.peer, "run_favorite", json!({ "favorite": favorite, "confirmed": confirmed })).await?;
    Ok(started(target, &run))
}

/// The protected environment another computer refused a run in, as it's asked about here: its name there, and the
/// computer's (`staging on Studio`). That computer asks nobody, so the run is asked about here and sent again with
/// `confirmed` (2026-12-10: a run there in a protected environment was refused, and could never be confirmed).
pub fn refused_there(err: &str, target: &Match) -> Option<String> {
    crate::protect::refused_env(err).map(|env| format!("{env} on {}", target.name))
}

/// The computers found with the open project too: the number of the ask that found them, the project they were found
/// for, and the list.
type Found = (u64, Option<String>, Vec<Match>);

/// Takes in the computers found by ask number `ask`, unless a newer ask's are already in: asks land in any order
/// (2026-12-09: two asks on computers connecting and disconnecting landed either way round, and the older list brought
/// back a computer that had disconnected).
fn land(matches: &Mutex<Option<Found>>, ask: u64, open: Option<String>, list: Vec<Match>) {
    if let Ok(mut m) = matches.lock()
        && m.as_ref().is_none_or(|(taken, ..)| *taken < ask)
    {
        *m = Some((ask, open, list));
    }
}

/// The choice of where to run, kept up to date as computers connect and projects open.
pub struct RunOn {
    app: AppCtx,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// The computers found, and the project they were asked for (an answer for one open before can come last).
    matches: Arc<Mutex<Option<Found>>>,
    /// Asked again on the next frame.
    stale: Arc<std::sync::atomic::AtomicBool>,
    /// The project the matches are for.
    asked_for: Option<String>,
    /// The number of the last ask for matches.
    asks: u64,
    /// The computer chosen: 0 for this one, else one of the matches.
    pub chosen: usize,
    /// The computer chosen, by its id: the list can change under `chosen` (one disconnects), and a run must never go to
    /// another than the one chosen.
    picked: Option<String>,
    /// What hears computers connect, let go with it (each page shown in a pane has a choice of its own).
    listener: u64,
}

impl Drop for RunOn {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

impl RunOn {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> RunOn {
        let stale = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let listener = {
            let (stale, wake) = (stale.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, _| {
                if event == "peer-changed" {
                    stale.store(true, std::sync::atomic::Ordering::SeqCst);
                    wake();
                }
            })
        };
        RunOn { app, wake, matches: Arc::default(), stale, asked_for: None, asks: 0, chosen: 0, picked: None, listener }
    }

    /// Asks for the matches again when computers connected or the open project changed.
    fn refresh(&mut self) {
        let open = taskproxy::shell_view::open_project_path(&self.app);
        let stale = self.stale.swap(false, std::sync::atomic::Ordering::SeqCst);
        if !stale && open == self.asked_for {
            return;
        }
        self.asked_for = open.clone();
        self.asks += 1;
        let (app, matches, wake, ask) = (self.app.clone(), self.matches.clone(), self.wake.clone(), self.asks);
        taskproxy::app::spawn(async move {
            let found = taskproxy::commands::from_window(&app, crate::host::WINDOW, "peer_matches", Args::default()).await;
            let list: Vec<Match> = found.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().filter_map(Match::from_value).collect();
            // (Not over the answer for a project opened since)
            if taskproxy::shell_view::open_project_path(&app) == open {
                land(&matches, ask, open, list);
            }
            wake();
        });
    }

    /// The computers with the open project too: none while those found were for another.
    pub fn matches(&self) -> Vec<Match> {
        self.matches.lock().ok().and_then(|m| m.as_ref().filter(|(_, asked, _)| *asked == self.asked_for).map(|(_, _, list)| list.clone())).unwrap_or_default()
    }

    /// Where to run: None for this computer.
    pub fn target(&self) -> Option<Match> {
        let matches = self.matches();
        match &self.picked {
            Some(peer) => matches.into_iter().find(|m| m.peer == *peer),
            None => self.chosen.checked_sub(1).and_then(|at| matches.get(at).cloned()),
        }
    }

    /// The choice, labelled `label`, shown only while another computer has the open project too.
    pub fn ui(&mut self, ui: &mut Ui, label: &str) {
        self.refresh();
        let matches = self.matches();
        if matches.is_empty() {
            self.chosen = 0;
            self.picked = None;
            return;
        }
        // (The computer chosen kept by its id; one gone from the list is this computer again, never the next one)
        match &self.picked {
            Some(peer) => self.chosen = matches.iter().position(|m| m.peer == *peer).map_or(0, |at| at + 1),
            None => self.chosen = self.chosen.min(matches.len()),
        }
        let options: Vec<String> = std::iter::once(String::from("This computer")).chain(matches.iter().map(|m| m.name.clone())).collect();
        let labels: Vec<&str> = options.iter().map(String::as_str).collect();
        ui.horizontal(|ui| crate::widgets::select(ui, label, &mut self.chosen, &labels));
        self.picked = self.chosen.checked_sub(1).and_then(|at| matches.get(at)).map(|m| m.peer.clone());
    }

    /// Sets the matches, as `peer_matches` gives them, for tests.
    #[cfg(test)]
    pub fn set_matches(&mut self, list: Vec<Match>) {
        self.asked_for = taskproxy::shell_view::open_project_path(&self.app);
        self.stale.store(false, std::sync::atomic::Ordering::SeqCst);
        self.asks += 1;
        land(&self.matches, self.asks, self.asked_for.clone(), list);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use taskproxy::shell_view::ScriptLanguage;

    fn app() -> (AppCtx, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        (app, dir)
    }

    fn studio(open: bool) -> Match {
        Match { peer: "d1".into(), name: "Studio".into(), project_name: "App".into(), project_path: "/work/app".into(), open }
    }

    /// A choice let go stops listening for computers connecting (each page in a pane has one, made and let go as tabs
    /// open and close: before, every one made stayed listening for as long as the app ran).
    #[test]
    fn a_choice_let_go_stops_listening() {
        let (app, _dir) = app();
        let run_on = RunOn::new(app, Arc::new(|| {}));
        let stale = run_on.stale.clone();
        assert_eq!(Arc::strong_count(&stale), 3, "the choice's, its listener's and this one");
        drop(run_on);
        assert_eq!(Arc::strong_count(&stale), 1, "only this one");
    }

    /// Computers found for the project open before stayed offered once another opened, so a script could run in
    /// the other computer's copy of the wrong project.
    #[test]
    fn computers_found_for_another_project_are_not_offered() {
        let (app, _dir) = app();
        let mut run_on = RunOn::new(app, Arc::new(|| {}));
        run_on.set_matches(vec![studio(true)]);
        assert_eq!(run_on.matches().len(), 1);
        run_on.asked_for = Some(String::from("/projects/opened-since"));
        assert!(run_on.matches().is_empty());
        run_on.chosen = 1;
        assert_eq!(run_on.target(), None);
    }

    /// The computer chosen to run on was kept by its place in the list: one before it disconnecting moved the choice
    /// onto the next computer, and a script ran there.
    #[test]
    fn a_computer_chosen_stays_chosen_while_the_list_changes() {
        let (app, _dir) = app();
        let run_on = std::rc::Rc::new(std::cell::RefCell::new(RunOn::new(app, Arc::new(|| {}))));
        let laptop = Match { peer: "d2".into(), name: "Laptop".into(), ..studio(true) };
        run_on.borrow_mut().set_matches(vec![studio(true), laptop.clone()]);
        run_on.borrow_mut().chosen = 1;
        let drawn = run_on.clone();
        let mut h = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui, "Run on"));
        h.step();
        assert_eq!(run_on.borrow().target(), Some(studio(true)));
        // Studio disconnects: the Laptop is the only other computer now, and wasn't chosen
        run_on.borrow_mut().set_matches(vec![laptop]);
        assert_eq!(run_on.borrow().target(), None, "this computer, not the Laptop");
        h.step();
        assert_eq!((run_on.borrow().chosen, run_on.borrow().target()), (0, None));
    }

    /// Two asks' answers landing in either order: the older list never replaces the newer one (which no longer has a
    /// computer that disconnected).
    #[test]
    fn an_older_list_of_computers_landing_last_is_dropped() {
        let (app, _dir) = app();
        let run_on = RunOn::new(app, Arc::new(|| {}));
        let laptop = Match { peer: "d2".into(), name: "Laptop".into(), ..studio(true) };
        land(&run_on.matches, 2, run_on.asked_for.clone(), vec![laptop.clone()]);
        land(&run_on.matches, 1, run_on.asked_for.clone(), vec![studio(true), laptop.clone()]);
        assert_eq!(run_on.matches(), vec![laptop.clone()], "Studio stays gone");
        land(&run_on.matches, 3, run_on.asked_for.clone(), vec![studio(true), laptop]);
        assert_eq!(run_on.matches().len(), 2, "a newer list is taken");
    }

    #[test]
    fn a_match_is_read_from_peer_matches() {
        let read = Match::from_value(&json!({ "peer": "d1", "name": "Studio", "project": { "name": "App", "path": "/work/app", "open": true } }));
        assert_eq!(read, Some(studio(true)));
        assert_eq!(Match::from_value(&json!({ "name": "x" })), None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn scripts_go_to_the_other_computer_in_its_own_project() {
        let (app, _dir) = app();
        let sent = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
        let kept = sent.clone();
        taskproxy::shell_view::testing::play_peer(&app, "d1", "Studio", "work", move |cmd, args| {
            kept.lock().unwrap().push((cmd.to_string(), args.clone()));
            Ok(json!({ "id": args["terminalId"].as_str().unwrap_or("fav"), "projectId": "p-there" }))
        })
        .unwrap();
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "peer_connect", Args::new(json!({ "desktopId": "d1" })).unwrap()).await.unwrap();
        // A page's script needs its project open there
        assert!(run_page_script(&app, &studio(false), "App: Page: Build", "Write-Host hi", ScriptLanguage::PowerShell, json!({}), false).await.unwrap_err().contains("Open App on Studio first"));
        // (A Proxy Terminal block says so, so it runs there with Proxy Terminal too)
        let run = run_page_script(&app, &studio(true), "App: Page: Build", "echo hi", ScriptLanguage::Proxy, json!({ "x": "1" }), false).await.unwrap();
        assert_eq!(run, RemoteRun { peer: "d1".into(), name: "Studio".into(), project_id: "p-there".into(), terminal_id: "App: Page: Build".into() });
        run_script(&app, &studio(false), "scripts/build.ps1", vec![], true).await.unwrap();
        run_favorite(&app, &studio(false), &json!({ "id": "f1", "project": "/here/app", "source": { "kind": "file", "path": "build.ps1" } }), false).await.unwrap();
        let sent = sent.lock().unwrap().clone();
        assert_eq!(sent[0], (String::from("run_page_script"), json!({ "terminalId": "App: Page: Build", "script": "echo hi", "language": "proxsh", "pageValues": { "x": "1" }, "confirmed": false })));
        assert_eq!(sent[1].1["confirmed"], true, "confirmed when asked here");
        assert_eq!(sent[1].0, "run_script");
        assert_eq!((sent[1].1["terminalId"].clone(), sent[1].1["project"].clone()), (json!("scripts/build.ps1"), json!("/work/app")));
        assert_eq!(sent[2].0, "run_favorite");
        assert_eq!(sent[2].1["favorite"]["project"], "/work/app", "its own copy of the project");
    }

    #[test]
    fn the_choice_shows_only_with_another_computer_and_picks_it() {
        let (app, _dir) = app();
        let run_on = std::rc::Rc::new(std::cell::RefCell::new(RunOn::new(app, Arc::new(|| {}))));
        run_on.borrow_mut().set_matches(Vec::new());
        let drawn = run_on.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.borrow_mut().ui(ui, "Run on"));
        harness.set_size(fabric_ui::vec2(600.0, 200.0)).step();
        assert!(harness.query(fabric_ui::Role::ComboBox, "Run on").is_none());
        run_on.borrow_mut().set_matches(vec![studio(true)]);
        harness.step();
        assert!(harness.query(fabric_ui::Role::ComboBox, "Run on").is_some());
        assert_eq!(run_on.borrow().target(), None, "this computer, until another is chosen");
        run_on.borrow_mut().chosen = 1;
        assert_eq!(run_on.borrow().target(), Some(studio(true)));
    }
}
