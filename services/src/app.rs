//! The app context: everything the backend's services share, and the window around them (`Host`).
//!
//! - `state::<T>()` gives the shared state of type `T`.
//! - `events` sends events to the app's windows through its `Host`, to the native UI, and to remote browsers.
//! - The `Host` gives what only the window around the app has: dialogs, opening links, the updater, the files built
//!   into the app, and closing it.

use serde::Serialize;
use serde_json::Value;
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex, OnceLock};

/// A boxed future, for the `Host`'s async calls.
pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A newer release of the app, as the updater found it.
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdate {
    pub version: String,
    pub current_version: String,
    pub notes: Option<String>,
}

/// What installing an update left to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Installed {
    /// There was no newer release.
    Nothing,
    /// The new release is in place: the app starts again into it.
    Restart,
    /// An installer was started, which replaces the app once it ends.
    Exit,
}

/// What the window around the app gives the services.
pub trait Host: Send + Sync + 'static {
    /// Sends an event to the app's own windows, leaving out the window labeled `except`.
    fn emit(&self, event: &str, payload: &Value, except: Option<&str>);
    /// The app's version.
    fn version(&self) -> String;
    /// Sets the title of the window labeled `window`.
    fn set_title(&self, window: &str, title: &str);
    /// The key the app's updates, plugins and language packs are signed with.
    fn update_key(&self) -> Option<String>;
    /// Asks for one folder, or several, in the desktop's own dialog. None when the user cancels.
    fn pick_folders(&self, many: bool) -> BoxFuture<'_, Option<Vec<PathBuf>>>;
    /// Asks where to save a file, in the desktop's own dialog, starting with `name` and offering `filter`'s
    /// extensions. None when the user cancels.
    fn save_file(
        &self,
        name: String,
        filter: (String, Vec<String>),
    ) -> BoxFuture<'_, Option<PathBuf>>;
    /// Asks for a file to open, in the desktop's own dialog titled `title`, offering `filter`'s extensions. None when
    /// the user cancels, or where there's no desktop (a remote browser's screen).
    fn pick_file(&self, title: String, filter: (String, Vec<String>)) -> BoxFuture<'_, Option<PathBuf>> {
        let _ = (title, filter);
        Box::pin(async { None })
    }
    /// As `pick_file`, opening in `start` (a folder) when the desktop's dialog can.
    fn pick_file_from(&self, title: String, filter: (String, Vec<String>), start: Option<PathBuf>) -> BoxFuture<'_, Option<PathBuf>> {
        let _ = start;
        self.pick_file(title, filter)
    }
    /// Shows a file or folder in the desktop's file manager.
    fn reveal(&self, path: &std::path::Path) -> Result<(), String>;
    /// Shows a desktop notification.
    fn notify(&self, title: &str, body: &str);
    /// A newer release of the app, or None when it is up to date.
    fn check_update(&self) -> BoxFuture<'_, Result<Option<AppUpdate>, String>>;
    /// Downloads and installs the newer release.
    fn install_update(&self) -> BoxFuture<'_, Result<Installed, String>>;
    /// Ends the app straight away.
    fn exit(&self, code: i32);
}

struct Shared {
    states: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
    data_dir: Result<PathBuf, String>,
    host: Box<dyn Host>,
}

struct Inner {
    shared: Arc<Shared>,
    /// A remote browser's screen running on this computer (`for_browser`): every command it sends is the browser's,
    /// every event it hears and every value it reads is as the browser is sent it.
    browser: Option<Browser>,
}

/// The remote browser a screen on this computer is for, and what it asked of the browser it shows in.
pub(crate) struct Browser {
    pub key: String,
    pub host: Box<dyn Host>,
    /// Links to open and text to copy, in the browser rather than on this computer.
    pub asks: Mutex<Vec<BrowserAsk>>,
}

/// Something a remote browser's screen asked of the browser it shows in.
#[derive(Clone, Debug, PartialEq)]
pub enum BrowserAsk {
    OpenUrl(String),
    CopyText(String),
}

/// Everything the services share. Cheap to clone.
#[derive(Clone)]
pub struct AppCtx(Arc<Inner>);

/// Builds an `AppCtx`, with each shared state given once.
pub struct AppCtxBuilder {
    states: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
}

impl AppCtxBuilder {
    /// Adds a shared state. A second state of the same type replaces the first.
    pub fn manage<T: Send + Sync + 'static>(mut self, state: T) -> Self {
        self.states.insert(TypeId::of::<T>(), Box::new(state));
        self
    }

    /// The context, keeping its files in `data_dir`, which is an error when it could not be found.
    pub fn build(self, data_dir: Result<PathBuf, String>, host: impl Host) -> AppCtx {
        AppCtx(Arc::new(Inner {
            shared: Arc::new(Shared {
                states: self.states,
                data_dir,
                host: Box::new(host),
            }),
            browser: None,
        }))
    }
}

impl AppCtx {
    pub fn builder() -> AppCtxBuilder {
        AppCtxBuilder {
            states: HashMap::new(),
        }
    }

    /// The shared state of type `T`, from every service's states (`with_app_states`) or one given to the builder.
    /// A type never given is a mistake in the app.
    pub fn state<T: Send + Sync + 'static>(&self) -> &T {
        self.try_state().unwrap_or_else(|| {
            panic!(
                "The app has no state of type {}.",
                std::any::type_name::<T>()
            )
        })
    }

    /// This app's turns for `spawn_ordered`: its data patches land in the order sent, apart from every other app's.
    pub fn turns(&self) -> Arc<OrderedTurns> {
        self.try_state::<Arc<OrderedTurns>>().cloned().unwrap_or_else(|| UNMANAGED_TURNS.clone())
    }

    /// The shared state of type `T`, or None when the app has none.
    pub fn try_state<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.0
            .shared
            .states
            .get(&TypeId::of::<T>())
            .and_then(|state| state.downcast_ref::<T>())
    }

    /// The folder the app keeps its own files in.
    pub fn data_dir(&self) -> Result<PathBuf, String> {
        self.0.shared.data_dir.clone()
    }

    /// What the window around the app gives: for a remote browser's screen, what a browser may have of it (no
    /// dialogs, nothing shown or opened on this computer).
    pub fn host(&self) -> &dyn Host {
        match &self.0.browser {
            Some(browser) => browser.host.as_ref(),
            None => self.0.shared.host.as_ref(),
        }
    }

    /// Ends the app straight away. A remote browser's screen can't.
    pub fn exit(&self, code: i32) {
        if self.0.browser.is_none() {
            self.0.shared.host.exit(code);
        }
    }

    /// The same app as the remote browser with public key `key` reaches it, for that browser's screen run on this
    /// computer (the native app's remote screens): its commands run at the browser's level as it is when each is
    /// sent, the events it hears and the values it reads have secrets hidden, and links and copied text go to the
    /// browser (`take_browser_asks`).
    pub fn for_browser(&self, key: &str) -> AppCtx {
        AppCtx(Arc::new(Inner {
            shared: self.0.shared.clone(),
            browser: Some(Browser {
                key: key.to_string(),
                host: Box::new(BrowserHost(self.clone())),
                asks: Mutex::new(Vec::new()),
            }),
        }))
    }

    /// The remote browser this context is for (`for_browser`), by its public key.
    pub fn browser_key(&self) -> Option<&str> {
        self.0.browser.as_ref().map(|b| b.key.as_str())
    }

    pub(crate) fn browser(&self) -> Option<&Browser> {
        self.0.browser.as_ref()
    }

    /// What a remote browser's screen asked of its browser since this was last called, in order.
    pub fn take_browser_asks(&self) -> Vec<BrowserAsk> {
        self.0
            .browser
            .as_ref()
            .and_then(|b| b.asks.lock().ok().map(|mut asks| std::mem::take(&mut *asks)))
            .unwrap_or_default()
    }
}

/// The host as a remote browser's screen has it: the app's own facts, and nothing that acts on this computer's
/// screen or the app itself (its commands to do those are the desktop's alone, and refused).
struct BrowserHost(AppCtx);

impl BrowserHost {
    fn shared(&self) -> &dyn Host {
        self.0.0.shared.host.as_ref()
    }
}

impl Host for BrowserHost {
    fn emit(&self, _event: &str, _payload: &Value, _except: Option<&str>) {}
    fn version(&self) -> String {
        self.shared().version()
    }
    fn set_title(&self, _window: &str, _title: &str) {}
    fn update_key(&self) -> Option<String> {
        self.shared().update_key()
    }
    fn pick_folders(&self, _many: bool) -> BoxFuture<'_, Option<Vec<PathBuf>>> {
        Box::pin(async { None })
    }
    fn save_file(&self, _name: String, _filter: (String, Vec<String>)) -> BoxFuture<'_, Option<PathBuf>> {
        Box::pin(async { None })
    }
    fn reveal(&self, _path: &std::path::Path) -> Result<(), String> {
        Err(String::from("Only the computer can show its files."))
    }
    fn notify(&self, _title: &str, _body: &str) {}
    fn check_update(&self) -> BoxFuture<'_, Result<Option<AppUpdate>, String>> {
        Box::pin(async { Err(String::from("Only the computer can update Task Proxy.")) })
    }
    fn install_update(&self) -> BoxFuture<'_, Result<Installed, String>> {
        Box::pin(async { Err(String::from("Only the computer can update Task Proxy.")) })
    }
    fn exit(&self, _code: i32) {}
}

/// Adds every state the services share, each new.
pub fn with_app_states(builder: AppCtxBuilder) -> AppCtxBuilder {
    use crate::datatypes::{Project, ProjectData, TaskProxyData};
    use std::sync::Mutex;
    #[cfg(any(test, feature = "test-support"))]
    crate::os::keep_git_to_its_repos();
    builder
        .manage(Arc::new(OrderedTurns::default()))
        .manage(crate::os::OsState::default())
        .manage(Arc::new(Mutex::new(Vec::<Project>::new())))
        .manage(Arc::new(Mutex::new(TaskProxyData::new())))
        .manage(Arc::new(Mutex::new(ProjectData::new())))
        .manage(Arc::new(Mutex::new(crate::services::EmojiState::default())))
        .manage(crate::services::embeddings::EmbeddingsState::default())
        .manage(crate::services::terminal_controller::TerminalManager::default())
        .manage(crate::services::runs::Runs::default())
        .manage(crate::services::project_search::Searches::default())
        .manage(crate::services::commit_queue::CommitQueue::default())
        .manage(crate::services::across_repos::Batches::default())
        .manage(crate::services::lsp::LspState::default())
        .manage(crate::services::highlight::HighlightDocs::default())
        .manage(crate::services::projects::ProjectFileBaselines::default())
        .manage(crate::services::shared_data::DataRevs::default())
        .manage(crate::services::task_manager::TaskManagerState::default())
        .manage(crate::services::logs::LogsState::default())
        .manage(crate::services::project_services::ServicesState::default())
        .manage(crate::services::triggers::TriggersState::default())
        .manage(crate::services::test_runner::TestsState::default())
        .manage(crate::services::agents::AgentJobs::default())
        .manage(crate::services::ai_chat::AiChats::default())
        .manage(crate::services::ai::plan_usage::PlanAnswers::default())
        .manage(crate::services::log_reports::LogIndexState::default())
        .manage(crate::services::tasks::TasksState::default())
        .manage(crate::plugins::sync::SyncState::default())
        .manage(crate::services::project_watch::OpenFiles::default())
        .manage(crate::services::project_watch::ShownRepos::default())
        .manage(crate::services::git_watch::SentStatuses::default())
        .manage(crate::services::ci_status::CiShown::default())
        .manage(crate::services::ai::ModelsShown::default())
        .manage(crate::services::ollama::OllamaState::default())
        .manage(crate::services::vpn::VpnState::default())
        .manage(crate::plugins::commands::PluginsShown::default())
        .manage(crate::remote::Remote::default())
        .manage(crate::remote::peers::Peers::default())
        .manage(crate::remote::variable_sync::VariableSync::default())
        .manage(crate::remote::screens::RemoteScreens::default())
        .manage(crate::events::Listeners::default())
}

/// In a test build, libgit2's configuration is kept to each repo's own before any test runs (`os::keep_git_to_its_repos`):
/// a constructor, run as the test binary loads. It's here, beside `with_app_states`, which every test binary uses, so
/// the linker never leaves it out.
// SAFETY: the sections named are each platform's list of constructors, which the loader calls once, in order, before
// main, with no arguments; this one holds a single `extern "C" fn()` that takes none and returns nothing, which is
// what an entry there must be. The constructor only sets an atomic and libgit2's search paths (whose errors are
// ignored, so nothing unwinds across the boundary), which need nothing that main sets up.
#[cfg(any(test, feature = "test-support"))]
#[used]
#[cfg_attr(
    any(target_os = "linux", target_os = "android", target_os = "freebsd"),
    unsafe(link_section = ".init_array")
)]
#[cfg_attr(target_vendor = "apple", unsafe(link_section = "__DATA,__mod_init_func"))]
#[cfg_attr(windows, unsafe(link_section = ".CRT$XCU"))]
static KEEP_GIT_TO_ITS_REPOS: extern "C" fn() = {
    extern "C" fn keep() {
        crate::os::KEPT_AT_LOAD.store(true, std::sync::atomic::Ordering::SeqCst);
        crate::os::keep_git_to_its_repos();
    }
    keep
};

/// The runtime the app's background work runs on, set once as the app starts.
static RUNTIME: OnceLock<tokio::runtime::Handle> = OnceLock::new();

/// Used when no runtime was set and none is running, as in a plain test.
static FALLBACK: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("A runtime for background work could not start.")
});

/// Sets the runtime background work runs on. Only the first call counts.
pub fn set_runtime(handle: tokio::runtime::Handle) {
    let _ = RUNTIME.set(handle);
}

fn runtime() -> tokio::runtime::Handle {
    if let Some(handle) = RUNTIME.get() {
        return handle.clone();
    }
    tokio::runtime::Handle::try_current().unwrap_or_else(|_| FALLBACK.handle().clone())
}

/// Runs `future` in the background, from any thread.
pub fn spawn<F>(future: F) -> tokio::task::JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    #[cfg(any(test, feature = "test-support"))]
    let future = settle::counted(future);
    runtime().spawn(future)
}

/// What a test waits for before it checks what its actions did: the background work started from its thread
/// (`spawn`, `spawn_blocking`, `spawn_ordered`), and the work that work starts in turn, counted until it ends. A test
/// that checks a fixed number of frames after an action passes or fails with the computer's speed (2026-12-09: a
/// test checking two frames after a click failed on CI's slower computers and passed here); one that waits until
/// nothing it started is still going checks the same thing on any computer. Only in test builds.
#[cfg(any(test, feature = "test-support"))]
pub mod settle {
    use std::cell::RefCell;
    use std::future::Future;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// The work started from one test's thread and still going.
    #[derive(Default)]
    pub struct Work {
        going: AtomicUsize,
        started: AtomicUsize,
    }

    impl Work {
        /// How much of it is still going.
        pub fn going(&self) -> usize {
            self.going.load(Ordering::SeqCst)
        }

        /// How much of it was ever started, ended or not: work that starts and ends between two looks at `going`
        /// shows only here.
        pub fn started(&self) -> usize {
            self.started.load(Ordering::SeqCst)
        }
    }

    thread_local! {
        /// The work started from this thread.
        static HERE: Arc<Work> = Arc::default();
        /// The work a blocking job on this thread belongs to, while it runs.
        static BLOCKING_FOR: RefCell<Option<Arc<Work>>> = const { RefCell::new(None) };
    }

    tokio::task_local! {
        /// The work a task belongs to.
        static TASK_FOR: Arc<Work>;
    }

    /// The work started from the calling thread: a test's, and what its work started in turn.
    pub fn here() -> Arc<Work> {
        HERE.with(Arc::clone)
    }

    /// The work what's started now belongs to: the task's, the blocking job's, else this thread's.
    fn current() -> Arc<Work> {
        TASK_FOR
            .try_with(Arc::clone)
            .ok()
            .or_else(|| BLOCKING_FOR.with(|w| w.borrow().clone()))
            .unwrap_or_else(here)
    }

    /// Counts one piece of work as going until it's dropped.
    struct Going(Arc<Work>);

    impl Going {
        fn start() -> Going {
            let work = current();
            work.started.fetch_add(1, Ordering::SeqCst);
            work.going.fetch_add(1, Ordering::SeqCst);
            Going(work)
        }
    }

    impl Drop for Going {
        fn drop(&mut self) {
            self.0.going.fetch_sub(1, Ordering::SeqCst);
        }
    }

    /// `future`, counted as going from now until it ends or is dropped, and what it starts counted with it.
    pub(crate) fn counted<F: Future>(future: F) -> impl Future<Output = F::Output> {
        let going = Going::start();
        let work = going.0.clone();
        TASK_FOR.scope(work, async move {
            let _going = going;
            future.await
        })
    }

    /// `job`, counted as going from now until it ends or is dropped, and what it starts counted with it.
    pub(crate) fn counted_blocking<R>(job: impl FnOnce() -> R) -> impl FnOnce() -> R {
        let going = Going::start();
        move || {
            let _going = going;
            let before = BLOCKING_FOR.with(|w| w.borrow_mut().replace(_going.0.clone()));
            let result = job();
            BLOCKING_FOR.with(|w| *w.borrow_mut() = before);
            result
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Work started from a test's thread is counted until it ends, with the work it starts in turn, blocking
        /// jobs included; another thread's isn't.
        #[test]
        fn work_is_counted_until_it_ends_with_what_it_starts() {
            let work = here();
            let (release, held) = std::sync::mpsc::channel::<()>();
            let (started, inner_started) = std::sync::mpsc::channel::<()>();
            let job = crate::app::spawn(async move {
                drop(crate::app::spawn_blocking(move || {
                    drop(crate::app::spawn(async move {
                        let _ = started.send(());
                        let _ = tokio::task::spawn_blocking(move || held.recv()).await;
                    }));
                }));
            });
            inner_started.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
            // (The outer two may have ended; the inner one holds on until let go)
            assert!(work.going() >= 1);
            let other = std::thread::spawn(|| here().going()).join().unwrap();
            assert_eq!(other, 0, "another thread's work is its own");
            drop(release);
            crate::app::block_on(job).unwrap();
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
            while work.going() > 0 {
                assert!(std::time::Instant::now() < deadline, "the work never ended");
                std::thread::yield_now();
            }
        }
    }
}

/// `spawn_ordered`'s turns for one app: the next given out, the one whose turn it is, what's told when it moves on,
/// and turns given up (their work dropped with its runtime before it ran), which are passed over. Each app has its
/// own (2026-12-09: one queue for the whole process made a test's patches wait behind every other test's, so a
/// test checking a choice a few frames after making it passed alone and failed beside the others, on CI).
#[derive(Default)]
pub struct OrderedTurns {
    next: std::sync::atomic::AtomicU64,
    turn: std::sync::atomic::AtomicU64,
    moved: tokio::sync::Notify,
    given_up: Mutex<std::collections::BTreeSet<u64>>,
}

/// The turns of work given for no app's state (an app built without `with_app_states`).
static UNMANAGED_TURNS: LazyLock<Arc<OrderedTurns>> = LazyLock::new(|| Arc::new(OrderedTurns::default()));

/// A turn of `spawn_ordered`'s: done, it moves the turn on; dropped undone, it's given up, so the turns after it
/// never wait for it.
struct Turn {
    turns: Arc<OrderedTurns>,
    at: u64,
    done: bool,
}

impl OrderedTurns {
    /// Moves the turn on from `at`, past any given up (under the lock that guards turns).
    fn pass(&self, given_up: &mut std::collections::BTreeSet<u64>, at: u64) {
        let mut next = at + 1;
        while given_up.remove(&next) {
            next += 1;
        }
        self.turn.store(next, std::sync::atomic::Ordering::SeqCst);
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        let turns = &self.turns;
        let mut given_up = turns.given_up.lock().unwrap_or_else(|e| e.into_inner());
        if self.done || turns.turn.load(std::sync::atomic::Ordering::SeqCst) == self.at {
            turns.pass(&mut given_up, self.at);
        } else {
            given_up.insert(self.at);
        }
        drop(given_up);
        turns.moved.notify_waiters();
    }
}

/// Runs `future` on the app's runtime after every future given here with the same app's `turns` (`AppCtx::turns`) before it has finished, so changes
/// sent one after another land in that order. The window's data patches go this way: each spawned alone, two quick
/// changes to one value could land the older last and undo the newer (2026-12-07, the screen saver's choices). Each
/// takes a turn and runs on a task of its own once it's its turn; one dropped with its runtime before its turn is
/// passed over (2026-12-07: one task running them all ended with a test's runtime, and nothing given after ran).
pub fn spawn_ordered<F>(turns: Arc<OrderedTurns>, future: F)
where
    F: Future<Output = ()> + Send + 'static,
{
    let at = turns.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    let turn = Turn { turns, at, done: false };
    #[cfg(any(test, feature = "test-support"))]
    let future = settle::counted(future);
    runtime().spawn(async move {
        // (The whole turn, not its fields: it's dropped with the work, and gives up its turn if the work never runs)
        let mut turn = turn;
        loop {
            let moved = turn.turns.moved.notified();
            tokio::pin!(moved);
            moved.as_mut().enable();
            if turn.turns.turn.load(std::sync::atomic::Ordering::SeqCst) == turn.at {
                break;
            }
            moved.await;
        }
        future.await;
        turn.done = true;
    });
}

/// Runs blocking work on the runtime's threads for it.
pub fn spawn_blocking<F, R>(work: F) -> tokio::task::JoinHandle<R>
where
    F: FnOnce() -> R + Send + 'static,
    R: Send + 'static,
{
    #[cfg(any(test, feature = "test-support"))]
    let work = settle::counted_blocking(work);
    runtime().spawn_blocking(work)
}

/// Runs `future` to its end on a thread that isn't the runtime's own.
pub fn block_on<F: Future>(future: F) -> F::Output {
    runtime().block_on(future)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// An event a test host was sent: its name, payload, and the window left out.
    pub(crate) type SentEvent = (String, Value, Option<String>);

    /// A host for tests: records the events sent and does nothing else.
    #[derive(Default, Clone)]
    pub(crate) struct TestHost {
        pub events: Arc<Mutex<Vec<SentEvent>>>,
        /// The file its open dialog answers with (None: cancelled).
        pub picked: Arc<Mutex<Option<PathBuf>>>,
        /// The file its save dialog answers with (None: cancelled).
        pub save_to: Arc<Mutex<Option<PathBuf>>>,
    }

    impl Host for TestHost {
        fn emit(&self, event: &str, payload: &Value, except: Option<&str>) {
            self.events.lock().unwrap().push((
                event.to_string(),
                payload.clone(),
                except.map(String::from),
            ));
        }
        fn version(&self) -> String {
            String::from("2.0.0")
        }
        fn set_title(&self, _window: &str, _title: &str) {}
        fn update_key(&self) -> Option<String> {
            None
        }
        fn pick_folders(&self, _many: bool) -> BoxFuture<'_, Option<Vec<PathBuf>>> {
            Box::pin(async { None })
        }
        fn save_file(
            &self,
            _name: String,
            _filter: (String, Vec<String>),
        ) -> BoxFuture<'_, Option<PathBuf>> {
            let chosen = self.save_to.lock().unwrap().clone();
            Box::pin(async move { chosen })
        }
        fn pick_file(&self, _title: String, _filter: (String, Vec<String>)) -> BoxFuture<'_, Option<PathBuf>> {
            let picked = self.picked.lock().unwrap().clone();
            Box::pin(async move { picked })
        }
        fn reveal(&self, _path: &std::path::Path) -> Result<(), String> {
            Ok(())
        }
        fn notify(&self, _title: &str, _body: &str) {}
        fn check_update(&self) -> BoxFuture<'_, Result<Option<AppUpdate>, String>> {
            Box::pin(async { Ok(None) })
        }
        fn install_update(&self) -> BoxFuture<'_, Result<Installed, String>> {
            Box::pin(async { Ok(Installed::Nothing) })
        }
        fn exit(&self, _code: i32) {}
    }

    /// An app context with every service's state, keeping its files in `data_dir`.
    pub(crate) fn test_app(data_dir: &std::path::Path) -> (AppCtx, TestHost) {
        let host = TestHost::default();
        let app =
            with_app_states(AppCtx::builder()).build(Ok(data_dir.to_path_buf()), host.clone());
        (app, host)
    }

    /// Work given to `spawn_ordered` finishes in the order it was given, however long each takes: the first here
    /// can't end until the others were given, and they still wait for it.
    #[test]
    fn ordered_work_finishes_in_the_order_given() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = test_app(dir.path());
        let done = Arc::new(Mutex::new(Vec::new()));
        let (tell, finished) = std::sync::mpsc::channel();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let mut held = Some(held);
        for i in 0..3 {
            let (done, tell, held) = (done.clone(), tell.clone(), held.take());
            spawn_ordered(app.turns(), async move {
                if let Some(held) = held {
                    let _ = tokio::task::spawn_blocking(move || held.recv()).await;
                }
                done.lock().unwrap().push(i);
                let _ = tell.send(());
            });
        }
        assert!(done.lock().unwrap().is_empty(), "nothing ends before the first does");
        drop(release);
        for _ in 0..3 {
            finished.recv_timeout(std::time::Duration::from_secs(60)).unwrap();
        }
        assert_eq!(*done.lock().unwrap(), [0, 1, 2]);
    }

    /// Work given after the runtime that ran earlier work has ended still runs (2026-12-07: the one task running
    /// them all ended with a test's runtime, and every later test's saves never ran).
    #[test]
    fn ordered_work_still_runs_after_an_earlier_runtime_ends() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = test_app(dir.path());
        // Work that never ends on its own, on a runtime that ends while it waits or runs
        {
            let first = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
            first.block_on(async {
                spawn_ordered(app.turns(), std::future::pending::<()>());
                tokio::task::yield_now().await;
            });
        }
        // Work given after still runs
        let (tell, finished) = std::sync::mpsc::channel();
        let second = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        second.block_on(async move {
            spawn_ordered(app.turns(), async move {
                let _ = tell.send("after");
            });
        });
        assert_eq!(finished.recv_timeout(std::time::Duration::from_secs(60)).unwrap(), "after");
    }

    /// One app's work waiting its turn never holds up another app's (2026-12-09: the turns were the whole
    /// process's, so a test's patches waited behind every other test's and its checks failed beside them on CI).
    #[test]
    fn one_apps_ordered_work_never_waits_for_anothers() {
        let dirs = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let ((first, _), (second, _)) = (test_app(dirs.0.path()), test_app(dirs.1.path()));
        let (release, held) = std::sync::mpsc::channel::<()>();
        spawn_ordered(first.turns(), async move {
            let _ = tokio::task::spawn_blocking(move || held.recv()).await;
        });
        let (tell, told) = std::sync::mpsc::channel();
        spawn_ordered(second.turns(), async move {
            let _ = tell.send(());
        });
        // (Received while the first app's work still holds its turn, whatever the computer's speed; the limit only
        // ends a test that would otherwise wait forever)
        let ran = told.recv_timeout(std::time::Duration::from_secs(60));
        drop(release);
        assert!(ran.is_ok(), "the second app's work ran while the first's held its turn");
    }

    #[test]
    fn each_state_is_found_by_its_type_and_a_missing_one_is_none() {
        let app = AppCtx::builder()
            .manage(5u32)
            .manage(String::from("text"))
            .build(Err(String::from("no folder")), TestHost::default());
        assert_eq!(*app.state::<u32>(), 5);
        assert_eq!(app.state::<String>(), "text");
        assert!(app.try_state::<i64>().is_none());
        assert_eq!(app.data_dir(), Err(String::from("no folder")));
    }

    #[test]
    fn background_work_runs_from_a_thread_outside_any_runtime() {
        let result = std::thread::spawn(|| block_on(async { spawn(async { 7 }).await.unwrap() }))
            .join()
            .unwrap();
        assert_eq!(result, 7);
    }
}
