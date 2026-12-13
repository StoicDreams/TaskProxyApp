//! Remote screens: the app's own screens, run on this computer for a remote browser and shown in it (the Native UI
//! Plan's Phase 5). The native app runs them (`serve` gives what does), each on an app context that is the browser's
//! (`AppCtx::for_browser`): a command such a screen sends is the browser's, checked at its level as it is when sent
//! (`command`), so a screen can do no more than the browser could with commands of its own.
//!
//! A browser opens a screen with `remote_screen_open` (its size in points and its pixels per point), which answers
//! `{id, frames}`, `frames` the version of the frames' bytes (FabricUI's `remote::VERSION`), which the viewer
//! TaskProxy.com serves checks before it shows anything. The commands and their input are the channel's protocol
//! (`protocol::VERSION`): change them only with it. It sends what's
//! done with `remote_screen_input`, and asks for each frame with `remote_screen_frame`, which waits for the next
//! one after the last it had: `{seq, frame, asks}`, the frame as FabricUI's remote frame bytes in base64 (or null
//! when only `asks` changed), and `asks` the links to open and text to copy there. `remote_screen_close` ends it.
//! A screen belongs to the browser that opened it, and one no browser asks a frame of for a minute closes itself.

use super::dispatch::Caller;
use crate::app::{BoxFuture, BrowserAsk};
use crate::prelude::*;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

/// A frame for a browser: its number, its bytes when there's anything new to draw, and what the screen asked of the
/// browser since the frame before.
pub struct ScreenFrame {
    pub seq: u64,
    pub frame: Option<Vec<u8>>,
    pub asks: Vec<BrowserAsk>,
}

/// What runs remote browsers' screens.
pub trait Screens: Send + Sync + 'static {
    /// Opens a screen on `app`, the browser's app context, `size` points big at `pixels_per_point`, and returns its
    /// id.
    fn open(&self, app: AppCtx, size: [f32; 2], pixels_per_point: f32) -> Result<u64, String>;
    /// What the browser did: its input as the viewer sends it.
    fn input(&self, id: u64, input: Value) -> Result<(), String>;
    /// The first frame after `since`, waiting a while for one: the same `seq` again when nothing came.
    fn frame(&self, id: u64, since: u64) -> BoxFuture<'_, Result<ScreenFrame, String>>;
    /// Ends the screen. Its id is no use after.
    fn close(&self, id: u64);
    /// The version of the frames' bytes (FabricUI's `remote::VERSION`).
    fn frame_version(&self) -> u8;
}

/// The screens' runner, once the app gives one, and which browser each screen belongs to.
#[derive(Default)]
pub(crate) struct RemoteScreens {
    runner: Mutex<Option<Arc<dyn Screens>>>,
    owners: Mutex<HashMap<u64, String>>,
    /// The screens each browser is opening now, not yet in `owners`: counted with them, so requests sent together
    /// can't open more than `MOST_SCREENS` between them. Locked after `owners`.
    opening: Mutex<HashMap<String, usize>>,
}

/// A screen being opened for a browser, counted in `RemoteScreens::opening` until dropped.
struct Opening<'a> {
    screens: &'a RemoteScreens,
    key: String,
}

impl Drop for Opening<'_> {
    fn drop(&mut self) {
        if let Ok(mut opening) = self.screens.opening.lock()
            && let Some(count) = opening.get_mut(&self.key)
        {
            *count = count.saturating_sub(1);
            if *count == 0 {
                opening.remove(&self.key);
            }
        }
    }
}

/// Gives the app what runs remote screens. Without one (as in the services' tests) a browser can't open any.
pub fn serve(app: &AppCtx, screens: Arc<dyn Screens>) {
    if let Ok(mut runner) = app.state::<RemoteScreens>().runner.lock() {
        *runner = Some(screens);
    }
}

fn runner(app: &AppCtx) -> Result<Arc<dyn Screens>, String> {
    app.state::<RemoteScreens>()
        .runner
        .lock()
        .ok()
        .and_then(|runner| runner.clone())
        .ok_or_else(|| String::from("This computer's Task Proxy can't show its screens remotely. Update it there."))
}

/// The browser with public key `key`, as approved now, while Remote Connections is on.
pub(crate) fn approved_caller(app: &AppCtx, key: &str) -> Option<Caller> {
    let remote = app.try_state::<super::Remote>()?;
    let store = remote.store.lock().ok()?;
    if !store.enabled {
        return None;
    }
    store.find(key).map(|approved| Caller { key: approved.key.clone(), name: approved.name.clone(), level: approved.level })
}

/// A command a remote browser's screen sends: run as that browser's own would be, at its level now, and logged.
/// Opening a link and copying text are done in the browser.
pub(crate) async fn command(app: &AppCtx, name: &str, args: crate::commands::Args) -> Result<Value, String> {
    let Some(key) = app.browser_key() else {
        return Err(String::from("Not a remote screen."));
    };
    let Some(caller) = approved_caller(app, key) else {
        close_browser(app, key);
        return Err(String::from("This browser is no longer approved, or Remote Connections is off."));
    };
    let ask = match name {
        "open_url" => Some(BrowserAsk::OpenUrl(args.get("url")?)),
        "copy_text" => Some(BrowserAsk::CopyText(args.get("text")?)),
        _ => None,
    };
    let result = match ask {
        Some(ask) => {
            if let Some(browser) = app.browser()
                && let Ok(mut asks) = browser.asks.lock()
            {
                asks.push(ask);
            }
            Ok(Value::Null)
        }
        None => match super::dispatch::allowed(caller.level, name) {
            // A computer's screen: what it sends on to another computer names the computer it came from (`via`).
            Ok(_) => {
                let via = if is_computer(app, key) { vec![key.to_string()] } else { Vec::new() };
                super::dispatch::with_origin(via, crate::commands::from_browser(app, &caller, name, args)).await
            }
            Err(err) => Err(err),
        },
    };
    // (Why it failed is shown in the browser: with every secret known masked, as a browser's own command's is)
    let result = result.map_err(|err| super::dispatch::masked_error(app, &err));
    app.state::<super::Remote>().record(&caller.key, &caller.name, name, result.as_ref().map(|_| ()).map_err(String::clone));
    result
}

/// Whether the approved entry with public key `key` is another of the account's computers.
fn is_computer(app: &AppCtx, key: &str) -> bool {
    app.try_state::<super::Remote>()
        .and_then(|remote| remote.store.lock().ok().map(|store| store.find(key).is_some_and(|found| found.kind == super::browsers::Kind::Computer)))
        .unwrap_or(false)
}

/// Ends every screen of the browser with public key `key`, as when it is removed.
pub(crate) fn close_browser(app: &AppCtx, key: &str) {
    let Some(screens) = app.try_state::<RemoteScreens>() else { return };
    let ids: Vec<u64> = screens
        .owners
        .lock()
        .map(|mut owners| {
            let ids: Vec<u64> = owners.iter().filter(|(_, owner)| *owner == key).map(|(id, _)| *id).collect();
            owners.retain(|_, owner| owner != key);
            ids
        })
        .unwrap_or_default();
    if let Ok(runner) = runner(app) {
        for id in ids {
            runner.close(id);
        }
    }
}

/// Ends every browser's screens, as when Remote Connections turns off.
pub(crate) fn close_all(app: &AppCtx) {
    let Some(screens) = app.try_state::<RemoteScreens>() else { return };
    let ids: Vec<u64> = screens.owners.lock().map(|mut owners| owners.drain().map(|(id, _)| id).collect()).unwrap_or_default();
    if let Ok(runner) = runner(app) {
        for id in ids {
            runner.close(id);
        }
    }
}

/// The screen `id`, when the browser asking owns it.
fn owned(app: &AppCtx, caller: &Caller, id: u64) -> Result<Arc<dyn Screens>, String> {
    let owns = app
        .state::<RemoteScreens>()
        .owners
        .lock()
        .is_ok_and(|owners| owners.get(&id) == Some(&caller.key));
    if !owns {
        return Err(String::from("That screen isn't open."));
    }
    runner(app)
}

fn caller_of(from: &crate::commands::Sender) -> Result<&Caller, String> {
    from.browser().ok_or_else(|| String::from("Only for remote browsers."))
}

/// The most screens one browser may have open here at once: each is a window's work on a thread of its own, so a
/// browser can't fill this computer's memory by opening them.
pub(crate) const MOST_SCREENS: usize = 8;

pub(crate) fn open(app: &AppCtx, from: &crate::commands::Sender, width: f32, height: f32, pixels_per_point: f32) -> Result<Value, String> {
    let caller = caller_of(from)?;
    let fine = |v: f32, most: f32| v.is_finite() && v > 0.0 && v <= most;
    if !fine(width, 16_384.0) || !fine(height, 16_384.0) || !fine(pixels_per_point, 8.0) {
        return Err(String::from("A screen's size must be a positive number of points."));
    }
    let screens = app.state::<RemoteScreens>();
    let opening = {
        let owners = screens.owners.lock().map_err(|_| String::from("The screens are unavailable."))?;
        let mut opening = screens.opening.lock().map_err(|_| String::from("The screens are unavailable."))?;
        let open_now = owners.values().filter(|owner| **owner == caller.key).count() + opening.get(&caller.key).copied().unwrap_or(0);
        if open_now >= MOST_SCREENS {
            return Err(format!("This browser has {} screens open on this computer already: close one first.", MOST_SCREENS));
        }
        *opening.entry(caller.key.clone()).or_default() += 1;
        Opening { screens, key: caller.key.clone() }
    };
    let runner = runner(app)?;
    let id = runner.open(app.for_browser(&caller.key), [width, height], pixels_per_point)?;
    match screens.owners.lock() {
        Ok(mut owners) => {
            owners.insert(id, caller.key.clone());
        }
        // (Not kept, nothing could close it: end it now)
        Err(_) => {
            runner.close(id);
            return Err(String::from("The screens are unavailable."));
        }
    }
    drop(opening);
    Ok(serde_json::json!({ "id": id, "frames": runner.frame_version() }))
}

pub(crate) fn input(app: &AppCtx, from: &crate::commands::Sender, id: u64, input: Value) -> Result<Value, String> {
    owned(app, caller_of(from)?, id)?.input(id, input)?;
    Ok(Value::Null)
}

pub(crate) async fn frame(app: &AppCtx, from: &crate::commands::Sender, id: u64, since: u64) -> Result<Value, String> {
    let runner = owned(app, caller_of(from)?, id)?;
    let frame = runner.frame(id, since).await?;
    let asks: Vec<Value> = frame
        .asks
        .into_iter()
        .map(|ask| match ask {
            BrowserAsk::OpenUrl(url) => serde_json::json!({ "openUrl": url }),
            BrowserAsk::CopyText(text) => serde_json::json!({ "copyText": text }),
        })
        .collect();
    Ok(serde_json::json!({ "seq": frame.seq, "frame": frame.frame.map(|bytes| STANDARD.encode(bytes)), "asks": asks }))
}

pub(crate) fn close(app: &AppCtx, from: &crate::commands::Sender, id: u64) -> Result<Value, String> {
    let runner = owned(app, caller_of(from)?, id)?;
    if let Ok(mut owners) = app.state::<RemoteScreens>().owners.lock() {
        owners.remove(&id);
    }
    runner.close(id);
    Ok(Value::Null)
}

/// Forgets a screen the runner closed itself (nobody asked for its frames).
pub fn closed(app: &AppCtx, id: u64) {
    if let Ok(mut owners) = app.state::<RemoteScreens>().owners.lock() {
        owners.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands::{Args, from_window};
    use serde_json::json;

    /// An app with Remote Connections on and the browser `key` approved at `level`, and that browser's context.
    fn approved(dir: &std::path::Path, level: super::super::browsers::Level) -> (AppCtx, AppCtx) {
        let (app, _) = crate::app::tests::test_app(dir);
        {
            let mut store = app.state::<super::super::Remote>().store.lock().unwrap();
            store.enabled = true;
            store.approve("phone", "Firefox on Android", 1);
            store.set_level("phone", level).unwrap();
        }
        let browser = app.for_browser("phone");
        (app, browser)
    }

    #[tokio::test]
    async fn a_browsers_screen_sends_its_commands_as_the_browser_at_its_level_now() {
        let dir = tempfile::tempdir().unwrap();
        let (app, browser) = approved(dir.path(), super::super::browsers::Level::View);
        // The desktop's own commands, and those above its level, are refused; what it may do runs
        assert!(from_window(&browser, "taskproxy", "remote_log", Args::default()).await.unwrap_err().contains("Only the desktop"));
        assert!(from_window(&browser, "taskproxy", "stop_run", Args::new(json!({ "terminalId": "t" })).unwrap()).await.unwrap_err().contains("Raise it to Work"));
        assert!(from_window(&browser, "taskproxy", "get_version", Args::default()).await.is_ok());
        // A link and copied text go to the browser, not this computer
        from_window(&browser, "taskproxy", "open_url", Args::new(json!({ "url": "https://example.com" })).unwrap()).await.unwrap();
        from_window(&browser, "taskproxy", "copy_text", Args::new(json!({ "text": "hi" })).unwrap()).await.unwrap();
        assert_eq!(browser.take_browser_asks(), vec![BrowserAsk::OpenUrl("https://example.com".into()), BrowserAsk::CopyText("hi".into())]);
        assert!(browser.take_browser_asks().is_empty());
        // Each is logged as the browser's
        let logged = app.state::<super::super::Remote>().log.lock().unwrap().latest().len();
        assert_eq!(logged, 5);
        // Removed, it can do nothing
        app.state::<super::super::Remote>().store.lock().unwrap().remove("phone");
        assert!(from_window(&browser, "taskproxy", "get_version", Args::default()).await.unwrap_err().contains("no longer approved"));
    }

    /// Why a browser's screen's command failed is shown in the browser with every secret known masked, as a browser's
    /// own command's is: errors quote what failed.
    #[tokio::test]
    async fn a_screens_failed_command_says_why_with_every_secret_known_masked() {
        let dir = tempfile::tempdir().unwrap();
        let (app, browser) = approved(dir.path(), super::super::browsers::Level::View);
        let secret = format!("tok_{}", "Zq81".repeat(4));
        app.state::<SharedAppData>().lock().unwrap().data.insert("deploy_token".into(), json!(secret));
        let error = from_window(&browser, "taskproxy", &format!("fetch {secret}"), Args::default()).await.unwrap_err();
        assert!(error.contains("fetch ***") && !error.contains(&secret), "{error}");
    }

    #[tokio::test]
    async fn a_browsers_screen_reads_values_with_secrets_hidden() {
        let dir = tempfile::tempdir().unwrap();
        let (app, browser) = approved(dir.path(), super::super::browsers::Level::View);
        {
            let mut data = app.state::<SharedAppData>().lock().unwrap();
            data.data.insert("deployToken".into(), json!("real-token"));
            data.data.insert("app-theme".into(), json!("ocean"));
            data.variables = vec!["deployToken|secret|".into()];
        }
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.id = "p".into();
            project.variables = vec!["apiKey|secret|".into(), "apiBaseUrl|text|".into()];
            project.data.insert("apiKey".into(), json!("real-key"));
            project.data.insert("apiBaseUrl".into(), json!("https://dev"));
        }
        use crate::shell_view::{app_value, project_value, variable_values};
        let marker = crate::services::secrets::marker();
        assert_eq!((app_value(&app, "deployToken"), app_value(&browser, "deployToken")), (json!("real-token"), marker.clone()));
        assert_eq!(app_value(&browser, "app-theme"), json!("ocean"));
        assert_eq!(project_value(&browser, "apiKey").unwrap().1, marker);
        assert_eq!(project_value(&browser, "apiBaseUrl").unwrap().1, json!("https://dev"));
        assert_eq!(project_value(&app, "apiKey").unwrap().1, json!("real-key"));
        let (project, global) = variable_values(&browser);
        assert_eq!((project["apiKey"].clone(), global["deployToken"].clone()), (marker.clone(), marker));
        assert_eq!(project["apiBaseUrl"], json!("https://dev"));
    }

    /// Screens that only count what's opened, for what `open` answers.
    struct Counted;

    impl Screens for Counted {
        fn open(&self, _app: AppCtx, _size: [f32; 2], _ppp: f32) -> Result<u64, String> {
            Ok(7)
        }
        fn input(&self, _id: u64, _input: Value) -> Result<(), String> {
            Ok(())
        }
        fn frame(&self, _id: u64, since: u64) -> BoxFuture<'_, Result<ScreenFrame, String>> {
            Box::pin(async move { Ok(ScreenFrame { seq: since, frame: None, asks: Vec::new() }) })
        }
        fn close(&self, _id: u64) {}
        fn frame_version(&self) -> u8 {
            3
        }
    }

    /// Screens that number what's opened, running `while_opening` (once) inside the next open.
    #[derive(Default)]
    struct Numbered {
        next: std::sync::atomic::AtomicU64,
        while_opening: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    }

    impl Screens for Numbered {
        fn open(&self, _app: AppCtx, _size: [f32; 2], _ppp: f32) -> Result<u64, String> {
            // (Taken out before it runs: it opens again, which would wait on this lock forever)
            let during = self.while_opening.lock().unwrap().take();
            if let Some(during) = during {
                during();
            }
            Ok(self.next.fetch_add(1, Ordering::SeqCst) + 1)
        }
        fn input(&self, _id: u64, _input: Value) -> Result<(), String> {
            Ok(())
        }
        fn frame(&self, _id: u64, since: u64) -> BoxFuture<'_, Result<ScreenFrame, String>> {
            Box::pin(async move { Ok(ScreenFrame { seq: since, frame: None, asks: Vec::new() }) })
        }
        fn close(&self, _id: u64) {}
        fn frame_version(&self) -> u8 {
            3
        }
    }

    /// A browser can't open screens without end (each is a thread here): past the most, it's refused until it closes
    /// one, and another browser's count is its own.
    #[test]
    fn a_browser_opens_at_most_so_many_screens() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = approved(dir.path(), super::super::browsers::Level::View);
        app.state::<super::super::Remote>().store.lock().unwrap().approve("tablet", "Safari on iPad", 1);
        serve(&app, Arc::new(Numbered::default()));
        let phone = crate::commands::Sender::Browser(approved_caller(&app, "phone").unwrap());
        let tablet = crate::commands::Sender::Browser(approved_caller(&app, "tablet").unwrap());
        let ids: Vec<u64> = (0..MOST_SCREENS).map(|_| open(&app, &phone, 800.0, 600.0, 1.0).unwrap()["id"].as_u64().unwrap()).collect();
        assert!(open(&app, &phone, 800.0, 600.0, 1.0).unwrap_err().contains("close one first"));
        assert!(open(&app, &tablet, 800.0, 600.0, 1.0).is_ok(), "another browser's are counted apart");
        close(&app, &phone, ids[0]).unwrap();
        assert!(open(&app, &phone, 800.0, 600.0, 1.0).is_ok());
    }

    /// A screen still opening counts toward the most: a request sent while the last allowed one opens is refused,
    /// rather than both seeing room for one more.
    #[test]
    fn a_screen_still_opening_counts_toward_the_most() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = approved(dir.path(), super::super::browsers::Level::View);
        let screens = Arc::new(Numbered::default());
        serve(&app, screens.clone());
        let phone = crate::commands::Sender::Browser(approved_caller(&app, "phone").unwrap());
        for _ in 1..MOST_SCREENS {
            open(&app, &phone, 800.0, 600.0, 1.0).unwrap();
        }
        let during = Arc::new(Mutex::new(None));
        {
            let (app, phone, during) = (app.clone(), phone.clone(), during.clone());
            *screens.while_opening.lock().unwrap() = Some(Box::new(move || {
                *during.lock().unwrap() = Some(open(&app, &phone, 800.0, 600.0, 1.0));
            }));
        }
        assert!(open(&app, &phone, 800.0, 600.0, 1.0).is_ok(), "the last allowed");
        let during = during.lock().unwrap().take().expect("asked while the last opened");
        assert!(during.unwrap_err().contains("close one first"));
        assert_eq!(app.state::<RemoteScreens>().owners.lock().unwrap().len(), MOST_SCREENS);
        assert!(app.state::<RemoteScreens>().opening.lock().unwrap().is_empty(), "nothing left opening");
    }

    #[test]
    fn opening_a_screen_says_the_frames_version_for_the_viewer_to_check() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = approved(dir.path(), super::super::browsers::Level::View);
        serve(&app, Arc::new(Counted));
        let caller = approved_caller(&app, "phone").unwrap();
        let opened = open(&app, &crate::commands::Sender::Browser(caller), 800.0, 600.0, 1.0).unwrap();
        assert_eq!(opened, json!({ "id": 7, "frames": 3 }));
    }
}
