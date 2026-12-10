//! The native Files (the Hybrid Native UI Plan's Phase 3): every file of the open project as a tree, opened in tabs
//! in Fabric UI's code editor, highlighted by the services, saved with the hash it was read with, and searched. It
//! keeps the web Files' project data, `_explorer` (open tabs, the one shown, folders open) and `_fileDrafts`
//! (changes not saved: `{text, saved, hash}` by path), so the two apps hand a project's files between them.

use fabric_ui::widgets::code_editor::{CodeEditor, EditorEvent, Selection as Caret};
use fabric_ui::{Direction, Rect, Ui, vec2};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

#[path = "files_ai.rs"]
mod ai_write;
#[path = "files_assist.rs"]
mod assist;
#[path = "files_find.rs"]
mod find;
#[path = "files_panes.rs"]
mod panes;
#[path = "files_markdown.rs"]
pub mod markdown;
#[path = "files_media.rs"]
pub mod media;
#[path = "files_preview.rs"]
pub mod preview;
#[path = "files_sound.rs"]
pub mod sound;
#[path = "files_video.rs"]
pub mod video;
use ai_write::AiModel;

/// How long typing pauses before drafts are kept in the project's data, as the web Files waits.
const DRAFT_DELAY: Duration = Duration::from_millis(400);
/// The side pane's width: the tree.
const SIDE_W: f32 = 280.0;
/// Text this large or larger is shown read-only, as the web editor does.
const READ_ONLY_AT: usize = 5 * 1024 * 1024;

/// A folder's entry, as `explorer_list` gives it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub dir: bool,
    pub ignored: bool,
}

/// A file open in a tab.
pub struct Tab {
    pub path: String,
    pub editor: Option<CodeEditor>,
    /// The file's text as it was read or last saved, to tell changes by, and for Revert.
    pub saved: String,
    /// The file's hash when it was read, which a save must still match.
    pub hash: String,
    /// "crlf" when the file's lines end so, kept on save.
    pub eol: String,
    pub dirty: bool,
    /// Why the file can't be shown as text, when it can't.
    pub not_text: Option<String>,
    /// The file changed on disk since it was read, and a save was refused.
    pub conflict: bool,
    /// Its language server's state (`lsp_open`'s answer), when its project has one for the file.
    pub lsp: Option<Value>,
    highlighting: bool,
    /// An image file's preview.
    pub image: Option<preview::Preview>,
    /// A markdown file, SVG or Web UI icon shown drawn (Preview) rather than as text (Raw).
    pub previewing: bool,
    drawing: Option<preview::Drawing>,
}

/// A range in a file, in UTF-16 units as the services count, as a match, a definition or a diagnostic has.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub path: String,
    pub line: usize,
    pub ch: usize,
    pub end_line: usize,
    pub end_ch: usize,
    /// What's there, for a list: the line's text, or a diagnostic's message.
    pub text: String,
}

impl Place {
    fn from_value(value: &Value, path: &str) -> Place {
        let number = |name: &str| value[name].as_u64().unwrap_or(0) as usize;
        Place {
            path: value["path"].as_str().unwrap_or(path).to_string(),
            line: number("line"),
            ch: number("ch"),
            end_line: value["endLine"]
                .as_u64()
                .map(|line| line as usize)
                .unwrap_or(number("line")),
            end_ch: number("endCh"),
            text: value["message"].as_str().unwrap_or_default().to_string(),
        }
    }
}

/// The most places a search result marks in its file.
const MOST_FOUND_MARKS: usize = 2000;

/// Where `found` is in `lines`, the match `chosen` first (so it's the one scrolled to), at most `MOST_FOUND_MARKS`.
pub fn found_marks(lines: &[String], found: &fabric_ui::widgets::Found, chosen: (fabric_ui::widgets::code_editor::Pos, fabric_ui::widgets::code_editor::Pos)) -> Vec<(fabric_ui::widgets::code_editor::Pos, fabric_ui::widgets::code_editor::Pos)> {
    let mut marks = vec![chosen];
    for (n, line) in lines.iter().enumerate() {
        for r in found.ranges_in(line) {
            if marks.len() >= MOST_FOUND_MARKS {
                return marks;
            }
            let place = (fabric_ui::widgets::code_editor::Pos { line: n, ch: r.start }, fabric_ui::widgets::code_editor::Pos { line: n, ch: r.end });
            if place != chosen {
                marks.push(place);
            }
        }
    }
    marks
}

/// A file or folder being dragged to another folder in the tree.
struct Moving(String);

/// What the tree's chosen entry is being given: a new file or folder in it, a new name, or the trash.
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    NewFile(String),
    NewFolder(String),
    Rename(String),
    Delete(String),
}

#[derive(Debug)]
enum Incoming {
    /// The file's symbols, from its language server.
    Symbols { path: String, result: Result<Value, String> },
    /// The file's formatting edits.
    Formatted { path: String, result: Result<Value, String> },
    /// The clipboard's text, for Paste in the editor's menu.
    Paste { path: String, result: Result<Value, String> },
    Listed {
        dir: String,
        entries: Vec<Entry>,
    },
    Read {
        path: String,
        value: Result<Value, String>,
    },
    Saved {
        path: String,
        text: String,
        hash: String,
    },
    Conflict {
        path: String,
    },
    /// A save failed for a reason other than the file changing on disk.
    SaveFailed {
        path: String,
        err: String,
    },
    /// The trust patch's own answer: what waited for the project to be trusted runs on Ok, and is dropped on Err.
    Trusted(Result<(), String>),
    Tokens {
        path: String,
        from: usize,
        lines: Vec<Vec<(u32, u16)>>,
    },
    /// A file action went through: the folders whose listing changed.
    Changed {
        note: String,
        dirs: Vec<String>,
    },
    Failed(String),
    /// `path` went to the trash: its tabs, and those of files inside it, close with their changes.
    Deleted {
        path: String,
        note: String,
        dirs: Vec<String>,
    },
    /// The files the name filter `text` found.
    FoundNames {
        text: String,
        paths: Vec<String>,
    },
    /// Git's marks for the tree.
    Marks(BTreeMap<String, char>),
    /// A file or folder moved or was renamed: the tabs closed for it, open again where they are now.
    Moved {
        from: String,
        to: String,
        tabs: Vec<String>,
        active: Option<String>,
    },
    /// A move was refused: the tabs closed for it open again where they were.
    NotMoved {
        err: String,
        tabs: Vec<String>,
        active: Option<String>,
    },
    /// A script started: its path, and whether it waits in the queue.
    Started {
        path: String,
        queued: bool,
    },
    /// A script can't run until the project is trusted.
    NeedsTrust {
        path: String,
        reason: String,
    },
    /// A script refused in a protected environment: its `run_script` request, asked about, then sent confirmed.
    Protected(Value, String),
    /// A file's language server: running with its features, or why not.
    Lsp {
        path: String,
        status: Value,
    },
    LspReopen {
        path: String,
    },
    /// A language server's errors and warnings for a file of a project.
    Diagnostics {
        root: String,
        path: String,
        list: Vec<Value>,
    },
    /// A rename's edits, by file: `[{line, ch, endLine, endCh, text}]`.
    RenameEdits {
        files: Map<String, Value>,
    },
    /// Where a definition or the references are.
    Locations {
        kind: String,
        list: Vec<Place>,
    },
    /// An image file, decoded to preview, or why it couldn't be.
    Decoded {
        path: String,
        result: Result<fabric_ui::images::DecodedImage, String>,
    },
    /// Word wrap's switch reached the app's data.
    WrapSaved,
    /// A language server's help (completions, hover, signature help) for a place in a file.
    Help {
        path: String,
        at: fabric_ui::widgets::code_editor::Pos,
        help: assist::Help,
    },
    /// The AI providers' models, as `ai_settings` gave them.
    AiModels(Result<Vec<AiModel>, String>),
    /// A draft Write with AI asked for, or why there isn't one.
    Written {
        id: String,
        result: Result<String, String>,
    },
    Wake,
}

/// Work for the highlighter, sent in order: edits must reach it in the order they were made.
#[derive(Debug)]
enum Highlight {
    /// Opens the file with its language server, when its project has one for it.
    LspOpen {
        path: String,
        text: String,
    },
    /// The lines an edit replaced, for the language server, as for the highlighter.
    LspChange {
        path: String,
        from: usize,
        to: usize,
        lines: Vec<String>,
    },
    LspSaved {
        path: String,
    },
    LspClose {
        path: String,
    },
    Open {
        path: String,
        text: String,
    },
    Edit {
        path: String,
        from: usize,
        to: usize,
        lines: Vec<String>,
    },
    Lines {
        path: String,
        from: usize,
        to: usize,
    },
    Close {
        path: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Tree,
    /// The language servers' errors and warnings, in every file.
    Problems,
    /// Where a symbol is used, as Find References found.
    References,
}

/// How tall Problems and References are, under the file.
const IDE_H: f32 = 200.0;
/// How long the name filter waits for typing to pause.
const FILTER_DELAY: Duration = Duration::from_millis(200);

/// Git's marks for the tree from `git status` lines of each repo (its folder in the project, and the line): `A` for
/// new, `D` for deleted, `M` for changed, and `M` on every folder above a change that has none of its own.
pub fn marks_of(lines: &[(String, String)]) -> BTreeMap<String, char> {
    let mut marks = BTreeMap::new();
    for (repo, line) in lines {
        let Some(code) = line.get(..2) else { continue };
        let Some(file) = line.get(3..) else { continue };
        let mut file = file.trim().trim_matches('"').to_string();
        if let Some((_, to)) = file.split_once(" -> ") {
            file = to.to_string();
        }
        let file = file.trim_end_matches('/');
        if file.is_empty() {
            continue;
        }
        let path = if repo.is_empty() { file.to_string() } else { format!("{repo}/{file}") };
        let mark = if code.contains('?') || code.contains('A') {
            'A'
        } else if code.contains('D') {
            'D'
        } else {
            'M'
        };
        let mut dir = parent_of(&path);
        marks.insert(path, mark);
        while !dir.is_empty() {
            marks.entry(dir.clone()).or_insert('M');
            dir = parent_of(&dir);
        }
    }
    marks
}

/// How many times the window has come into focus: Files lists its folders again each time (as the web app did),
/// for what changed outside Task Proxy meanwhile.
static FOCUSED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Says the window came into focus (the windows call it).
pub fn window_focused() {
    FOCUSED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
}

/// A row of the Files tree as drawn: its path, widget, whether it's a folder and open, and how deep.
#[derive(Clone, Debug)]
struct TreeKeyRow {
    path: String,
    id: fabric_ui::Id,
    dir: bool,
    open: bool,
    depth: usize,
}

pub struct Files {
    /// The event listener `new` added, removed when this is dropped (each remote screen makes its own).
    listener: u64,
    /// HTML previews, in isolated web views.
    pub sites: crate::site_view::Sites,
    /// The sound or video file played (the Git Controller has one too).
    pub media: media::Media,
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    highlight: Highlighter,
    /// The project the files are of: a project opened since starts everything again.
    pub project: Option<String>,
    pub folders: BTreeMap<String, Vec<Entry>>,
    pub expanded: BTreeSet<String>,
    /// The chosen entry is scrolled into sight once its row is drawn (a tab shown: its file).
    reveal: bool,
    /// The tree's rows drawn this frame, in order, and the one with focus, for its keys (`tree_keys`).
    tree_rows: Vec<TreeKeyRow>,
    tree_focus: Option<usize>,
    /// The editor's find, go to line and symbols bar, and its shortcuts' state.
    pub find: find::Find,
    /// The file panel's panes (split views), and the route of the one with focus.
    pub panes: panes::Node,
    pub focus: Vec<u8>,
    /// A file shown in two panes has one editor and a view of it for each (its carets and scrolling): the views put
    /// aside by pane route and path, and the pane whose view each file's editor shows now.
    views: HashMap<(Vec<u8>, String), fabric_ui::widgets::EditorView>,
    view_holder: HashMap<String, Vec<u8>>,
    /// The window's focus count last seen (`FOCUSED`; MAX before the first look).
    focus_seen: u64,
    pub hide_ignored: bool,
    /// The name filter ("Find files by name"), when it was last changed, and the files it found (None: the tree).
    pub filter: String,
    filter_changed: Option<Instant>,
    pub named: Option<Vec<String>>,
    /// Git's marks for the tree, by path: `M` changed, `A` new, `D` deleted (folders holding a change are `M`).
    pub marks: BTreeMap<String, char>,
    pub tabs: Vec<Tab>,
    pub active: Option<usize>,
    pub side: Side,
    pub chosen: Option<String>,
    pub action: Option<Action>,
    pub name: String,
    /// Search asked for from here (its button, or the editor's selection with the shortcut): the text to search, for
    /// the shell's Search to open with All Files.
    pub open_search: Option<String>,
    /// Drafts of files not open, kept as the project has them.
    drafts: Map<String, Value>,
    /// When the drafts and open tabs last changed, to keep them once typing pauses.
    unsynced: Option<Instant>,
    pub note: Option<String>,
    /// A search match to choose in its file once the file is open.
    pending_place: Option<Place>,
    /// What that search match found, marked in its file (the match first, every other place it is too).
    pending_found: Option<fabric_ui::widgets::Found>,
    /// The file `_explorer` last named as shown, to tell when another screen chose one, as the Git Controller's
    /// Open in Files does.
    seen_active: String,
    /// Scripts' parameter values by path, as `_explorer.params` keeps them.
    pub params: Map<String, Value>,
    /// The command shown with the script's full path, rather than from the project's folder.
    pub full_path: bool,
    /// A script to run once its changes are saved.
    run_after_save: Option<String>,
    /// A script that started, for the window to show in Terminals.
    pub started: Option<String>,
    /// A script that can't run until the project is trusted, which the user is asked to do.
    pub trust: Option<String>,
    /// A script run waiting for the protected environment's question.
    pub confirm: crate::protect::Confirm<Value>,
    /// A script to run once the project is trusted.
    run_after_trust: Option<String>,
    /// The open project's files' errors and warnings, by path, as the language servers said them, each with its
    /// severity before its message (`severity\u{1}message`).
    pub problems: BTreeMap<String, Vec<Place>>,
    pub references: Vec<Place>,
    /// Places gone from with Go to Definition, for Alt+Left, and those come back from, for Alt+Right.
    pub back: Vec<Place>,
    pub forward: Vec<Place>,
    /// The new name typed for Rename Symbol, while it is asked for.
    pub renaming: Option<String>,
    /// A rename's edits waiting for their files to be read, by path.
    pending_edits: Map<String, Value>,
    /// Write with AI: what was asked, the model, and the request being written.
    pub ai: ai_write::AiState,
    /// A file whose language server waits for the project to be trusted, which the user is asked to do.
    pub lsp_trust: Option<String>,
    /// A file whose language server starts once the project is trusted.
    lsp_after_trust: Option<String>,
    /// Languages was asked for, for the window to show (the web Tools' Plugins, where language packs are installed).
    pub open_languages: bool,
    /// Images given to the context that closed tabs showed, to free with the next frame.
    unused_textures: Vec<fabric_ui::TextureId>,
    /// Word wrap as just switched, until the app's data (`app-editor-wrap`) has it.
    wrap_switched: Option<bool>,
    /// Completions to ask for once typing pauses: the file, and when.
    complete_after: Option<(String, Instant)>,
    /// The script shown's parameters, for its path and its text's revision: read again only when either changes
    /// (they were read from the whole text, copied, every frame).
    script_params: Option<(String, u64, Vec<crate::script::Param>)>,
}

fn parent_of(path: &str) -> String {
    path.rsplit_once('/')
        .map(|(dir, _)| dir.to_string())
        .unwrap_or_default()
}

fn join(dir: &str, name: &str) -> String {
    if dir.is_empty() {
        name.to_string()
    } else {
        format!("{dir}/{name}")
    }
}

/// Sends work to the highlighter and language servers, each job in its turn after the ones sent before it.
struct Highlighter {
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    turns: Arc<taskproxy::app::OrderedTurns>,
}

impl Highlighter {
    /// Runs `job` once the jobs sent before it have finished.
    fn send(&self, job: Highlight) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn_ordered(self.turns.clone(), highlight_job(app, inbox, wake, job));
    }
}

/// Asks the services for one highlighter or language server job, and puts what comes back in the inbox.
async fn highlight_job(
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    job: Highlight,
) {
    let (name, args) = match &job {
        Highlight::Open { path, text } => (
            "highlight_open",
            json!({ "docId": path, "path": path, "text": text }),
        ),
        Highlight::Edit {
            path,
            from,
            to,
            lines,
        } => (
            "highlight_edit",
            json!({ "docId": path, "fromLine": from, "toLine": to, "lines": lines }),
        ),
        Highlight::Lines { path, from, to } => (
            "highlight_lines",
            json!({ "docId": path, "from": from, "to": to }),
        ),
        Highlight::Close { path } => ("highlight_close", json!({ "docId": path })),
        Highlight::LspOpen { path, text } => {
            ("lsp_open", json!({ "path": path, "text": text }))
        }
        Highlight::LspChange {
            path,
            from,
            to,
            lines,
        } => (
            "lsp_change",
            json!({ "path": path, "fromLine": from, "toLine": to, "lines": lines }),
        ),
        Highlight::LspSaved { path } => ("lsp_saved", json!({ "path": path })),
        Highlight::LspClose { path } => ("lsp_close", json!({ "path": path })),
    };
    let result = match Args::new(args) {
        Ok(args) => {
            taskproxy::commands::from_window(&app, crate::host::WINDOW, name, args)
                .await
        }
        Err(err) => Err(err),
    };
    let result = match (&job, result) {
        // The server said what it can do, or why it isn't running.
        (Highlight::LspOpen { path, .. }, Ok(status)) => {
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Lsp {
                    path: path.clone(),
                    status,
                });
            }
            wake();
            return;
        }
        // An edit the server's copy couldn't take: the file is opened again whole.
        (Highlight::LspChange { path, .. }, Ok(Value::Bool(false))) => {
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::LspReopen { path: path.clone() });
            }
            wake();
            return;
        }
        (_, result) => result,
    };
    if let (Highlight::Lines { path, from, .. }, Ok(Value::Array(lines))) =
        (&job, result)
    {
        let lines = lines
            .iter()
            .map(|line| {
                line.as_array()
                    .map(|tokens| {
                        tokens
                            .iter()
                            .map(|token| {
                                let length = token[0].as_u64().unwrap_or(0) as u32;
                                let class =
                                    fabric_ui::widgets::code_editor::code_class(
                                        token[1].as_str().unwrap_or(""),
                                    );
                                (length, class)
                            })
                            .collect()
                    })
                    .unwrap_or_default()
            })
            .collect();
        if let Ok(mut inbox) = inbox.lock() {
            inbox.push(Incoming::Tokens {
                path: path.clone(),
                from: *from,
                lines,
            });
        }
        wake();
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
    }
}

#[cfg(test)]
impl Files {
    /// A tab with `text` in its editor, as an opened file has, for tests.
    pub(crate) fn open_tab_for_test(&mut self, path: &str, text: &str) {
        self.tabs.push(Tab {
            path: path.to_string(),
            editor: Some(CodeEditor::new(text)),
            saved: text.to_string(),
            hash: String::new(),
            eol: String::from("lf"),
            dirty: false,
            not_text: None,
            conflict: false,
            lsp: None,
            highlighting: false,
            image: None,
            previewing: false,
            drawing: None,
        });
    }
}

impl Files {
    pub fn new(app: AppCtx, wake: Arc<dyn Fn() + Send + Sync>) -> Files {
        let inbox: Arc<Mutex<Vec<Incoming>>> = Arc::default();
        // Each job runs in its turn on Files' own turns, so each edit reaches the highlighter after the ones before
        // it, and each is a piece of work of its own (2026-12-09: one task taking jobs for as long as Files lived was
        // counted as going all that time, so a test holding Files or the Shell could never settle).
        let highlight = Highlighter {
            app: app.clone(),
            inbox: inbox.clone(),
            wake: wake.clone(),
            turns: Arc::default(),
        };
        let listener = {
            // A language server's errors and warnings, for the open project's files.
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                if event != "lsp-diagnostics" {
                    return;
                }
                if let Ok(mut inbox) = inbox.lock() {
                    inbox.push(Incoming::Diagnostics {
                        root: payload["root"]
                            .as_str()
                            .unwrap_or_default()
                            .replace('\\', "/"),
                        path: payload["path"].as_str().unwrap_or_default().to_string(),
                        list: payload["diagnostics"]
                            .as_array()
                            .cloned()
                            .unwrap_or_default(),
                    });
                }
                wake();
            })
        };
        Files {
            listener,
            sites: crate::site_view::Sites::default(),
            media: media::Media::new(app.clone(), wake.clone()),
            app,
            inbox,
            wake,
            highlight,
            project: None,
            folders: BTreeMap::new(),
            expanded: BTreeSet::new(),
            reveal: false,
            tree_rows: Vec::new(),
            tree_focus: None,
            find: find::Find::default(),
            panes: panes::Node::default(),
            focus: Vec::new(),
            views: HashMap::new(),
            view_holder: HashMap::new(),
            focus_seen: u64::MAX,
            hide_ignored: false,
            filter: String::new(),
            filter_changed: None,
            named: None,
            marks: BTreeMap::new(),
            tabs: Vec::new(),
            active: None,
            side: Side::Tree,
            chosen: None,
            action: None,
            name: String::new(),
            open_search: None,
            drafts: Map::new(),
            unsynced: None,
            note: None,
            pending_place: None,
            pending_found: None,
            seen_active: String::new(),
            params: Map::new(),
            full_path: false,
            run_after_save: None,
            started: None,
            trust: None,
            confirm: crate::protect::Confirm::default(),
            run_after_trust: None,
            problems: BTreeMap::new(),
            references: Vec::new(),
            back: Vec::new(),
            forward: Vec::new(),
            renaming: None,
            pending_edits: Map::new(),
            ai: ai_write::AiState::default(),
            lsp_trust: None,
            lsp_after_trust: None,
            open_languages: false,
            unused_textures: Vec::new(),
            wrap_switched: None,
            complete_after: None,
            script_params: None,
        }
    }

    fn call(
        &self,
        name: &str,
        args: Value,
        then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static,
    ) {
        let (app, inbox, wake, name) = (
            self.app.clone(),
            self.inbox.clone(),
            self.wake.clone(),
            name.to_string(),
        );
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => {
                    taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await
                }
                Err(err) => Err(err),
            };
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(then(result));
            }
            wake();
        });
    }

    /// Reads git's marks for the tree, from every repo in the project (as the web Files does).
    fn read_marks(&self) {
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            let ask = |name: &'static str, args: Value| {
                let app = app.clone();
                async move {
                    let args = Args::new(args)?;
                    taskproxy::commands::from_window(&app, crate::host::WINDOW, name, args).await
                }
            };
            let Ok(repos) = ask("get_git_repos", json!({})).await else { return };
            let mut lines = Vec::new();
            for repo in repos.as_array().cloned().unwrap_or_default() {
                let repo = repo.as_str().unwrap_or_default().replace('\\', "/");
                if let Ok(changes) = ask("get_git_changes", json!({ "path": repo })).await {
                    for line in changes.as_array().cloned().unwrap_or_default() {
                        lines.push((repo.clone(), line.as_str().unwrap_or_default().to_string()));
                    }
                }
            }
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Marks(marks_of(&lines)));
            }
            wake();
        });
    }

    /// Asks for the files the name filter finds once typing pauses, as the web Files does: `*text*` unless it has
    /// its own wildcards.
    fn filter_when_due(&mut self) {
        let Some(changed) = self.filter_changed else { return };
        if changed.elapsed() < FILTER_DELAY {
            return;
        }
        self.filter_changed = None;
        let text = self.filter.trim().to_string();
        if text.is_empty() {
            self.named = None;
            return;
        }
        let pattern = if text.contains(['*', '?']) { text.clone() } else { format!("*{text}*") };
        self.call("search_project_files", json!({ "filter": pattern, "display": "" }), move |result| match result {
            Ok(found) => {
                let mut paths: Vec<String> = found
                    .as_array()
                    .cloned()
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|item| item["value"].as_str().or(item["id"].as_str()).or(item.as_str()).map(|p| p.replace('\\', "/")))
                    .collect();
                paths.sort();
                Incoming::FoundNames { text, paths }
            }
            Err(err) => Incoming::Failed(err),
        });
    }

    /// A terminal in Terminals, started in `folder` of the project and left open for commands.
    pub fn terminal_here(&mut self, folder: &str) {
        let name = format!("Terminal: {}", if folder.is_empty() { "." } else { folder });
        let folder = if folder.is_empty() { "." } else { folder };
        let script = format!("$ErrorActionPreference = 'Stop'\nSet-Location -LiteralPath {}\n$Host.EnterNestedPrompt()", taskproxy::common::powershell_quoted(folder));
        let request = json!({ "terminalId": name, "scriptContent": script, "args": [], "inSeparateWindow": false, "queue": false, "isPageScript": false });
        let path = name.clone();
        self.call("run_script", request, move |result| match result {
            Ok(_) => Incoming::Started { path, queued: false },
            Err(err) => Incoming::Failed(err),
        });
    }

    /// Copies `path`'s path (relative to the project).
    fn copy_path(&mut self, path: &str) {
        let path = if path.is_empty() { String::from(".") } else { path.to_string() };
        let copied = path.clone();
        self.call("copy_text", json!({ "text": path }), move |result| match result {
            Ok(_) => Incoming::Changed { note: format!("Copied {copied}'s path."), dirs: Vec::new() },
            Err(err) => Incoming::Failed(err),
        });
    }

    /// The tree's menu for `path` (a folder when `dir`; the project's top folder when empty), as the web one has it.
    fn tree_menu(&mut self, ui: &mut Ui, path: &str, dir: bool) {
        let folder = if dir { path.to_string() } else { parent_of(path) };
        if ui.menu_item("New File").clicked() {
            self.action = Some(Action::NewFile(folder.clone()));
            self.name.clear();
        }
        if ui.menu_item("New Folder").clicked() {
            self.action = Some(Action::NewFolder(folder.clone()));
            self.name.clear();
        }
        if !path.is_empty() {
            if ui.menu_item("Rename").clicked() {
                self.name = path.rsplit('/').next().unwrap_or_default().to_string();
                self.action = Some(Action::Rename(path.to_string()));
            }
            if ui.menu_item("Delete").clicked() {
                self.action = Some(Action::Delete(path.to_string()));
            }
        }
        if ui.menu_item("Copy Path").clicked() {
            self.copy_path(path);
        }
        if ui.menu_item("Reveal in File Manager").clicked() {
            self.call("explorer_reveal", json!({ "path": path }), |result| match result {
                Ok(_) => Incoming::Wake,
                Err(err) => Incoming::Failed(err),
            });
        }
        if ui.menu_item("Open Terminal Here").clicked() {
            self.terminal_here(&folder);
        }
        // (For a team that works in VS Code: the project there, at this file)
        if !crate::remote_screens::is_remote() && ui.menu_item("Open in VS Code").clicked() {
            let args = if dir { json!({ "tool": "vscode" }) } else { json!({ "tool": "vscode", "file": path }) };
            self.call("open_in_tool", args, |result| match result {
                Ok(_) => Incoming::Wake,
                Err(err) => Incoming::Failed(err),
            });
        }
    }

    /// Wakes the window after `delay`, for a draft to keep or a search to run once typing pauses.
    fn wake_after(&self, delay: Duration) {
        let (inbox, wake) = (self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn(async move {
            tokio::time::sleep(delay).await;
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Wake);
            }
            wake();
        });
    }

    fn list(&self, dir: &str) {
        let dir = dir.to_string();
        self.call(
            "explorer_list",
            json!({ "dir": dir }),
            move |result| match result {
                Ok(Value::Array(list)) => Incoming::Listed {
                    entries: list
                        .iter()
                        .filter_map(|entry| {
                            let name = entry["name"].as_str()?.to_string();
                            Some(Entry {
                                path: join(&dir, &name),
                                name,
                                dir: entry["dir"].as_bool().unwrap_or(false),
                                ignored: entry["ignored"].as_bool().unwrap_or(false),
                            })
                        })
                        .collect(),
                    dir,
                },
                Ok(_) => Incoming::Listed {
                    dir,
                    entries: Vec::new(),
                },
                Err(err) => Incoming::Failed(err),
            },
        );
    }

    /// Starts again for the project open now, with its open tabs and drafts as its data keeps them.
    fn load_project(&mut self) {
        let Some((id, explorer)) = taskproxy::shell_view::project_value(&self.app, "_explorer")
        else {
            if self.project.is_some() {
                let unused = self.shown_textures();
                *self = Files::new(self.app.clone(), self.wake.clone());
                self.unused_textures = unused;
            }
            return;
        };
        if self.project.as_deref() == Some(id.as_str()) {
            return;
        }
        let unused = self.shown_textures();
        self.unused_textures = unused;
        for tab in std::mem::take(&mut self.tabs) {
            self.highlight.send(Highlight::LspClose {
                path: tab.path.clone(),
            });
            self.highlight.send(Highlight::Close { path: tab.path });
        }
        // (Nothing of the project left goes on playing)
        self.media.stop();
        self.project = Some(id);
        self.folders.clear();
        self.expanded = explorer["expanded"]
            .as_array()
            .map(|dirs| {
                dirs.iter()
                    .filter_map(|dir| dir.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        self.params = explorer["params"].as_object().cloned().unwrap_or_default();
        self.drafts = taskproxy::shell_view::project_value(&self.app, "_fileDrafts")
            .and_then(|(_, drafts)| drafts.as_object().cloned())
            .unwrap_or_default();
        self.active = None;
        self.list("");
        for dir in self.expanded.clone() {
            self.list(&dir);
        }
        self.read_marks();
        let active = explorer["active"].as_str().unwrap_or_default().to_string();
        self.seen_active = active.clone();
        self.restore_panes(&explorer["panes"]);
        for path in explorer["open"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            self.open_tab(path, path == active);
        }
    }

    /// Opens `path` in a tab, or shows its tab when it is open already, and shows it in the tree.
    pub fn open(&mut self, path: &str) {
        self.open_tab(path, true);
        self.reveal(path);
        self.unsynced = Some(Instant::now());
    }

    /// Chooses `path` in the tree, opening the folders it's in and scrolling it into sight.
    fn reveal(&mut self, path: &str) {
        self.chosen = Some(path.to_string());
        let mut folder = parent_of(path);
        while !folder.is_empty() {
            if self.expanded.insert(folder.clone()) && !self.folders.contains_key(&folder) {
                self.list(&folder);
            }
            folder = parent_of(&folder);
        }
        self.reveal = true;
    }

    fn open_tab(&mut self, path: &str, show: bool) {
        if let Some(at) = self.tabs.iter().position(|tab| tab.path == path) {
            if show {
                self.active = Some(at);
            }
            return;
        }
        self.tabs.push(Tab {
            path: path.to_string(),
            editor: None,
            saved: String::new(),
            hash: String::new(),
            eol: String::from("lf"),
            dirty: false,
            not_text: None,
            conflict: false,
            lsp: None,
            highlighting: false,
            image: None,
            previewing: false,
            drawing: None,
        });
        if show || self.active.is_none() {
            self.active = Some(self.tabs.len() - 1);
        }
        let path = path.to_string();
        self.call("explorer_read", json!({ "path": path }), move |value| {
            Incoming::Read { path, value }
        });
    }

    pub fn close(&mut self, at: usize) {
        if at >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(at);
        if self.media.shows(&tab.path) {
            self.media.stop();
        }
        if let Some(preview::Preview::Shown { texture, .. }) = tab.image {
            self.unused_textures.push(texture);
        }
        if let Some(texture) = tab.drawing.as_ref().and_then(preview::Drawing::texture) {
            self.unused_textures.push(texture);
        }
        // Changes not saved stay drafts, as in the web Files.
        if tab.dirty
            && let Some(editor) = &tab.editor
        {
            self.drafts.insert(
                tab.path.clone(),
                json!({ "text": editor.text(), "saved": tab.saved, "hash": tab.hash }),
            );
        }
        self.highlight.send(Highlight::LspClose {
            path: tab.path.clone(),
        });
        self.highlight.send(Highlight::Close { path: tab.path });
        self.active = match self.active {
            Some(active) if active > at => Some(active - 1),
            Some(active) if active == at => {
                (!self.tabs.is_empty()).then(|| at.min(self.tabs.len() - 1))
            }
            other => other,
        };
        self.unsynced = Some(Instant::now());
    }

    /// Opens the file another screen chose in `_explorer`, as the Git Controller's Open in Files does.
    fn follow_explorer(&mut self) {
        let Some((id, explorer)) = taskproxy::shell_view::project_value(&self.app, "_explorer")
        else {
            return;
        };
        if self.project.as_deref() != Some(id.as_str()) {
            return;
        }
        let active = explorer["active"].as_str().unwrap_or_default();
        if active == self.seen_active {
            return;
        }
        self.seen_active = active.to_string();
        if !active.is_empty() {
            self.open(active);
        }
    }

    /// Whether long lines wrap: the app's data's `app-editor-wrap`, shared with the web Files, on unless it's false.
    pub fn wrap(&self) -> bool {
        self.wrap_switched.unwrap_or_else(|| {
            taskproxy::shell_view::app_value(&self.app, "app-editor-wrap") != Value::Bool(false)
        })
    }

    /// Switches word wrap for every editor (`files.wordWrap`, Alt+Z unless rebound), in the web Files too.
    pub fn toggle_wrap(&mut self) {
        let on = !self.wrap();
        self.wrap_switched = Some(on);
        self.call(
            "patch_app_data",
            json!({ "patch": { "set": { "app-editor-wrap": on } }, "screen": "native-files" }),
            |result| match result {
                Ok(_) => Incoming::WrapSaved,
                Err(err) => Incoming::Failed(err),
            },
        );
    }

    /// The images the tabs show, and those waiting to be freed, to free.
    fn shown_textures(&mut self) -> Vec<fabric_ui::TextureId> {
        let mut all = std::mem::take(&mut self.unused_textures);
        all.extend(self.media.release());
        all.extend(self.tabs.iter().filter_map(|tab| match tab.image {
            Some(preview::Preview::Shown { texture, .. }) => Some(texture),
            _ => None,
        }));
        all.extend(self.tabs.iter().filter_map(|tab| tab.drawing.as_ref().and_then(preview::Drawing::texture)));
        all
    }

    fn tab_mut(&mut self, path: &str) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|tab| tab.path == path)
    }

    fn receive(&mut self, item: Incoming) {
        match item {
            Incoming::Listed { dir, entries } => {
                self.folders.insert(dir, entries);
            }
            Incoming::Read { path, value } => {
                // (The draft is forgotten only once it shows: taken first, a read that failed, wasn't text, or came after
                // its tab closed lost the changes kept, and the next keep wrote the loss to the project, 2026-12-09)
                let draft = self.drafts.get(&path).cloned();
                let Some(tab) = self.tab_mut(&path) else {
                    return;
                };
                let value = match value {
                    Ok(value) => value,
                    Err(err) => {
                        tab.not_text = Some(err);
                        return;
                    }
                };
                tab.hash = value["hash"].as_str().unwrap_or_default().to_string();
                tab.eol = value["eol"].as_str().unwrap_or("lf").to_string();
                // Sound and video are played, whatever their bytes happen to read as (as the web Files goes by name)
                if sound::plays_natively(&path) || preview::media_kind(&path).is_some() {
                    tab.not_text = Some(String::from("A sound or video file."));
                    return;
                }
                let Some(text) = value["text"].as_str() else {
                    if preview::is_image(&path) {
                        tab.image = Some(preview::Preview::Reading);
                        self.read_image(&path);
                    } else {
                        tab.not_text = Some(String::from(
                            "This file isn't text, so it can't be shown here.",
                        ));
                    }
                    return;
                };
                let text = text.replace("\r\n", "\n");
                tab.saved = text.clone();
                // Changes kept from before, as drafts are, show again.
                let shown = match &draft {
                    Some(draft) => {
                        if let Some(saved) = draft["saved"].as_str() {
                            tab.saved = saved.to_string();
                        }
                        if let Some(hash) = draft["hash"].as_str() {
                            tab.hash = hash.to_string();
                        }
                        draft["text"].as_str().unwrap_or(&text).to_string()
                    }
                    None => text,
                };
                let mut editor = CodeEditor::new(&shown);
                editor.label = format!("Contents of {path}");
                editor.read_only = shown.len() >= READ_ONLY_AT;
                tab.dirty = shown != tab.saved;
                tab.editor = Some(editor);
                tab.highlighting = true;
                self.highlight.send(Highlight::LspOpen {
                    path: path.clone(),
                    text: shown.clone(),
                });
                self.highlight.send(Highlight::Open {
                    path: path.clone(),
                    text: shown,
                });
                self.drafts.remove(&path);
                self.show_problems(&path);
                if let Some(edits) = self.pending_edits.remove(&path) {
                    self.apply_edits(&path, &edits);
                }
            }
            Incoming::Saved { path, text, hash } => {
                self.highlight.send(Highlight::LspSaved { path: path.clone() });
                let draft = self.drafts.remove(&path);
                let _ = draft;
                if let Some(tab) = self.tab_mut(&path) {
                    tab.hash = hash;
                    tab.saved = text;
                    tab.conflict = false;
                    tab.dirty = tab
                        .editor
                        .as_ref()
                        .is_some_and(|editor| editor.text() != tab.saved);
                }
                self.note = Some(format!("Saved {path}."));
                self.unsynced = Some(Instant::now());
                if self.run_after_save.as_deref() == Some(path.as_str()) {
                    self.run_after_save = None;
                    self.run(&path);
                }
            }
            Incoming::Conflict { path } => {
                self.drop_run_after_save(&path);
                if let Some(tab) = self.tab_mut(&path) {
                    tab.conflict = true;
                }
            }
            Incoming::SaveFailed { path, err } => {
                self.drop_run_after_save(&path);
                self.note = Some(err);
            }
            Incoming::Trusted(Ok(())) => {
                self.note = Some(String::from("Trusted this project to run its scripts."));
                if let Some(path) = self.run_after_trust.take() {
                    self.run(&path);
                }
                self.after_trust();
                if let Some(path) = self.lsp_after_trust.take() {
                    self.receive(Incoming::LspReopen { path });
                }
            }
            Incoming::Trusted(Err(err)) => {
                self.note = Some(err);
                self.run_after_trust = None;
                self.lsp_after_trust = None;
                self.ai.after_trust = false;
            }
            Incoming::Tokens { path, from, lines } => {
                if let Some(editor) = self.tab_mut(&path).and_then(|tab| tab.editor.as_mut()) {
                    for (offset, tokens) in lines.into_iter().enumerate() {
                        editor.set_tokens(from + offset, tokens);
                    }
                }
            }
            Incoming::Changed { note, dirs } => {
                self.note = Some(note);
                for dir in dirs {
                    self.list(&dir);
                }
            }
            Incoming::Failed(err) => self.note = Some(err),
            Incoming::Deleted { path, note, dirs } => {
                self.deleted(&path);
                self.receive(Incoming::Changed { note, dirs });
            }
            Incoming::Symbols { path, result } => self.take_symbols(path, result),
            Incoming::Formatted { path, result } => self.take_formatted(path, result),
            Incoming::Paste { path, result } => self.take_paste(path, result),
            Incoming::FoundNames { text, paths } => {
                if text == self.filter.trim() {
                    self.named = Some(paths);
                }
            }
            Incoming::Marks(marks) => self.marks = marks,
            Incoming::Moved {
                from,
                to,
                tabs,
                active,
            } => self.moved(&from, &to, tabs, active),
            Incoming::NotMoved { err, tabs, active } => {
                self.note = Some(err);
                for path in &tabs {
                    self.open_tab(path, active.as_deref() == Some(path.as_str()));
                }
            }
            Incoming::Started { path, queued } => {
                let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                self.note = Some(if queued {
                    format!("{name} is queued to run.")
                } else {
                    format!("{name} is running in Terminals.")
                });
                self.started = Some(path);
            }
            Incoming::Lsp { path, status } => {
                if let Some(tab) = self.tab_mut(&path) {
                    tab.lsp = Some(status).filter(|status| !status.is_null());
                }
            }
            Incoming::LspReopen { path } => {
                if let Some(text) = self
                    .tab_mut(&path)
                    .and_then(|tab| tab.editor.as_ref())
                    .map(CodeEditor::text)
                {
                    self.highlight.send(Highlight::LspOpen { path, text });
                }
            }
            Incoming::Diagnostics { root, path, list } => {
                let open = taskproxy::shell_view::open_project(&self.app)
                    .map(|project| project.path.replace('\\', "/"));
                if open.as_deref() != Some(root.as_str()) {
                    return;
                }
                let places: Vec<Place> = list
                    .iter()
                    .map(|item| {
                        let mut place = Place::from_value(item, &path);
                        place.path = path.clone();
                        place.text = format!(
                            "{}\u{1}{}",
                            item["severity"].as_str().unwrap_or("error"),
                            place.text
                        );
                        place
                    })
                    .collect();
                if places.is_empty() {
                    self.problems.remove(&path);
                } else {
                    self.problems.insert(path.clone(), places);
                }
                self.show_problems(&path);
            }
            Incoming::RenameEdits { files } => {
                // Every file it changes is opened with its changes made, not saved, for the user to check.
                let count = files.len();
                for (path, edits) in files {
                    self.open_tab(&path, false);
                    if !self.apply_edits(&path, &edits) {
                        self.pending_edits.insert(path, edits);
                    }
                }
                self.note = Some(format!(
                    "Renamed in {count} {}, not saved yet.",
                    if count == 1 { "file" } else { "files" }
                ));
                self.unsynced = Some(Instant::now());
            }
            Incoming::Locations { kind, list } => {
                if list.is_empty() {
                    self.note = Some(if kind == "references" {
                        String::from("No references were found.")
                    } else {
                        String::from("No definition was found.")
                    });
                } else if kind == "definition" && list.len() == 1 {
                    if let Some(here) = self.here() {
                        self.back.push(here);
                        self.forward.clear();
                    }
                    self.go_to_place(list[0].clone());
                } else {
                    self.references = list;
                    self.side = Side::References;
                }
            }
            Incoming::NeedsTrust { path, reason } => {
                self.note = Some(reason);
                self.trust = Some(path);
            }
            Incoming::Protected(request, env) => self.confirm.pending = Some((request, env)),
            Incoming::AiModels(result) => self.ai_models_read(result),
            Incoming::WrapSaved => self.wrap_switched = None,
            Incoming::Help { path, at, help } => self.show_help(&path, at, help),
            Incoming::Decoded { path, result } => {
                if let Some(tab) = self.tab_mut(&path) {
                    tab.image = Some(match result {
                        Ok(image) => preview::Preview::Decoded(image),
                        Err(err) => preview::Preview::Failed(err),
                    });
                }
            }
            Incoming::Written { id, result } => self.written(id, result),
            Incoming::Wake => {}
        }
    }

    /// Saves the tab at `at`, over a file changed on disk only when `force`.
    pub fn save(&mut self, at: usize, force: bool) {
        let Some(tab) = self.tabs.get(at) else { return };
        let Some(editor) = &tab.editor else { return };
        let text = editor.text();
        let contents = if tab.eol == "crlf" {
            text.replace('\n', "\r\n")
        } else {
            text.clone()
        };
        let path = tab.path.clone();
        let args =
            json!({ "path": path, "contents": contents, "baseHash": tab.hash, "force": force });
        self.call("explorer_save", args, move |result| match result {
            Ok(hash) => Incoming::Saved {
                path,
                text,
                hash: hash.as_str().unwrap_or_default().to_string(),
            },
            Err(err) if err.contains("Changed on disk") => Incoming::Conflict { path },
            Err(err) => Incoming::SaveFailed { path, err },
        });
    }

    /// Forgets the run waiting for `path`'s save: a save that failed or met a conflict didn't run it, and a later save
    /// the user made for itself must not (2026-12-09: it stayed armed, and an ordinary save ran the script unasked).
    fn drop_run_after_save(&mut self, path: &str) {
        if self.run_after_save.as_deref() == Some(path) {
            self.run_after_save = None;
        }
    }

    /// Puts the tab at `at` back to its file as last read or saved.
    pub fn revert(&mut self, at: usize) {
        let Some(tab) = self.tabs.get_mut(at) else {
            return;
        };
        let saved = tab.saved.clone();
        if let Some(editor) = tab.editor.as_mut() {
            editor.set_text(&saved);
            tab.dirty = false;
            tab.conflict = false;
            self.highlight.send(Highlight::LspOpen {
                path: tab.path.clone(),
                text: saved.clone(),
            });
            self.highlight.send(Highlight::Open {
                path: tab.path.clone(),
                text: saved,
            });
        }
        self.unsynced = Some(Instant::now());
    }

    /// Reads the tab at `at` again from disk, dropping its changes, as after a conflict.
    pub fn reload(&mut self, at: usize) {
        let Some(tab) = self.tabs.get_mut(at) else {
            return;
        };
        tab.editor = None;
        tab.dirty = false;
        tab.conflict = false;
        let path = tab.path.clone();
        self.call("explorer_read", json!({ "path": path }), move |value| {
            Incoming::Read { path, value }
        });
        self.unsynced = Some(Instant::now());
    }

    /// Runs the PowerShell script at `path` as saved, with its parameters' values, in the open project. Its changes
    /// are saved first, since what runs is the file on disk.
    pub fn run(&mut self, path: &str) {
        let Some(at) = self.tabs.iter().position(|tab| tab.path == path) else {
            return;
        };
        if self.tabs[at].dirty {
            self.run_after_save = Some(path.to_string());
            self.save(at, false);
            return;
        }
        let tab = &self.tabs[at];
        let values = self
            .params
            .get(path)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let args = crate::script::args(&crate::script::params(&tab.saved), &values);
        let path = path.to_string();
        let request = json!({ "terminalId": path, "scriptContent": tab.saved, "args": args, "inSeparateWindow": crate::terminals::switch_on(&self.app, "app-script-separate-window"), "queue": crate::terminals::switch_on(&self.app, "app-script-queue"), "isPageScript": false });
        self.send_run(request);
    }

    /// Sends a script's run; one refused in a protected environment is asked about, then sent confirmed.
    fn send_run(&mut self, request: Value) {
        let path = request["terminalId"].as_str().unwrap_or_default().to_string();
        let (sent, app) = (request.clone(), self.app.clone());
        self.call("run_script", request, move |result| match result {
            Ok(started) => Incoming::Started {
                queued: started["result"].as_str() == Some("Queued"),
                path,
            },
            Err(err) if err.contains("before running its scripts") => {
                Incoming::NeedsTrust { path, reason: err }
            }
            Err(err) if err.starts_with(taskproxy::shell_view::PROTECTED) => {
                Incoming::Protected(sent, taskproxy::shell_view::protected_environment(&app).unwrap_or_default())
            }
            Err(err) => Incoming::Failed(err),
        });
    }

    /// Trusts the open project to run its scripts, as the user asked, and runs the script that waited for it.
    pub fn trust_and_run(&mut self) {
        let Some(path) = self.trust.take() else {
            return;
        };
        self.trust_project();
        self.run_after_trust = Some(path);
    }

    /// Trusts the open project to run its scripts, as the web side's trust prompt does.
    fn trust_project(&mut self) {
        let Some(project) = taskproxy::shell_view::open_project(&self.app) else {
            return;
        };
        // (Added to the list by the services, not sent whole as seen here: a trust from another screen not landed yet
        // was dropped, 2026-12-09)
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        taskproxy::app::spawn_ordered(app.turns(), async move {
            let result = match Args::new(json!({ "path": project.path, "screen": "native-files" })) {
                Ok(args) => {
                    taskproxy::commands::from_window(
                        &app,
                        crate::host::WINDOW,
                        "trust_project",
                        args,
                    )
                    .await
                }
                Err(err) => Err(err),
            };
            // (Its own answer, which alone runs what waited for trust: any file action's answer ran it before, and a
            // trust that failed left it waiting for the next, 2026-12-09)
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(Incoming::Trusted(result.map(|_| ())));
            }
            wake();
        });
    }

    /// Closes the tabs `which` names, keeping their changes as drafts.
    pub fn close_tabs(&mut self, which: Vec<usize>) {
        let mut which = which;
        which.sort_unstable();
        for at in which.into_iter().rev() {
            self.close(at);
        }
    }

    /// Keeps open tabs, open folders and drafts in the project's data now, as the window closes.
    pub fn flush(&mut self) {
        self.ai.instructions.flush();
        if self.unsynced.is_some() {
            self.keep_state(|result| match result {
                Ok(_) => Incoming::Wake,
                Err(err) => Incoming::Failed(err),
            });
        }
    }

    /// Keeps open tabs, open folders and drafts in the project's data, once typing pauses.
    fn sync(&mut self) {
        let Some(changed) = self.unsynced else { return };
        if changed.elapsed() < DRAFT_DELAY {
            return;
        }
        self.keep_state(|result| match result {
            Ok(_) => Incoming::Wake,
            Err(err) => Incoming::Failed(err),
        });
    }

    /// Keeps the drafts and open tabs in the project's data now.
    fn keep_state(
        &mut self,
        then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static,
    ) {
        self.unsynced = None;
        let Some(project) = self.project.clone() else {
            return;
        };
        let mut drafts = self.drafts.clone();
        for tab in &self.tabs {
            if let Some(editor) = tab.editor.as_ref().filter(|_| tab.dirty) {
                drafts.insert(
                    tab.path.clone(),
                    json!({ "text": editor.text(), "saved": tab.saved, "hash": tab.hash }),
                );
            }
        }
        let active = self
            .active
            .and_then(|at| self.tabs.get(at))
            .map(|tab| tab.path.clone())
            .unwrap_or_default();
        self.seen_active = active.clone();
        let explorer = json!({
            "open": self.tabs.iter().map(|tab| tab.path.clone()).collect::<Vec<_>>(),
            "active": active,
            "expanded": self.expanded.iter().cloned().collect::<Vec<_>>(),
            "params": self.params,
            "panes": self.panes,
        });
        let patch = json!({ "set": { "_explorer": explorer, "_fileDrafts": drafts } });
        self.call(
            "patch_project_data",
            json!({ "id": project, "patch": patch, "screen": "native-files" }),
            then,
        );
    }

    /// Opens a place's file with the place chosen.
    pub fn go_to_place(&mut self, place: Place) {
        self.open(&place.path);
        self.pending_found = None;
        self.pending_place = Some(place);
    }

    /// Opens a search result: `place` chosen in its file, as `go_to_place` does, and what it `found` marked there (the
    /// match first, scrolled to, and every other place in the file it is), until the file is edited, Escape, or
    /// another result.
    pub fn go_to_found(&mut self, place: Place, found: fabric_ui::widgets::Found) {
        self.go_to_place(place);
        self.pending_found = Some(found);
    }

    /// Whether an open file marks what a search result found.
    pub fn has_found(&self) -> bool {
        self.tabs.iter().any(|tab| tab.editor.as_ref().is_some_and(|e| !e.marks().is_empty()))
    }

    /// Takes away every open file's search marks.
    pub fn clear_found(&mut self) {
        for editor in self.tabs.iter_mut().filter_map(|tab| tab.editor.as_mut()) {
            editor.clear_marks();
        }
    }

    /// Where the caret is in the file shown, as a place to come back to.
    fn here(&self) -> Option<Place> {
        let tab = self.tabs.get(self.active?)?;
        let editor = tab.editor.as_ref()?;
        let caret = editor.primary_selection().head;
        let ch = editor.utf16_of(caret);
        Some(Place {
            path: tab.path.clone(),
            line: caret.line,
            ch,
            end_line: caret.line,
            end_ch: ch,
            text: String::new(),
        })
    }

    /// Asks the file's language server where the symbol at the caret is defined, or used (`references`).
    pub fn ask_where(&mut self, kind: &str) {
        let Some(here) = self.here() else { return };
        let kind = kind.to_string();
        let args = json!({ "path": here.path, "kind": kind, "line": here.line, "ch": here.ch, "extra": null });
        self.call("lsp_request", args, move |result| match result {
            Ok(found) => Incoming::Locations {
                list: found["locations"]
                    .as_array()
                    .map(|list| {
                        list.iter()
                            .map(|place| Place::from_value(place, ""))
                            .collect()
                    })
                    .unwrap_or_default(),
                kind,
            },
            Err(err) => Incoming::Failed(err),
        });
    }

    /// Asks the file's language server to rename the symbol at the caret to `name`, everywhere it is used.
    pub fn rename_symbol(&mut self, name: &str) {
        let Some(here) = self.here() else { return };
        let args = json!({ "path": here.path, "kind": "rename", "line": here.line, "ch": here.ch, "extra": { "newName": name } });
        self.call("lsp_request", args, |result| match result {
            Ok(found) => Incoming::RenameEdits {
                files: found["files"].as_object().cloned().unwrap_or_default(),
            },
            Err(err) => Incoming::Failed(err),
        });
    }

    /// Makes a rename's `edits` in the open file at `path`, as one step for undo, leaving them unsaved. False when
    /// the file isn't open as text yet.
    fn apply_edits(&mut self, path: &str, edits: &Value) -> bool {
        let Some(tab) = self.tab_mut(path) else {
            return false;
        };
        let Some(editor) = tab.editor.as_mut() else {
            return false;
        };
        let mut changes: Vec<fabric_ui::widgets::code_editor::Change> = edits
            .as_array()
            .into_iter()
            .flatten()
            .map(|edit| {
                let number = |name: &str| edit[name].as_u64().unwrap_or(0) as usize;
                fabric_ui::widgets::code_editor::Change::new(
                    editor.pos_from_utf16(number("line"), number("ch")),
                    editor.pos_from_utf16(number("endLine"), number("endCh")),
                    edit["text"]
                        .as_str()
                        .unwrap_or_default()
                        .replace("\r\n", "\n"),
                )
            })
            .collect();
        // Made from the end, so the places of those before stay put.
        changes.sort_by_key(|change| std::cmp::Reverse((change.from.line, change.from.ch)));
        editor.apply_edit(changes, Vec::new(), 0.0);
        tab.dirty = editor.text() != tab.saved;
        true
    }

    /// Goes back to where Go to Definition left from (Alt+Left), or forward again (Alt+Right).
    pub fn go_back(&mut self, forward: bool) {
        let here = self.here();
        let (from, to) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        let Some(place) = from.pop() else { return };
        if let Some(here) = here {
            to.push(here);
        }
        self.go_to_place(place);
    }

    /// Puts the language servers' errors and warnings for `path` on its editor, when it is open.
    fn show_problems(&mut self, path: &str) {
        use fabric_ui::widgets::code_editor::{Diagnostic, Severity};
        let list = self.problems.get(path).cloned().unwrap_or_default();
        let Some(editor) = self.tab_mut(path).and_then(|tab| tab.editor.as_mut()) else {
            return;
        };
        let diagnostics = list
            .iter()
            .map(|place| {
                let (severity, message) = place
                    .text
                    .split_once('\u{1}')
                    .unwrap_or(("error", place.text.as_str()));
                Diagnostic {
                    from: editor.pos_from_utf16(place.line, place.ch),
                    to: editor.pos_from_utf16(place.end_line, place.end_ch),
                    severity: match severity {
                        "warning" => Severity::Warning,
                        "info" => Severity::Info,
                        "hint" => Severity::Hint,
                        _ => Severity::Error,
                    },
                    message: message.to_string(),
                }
            })
            .collect();
        editor.set_diagnostics(diagnostics);
    }

    /// Does what the chosen entry's action asks, with the name typed.
    fn run_action(&mut self) {
        let Some(action) = self.action.take() else {
            return;
        };
        let name = self.name.trim().to_string();
        let (command, args, dirs, note) = match &action {
            Action::NewFile(dir) | Action::NewFolder(dir) => {
                if name.is_empty() {
                    self.note = Some(String::from("Give it a name."));
                    self.action = Some(action);
                    return;
                }
                let folder = matches!(action, Action::NewFolder(_));
                let path = join(dir, &name);
                (
                    "explorer_create",
                    json!({ "path": path, "dir": folder }),
                    vec![dir.clone()],
                    format!("Made {path}."),
                )
            }
            Action::Rename(path) => {
                if name.is_empty() {
                    self.note = Some(String::from("Give it a name."));
                    self.action = Some(action);
                    return;
                }
                let to = join(&parent_of(path), &name);
                self.name.clear();
                self.move_entry(path, &to);
                return;
            }
            Action::Delete(path) => (
                "explorer_delete",
                json!({ "path": path }),
                vec![parent_of(path)],
                format!("Moved {path} to the trash."),
            ),
        };
        self.name.clear();
        // A deleted entry's tabs close once it's gone, those of files inside a folder too (2026-12-09: only the tab
        // named by the path closed, so a deleted folder's files stayed open, their saves failing and their drafts kept).
        let deleted = match &action {
            Action::Delete(path) => Some(path.clone()),
            _ => None,
        };
        self.call(command, args, move |result| match (result, deleted) {
            (Ok(_), Some(path)) => Incoming::Deleted { path, note, dirs },
            (Ok(_), None) => Incoming::Changed { note, dirs },
            (Err(err), _) => Incoming::Failed(err),
        });
    }
}

/// Files' open tabs (`_explorer`) with `path` opened and shown, the folders holding it open in the tree, as the web
/// app's Open in Files leaves them.
pub fn explorer_opening(explorer: Value, path: &str) -> Value {
    let mut explorer = if explorer.is_object() { explorer } else { json!({}) };
    let mut open: Vec<Value> = explorer["open"].as_array().cloned().unwrap_or_default();
    if !open.iter().any(|p| p.as_str() == Some(path)) {
        open.push(Value::String(path.to_string()));
    }
    let mut expanded: BTreeSet<String> = explorer["expanded"].as_array().into_iter().flatten().filter_map(|e| e.as_str().map(String::from)).collect();
    let mut dir = path;
    while let Some((parent, _)) = dir.rsplit_once('/') {
        expanded.insert(parent.to_string());
        dir = parent;
    }
    explorer["open"] = Value::Array(open);
    explorer["active"] = Value::String(path.to_string());
    explorer["expanded"] = json!(expanded);
    explorer
}

/// Opens `path` (a file of the open project) in Files: kept in the project's `_explorer`, which Files follows.
pub fn open_in_files(app: &AppCtx, path: &str) {
    let Some(project) = taskproxy::shell_view::open_project(app) else { return };
    let explorer = taskproxy::shell_view::project_value(app, "_explorer").map(|(_, v)| v).unwrap_or(Value::Null);
    let patch = json!({ "id": project.id, "patch": { "set": { "_explorer": explorer_opening(explorer, path) } }, "screen": "native-open-in-files" });
    let app = app.clone();
    taskproxy::app::spawn_ordered(app.turns(), async move {
        if let Ok(args) = Args::new(patch) {
            let _ = taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_project_data", args).await;
        }
    });
}

/// `path` as it is once `from` is renamed to `to`: itself, or what's inside it.
fn renamed(path: &str, from: &str, to: &str) -> Option<String> {
    if path == from {
        Some(to.to_string())
    } else {
        path.strip_prefix(from)
            .filter(|rest| rest.starts_with('/'))
            .map(|rest| format!("{to}{rest}"))
    }
}

impl Files {
    /// Renames or moves `from` to `to`, as the web Files does: its open tabs, their unsaved changes, and the folders
    /// open inside it go with it.
    pub fn move_entry(&mut self, from: &str, to: &str) {
        if from == to || renamed(to, from, "").is_some() {
            return;
        }
        // Its tabs close, keeping their changes as drafts, and open again where they are once it moved.
        let active = self
            .active
            .and_then(|at| self.tabs.get(at))
            .map(|tab| tab.path.clone());
        let mut tabs = Vec::new();
        while let Some(at) = self
            .tabs
            .iter()
            .position(|tab| renamed(&tab.path, from, to).is_some())
        {
            tabs.push(self.tabs[at].path.clone());
            self.close(at);
        }
        let (from, to) = (from.to_string(), to.to_string());
        self.call(
            "explorer_rename",
            json!({ "from": from, "to": to }),
            move |result| match result {
                Ok(_) => Incoming::Moved {
                    from,
                    to,
                    tabs,
                    active,
                },
                Err(err) => Incoming::NotMoved { err, tabs, active },
            },
        );
    }

    /// Closes the tabs of `path` and of what was inside it, now in the trash, and drops their unsaved changes, which
    /// have no file left to be saved to.
    fn deleted(&mut self, path: &str) {
        while let Some(at) = self
            .tabs
            .iter()
            .position(|tab| renamed(&tab.path, path, "").is_some())
        {
            self.close(at);
        }
        self.drafts.retain(|draft, _| renamed(draft, path, "").is_none());
    }

    fn moved(&mut self, from: &str, to: &str, tabs: Vec<String>, active: Option<String>) {
        let drafts = std::mem::take(&mut self.drafts);
        self.drafts = drafts
            .into_iter()
            .map(|(path, draft)| (renamed(&path, from, to).unwrap_or(path), draft))
            .collect();
        let params = std::mem::take(&mut self.params);
        self.params = params
            .into_iter()
            .map(|(path, values)| (renamed(&path, from, to).unwrap_or(path), values))
            .collect();
        self.expanded = std::mem::take(&mut self.expanded)
            .into_iter()
            .map(|dir| renamed(&dir, from, to).unwrap_or(dir))
            .collect();
        self.folders
            .retain(|dir, _| renamed(dir, from, to).is_none());
        let active = active.and_then(|path| renamed(&path, from, to));
        for path in tabs {
            let path = renamed(&path, from, to).unwrap_or(path);
            self.open_tab(&path, active.as_deref() == Some(path.as_str()));
        }
        self.chosen = Some(to.to_string());
        self.note = Some(format!("Moved {from} to {to}."));
        let mut dirs = vec![parent_of(from), parent_of(to)];
        dirs.extend(
            self.expanded
                .iter()
                .filter(|dir| renamed(dir, to, to).is_some())
                .cloned(),
        );
        dirs.dedup();
        for dir in dirs {
            self.list(&dir);
        }
        self.unsynced = Some(Instant::now());
    }
}

impl Files {
    /// The screen, filling `ui`'s region: the tree or the search beside the open files.
    pub fn ui(&mut self, ui: &mut Ui) {
        // (The keymap's actions, as bound now, for drawing on its own too)
        crate::keys::apply(ui, &self.app);
        self.load_project();
        self.follow_explorer();
        for texture in std::mem::take(&mut self.unused_textures) {
            ui.ctx().free_image(texture);
        }
        self.media.free_unused(ui);
        if let Some(mut request) = self.confirm.ui(ui, "run this script") {
            request["confirmed"] = Value::Bool(true);
            self.send_run(request);
        }
        let incoming = self
            .inbox
            .lock()
            .map(|mut inbox| std::mem::take(&mut *inbox))
            .unwrap_or_default();
        for item in incoming {
            self.receive(item);
        }
        self.sync();
        self.complete_when_due();
        self.fix_when_open();
        if self.project.is_none() {
            crate::layout::screen_header(ui, "Files", None, &[]);
            crate::layout::empty_state(ui, "No project open", "Open a project to browse, edit and search its files here.", None);
            return;
        }
        // Go to Definition, Find References, back and forward, the editor tools, Word Wrap, Save and Search Every
        // File, by the keymap (`keys.rs`)
        if ui.action("files.definition") {
            self.ask_where("definition");
        }
        if ui.action("files.references") {
            self.ask_where("references");
        }
        if ui.action("files.back") {
            self.go_back(false);
        }
        if ui.action("files.forward") {
            self.go_back(true);
        }
        self.find_shortcuts(ui);
        if ui.action("files.wordWrap") {
            self.toggle_wrap();
        }
        // Save saves the file shown wherever focus is in Files, as its editor's own does (2026-12-06: only the
        // editor took it, so with focus in the tree or a bar it did nothing)
        if ui.action("save")
            && let Some(at) = self.active.filter(|at| self.tabs.get(*at).is_some_and(|tab| tab.dirty))
        {
            self.save(at, false);
        }
        self.filter_when_due();
        // (A frame asked for when the filter's due, never a task a frame: each frame drawn meanwhile added another)
        if let Some(changed) = self.filter_changed {
            ui.ctx().request_repaint_after(FILTER_DELAY.saturating_sub(changed.elapsed()).as_secs_f64());
        }
        // The files beside the file, the splitter between them moved as the web one's
        let area = ui.max_rect();
        let inner = Rect::from_min_max(area.min + vec2(8.0, 8.0), area.max - vec2(8.0, 8.0));
        let mut inner_ui = ui.child_ui(inner, Direction::Vertical);
        let initial = (inner.width() * 0.28).max(SIDE_W);
        // (Each pane is drawn in turn, so each borrows the screen in turn)
        let screen = std::cell::RefCell::new(self);
        inner_ui.split(
            "files-split",
            fabric_ui::widgets::SplitOptions::horizontal("Files and the file", initial).min(200.0, 200.0),
            |ui| screen.borrow_mut().side_ui(ui),
            |ui| screen.borrow_mut().main_ui(ui),
        );
    }

    fn side_ui(&mut self, ui: &mut Ui) {
        // (Search is the header's: this opens it on All Files, with the editor's selection)
        if crate::widgets::icon_button(ui, "magnifying-glass", "Search Every File", "secondary").clicked() {
            self.open_search = Some(self.selection_text().unwrap_or_default());
        }
        self.tree_ui(ui);
    }

    /// The file shown, when there is one.
    pub fn shown_file(&self) -> Option<String> {
        self.active.and_then(|at| self.tabs.get(at)).map(|tab| tab.path.clone())
    }

    /// The editor's selection, when it's one line.
    pub fn selection_text(&self) -> Option<String> {
        let editor = self.active.and_then(|at| self.tabs.get(at)).and_then(|tab| tab.editor.as_ref())?;
        let chosen = editor.primary_selection();
        Some(editor.text_between(chosen.anchor, chosen.head)).filter(|t| !t.is_empty() && !t.contains('\n'))
    }

    fn tree_ui(&mut self, ui: &mut Ui) {
        self.tree_rows.clear();
        self.tree_focus = None;
        self.refresh_on_focus();
        // New entries go in the chosen folder, or the chosen file's
        let dir = self.chosen.as_ref().map(|path| {
            let is_dir = self.folders.values().flatten().any(|entry| entry.path == *path && entry.dir);
            if is_dir { path.clone() } else { parent_of(path) }
        });
        let dir = dir.unwrap_or_default();
        // New File, New Folder and Refresh, small, at the right of the pane
        let ((), pressed) = crate::widgets::small(ui, |ui| {
            crate::layout::toolbar(
                ui,
                |_| {},
                &[
                    crate::widgets::Action::icon("Refresh", "refresh", "secondary"),
                    crate::widgets::Action::icon("New Folder", "folder-plus", "secondary"),
                    crate::widgets::Action::icon("New File", "plus", "success"),
                ],
            )
        });
        ui.tooltip(&pressed[0], "List the folders again, for changes made outside Task Proxy");
        ui.tooltip(&pressed[1], "Make a new folder in the selected folder");
        ui.tooltip(&pressed[2], "Make a new file in the selected folder");
        if pressed[0].clicked() {
            self.refresh();
        }
        if pressed[1].clicked() {
            self.action = Some(Action::NewFolder(dir.clone()));
            self.name.clear();
        }
        if pressed[2].clicked() {
            self.action = Some(Action::NewFile(dir.clone()));
            self.name.clear();
        }
        // The filter and Hide ignored on one row, as the web one's (a field takes the width it's given)
        let row_h = ui.theme().row_height;
        let row = ui.allocate(vec2(ui.available_width(), row_h));
        let check_w = 130.0_f32.min(row.width() / 2.0);
        let field = Rect::from_min_max(row.min, vec2(row.max.x - check_w - 6.0, row.max.y));
        if ui.child_ui(field, Direction::Vertical).text_edit(&mut self.filter, "Find files by name").changed() {
            self.filter_changed = Some(Instant::now());
        }
        let check = Rect::from_min_max(vec2(row.max.x - check_w, row.min.y), row.max);
        ui.child_ui(check, Direction::Vertical).checkbox(&mut self.hide_ignored, "Hide ignored");
        self.action_ui(ui);
        if let Some(note) = self.note.clone()
            && crate::widgets::alert(ui, &note, "info", true)
        {
            self.note = None;
        }
        // While an entry is dragged, a row below the tree (so nothing in it moves) takes it to the project's top
        // folder.
        let dragging = ui.drag_payload::<Moving>().is_some();
        let height = if dragging {
            (ui.available_height() - ui.theme().row_height * 2.0).max(ui.theme().row_height)
        } else {
            f32::INFINITY
        };
        let tree = ui.scroll_area("tree", height, |ui| {
            match self.named.clone() {
                Some(found) => self.found_ui(ui, &found),
                None => self.folder_ui(ui, "", 0),
            }
            // (The room under the rows is the project's top folder, for its menu)
            let rest = (ui.available_height().min(400.0)).max(ui.theme().row_height);
            ui.allocate_response(vec2(ui.available_width(), rest), fabric_ui::Sense::CLICK)
        });
        ui.context_menu(&tree, |ui| self.tree_menu(ui, "", true));
        self.tree_keys(ui);
        if dragging {
            let row = ui.label("Drop here to move to the project's top folder").rect;
            if let Some(Moving(from)) = ui.drop_target::<Moving>(row) {
                let to = from.rsplit('/').next().unwrap_or(&from).to_string();
                self.move_entry(&from, &to);
            }
        }
    }

    /// New File, New Folder, Rename or Delete, in a dialog: the name (none for Delete), Cancel at the left and the
    /// action at the right, pressable once there's a name; Delete says where the entry goes.
    fn action_ui(&mut self, ui: &mut Ui) {
        let Some(action) = self.action.clone() else {
            return;
        };
        let place = |dir: &str| if dir.is_empty() { String::from("the project's top folder") } else { dir.to_string() };
        let (title, prompt, confirm) = match &action {
            Action::NewFile(dir) => ("New File", format!("A new file in {}.", place(dir)), "Create"),
            Action::NewFolder(dir) => ("New Folder", format!("A new folder in {}.", place(dir)), "Create"),
            Action::Rename(path) => ("Rename", format!("A new name for {path}."), "Rename"),
            Action::Delete(path) => ("Delete?", format!("Move {path} to the system's trash? It can be put back from there."), "Delete"),
        };
        let deleting = matches!(action, Action::Delete(_));
        let named = deleting || !self.name.trim().is_empty();
        let theme = if deleting { "danger" } else { "primary" };
        let mut open = true;
        let answer = crate::layout::DialogForm::new(title, &[crate::widgets::Action::new(confirm, theme).enabled(named)])
            .width(480.0)
            .hint((!named).then_some("Give it a name."))
            .show(ui, &mut open, |ui| {
                ui.wrapped_label(&prompt);
                if !deleting {
                    let r = crate::widgets::text_field_above(ui, "Name", &mut self.name, "Name", false);
                    // (Enter in the name does the action)
                    r.has_focus && ui.consume_plain_key(fabric_ui::Key::Enter)
                } else {
                    false
                }
            });
        if answer.cancelled {
            self.action = None;
        } else if answer.pressed == Some(0) || (answer.fields == Some(true) && named) {
            self.run_action();
        }
    }

    /// Lists the open folders again and reads git's marks, for changes made outside Task Proxy.
    fn refresh(&mut self) {
        self.list("");
        for dir in self.expanded.clone() {
            self.list(&dir);
        }
        self.read_marks();
    }

    /// Refreshes once the window has come back into focus since this screen last looked (`window_focused`).
    fn refresh_on_focus(&mut self) {
        let now = FOCUSED.load(std::sync::atomic::Ordering::Relaxed);
        if self.focus_seen != now {
            let first = self.focus_seen == u64::MAX;
            self.focus_seen = now;
            if !first && self.folders.contains_key("") {
                self.refresh();
            }
        }
    }

    /// Opens or closes folder `path` in the tree: read the first time it opens, and kept as open with the project.
    fn set_open(&mut self, path: &str, open: bool) {
        if open {
            self.expanded.insert(path.to_string());
            if !self.folders.contains_key(path) {
                self.list(path);
            }
        } else {
            self.expanded.remove(path);
        }
        self.unsynced = Some(Instant::now());
    }

    /// Notes a tree row drawn, for the keys.
    fn note_row(&mut self, response: &fabric_ui::Response, path: &str, dir: bool, open: bool, depth: usize) {
        if response.has_focus {
            self.tree_focus = Some(self.tree_rows.len());
        }
        self.tree_rows.push(TreeKeyRow { path: path.to_string(), id: response.id, dir, open, depth });
    }

    /// The tree's keys, on the row with focus: Up and Down (Home, End) move to the row before or after, choosing it;
    /// Right opens a folder (then goes into it) and Left closes it (else goes to its folder); Enter opens a file or
    /// opens and closes a folder; F2 renames and Delete deletes, asking first. As the web app's tree, and VS Code's.
    fn tree_keys(&mut self, ui: &mut Ui) {
        use fabric_ui::Key;
        let Some(at) = self.tree_focus else { return };
        let rows = self.tree_rows.clone();
        let Some(row) = rows.get(at).cloned() else { return };
        let go = |files: &mut Files, ui: &mut Ui, to: usize| {
            if let Some(next) = rows.get(to) {
                files.chosen = Some(next.path.clone());
                ui.ctx().request_focus_visible(next.id);
            }
        };
        if ui.consume_plain_key(Key::Down) {
            go(self, ui, at + 1);
        } else if ui.consume_plain_key(Key::Up) {
            if at > 0 {
                go(self, ui, at - 1);
            }
        } else if ui.consume_plain_key(Key::Home) {
            go(self, ui, 0);
        } else if ui.consume_plain_key(Key::End) {
            go(self, ui, rows.len().saturating_sub(1));
        } else if ui.consume_plain_key(Key::Right) {
            if row.dir && !row.open {
                self.chosen = Some(row.path.clone());
                self.set_open(&row.path, true);
            } else if row.dir && rows.get(at + 1).is_some_and(|next| next.depth > row.depth) {
                go(self, ui, at + 1);
            }
        } else if ui.consume_plain_key(Key::Left) {
            if row.dir && row.open {
                self.chosen = Some(row.path.clone());
                self.set_open(&row.path, false);
            } else {
                let parent = parent_of(&row.path);
                if let Some(up) = rows[..at].iter().rposition(|r| r.path == parent) {
                    go(self, ui, up);
                }
            }
        } else if ui.consume_plain_key(Key::Enter) {
            self.chosen = Some(row.path.clone());
            if row.dir {
                self.set_open(&row.path, !row.open);
            } else {
                self.open(&row.path);
            }
        } else if ui.consume_plain_key(Key::F2) {
            self.name = row.path.rsplit('/').next().unwrap_or_default().to_string();
            self.action = Some(Action::Rename(row.path.clone()));
        } else if ui.consume_plain_key(Key::Delete) {
            self.action = Some(Action::Delete(row.path.clone()));
        }
    }

    /// The files the name filter found, each with its folder.
    fn found_ui(&mut self, ui: &mut Ui, found: &[String]) {
        if found.is_empty() {
            ui.weak("No files match.");
            return;
        }
        for path in found {
            let name = path.rsplit('/').next().unwrap_or(path);
            let folder = parent_of(path);
            let row = crate::widgets::TreeRow {
                depth: 0,
                icon: "file|theme:info",
                name,
                folder: Some(&folder),
                chosen: self.chosen.as_deref() == Some(path.as_str()),
                ignored: false,
                expanded: None,
                mark: self.marks.get(path).copied(),
                unsaved: self.is_unsaved(path),
            };
            let response = crate::widgets::tree_row(ui, &row);
            self.note_row(&response, path, false, false, 0);
            if response.clicked() {
                self.chosen = Some(path.clone());
                self.open(path);
            }
            ui.context_menu(&response, |ui| self.tree_menu(ui, path, false));
        }
    }

    /// Whether `path` has changes not saved: open in a tab, or kept as a draft.
    fn is_unsaved(&self, path: &str) -> bool {
        self.tabs.iter().any(|tab| tab.path == path && tab.dirty) || self.drafts.contains_key(path)
    }

    fn folder_ui(&mut self, ui: &mut Ui, dir: &str, depth: usize) {
        let Some(entries) = self.folders.get(dir).cloned() else {
            ui.weak("Reading…");
            return;
        };
        if dir.is_empty() && entries.is_empty() {
            ui.weak("This project has no files.");
        }
        for entry in entries {
            if entry.ignored && self.hide_ignored {
                continue;
            }
            let chosen = self.chosen.as_deref() == Some(entry.path.as_str());
            let open = entry.dir && self.expanded.contains(&entry.path);
            let icon = match (entry.dir, open) {
                (true, true) => "folder-open|theme:warning",
                (true, false) => "folder|theme:warning",
                _ => "file|theme:info",
            };
            let row = crate::widgets::TreeRow {
                depth,
                icon,
                name: &entry.name,
                folder: None,
                chosen,
                ignored: entry.ignored,
                expanded: entry.dir.then_some(open),
                mark: self.marks.get(&entry.path).copied(),
                unsaved: !entry.dir && self.is_unsaved(&entry.path),
            };
            let response = crate::widgets::tree_row(ui, &row);
            self.note_row(&response, &entry.path, entry.dir, open, depth);
            if chosen && self.reveal {
                ui.scroll_to_rect(response.rect);
                self.reveal = false;
            }
            ui.context_menu(&response, |ui| self.tree_menu(ui, &entry.path, entry.dir));
            ui.drag_source(&response, Moving(entry.path.clone()));
            if entry.dir {
                // Another entry dropped on its row moves into it
                if let Some(Moving(from)) = ui.drop_target::<Moving>(response.rect) {
                    let to = join(&entry.path, from.rsplit('/').next().unwrap_or(&from));
                    self.move_entry(&from, &to);
                }
                // Clicked, it's chosen and opens or closes: read the first time it opens, and kept as open
                if response.clicked() {
                    self.chosen = Some(entry.path.clone());
                    self.set_open(&entry.path, !open);
                }
                if self.expanded.contains(&entry.path) {
                    self.folder_ui(ui, &entry.path, depth + 1);
                }
            } else if response.clicked() {
                self.chosen = Some(entry.path.clone());
                self.open(&entry.path);
            }
        }
    }

    fn main_ui(&mut self, ui: &mut Ui) {
        // Problems and References show under the file while there are any, as the web Files' panel does
        let panel = !self.problems.is_empty() || !self.references.is_empty();
        if panel {
            let area = ui.max_rect();
            let at = ui.cursor();
            let file_h = (area.max.y - at.y - IDE_H).max(120.0);
            let file = Rect::from_min_size(at, vec2(ui.available_width(), file_h));
            self.file_ui(&mut ui.child_ui(file, Direction::Vertical));
            let below = Rect::from_min_max(vec2(at.x, file.max.y + 6.0), vec2(file.max.x, area.max.y));
            self.ide_ui(&mut ui.child_ui(below, Direction::Vertical));
            ui.reserve(Rect::from_min_max(at, below.max));
        } else {
            self.file_ui(ui);
        }
    }

    /// Problems and References, under the file.
    fn ide_ui(&mut self, ui: &mut Ui) {
        let count: usize = self.problems.values().map(Vec::len).sum();
        let problems = if count > 0 { format!("Problems ({count})") } else { String::from("Problems") };
        let mut labels = vec![problems.as_str()];
        if !self.references.is_empty() {
            labels.push("References");
        }
        let mut at = usize::from(self.side == Side::References && labels.len() > 1);
        if ui.segmented(&mut at, &labels).changed() {
            self.side = if at == 1 { Side::References } else { Side::Problems };
        }
        if at == 1 { self.references_ui(ui) } else { self.problems_ui(ui) }
    }

    /// The file panel: its panes (`files_panes.rs`), each with its tabs and the file it shows.
    fn file_ui(&mut self, ui: &mut Ui) {
        self.panes_ui(ui);
    }

    /// Tab `at`'s file: its bar (path, Word Wrap, Revert, Save), and the file. `focused`: its pane has focus, so the
    /// find bar and the editor's tools are its.
    fn tab_ui(&mut self, ui: &mut Ui, at: usize, focused: bool) {
        let (path, dirty, conflict) = {
            let tab = &self.tabs[at];
            (tab.path.clone(), tab.dirty, tab.conflict)
        };
        let mut wrap = self.wrap();
        // The file's path, Word Wrap and Revert at the left edge, Save at the right
        let save = if dirty { "Save" } else { "Saved" };
        let ((wrapped, revert), saved) = crate::widgets::action_row(
            ui,
            |ui| {
                crate::widgets::row_label(ui, &path);
                // (Named with its keys as they're bound now: 2026-12-08, it always said Alt+Z)
                let label = crate::keys::tip(ui, "Word Wrap", "files.wordWrap");
                let wrapped = crate::widgets::row_checkbox(ui, &mut wrap, &label).changed();
                (wrapped, ui.add_enabled(dirty, |ui| crate::widgets::button(ui, "Revert", "secondary")).clicked())
            },
            &[crate::widgets::Action::new(save, "primary").enabled(dirty)],
        );
        if wrapped {
            self.toggle_wrap();
        }
        if revert {
            self.revert(at);
        }
        if saved[0].clicked() {
            self.save(at, false);
        }
        if conflict {
            crate::widgets::alert(ui, "This file changed on disk since it was opened. Saving replaces those changes.", "warning", false);
            // Reload at the left edge, Overwrite at the right
            let (reload, overwrite) = crate::widgets::action_row(ui, |ui| crate::widgets::button(ui, "Reload", "secondary"), &[crate::widgets::Action::new("Overwrite", "danger")]);
            if reload.clicked() {
                self.reload(at);
            }
            if overwrite[0].clicked() {
                self.save(at, true);
            }
        }
        if let Some(reason) = self.tabs[at].not_text.clone() {
            // Changes kept from before for a file that can't be read as text any more (deleted outside, or no longer
            // text) are kept, and can be dropped here (2026-12-09: nothing could drop them, so the file stayed marked
            // unsaved for good)
            if self.drafts.contains_key(&path) {
                let discard = crate::widgets::action_row(
                    ui,
                    |ui| ui.wrapped_label("Changes kept from before can't be shown, since this file can't be read as text."),
                    &[crate::widgets::Action::new("Discard kept changes", "danger")],
                );
                if discard.1[0].clicked() {
                    self.drafts.remove(&path);
                    self.unsynced = Some(Instant::now());
                }
            }
            // Sound Fabric Media decodes, and video whose picture it decodes, play here; others in the isolated web
            // view, from the local file server
            let played = self.media.ui(ui, &path);
            if let Some(note) = self.media.note.take() {
                self.note = Some(note);
            }
            if played {
                // (Played here)
            } else if let (true, Some(base)) = (preview::is_pdf(&path), taskproxy::shell_view::file_server_base()) {
                // A PDF in the isolated web view's own viewer, from the local file server, as the web Files showed it
                let height = ui.available_height().max(120.0);
                self.sites.document_ui(ui, &format!("files:{path}"), &preview::file_url(&base, &path), height, "previews");
            } else if let (Some(kind), Some(base)) = (preview::media_kind(&path), taskproxy::shell_view::file_server_base()) {
                let html = preview::media_page(&preview::file_url(&base, &path), kind);
                let height = ui.available_height().max(120.0);
                self.sites.html_ui(ui, &format!("files:{path}"), html, height, "previews");
            } else {
                ui.wrapped_label(&reason);
            }
            return;
        }
        if self.tabs[at].image.is_some() {
            self.image_ui(ui, at);
            return;
        }
        // Raw | Preview, for a file that can be drawn
        if let Some(kind) = preview::drawn_kind(&path).filter(|_| self.tabs[at].editor.is_some()) {
            let mut shown = usize::from(self.tabs[at].previewing);
            if ui.segmented(&mut shown, &["Raw", "Preview"]).changed() {
                self.tabs[at].previewing = shown == 1;
            }
            if self.tabs[at].previewing {
                // (Markdown by the app's one markdown renderer, as pages draw it)
                if kind == preview::Drawn::Markdown {
                    self.markdown_ui(ui, at);
                } else {
                    self.drawn_ui(ui, at, kind);
                }
                return;
            }
        }
        if path.to_lowercase().ends_with(".ps1") && self.tabs[at].editor.is_some() {
            self.script_ui(ui, at);
        }
        self.ai_ui(ui, at);
        self.lsp_ui(ui, at);
        // A search match waiting for its file is chosen once the file is open.
        if let Some(place) = self
            .pending_place
            .clone()
            .filter(|place| place.path == path)
            && let Some(editor) = self.tabs[at].editor.as_mut()
        {
            let from = editor.pos_from_utf16(place.line, place.ch);
            let to = editor.pos_from_utf16(place.end_line, place.end_ch);
            editor.set_selections(vec![Caret::range(from, to)], None, true);
            if let Some(found) = self.pending_found.take() {
                editor.set_marks(found_marks(editor.lines(), &found, (from, to)));
            }
            self.pending_place = None;
        }
        if focused {
            self.find_bar_ui(ui, at);
        }
        let features: Vec<String> = self.tabs[at].lsp.as_ref().filter(|s| s["state"] == "running").and_then(|s| s["features"].as_array().cloned()).unwrap_or_default().iter().filter_map(|f| f.as_str().map(String::from)).collect();
        let Some(editor) = self.tabs[at].editor.as_mut() else {
            ui.weak("Reading…");
            return;
        };
        editor.wrap = wrap;
        let before = editor.primary_selection().head;
        let response = ui.code_editor(editor);
        // Its right-click menu, done once the editor's frame is
        let feature_names: Vec<&str> = features.iter().map(String::as_str).collect();
        let menu_ask = ui.context_menu(&response.response, |ui| Files::editor_menu(ui, &feature_names)).flatten();
        if focused {
            self.find.editor_id = Some(response.response.id);
        }
        let mut save = false;
        let mut changed = false;
        let mut asked = Vec::new();
        let mut links = Vec::new();
        for event in &response.events {
            match *event {
                EditorEvent::Changed {
                    first,
                    last_old,
                    last_new,
                } => {
                    changed = true;
                    let lines =
                        editor.lines()[first..=last_new.min(editor.line_count() - 1)].to_vec();
                    self.highlight.send(Highlight::LspChange {
                        path: path.clone(),
                        from: first,
                        to: last_old + 1,
                        lines: lines.clone(),
                    });
                    self.highlight.send(Highlight::Edit {
                        path: path.clone(),
                        from: first,
                        to: last_old + 1,
                        lines,
                    });
                }
                EditorEvent::Save => save = true,
                EditorEvent::CompletionAsked { id, at } => asked.push(("completion", at, Some(id))),
                EditorEvent::HoverAsked { id, at } => asked.push(("hover", at, Some(id))),
                // (A link in a language server's help: web addresses only, never a file or a scheme of its own)
                EditorEvent::LinkClicked(ref url) if url.starts_with("https://") || url.starts_with("http://") => links.push(url.clone()),
                _ => {}
            }
        }
        for url in links {
            self.call("open_url", serde_json::json!({ "url": url }), |result| match result {
                Ok(_) => Incoming::Wake,
                Err(err) => Incoming::Failed(err),
            });
        }
        if let Some(lines) = response.wants_tokens {
            self.highlight.send(Highlight::Lines {
                path: path.clone(),
                from: lines.start,
                to: lines.end,
            });
        }
        if changed {
            let tab = &mut self.tabs[at];
            tab.dirty = tab
                .editor
                .as_ref()
                .is_some_and(|editor| editor.text() != tab.saved);
            self.unsynced = Some(Instant::now());
            self.wake_after(DRAFT_DELAY);
        }
        if save && self.tabs[at].dirty {
            self.save(at, false);
        }
        for (kind, place, request) in asked {
            self.ask_help(at, kind, place, request);
        }
        if changed {
            self.after_typing(at, before);
        }
        if let Some(ask) = menu_ask {
            self.menu_asked(ui, at, ask);
        }
    }
}

impl Files {
    /// The language servers' errors and warnings in every file, each opening its place.
    fn problems_ui(&mut self, ui: &mut Ui) {
        if self.problems.is_empty() {
            ui.weak(
                "No problems. Language servers say what they find in the files open with them.",
            );
            return;
        }
        let mut chosen = None;
        let mut fix = None;
        // (One file is written with AI at a time)
        let busy = self.ai.job.is_some() || self.ai.fix.is_some();
        ui.scroll_area("problems", f32::INFINITY, |ui| {
            for (path, list) in &self.problems {
                ui.label(path);
                for (at, place) in list.iter().enumerate() {
                    let (severity, message) = place
                        .text
                        .split_once('\u{1}')
                        .unwrap_or(("error", place.text.as_str()));
                    let text = format!(
                        "{}:{}  {}: {}",
                        place.line + 1,
                        place.ch + 1,
                        severity,
                        message
                    );
                    ui.push_id(("problem", path, at), |ui| {
                        ui.horizontal(|ui| {
                            let r = ui.add_enabled(!busy, |ui| crate::widgets::button(ui, "Fix with AI", "info"));
                            ui.tooltip(&r, "Write the file with AI, asked to fix this problem, for you to check");
                            if r.clicked() {
                                fix = Some(place.clone());
                            }
                            if ui.selectable(false, &text).clicked() {
                                chosen = Some(place.clone());
                            }
                        });
                    });
                }
            }
        });
        if let Some(place) = chosen {
            self.go_to_place(place);
        }
        if let Some(place) = fix {
            self.fix_with_ai(place);
        }
    }

    /// Where a symbol is used, as Find References found, each opening its place.
    fn references_ui(&mut self, ui: &mut Ui) {
        ui.weak(&format!("{} references", self.references.len()));
        let mut chosen = None;
        ui.scroll_area("references", f32::INFINITY, |ui| {
            for place in &self.references {
                if ui
                    .selectable(
                        false,
                        &format!("{}:{}:{}", place.path, place.line + 1, place.ch + 1),
                    )
                    .clicked()
                {
                    chosen = Some(place.clone());
                }
            }
        });
        if let Some(place) = chosen {
            self.go_to_place(place);
        }
    }

    /// The file's language server: its state, and Go to Definition and Find References while it runs.
    fn lsp_ui(&mut self, ui: &mut Ui, at: usize) {
        let Some(status) = self.tabs[at].lsp.clone() else {
            return;
        };
        let language = status["language"].as_str().unwrap_or("Language");
        let state = status["state"].as_str().unwrap_or_default();
        let has = |feature: &str| {
            status["features"]
                .as_array()
                .is_some_and(|features| features.iter().any(|f| f.as_str() == Some(feature)))
        };
        ui.horizontal_wrapped(|ui| match state {
            "running" => {
                ui.weak(&format!("{language} language server"));
                if has("definition") && ui.button("Go to Definition").clicked() {
                    self.ask_where("definition");
                }
                if has("references") && ui.button("Find References").clicked() {
                    self.ask_where("references");
                }
                if has("rename")
                    && self.renaming.is_none()
                    && ui.button("Rename Symbol").clicked()
                {
                    self.renaming = Some(String::new());
                }
            }
            _ => {
                let message = status["message"]
                    .as_str()
                    .map(String::from)
                    .unwrap_or_else(|| format!("The {language} language server isn't running."));
                ui.wrapped_label(&message);
                if state == "untrusted" {
                    if self.lsp_trust.is_none() && crate::widgets::button(ui, "Trust and Start", "primary").clicked() {
                        self.lsp_trust = Some(self.tabs[at].path.clone());
                    }
                } else if (state == "missing" || state == "failed")
                    && crate::widgets::button(ui, "Open Languages", "primary").clicked()
                {
                    self.open_languages = true;
                }
            }
        });
        if let Some(path) = self
            .lsp_trust
            .clone()
            .filter(|path| *path == self.tabs[at].path)
        {
            // Asked in a dialog: Cancel at the left, the action at the right
            let mut open = true;
            let answer = crate::layout::DialogForm::new("Trust This Project?", &[crate::widgets::Action::new("Trust", "primary")]).width(520.0).show(ui, &mut open, |ui| {
                ui.wrapped_label(&format!("A language server reads the project and can run its code, such as build scripts. Trust this project to start {language}'s in it, and to run its scripts."));
            });
            if answer.cancelled {
                self.lsp_trust = None;
            }
            if answer.pressed == Some(0) {
                self.lsp_trust = None;
                self.lsp_after_trust = Some(path);
                self.trust_project();
            }
        }
        if let Some(mut name) = self.renaming.take() {
            let mut keep = true;
            let named = !name.trim().is_empty();
            let mut open = true;
            let answer = crate::layout::DialogForm::new("Rename Symbol", &[crate::widgets::Action::new("Rename", "primary").enabled(named)])
                .width(480.0)
                .hint((!named).then_some("Give it a new name."))
                .show(ui, &mut open, |ui| {
                    ui.wrapped_label("Rename the symbol at the caret, everywhere the language server finds it.");
                    crate::widgets::text_field_above(ui, "New name", &mut name, "New name", false);
                });
            if answer.cancelled {
                keep = false;
            }
            if answer.pressed == Some(0) && named {
                self.rename_symbol(name.trim());
                keep = false;
            }
            if keep {
                self.renaming = Some(name);
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many times a script's parameters were read from its text, on this thread.
    static SCRIPT_PARAMS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Files {
    /// Tab `at`'s script's parameters, read from its text only when the text (or the tab) changed since.
    fn script_params(&mut self, at: usize) -> Vec<crate::script::Param> {
        let Some(tab) = self.tabs.get(at) else { return Vec::new() };
        let Some(editor) = tab.editor.as_ref() else { return Vec::new() };
        let revision = editor.revision();
        if let Some((path, kept, params)) = &self.script_params
            && *path == tab.path
            && *kept == revision
        {
            return params.clone();
        }
        #[cfg(test)]
        SCRIPT_PARAMS_READ.with(|n| n.set(n.get() + 1));
        let params = crate::script::params(&editor.text());
        self.script_params = Some((tab.path.clone(), revision, params.clone()));
        params
    }

    /// A PowerShell script's tools: an input for each parameter, the command they give, and Run.
    fn script_ui(&mut self, ui: &mut Ui, at: usize) {
        let path = self.tabs[at].path.clone();
        let params = self.script_params(at);
        let mut values = self
            .params
            .get(&path)
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut changed = false;
        ui.horizontal_wrapped(|ui| {
            for param in &params {
                if param.switch {
                    let mut on = values
                        .get(&param.name)
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if crate::widgets::row_checkbox(ui, &mut on, &param.name).changed() {
                        values.insert(param.name.clone(), Value::Bool(on));
                        changed = true;
                    }
                } else {
                    let mut value = values
                        .get(&param.name)
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    if ui.text_edit(&mut value, &param.name).changed() {
                        values.insert(param.name.clone(), Value::String(value));
                        changed = true;
                    }
                }
            }
        });
        let root = taskproxy::shell_view::open_project(&self.app)
            .map(|project| project.path)
            .unwrap_or_default();
        let command = crate::script::command(&path, &root, self.full_path, &params, &values);
        ui.horizontal_wrapped(|ui| {
            crate::widgets::row_label(ui, &command);
            crate::widgets::row_checkbox(ui, &mut self.full_path, "Full path");
            if ui.button("Copy Command").clicked() {
                self.call(
                    "copy_text",
                    json!({ "text": command }),
                    |result| match result {
                        Ok(_) => Incoming::Changed {
                            note: String::from("Copied the command."),
                            dirs: Vec::new(),
                        },
                        Err(err) => Incoming::Failed(err),
                    },
                );
            }
            let has_values = values.values().any(|value| {
                value == &Value::Bool(true) || value.as_str().is_some_and(|text| !text.is_empty())
            });
            if has_values && ui.button("Clear Params").clicked() {
                values.clear();
                changed = true;
            }
            let dirty = self.tabs[at].dirty;
            if crate::widgets::button(ui, if dirty { "Save and Run" } else { "Run" }, "primary").clicked() {
                self.run(&path);
            }
        });
        if let Some(waiting) = self.trust.clone().filter(|waiting| *waiting == path) {
            // Asked in a dialog: Cancel at the left, the action at the right
            let mut open = true;
            let answer = crate::layout::DialogForm::new("Trust This Project?", &[crate::widgets::Action::new("Trust Project and Run", "primary")]).width(520.0).show(ui, &mut open, |ui| {
                ui.wrapped_label("This project isn't trusted to run its scripts yet. A project's scripts can do anything your user account can, so only trust one you know.");
            });
            if answer.cancelled {
                self.trust = None;
            }
            if answer.pressed == Some(0) {
                self.trust = Some(waiting);
                self.trust_and_run();
            }
        }
        if changed {
            self.params.insert(path, Value::Object(values));
            self.unsynced = Some(Instant::now());
            self.wake_after(DRAFT_DELAY);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fabric_ui::{Harness, Role};

    /// A project folder with a few files, opened in an app context as the app opens one.
    async fn project() -> (AppCtx, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join("src")).unwrap();
        std::fs::write(
            root.join("src/main.rs"),
            "fn main() {\n    println!(\"hi\");\n}\n",
        )
        .unwrap();
        std::fs::write(root.join("README.md"), "# Repo\r\n\r\nWords.\r\n").unwrap();
        std::fs::write(root.join(".gitignore"), "target/\n").unwrap();
        std::fs::create_dir_all(root.join("target")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(
            Ok(dir.path().join("data")),
            crate::host::TestHost::default(),
        );
        let path = root.to_string_lossy().replace('\\', "/");
        let args = Args::new(json!({ "project": { "name": "Repo", "path": path } })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args)
            .await
            .unwrap();
        (app, dir)
    }

    /// Draws frames until `done`, letting the services answer between them.
    async fn until(
        files: &std::rc::Rc<std::cell::RefCell<Files>>,
        harness: &mut Harness<'_>,
        done: impl Fn(&Files) -> bool,
    ) {
        tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                harness.step();
                if done(&files.borrow()) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the services answered");
    }

    fn screen(app: &AppCtx) -> (std::rc::Rc<std::cell::RefCell<Files>>, Harness<'static>) {
        let files = std::rc::Rc::new(std::cell::RefCell::new(Files::new(
            app.clone(),
            Arc::new(|| {}),
        )));
        let drawn = files.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1100.0, 800.0));
        (files, harness)
    }

    /// A test holding Files settles once what it asked for has ended, a file opened and highlighted included
    /// (2026-12-09: the highlighter ran as one task for as long as Files lived, counted as going all that time, so a
    /// test holding Files or the Shell never settled).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_test_holding_files_settles_once_a_file_opened_is_highlighted() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        crate::ui::settled(&mut harness).await;
        assert!(files.borrow().tabs.iter().any(|t| t.path == "src/main.rs" && t.editor.is_some()));
    }

    /// Deleting a folder closes the tabs of the files inside it once it's in the trash, dropping their unsaved changes,
    /// and leaves them open when it couldn't be deleted (2026-12-09: only a tab named by the folder's own path closed,
    /// so its files stayed open, their saves failing and their drafts kept).
    #[tokio::test(flavor = "multi_thread")]
    async fn deleting_a_folder_closes_the_tabs_of_the_files_inside_it_once_its_gone() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        files.borrow_mut().open("README.md");
        crate::ui::settled(&mut harness).await;
        let delete = |files: &std::rc::Rc<std::cell::RefCell<Files>>| {
            let mut files = files.borrow_mut();
            files.tabs.iter_mut().find(|t| t.path == "src/main.rs").unwrap().dirty = true;
            files.action = Some(Action::Delete(String::from("src")));
            files.run_action();
        };
        // A computer with no trash refuses: the tabs stay open
        taskproxy::os::play(&app).without_trash();
        delete(&files);
        crate::ui::settled(&mut harness).await;
        let paths = |files: &Files| files.tabs.iter().map(|t| t.path.clone()).collect::<Vec<_>>();
        assert_eq!(paths(&files.borrow()), ["src/main.rs", "README.md"], "kept while it isn't deleted");
        // Deleted: its file's tab closes, its changes with it
        taskproxy::os::play(&app);
        delete(&files);
        crate::ui::settled(&mut harness).await;
        assert_eq!(paths(&files.borrow()), ["README.md"]);
        assert!(!files.borrow().drafts.contains_key("src/main.rs"), "{:?}", files.borrow().drafts);
    }

    #[test]
    fn git_marks_cover_the_folders_above_a_change() {
        let lines: Vec<(String, String)> = [
            ("", " M src/main.rs"),
            ("", "?? notes.md"),
            ("sub", "D  gone.txt"),
            ("", "R  old.rs -> lib/new.rs"),
        ]
        .iter()
        .map(|(a, b)| (a.to_string(), b.to_string()))
        .collect();
        let marks = marks_of(&lines);
        assert_eq!(marks["src/main.rs"], 'M');
        assert_eq!(marks["src"], 'M');
        assert_eq!(marks["notes.md"], 'A');
        assert_eq!(marks["sub/gone.txt"], 'D');
        assert_eq!(marks["sub"], 'M');
        assert_eq!(marks["lib/new.rs"], 'M');
        assert!(!marks.contains_key("old.rs"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_tree_is_moved_through_opened_and_acted_on_from_the_keyboard() {
        use fabric_ui::Key;
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        harness.step();
        harness.focus(Role::TreeItem, "src").step();
        // Right opens a folder, then goes into it
        harness.press(Key::Right).step();
        assert!(files.borrow().expanded.contains("src"));
        until(&files, &mut harness, |files| files.folders.contains_key("src")).await;
        harness.step();
        harness.press(Key::Right).steps(2);
        assert_eq!(files.borrow().chosen.as_deref(), Some("src/main.rs"));
        // Enter opens a file
        harness.press(Key::Enter).step();
        until(&files, &mut harness, |files| files.tabs.iter().any(|t| t.path == "src/main.rs")).await;
        // Left goes to its folder, then closes it
        harness.focus(Role::TreeItem, "main.rs").step();
        harness.press(Key::Left).steps(2);
        assert_eq!(files.borrow().chosen.as_deref(), Some("src"));
        harness.press(Key::Left).step();
        assert!(!files.borrow().expanded.contains("src"));
        // Down chooses the next row; F2 renames and Delete deletes, each asking first
        harness.press(Key::Down).steps(2);
        assert_eq!(files.borrow().chosen.as_deref(), Some("target"));
        harness.press(Key::F2).step();
        assert!(matches!(&files.borrow().action, Some(Action::Rename(p)) if p == "target"));
        assert_eq!(files.borrow().name, "target");
        files.borrow_mut().action = None;
        // (A frame for the dialog to close and give focus back, as a person's next key would come after)
        harness.step();
        harness.focus(Role::TreeItem, "target").step();
        harness.press(Key::Delete).step();
        assert!(matches!(&files.borrow().action, Some(Action::Delete(p)) if p == "target"));
    }

    /// A tab dragged to a pane's right edge splits the file panel, each pane showing its file; the edge between them
    /// sizes them; a pane closes with its last tab; and the panes are kept with the project.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tab_dragged_to_an_edge_splits_the_panel_and_a_pane_closes_with_its_last_tab() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        files.borrow_mut().open("src/main.rs");
        files.borrow_mut().open("README.md");
        until(&files, &mut harness, |files| files.tabs.len() == 2 && files.tabs.iter().all(|t| t.editor.is_some())).await;
        harness.steps(2);
        // README.md's tab to the panel's right edge
        let tab = harness.get(Role::Tab, "README.md").rect.center();
        let panel = harness.get(Role::Code, "Contents of README.md").rect;
        harness.drag_at(tab, fabric_ui::vec2(panel.max.x - 10.0, panel.center().y), 10).steps(2);
        assert!(matches!(&files.borrow().panes, panes::Node::Split { across: true, .. }), "{:?}", files.borrow().panes);
        assert!(harness.query(Role::Code, "Contents of src/main.rs").is_some() && harness.query(Role::Code, "Contents of README.md").is_some(), "both show: {}", harness.tree().dump());
        assert_eq!(files.borrow().focus, vec![1], "the new pane has focus");
        harness.get(Role::Splitter, "Size the panes side by side");
        // Kept with the project
        files.borrow_mut().flush();
        let started = Instant::now();
        while taskproxy::shell_view::project_value(&app, "_explorer").is_none_or(|(_, e)| e["panes"]["kind"] != "split") {
            assert!(started.elapsed() < Duration::from_secs(60), "panes kept");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        // README.md's pane closes with its last tab, main.rs's taking its room
        harness.click(Role::Button, "Close README.md").steps(2);
        assert!(matches!(&files.borrow().panes, panes::Node::Pane { .. }), "{:?}", files.borrow().panes);
        assert_eq!(files.borrow().tabs.len(), 1);
    }

    /// The editor's find, replace, go to line and symbols, from their shortcuts, and its right-click menu, as the web
    /// Files' editor had them.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_editor_finds_replaces_goes_to_lines_and_symbols_and_has_a_menu() {
        use fabric_ui::{Key, Modifiers};
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        files.borrow_mut().open("src/main.rs");
        until(&files, &mut harness, |files| files.tabs.iter().any(|t| t.path == "src/main.rs" && t.editor.is_some())).await;
        harness.step();
        let editor = |files: &std::rc::Rc<std::cell::RefCell<Files>>| files.borrow().tabs.iter().find(|t| t.path == "src/main.rs").and_then(|t| t.editor.as_ref().map(|e| (e.text(), e.primary_selection()))).unwrap();
        // Ctrl+F, then Enter chooses the match
        harness.shortcut(Modifiers::COMMAND, Key::F).step();
        harness.type_text("println");
        harness.step();
        harness.press(Key::Enter).steps(2);
        let (_, chosen) = editor(&files);
        assert_eq!((chosen.anchor.line, chosen.anchor.ch, chosen.head.ch), (1, 4, 11), "println chosen");
        assert!(harness.query(Role::Label, "1 of 1").is_some(), "{}", harness.tree().dump());
        // Ctrl+H, Replace All
        harness.shortcut(Modifiers::COMMAND, Key::H).step();
        harness.focus(Role::TextInput, "Replace with");
        harness.type_text("eprintln");
        harness.click(Role::Button, "Replace All").step();
        assert!(editor(&files).0.contains("eprintln!(\"hi\")"));
        assert!(files.borrow().tabs.iter().any(|t| t.path == "src/main.rs" && t.dirty), "unsaved, to save or revert");
        // Escape closes the bar
        harness.focus(Role::TextInput, "Find");
        harness.press(Key::Escape).step();
        assert!(harness.query(Role::TextInput, "Find").is_none());
        // Ctrl+G goes to a line
        harness.shortcut(Modifiers::COMMAND, Key::G).step();
        harness.type_text("3");
        harness.step();
        harness.press(Key::Enter).steps(2);
        assert_eq!(editor(&files).1.head.line, 2);
        // Ctrl+Shift+O lists what the file defines, read from its text without a language server
        harness.shortcut(Modifiers { shift: true, ..Modifiers::COMMAND }, Key::O).step();
        harness.click(Role::ToggleButton, "main  fn").steps(2);
        assert_eq!(editor(&files).1.head.line, 0);
        // The right-click menu: Select All
        harness.right_click(Role::Code, "Contents of src/main.rs").step();
        harness.click(Role::MenuItem, "Select All").step();
        let (text, chosen) = editor(&files);
        assert_eq!(chosen.anchor, fabric_ui::widgets::code_editor::Pos { line: 0, ch: 0 });
        assert_eq!(chosen.head.line, text.lines().count().max(1) - 1 + usize::from(text.ends_with('\n')));
        // F2 without a language server says why it can't rename
        harness.focus(Role::Code, "Contents of src/main.rs");
        harness.press(Key::F2).step();
        assert!(files.borrow().note.as_deref().is_some_and(|n| n.contains("language server")));
    }

    /// A file made outside Task Proxy shows once the window comes back into focus, as the web app's Files did.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_tree_is_read_again_when_the_window_comes_back_into_focus() {
        let (app, dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        harness.step();
        std::fs::write(dir.path().join("repo/NOTES.md"), "made elsewhere").unwrap();
        window_focused();
        harness.step();
        until(&files, &mut harness, |files| files.folders[""].iter().any(|e| e.name == "NOTES.md")).await;
    }

    /// While the name filter waits for typing to pause, each frame asks for one when it's due (a task a frame
    /// waking the window piled up: every frame drawn meanwhile added another).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_name_filter_asks_for_a_frame_when_its_due() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        harness.step();
        {
            let mut files = files.borrow_mut();
            files.filter = String::from("main");
            files.filter_changed = Some(Instant::now());
        }
        for _ in 0..3 {
            let after = harness.step().repaint_after;
            assert!(after.is_some_and(|s| s <= FILTER_DELAY.as_secs_f64()), "{after:?}");
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_name_filter_lists_the_files_it_finds_and_the_menu_renames_one() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        {
            let mut files = files.borrow_mut();
            files.filter = String::from("main");
            files.filter_changed = Some(Instant::now() - FILTER_DELAY);
        }
        until(&files, &mut harness, |files| files.named.is_some()).await;
        harness.step();
        assert_eq!(files.borrow().named.as_deref(), Some(&[String::from("src/main.rs")][..]));
        assert!(harness.query(Role::TreeItem, "main.rs").is_some());
        assert!(harness.query(Role::TreeItem, "README.md").is_none());
        // Cleared, the tree shows again
        {
            let mut files = files.borrow_mut();
            files.filter.clear();
            files.filter_changed = Some(Instant::now() - FILTER_DELAY);
        }
        harness.step();
        harness.step();
        assert!(harness.query(Role::TreeItem, "README.md").is_some());
        harness.right_click(Role::TreeItem, "README.md").step();
        harness.click(Role::MenuItem, "Rename").step();
        assert!(matches!(files.borrow().action, Some(Action::Rename(ref path)) if path == "README.md"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn the_tree_lists_the_project_dims_ignored_entries_and_opens_a_file_highlighted() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        harness.step();
        assert!(harness.query(Role::TreeItem, "src").is_some());
        assert!(harness.query(Role::TreeItem, "README.md").is_some());
        assert!(harness.query(Role::TreeItem, "target").is_some());
        files.borrow_mut().hide_ignored = true;
        harness.step();
        assert!(harness.query(Role::TreeItem, "target").is_none());
        harness.click(Role::TreeItem, "README.md").step();
        until(&files, &mut harness, |files| {
            files.tabs.first().is_some_and(|tab| tab.editor.is_some())
        })
        .await;
        // The services highlight the lines shown: the heading is a heading.
        until(&files, &mut harness, |files| {
            files.tabs[0]
                .editor
                .as_ref()
                .is_some_and(|editor| editor.tokens(0).is_some())
        })
        .await;
        let readme = files.borrow();
        let tab = &readme.tabs[0];
        let heading = fabric_ui::widgets::code_editor::code_class("heading");
        assert!(
            tab.editor
                .as_ref()
                .unwrap()
                .tokens(0)
                .unwrap()
                .iter()
                .any(|(_, class)| *class == heading),
            "{:?}",
            tab.editor.as_ref().unwrap().tokens(0)
        );
        // Line endings are kept to save with, and the text is held with `\n`.
        assert_eq!(
            (tab.eol.as_str(), tab.saved.as_str()),
            ("crlf", "# Repo\n\nWords.\n")
        );
        assert!(!tab.dirty);
    }

    /// A tab chosen shows its file in the tree: its folders opened, the file chosen and scrolled into sight
    /// (2026-12-07: the tree stayed on the file chosen before).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_tab_chosen_shows_its_file_chosen_in_the_tree() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        {
            let mut files = files.borrow_mut();
            files.open("src/main.rs");
            files.open("README.md");
            files.expanded.remove("src");
        }
        harness.step();
        assert!(harness.query(Role::TreeItem, "main.rs").is_none(), "src closed");
        harness.click(Role::Tab, "main.rs").step();
        until(&files, &mut harness, |files| files.folders.contains_key("src")).await;
        harness.step();
        assert_eq!(files.borrow().chosen.as_deref(), Some("src/main.rs"));
        assert_eq!(harness.get(Role::TreeItem, "main.rs").selected, Some(true), "{}", harness.tree().dump());
        assert_ne!(harness.get(Role::TreeItem, "README.md").selected, Some(true));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_change_is_kept_as_a_draft_and_saved_with_the_files_own_line_endings() {
        let (app, dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        files.borrow_mut().open("README.md");
        until(&files, &mut harness, |files| {
            files.tabs.first().is_some_and(|tab| tab.editor.is_some())
        })
        .await;
        {
            let mut files = files.borrow_mut();
            let tab = &mut files.tabs[0];
            tab.editor
                .as_mut()
                .unwrap()
                .set_text("# Repo\n\nMore words.\n");
            tab.dirty = true;
        }
        files.borrow_mut().unsynced = Some(Instant::now() - DRAFT_DELAY);
        harness.step();
        // Kept in the project's data, as the web Files keeps drafts.
        until(&files, &mut harness, |_| {
            taskproxy::shell_view::project_value(&app, "_fileDrafts").is_some_and(|(_, drafts)| {
                drafts["README.md"]["text"] == json!("# Repo\n\nMore words.\n")
            })
        })
        .await;
        let (_, explorer) = taskproxy::shell_view::project_value(&app, "_explorer").unwrap();
        assert_eq!(explorer["open"], json!(["README.md"]));
        assert_eq!(explorer["active"], json!("README.md"));
        files.borrow_mut().save(0, false);
        until(&files, &mut harness, |files| !files.tabs[0].dirty).await;
        let written = std::fs::read_to_string(dir.path().join("repo/README.md")).unwrap();
        assert_eq!(written, "# Repo\r\n\r\nMore words.\r\n");
    }

    /// Ctrl+S saves the file shown with focus anywhere in Files, not only in its editor (2026-12-06: with focus in the
    /// tree or a bar it did nothing).
    #[tokio::test(flavor = "multi_thread")]
    async fn ctrl_s_saves_the_file_shown_with_focus_outside_its_editor() {
        let (app, dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        until(&files, &mut harness, |files| files.tabs.first().is_some_and(|tab| tab.editor.is_some())).await;
        {
            let mut files = files.borrow_mut();
            files.tabs[0].editor.as_mut().unwrap().set_text("// saved by keys\n");
            files.tabs[0].dirty = true;
        }
        harness.step();
        assert!(harness.focused().is_none(), "focus isn't in the editor");
        harness.shortcut(fabric_ui::Modifiers::COMMAND, fabric_ui::Key::S);
        until(&files, &mut harness, |files| !files.tabs[0].dirty).await;
        assert_eq!(std::fs::read_to_string(dir.path().join("repo/src/main.rs")).unwrap(), "// saved by keys\n");
    }

    /// Open in Files (from a page's picture, or the Git Controller) opens the file in a tab, shown, its folders open.
    #[test]
    fn opening_a_file_in_files_adds_its_tab_and_opens_its_folders() {
        let explorer = explorer_opening(json!({ "open": ["a.txt"], "expanded": ["src"] }), ".taskproxy/media/a.webm");
        assert_eq!(explorer["open"], json!(["a.txt", ".taskproxy/media/a.webm"]));
        assert_eq!(explorer["active"], json!(".taskproxy/media/a.webm"));
        assert_eq!(explorer["expanded"], json!([".taskproxy", ".taskproxy/media", "src"]));
        assert_eq!(explorer_opening(Value::Null, "b.md")["open"], json!(["b.md"]));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_changed_on_disk_asks_before_it_is_overwritten() {
        let (app, dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        until(&files, &mut harness, |files| {
            files.tabs.first().is_some_and(|tab| tab.editor.is_some())
        })
        .await;
        std::fs::write(dir.path().join("repo/src/main.rs"), "fn main() {}\n").unwrap();
        {
            let mut files = files.borrow_mut();
            files.tabs[0].editor.as_mut().unwrap().set_text("// mine\n");
            files.tabs[0].dirty = true;
            files.save(0, false);
        }
        until(&files, &mut harness, |files| files.tabs[0].conflict).await;
        harness.step();
        assert!(harness.query(Role::Button, "Overwrite").is_some());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("repo/src/main.rs")).unwrap(),
            "fn main() {}\n"
        );
        harness.click(Role::Button, "Overwrite").step();
        until(&files, &mut harness, |files| {
            !files.tabs[0].conflict && !files.tabs[0].dirty
        })
        .await;
        assert_eq!(
            std::fs::read_to_string(dir.path().join("repo/src/main.rs")).unwrap(),
            "// mine\n"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn new_files_are_made_in_the_folder_chosen_and_a_search_match_opens_at_its_place() {
        let (app, dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        files.borrow_mut().chosen = Some(String::from("src"));
        harness.step();
        harness.click(Role::Button, "New File").steps(2);
        // Asked in a dialog, Create pressable once it has a name
        harness.get(Role::Dialog, "New File");
        assert!(harness.get(Role::Button, "Create").disabled, "nothing named yet");
        harness.get_label("Give it a name.");
        files.borrow_mut().name = String::from("lib.rs");
        harness.step();
        harness.click(Role::Button, "Create").step();
        until(&files, &mut harness, |files| {
            files.note.as_deref() == Some("Made src/lib.rs.")
        })
        .await;
        assert!(dir.path().join("repo/src/lib.rs").is_file());
        // Search Every File asks for the header's Search; a match it found opens at its place
        harness.click(Role::Button, "Search Every File").step();
        assert_eq!(files.borrow_mut().open_search.take(), Some(String::new()));
        files.borrow_mut().go_to_place(Place { path: String::from("src/main.rs"), line: 1, ch: 4, end_line: 1, end_ch: 11, text: String::from("println") });
        until(&files, &mut harness, |files| {
            files.pending_place.is_none() && files.tabs.iter().any(|tab| tab.editor.is_some())
        })
        .await;
        let files = files.borrow();
        let tab = files
            .tabs
            .iter()
            .find(|tab| tab.path == "src/main.rs")
            .unwrap();
        let editor = tab.editor.as_ref().unwrap();
        let chosen = editor.primary_selection();
        assert_eq!(editor.text_between(chosen.anchor, chosen.head), "println");
    }

    /// A search result opens its file with its match chosen and marked first (the one scrolled to), every other
    /// place the text is in the file marked too, in any case as the search was; Escape in the editor takes the marks
    /// away.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_search_result_marks_its_match_and_the_files_other_places_until_escape() {
        let (app, dir) = project().await;
        let lines: Vec<String> = (0..300).map(|n| match n {
            3 => String::from("the Rollout begins"),
            150 => String::from("    rollout(now);"),
            280 => String::from("ROLLOUT done"),
            _ => format!("line {n}"),
        }).collect();
        std::fs::write(dir.path().join("repo/src/notes.txt"), lines.join("\n")).unwrap();
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        let place = Place { path: String::from("src/notes.txt"), line: 150, ch: 4, end_line: 150, end_ch: 11, text: String::new() };
        files.borrow_mut().go_to_found(place, fabric_ui::widgets::Found::new("rollout", false));
        until(&files, &mut harness, |files| files.pending_place.is_none() && files.tabs.iter().any(|tab| tab.path == "src/notes.txt" && tab.editor.is_some())).await;
        harness.step();
        {
            let files = files.borrow();
            let editor = files.tabs.iter().find(|tab| tab.path == "src/notes.txt").and_then(|tab| tab.editor.as_ref()).unwrap();
            let chosen = editor.primary_selection();
            assert_eq!(editor.text_between(chosen.anchor, chosen.head), "rollout");
            let marked: Vec<(usize, String)> = editor.marks().iter().map(|(a, b)| (a.line, editor.text_between(*a, *b))).collect();
            assert_eq!(marked, vec![(3, String::from("Rollout")), (150, String::from("rollout")), (280, String::from("ROLLOUT"))]);
            assert!(files.has_found());
        }
        harness.click(Role::Code, "Contents of src/notes.txt").step();
        harness.press(fabric_ui::Key::Escape).step();
        assert!(!files.borrow().has_found(), "Escape takes the marks away");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_another_screen_chose_opens_as_the_git_controllers_open_in_files_does() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        // The web page sets the open project's `_explorer`, as Open in Files does.
        let id = taskproxy::shell_view::project_value(&app, "_explorer")
            .unwrap()
            .0;
        let patch = json!({ "set": { "_explorer": { "open": ["src/main.rs"], "active": "src/main.rs", "expanded": [] } } });
        let args = Args::new(json!({ "id": id, "patch": patch, "screen": "web" })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "patch_project_data", args)
            .await
            .unwrap();
        until(&files, &mut harness, |files| {
            files
                .tabs
                .iter()
                .any(|tab| tab.path == "src/main.rs" && tab.editor.is_some())
        })
        .await;
        assert_eq!(
            files
                .borrow()
                .active
                .map(|at| files.borrow().tabs[at].path.clone()),
            Some(String::from("src/main.rs"))
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_tabs_close_button_inside_it_closes_that_file_and_unsaved_tabs_are_marked() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        for path in ["README.md", "src/main.rs"] {
            files.borrow_mut().open(path);
        }
        until(&files, &mut harness, |files| {
            files.tabs.iter().all(|tab| tab.editor.is_some())
        })
        .await;
        {
            let mut files = files.borrow_mut();
            files.tabs[0].editor.as_mut().unwrap().set_text("changed");
            files.tabs[0].dirty = true;
        }
        harness.step();
        // Each open file is a tab, the one with unsaved changes marked
        let readme = harness.get(Role::Tab, "README.md");
        assert_eq!(readme.description.as_deref(), Some("Unsaved changes"));
        let main = harness.get(Role::Tab, "main.rs");
        assert_eq!(main.description, None);
        assert_eq!(main.selected, Some(true), "the file shown is the chosen tab");
        // Its close button is inside the tab, and closes only that file, keeping its change as a draft
        let close = harness.get(Role::Button, "Close README.md");
        assert_eq!(close.parent, Some(readme.id));
        harness.click(Role::Button, "Close README.md").step();
        let open: Vec<String> = files.borrow().tabs.iter().map(|tab| tab.path.clone()).collect();
        assert_eq!(open, vec!["src/main.rs"]);
        assert!(harness.query(Role::Tab, "README.md").is_none());
        assert_eq!(files.borrow().drafts["README.md"]["text"], json!("changed"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_tabs_menu_closes_the_others_or_those_to_one_side_keeping_their_changes() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        for path in ["README.md", "src/main.rs", ".gitignore"] {
            files.borrow_mut().open(path);
        }
        until(&files, &mut harness, |files| {
            files.tabs.iter().all(|tab| tab.editor.is_some())
        })
        .await;
        {
            let mut files = files.borrow_mut();
            files.tabs[0].editor.as_mut().unwrap().set_text("changed");
            files.tabs[0].dirty = true;
        }
        harness.step();
        harness.right_click(Role::Tab, "main.rs").step();
        harness.click(Role::MenuItem, "Close to the Right").step();
        let open = |files: &std::rc::Rc<std::cell::RefCell<Files>>| {
            files
                .borrow()
                .tabs
                .iter()
                .map(|tab| tab.path.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(open(&files), vec!["README.md", "src/main.rs"]);
        harness.right_click(Role::Tab, "main.rs").step();
        harness.click(Role::MenuItem, "Close Others").step();
        assert_eq!(open(&files), vec!["src/main.rs"]);
        // README.md's change is kept as a draft, as when its tab closes in the web Files.
        assert_eq!(files.borrow().drafts["README.md"]["text"], json!("changed"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_script_runs_with_its_parameters_once_its_project_is_trusted() {
        let (app, dir) = project().await;
        // (PowerShell played)
        let runs = crate::testing::play_pwsh(&app, |_, _| 0);
        std::fs::write(
            dir.path().join("repo/greet.ps1"),
            "param([string]$Name, [switch]$Loud)\nWrite-Host \"Hello $Name\"\n",
        )
        .unwrap();
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("greet.ps1");
        until(&files, &mut harness, |files| {
            files.tabs.first().is_some_and(|tab| tab.editor.is_some())
        })
        .await;
        harness.step();
        assert!(harness.query(Role::CheckBox, "Loud").is_some());
        files
            .borrow_mut()
            .params
            .insert("greet.ps1".into(), json!({ "Name": "Erik", "Loud": true }));
        harness.step();
        assert!(
            harness
                .query(Role::Label, "& './greet.ps1' -Name 'Erik' -Loud")
                .is_some()
        );
        // A project's own script runs only once the project is trusted, which the user is asked for.
        harness.click(Role::Button, "Run").step();
        until(&files, &mut harness, |files| files.trust.is_some()).await;
        harness.step();
        harness.click(Role::Button, "Trust Project and Run").step();
        until(&files, &mut harness, |files| files.started.is_some()).await;
        assert_eq!(files.borrow().started.as_deref(), Some("greet.ps1"));
        let trusted = taskproxy::shell_view::app_value(&app, "app-trusted-projects");
        assert_eq!(
            trusted,
            json!([dir.path().join("repo").to_string_lossy().replace('\\', "/")])
        );
        tokio::time::timeout(Duration::from_secs(60), async {
            while runs.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("the script started");
        let ran = runs.lock().unwrap()[0].clone();
        assert!(ran.script.contains("Write-Host \"Hello $Name\""), "{ran:?}");
        assert_eq!(ran.args, ["-Name", "Erik", "-Loud"]);
    }

    /// Each problem has Fix with AI, which opens its file and writes it with AI asked to fix that problem.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_problems_fix_with_ai_writes_its_file_asked_to_fix_it() {
        let (app, _dir) = project().await;
        let on = Args::new(json!({ "patch": { "set": { "app-ai-integrations": { "files": true } } }, "screen": "test" })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", on).await.unwrap();
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        files.borrow_mut().open("README.md");
        until(&files, &mut harness, |files| files.ai.models.is_some()).await;
        {
            let mut files = files.borrow_mut();
            files.ai.models = Some(vec![ai_write::AiModel { provider: "p2".into(), model: "qwen".into(), label: "p2: qwen".into(), command: false }]);
            let place = Place { path: String::from("src/main.rs"), line: 1, ch: 4, end_line: 1, end_ch: 11, text: String::from("warning\u{1}The macro is never used.") };
            files.problems.insert(String::from("src/main.rs"), vec![place]);
        }
        harness.step();
        harness.click(Role::Button, "Fix with AI").step();
        // (Sent once its file is open: with no provider set up here, the services refuse it)
        until(&files, &mut harness, |files| files.ai.fix.is_none() && (files.ai.job.is_some() || files.note.is_some())).await;
        let files = files.borrow();
        assert!(files.ai.job.as_ref().is_none_or(|job| job.path == "src/main.rs"));
        assert!(files.note.as_deref().is_none_or(|note| !note.starts_with("Set up") && !note.starts_with("Say what")), "{:?}", files.note);
        assert_eq!(files.ai.asked, "Fix this warning at line 2, column 5: The macro is never used.");
        assert!(files.tabs.iter().any(|tab| tab.path == "src/main.rs"), "its file opened");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_is_written_with_ai_as_one_undoable_change_only_when_it_didnt_change_meanwhile()
    {
        let (app, _dir) = project().await;
        let on = Args::new(json!({ "patch": { "set": { "app-ai-integrations": { "files": true } } }, "screen": "test" }))
            .unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "patch_app_data", on)
            .await
            .unwrap();
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        until(&files, &mut harness, |files| {
            files.tabs.first().is_some_and(|tab| tab.editor.is_some())
        })
        .await;
        // With no provider set up, the row says where to set one up.
        until(&files, &mut harness, |files| files.ai.models.is_some()).await;
        harness.step();
        assert!(
            harness
                .query(
                    Role::Label,
                    "Set up an AI provider in Settings' AI tab to write files with AI."
                )
                .is_some()
        );
        let model = |provider: &str, model: &str, command: bool| ai_write::AiModel {
            provider: provider.into(),
            model: model.into(),
            label: format!("{provider}: {model}"),
            command,
        };
        files.borrow_mut().ai.models =
            Some(vec![model("p1", "opus", true), model("p2", "qwen", false)]);
        files.borrow_mut().ai.asked = String::from("Say bye");
        harness.step();
        // Its Instructions for AI opens the files' own (2026-12-05: the native row had no Instructions button).
        harness.click(Role::Button, crate::ai_instructions::LABEL).step();
        harness.step();
        harness.get(Role::Dialog, crate::ai_instructions::LABEL);
        assert!(harness.query(Role::Tab, "Shared").is_some());
        assert!(harness.query(Role::Tab, "Scripts").is_none(), "a file that isn't a script has the files' instructions");
        harness.click(Role::Button, "Done").step();
        harness.step();
        // A provider that runs in the project's folder asks for the project to be trusted first.
        harness.click(Role::Button, "Write with AI").step();
        assert!(files.borrow().ai.trust);
        assert!(files.borrow().ai.job.is_none());
        harness.step();
        harness.click(Role::Button, "Cancel").step();
        assert!(!files.borrow().ai.trust);
        // Another sends the file and what was asked; with no provider set up here, the services refuse it.
        files.borrow_mut().ai.chosen = Some((String::from("p2"), String::from("qwen")));
        files.borrow_mut().write_with_ai();
        let job = files.borrow().ai.job.clone().unwrap();
        assert_eq!(job.path, "src/main.rs");
        assert_eq!(job.from, "fn main() {\n    println!(\"hi\");\n}\n");
        until(&files, &mut harness, |files| files.ai.job.is_none()).await;
        assert!(
            files
                .borrow()
                .note
                .as_deref()
                .is_some_and(|note| note.contains("isn't set up any more"))
        );
        // A draft that comes back replaces the text as one change to undo, not saved.
        files
            .borrow_mut()
            .use_draft(job.clone(), Ok(String::from("fn main() {}\r\n")));
        {
            let files = files.borrow();
            let editor = files.tabs[0].editor.as_ref().unwrap();
            assert_eq!(editor.text(), "fn main() {}\n");
            assert!(editor.can_undo());
            assert!(files.tabs[0].dirty);
        }
        // One written from text that has changed since is not used.
        files
            .borrow_mut()
            .use_draft(job.clone(), Ok(String::from("fn other() {}\n")));
        assert_eq!(
            files.borrow().tabs[0].editor.as_ref().unwrap().text(),
            "fn main() {}\n"
        );
        assert!(
            files
                .borrow()
                .note
                .as_deref()
                .is_some_and(|note| note.starts_with("main.rs changed while AI was writing"))
        );
        // One for a file whose tab was closed meanwhile waits with its drafts.
        let readme = ai_write::AiJob {
            path: String::from("README.md"),
            from: String::from("# Repo"),
            ..job
        };
        files
            .borrow_mut()
            .use_draft(readme, Ok(String::from("# Repo\n\nMore words.\n")));
        assert_eq!(
            files.borrow().drafts["README.md"]["text"],
            json!("# Repo\n\nMore words.\n")
        );
    }

    /// A run waiting for its file's save is dropped when that save fails or meets a conflict, so a later save made for
    /// itself doesn't run the script unasked; and what waits for trust runs on the trust's own answer only, and is
    /// dropped when trusting fails (2026-12-09: any file action's answer ran it, and a failure left it waiting).
    #[tokio::test(flavor = "multi_thread")]
    async fn what_waits_for_a_save_or_trust_goes_only_with_that_answer() {
        let (app, _dir) = project().await;
        let (files, _harness) = screen(&app);
        let mut files = files.borrow_mut();
        files.run_after_save = Some(String::from("greet.ps1"));
        files.receive(Incoming::Conflict { path: String::from("greet.ps1") });
        assert_eq!(files.run_after_save, None, "dropped on a conflict");
        files.run_after_save = Some(String::from("greet.ps1"));
        files.receive(Incoming::SaveFailed { path: String::from("other.ps1"), err: String::from("Denied") });
        assert!(files.run_after_save.is_some(), "another file's failure leaves it");
        files.receive(Incoming::SaveFailed { path: String::from("greet.ps1"), err: String::from("Denied") });
        assert_eq!(files.run_after_save, None, "dropped on a failed save");
        assert_eq!(files.note.as_deref(), Some("Denied"));
        let arm = |files: &mut Files| {
            files.run_after_trust = Some(String::from("greet.ps1"));
            files.lsp_after_trust = Some(String::from("src/main.rs"));
            files.ai.after_trust = true;
        };
        arm(&mut files);
        files.receive(Incoming::Changed { note: String::from("Copied the command."), dirs: Vec::new() });
        assert!(files.run_after_trust.is_some() && files.lsp_after_trust.is_some() && files.ai.after_trust, "another answer runs nothing");
        files.receive(Incoming::Trusted(Err(String::from("Couldn't save"))));
        assert!(files.run_after_trust.is_none() && files.lsp_after_trust.is_none() && !files.ai.after_trust, "dropped when trust fails");
        files.run_after_trust = Some(String::from("greet.ps1"));
        files.lsp_after_trust = Some(String::from("src/main.rs"));
        files.receive(Incoming::Trusted(Ok(())));
        assert!(files.run_after_trust.is_none() && files.lsp_after_trust.is_none(), "run once trusted");
        assert_eq!(files.note.as_deref(), Some("Trusted this project to run its scripts."));
    }

    /// A file's draft is forgotten only once it shows in its tab: a read that failed, or came after the tab closed,
    /// lost it (2026-12-09).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_draft_is_kept_until_its_file_shows_it() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        let draft = json!({ "text": "Kept words.\n", "saved": "# Repo\n\nWords.\n", "hash": "" });
        files.borrow_mut().drafts.insert(String::from("gone.md"), draft.clone());
        files.borrow_mut().drafts.insert(String::from("README.md"), draft);
        // A read that fails keeps it
        files.borrow_mut().open("gone.md");
        until(&files, &mut harness, |files| files.tabs.iter().any(|tab| tab.path == "gone.md" && tab.not_text.is_some())).await;
        assert!(files.borrow().drafts.contains_key("gone.md"), "kept after a failed read");
        // And dropped from the failed read's view when asked (2026-12-09: nothing could drop it, so the file stayed
        // marked unsaved for good)
        let gone = files.borrow().tabs.iter().position(|tab| tab.path == "gone.md");
        files.borrow_mut().active = gone;
        crate::ui::settled(&mut harness).await;
        harness.click(Role::Button, "Discard kept changes");
        crate::ui::settled(&mut harness).await;
        assert!(!files.borrow().drafts.contains_key("gone.md"), "dropped when asked");
        assert!(!files.borrow().is_unsaved("gone.md"));
        assert!(files.borrow().drafts.contains_key("README.md"), "only its own");
        // A read for a tab closed meanwhile keeps it
        files.borrow_mut().receive(Incoming::Read { path: String::from("README.md"), value: Ok(json!({ "text": "# Repo\n", "hash": "h" })) });
        assert!(files.borrow().drafts.contains_key("README.md"), "kept when its tab isn't open");
        // Shown, it's forgotten
        files.borrow_mut().open("README.md");
        until(&files, &mut harness, |files| files.tabs.iter().any(|tab| tab.path == "README.md" && tab.editor.is_some())).await;
        let files = files.borrow();
        let tab = files.tabs.iter().find(|tab| tab.path == "README.md").unwrap();
        assert_eq!(tab.editor.as_ref().unwrap().text(), "Kept words.\n");
        assert!(!files.drafts.contains_key("README.md"), "forgotten once shown");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_language_server_waiting_for_trust_starts_once_trusted_and_a_missing_one_opens_languages()
     {
        let (app, dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        until(&files, &mut harness, |files| {
            files.tabs.first().is_some_and(|tab| tab.editor.is_some())
        })
        .await;
        // Its opening's answer (no language server here) comes before its highlighting, so after that, nothing
        // replaces the state set here.
        until(&files, &mut harness, |files| {
            files.tabs[0]
                .editor
                .as_ref()
                .is_some_and(|editor| editor.tokens(0).is_some())
        })
        .await;
        files.borrow_mut().receive(Incoming::Lsp {
            path: "src/main.rs".into(),
            status: json!({ "language": "Rust", "state": "untrusted", "message": "Trust this project to start Rust's language server." }),
        });
        harness.step();
        harness.click(Role::Button, "Trust and Start").step();
        harness.step();
        // Cancel on the left leaves it as it was.
        harness.click(Role::Button, "Cancel").step();
        assert_eq!(files.borrow().lsp_trust, None);
        harness.click(Role::Button, "Trust and Start").step();
        harness.step();
        harness.click(Role::Button, "Trust").step();
        // Trusted, the file is opened with its language server again: this project has no language pack, so it
        // answers that there is none.
        until(&files, &mut harness, |files| files.tabs[0].lsp.is_none()).await;
        assert_eq!(
            taskproxy::shell_view::app_value(&app, "app-trusted-projects"),
            json!([dir.path().join("repo").to_string_lossy().replace('\\', "/")])
        );
        files.borrow_mut().receive(Incoming::Lsp {
            path: "src/main.rs".into(),
            status: json!({ "language": "Rust", "state": "missing", "message": "rust-analyzer isn't installed." }),
        });
        harness.step();
        harness.click(Role::Button, "Open Languages").step();
        assert!(files.borrow().open_languages);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_entry_dragged_onto_a_folder_moves_there_with_its_tab_and_unsaved_changes() {
        let (app, dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("README.md");
        until(&files, &mut harness, |files| {
            files.folders.contains_key("")
                && files.tabs.first().is_some_and(|tab| tab.editor.is_some())
        })
        .await;
        {
            let mut files = files.borrow_mut();
            let tab = &mut files.tabs[0];
            let editor = tab.editor.as_mut().unwrap();
            editor.apply_edit(
                vec![fabric_ui::widgets::code_editor::Change::insert(
                    fabric_ui::widgets::code_editor::Pos::new(0, 0),
                    "Moved. ",
                )],
                Vec::new(),
                0.0,
            );
            tab.dirty = true;
        }
        harness.step();
        let centre = |rect: Rect| (rect.min + rect.max) * 0.5;
        let from = centre(harness.get_label("README.md").rect);
        let to = centre(harness.get_label("src").rect);
        harness.drag_at(from, to, 8);
        // Its tab opens again where it is now, with the changes it had, not saved.
        until(&files, &mut harness, |files| {
            files
                .tabs
                .iter()
                .any(|tab| tab.path == "src/README.md" && tab.editor.is_some())
        })
        .await;
        assert!(dir.path().join("repo/src/README.md").exists());
        assert!(!dir.path().join("repo/README.md").exists());
        {
            let files = files.borrow();
            let tab = files
                .tabs
                .iter()
                .find(|tab| tab.path == "src/README.md")
                .unwrap();
            assert!(
                tab.editor
                    .as_ref()
                    .unwrap()
                    .text()
                    .starts_with("Moved. # Repo")
            );
            assert!(tab.dirty);
            assert!(!files.tabs.iter().any(|tab| tab.path == "README.md"));
        }
        // While one is dragged, a row below the tree takes it back to the project's top folder.
        until(&files, &mut harness, |files| {
            files
                .folders
                .get("src")
                .is_some_and(|entries| entries.iter().any(|entry| entry.name == "README.md"))
        })
        .await;
        harness.step();
        // A folder opens when its row is clicked, as the web tree's do.
        harness.click(Role::TreeItem, "src").step();
        until(&files, &mut harness, |files| files.expanded.contains("src")).await;
        harness.step();
        let from = centre(harness.get_label("README.md").rect);
        harness.drag_hold(from, from + vec2(0.0, 40.0));
        let top = centre(
            harness
                .get_label("Drop here to move to the project's top folder")
                .rect,
        );
        harness.release_at(top);
        until(&files, &mut harness, |files| {
            files
                .tabs
                .iter()
                .any(|tab| tab.path == "README.md" && tab.editor.is_some())
        })
        .await;
        assert!(dir.path().join("repo/README.md").exists());
    }

    #[test]
    fn a_path_inside_a_moved_folder_moves_with_it() {
        assert_eq!(renamed("a/b", "a", "c/a").as_deref(), Some("c/a/b"));
        assert_eq!(renamed("a", "a", "c/a").as_deref(), Some("c/a"));
        assert_eq!(renamed("ab", "a", "c/a"), None);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_image_opens_as_a_preview_and_is_freed_when_its_tab_closes() {
        let (app, dir) = project().await;
        // A PNG two pixels wide: blue, then red
        let png: &[u8] = &[
            137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 2, 0, 0, 0, 1,
            8, 6, 0, 0, 0, 244, 34, 127, 138, 0, 0, 0, 16, 73, 68, 65, 84, 120, 156, 99, 96, 96,
            248, 255, 255, 63, 144, 0, 0, 15, 249, 3, 253, 29, 51, 51, 112, 0, 0, 0, 0, 73, 69, 78,
            68, 174, 66, 96, 130,
        ];
        std::fs::write(dir.path().join("repo/logo.png"), png).unwrap();
        std::fs::write(dir.path().join("repo/broken.png"), [137, 80, 78, 71, 0]).unwrap();
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("logo.png");
        until(&files, &mut harness, |files| {
            matches!(files.tabs[0].image, Some(preview::Preview::Shown { .. }))
        })
        .await;
        harness.step();
        assert!(harness.query(Role::Image, "logo.png").is_some());
        assert!(harness.query(Role::Label, "2 × 1 pixels").is_some());
        let Some(preview::Preview::Shown { texture, .. }) = files.borrow().tabs[0].image else {
            unreachable!()
        };
        assert_eq!(
            harness
                .ctx()
                .run(Default::default(), Rect::EVERYTHING, |_| {})
                .images[&texture.0]
                .rgba,
            vec![0, 0, 255, 255, 255, 0, 0, 255]
        );
        files.borrow_mut().close(0);
        harness.step();
        assert!(
            !harness
                .ctx()
                .run(Default::default(), Rect::EVERYTHING, |_| {})
                .images
                .contains_key(&texture.0)
        );
        // One that can't be read says so
        files.borrow_mut().open("broken.png");
        until(&files, &mut harness, |files| {
            matches!(files.tabs[0].image, Some(preview::Preview::Failed(_)))
        })
        .await;
    }

    /// A WAV file opens to its player (read and decoded by Fabric Media), as does AAC in M4A (by the computer's own
    /// decoder: in a test, its stand-in), and a sound it can't decode says so.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sound_file_opens_to_its_player() {
        let (app, dir) = project().await;
        let tone: Vec<f32> = (0..8000).map(|i| (i as f32 * 0.05).sin() * 0.3).collect();
        std::fs::write(dir.path().join("repo/tone.wav"), fabric_media::fabric_wav::encode_f32(8000, 1, &tone)).unwrap();
        std::fs::write(dir.path().join("repo/broken.flac"), b"fLaC\0").unwrap();
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("tone.wav");
        until(&files, &mut harness, |files| matches!(files.media.sound, Some((_, sound::Sound::Ready { .. })))).await;
        harness.step();
        assert!(harness.query(Role::Label, "8000 Hz, 1 channel, 0:01").is_some());
        assert!(harness.query(Role::Button, "Play").is_some());
        assert!(harness.query(Role::Label, "0:00 / 0:01").is_some());
        // AAC in M4A, by the computer's own decoder (FFmpeg's libavcodec on Linux; a stand-in here)
        std::fs::write(dir.path().join("repo/tone-aac.m4a"), include_bytes!("../tests/fixtures/tone-aac.m4a")).unwrap();
        files.borrow_mut().open("tone-aac.m4a");
        until(&files, &mut harness, |files| matches!(files.media.sound, Some((ref path, ref sound)) if path == "tone-aac.m4a" && !matches!(sound, sound::Sound::Reading))).await;
        assert!(matches!(files.borrow().media.sound, Some((_, sound::Sound::Ready { .. }))), "decoded");
        harness.step();
        assert!(harness.query(Role::Label, "44100 Hz, 2 channels, 0:02").is_some(), "{}", harness.tree().dump());
        // Another file showing stops it and lets it go
        files.borrow_mut().open("broken.flac");
        until(&files, &mut harness, |files| matches!(files.media.sound, Some((ref path, sound::Sound::Failed(_))) if path == "broken.flac")).await;
        harness.step();
        assert!(harness.all(Role::Label).iter().any(|l| l.label.starts_with("This sound can't be played:")));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_vp8_video_opens_to_its_player_and_one_it_cant_decode_goes_to_the_web_view() {
        let (app, dir) = project().await;
        std::fs::write(dir.path().join("repo/clip.webm"), include_bytes!("../tests/fixtures/clip.webm")).unwrap();
        std::fs::write(dir.path().join("repo/other.mkv"), b"not a video Fabric Media decodes").unwrap();
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("clip.webm");
        // (Its frames are decoded on a thread of their own, never the window's: a large video's took long enough to
        // stall the window, and a decoder's panic there took the app down)
        until(&files, &mut harness, |files| matches!(files.media.video, Some((_, video::Watch::Ready(ref ready))) if ready.drawn())).await;
        assert_eq!(video::FRAMES_DECODED_HERE.with(|n| n.get()), 0, "a frame was decoded on the window's thread");
        harness.step();
        assert!(harness.all(Role::Label).iter().any(|l| l.label == "96 × 64 pixels, 0:01, with sound"), "{}", harness.tree().dump());
        assert!(harness.query(Role::Button, "Play").is_some());
        assert!(harness.query(Role::Image, "clip.webm").is_some(), "its first frame drawn");
        // An AV1 video in MP4, with no sound, plays here too
        std::fs::write(dir.path().join("repo/clip-av1.mp4"), include_bytes!("../tests/fixtures/clip-av1.mp4")).unwrap();
        files.borrow_mut().open("clip-av1.mp4");
        until(&files, &mut harness, |files| matches!(files.media.video, Some((ref path, video::Watch::Ready(ref ready))) if path == "clip-av1.mp4" && ready.drawn())).await;
        harness.step();
        assert!(harness.all(Role::Label).iter().any(|l| l.label.starts_with("96 × 64 pixels, 0:0") && !l.label.ends_with("with sound")), "{}", harness.tree().dump());
        assert!(harness.query(Role::Image, "clip-av1.mp4").is_some(), "its first frame drawn");
        // H.264 with AAC sound in MP4 plays here too, by the computer's own decoder (its stand-in in a test),
        // not in the web view (2026-12-07: H.264 and AAC went to the web view, which can't play them on Linux)
        std::fs::write(dir.path().join("repo/clip-h264.mp4"), include_bytes!("../tests/fixtures/clip-h264.mp4")).unwrap();
        files.borrow_mut().open("clip-h264.mp4");
        until(&files, &mut harness, |files| matches!(files.media.video, Some((ref path, video::Watch::Ready(ref ready))) if path == "clip-h264.mp4" && ready.drawn()) || matches!(files.media.video, Some((_, video::Watch::Web(_))))).await;
        assert!(files.borrow().media.video_state("clip-h264.mp4") == Some((true, false)), "played here, not in the web view");
        harness.step();
        assert!(harness.all(Role::Label).iter().any(|l| l.label == "96 × 72 pixels, 0:02, with sound"), "{}", harness.tree().dump());
        assert!(harness.query(Role::Image, "clip-h264.mp4").is_some(), "its first frame drawn");
        // Another file showing stops it and lets its picture go; one it can't decode plays in the web view, saying why
        files.borrow_mut().open("other.mkv");
        until(&files, &mut harness, |files| matches!(files.media.video, Some((ref path, video::Watch::Web(_))) if path == "other.mkv")).await;
        harness.step();
        assert!(harness.query(Role::Button, "Play").is_none());
        assert!(harness.all(Role::Label).iter().any(|l| l.label.starts_with("Played by the web view: ")), "{}", harness.tree().dump());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn word_wrap_is_on_by_default_and_alt_z_switches_it_for_every_editor_as_the_web_files_keeps_it()
     {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        until(&files, &mut harness, |files| {
            files.tabs.first().is_some_and(|tab| tab.editor.is_some())
        })
        .await;
        harness.step();
        assert!(files.borrow().tabs[0].editor.as_ref().unwrap().wrap);
        harness.shortcut(
            fabric_ui::Modifiers {
                alt: true,
                ..fabric_ui::Modifiers::NONE
            },
            fabric_ui::Key::Z,
        );
        until(&files, &mut harness, |files| files.wrap_switched.is_none()).await;
        harness.step();
        assert!(!files.borrow().tabs[0].editor.as_ref().unwrap().wrap);
        assert_eq!(
            taskproxy::shell_view::app_value(&app, "app-editor-wrap"),
            json!(false)
        );
        harness.click(Role::CheckBox, "Word Wrap (Alt+Z)").step();
        until(&files, &mut harness, |files| files.wrap_switched.is_none()).await;
        assert_eq!(
            taskproxy::shell_view::app_value(&app, "app-editor-wrap"),
            json!(true)
        );
        // Rebound, the switch names its keys as they're bound now (2026-12-08: it always said Alt+Z)
        let args = taskproxy::commands::Args::new(json!({ "patch": { "set": { "app-keymap": { "bindings": { "files.wordWrap": ["Ctrl+Shift+W"] } } } }, "screen": "test" })).unwrap();
        taskproxy::commands::from_window(&app, crate::host::WINDOW, "patch_app_data", args).await.unwrap();
        harness.step();
        harness.step();
        let label = harness.all(Role::CheckBox).iter().map(|n| n.label.clone()).find(|l| l.starts_with("Word Wrap")).unwrap_or_default();
        assert!(label.contains('W') && label.contains("Shift") && !label.contains("Alt+Z"), "{label}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn markdown_and_svg_files_are_drawn_in_preview_and_a_link_opens_its_file() {
        let (app, dir) = project().await;
        std::fs::write(
            dir.path().join("repo/GUIDE.md"),
            "# Guide\n\nSee [the main file](src/main.rs).\n",
        )
        .unwrap();
        std::fs::write(
            dir.path().join("repo/logo.svg"),
            r#"<svg viewBox="0 0 10 10"><path d="M0 0h10v10z"/></svg>"#,
        )
        .unwrap();
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("GUIDE.md");
        until(&files, &mut harness, |files| {
            files.tabs.first().is_some_and(|tab| tab.editor.is_some())
        })
        .await;
        harness.step();
        harness.click(Role::RadioButton, "Preview").step();
        assert!(files.borrow().tabs[0].previewing);
        assert!(
            harness.query(Role::Code, "Contents of GUIDE.md").is_none(),
            "the text isn't shown meanwhile"
        );
        harness.click(Role::Link, "the main file").step();
        until(&files, &mut harness, |files| {
            files
                .tabs
                .iter()
                .any(|tab| tab.path == "src/main.rs" && tab.editor.is_some())
        })
        .await;
        files.borrow_mut().open("logo.svg");
        until(&files, &mut harness, |files| {
            files
                .tabs
                .iter()
                .any(|tab| tab.path == "logo.svg" && tab.editor.is_some())
        })
        .await;
        harness.step();
        harness.click(Role::RadioButton, "Preview").step();
        assert!(harness.query(Role::Image, "logo.svg").is_some());
        // Raw shows the text again
        harness.click(Role::RadioButton, "Raw").step();
        assert!(harness.query(Role::Code, "Contents of logo.svg").is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_language_servers_help_shows_only_while_the_caret_is_where_it_was_asked_and_typing_asks_for_more()
     {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        until(&files, &mut harness, |files| {
            files
                .tabs
                .first()
                .is_some_and(|tab| tab.editor.as_ref().is_some_and(|e| e.tokens(0).is_some()))
        })
        .await;
        files.borrow_mut().receive(Incoming::Lsp {
            path: "src/main.rs".into(),
            status: json!({ "language": "Rust", "state": "running", "features": ["completion", "hover", "signatureHelp"], "completionTriggers": ["."], "signatureTriggers": ["("] }),
        });
        let place = fabric_ui::widgets::code_editor::Pos::new(1, 11);
        let caret = |files: &std::rc::Rc<std::cell::RefCell<Files>>, at| {
            let mut files = files.borrow_mut();
            let editor = files.tabs[0].editor.as_mut().unwrap();
            editor.set_selections(vec![Caret::caret(at)], None, false);
        };
        caret(&files, place);
        let help = |files: &std::rc::Rc<std::cell::RefCell<Files>>, help| {
            files.borrow_mut().receive(Incoming::Help {
                path: "src/main.rs".into(),
                at: place,
                help,
            });
        };
        let request = files.borrow_mut().tabs[0]
            .editor
            .as_mut()
            .unwrap()
            .request_completions();
        help(
            &files,
            assist::Help::Completions(
                request.id,
                vec![fabric_ui::widgets::code_editor::Completion::new("println")],
            ),
        );
        help(
            &files,
            assist::Help::Signature("fn println(text: &str)".into(), Some((11, 21))),
        );
        let hover = files.borrow_mut().tabs[0]
            .editor
            .as_mut()
            .unwrap()
            .request_hover(place);
        help(&files, assist::Help::Hover(hover, "Prints a line.".into()));
        {
            let files = files.borrow();
            let editor = files.tabs[0].editor.as_ref().unwrap();
            assert_eq!(editor.completions().unwrap().0[0].label, "println");
            assert_eq!(editor.signature().unwrap().active, Some(11..21));
            assert_eq!(editor.hover().unwrap().1, "Prints a line.");
        }
        // Asked at another place than the caret's, signature help isn't shown
        caret(&files, fabric_ui::widgets::code_editor::Pos::new(0, 0));
        files.borrow_mut().tabs[0]
            .editor
            .as_mut()
            .unwrap()
            .close_signature();
        help(&files, assist::Help::Signature("fn other()".into(), None));
        assert!(
            files.borrow().tabs[0]
                .editor
                .as_ref()
                .unwrap()
                .signature()
                .is_none()
        );
        // A word character typed asks for completions once typing pauses
        harness.click(Role::Code, "Contents of src/main.rs").step();
        harness.type_text("x");
        assert!(files.borrow().complete_after.is_some());
        until(&files, &mut harness, |files| files.complete_after.is_none()).await;
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn html_is_previewed_in_the_isolated_web_view_and_videos_in_the_web_files() {
        let (app, dir) = project().await;
        // (What's shown from the local file server, at a made-up address: nothing here reaches it)
        let base = taskproxy::shell_view::testing::play_file_server();
        std::fs::write(dir.path().join("repo/guide.pdf"), b"%PDF-1.4\n%\xe2\xe3\xcf\xd3\n").unwrap();
        std::fs::write(dir.path().join("repo/page.html"), "<h1>Hi</h1>").unwrap();
        std::fs::write(
            dir.path().join("repo/clip.mp4"),
            [0, 0, 0, 0x18, 0x66, 0x74, 0x79, 0x70, 0xff, 0xfe],
        )
        .unwrap();
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("page.html");
        until(&files, &mut harness, |files| {
            files.tabs.first().is_some_and(|tab| tab.editor.is_some())
        })
        .await;
        harness.step();
        // HTML is previewed in the isolated web view, as its text
        harness.click(Role::RadioButton, "Preview").step();
        harness.step();
        let requests = files.borrow_mut().sites.take().0;
        assert!(
            requests.iter().any(|r| r.key == "files:page.html"
                && r.content == crate::site_view::Content::Html(std::sync::Arc::from("<h1>Hi</h1>"))),
            "{requests:?}"
        );
        files.borrow_mut().open("clip.mp4");
        until(&files, &mut harness, |files| {
            files
                .tabs
                .iter()
                .any(|tab| tab.path == "clip.mp4" && tab.not_text.is_some())
        })
        .await;
        // A video plays in the isolated web view, from the file server, once it's started (what it plays in is worked
        // out off the window's thread, so frames are drawn until it's asked for: 2026-12-09, two weren't always enough)
        asked_until(&files, &mut harness, |r| r.key == "files:clip.mp4"
            && matches!(&r.content, crate::site_view::Content::Html(html) if html.contains(&preview::file_url(&base, "clip.mp4")))).await;
        // A PDF shows in the isolated web view's own viewer, from the file server (2026-12-07: it said it wasn't text)
        files.borrow_mut().open("guide.pdf");
        until(&files, &mut harness, |files| files.tabs.iter().any(|tab| tab.path == "guide.pdf" && tab.not_text.is_some())).await;
        asked_until(&files, &mut harness, |r| r.key == "files:guide.pdf" && r.content == crate::site_view::Content::Url(preview::file_url(&base, "guide.pdf"))).await;
    }

    /// Draws frames until a web view `wanted` is asked for, failing with what was asked after 60 seconds.
    async fn asked_until(files: &std::rc::Rc<std::cell::RefCell<Files>>, harness: &mut Harness<'_>, wanted: impl Fn(&crate::site_view::Request) -> bool) {
        let started = std::time::Instant::now();
        loop {
            harness.step();
            let requests = files.borrow_mut().sites.take().0;
            if requests.iter().any(&wanted) {
                return;
            }
            assert!(started.elapsed() < std::time::Duration::from_secs(60), "{requests:?}");
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_language_servers_problems_show_on_the_file_and_its_definitions_and_references_open_their_places()
     {
        let (app, dir) = project().await;
        let root = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        until(&files, &mut harness, |files| {
            files.tabs.first().is_some_and(|tab| tab.editor.is_some())
        })
        .await;
        // The services answer the file's opening with its language server (none here) before its highlighting,
        // one job at a time: once the highlighting is in, so is that answer, and what a server says comes after.
        until(&files, &mut harness, |files| {
            files.tabs[0]
                .editor
                .as_ref()
                .is_some_and(|editor| editor.tokens(0).is_some())
        })
        .await;
        // What a running server says, as the services send it.
        files.borrow_mut().receive(Incoming::Lsp { path: "src/main.rs".into(), status: json!({ "language": "Rust", "state": "running", "features": ["definition", "references"] }) });
        files.borrow_mut().receive(Incoming::Diagnostics {
            root: root.clone(),
            path: "src/main.rs".into(),
            list: vec![json!({ "line": 1, "ch": 4, "endLine": 1, "endCh": 11, "severity": "warning", "message": "unused" })],
        });
        // Another project's are left out.
        files.borrow_mut().receive(Incoming::Diagnostics {
            root: "/elsewhere".into(),
            path: "a.rs".into(),
            list: vec![json!({ "line": 0, "message": "x" })],
        });
        harness.step();
        assert!(harness.query(Role::Button, "Go to Definition").is_some());
        let diagnostics = files.borrow().tabs[0]
            .editor
            .as_ref()
            .unwrap()
            .diagnostics()
            .to_vec();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].message, "unused");
        assert_eq!(
            diagnostics[0].severity,
            fabric_ui::widgets::code_editor::Severity::Warning
        );
        files.borrow_mut().side = Side::Problems;
        harness.step();
        assert!(harness.query(Role::RadioButton, "Problems (1)").is_some());
        assert!(
            harness
                .query(Role::ToggleButton, "2:5  warning: unused")
                .is_some()
        );
        // A single definition opens its place, and Alt+Left comes back.
        let place = Place {
            path: "README.md".into(),
            line: 2,
            ch: 0,
            end_line: 2,
            end_ch: 5,
            text: String::new(),
        };
        files.borrow_mut().receive(Incoming::Locations {
            kind: "definition".into(),
            list: vec![place],
        });
        until(&files, &mut harness, |files| {
            files.pending_place.is_none()
                && files
                    .tabs
                    .iter()
                    .any(|tab| tab.path == "README.md" && tab.editor.is_some())
        })
        .await;
        assert_eq!(files.borrow().back.len(), 1);
        files.borrow_mut().go_back(false);
        assert_eq!(files.borrow().forward.len(), 1);
        harness.step();
        assert_eq!(
            files
                .borrow()
                .active
                .map(|at| files.borrow().tabs[at].path.clone()),
            Some(String::from("src/main.rs"))
        );
        // References are listed, each opening its place.
        let list = vec![
            Place {
                path: "src/main.rs".into(),
                line: 0,
                ch: 3,
                end_line: 0,
                end_ch: 7,
                text: String::new(),
            },
            Place {
                path: "README.md".into(),
                line: 0,
                ch: 2,
                end_line: 0,
                end_ch: 6,
                text: String::new(),
            },
        ];
        files.borrow_mut().receive(Incoming::Locations {
            kind: "references".into(),
            list,
        });
        harness.step();
        assert_eq!(files.borrow().side, Side::References);
        assert!(harness.query(Role::ToggleButton, "README.md:1:3").is_some());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_rename_changes_every_file_it_names_unsaved_opening_those_not_open() {
        let (app, dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        until(&files, &mut harness, |files| {
            files.tabs.first().is_some_and(|tab| tab.editor.is_some())
        })
        .await;
        // What the language server answers, as the services send it.
        let edits = json!({
            "src/main.rs": [{ "line": 0, "ch": 3, "endLine": 0, "endCh": 7, "text": "start" }],
            "README.md": [{ "line": 2, "ch": 0, "endLine": 2, "endCh": 5, "text": "Calls" }],
        });
        files.borrow_mut().receive(Incoming::RenameEdits {
            files: edits.as_object().unwrap().clone(),
        });
        until(&files, &mut harness, |files| {
            files
                .tabs
                .iter()
                .any(|tab| tab.path == "README.md" && tab.dirty)
        })
        .await;
        let files = files.borrow();
        let text = |path: &str| {
            files
                .tabs
                .iter()
                .find(|tab| tab.path == path)
                .unwrap()
                .editor
                .as_ref()
                .unwrap()
                .text()
        };
        assert_eq!(
            text("src/main.rs"),
            "fn start() {\n    println!(\"hi\");\n}\n"
        );
        assert_eq!(text("README.md"), "# Repo\n\nCalls.\n");
        assert!(files.tabs.iter().all(|tab| tab.dirty));
        assert_eq!(
            files.note.as_deref(),
            Some("Renamed in 2 files, not saved yet.")
        );
        // Nothing is written until each is saved.
        assert_eq!(
            std::fs::read_to_string(dir.path().join("repo/src/main.rs")).unwrap(),
            "fn main() {\n    println!(\"hi\");\n}\n"
        );
    }

    /// A script's parameters are read from its text once, and again only once it's edited (its whole text was copied
    /// and read every frame the script showed).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_scripts_parameters_are_read_only_when_its_text_changes() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let files = std::rc::Rc::new(std::cell::RefCell::new(Files::new(app, Arc::new(|| {}))));
        files.borrow_mut().open_tab_for_test("run.ps1", "param([string]$Name)\nWrite-Host $Name\n");
        let drawn = files.clone();
        let before = SCRIPT_PARAMS_READ.with(|n| n.get());
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().script_ui(ui, 0));
        harness.set_size(vec2(1100.0, 400.0));
        harness.steps(5);
        assert_eq!(SCRIPT_PARAMS_READ.with(|n| n.get()) - before, 1, "read once for five frames");
        assert!(harness.query(Role::TextInput, "Name").is_some(), "{}", harness.tree().dump());
        files.borrow_mut().tabs[0].editor.as_mut().unwrap().set_text("param([string]$Name, [switch]$Fast)\nWrite-Host $Name\n");
        harness.steps(3);
        assert_eq!(SCRIPT_PARAMS_READ.with(|n| n.get()) - before, 2, "read again once edited");
        assert!(harness.query(Role::CheckBox, "Fast").is_some(), "{}", harness.tree().dump());
    }

    /// Each remote screen makes its own: dropping it removes its event listener, while the app lives on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_dropped_files_stops_listening() {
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
        let shown = crate::files::Files::new(app.clone(), wake);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "lsp-diagnostics", serde_json::json!({ "root": "/project", "path": "a.rs", "diagnostics": [] }));
        assert!(woken_now() > before, "heard while shown");
        drop(shown);
        let before = woken_now();
        taskproxy::shell_view::testing::send_event(&app, "lsp-diagnostics", serde_json::json!({ "root": "/project", "path": "a.rs", "diagnostics": [] }));
        assert_eq!(woken_now(), before, "not heard once dropped");
    }
}
