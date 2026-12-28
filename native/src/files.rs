//! The native Files (the Hybrid Native UI Plan's Phase 3): every file of the open project as a tree, opened in tabs
//! in Fabric UI's code editor, highlighted by the services, saved with the hash it was read with, and searched. It
//! keeps the web Files' project data, `_explorer` (open tabs, the one shown, folders open) and `_fileDrafts`
//! (changes not saved: `{text, saved, hash}` by path), so the two apps hand a project's files between them.

use fabric_ui::widgets::code_editor::{CodeEditor, EditorEvent, Selection as Caret};
use fabric_ui::{Direction, Rect, Ui, vec2};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use taskproxy::app::AppCtx;
use taskproxy::commands::Args;

#[path = "files_ai.rs"]
mod ai_write;
#[path = "files_ahead.rs"]
mod ahead;
#[path = "files_assist.rs"]
mod assist;
#[path = "files_coverage.rs"]
mod coverage;
pub use coverage::{COVERAGE_KEY, coverage_shown, legend_ui};
#[cfg(test)]
pub use coverage::LEGEND;
#[path = "files_find.rs"]
mod find;
#[path = "files_folds.rs"]
mod folds;
#[path = "files_panes.rs"]
mod panes;
#[path = "files_markdown.rs"]
pub mod markdown;
#[path = "files_media.rs"]
pub mod media;
#[path = "files_preview.rs"]
pub mod preview;
#[path = "files_proxy.rs"]
mod proxy;
#[path = "files_sound.rs"]
pub mod sound;
#[path = "files_video.rs"]
pub mod video;
use ai_write::AiModel;

/// How long typing pauses before drafts are kept in the project's data, as the web Files waits.
const DRAFT_DELAY: Duration = Duration::from_millis(400);
/// The side pane's width: the tree.
const SIDE_W: f32 = 280.0;
/// The bar's switch colouring lines by the tests' code coverage.
pub const SHOW_COVERAGE: &str = "Show Coverage";
/// The switch for the editors' minimap.
pub const MINIMAP: &str = "Minimap";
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

/// A line's highlighting: its runs' lengths and classes.
type LineTokens = Vec<(u32, u16)>;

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
    /// How far its highlighting ahead of being in view has come.
    ahead: ahead::Ahead,
    /// An image file's preview.
    pub image: Option<preview::Preview>,
    /// A markdown file, SVG or Web UI icon shown drawn (Preview) rather than as text (Raw).
    pub previewing: bool,
    drawing: Option<preview::Drawing>,
    /// A save is on its way: another waits for its answer (`save_again`, whether it overwrites), so it goes with the
    /// hash that save gives the file rather than the one before, which the file no longer has.
    saving: bool,
    save_again: Option<bool>,
    /// The editor's text as a preview last drew it, by its revision: copied again only once it changes (a preview
    /// drawn every frame copied the whole text every frame).
    text_kept: Option<(u64, Arc<str>)>,
}

impl Tab {
    /// The editor's text, copied only when it changed since last asked.
    fn text_now(&mut self) -> Option<Arc<str>> {
        let editor = self.editor.as_ref()?;
        let revision = editor.revision();
        if let Some((kept, text)) = &self.text_kept
            && *kept == revision
        {
            return Some(text.clone());
        }
        let text: Arc<str> = Arc::from(editor.text());
        self.text_kept = Some((revision, text.clone()));
        Some(text)
    }
}

/// A file's problems' fixes, as its language server offers them.
#[derive(Default)]
pub struct Fixes {
    pub generation: u64,
    pub each: HashMap<ProblemKey, String>,
    pub all: Option<String>,
}

/// A problem as its fixes are kept: its line, column and text.
pub type ProblemKey = (usize, usize, String);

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

/// A file being dragged by what isn't moved in the tree (its preview, a file found by name): it only goes out of the
/// window, into another app.
struct Sharing;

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
    /// The file's formatting edits, for its text at `revision`.
    Formatted { path: String, revision: u64, result: Result<Value, String> },
    /// The file's folds, from its language server, for its text at `revision`.
    Folds { path: String, revision: u64, result: Result<Value, String> },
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
    /// Files open here changed on disk.
    OpenChanged {
        root: String,
        files: Vec<String>,
    },
    /// An open file read again, for what changed it outside Files: `had` is the hash its tab had when it was asked for.
    ReadAgain {
        path: String,
        had: String,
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
    /// A save of the open files landed, or not.
    Synced(Result<(), String>),
    Trusted(Result<(), String>),
    /// Lines' highlighting, asked for with the text at `revision`, `ahead` of being in view or not (None: the
    /// highlighter couldn't answer).
    Tokens {
        path: String,
        from: usize,
        revision: u64,
        ahead: bool,
        lines: Option<Vec<LineTokens>>,
    },
    /// Lines before an edit whose highlighting it changed: their tokens are dropped, to be asked for again.
    Stale {
        path: String,
        lines: std::ops::Range<usize>,
    },
    /// A file action went through: the folders whose listing changed.
    Changed {
        note: String,
        dirs: Vec<String>,
    },
    Failed(String),
    /// A folder open in the tree isn't there any more (deleted outside Task Proxy): it's forgotten.
    Gone { dir: String },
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
    /// A script converted to Proxy Terminal (`explorer_to_proxy`): the script, and what was done.
    ToProxy { from: String, result: Result<Value, String> },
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
    /// A file's lines with coverage (`tests_coverage_file`), asked for with coverage as it was then (`generation`).
    CoverageLines { path: String, generation: u64, result: Result<Value, String> },
    /// The tests or their coverage changed.
    CoverageChanged,
    /// Showing coverage was switched and saved.
    CoverageSaved,
    /// A language server's errors and warnings for a file of a project.
    Diagnostics {
        root: String,
        path: String,
        list: Vec<Value>,
    },
    /// A rename's edits, by file: `[{line, ch, endLine, endCh, text}]`; and the open files' texts' revisions when it
    /// was asked, which the edits are for.
    RenameEdits {
        files: Map<String, Value>,
        revisions: HashMap<String, u64>,
        /// A language server's fix these edits make (its title), or None for a rename.
        fix: Option<String>,
    },
    /// Whether the language server has a fix for a problem (`at`: its place and text), or its Fix All for the file
    /// (`at` None), asked when the file's problems were `generation`: the fix's title, or None.
    FixFound { path: String, generation: u64, at: Option<ProblemKey>, title: Option<String> },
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
    MinimapSaved,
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
    /// Asks the language server for the file's folds, for its text at `revision` (`files_folds.rs`).
    LspFolds {
        path: String,
        revision: u64,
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
        /// The editor's revision asked for, and whether it's ahead of being in view (`files_ahead.rs`).
        revision: u64,
        ahead: bool,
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

/// A row of a file tree as drawn: its path, widget, whether it's a folder and open, and how deep.
#[derive(Clone, Debug)]
pub struct TreeKeyRow {
    pub path: String,
    pub id: fabric_ui::Id,
    pub dir: bool,
    pub open: bool,
    pub depth: usize,
}

/// What a key pressed on a file tree's row does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TreeStep {
    /// Goes to the row at this place.
    To(usize),
    /// Opens (or closes) the folder it's on.
    Open(bool),
}

/// The keys every file tree moves by (Files', and the one files are chosen from), on the row at `at`: Up and Down
/// (Home, End) go to the row before or after, Right opens a folder (then goes into it) and Left closes it (else goes
/// to its folder).
pub fn tree_step(ui: &mut Ui, rows: &[TreeKeyRow], at: usize) -> Option<TreeStep> {
    use fabric_ui::Key;
    let row = rows.get(at)?;
    let to = |to: usize| (to < rows.len()).then_some(TreeStep::To(to));
    if ui.consume_plain_key(Key::Down) {
        to(at + 1)
    } else if ui.consume_plain_key(Key::Up) {
        at.checked_sub(1).and_then(to)
    } else if ui.consume_plain_key(Key::Home) {
        to(0)
    } else if ui.consume_plain_key(Key::End) {
        to(rows.len() - 1)
    } else if ui.consume_plain_key(Key::Right) {
        if row.dir && !row.open {
            return Some(TreeStep::Open(true));
        }
        to(at + 1).filter(|_| row.dir && rows.get(at + 1).is_some_and(|next| next.depth > row.depth))
    } else if ui.consume_plain_key(Key::Left) {
        if row.dir && row.open {
            return Some(TreeStep::Open(false));
        }
        let parent = parent_of(&row.path);
        rows[..at].iter().rposition(|r| r.path == parent).and_then(to)
    } else {
        None
    }
}

/// The icon of a file tree's entry: a folder's, open or closed, or a file's.
pub fn entry_icon(dir: bool, open: bool) -> &'static str {
    match (dir, open) {
        (true, true) => "folder-open|theme:warning",
        (true, false) => "folder|theme:warning",
        _ => "file|theme:info",
    }
}

/// Git's marks for the open project's files, from every repo in it (none when its repos can't be read).
pub async fn read_git_marks(app: &AppCtx) -> Option<BTreeMap<String, char>> {
    let ask = |name: &'static str, args: Value| async move {
        let args = Args::new(args)?;
        taskproxy::commands::from_window(app, crate::host::WINDOW, name, args).await
    };
    let repos = ask("get_git_repos", json!({})).await.ok()?;
    let mut lines = Vec::new();
    for repo in repos.as_array().cloned().unwrap_or_default() {
        let repo = repo.as_str().unwrap_or_default().replace('\\', "/");
        if let Ok(changes) = ask("get_git_changes", json!({ "path": repo })).await {
            for line in changes.as_array().cloned().unwrap_or_default() {
                lines.push((repo.clone(), line.as_str().unwrap_or_default().to_string()));
            }
        }
    }
    Some(marks_of(&lines))
}

/// Files narrower than this shows its files or the file shown, one at a time: side by side neither has room to read.
const ONE_PANE_W: f32 = 520.0;

pub struct Files {
    /// The event listener `new` added, removed when this is dropped (each remote screen makes its own).
    listener: u64,
    /// HTML previews, in isolated web views.
    pub sites: crate::site_view::Sites,
    /// The sound or video file played (the Git Controller has one too).
    pub media: media::Media,
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    /// Where answers land. Files starts again with a new one as another project opens, so answers asked for before
    /// then land in the old one, which is gone (`Answers`).
    wake: Arc<dyn Fn() + Send + Sync>,
    highlight: Highlighter,
    /// The project the files are of: a project opened since starts everything again.
    pub project: Option<String>,
    pub folders: BTreeMap<String, Rc<Vec<Entry>>>,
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
    /// The open files as the services were last told, which say when one changes.
    watched: Vec<String>,
    /// The file last looked at again as it came into view (None: Files itself wasn't in view).
    in_view: Option<String>,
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
    /// Convert to Proxy Terminal found a `.proxsh` file there already: the script and that file, asked about first.
    pub replacing_proxy: Option<(String, String)>,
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
    /// The line waiting (`pending_place`) is shown in the middle of the editor.
    pending_centered: bool,
    /// What that search match found, marked in its file (the match first, every other place it is too).
    pending_found: Option<fabric_ui::widgets::Found>,
    /// The file `_explorer` last named as shown, to tell when another screen chose one, as the Git Controller's
    /// Open in Files does.
    seen_active: String,
    /// Saves of the open files going: until they land, what is kept names the file shown before.
    syncing: usize,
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
    /// The language servers' fixes for the problems: by file, how many times its problems have come (answers for
    /// older ones are let go), each problem's fix's title, and the title of the file's Fix All.
    pub fixes: HashMap<String, Fixes>,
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
    /// A piece of a file is being highlighted ahead of being in view.
    ahead_asked: bool,
    /// Languages was asked for, for the window to show (the web Tools' Plugins, where language packs are installed).
    pub open_languages: bool,
    /// Images given to the context that closed tabs showed, to free with the next frame.
    unused_textures: Vec<fabric_ui::TextureId>,
    /// A file was opened since the last frame: where only one pane fits, the file's shows.
    show_file: bool,
    /// Word wrap as just switched, until the app's data (`app-editor-wrap`) has it.
    wrap_switched: Option<bool>,
    /// The minimap switched on or off, until it's saved.
    minimap_switched: Option<bool>,
    /// Lines coloured by code coverage: what's been asked for (`files_coverage.rs`).
    coverage: coverage::CoverageLines,
    /// Completions to ask for once typing pauses: the file, and when.
    complete_after: Option<(String, Instant)>,
    /// The language server's folds to ask for once edits pause: the file, and when.
    folds_after: Option<(String, Instant)>,
    /// The folds asked for, by file and its text's revision, for tests to see.
    #[cfg(test)]
    folds_asked: Vec<(String, u64)>,
    /// The script shown's parameters, for its path and its text's revision: read again only when either changes
    /// (they were read from the whole text, copied, every frame).
    script_params: Option<(String, u64, Vec<crate::script::Param>)>,
}

/// The one change that makes `from` into `to`: the lines between those both start and both end with, so carets and
/// scrolling outside it stay where they are.
fn change_between(from: &str, to: &str) -> fabric_ui::widgets::code_editor::Change {
    use fabric_ui::widgets::code_editor::{Change, Pos};
    let (old, new): (Vec<&str>, Vec<&str>) = (from.split('\n').collect(), to.split('\n').collect());
    // (The last line of each is always in the change, so there is a line for it to end on)
    let most = old.len().min(new.len()) - 1;
    let start = old.iter().zip(&new).take(most).take_while(|(a, b)| a == b).count();
    let end = old.iter().rev().zip(new.iter().rev()).take(most - start).take_while(|(a, b)| a == b).count();
    let last = old.len() - 1 - end;
    Change::new(Pos::new(start, 0), Pos::new(last, old[last].len()), new[start..new.len() - end].join("\n"))
}

pub fn parent_of(path: &str) -> String {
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

/// Where an answer lands: the inbox of Files as it was when the answer was asked for, so an answer about another
/// project's file (its text, hash, save, tokens) never lands on this one's tab of the same path (Files starts again,
/// with an inbox of its own, as another project opens).
#[derive(Clone)]
struct Answers {
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl Answers {
    fn push(&self, item: Incoming) {
        if let Ok(mut inbox) = self.inbox.lock() {
            inbox.push(item);
        }
        (self.wake)();
    }
}

/// Sends work to the highlighter and language servers, each job in its turn after the ones of its kind sent before it.
struct Highlighter {
    app: AppCtx,
    inbox: Arc<Mutex<Vec<Incoming>>>,
    wake: Arc<dyn Fn() + Send + Sync>,
    /// The highlighter's turns: its edits reach it in order, each before the lines asked for after it.
    turns: Arc<taskproxy::app::OrderedTurns>,
    /// The language servers' turns, apart from the highlighter's: a server's answer can take seconds (one loading
    /// its project waits up to half a minute), and the colours of the lines in view waited behind it (2026-12-11).
    lsp_turns: Arc<taskproxy::app::OrderedTurns>,
}

impl Highlighter {
    /// Runs `job` once the jobs of its kind (the highlighter's, or the language servers') sent before it have finished.
    fn send(&self, job: Highlight) {
        let turns = self.turns_for(&job);
        let answers = Answers {
            inbox: self.inbox.clone(),
            wake: self.wake.clone(),
        };
        taskproxy::app::spawn_ordered(turns, highlight_job(self.app.clone(), answers, job));
    }

    /// The turns `job` waits its turn on: the highlighter's, or the language servers'.
    fn turns_for(&self, job: &Highlight) -> Arc<taskproxy::app::OrderedTurns> {
        match job {
            Highlight::Open { .. } | Highlight::Edit { .. } | Highlight::Lines { .. } | Highlight::Close { .. } => self.turns.clone(),
            Highlight::LspOpen { .. } | Highlight::LspChange { .. } | Highlight::LspSaved { .. } | Highlight::LspClose { .. } | Highlight::LspFolds { .. } => self.lsp_turns.clone(),
        }
    }
}

/// Asks the services for one highlighter or language server job, and puts what comes back in the inbox.
async fn highlight_job(app: AppCtx, answers: Answers, job: Highlight) {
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
        Highlight::Lines { path, from, to, .. } => (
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
        Highlight::LspFolds { path, .. } => (
            "lsp_request",
            json!({ "path": path, "kind": "foldingRange", "line": 0, "ch": 0, "extra": null }),
        ),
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
            answers.push(Incoming::Lsp { path: path.clone(), status });
            return;
        }
        (Highlight::LspFolds { path, revision }, result) => {
            answers.push(Incoming::Folds { path: path.clone(), revision: *revision, result });
            return;
        }
        // An edit the server's copy couldn't take: the file is opened again whole.
        (Highlight::LspChange { path, .. }, Ok(Value::Bool(false))) => {
            answers.push(Incoming::LspReopen { path: path.clone() });
            return;
        }
        // An edit whose highlighting reached back before it (a `fail`): those lines' tokens are asked for again.
        (Highlight::Edit { path, from, .. }, Ok(stale)) => {
            if let Some(first) = stale.as_u64().map(|n| n as usize).filter(|first| first < from) {
                answers.push(Incoming::Stale { path: path.clone(), lines: first..*from });
            }
            return;
        }
        (_, result) => result,
    };
    if let Highlight::Lines { path, from, revision, ahead, .. } = &job {
        let lines = result.ok().and_then(|lines| {
            let lines = lines.as_array()?;
            Some(
                lines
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
                    .collect()
            )
        });
        answers.push(Incoming::Tokens { path: path.clone(), from: *from, revision: *revision, ahead: *ahead, lines });
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        taskproxy::events::unlisten(&self.app, self.listener);
        taskproxy::shell_view::watch_open_files(&self.app, self.listener, Vec::new());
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
            ahead: ahead::Ahead::default(),
            image: None,
            previewing: false,
            drawing: None,
            saving: false,
            save_again: None,
            text_kept: None,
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
            lsp_turns: Arc::default(),
        };
        let listener = {
            // A language server's errors and warnings, for the open project's files.
            let (inbox, wake) = (inbox.clone(), wake.clone());
            taskproxy::events::listen(&app, move |event, payload| {
                // (The tests' coverage may have changed: open files' colours are asked for again)
                if event == taskproxy::services::test_runner::CHANGED {
                    if let Ok(mut inbox) = inbox.lock() {
                        inbox.push(Incoming::CoverageChanged);
                    }
                    wake();
                    return;
                }
                if event == "open-files-changed" {
                    let files = payload["files"].as_array().into_iter().flatten().filter_map(|file| file.as_str().map(String::from)).collect();
                    if let Ok(mut inbox) = inbox.lock() {
                        inbox.push(Incoming::OpenChanged { root: payload["root"].as_str().unwrap_or_default().to_string(), files });
                    }
                    wake();
                    return;
                }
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
            in_view: None,
            watched: Vec::new(),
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
            replacing_proxy: None,
            name: String::new(),
            open_search: None,
            drafts: Map::new(),
            unsynced: None,
            note: None,
            pending_place: None,
            pending_centered: false,
            pending_found: None,
            seen_active: String::new(),
            syncing: 0,
            params: Map::new(),
            full_path: false,
            run_after_save: None,
            started: None,
            trust: None,
            confirm: crate::protect::Confirm::default(),
            run_after_trust: None,
            problems: BTreeMap::new(),
            fixes: HashMap::new(),
            references: Vec::new(),
            back: Vec::new(),
            forward: Vec::new(),
            renaming: None,
            pending_edits: Map::new(),
            ai: ai_write::AiState::default(),
            lsp_trust: None,
            lsp_after_trust: None,
            ahead_asked: false,
            open_languages: false,
            unused_textures: Vec::new(),
            show_file: false,
            wrap_switched: None,
            minimap_switched: None,
            coverage: coverage::CoverageLines::default(),
            complete_after: None,
            folds_after: None,
            #[cfg(test)]
            folds_asked: Vec::new(),
            script_params: None,
        }
    }

    /// Where an answer asked for now lands: dropped once another project opens.
    fn answers(&self) -> Answers {
        Answers {
            inbox: self.inbox.clone(),
            wake: self.wake.clone(),
        }
    }

    fn call(
        &self,
        name: &str,
        args: Value,
        then: impl FnOnce(Result<Value, String>) -> Incoming + Send + 'static,
    ) {
        let (app, answers, name) = (self.app.clone(), self.answers(), name.to_string());
        let ordered = name.starts_with("patch_");
        crate::ui::spawn_command(app.turns(), ordered, async move {
            let result = match Args::new(args) {
                Ok(args) => {
                    taskproxy::commands::from_window(&app, crate::host::WINDOW, &name, args).await
                }
                Err(err) => Err(err),
            };
            answers.push(then(result));
        });
    }

    /// Reads git's marks for the tree, from every repo in the project (as the web Files does).
    fn read_marks(&self) {
        let (app, answers) = (self.app.clone(), self.answers());
        taskproxy::app::spawn(async move {
            if let Some(marks) = read_git_marks(&app).await {
                answers.push(Incoming::Marks(marks));
            }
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

    /// Copies the file or folder itself, to paste into another app.
    fn copy_entry(&mut self, path: &str) {
        let copied = path.to_string();
        self.call("explorer_copy", json!({ "path": path }), move |result| match result {
            Ok(_) => Incoming::Changed { note: format!("Copied {copied}. Paste it into a chat, an email or a folder."), dirs: Vec::new() },
            Err(err) => Incoming::Failed(err),
        });
    }

    /// Copy File (or Copy Folder) in a menu for `path`. On this computer's own screen only: a remote browser's
    /// clipboard isn't this computer's.
    fn copy_entry_item(&mut self, ui: &mut Ui, path: &str, dir: bool) {
        if !crate::remote_screens::is_remote() && ui.menu_item(if dir { "Copy Folder" } else { "Copy File" }).clicked() {
            self.copy_entry(path);
        }
    }

    /// The drag in progress is of `path`: past the window's edge it goes on as the file itself, for another app to
    /// take. Not from a remote browser's screen, whose computer hasn't the file.
    fn drag_out(&self, ui: &mut Ui, path: &str) {
        if !crate::remote_screens::is_remote() {
            ui.drag_files_out(taskproxy::shell_view::project_file_path(&self.app, path).into_iter().collect());
        }
    }

    /// The picture of `path` drawn at `rect` in Preview: dragged into another app as its file, and its menu.
    fn picture_ui(&mut self, ui: &mut Ui, path: &str, rect: Rect) {
        let id = ui.make_id(("picture", path));
        let response = ui.interact(rect, id, fabric_ui::Sense::DRAG);
        if ui.drag_source(&response, Sharing) {
            ui.drag_ghost(|ui| {
                ui.label(path.rsplit('/').next().unwrap_or(path));
            });
            self.drag_out(ui, path);
        }
        ui.context_menu(&response, |ui| {
            self.copy_entry_item(ui, path, false);
            if ui.menu_item("Copy Path").clicked() {
                self.copy_path(path);
            }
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
        if proxy::convertible(path, dir) && ui.menu_item("Convert to Proxy Terminal").clicked() {
            self.convert_to_proxy(path, false);
        }
        if !path.is_empty() {
            self.copy_entry_item(ui, path, dir);
        }
        if ui.menu_item("Copy Path").clicked() {
            self.copy_path(path);
        }
        // (On this computer's own screen only: a remote browser's has no file manager here to show)
        if !crate::remote_screens::is_remote() && ui.menu_item("Reveal in File Manager").clicked() {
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
                // (A folder remembered open since it was deleted elsewhere is no failure of anyone's to show)
                Err(err) if !dir.is_empty() && taskproxy::services::is_folder_not_found(&err) => {
                    Incoming::Gone { dir }
                }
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
        for tab in std::mem::take(&mut self.tabs) {
            self.highlight.send(Highlight::LspClose {
                path: tab.path.clone(),
            });
            self.highlight.send(Highlight::Close { path: tab.path });
        }
        // (Nothing of the project left goes on playing)
        self.media.stop();
        // Nothing of the last project's stays: its alerts, dialogs, problems, places gone back to, previews and
        // answers still coming (2026-12-20: a file's deleted note showed in the next project's Files). Only what's the
        // person's own across projects is kept, and the language servers' problems already on their way.
        let mut fresh = Files::new(self.app.clone(), self.wake.clone());
        fresh.unused_textures = self.shown_textures();
        fresh.hide_ignored = self.hide_ignored;
        fresh.full_path = self.full_path;
        fresh.wrap_switched = self.wrap_switched;
        fresh.minimap_switched = self.minimap_switched;
        fresh.ai.models = self.ai.models.take();
        // (The same turns, so the old files' closing reaches the highlighter before the new ones open)
        fresh.highlight.turns = self.highlight.turns.clone();
        fresh.highlight.lsp_turns = self.highlight.lsp_turns.clone();
        if let (Ok(mut old), Ok(mut new)) = (self.inbox.lock(), fresh.inbox.lock()) {
            new.extend(old.drain(..).filter(|item| matches!(item, Incoming::Diagnostics { .. } | Incoming::CoverageChanged)));
        }
        *self = fresh;
        self.project = Some(id);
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
        // (The project's own tabs read first: another screen may open a file before Files has shown in the project, and
        // reading them on Files' first frame dropped it)
        self.load_project();
        self.open_tab(path, true);
        self.show_file = true;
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
            ahead: ahead::Ahead::default(),
            image: None,
            previewing: false,
            drawing: None,
            saving: false,
            save_again: None,
            text_kept: None,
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
        // (2026-12-13: while its own save was going, the file kept from before read as another screen's choice, and a
        // tab just closed, moved or left was opened again)
        if active == self.seen_active || self.syncing > 0 {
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

    /// Whether editors show a minimap in their scrollbar's place: the app's data's `app-editor-minimap`, on unless
    /// it's false.
    pub fn minimap(&self) -> bool {
        self.minimap_switched.unwrap_or_else(|| taskproxy::shell_view::app_value(&self.app, "app-editor-minimap") != Value::Bool(false))
    }

    /// Switches the minimap for every editor.
    pub fn toggle_minimap(&mut self) {
        let on = !self.minimap();
        self.minimap_switched = Some(on);
        self.call("patch_app_data", json!({ "patch": { "set": { "app-editor-minimap": on } }, "screen": "native-files" }), |result| match result {
            Ok(_) => Incoming::MinimapSaved,
            Err(err) => Incoming::Failed(err),
        });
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
                self.folders.insert(dir, Rc::new(entries));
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
                    } else if value["large"] == Value::Bool(true) {
                        // (The services read no text past this size, which may well be text: a long log)
                        tab.not_text = Some(String::from("This file is over 20 MB, too large to show as text here."));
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
                tab.ahead.opened(editor.revision());
                tab.editor = Some(editor);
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
                // (A new editor: its coverage asked for again)
                self.coverage.asked.remove(&path);
                if let Some(edits) = self.pending_edits.remove(&path) {
                    self.apply_edits(&path, &edits);
                }
            }
            Incoming::OpenChanged { root, files } => {
                let open = taskproxy::shell_view::open_project_path(&self.app).map(|path| path.replace('\\', "/"));
                if open.as_deref() == Some(root.as_str()) {
                    for path in &files {
                        self.read_again(path);
                    }
                }
            }
            Incoming::ReadAgain { path, had, value } => self.read_again_came(path, &had, value),
            Incoming::Saved { path, text, hash } => {
                self.highlight.send(Highlight::LspSaved { path: path.clone() });
                self.drafts.remove(&path);
                let mut again = None;
                if let Some(tab) = self.tab_mut(&path) {
                    tab.hash = hash;
                    tab.saved = text;
                    tab.conflict = false;
                    tab.dirty = tab
                        .editor
                        .as_ref()
                        .is_some_and(|editor| editor.text() != tab.saved);
                    tab.saving = false;
                    again = tab.save_again.take().filter(|_| tab.dirty);
                }
                self.note = Some(format!("Saved {path}."));
                self.unsynced = Some(Instant::now());
                // (A save asked for meanwhile goes now, with the hash this one gave)
                if let Some(force) = again
                    && let Some(at) = self.tabs.iter().position(|tab| tab.path == path)
                {
                    self.save(at, force);
                    return;
                }
                if self.run_after_save.as_deref() == Some(path.as_str()) {
                    self.run_after_save = None;
                    self.run(&path);
                }
            }
            Incoming::Conflict { path } => {
                self.drop_run_after_save(&path);
                if let Some(tab) = self.tab_mut(&path) {
                    tab.conflict = true;
                    (tab.saving, tab.save_again) = (false, None);
                }
            }
            Incoming::SaveFailed { path, err } => {
                self.drop_run_after_save(&path);
                if let Some(tab) = self.tab_mut(&path) {
                    (tab.saving, tab.save_again) = (false, None);
                }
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
            Incoming::Tokens { path, from, revision, ahead, lines } => self.tokens_came(&path, from, revision, ahead, lines),
            Incoming::Stale { path, lines } => {
                if let Some(Tab { editor: Some(editor), ahead, .. }) = self.tab_mut(&path) {
                    ahead.from(lines.start);
                    editor.forget_tokens(lines);
                }
            }
            Incoming::Changed { note, dirs } => {
                self.note = Some(note);
                for dir in dirs {
                    self.list(&dir);
                }
            }
            Incoming::Failed(err) => self.note = Some(err),
            Incoming::Synced(result) => {
                self.syncing = self.syncing.saturating_sub(1);
                if let Err(err) = result {
                    self.note = Some(err);
                    // (What's kept still names the file before: not another screen's choice)
                    if let Some((_, kept)) = taskproxy::shell_view::project_value(&self.app, "_explorer") {
                        self.seen_active = kept["active"].as_str().unwrap_or_default().to_string();
                    }
                }
            }
            Incoming::Gone { dir } => {
                let inside = format!("{dir}/");
                self.expanded.retain(|open| *open != dir && !open.starts_with(&inside));
                self.folders.retain(|open, _| *open != dir && !open.starts_with(&inside));
                self.unsynced = Some(Instant::now());
            }
            Incoming::ToProxy { from, result } => self.converted(&from, result),
            Incoming::Deleted { path, note, dirs } => {
                self.deleted(&path);
                self.receive(Incoming::Changed { note, dirs });
            }
            Incoming::Symbols { path, result } => self.take_symbols(path, result),
            Incoming::Formatted { path, revision, result } => self.take_formatted(path, revision, result),
            Incoming::Folds { path, revision, result } => self.take_folds(&path, revision, result),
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
                self.folds_for_server(&path);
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
            Incoming::CoverageLines { path, generation, result } => self.coverage_came(&path, generation, result),
            Incoming::CoverageChanged => self.coverage_changed(),
            Incoming::CoverageSaved => self.coverage.switched = None,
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
                self.ask_fixes(&path);
            }
            Incoming::FixFound { path, generation, at, title } => {
                let Some(fixes) = self.fixes.get_mut(&path).filter(|f| f.generation == generation) else { return };
                match (at, title) {
                    (Some(at), Some(title)) => {
                        fixes.each.insert(at, title);
                    }
                    (None, title) => fixes.all = title,
                    _ => {}
                }
            }
            Incoming::RenameEdits { files, revisions, fix } => {
                // Edits for text since changed would land in the wrong places: none are made (2026-12-10: they were)
                let changed: Vec<&String> = files
                    .keys()
                    .filter(|path| {
                        let tab = self.tabs.iter().find(|tab| tab.path == **path);
                        match revisions.get(*path) {
                            // (Open then: its text must be the same text still)
                            Some(then) => tab.and_then(|tab| tab.editor.as_ref()).map(CodeEditor::revision) != Some(*then),
                            // (Read from disk then: it must not have changes now)
                            None => tab.is_some_and(|tab| tab.dirty),
                        }
                    })
                    .collect();
                if let Some(first) = changed.first() {
                    self.note = Some(match &fix {
                        Some(_) => format!("{first} changed while the language server worked out its fix, so nothing was changed. Fix it again."),
                        None => format!("{first} changed while the language server renamed, so nothing was renamed. Rename again."),
                    });
                    return;
                }
                // Every file it changes is opened with its changes made, not saved, for the user to check.
                let count = files.len();
                for (path, edits) in files {
                    self.open_tab(&path, false);
                    if !self.apply_edits(&path, &edits) {
                        self.pending_edits.insert(path, edits);
                    }
                }
                let files_said = if count == 1 { "file" } else { "files" };
                self.note = Some(match fix {
                    Some(title) => format!("{title}: changed in {count} {files_said}, not saved yet."),
                    None => format!("Renamed in {count} {files_said}, not saved yet."),
                });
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
            Incoming::MinimapSaved => self.minimap_switched = None,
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
        let Some(tab) = self.tabs.get_mut(at) else { return };
        if tab.editor.is_none() {
            return;
        }
        // (One save of a file at a time: a second sent with the hash the first replaces was refused as changed on
        // disk, by this very save, 2026-12-10)
        if tab.saving {
            tab.save_again = Some(force || tab.save_again == Some(true));
            return;
        }
        tab.saving = true;
        let Some(editor) = &tab.editor else { return };
        let text = editor.text();
        let contents = if tab.eol == "crlf" {
            text.replace('\n', "\r\n")
        } else {
            text.clone()
        };
        let path = tab.path.clone();
        let args =
            json!({ "path": path, "contents": contents, "baseHash": tab.hash, "force": force, "project": self.project });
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
        let path = tab.path.clone();
        if let Some(editor) = tab.editor.as_mut() {
            editor.set_text(&saved);
            tab.dirty = false;
            tab.conflict = false;
            self.highlight.send(Highlight::LspOpen {
                path: path.clone(),
                text: saved.clone(),
            });
            self.highlight.send(Highlight::Open {
                path: path.clone(),
                text: saved,
            });
            // (Text set afresh has none of what was put on it: its problems shown again, its coverage asked again;
            // 2026-12-10, both went until the file was opened again)
            self.show_problems(&path);
            self.coverage.asked.remove(&path);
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
        let (app, answers) = (self.app.clone(), self.answers());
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
            answers.push(Incoming::Trusted(result.map(|_| ())));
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
            self.keep_state();
        }
    }

    /// Keeps open tabs, open folders and drafts in the project's data, once typing pauses.
    fn sync(&mut self) {
        let Some(changed) = self.unsynced else { return };
        if changed.elapsed() < DRAFT_DELAY {
            return;
        }
        self.keep_state();
    }

    /// Keeps the drafts and open tabs in the project's data now.
    fn keep_state(&mut self) {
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
            |result| Incoming::Synced(result.map(|_| ())),
        );
        self.syncing += 1;
    }

    /// Opens a place's file with the place chosen.
    pub fn go_to_place(&mut self, place: Place) {
        self.open(&place.path);
        self.pending_found = None;
        self.pending_place = Some(place);
        self.pending_centered = false;
    }

    /// Opens a file at a line (from 0), in the middle of the editor where the file allows, and marked as a search
    /// result is.
    pub fn go_to_line_centered(&mut self, path: &str, line: usize) {
        self.go_to_place(Place { path: path.to_string(), line, ch: 0, end_line: line, end_ch: 0, text: String::new() });
        self.pending_centered = true;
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
        let revisions: HashMap<String, u64> = self.tabs.iter().filter_map(|tab| Some((tab.path.clone(), tab.editor.as_ref()?.revision()))).collect();
        self.call("lsp_request", args, move |result| match result {
            Ok(found) => Incoming::RenameEdits {
                files: found["files"].as_object().cloned().unwrap_or_default(),
                revisions,
                fix: None,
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
                    json!({ "path": path, "dir": folder, "project": self.project }),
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
                json!({ "path": path, "project": self.project }),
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
            json!({ "from": from, "to": to, "project": self.project }),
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
        self.look_when_in_view();
        self.watch_open();
        self.sync();
        self.coverage_tick();
        self.complete_when_due();
        self.folds_when_due();
        self.fix_when_open();
        self.highlight_ahead();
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
        // (In a phone's width one at a time: the file once one is opened, else the files)
        let single = inner.width() < ONE_PANE_W;
        let shown = screen.borrow_mut().pane_to_show();
        if let Some(pane) = shown {
            inner_ui.show_split_pane("files-split", pane);
        }
        inner_ui.split_collapsing(
            "files-split",
            fabric_ui::widgets::SplitOptions::horizontal("Files and the file", initial).min(200.0, 200.0),
            ("Files", "File"),
            single,
            |ui| screen.borrow_mut().side_ui(ui),
            |ui| screen.borrow_mut().main_ui(ui),
        );
    }

    /// The pane to show now where only one fits: the file's when one was just opened, the files' while none is open.
    fn pane_to_show(&mut self) -> Option<fabric_ui::widgets::SplitPane> {
        let opened = std::mem::take(&mut self.show_file);
        match (self.active, opened) {
            (None, _) => Some(fabric_ui::widgets::SplitPane::First),
            (Some(_), true) => Some(fabric_ui::widgets::SplitPane::Second),
            _ => None,
        }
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
            let is_dir = self.folders.get(&parent_of(path)).is_some_and(|entries| entries.iter().any(|entry| entry.path == *path && entry.dir));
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
        self.replace_proxy_ui(ui);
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
                    // (Enter in the name does the action)
                    crate::widgets::entered(ui, |ui| crate::widgets::text_field_above(ui, "Name", &mut self.name, "Name", false)).1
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

    /// Reads the open file at `path` again, for what may have changed it since. A file on its way, being saved, or
    /// played rather than shown is left alone.
    fn read_again(&self, path: &str) {
        let Some(tab) = self.tabs.iter().find(|tab| tab.path == path) else { return };
        let shown = tab.editor.is_some() || tab.image.is_some() || tab.not_text.is_some();
        if !shown || tab.saving || sound::plays_natively(path) || preview::media_kind(path).is_some() {
            return;
        }
        let (path, had) = (path.to_string(), tab.hash.clone());
        self.call("explorer_read", json!({ "path": path }), move |value| Incoming::ReadAgain { path, had, value });
    }

    /// An open file as it is on disk now. One with no changes of the user's shows it, keeping its place; one with changes
    /// keeps them and says the file changed. A file that can't be read (deleted, say) keeps what it shows.
    fn read_again_came(&mut self, path: String, had: &str, value: Result<Value, String>) {
        let Ok(value) = value else { return };
        let hash = value["hash"].as_str().unwrap_or_default().to_string();
        let Some(tab) = self.tab_mut(&path) else { return };
        // (Saved or read since it was asked for: this answer is older than what the tab has)
        if tab.saving || tab.hash != had {
            return;
        }
        if hash == tab.hash {
            // (Changed, and put back since)
            tab.conflict = false;
            return;
        }
        let now = value["text"].as_str().map(|text| text.replace("\r\n", "\n"));
        if let Some(editor) = tab.editor.as_mut() {
            let text = editor.text();
            let same = now.as_deref() == Some(text.as_str());
            if text != tab.saved && !same {
                tab.conflict = true;
                return;
            }
            if let Some(now) = now
                && (same || (!editor.read_only && now.len() < READ_ONLY_AT))
            {
                if !same {
                    editor.apply_edit(vec![change_between(&text, &now)], Vec::new(), 0.0);
                }
                tab.saved = now;
                tab.hash = hash;
                tab.eol = value["eol"].as_str().unwrap_or("lf").to_string();
                (tab.dirty, tab.conflict) = (false, false);
                self.drafts.remove(&path);
                self.coverage.asked.remove(&path);
                self.unsynced = Some(Instant::now());
                return;
            }
        }
        // An image, a file that wasn't text or isn't any more, or one too large to edit: opened afresh
        tab.editor = None;
        tab.not_text = None;
        tab.conflict = false;
        if let Some(preview::Preview::Shown { texture, .. }) = tab.image.take() {
            self.unused_textures.push(texture);
        }
        self.receive(Incoming::Read { path, value: Ok(value) });
    }

    /// Tells the services which files are open, when that changed.
    fn watch_open(&mut self) {
        if !self.tabs.iter().map(|tab| &tab.path).eq(self.watched.iter()) {
            self.watched = self.tabs.iter().map(|tab| tab.path.clone()).collect();
            taskproxy::shell_view::watch_open_files(&self.app, self.listener, self.watched.clone());
        }
    }

    /// Looks at the file shown again as it comes into view: its tab chosen, or Files shown again after another page.
    fn look_when_in_view(&mut self) {
        let shown = self.shown_file();
        if self.in_view != shown {
            if let Some(path) = &shown {
                self.read_again(path);
            }
            self.in_view = shown;
        }
    }

    /// Another page is in view instead of Files.
    pub fn out_of_view(&mut self) {
        self.in_view = None;
    }

    /// Lists the open folders again, reads git's marks and looks at the open files again, for changes made outside
    /// Task Proxy (2026-12-21: open files were left out, so one changed elsewhere went on showing its old text).
    fn refresh(&mut self) {
        self.list("");
        for dir in self.expanded.clone() {
            self.list(&dir);
        }
        self.read_marks();
        for tab in &self.tabs {
            self.read_again(&tab.path);
        }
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
    fn note_row(&mut self, id: fabric_ui::Id, focused: bool, path: &str, dir: bool, open: bool, depth: usize) {
        if focused {
            self.tree_focus = Some(self.tree_rows.len());
        }
        self.tree_rows.push(TreeKeyRow { path: path.to_string(), id, dir, open, depth });
    }

    /// The tree's keys, on the row with focus: Up and Down (Home, End) move to the row before or after, choosing it;
    /// Right opens a folder (then goes into it) and Left closes it (else goes to its folder); Enter opens a file or
    /// opens and closes a folder; F2 renames and Delete deletes, asking first. As the web app's tree, and VS Code's.
    fn tree_keys(&mut self, ui: &mut Ui) {
        use fabric_ui::Key;
        let Some(at) = self.tree_focus else { return };
        let rows = self.tree_rows.clone();
        let Some(row) = rows.get(at).cloned() else { return };
        match tree_step(ui, &rows, at) {
            Some(TreeStep::To(to)) => {
                self.chosen = Some(rows[to].path.clone());
                ui.ctx().request_focus_visible(rows[to].id);
                return;
            }
            Some(TreeStep::Open(open)) => {
                self.chosen = Some(row.path.clone());
                self.set_open(&row.path, open);
                return;
            }
            None => {}
        }
        if ui.consume_plain_key(Key::Enter) {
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
            let (id, drawn) = crate::widgets::tree_row_near(ui, ("found", path), row.chosen, |ui| crate::widgets::tree_row(ui, &row));
            self.note_row(id, drawn.as_ref().is_some_and(|r| r.has_focus), path, false, false, 0);
            let Some(response) = drawn else { continue };
            if response.clicked() {
                self.chosen = Some(path.clone());
                self.open(path);
            }
            ui.context_menu(&response, |ui| self.tree_menu(ui, path, false));
            if ui.drag_source(&response, Sharing) {
                self.drag_out(ui, path);
            }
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
        for entry in entries.iter() {
            if entry.ignored && self.hide_ignored {
                continue;
            }
            let chosen = self.chosen.as_deref() == Some(entry.path.as_str());
            let open = entry.dir && self.expanded.contains(&entry.path);
            let icon = entry_icon(entry.dir, open);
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
            // (Only the rows near what's in view are drawn: an open folder can hold tens of thousands)
            let (id, drawn) = crate::widgets::tree_row_near(ui, ("entry", &entry.path), chosen, |ui| crate::widgets::tree_row(ui, &row));
            self.note_row(id, drawn.as_ref().is_some_and(|r| r.has_focus), &entry.path, entry.dir, open, depth);
            let Some(response) = drawn else {
                if open {
                    self.folder_ui(ui, &entry.path, depth + 1);
                }
                continue;
            };
            if chosen && self.reveal {
                ui.scroll_to_rect(response.rect);
                self.reveal = false;
            }
            ui.context_menu(&response, |ui| self.tree_menu(ui, &entry.path, entry.dir));
            if ui.drag_source(&response, Moving(entry.path.clone())) {
                self.drag_out(ui, &entry.path);
            }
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
        // The file is drawn in a part of its own either way, so its widgets keep their ids as the panel comes and goes
        // (2026-12-19: typing `<#` in a script gave the language server a problem, the panel showed, and the editor,
        // drawn somewhere else now, lost focus; `#>` did it again as the panel went)
        let panel = !self.problems.is_empty() || !self.references.is_empty();
        let area = ui.max_rect();
        let at = ui.cursor();
        let file_h = if panel { (area.max.y - at.y - IDE_H).max(120.0) } else { (area.max.y - at.y).max(0.0) };
        let file = Rect::from_min_size(at, vec2(ui.available_width(), file_h));
        self.file_ui(&mut ui.child_ui(file, Direction::Vertical));
        if panel {
            let below = Rect::from_min_max(vec2(at.x, file.max.y + 6.0), vec2(file.max.x, area.max.y));
            self.ide_ui(&mut ui.child_ui(below, Direction::Vertical));
            ui.reserve(Rect::from_min_max(at, below.max));
        } else {
            ui.reserve(file);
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

    /// Tab `at`'s file: its bar (path, Word Wrap, Minimap, Show Coverage, Revert, Save), and the file. `focused`: its pane has
    /// focus, so the find bar and the editor's tools are its.
    fn tab_ui(&mut self, ui: &mut Ui, at: usize, focused: bool) {
        let (path, dirty, conflict) = {
            let tab = &self.tabs[at];
            (tab.path.clone(), tab.dirty, tab.conflict)
        };
        let mut wrap = self.wrap();
        let mut minimap = self.minimap();
        let mut covered = self.coverage_on();
        // The file's path, Word Wrap, Minimap, Show Coverage, Revert and Refresh File at the left edge, Save at the right
        let save = if dirty { "Save" } else { "Saved" };
        let ((wrapped, mapped, coverage, revert, again), saved) = crate::widgets::action_row(
            ui,
            |ui| {
                crate::widgets::row_label(ui, &path);
                // (Named with its keys as they're bound now: 2026-12-08, it always said Alt+Z)
                let label = crate::keys::tip(ui, "Word Wrap", "files.wordWrap");
                let wrapped = crate::widgets::row_checkbox(ui, &mut wrap, &label).changed();
                let mapped = crate::widgets::row_checkbox(ui, &mut minimap, MINIMAP).changed();
                let shown = crate::widgets::row_checkbox(ui, &mut covered, SHOW_COVERAGE);
                // (What the colours mean: red was read as tests failing, and no colour as untested)
                ui.tooltip(&shown, &coverage::legend_text());
                let coverage = shown.changed();
                let revert = ui.add_enabled(dirty, |ui| crate::widgets::button(ui, "Revert", "secondary")).clicked();
                (wrapped, mapped, coverage, revert, crate::widgets::button(ui, "Refresh File", "secondary").clicked())
            },
            &[crate::widgets::Action::new(save, "primary").enabled(dirty)],
        );
        if wrapped {
            self.toggle_wrap();
        }
        if mapped {
            self.toggle_minimap();
        }
        if coverage {
            self.toggle_coverage();
        }
        if revert {
            self.revert(at);
        }
        if again {
            self.read_again(&path);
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
            // view, from the local file server. One plays at a time: a pane without focus showing another while one
            // plays says so (2026-12-10: two panes of sound or video, or one beside a PDF, each stopped the other's
            // every frame, reading the files again and again).
            let played = if !media::Media::may_play(&path) {
                false
            } else if focused || self.media.shows(&path) || self.media.idle() {
                self.media.ui(ui, &path)
            } else {
                ui.wrapped_label("A sound or video plays in another pane. Choose this pane to play this one here.");
                true
            };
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
        // (A place in its text to go to shows as text: in Preview, it waited until Raw was chosen)
        if self.pending_place.as_ref().is_some_and(|place| place.path == path) && self.tabs[at].editor.is_some() {
            self.tabs[at].previewing = false;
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
            if std::mem::take(&mut self.pending_centered) {
                let text = editor.lines().get(from.line).map_or("", |l| l.as_str());
                let start = text.len() - text.trim_start().len();
                let end = text.trim_end().len().max(start);
                let pos = |ch| fabric_ui::widgets::code_editor::Pos::new(from.line, ch);
                editor.set_marks(vec![(pos(start), pos(end))]);
                editor.reveal_centered();
            }
            self.pending_place = None;
        }
        if focused {
            self.find_bar_ui(ui, at);
        }
        let features: Vec<String> = self.tabs[at].lsp.as_ref().filter(|s| s["state"] == "running").and_then(|s| s["features"].as_array().cloned()).unwrap_or_default().iter().filter_map(|f| f.as_str().map(String::from)).collect();
        let Tab { editor: Some(editor), ahead, .. } = &mut self.tabs[at] else {
            ui.weak("Reading…");
            return;
        };
        editor.wrap = wrap;
        editor.minimap = minimap;
        let before = editor.primary_selection().head;
        // (An id of its own, not counted from what's drawn before it, so a bar that comes and goes above it, such as the
        // warning that the file changed on disk, doesn't take its focus)
        let response = ui.push_id(("file-editor", &path), |ui| ui.code_editor(editor));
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
                    ahead.sent(editor.revision(), first);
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
        let revision = editor.revision();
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
                revision,
                ahead: false,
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
            self.folds_after_edit(&path);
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
        let mut fix_all_ai = None;
        let mut auto: Option<(Place, String)> = None;
        let mut auto_all = None;
        // (One file is written with AI at a time)
        let busy = self.ai.job.is_some() || self.ai.fix.is_some();
        ui.scroll_area("problems", f32::INFINITY, |ui| {
            for (path, list) in &self.problems {
                let fixes = self.fixes.get(path);
                // (Only what's near the view is drawn: a language server can find thousands)
                ui.near_view(("problems-of", path), None, false, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(path);
                        // The language server's own Fix All, where it has one, then Fix All with AI
                        if let Some(title) = fixes.and_then(|f| f.all.clone()) {
                            let r = crate::widgets::button(ui, "Fix All", "primary");
                            ui.tooltip(&r, &format!("{title}: the language server's own fixes for this file, made unsaved for you to check"));
                            if r.clicked() {
                                auto_all = Some(path.clone());
                            }
                        }
                        let r = ui.add_enabled(!busy, |ui| crate::widgets::button(ui, "Fix All with AI", "info"));
                        ui.tooltip(&r, "Write the file with AI, asked to fix every problem in it, for you to check");
                        if r.clicked() {
                            fix_all_ai = Some(path.clone());
                        }
                    });
                });
                for (at, place) in list.iter().enumerate() {
                    ui.near_view(("problem", path, at), None, false, |ui| {
                        let (severity, message) = place.text.split_once('\u{1}').unwrap_or(("error", place.text.as_str()));
                        let text = format!("{}:{}  {}: {}", place.line + 1, place.ch + 1, severity, message);
                        let offered = fixes.and_then(|f| f.each.get(&(place.line, place.ch, place.text.clone())).cloned());
                        ui.horizontal(|ui| {
                            // The language server's quick fix, where it has one
                            if let Some(title) = offered {
                                let r = crate::widgets::button(ui, "Fix", "primary");
                                ui.tooltip(&r, &format!("{title}: the language server's fix, made unsaved for you to check"));
                                if r.clicked() {
                                    auto = Some((place.clone(), title));
                                }
                            }
                            let r = ui.add_enabled(!busy, |ui| crate::widgets::button(ui, "Fix with AI", "info"));
                            ui.tooltip(&r, "Write the file with AI, asked to fix only this problem, for you to check");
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
        if let Some((place, title)) = auto {
            self.fix_problem(&place, &title);
        }
        if let Some(path) = auto_all {
            self.fix_all(&path);
        }
        if let Some(place) = fix {
            self.fix_with_ai(place);
        }
        if let Some(path) = fix_all_ai {
            self.fix_all_with_ai(&path);
        }
    }

    /// Where a symbol is used, as Find References found, each opening its place.
    fn references_ui(&mut self, ui: &mut Ui) {
        ui.weak(&format!("{} references", self.references.len()));
        let mut chosen = None;
        ui.scroll_area("references", f32::INFINITY, |ui| {
            for (at, place) in self.references.iter().enumerate() {
                let r = ui.near_view(("reference", at), None, false, |ui| ui.selectable(false, &format!("{}:{}:{}", place.path, place.line + 1, place.ch + 1)));
                if r.is_some_and(|r| r.clicked()) {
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
                ui.wrapped_label(&format!("A language server reads the project and can run its code, such as build scripts. Trust {} to start {language}'s in it, and to run its scripts.", crate::trust::project_name(&self.app)));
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
                ui.wrapped_label(&format!("Run {path}? {} isn't trusted to run its scripts yet. A project's scripts can do anything your user account can, so only trust one you know.", crate::trust::project_name(&self.app)));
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
        let answered = tokio::time::timeout(Duration::from_secs(60), async {
            loop {
                harness.step();
                if done(&files.borrow()) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await;
        assert!(answered.is_ok(), "the services answered: {}", harness.tree().dump());
        crate::ui::settled(harness).await;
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

    /// A line an edit after it changes the highlighting of is coloured again: `===` typed under a line makes it a
    /// Markdown heading (2026-12-12: the editor kept the colours it had, as it asks again only from the edit down).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_line_an_edit_under_it_makes_a_heading_is_coloured_again() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("README.md");
        let heading = fabric_ui::widgets::code_editor::code_class("heading");
        let words = |f: &Files| f.tabs.iter().find(|t| t.path == "README.md").and_then(|t| t.editor.as_ref()).and_then(|e| e.tokens(2).map(<[_]>::to_vec));
        until(&files, &mut harness, |f| words(f).is_some()).await;
        assert!(!words(&files.borrow()).unwrap().iter().any(|(_, class)| *class == heading), "a paragraph at first");
        let type_at = |files: &std::rc::Rc<std::cell::RefCell<Files>>, line: usize, ch: usize, text: &str| {
            let mut f = files.borrow_mut();
            let tab = f.tabs.iter_mut().find(|t| t.path == "README.md").unwrap();
            let editor = tab.editor.as_mut().unwrap();
            editor.set_selections(vec![fabric_ui::widgets::code_editor::Selection::caret(fabric_ui::widgets::code_editor::Pos::new(line, ch))], None, false);
            editor.type_text(text, 0.0);
        };
        // A line under it first, coloured, then `===` typed on that line alone: the edit is after the words' line
        type_at(&files, 2, 6, "\n");
        until(&files, &mut harness, |f| words(f).is_some()).await;
        crate::ui::settled(&mut harness).await;
        type_at(&files, 3, 0, "===");
        until(&files, &mut harness, |f| words(f).is_some_and(|tokens| tokens.iter().any(|(_, class)| *class == heading))).await;
    }

    /// The whole of each open file is highlighted behind the lines in view, those not shown too, so the minimap has
    /// its colors to the end and a file switched to is colored already; an edit colors the rest of it again.
    #[tokio::test(flavor = "multi_thread")]
    async fn open_files_are_highlighted_to_their_ends_before_theyre_scrolled_or_switched_to() {
        let (app, dir) = project().await;
        let root = dir.path().join("repo");
        let long = (0..1500).map(|n| format!("fn f{n}() {{}}")).collect::<Vec<_>>().join("\n");
        std::fs::write(root.join("src/long.rs"), &long).unwrap();
        std::fs::write(root.join("src/other.rs"), &long).unwrap();
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/other.rs");
        files.borrow_mut().open("src/long.rs");
        let whole = |f: &Files, path: &str| f.tabs.iter().find(|t| t.path == path).and_then(|t| t.editor.as_ref()).is_some_and(|e| (0..1500).all(|line| e.tokens(line).is_some_and(|runs| runs.iter().any(|(_, class)| *class != 0))));
        until(&files, &mut harness, |f| whole(f, "src/long.rs") && whole(f, "src/other.rs")).await;
        // A comment opened on the first line: every line after it is one, to the end
        {
            let mut f = files.borrow_mut();
            let editor = f.tabs.iter_mut().find(|t| t.path == "src/long.rs").unwrap().editor.as_mut().unwrap();
            editor.set_selections(vec![fabric_ui::widgets::code_editor::Selection::caret(fabric_ui::widgets::code_editor::Pos::new(0, 0))], None, false);
            editor.type_text("/*", 0.0);
        }
        let comment = fabric_ui::widgets::code_editor::code_class("comment");
        until(&files, &mut harness, |f| f.tabs.iter().find(|t| t.path == "src/long.rs").and_then(|t| t.editor.as_ref()).is_some_and(|e| (1..1500).all(|line| e.tokens(line).is_some_and(|runs| runs.iter().all(|(_, class)| *class == comment))))).await;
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

    /// A file another screen opens before Files was first shown in the project (a test's failure, a search result)
    /// stays open and shown once Files shows: Files reads the project's open tabs first (before, reading them on its
    /// first frame dropped the file opened).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_opened_before_files_first_shows_stays_open() {
        let (app, _dir) = project().await;
        let files = std::rc::Rc::new(std::cell::RefCell::new(Files::new(app.clone(), Arc::new(|| {}))));
        files.borrow_mut().go_to_place(Place { path: String::from("src/main.rs"), line: 1, ch: 0, end_line: 1, end_ch: 0, text: String::new() });
        let drawn = files.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().ui(ui));
        harness.set_size(vec2(1100.0, 800.0));
        crate::ui::settled(&mut harness).await;
        let f = files.borrow();
        assert_eq!(f.active.map(|at| f.tabs[at].path.as_str()), Some("src/main.rs"), "{:?}", f.tabs.iter().map(|t| &t.path).collect::<Vec<_>>());
    }

    /// In a phone's width Files shows its files, then the file once one is opened, each with the whole width
    /// (2026-12-23: side by side, neither had room to read).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_phones_width_shows_the_files_then_the_file_opened() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        harness.set_size(vec2(376.0, 700.0));
        crate::ui::settled(&mut harness).await;
        assert!(harness.query(Role::Button, "New File").is_some(), "the files first: {}", harness.tree().dump());
        files.borrow_mut().open("src/main.rs");
        crate::ui::settled(&mut harness).await;
        assert!(harness.query(Role::Button, "New File").is_none(), "the file alone: {}", harness.tree().dump());
        assert!(harness.query(Role::Tab, "main.rs").is_some(), "{}", harness.tree().dump());
        // Back at the files they stay, until another is opened
        harness.click(Role::Button, "Files").steps(3);
        assert!(harness.query(Role::Button, "New File").is_some(), "{}", harness.tree().dump());
        files.borrow_mut().open("README.md");
        harness.steps(2);
        assert!(harness.query(Role::Button, "New File").is_none());
        // Wide, both
        harness.set_size(vec2(1100.0, 800.0)).steps(2);
        assert!(harness.query(Role::Button, "New File").is_some() && harness.query(Role::Tab, "README.md").is_some());
    }

    /// Lines are coloured by the tests' coverage of the text as read: covered, partly and uncovered each in its tone;
    /// an answer asked of coverage since changed is dropped; edits move the colours with their lines and an answer
    /// meanwhile leaves them; a file changed on disk since the run has none; switched off in the bar, none, and the
    /// switch is kept in the app's data.
    #[tokio::test(flavor = "multi_thread")]
    async fn lines_are_coloured_by_the_coverage_of_the_text_read() {
        use fabric_ui::widgets::LineTone::{Danger, Success, Warning};
        use fabric_ui::widgets::code_editor::{Pos, Selection};
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        crate::ui::settled(&mut harness).await;
        let tones = |files: &Files| files.tabs[0].editor.as_ref().unwrap().line_tones().iter().map(|(l, t)| (*l, *t)).collect::<Vec<_>>();
        let answer = |files: &std::rc::Rc<std::cell::RefCell<Files>>, lines: Value, hash: &str| {
            let generation = files.borrow().coverage.generation;
            files.borrow_mut().receive(Incoming::CoverageLines { path: String::from("src/main.rs"), generation, result: Ok(json!({ "lines": lines, "hash": hash })) });
        };
        let hash = files.borrow().tabs[0].hash.clone();
        assert!(files.borrow().coverage.asked.contains_key("src/main.rs"), "asked for once open");
        answer(&files, json!([[1, "c"], [2, "p"], [3, "f"], [4, "u"]]), &hash);
        assert_eq!(tones(&files.borrow()), vec![(0, Success), (1, Warning), (2, Danger)], "uncovered lines keep the gutter as it is");
        // Show Coverage's tooltip says what the colours mean
        let tip = harness.get(Role::CheckBox, SHOW_COVERAGE).description.clone().unwrap_or_default();
        assert!(tip.contains("Covered: the tests ran it.") && tip.contains("Failed: a failing test failed here.") && tip.contains("No color: no test ran it"), "{tip}");
        // An answer asked of coverage before it changed is dropped
        let old = files.borrow().coverage.generation;
        files.borrow_mut().receive(Incoming::CoverageChanged);
        files.borrow_mut().receive(Incoming::CoverageLines { path: String::from("src/main.rs"), generation: old, result: Ok(json!({ "lines": [], "hash": hash })) });
        assert_eq!(tones(&files.borrow()).len(), 3);
        // Edited: the colours move with their lines, and an answer while it has changes leaves them
        {
            let mut f = files.borrow_mut();
            let editor = f.tabs[0].editor.as_mut().unwrap();
            editor.set_selections(vec![Selection::caret(Pos::new(0, 0))], None, false);
            editor.type_text("// a\n", 0.0);
            f.tabs[0].dirty = true;
        }
        answer(&files, json!([]), &hash);
        assert_eq!(tones(&files.borrow()), vec![(1, Success), (2, Warning), (3, Danger)]);
        // Changed on disk since the run: none
        files.borrow_mut().tabs[0].dirty = false;
        answer(&files, json!([]), "another text's");
        assert!(tones(&files.borrow()).is_empty());
        // Switched off in the bar: none, kept in the app's data
        answer(&files, json!([[1, "c"]]), &hash);
        assert_eq!(tones(&files.borrow()), vec![(0, Success)]);
        harness.click(Role::CheckBox, SHOW_COVERAGE);
        crate::ui::settled(&mut harness).await;
        assert!(tones(&files.borrow()).is_empty());
        assert_eq!(taskproxy::shell_view::app_value(&app, COVERAGE_KEY), Value::Bool(false));
        assert!(!files.borrow().coverage_on());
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

    /// Of a folder with thousands of files, only the rows near what's in view are drawn, and the keys still go to any.
    #[tokio::test(flavor = "multi_thread")]
    async fn only_the_trees_rows_near_the_view_are_drawn_and_the_keys_reach_the_rest() {
        use fabric_ui::Key;
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        let entries = (0..5000).map(|n| Entry { name: format!("f{n:04}.txt"), path: format!("src/f{n:04}.txt"), dir: false, ignored: false }).collect();
        files.borrow_mut().receive(Incoming::Listed { dir: "src".into(), entries });
        files.borrow_mut().expanded.insert("src".into());
        harness.steps(2);
        let shown = |h: &Harness| h.tree().dump().matches("TreeItem").count();
        assert!(shown(&harness) < 150, "{}", shown(&harness));
        assert!(harness.query(Role::TreeItem, "f0001.txt").is_some() && harness.query(Role::TreeItem, "f4000.txt").is_none());
        // End goes to the last row, far below, and Up to the one before it
        harness.focus(Role::TreeItem, "src").step();
        harness.press(Key::End).steps(4);
        let last = files.borrow().tree_rows.last().map(|r| r.path.clone());
        assert_eq!(files.borrow().chosen, last);
        harness.press(Key::Up).steps(4);
        let before = files.borrow().tree_rows.iter().rev().nth(1).map(|r| r.path.clone());
        assert_eq!(files.borrow().chosen, before);
        assert!(shown(&harness) < 150, "{}", shown(&harness));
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

    #[test]
    fn a_change_between_two_texts_covers_only_the_lines_that_differ() {
        for (from, to, first, last) in [
            ("a\nb\nc\nd", "a\nB\nc\nd", 1, 1),
            ("a\nb\nc", "a\nc", 1, 2),
            ("a\nc", "a\nb\nc", 1, 1),
            ("a\na\na", "a\na", 1, 2),
            ("", "a\nb\n", 0, 0),
            ("a\nb\n", "", 0, 2),
            ("one", "two", 0, 0),
        ] {
            let change = change_between(from, to);
            let mut editor = CodeEditor::new(from);
            assert_eq!((change.from.line, change.to.line), (first, last), "{from:?} to {to:?}");
            editor.apply_edit(vec![change], Vec::new(), 0.0);
            assert_eq!(editor.text(), to);
        }
    }

    /// Files changed outside Task Proxy show as they are now once the window comes back: the place kept, a file with
    /// changes of the user's left as it is with the warning, and one deleted left showing what it had.
    #[tokio::test(flavor = "multi_thread")]
    async fn open_files_changed_elsewhere_are_shown_again_when_the_window_comes_back() {
        use fabric_ui::widgets::code_editor::Pos;
        let (app, dir) = project().await;
        let at = |name: &str| dir.path().join("repo").join(name);
        for name in ["clean.txt", "mine.txt", "gone.txt"] {
            std::fs::write(at(name), "one\ntwo\nthree\n").unwrap();
        }
        let (files, mut harness) = screen(&app);
        for name in ["mine.txt", "gone.txt", "clean.txt"] {
            files.borrow_mut().open(name);
        }
        until(&files, &mut harness, |files| files.tabs.len() == 3 && files.tabs.iter().all(|tab| tab.editor.is_some())).await;
        let text = |name: &str| {
            let files = files.borrow();
            files.tabs.iter().find(|tab| tab.path == name).unwrap().editor.as_ref().unwrap().text()
        };
        {
            let mut files = files.borrow_mut();
            let caret = Caret { anchor: Pos::new(2, 3), head: Pos::new(2, 3), goal: None, up: false };
            files.tab_mut("clean.txt").unwrap().editor.as_mut().unwrap().set_selections(vec![caret], None, false);
            let mine = files.tab_mut("mine.txt").unwrap();
            mine.editor.as_mut().unwrap().set_text("mine\n");
            mine.dirty = true;
        }
        std::fs::write(at("clean.txt"), "zero\r\none\r\n2\r\nthree\r\n").unwrap();
        std::fs::write(at("mine.txt"), "theirs\n").unwrap();
        std::fs::remove_file(at("gone.txt")).unwrap();
        window_focused();
        until(&files, &mut harness, |files| {
            files.tabs.iter().any(|tab| tab.path == "mine.txt" && tab.conflict) && files.tabs.iter().any(|tab| tab.path == "clean.txt" && tab.eol == "crlf")
        })
        .await;
        assert_eq!(text("clean.txt"), "zero\none\n2\nthree\n");
        assert_eq!(text("mine.txt"), "mine\n");
        assert_eq!(text("gone.txt"), "one\ntwo\nthree\n");
        {
            let files = files.borrow();
            let clean = files.tabs.iter().find(|tab| tab.path == "clean.txt").unwrap();
            assert!(!clean.dirty && !clean.conflict);
            assert_eq!(clean.editor.as_ref().unwrap().primary_selection().head, Pos::new(3, 3), "the caret stays on its text");
        }
        // Put back as it was: nothing to warn of any more
        std::fs::write(at("mine.txt"), "one\ntwo\nthree\n").unwrap();
        window_focused();
        until(&files, &mut harness, |files| !files.tabs.iter().any(|tab| tab.conflict)).await;
        assert_eq!(text("mine.txt"), "mine\n");
    }

    /// What changed inside Task Proxy, as a pull in the Git Controller does, never takes focus from the window: a file is
    /// looked at again as its tab is chosen, and as Files comes back into view.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_changed_elsewhere_is_shown_as_it_is_now_when_it_comes_into_view() {
        let (app, dir) = project().await;
        let at = |name: &str| dir.path().join("repo").join(name);
        std::fs::write(at("a.txt"), "a\n").unwrap();
        std::fs::write(at("b.txt"), "b\n").unwrap();
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("a.txt");
        files.borrow_mut().open("b.txt");
        until(&files, &mut harness, |files| files.tabs.len() == 2 && files.tabs.iter().all(|tab| tab.editor.is_some())).await;
        let shows = |files: &Files, path: &str, text: &str| files.tabs.iter().any(|tab| tab.path == path && tab.editor.as_ref().is_some_and(|editor| editor.text() == text));
        std::fs::write(at("a.txt"), "a now\n").unwrap();
        files.borrow_mut().open("a.txt");
        until(&files, &mut harness, |files| shows(files, "a.txt", "a now\n")).await;
        std::fs::write(at("a.txt"), "a again\n").unwrap();
        files.borrow_mut().out_of_view();
        until(&files, &mut harness, |files| shows(files, "a.txt", "a again\n")).await;
        // Its own Refresh File
        std::fs::write(at("a.txt"), "a asked for\n").unwrap();
        harness.click(Role::Button, "Refresh File").step();
        until(&files, &mut harness, |files| shows(files, "a.txt", "a asked for\n")).await;
        // And with nothing done here at all: the services say which open files changed, in this project only
        std::fs::write(at("a.txt"), "a by itself\n").unwrap();
        assert_eq!(files.borrow().watched, ["a.txt", "b.txt"]);
        let root = taskproxy::shell_view::open_project_path(&app).unwrap().replace('\\', "/");
        let say = |root: &str| taskproxy::shell_view::testing::send_event(&app, "open-files-changed", json!({ "root": root, "files": ["a.txt"] }));
        say("/another");
        harness.step();
        crate::ui::settled(&mut harness).await;
        assert!(shows(&files.borrow(), "a.txt", "a asked for\n"));
        say(&root);
        until(&files, &mut harness, |files| shows(files, "a.txt", "a by itself\n")).await;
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
        // Enter in the name renames it (2026-12-23: only the button did)
        harness.step();
        harness.focus(Role::TextInput, "Name");
        harness.type_text("GUIDE.md");
        harness.press(fabric_ui::Key::Enter).steps(2);
        assert!(files.borrow().action.is_none(), "asked and done");
        until(&files, &mut harness, |_| _dir.path().join("repo/GUIDE.md").exists() || _dir.path().join("GUIDE.md").exists()).await;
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

    /// A save asked in one project that runs once another is open is refused, and the other project's file of the
    /// same name, even with the same text, left as it was (2026-12-10: it was saved into whichever project was open).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_save_asked_in_one_project_never_lands_in_another() {
        let (app, dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        until(&files, &mut harness, |files| files.tabs.first().is_some_and(|tab| tab.editor.is_some())).await;
        let other = dir.path().join("other");
        std::fs::create_dir_all(other.join("src")).unwrap();
        let theirs = "fn main() {\n    println!(\"hi\");\n}\n";
        std::fs::write(other.join("src/main.rs"), theirs).unwrap();
        // (Opened before Files hears of it)
        let args = Args::new(json!({ "project": { "name": "Other", "path": other.to_string_lossy().replace('\\', "/") } })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
        {
            let mut files = files.borrow_mut();
            files.tabs[0].editor.as_mut().unwrap().set_text("// mine\n");
            files.tabs[0].dirty = true;
            files.save(0, false);
        }
        crate::ui::settle(&mut harness);
        assert_eq!(std::fs::read_to_string(other.join("src/main.rs")).unwrap(), theirs);
        assert_eq!(std::fs::read_to_string(dir.path().join("repo/src/main.rs")).unwrap(), theirs);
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

    /// A line another screen opens shows in the middle of the editor, marked; in a file shown in Preview, its text shows.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_line_opened_from_another_screen_is_in_the_middle_of_the_editor() {
        let (app, dir) = project().await;
        let text: Vec<String> = (0..400).map(|n| format!("line {n}")).collect();
        std::fs::write(dir.path().join("repo/src/notes.md"), text.join("\n")).unwrap();
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        files.borrow_mut().open("src/notes.md");
        until(&files, &mut harness, |files| files.tabs.iter().any(|tab| tab.path == "src/notes.md" && tab.editor.is_some())).await;
        files.borrow_mut().tab_mut("src/notes.md").unwrap().previewing = true;
        harness.steps(2);
        files.borrow_mut().go_to_line_centered("src/notes.md", 200);
        until(&files, &mut harness, |files| files.pending_place.is_none()).await;
        harness.steps(2);
        let line = |files: &std::rc::Rc<std::cell::RefCell<Files>>| files.borrow().tabs.iter().find(|t| t.path == "src/notes.md").and_then(|t| t.editor.as_ref()).map(|e| (e.primary_selection().head.line, e.marks().to_vec())).unwrap();
        let (at, marks) = line(&files);
        assert_eq!((at, marks.len(), marks[0].0.line), (200, 1, 200));
        let code = harness.get(Role::Code, "Contents of src/notes.md").rect;
        harness.click_at(code.center()).step();
        assert!(line(&files).0.abs_diff(200) <= 2, "in the middle: {}", line(&files).0);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_remembered_open_but_deleted_elsewhere_is_forgotten_without_an_error() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        {
            let mut files = files.borrow_mut();
            for dir in ["src", "  ", "  /inner"] {
                files.expanded.insert(String::from(dir));
            }
            files.refresh();
        }
        until(&files, &mut harness, |files| {
            files.folders.contains_key("src") && !files.expanded.iter().any(|dir| dir.starts_with("  "))
        })
        .await;
        harness.step();
        let files = files.borrow();
        assert!(files.expanded.contains("src"));
        assert_eq!(files.note, None);
    }

    /// A tab closed stays closed while the open files are saved: what's kept names it until the save lands, which read
    /// as another screen having chosen it. (A runtime of one thread: the save lands only when the test awaits.)
    #[tokio::test]
    async fn a_closed_tab_stays_closed_while_the_open_files_are_saved() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("README.md");
        files.borrow_mut().open("src/main.rs");
        let kept = || taskproxy::shell_view::project_value(&app, "_explorer").map(|(_, e)| e["active"].clone());
        until(&files, &mut harness, |_| kept() == Some(json!("src/main.rs"))).await;
        {
            let mut f = files.borrow_mut();
            let at = f.tabs.iter().position(|tab| tab.path == "src/main.rs").unwrap();
            f.close(at);
            f.unsynced = Some(Instant::now() - DRAFT_DELAY);
        }
        harness.steps(3);
        assert_eq!(kept(), Some(json!("src/main.rs")), "not landed yet");
        let open = || files.borrow().tabs.iter().map(|tab| tab.path.clone()).collect::<Vec<_>>();
        assert_eq!(open(), ["README.md"]);
        until(&files, &mut harness, |_| kept() == Some(json!("README.md"))).await;
        assert_eq!(open(), ["README.md"]);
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
        assert_eq!(files.ai.asked, "Fix only this warning at line 2, column 5: The macro is never used.\n\nChange nothing else: leave every other line as it is, other problems included.");
        assert!(files.tabs.iter().any(|tab| tab.path == "src/main.rs"), "its file opened");
    }

    /// A file's Fix All with AI writes it with AI asked to fix each of its problems.
    #[tokio::test(flavor = "multi_thread")]
    async fn fix_all_with_ai_asks_to_fix_every_problem_in_the_file() {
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
            let place = |line: usize, text: &str| Place { path: String::from("src/main.rs"), line, ch: 0, end_line: line, end_ch: 3, text: text.to_string() };
            files.problems.insert(String::from("src/main.rs"), vec![place(0, "error\u{1}No main."), place(2, "warning\u{1}Unused.")]);
        }
        harness.step();
        harness.click(Role::Button, "Fix All with AI").step();
        until(&files, &mut harness, |files| files.ai.fix.is_none() && (files.ai.job.is_some() || files.note.is_some())).await;
        let files = files.borrow();
        assert_eq!(files.ai.asked, "Fix these problems:\n- Line 1, column 1, error: No main.\n- Line 3, column 1, warning: Unused.\n\nChange only what fixing them needs.");
        assert!(files.tabs.iter().any(|tab| tab.path == "src/main.rs"), "its file opened");
    }

    /// A problem the language server can fix has Fix, and a file it can fix at once has Fix All, each saying what
    /// it does; a fix's edits go in unsaved. Fixes found for problems since replaced are let go.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_language_servers_fixes_show_by_their_problems_and_go_in_unsaved() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        files.borrow_mut().open_tab_for_test("a.ts", "let a = 1;\n");
        let place = Place { path: String::from("a.ts"), line: 0, ch: 0, end_line: 0, end_ch: 3, text: String::from("warning\u{1}Use const.") };
        let generation = {
            let mut files = files.borrow_mut();
            files.problems.insert(String::from("a.ts"), vec![place.clone()]);
            files.ask_fixes("a.ts");
            files.fixes["a.ts"].generation
        };
        harness.step();
        assert!(harness.query(Role::Button, "Fix").is_none() && harness.query(Role::Button, "Fix All").is_none(), "none offered yet");
        {
            let mut files = files.borrow_mut();
            let key = (0, 0, place.text.clone());
            files.receive(Incoming::FixFound { path: String::from("a.ts"), generation: generation - 1, at: Some(key.clone()), title: Some(String::from("Old")) });
            assert!(files.fixes["a.ts"].each.is_empty(), "an older ask's answer is let go");
            files.receive(Incoming::FixFound { path: String::from("a.ts"), generation, at: Some(key), title: Some(String::from("Use const")) });
            files.receive(Incoming::FixFound { path: String::from("a.ts"), generation, at: None, title: Some(String::from("Fix all")) });
        }
        harness.step();
        harness.get(Role::Button, "Fix");
        harness.get(Role::Button, "Fix All");
        harness.get(Role::Button, "Fix All with AI");
        // The fix's edits, as the language server sends them when Fix is clicked
        let revision = files.borrow().tabs[0].editor.as_ref().unwrap().revision();
        files.borrow_mut().receive(Incoming::RenameEdits {
            files: json!({ "a.ts": [{ "line": 0, "ch": 0, "endLine": 0, "endCh": 3, "text": "const" }] }).as_object().unwrap().clone(),
            revisions: HashMap::from([(String::from("a.ts"), revision)]),
            fix: Some(String::from("Use const")),
        });
        let files = files.borrow();
        assert_eq!(files.tabs[0].editor.as_ref().unwrap().text(), "const a = 1;\n");
        assert!(files.tabs[0].dirty, "not saved");
        assert_eq!(files.note.as_deref(), Some("Use const: changed in 1 file, not saved yet."));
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

    /// Editors show a minimap in their scrollbar's place unless it's switched off, kept in the app's data.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_minimap_is_on_by_default_and_its_switch_turns_it_off_for_every_editor() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        until(&files, &mut harness, |files| files.tabs.first().is_some_and(|tab| tab.editor.is_some())).await;
        harness.step();
        assert!(files.borrow().tabs[0].editor.as_ref().unwrap().minimap);
        harness.click(Role::CheckBox, MINIMAP).step();
        until(&files, &mut harness, |files| files.minimap_switched.is_none()).await;
        harness.step();
        assert!(!files.borrow().tabs[0].editor.as_ref().unwrap().minimap);
        assert_eq!(taskproxy::shell_view::app_value(&app, "app-editor-minimap"), json!(false));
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
        // (Its picture is drawn off the window's thread)
        crate::ui::settled(&mut harness).await;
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

    /// The colours of a file come while its language server is still busy: every job went in one queue, so lines in
    /// view stayed plain while a server's answer (a C# server loading its project) took its time.
    #[tokio::test(flavor = "multi_thread")]
    async fn colours_come_while_the_language_server_is_busy() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        // (A language server's job that doesn't end until the test lets it)
        let (release, held) = tokio::sync::oneshot::channel::<()>();
        let lsp_turns = files.borrow().highlight.turns_for(&Highlight::LspFolds { path: String::from("src/main.rs"), revision: 0 });
        taskproxy::app::spawn_ordered(lsp_turns, async move {
            let _ = held.await;
        });
        files.borrow_mut().open("src/main.rs");
        // (Not `until`, which waits for everything going: the server's job goes on)
        let colored = || files.borrow().tabs.first().is_some_and(|tab| tab.editor.as_ref().is_some_and(|e| e.tokens(0).is_some()));
        tokio::time::timeout(Duration::from_secs(60), async {
            while !colored() {
                harness.step();
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("colored while the server's job goes on");
        let _ = release.send(());
    }

    /// A running language server with folding ranges is asked for the file's folds when it says so, and again once
    /// edits pause, for the text then; its answer folds what brackets don't show, and one that couldn't answer leaves
    /// brackets and indentation. A server without them is never asked.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_language_servers_folds_are_asked_for_on_opening_and_after_edits() {
        let (app, _dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        until(&files, &mut harness, |files| files.tabs.first().is_some_and(|tab| tab.editor.as_ref().is_some_and(|e| e.tokens(0).is_some()))).await;
        let path = String::from("src/main.rs");
        let revision = || files.borrow().tabs[0].editor.as_ref().unwrap().revision();
        let fold_end = |line: usize| files.borrow_mut().tabs[0].editor.as_mut().unwrap().fold_end(line);
        // Without folding ranges among its features: never asked
        files.borrow_mut().receive(Incoming::Lsp { path: path.clone(), status: json!({ "state": "running", "features": ["definition"] }) });
        assert!(files.borrow().folds_asked.is_empty());
        // With them: asked for the text now
        files.borrow_mut().receive(Incoming::Lsp { path: path.clone(), status: json!({ "state": "running", "features": ["foldingRange"] }) });
        assert_eq!(files.borrow().folds_asked, vec![(path.clone(), revision())]);
        // (No server runs here: the services' answer is that it couldn't, and brackets fold)
        crate::ui::settle(&mut harness);
        assert_eq!(fold_end(1), None);
        assert_eq!(fold_end(0), Some(1));
        // What a server answers
        let now = revision();
        files.borrow_mut().receive(Incoming::Folds { path: path.clone(), revision: now, result: Ok(json!([{ "start": 1, "end": 2 }])) });
        assert_eq!(fold_end(1), Some(2), "the server's");
        // Edited: asked again once edits pause, for the edited text
        harness.click(Role::Code, "Contents of src/main.rs").step();
        harness.type_text("x");
        assert!(files.borrow().folds_after.is_some());
        let before = revision();
        // (No server takes the edit here: the services open the file again and say none runs, so none is asked)
        crate::ui::settle(&mut harness);
        assert!(files.borrow().folds_after.is_none());
        assert_eq!(files.borrow().folds_asked.len(), 1, "not asked of a server gone");
        // A server running, once the pause is over: asked for the text then
        files.borrow_mut().tabs[0].lsp = Some(json!({ "state": "running", "features": ["foldingRange"] }));
        files.borrow_mut().folds_after = Some((path.clone(), Instant::now()));
        harness.step();
        assert_eq!(revision(), before);
        let asked = files.borrow().folds_asked.clone();
        assert_eq!(asked.len(), 2);
        assert_eq!(asked[1], (path.clone(), revision()));
        assert_ne!(asked[1].1, asked[0].1);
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
        let revisions = HashMap::from([(String::from("src/main.rs"), files.borrow().tabs[0].editor.as_ref().unwrap().revision())]);
        files.borrow_mut().receive(Incoming::RenameEdits { fix: None,
            files: edits.as_object().unwrap().clone(),
            revisions,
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

    /// The editor keeps its focus as a language server's problems come and go, and the Problems panel shows and
    /// hides under it (2026-12-19: typing `<#` in a script lost focus as the server found it unclosed, and `#>` again
    /// as the problem went).
    #[tokio::test(flavor = "multi_thread")]
    async fn the_editor_keeps_its_focus_as_problems_come_and_go() {
        let (app, dir) = project().await;
        std::fs::write(dir.path().join("repo/run.ps1"), "Write-Host hi\n").unwrap();
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("run.ps1");
        until(&files, &mut harness, |files| files.tabs.first().is_some_and(|tab| tab.editor.is_some())).await;
        harness.step();
        harness.focus(Role::Code, "Contents of run.ps1");
        harness.type_text("<#");
        harness.step();
        let place = Place { path: String::from("run.ps1"), line: 0, ch: 0, end_line: 0, end_ch: 2, text: String::from("error\u{1}Missing closing '#>'.") };
        files.borrow_mut().problems.insert(String::from("run.ps1"), vec![place]);
        harness.steps(2);
        assert!(harness.query(Role::RadioButton, "Problems (1)").is_some(), "the panel shows: {}", harness.tree().dump());
        harness.type_text(" a ");
        harness.step();
        files.borrow_mut().problems.remove("run.ps1");
        harness.steps(2);
        harness.type_text("#>");
        harness.step();
        let text = files.borrow().tabs[0].editor.as_ref().unwrap().text();
        assert_eq!(text, "<# a #>Write-Host hi\n", "every key went to the editor");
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

    /// Files with no project, for tests of what it does with what it holds.
    fn bare() -> (Files, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        (Files::new(app, Arc::new(|| {})), dir)
    }

    /// An answer asked for in the project open before never lands on this project's file of the same path: its text,
    /// hash or save (2026-12-10: answers carried a path alone, so one on its way as another project opened landed on
    /// the new project's tab, whose next save then went with the other file's hash).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_answer_asked_in_the_project_before_never_lands_in_this_one() {
        let (app, dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("README.md");
        until(&files, &mut harness, |files| files.tabs.first().is_some_and(|tab| tab.editor.is_some())).await;
        let before = files.borrow().answers();
        // Another project opens, with a README.md of its own
        let other = dir.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("README.md"), "# Other\n").unwrap();
        let args = Args::new(json!({ "project": { "name": "Other", "path": other.to_string_lossy().replace('\\', "/") } })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
        harness.step();
        files.borrow_mut().open("README.md");
        let text = |files: &Files| files.tabs.iter().find(|t| t.path == "README.md").and_then(|t| t.editor.as_ref()).map(CodeEditor::text);
        until(&files, &mut harness, |files| text(files).as_deref() == Some("# Other\n")).await;
        crate::ui::settled(&mut harness).await;
        // What the project before asked lands now: none of it is taken
        before.push(Incoming::Read { path: String::from("README.md"), value: Ok(json!({ "text": "# Repo\n", "hash": "the other file's", "eol": "lf" })) });
        before.push(Incoming::Saved { path: String::from("README.md"), text: String::from("# Repo\n"), hash: String::from("the other file's") });
        harness.step();
        let f = files.borrow();
        assert_eq!(text(&f).as_deref(), Some("# Other\n"));
        assert!(f.tabs.iter().all(|t| t.hash != "the other file's"), "{:?}", f.tabs.iter().map(|t| &t.hash).collect::<Vec<_>>());
    }

    /// Nothing shown for one project stays in the next one's Files: its alerts, an action asked about, references,
    /// problems (2026-12-20: "Moved … to the trash." showed in the next project's Files).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_projects_alerts_stay_with_it_when_another_opens() {
        let (app, dir) = project().await;
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        {
            let mut f = files.borrow_mut();
            f.note = Some(String::from("Moved notes.txt to the trash."));
            f.media.note = Some(String::from("The sound couldn't be played."));
            f.action = Some(Action::Delete(String::from("README.md")));
            let place = Place { path: String::from("README.md"), line: 0, ch: 0, end_line: 0, end_ch: 1, text: String::from("error\u{1}Bad.") };
            f.references = vec![place.clone()];
            f.problems.insert(String::from("README.md"), vec![place]);
        }
        harness.step();
        assert!(harness.tree().find_label("Moved notes.txt to the trash.").is_some());
        let other = dir.path().join("other");
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(other.join("README.md"), "# Other\n").unwrap();
        let args = Args::new(json!({ "project": { "name": "Other", "path": other.to_string_lossy().replace('\\', "/") } })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
        until(&files, &mut harness, |files| files.folders.get("").is_some_and(|e| e.iter().any(|e| e.path == "README.md") && e.len() == 1)).await;
        harness.step();
        assert!(harness.tree().find_label("Moved notes.txt to the trash.").is_none(), "{}", harness.tree().dump());
        let f = files.borrow();
        assert_eq!(f.note, None);
        assert_eq!(f.media.note, None);
        assert!(f.action.is_none() && f.references.is_empty() && f.problems.is_empty());
    }

    /// A save asked for while one of the same file is on its way waits for it and goes with the hash it gave, so the
    /// newest text is saved and nothing is called changed on disk (2026-12-10: the second went with the hash the first
    /// replaced, and was refused as changed on disk by the first).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_second_save_waits_for_the_first_and_goes_with_its_hash() {
        let (app, dir) = project().await;
        let (files, mut harness) = screen(&app);
        files.borrow_mut().open("src/main.rs");
        until(&files, &mut harness, |files| files.tabs.first().is_some_and(|tab| tab.editor.is_some())).await;
        {
            let mut files = files.borrow_mut();
            for text in ["// one\n", "// two\n"] {
                files.tabs[0].editor.as_mut().unwrap().set_text(text);
                files.tabs[0].dirty = true;
                files.save(0, false);
            }
        }
        until(&files, &mut harness, |files| files.tabs[0].conflict || !files.tabs[0].dirty).await;
        crate::ui::settled(&mut harness).await;
        assert!(!files.borrow().tabs[0].conflict, "called changed on disk by its own save");
        assert!(!files.borrow().tabs[0].dirty);
        assert_eq!(std::fs::read_to_string(dir.path().join("repo/src/main.rs")).unwrap(), "// two\n");
    }

    /// Revert shows the file's problems on it again, and asks for its coverage again (2026-12-10: text set afresh had
    /// neither until the file was opened again).
    #[test]
    fn revert_shows_the_files_problems_and_asks_for_its_coverage_again() {
        let (mut files, _dir) = bare();
        files.open_tab_for_test("a.rs", "fn a() {}\n");
        let place = Place { path: String::from("a.rs"), line: 0, ch: 3, end_line: 0, end_ch: 4, text: String::from("warning\u{1}unused") };
        files.problems.insert(String::from("a.rs"), vec![place]);
        files.show_problems("a.rs");
        files.coverage.asked.insert(String::from("a.rs"), files.coverage.generation);
        files.tabs[0].editor.as_mut().unwrap().set_text("fn b() {}\n");
        files.tabs[0].dirty = true;
        files.revert(0);
        let editor = files.tabs[0].editor.as_ref().unwrap();
        assert_eq!(editor.text(), "fn a() {}\n");
        assert_eq!(editor.diagnostics().len(), 1, "its problems shown again");
        assert!(!files.coverage.asked.contains_key("a.rs"), "its coverage asked for again");
    }

    /// A language server's formatting or rename answered for text since changed is left out, saying so: its edits
    /// would land in the wrong places (2026-12-10: they were made); answered for the text as it is, they're made.
    #[test]
    fn formatting_or_a_rename_for_text_changed_since_is_left_out() {
        let (mut files, _dir) = bare();
        files.open_tab_for_test("a.rs", "fn a() {}\n");
        let edit = json!([{ "line": 0, "ch": 3, "endLine": 0, "endCh": 4, "text": "renamed" }]);
        let asked = files.tabs[0].editor.as_ref().unwrap().revision();
        files.tabs[0].editor.as_mut().unwrap().set_text("// typed\nfn a() {}\n");
        let text = |files: &Files| files.tabs[0].editor.as_ref().unwrap().text();
        files.take_formatted(String::from("a.rs"), asked, Ok(edit.clone()));
        assert_eq!(text(&files), "// typed\nfn a() {}\n");
        assert!(files.note.as_deref().is_some_and(|n| n.contains("changed while it was being formatted")), "{:?}", files.note);
        files.receive(Incoming::RenameEdits { fix: None, files: json!({ "a.rs": edit }).as_object().unwrap().clone(), revisions: HashMap::from([(String::from("a.rs"), asked)]) });
        assert_eq!(text(&files), "// typed\nfn a() {}\n");
        assert!(files.note.as_deref().is_some_and(|n| n.contains("changed while the language server renamed")), "{:?}", files.note);
        // For the text as it is: made
        let now = files.tabs[0].editor.as_ref().unwrap().revision();
        let edit = json!([{ "line": 1, "ch": 3, "endLine": 1, "endCh": 4, "text": "b" }]);
        files.take_formatted(String::from("a.rs"), now, Ok(edit));
        assert_eq!(text(&files), "// typed\nfn b() {}\n");
    }

    /// A preview drawn frame after frame copies its file's text once, and again only once it's edited (2026-12-10:
    /// Preview copied the whole text out of the editor every frame).
    #[test]
    fn a_preview_copies_its_text_only_when_it_changes() {
        let (mut files, _dir) = bare();
        files.open_tab_for_test("a.md", "# A\n");
        let first = files.tabs[0].text_now().unwrap();
        assert!(Arc::ptr_eq(&first, &files.tabs[0].text_now().unwrap()), "the same copy");
        files.tabs[0].editor.as_mut().unwrap().set_text("# B\n");
        let edited = files.tabs[0].text_now().unwrap();
        assert_eq!(&*edited, "# B\n");
        assert!(!Arc::ptr_eq(&first, &edited));
    }

    /// A file too large for the services to read as text says so, rather than that it isn't text.
    #[test]
    fn a_file_too_large_to_read_says_so() {
        let (mut files, _dir) = bare();
        files.open_tab_for_test("big.log", "");
        files.tabs[0].editor = None;
        files.receive(Incoming::Read { path: String::from("big.log"), value: Ok(json!({ "text": null, "large": true, "binary": false, "hash": "", "eol": "lf" })) });
        assert_eq!(files.tabs[0].not_text.as_deref(), Some("This file is over 20 MB, too large to show as text here."));
    }

    /// Two panes showing sound files read only the focused pane's, once: the other says one plays in another pane
    /// (2026-12-10: each pane stopped the other's sound every frame and read its own file again, every frame).
    #[test]
    fn two_panes_of_sound_read_the_focused_ones_file_once() {
        let (mut files, _dir) = bare();
        for path in ["a.wav", "b.wav"] {
            files.open_tab_for_test(path, "");
            let tab = files.tabs.last_mut().unwrap();
            tab.editor = None;
            tab.not_text = Some(String::from("A sound or video file."));
        }
        let pane = |p: &str| panes::Node::Pane { tabs: vec![p.to_string()], active: Some(p.to_string()) };
        files.panes = panes::Node::Split { across: true, ratio: 0.5, a: Box::new(pane("a.wav")), b: Box::new(pane("b.wav")) };
        files.focus = vec![0];
        files.active = Some(0);
        let files = std::rc::Rc::new(std::cell::RefCell::new(files));
        let drawn = files.clone();
        let mut harness = Harness::new(move |ui| drawn.borrow_mut().panes_ui(ui));
        harness.set_size(vec2(1100.0, 600.0));
        harness.steps(6);
        assert_eq!(files.borrow().media.reads.load(std::sync::atomic::Ordering::SeqCst), 1, "read once");
        assert!(files.borrow().media.shows("a.wav"));
        assert!(harness.query(Role::Label, "A sound or video plays in another pane. Choose this pane to play this one here.").is_some(), "{}", harness.tree().dump());
        crate::ui::settle(&mut harness);
    }

    /// A remote browser's screen offers no Reveal in File Manager (nor Open in VS Code): there's no file manager of
    /// its own here to show.
    #[test]
    fn a_remote_screens_tree_menu_has_no_reveal() {
        // (Each on a thread of its own: a remote screen is told by its thread)
        let items = |remote: bool| {
            std::thread::spawn(move || {
                if remote {
                    crate::remote_screens::testing_mark_remote();
                }
                let (files, _dir) = bare();
                let files = std::cell::RefCell::new(files);
                let mut harness = Harness::new(|ui| files.borrow_mut().tree_menu(ui, "README.md", false));
                harness.step();
                harness.all(Role::MenuItem).iter().map(|n| n.label.clone()).collect::<Vec<_>>()
            })
            .join()
            .unwrap()
        };
        let here = items(false);
        assert!(here.iter().any(|l| l == "Reveal in File Manager") && here.iter().any(|l| l == "Open in VS Code"), "{here:?}");
        let remote = items(true);
        assert!(remote.iter().any(|l| l == "Copy Path"), "{remote:?}");
        assert!(!remote.iter().any(|l| l == "Reveal in File Manager" || l == "Open in VS Code"), "{remote:?}");
        // Nor Copy File: the clipboard it would go to isn't theirs
        assert!(here.iter().any(|l| l == "Copy File") && !remote.iter().any(|l| l == "Copy File"), "{here:?} {remote:?}");
    }

    /// Copy File puts the file itself on the clipboard, from the menu (2026-12-22, Erik: to share files in a chat).
    #[tokio::test(flavor = "multi_thread")]
    async fn copy_file_puts_the_file_itself_on_the_clipboard() {
        let (app, dir) = project().await;
        let played = taskproxy::os::play(&app);
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        harness.step();
        harness.right_click(Role::TreeItem, "README.md");
        harness.click(Role::MenuItem, "Copy File");
        until(&files, &mut harness, |files| files.note.is_some()).await;
        let Some(taskproxy::os::Clip::Files(copied)) = played.clipboard() else { panic!("{:?}", played.clipboard()) };
        assert_eq!(copied, vec![dir.path().join("repo/README.md")]);
        crate::ui::settled(&mut harness).await;
    }

    /// A file of the tree, or the picture in Preview, dragged past the window's edge goes on as the file itself for
    /// another app to take; within the window, a row still moves to the folder it's dropped on.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_dragged_past_the_windows_edge_goes_out_as_itself() {
        let (app, dir) = project().await;
        let logo = r##"<svg viewBox="0 0 10 10"><rect width="10" height="10" fill="red"/></svg>"##;
        std::fs::write(dir.path().join("repo/logo.svg"), logo).unwrap();
        let (files, mut harness) = screen(&app);
        until(&files, &mut harness, |files| files.folders.contains_key("")).await;
        files.borrow_mut().open("logo.svg");
        until(&files, &mut harness, |files| files.tabs.first().is_some_and(|tab| tab.editor.is_some())).await;
        harness.step();
        harness.click(Role::RadioButton, "Preview");
        until(&files, &mut harness, |files| files.tabs[0].drawing.as_ref().is_some_and(|d| d.texture().is_some())).await;
        harness.step();
        let drag_out = |harness: &mut Harness<'static>, from: fabric_ui::Vec2| {
            let mut gone = Vec::new();
            let outside = vec2(550.0, 900.0);
            for (at, pressed) in [(from, true), (from + vec2(0.0, 30.0), false), (outside, false), (outside, false)] {
                harness.run(fabric_ui::UiInput { pointer: Some(at), primary: fabric_ui::ButtonState { down: true, pressed, released: false }, ..Default::default() });
                gone.extend(harness.output().files_dragged_out.clone());
            }
            harness.release_at(outside);
            gone
        };
        let row = harness.get(Role::TreeItem, "README.md").rect.center();
        assert_eq!(drag_out(&mut harness, row), vec![dir.path().join("repo/README.md")]);
        let picture = harness.get(Role::Image, "logo.svg").rect.center();
        assert_eq!(drag_out(&mut harness, picture), vec![dir.path().join("repo/logo.svg")]);
        assert!(files.borrow().note.is_none(), "nothing moved: {:?}", files.borrow().note);
        crate::ui::settled(&mut harness).await;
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
