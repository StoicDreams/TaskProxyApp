//! The File Explorer (Files, `native/src/files.rs`): lists, reads, saves, creates, renames, moves, and deletes the open
//! project's files. Every path comes from the window relative to the project's root, goes through
//! `safe_relative_path`, and is checked with `ensure_inside_root`, so a symbolic link never reaches outside the
//! project. Nothing here writes inside `.git`.
use crate::prelude::*;
use ignore::WalkBuilder;
use std::collections::HashSet;
use std::time::UNIX_EPOCH;

const CONTEXT: &str = "Files";

/// One entry of a folder, as the tree shows it.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Entry {
    pub name: String,
    /// The path from the project's root, with `/` between folders.
    pub path: String,
    pub dir: bool,
    pub size: u64,
    /// Milliseconds since 1970.
    pub modified: u64,
    /// Left out by a `.gitignore`, which the tree shows dimmed.
    pub ignored: bool,
    /// A symbolic link. One that leads outside the project can't be opened.
    pub link: bool,
}

/// A file read for the editor.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FileContent {
    /// The text, when the file is UTF-8 and no larger than `TEXT_MAX_BYTES`.
    pub text: Option<String>,
    /// Not UTF-8 text, such as an image, which the window previews from the file server instead.
    pub binary: bool,
    /// Larger than `TEXT_MAX_BYTES`, so neither read nor hashed.
    pub large: bool,
    pub size: u64,
    /// SHA-256 of the file's bytes, which saving checks to find a file changed on disk since it was read.
    pub hash: String,
    /// "crlf" when the text's first line ends with `\r\n`, otherwise "lf".
    pub eol: String,
}

fn relative(path: &str) -> Result<PathBuf, String> {
    safe_relative_path(path).map_err(|err| format!("{}: {}", CONTEXT, err))
}

fn writable(path: &str) -> Result<PathBuf, String> {
    let relative = relative(path)?;
    if targets_git_dir(&relative) {
        return Err(format!(
            "{}: Task Proxy doesn't change files inside .git.",
            CONTEXT
        ));
    }
    Ok(relative)
}

/// Refuses `check` when it is, or would be, inside `.git` once links are followed: a link to `.git`, or into it,
/// looks like any other folder. `check` is what the change writes through: the entry itself for a write or a new
/// entry, or the folder holding it for an entry moved or trashed as itself, which leaves a link's target alone.
pub(crate) fn not_in_git(root: &Path, check: &Path) -> Result<(), String> {
    let outside = || {
        format!(
            "{}: Path is outside of the project: {}",
            CONTEXT,
            check.display()
        )
    };
    let root = fs::canonicalize(root).map_err(|err| format!("{}: {}", CONTEXT, err))?;
    let mut existing = check;
    while fs::symlink_metadata(existing).is_err() {
        existing = existing.parent().ok_or_else(outside)?;
    }
    let resolved = fs::canonicalize(existing).map_err(|_| outside())?;
    let inside = resolved.strip_prefix(&root).map_err(|_| outside())?;
    if targets_git_dir(inside) {
        return Err(format!(
            "{}: Task Proxy doesn't change files inside .git.",
            CONTEXT
        ));
    }
    Ok(())
}

/// Saves are checked and written one at a time, so two saves of a file can't both find it unchanged and then both
/// write, the second replacing the first without a word.
static SAVING: Mutex<()> = Mutex::new(());

/// Renames `source` to `target` only if nothing is at `target`, in one step, so a file made there after it was
/// checked is never replaced, as a plain rename would on Linux and macOS.
fn rename_no_replace(source: &Path, target: &Path) -> io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let from = CString::new(source.as_os_str().as_bytes())?;
        let to = CString::new(target.as_os_str().as_bytes())?;
        // SAFETY: both are valid C strings that live through the call.
        let result = unsafe {
            libc::renameat2(
                libc::AT_FDCWD,
                from.as_ptr(),
                libc::AT_FDCWD,
                to.as_ptr(),
                libc::RENAME_NOREPLACE,
            )
        };
        if result == 0 {
            return Ok(());
        }
        let err = io::Error::last_os_error();
        // Some file systems can't refuse a rename in one step. A file can still move without replacing anything,
        // as a new link that fails when the name is taken.
        if matches!(err.raw_os_error(), Some(libc::EINVAL) | Some(libc::ENOSYS)) && !source.is_dir()
        {
            fs::hard_link(source, target)?;
            return fs::remove_file(source);
        }
        Err(err)
    }
    #[cfg(target_os = "macos")]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let from = CString::new(source.as_os_str().as_bytes())?;
        let to = CString::new(target.as_os_str().as_bytes())?;
        // SAFETY: both are valid C strings that live through the call.
        let result = unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) };
        if result == 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide = |path: &Path| {
            path.as_os_str()
                .encode_wide()
                .chain(Some(0))
                .collect::<Vec<u16>>()
        };
        let (from, to) = (wide(source), wide(target));
        // Without MOVEFILE_REPLACE_EXISTING, Windows refuses when the name is taken.
        // SAFETY: both are valid, nul-terminated wide strings that live through the call.
        let moved = unsafe {
            windows_sys::Win32::Storage::FileSystem::MoveFileExW(from.as_ptr(), to.as_ptr(), 0)
        };
        if moved != 0 {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        if fs::symlink_metadata(target).is_ok() {
            return Err(io::Error::from(io::ErrorKind::AlreadyExists));
        }
        fs::rename(source, target)
    }
}

/// Renames `source` to `target` in two steps, by way of a name of its own beside it, for a change of case only,
/// where the file system takes both names for the same file. Put back if the second step fails.
fn rename_by_way_of(source: &Path, target: &Path) -> io::Result<()> {
    let name = source
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let between = source.with_file_name(format!(".{}.{}.renaming", name, Uuid::now_v7().simple()));
    rename_no_replace(source, &between)?;
    rename_no_replace(&between, target).inspect_err(|_| {
        let _ = rename_no_replace(&between, source);
    })
}

/// A path from the root, as the window names it.
fn slashed(path: &Path) -> String {
    path.components()
        .map(|part| part.as_os_str().to_string_lossy())
        .collect::<Vec<_>>()
        .join("/")
}

fn modified_ms(metadata: &fs::Metadata) -> u64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|time| time.as_millis() as u64)
        .unwrap_or(0)
}

/// The entries of the folders a walk from the root shows below `dir`, which are the ones no `.gitignore` leaves
/// out. The walk only goes down the folders leading to `dir`, so it reads the same `.gitignore` files that
/// `walk_project_files` would, and nothing else.
pub(super) fn visible_children(root: &Path, dir: &Path) -> HashSet<PathBuf> {
    let depth = dir.components().count();
    let target = dir.to_path_buf();
    let base = root.to_path_buf();
    let walker = WalkBuilder::new(root)
        .hidden(false)
        .follow_links(false)
        .git_global(false)
        .require_git(false)
        .parents(false)
        .max_depth(Some(depth + 1))
        .filter_entry(move |entry| {
            let Ok(path) = entry.path().strip_prefix(&base) else {
                return false;
            };
            // Folders on the way to `dir`, `dir` itself, and its entries.
            target.starts_with(path) || path.parent() == Some(target.as_path())
        })
        .build();
    walker
        .flatten()
        .filter(|entry| entry.depth() == depth + 1)
        .filter_map(|entry| entry.path().strip_prefix(root).ok().map(Path::to_path_buf))
        .collect()
}

const FOLDER_NOT_FOUND: &str = "Folder not found";

/// Whether listing a folder failed because it isn't there (any more), as a folder deleted outside Task Proxy isn't.
pub fn is_folder_not_found(err: &str) -> bool {
    err.starts_with(&format!("{CONTEXT}: {FOLDER_NOT_FOUND}: "))
}

/// The entries of a folder (`""` for the root), folders first, then by name. `.git` is left out.
pub(crate) fn list_dir(root: &Path, dir: &str) -> Result<Vec<Entry>, String> {
    let relative_dir = if dir.trim_matches(['/', '\\', '.']).is_empty() {
        PathBuf::new()
    } else {
        relative(dir)?
    };
    let folder = root.join(&relative_dir);
    ensure_inside_root(root, &folder).map_err(|err| format!("{}: {}", CONTEXT, err))?;
    if !folder.is_dir() {
        // (The name quoted: one of spaces alone read as no name at all)
        return Err(format!("{CONTEXT}: {FOLDER_NOT_FOUND}: {dir:?}"));
    }
    let visible = visible_children(root, &relative_dir);
    let mut entries = Vec::new();
    for item in fs::read_dir(&folder).map_err(|err| format!("{}: {}", CONTEXT, err))? {
        let Ok(item) = item else { continue };
        let name = item.file_name().to_string_lossy().into_owned();
        let path = relative_dir.join(&name);
        if targets_git_dir(Path::new(&name)) {
            continue;
        }
        let Ok(own) = fs::symlink_metadata(item.path()) else {
            continue;
        };
        let link = own.file_type().is_symlink();
        // A link is opened as what it leads to, but only when that is inside the project.
        let metadata = if link {
            match ensure_inside_root(root, &item.path())
                .and_then(|_| fs::metadata(item.path()).map_err(|err| err.to_string()))
            {
                Ok(target) => target,
                Err(_) => own,
            }
        } else {
            own
        };
        let dir = metadata.is_dir() && !metadata.file_type().is_symlink();
        entries.push(Entry {
            name,
            path: slashed(&path),
            dir,
            size: if dir { 0 } else { metadata.len() },
            modified: modified_ms(&metadata),
            ignored: !visible.contains(&path),
            link,
        });
    }
    entries.sort_by(|a, b| {
        b.dir
            .cmp(&a.dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

pub(crate) fn hash_of(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// An existing file inside the project.
fn existing_file(root: &Path, path: &str) -> Result<PathBuf, String> {
    project_file_path(root, path).map_err(|err| format!("{}: {}", CONTEXT, err))
}

pub(crate) fn read_file(root: &Path, path: &str) -> Result<FileContent, String> {
    let file = existing_file(root, path)?;
    let size = fs::metadata(&file)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    if size > TEXT_MAX_BYTES {
        return Ok(FileContent {
            text: None,
            binary: false,
            large: true,
            size,
            hash: String::new(),
            eol: "lf".into(),
        });
    }
    let bytes = fs::read(&file).map_err(|err| format!("{}: {}", CONTEXT, err))?;
    let hash = hash_of(&bytes);
    match String::from_utf8(bytes) {
        Ok(text) => {
            let eol = match text.find('\n') {
                Some(at) if at > 0 && text.as_bytes()[at - 1] == b'\r' => "crlf",
                _ => "lf",
            };
            Ok(FileContent {
                text: Some(text),
                binary: false,
                large: false,
                size,
                hash,
                eol: eol.into(),
            })
        }
        Err(_) => Ok(FileContent {
            text: None,
            binary: true,
            large: false,
            size,
            hash,
            eol: "lf".into(),
        }),
    }
}

/// A file of the project's size and last change, checked as `read_bytes` is: whether it changed since it was read.
pub(crate) fn stamp(root: &Path, path: &str) -> Result<(u64, Option<std::time::SystemTime>), String> {
    let file = existing_file(root, path)?;
    let metadata = fs::metadata(&file).map_err(|err| format!("{}: {}", CONTEXT, err))?;
    Ok((metadata.len(), metadata.modified().ok()))
}

/// A file of the project whole, as bytes, when it is no larger than `most`: for a native screen's preview of an
/// image, which needs no text.
pub(crate) fn read_bytes(root: &Path, path: &str, most: u64) -> Result<Vec<u8>, String> {
    let file = existing_file(root, path)?;
    let size = fs::metadata(&file)
        .map(|metadata| metadata.len())
        .map_err(|err| format!("{}: {}", CONTEXT, err))?;
    if size > most {
        return Err(format!("{CONTEXT}: {path} is too large to preview."));
    }
    fs::read(&file).map_err(|err| format!("{}: {}", CONTEXT, err))
}

/// A file of the project, open to read, whatever its size: for a video, whose frames are read as it plays.
pub(crate) fn open_to_read(root: &Path, path: &str) -> Result<fs::File, String> {
    let file = existing_file(root, path)?;
    fs::File::open(&file).map_err(|err| format!("{}: {}", CONTEXT, err))
}

/// Writes exactly `contents`. Refuses when the file's bytes no longer hash to `base_hash`, which means it changed
/// on disk since the window read it, unless `force` is set. Returns the new hash.
pub(crate) fn save_file(
    root: &Path,
    path: &str,
    contents: &str,
    base_hash: &str,
    force: bool,
) -> Result<String, String> {
    writable(path)?;
    let file = existing_file(root, path)?;
    // A link to a file in .git, such as its config, writes there.
    not_in_git(root, &file)?;
    let _saving = SAVING
        .lock()
        .map_err(|err| format!("{}: {}", CONTEXT, err))?;
    if !force {
        let current = fs::read(&file).map_err(|err| format!("{}: {}", CONTEXT, err))?;
        if hash_of(&current) != base_hash {
            return Err(format!("{}: Changed on disk since it was opened.", CONTEXT));
        }
    }
    // A link is kept, and the file it leads to written, which is inside the project, as checked. The new file gets
    // the old one's permissions, so a script stays executable.
    let error = |err: io::Error| format!("{}: {}", CONTEXT, err);
    let target = fs::canonicalize(&file).map_err(error)?;
    let permissions = fs::metadata(&target).map_err(error)?.permissions();
    write_atomic(&target, contents.as_bytes()).map_err(error)?;
    fs::set_permissions(&target, permissions).map_err(error)?;
    Ok(hash_of(contents.as_bytes()))
}

/// Makes an empty file, or a folder, along with any folders it needs. Refuses one that is already there.
pub(crate) fn create(root: &Path, path: &str, dir: bool) -> Result<(), String> {
    let target = root.join(writable(path)?);
    ensure_inside_root(root, &target).map_err(|err| format!("{}: {}", CONTEXT, err))?;
    not_in_git(root, &target)?;
    if fs::symlink_metadata(&target).is_ok() {
        return Err(format!("{}: {} already exists.", CONTEXT, path));
    }
    let error = |err: io::Error| format!("{}: {}", CONTEXT, err);
    if dir {
        return fs::create_dir_all(&target).map_err(error);
    }
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(error)?;
    }
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
        .map(|_| ())
        .map_err(error)
}

/// What converting a PowerShell script to Proxy Terminal did: the `.proxsh` file written, the one already there (not
/// written, until asked to overwrite), or each problem that stopped it, with its line (nothing written).
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum ToProxy {
    Written(String),
    Exists(String),
    Refused(Vec<String>),
}

/// The `.proxsh` file beside a `.ps1` file (`scripts/build.ps1` is `scripts/build.proxsh`), or None for another file.
pub(crate) fn proxy_path(path: &str) -> Option<String> {
    let cut = path.len().checked_sub(4)?;
    (path.is_char_boundary(cut) && path[cut..].eq_ignore_ascii_case(".ps1") && cut > 0 && !path[..cut].ends_with(['/', '\\']))
        .then(|| format!("{}.proxsh", &path[..cut]))
}

/// Translates the project's PowerShell script `path` to Proxy Terminal's language and writes it beside it as
/// `name.proxsh`: never over one already there unless `overwrite`, and nothing when it can't be translated.
pub(crate) fn to_proxy(root: &Path, path: &str, overwrite: bool) -> Result<ToProxy, String> {
    let target = proxy_path(path).ok_or_else(|| format!("{CONTEXT}: {path} isn't a PowerShell script (.ps1)."))?;
    let file = existing_file(root, path)?;
    let text = fs::read_to_string(&file).map_err(|err| format!("{CONTEXT}: {err}"))?;
    let translated = match crate::services::script_shell::to_proxy(&text) {
        Ok(translated) => translated,
        Err(problems) => return Ok(ToProxy::Refused(problems)),
    };
    let written = root.join(writable(&target)?);
    ensure_inside_root(root, &written).map_err(|err| format!("{CONTEXT}: {err}"))?;
    not_in_git(root, &written)?;
    let _saving = SAVING.lock().map_err(|err| format!("{CONTEXT}: {err}"))?;
    if fs::symlink_metadata(&written).is_ok() && !overwrite {
        return Ok(ToProxy::Exists(target));
    }
    write_atomic(&written, translated.as_bytes()).map_err(|err| format!("{CONTEXT}: {err}"))?;
    Ok(ToProxy::Written(target))
}

/// Renames or moves a file or folder within the project. Refuses a target that is already there, and a folder
/// into itself.
pub(crate) fn rename(root: &Path, from: &str, to: &str) -> Result<(), String> {
    let (from_relative, to_relative) = (writable(from)?, writable(to)?);
    if to_relative.starts_with(&from_relative) {
        return Err(format!("{}: A folder can't move into itself.", CONTEXT));
    }
    let (source, target) = (root.join(&from_relative), root.join(&to_relative));
    // The link itself moves, so only the folders it sits in are checked.
    let source_parent = source.parent().unwrap_or(root);
    ensure_inside_root(root, source_parent).map_err(|err| format!("{}: {}", CONTEXT, err))?;
    ensure_inside_root(root, &target).map_err(|err| format!("{}: {}", CONTEXT, err))?;
    not_in_git(root, source_parent)?;
    not_in_git(root, target.parent().unwrap_or(root))?;
    if fs::symlink_metadata(&source).is_err() {
        return Err(format!("{}: {} doesn't exist.", CONTEXT, from));
    }
    let taken = || format!("{}: {} already exists.", CONTEXT, to);
    if fs::symlink_metadata(&target).is_ok() {
        // On Windows and macOS, names that differ only in case are the same file, so a rename to change the case
        // finds itself there.
        let same_name = from_relative.to_string_lossy().to_lowercase()
            == to_relative.to_string_lossy().to_lowercase();
        let same_file = fs::canonicalize(&source)
            .ok()
            .is_some_and(|path| fs::canonicalize(&target).ok() == Some(path));
        if same_name && same_file {
            return rename_by_way_of(&source, &target)
                .map_err(|err| format!("{}: {}", CONTEXT, err));
        }
        return Err(taken());
    }
    let error = |err: io::Error| format!("{}: {}", CONTEXT, err);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(error)?;
    }
    rename_no_replace(&source, &target).map_err(|err| match err.kind() {
        io::ErrorKind::AlreadyExists => taken(),
        _ => error(err),
    })
}

/// Moves a file or folder to the system's trash through `to_trash`, so a test can stand in for the trash.
pub(crate) fn delete(
    root: &Path,
    path: &str,
    to_trash: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    let target = root.join(writable(path)?);
    // Deleting a symbolic link removes the link, not what it leads to, so only its folder is checked.
    ensure_inside_root(root, target.parent().unwrap_or(root))
        .map_err(|err| format!("{}: {}", CONTEXT, err))?;
    not_in_git(root, target.parent().unwrap_or(root))?;
    if fs::symlink_metadata(&target).is_err() {
        return Err(format!("{}: {} doesn't exist.", CONTEXT, path));
    }
    to_trash(&target).map_err(|err| format!("{}: {}", CONTEXT, err))
}

/// One place in a file that matches a search, with the text around it on its line.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchMatch {
    pub path: String,
    /// From 0.
    pub line: usize,
    /// Where the match starts and ends on its line, in UTF-16 units, as the editor counts.
    pub ch: usize,
    pub end_ch: usize,
    /// Up to `SEARCH_BEFORE` characters before the match, the match, and up to `SEARCH_AFTER` after it.
    pub before: String,
    pub text: String,
    pub after: String,
}

/// What a search found: at most `SEARCH_MOST` matches, sorted by file and place.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SearchResults {
    pub matches: Vec<SearchMatch>,
    /// More matched than were returned.
    pub truncated: bool,
}

const SEARCH_MOST: usize = 2000;
const SEARCH_BEFORE: usize = 40;
const SEARCH_AFTER: usize = 120;
/// Files larger than this are left out of searches, as generated or data files rather than ones to read.
const SEARCH_FILE_MAX: u64 = 5 * 1024 * 1024;

/// The last `most` characters of `text`.
fn tail_chars(text: &str, most: usize) -> String {
    let count = text.chars().count();
    text.chars().skip(count.saturating_sub(most)).collect()
}

/// Searches every text file of the project for `query`, as written or as a regular expression with `regex`, leaving
/// out what a `.gitignore` leaves out, `.git`, files that aren't UTF-8, and files over `SEARCH_FILE_MAX`.
pub(crate) fn search(
    root: &Path,
    query: &str,
    case_sensitive: bool,
    regex: bool,
    whole_word: bool,
) -> Result<SearchResults, String> {
    if query.is_empty() {
        return Ok(SearchResults {
            matches: Vec::new(),
            truncated: false,
        });
    }
    let pattern = if regex {
        query.to_string()
    } else {
        ::regex::escape(query)
    };
    let pattern = if whole_word {
        format!(r"\b(?:{})\b", pattern)
    } else {
        pattern
    };
    let finder = ::regex::RegexBuilder::new(&pattern)
        .case_insensitive(!case_sensitive)
        .size_limit(1 << 22)
        .build()
        .map_err(|err| {
            format!(
                "{}: That isn't a regular expression that can be searched with: {}",
                CONTEXT, err
            )
        })?;
    let mut matches = Vec::new();
    let mut truncated = false;
    walk_project_files(root, &[".git"], |file| {
        if truncated {
            return;
        }
        if fs::metadata(file)
            .map(|meta| meta.len() > SEARCH_FILE_MAX)
            .unwrap_or(true)
        {
            return;
        }
        let Ok(bytes) = fs::read(file) else { return };
        let Ok(text) = String::from_utf8(bytes) else {
            return;
        };
        let Ok(path) = file.strip_prefix(root) else {
            return;
        };
        let path = path.to_string_lossy().replace('\\', "/");
        for (line, content) in text.lines().enumerate() {
            for found in finder.find_iter(content) {
                if found.start() == found.end() {
                    continue;
                }
                if matches.len() >= SEARCH_MOST {
                    truncated = true;
                    return;
                }
                let ch = content[..found.start()].encode_utf16().count();
                matches.push(SearchMatch {
                    path: path.clone(),
                    line,
                    ch,
                    end_ch: ch + found.as_str().encode_utf16().count(),
                    before: tail_chars(&content[..found.start()], SEARCH_BEFORE),
                    text: found.as_str().chars().take(SEARCH_AFTER).collect(),
                    after: content[found.end()..].chars().take(SEARCH_AFTER).collect(),
                });
            }
        }
    });
    // The walk's order is the file system's: sorted by path and place, as the results are listed.
    matches.sort_by(|a, b| {
        a.path
            .to_lowercase()
            .cmp(&b.path.to_lowercase())
            .then(a.line.cmp(&b.line))
            .then(a.ch.cmp(&b.ch))
    });
    Ok(SearchResults { matches, truncated })
}

fn root_of(state: &&CurrentProject) -> Result<PathBuf, String> {
    current_project_path(state, CONTEXT)
}

/// The open project's root for a change a screen made in `project` (its id or root, either slash): refused when
/// another project is open by then, so a save, new file, rename or delete asked in one project never lands in another
/// with a file of the same name (2026-12-10: each went to whichever project was open when it ran). None: the open one.
fn root_for(state: &&CurrentProject, project: Option<&str>) -> Result<PathBuf, String> {
    if let Some(project) = project {
        let open = state.lock().map_err(|err| format!("{}: State failure: {}", CONTEXT, err))?;
        let same = |a: &str, b: &str| a.replace('\\', "/").trim_end_matches('/') == b.replace('\\', "/").trim_end_matches('/');
        if open.id.is_empty() || !(open.id == project || same(&open.path, project)) {
            return Err(String::from(crate::shell_view::ANOTHER_PROJECT));
        }
    }
    root_of(state)
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    task::spawn_blocking(work)
        .await
        .map_err(|err| err.to_string())?
}

pub(crate) async fn explorer_list(
    state: &CurrentProject,
    dir: String,
) -> Result<Vec<Entry>, String> {
    let root = root_of(&state)?;
    blocking(move || list_dir(&root, &dir)).await
}

pub(crate) async fn explorer_read(
    state: &CurrentProject,
    path: String,
) -> Result<FileContent, String> {
    let root = root_of(&state)?;
    blocking(move || read_file(&root, &path)).await
}

pub(crate) async fn explorer_save(
    state: &CurrentProject,
    path: String,
    contents: String,
    base_hash: String,
    force: Option<bool>,
    project: Option<String>,
) -> Result<String, String> {
    let root = root_for(&state, project.as_deref())?;
    blocking(move || save_file(&root, &path, &contents, &base_hash, force.unwrap_or(false))).await
}

pub(crate) async fn explorer_create(
    state: &CurrentProject,
    path: String,
    dir: bool,
    project: Option<String>,
) -> Result<(), String> {
    let root = root_for(&state, project.as_deref())?;
    blocking(move || create(&root, &path, dir)).await
}

pub(crate) async fn explorer_to_proxy(
    state: &CurrentProject,
    path: String,
    overwrite: bool,
    project: Option<String>,
) -> Result<ToProxy, String> {
    let root = root_for(&state, project.as_deref())?;
    blocking(move || to_proxy(&root, &path, overwrite)).await
}

pub(crate) async fn explorer_rename(
    state: &CurrentProject,
    from: String,
    to: String,
    project: Option<String>,
) -> Result<(), String> {
    let root = root_for(&state, project.as_deref())?;
    blocking(move || rename(&root, &from, &to)).await
}

pub(crate) async fn explorer_delete(app: &AppCtx, path: String, project: Option<String>) -> Result<(), String> {
    let root = root_for(&app.state::<CurrentProject>(), project.as_deref())?;
    // The system's trash. Where there is none, deleting fails rather than removing the file for good.
    let os = crate::os::of(app);
    blocking(move || delete(&root, &path, |target| os.trash(target))).await
}

/// Searches the project's files (`search`).
pub(crate) async fn explorer_search(
    state: &CurrentProject,
    query: String,
    case_sensitive: Option<bool>,
    regex: Option<bool>,
    whole_word: Option<bool>,
) -> Result<SearchResults, String> {
    let root = root_of(&state)?;
    blocking(move || {
        search(
            &root,
            &query,
            case_sensitive.unwrap_or(false),
            regex.unwrap_or(false),
            whole_word.unwrap_or(false),
        )
    })
    .await
}

/// The file or folder at `path` in `root` (`root` itself for none), never through a link out of it.
pub(crate) fn entry_at(root: &Path, path: &str) -> Result<PathBuf, String> {
    let target = if path.trim_matches(['/', '\\', '.']).is_empty() { root.to_path_buf() } else { root.join(relative(path)?) };
    ensure_inside_root(root, &target).map_err(|err| format!("{}: {}", CONTEXT, err))?;
    Ok(target)
}

/// Puts the file or folder itself on the clipboard, to paste into a chat, an email or a folder.
pub(crate) async fn explorer_copy(app: &AppCtx, state: &CurrentProject, path: String) -> Result<(), String> {
    let target = entry_at(&root_of(&state)?, &path)?;
    if !target.exists() {
        return Err(format!("{CONTEXT}: {path} isn't there any more."));
    }
    let os = crate::os::of(app);
    crate::app::spawn_blocking(move || crate::services::clipboard::copy_files(os.as_ref(), vec![target])).await.map_err(|err| err.to_string())?
}

/// Shows the file or folder in the system's file manager.
pub(crate) async fn explorer_reveal(
    app: AppCtx,
    state: &CurrentProject,
    path: String,
) -> Result<(), String> {
    let target = entry_at(&root_of(&state)?, &path)?;
    app.host()
        .reveal(&target)
        .map_err(|err| format!("{}: {}", CONTEXT, err))
}

#[cfg(test)]
mod tests {
    /// The file itself goes on the clipboard, never one outside the project or gone.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_is_copied_as_itself_only_from_inside_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.png"), [1]).unwrap();
        fs::write(dir.path().join("outside.png"), [4]).unwrap();
        assert_eq!(entry_at(&root, "a.png"), Ok(root.join("a.png")));
        assert_eq!(entry_at(&root, ""), Ok(root.clone()));
        assert!(entry_at(&root, "../outside.png").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("outside.png"), root.join("link.png")).unwrap();
            assert!(entry_at(&root, "link.png").is_err());
        }
    }

    #[test]
    fn a_files_bytes_are_read_only_inside_the_project_and_up_to_the_size_asked() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("a.png"), [1, 2, 3]).unwrap();
        fs::write(dir.path().join("outside.png"), [4]).unwrap();
        assert_eq!(read_bytes(&root, "a.png", 3), Ok(vec![1, 2, 3]));
        assert!(
            read_bytes(&root, "a.png", 2)
                .unwrap_err()
                .contains("too large")
        );
        assert!(read_bytes(&root, "../outside.png", 10).is_err());
        assert!(read_bytes(&root, "missing.png", 10).is_err());
    }

    #[test]
    fn search_finds_each_match_with_its_place_and_the_text_around_it() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("src")).unwrap();
        fs::create_dir_all(root.join("target")).unwrap();
        fs::create_dir_all(root.join(".git")).unwrap();
        fs::write(root.join(".gitignore"), "target/\n").unwrap();
        fs::write(
            root.join("src/main.rs"),
            "fn main() {\n    let é = Todo; // todo\n}\n",
        )
        .unwrap();
        fs::write(root.join("README.md"), "A todo list\r\n").unwrap();
        fs::write(root.join("target/out.txt"), "todo").unwrap();
        fs::write(root.join(".git/HEAD"), "todo").unwrap();
        fs::write(root.join("logo.bin"), [0xff, 0xfe, b't', b'o', b'd', b'o']).unwrap();
        let found = search(root, "todo", false, false, false).unwrap();
        let places: Vec<_> = found
            .matches
            .iter()
            .map(|m| (m.path.as_str(), m.line, m.ch, m.end_ch))
            .collect();
        // Ignored, .git and binary files are left out, and é is one UTF-16 unit, as the editor counts.
        assert_eq!(
            places,
            vec![
                ("README.md", 0, 2, 6),
                ("src/main.rs", 1, 12, 16),
                ("src/main.rs", 1, 21, 25)
            ]
        );
        assert_eq!(found.matches[1].before, "    let é = ");
        assert_eq!(found.matches[1].text, "Todo");
        assert_eq!(found.matches[1].after, "; // todo");
        assert_eq!(
            found.matches[0].after, " list",
            "the line's \\r is not part of it"
        );
        assert!(!found.truncated);
    }

    #[test]
    fn search_can_match_case_whole_words_and_regular_expressions() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "Todo todos todo\n").unwrap();
        let count = |query: &str, case: bool, regex: bool, word: bool| {
            search(dir.path(), query, case, regex, word)
                .unwrap()
                .matches
                .len()
        };
        assert_eq!(count("todo", false, false, false), 3);
        assert_eq!(count("todo", true, false, false), 2);
        assert_eq!(count("todo", false, false, true), 2);
        assert_eq!(
            count("to.o", false, false, false),
            0,
            "a plain search takes . as itself"
        );
        assert_eq!(count("to.o", false, true, false), 3);
        assert!(
            search(dir.path(), "(", false, true, false)
                .unwrap_err()
                .contains("isn't a regular expression")
        );
        assert!(
            search(dir.path(), "", false, false, false)
                .unwrap()
                .matches
                .is_empty()
        );
    }

    #[test]
    fn search_stops_at_its_limit_and_says_so() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("many.txt"), "x\n".repeat(SEARCH_MOST + 5)).unwrap();
        let found = search(dir.path(), "x", false, false, false).unwrap();
        assert_eq!(found.matches.len(), SEARCH_MOST);
        assert!(found.truncated);
    }

    use super::*;
    use tempfile::TempDir;

    fn project(files: &[(&str, &str)]) -> TempDir {
        let dir = TempDir::new().unwrap();
        for (path, contents) in files {
            let file = dir.path().join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, contents).unwrap();
        }
        dir
    }

    fn names(entries: &[Entry]) -> Vec<(String, bool, bool)> {
        entries
            .iter()
            .map(|entry| (entry.name.clone(), entry.dir, entry.ignored))
            .collect()
    }

    #[test]
    fn folders_come_first_and_git_is_left_out() {
        let dir = project(&[
            ("b.txt", ""),
            ("A.md", ""),
            ("src/main.rs", ""),
            (".git/HEAD", ""),
            ("docs/x.md", ""),
        ]);
        let entries = list_dir(dir.path(), "").unwrap();
        assert_eq!(
            names(&entries),
            vec![
                ("docs".into(), true, false),
                ("src".into(), true, false),
                ("A.md".into(), false, false),
                ("b.txt".into(), false, false),
            ]
        );
        let src = list_dir(dir.path(), "src").unwrap();
        assert_eq!(src[0].path, "src/main.rs");
    }

    #[test]
    fn ignored_entries_are_marked_from_every_gitignore_on_the_way() {
        let dir = project(&[
            (".gitignore", "target/\n*.log\n"),
            ("target/debug/app", ""),
            ("app.log", ""),
            ("src/.gitignore", "generated.rs\n"),
            ("src/generated.rs", ""),
            ("src/main.rs", ""),
        ]);
        let root = list_dir(dir.path(), "").unwrap();
        assert_eq!(
            names(&root),
            vec![
                ("src".into(), true, false),
                ("target".into(), true, true),
                (".gitignore".into(), false, false),
                ("app.log".into(), false, true),
            ]
        );
        let src = list_dir(dir.path(), "src").unwrap();
        assert_eq!(
            names(&src),
            vec![
                (".gitignore".into(), false, false),
                ("generated.rs".into(), false, true),
                ("main.rs".into(), false, false)
            ]
        );
        // Inside an ignored folder, everything is ignored.
        let target = list_dir(dir.path(), "target").unwrap();
        assert_eq!(names(&target), vec![("debug".into(), true, true)]);
    }

    #[test]
    fn a_folder_not_there_is_named_in_quotes_and_said_to_be_gone() {
        let dir = project(&[("a.txt", "a")]);
        let err = list_dir(dir.path(), "  ").unwrap_err();
        assert_eq!(err, "Files: Folder not found: \"  \"");
        assert!(is_folder_not_found(&err));
        assert!(!is_folder_not_found("Files: Permission denied"));
    }

    #[test]
    fn paths_outside_the_project_are_refused() {
        let dir = project(&[("a.txt", "a")]);
        for bad in ["../a.txt", "/etc/passwd", "a/../../b"] {
            assert!(list_dir(dir.path(), bad).is_err(), "{bad}");
            assert!(read_file(dir.path(), bad).is_err(), "{bad}");
            assert!(create(dir.path(), bad, false).is_err(), "{bad}");
            assert!(rename(dir.path(), "a.txt", bad).is_err(), "{bad}");
            assert!(delete(dir.path(), bad, |_| Ok(())).is_err(), "{bad}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_out_of_the_project_is_listed_but_not_read() {
        let outside = project(&[("secret.txt", "secret")]);
        let dir = project(&[("a.txt", "a")]);
        std::os::unix::fs::symlink(
            outside.path().join("secret.txt"),
            dir.path().join("link.txt"),
        )
        .unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("out")).unwrap();
        let entries = list_dir(dir.path(), "").unwrap();
        let link = entries
            .iter()
            .find(|entry| entry.name == "link.txt")
            .unwrap();
        assert!(link.link);
        let out = entries.iter().find(|entry| entry.name == "out").unwrap();
        assert!(out.link && !out.dir);
        assert!(read_file(dir.path(), "link.txt").is_err());
        assert!(list_dir(dir.path(), "out").is_err());
    }

    #[test]
    fn git_is_never_written() {
        let dir = project(&[(".git/config", "x"), ("a.txt", "a")]);
        let hash = read_file(dir.path(), "a.txt").unwrap().hash;
        assert!(create(dir.path(), ".git/hooks/pre-commit", false).is_err());
        assert!(rename(dir.path(), "a.txt", ".git/a.txt").is_err());
        assert!(rename(dir.path(), ".git/config", "config").is_err());
        assert!(delete(dir.path(), ".git", |_| Ok(())).is_err());
        assert!(save_file(dir.path(), ".git/config", "y", &hash, true).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_git_can_move_or_go_but_never_changes_git() {
        let dir = project(&[(".git/config", "x"), ("a.txt", "a")]);
        std::os::unix::fs::symlink(dir.path().join(".git"), dir.path().join("meta")).unwrap();
        std::os::unix::fs::symlink(dir.path().join(".git/config"), dir.path().join("cfg")).unwrap();
        // (Not even read through the link: its hash can't be had)
        assert!(read_file(dir.path(), "cfg").unwrap_err().contains(".git"));
        let hash = String::new();
        for err in [
            save_file(dir.path(), "cfg", "y", &hash, true).unwrap_err(),
            create(dir.path(), "meta/hooks/pre-commit", false).unwrap_err(),
            rename(dir.path(), "a.txt", "meta/a.txt").unwrap_err(),
            rename(dir.path(), "meta/config", "config").unwrap_err(),
            delete(dir.path(), "meta/config", |_| Ok(())).unwrap_err(),
        ] {
            assert!(err.contains(".git"), "{err}");
        }
        assert_eq!(
            fs::read_to_string(dir.path().join(".git/config")).unwrap(),
            "x"
        );
        assert!(!dir.path().join(".git/hooks").exists());
        // The links themselves can still be renamed and trashed.
        rename(dir.path(), "meta", "meta2").unwrap();
        let mut trashed = Vec::new();
        delete(dir.path(), "cfg", |path| {
            trashed.push(path.to_path_buf());
            Ok(())
        })
        .unwrap();
        assert_eq!(trashed, vec![dir.path().join("cfg")]);
    }

    #[test]
    fn renaming_never_replaces_a_file_made_there_meanwhile() {
        let dir = project(&[("a.txt", "a"), ("b.txt", "b")]);
        // As if b.txt appeared after rename looked: the step itself refuses.
        let err =
            rename_no_replace(&dir.path().join("a.txt"), &dir.path().join("b.txt")).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(dir.path().join("b.txt")).unwrap(), "b");
        assert_eq!(fs::read_to_string(dir.path().join("a.txt")).unwrap(), "a");
        rename_no_replace(&dir.path().join("a.txt"), &dir.path().join("c.txt")).unwrap();
        assert!(dir.path().join("c.txt").is_file() && !dir.path().join("a.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn saving_keeps_links_and_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = project(&[("build.sh", "echo a"), ("shared/README.md", "old")]);
        fs::set_permissions(
            dir.path().join("build.sh"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        std::os::unix::fs::symlink(
            dir.path().join("shared/README.md"),
            dir.path().join("link.md"),
        )
        .unwrap();
        let hash = read_file(dir.path(), "build.sh").unwrap().hash;
        save_file(dir.path(), "build.sh", "echo b", &hash, false).unwrap();
        let mode = fs::metadata(dir.path().join("build.sh"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o755);
        let hash = read_file(dir.path(), "link.md").unwrap().hash;
        save_file(dir.path(), "link.md", "new", &hash, false).unwrap();
        assert!(
            fs::symlink_metadata(dir.path().join("link.md"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("shared/README.md")).unwrap(),
            "new"
        );
    }

    #[test]
    fn a_rename_by_way_of_another_name_lands_or_puts_it_back() {
        let dir = project(&[("readme.md", "a"), ("taken.md", "t")]);
        rename_by_way_of(&dir.path().join("readme.md"), &dir.path().join("README.md")).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("README.md")).unwrap(),
            "a"
        );
        // A second step that can't land puts the file back where it was.
        assert!(
            rename_by_way_of(&dir.path().join("README.md"), &dir.path().join("taken.md")).is_err()
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("README.md")).unwrap(),
            "a"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join("taken.md")).unwrap(),
            "t"
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn two_saves_from_the_same_version_never_both_win() {
        let dir = project(&[("a.txt", "start")]);
        let hash = read_file(dir.path(), "a.txt").unwrap().hash;
        let root = dir.path().to_path_buf();
        let saves: Vec<_> = (0..8)
            .map(|at| {
                let (root, hash) = (root.clone(), hash.clone());
                std::thread::spawn(move || {
                    save_file(&root, "a.txt", &format!("save {at}"), &hash, false)
                })
            })
            .collect();
        let results: Vec<_> = saves.into_iter().map(|save| save.join().unwrap()).collect();
        assert_eq!(
            results.iter().filter(|result| result.is_ok()).count(),
            1,
            "{results:?}"
        );
        assert!(
            results
                .iter()
                .filter_map(|result| result.as_ref().err())
                .all(|err| err.contains("Changed on disk"))
        );
    }

    #[test]
    fn reading_tells_text_from_binary_and_finds_line_endings() {
        let dir = project(&[("unix.txt", "a\nb\n"), ("win.txt", "a\r\nb\r\n")]);
        fs::write(dir.path().join("image.png"), [0x89, 0x50, 0xff, 0xfe, 0x00]).unwrap();
        let unix = read_file(dir.path(), "unix.txt").unwrap();
        assert_eq!(
            (unix.text.as_deref(), unix.eol.as_str(), unix.binary),
            (Some("a\nb\n"), "lf", false)
        );
        assert_eq!(read_file(dir.path(), "win.txt").unwrap().eol, "crlf");
        let image = read_file(dir.path(), "image.png").unwrap();
        assert!(image.binary && image.text.is_none());
        assert_eq!(image.size, 5);
    }

    #[test]
    fn saving_writes_exactly_what_was_sent_and_refuses_a_file_changed_on_disk() {
        let dir = project(&[("Dockerfile", "FROM a\n")]);
        let read = read_file(dir.path(), "Dockerfile").unwrap();
        let hash = save_file(dir.path(), "Dockerfile", "FROM b", &read.hash, false).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("Dockerfile")).unwrap(),
            "FROM b"
        );
        assert_eq!(hash, read_file(dir.path(), "Dockerfile").unwrap().hash);
        // Changed underneath since it was read.
        fs::write(dir.path().join("Dockerfile"), "FROM c").unwrap();
        let err = save_file(dir.path(), "Dockerfile", "FROM d", &hash, false).unwrap_err();
        assert!(err.contains("Changed on disk"), "{err}");
        assert_eq!(
            fs::read_to_string(dir.path().join("Dockerfile")).unwrap(),
            "FROM c"
        );
        save_file(dir.path(), "Dockerfile", "FROM d", &hash, true).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("Dockerfile")).unwrap(),
            "FROM d"
        );
    }

    #[test]
    fn creating_makes_files_and_folders_but_never_replaces_one() {
        let dir = project(&[("a.txt", "a")]);
        create(dir.path(), "new/deep/b.txt", false).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("new/deep/b.txt")).unwrap(),
            ""
        );
        create(dir.path(), "folder", true).unwrap();
        assert!(dir.path().join("folder").is_dir());
        assert!(
            create(dir.path(), "a.txt", false)
                .unwrap_err()
                .contains("already exists")
        );
        assert!(create(dir.path(), "folder", true).is_err());
        assert_eq!(fs::read_to_string(dir.path().join("a.txt")).unwrap(), "a");
    }

    /// A `.ps1` file converts to `name.proxsh` beside it; one already there is kept until overwriting is asked for; one
    /// that can't be translated says why, line by line, and writes nothing; another file is refused.
    #[test]
    fn a_script_converts_to_a_proxsh_file_beside_it_asking_before_overwriting() {
        let dir = project(&[("tools/build.ps1", "$Target = 'debug'\nWrite-Host \"Building $Target\""), ("bad.PS1", "Write-Host 'a'\nGet-AzVM"), ("notes.txt", "x")]);
        assert_eq!(to_proxy(dir.path(), "tools/build.ps1", false).unwrap(), ToProxy::Written("tools/build.proxsh".into()));
        let written = fs::read_to_string(dir.path().join("tools/build.proxsh")).unwrap();
        assert!(written.contains("let target = \"debug\""), "{written}");
        assert!(proxsh::translate::marks_powershell(&written), "it runs with PowerShell's behaviors, as its .ps1 did: {written}");
        fs::write(dir.path().join("tools/build.proxsh"), "mine").unwrap();
        assert_eq!(to_proxy(dir.path(), "tools/build.ps1", false).unwrap(), ToProxy::Exists("tools/build.proxsh".into()));
        assert_eq!(fs::read_to_string(dir.path().join("tools/build.proxsh")).unwrap(), "mine");
        assert_eq!(to_proxy(dir.path(), "tools/build.ps1", true).unwrap(), ToProxy::Written("tools/build.proxsh".into()));
        assert_eq!(fs::read_to_string(dir.path().join("tools/build.proxsh")).unwrap(), written);
        assert_eq!(to_proxy(dir.path(), "bad.PS1", false).unwrap(), ToProxy::Refused(vec!["Line 2: the cmdlet Get-AzVM isn't translated".into()]));
        assert!(!dir.path().join("bad.proxsh").exists());
        assert!(to_proxy(dir.path(), "notes.txt", false).unwrap_err().contains("isn't a PowerShell script"));
        assert!(to_proxy(dir.path(), "../outside.ps1", false).is_err());
        assert_eq!(proxy_path(".ps1"), None);
    }

    #[test]
    fn renaming_moves_within_the_project_and_refuses_what_would_lose_work() {
        let dir = project(&[("a.txt", "a"), ("b.txt", "b"), ("src/x.rs", "x")]);
        rename(dir.path(), "a.txt", "docs/a.txt").unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("docs/a.txt")).unwrap(),
            "a"
        );
        assert!(
            rename(dir.path(), "b.txt", "docs/a.txt")
                .unwrap_err()
                .contains("already exists")
        );
        assert!(
            rename(dir.path(), "src", "src/inner")
                .unwrap_err()
                .contains("into itself")
        );
        assert!(rename(dir.path(), "missing.txt", "c.txt").is_err());
        rename(dir.path(), "src", "lib").unwrap();
        assert!(dir.path().join("lib/x.rs").is_file());
    }

    #[test]
    fn deleting_goes_to_the_trash() {
        let dir = project(&[("a.txt", "a"), ("src/x.rs", "x")]);
        let mut trashed = Vec::new();
        delete(dir.path(), "src", |path| {
            trashed.push(path.to_path_buf());
            Ok(())
        })
        .unwrap();
        assert_eq!(trashed, vec![dir.path().join("src")]);
        assert!(delete(dir.path(), "missing", |_| Ok(())).is_err());
        let err = delete(dir.path(), "a.txt", |_| Err("no trash here".into())).unwrap_err();
        assert!(err.contains("no trash here"), "{err}");
        assert!(dir.path().join("a.txt").is_file());
    }

    /// A save, new file, rename or delete asked in project A that runs once B is open is refused, and B's file of the
    /// same name left as it was (2026-12-10: each ran against whichever project was open by then).
    #[tokio::test]
    async fn a_file_action_asked_in_one_project_never_lands_in_another() {
        let one = project(&[("a.txt", "one")]);
        let two = project(&[("a.txt", "two")]);
        let data = TempDir::new().unwrap();
        let (app, _) = crate::app::tests::test_app(data.path());
        {
            let mut open = app.state::<CurrentProject>().lock().unwrap();
            open.id = String::from("two-id");
            open.path = two.path().to_string_lossy().into_owned();
        }
        let call = |name: &'static str, args: serde_json::Value| {
            let app = app.clone();
            async move { crate::commands::from_window(&app, "taskproxy", name, crate::commands::Args::new(args).unwrap()).await }
        };
        let a = one.path().to_string_lossy().into_owned();
        let base = hash_of(b"two");
        let asked = [
            ("explorer_save", serde_json::json!({ "path": "a.txt", "contents": "mine", "baseHash": base, "project": "one-id" })),
            ("explorer_save", serde_json::json!({ "path": "a.txt", "contents": "mine", "baseHash": base, "project": a })),
            ("explorer_create", serde_json::json!({ "path": "b.txt", "dir": false, "project": "one-id" })),
            ("explorer_rename", serde_json::json!({ "from": "a.txt", "to": "c.txt", "project": "one-id" })),
            ("explorer_delete", serde_json::json!({ "path": "a.txt", "project": "one-id" })),
        ];
        for (name, args) in asked {
            let refused = call(name, args).await.unwrap_err();
            assert_eq!(refused, crate::shell_view::ANOTHER_PROJECT, "{name}");
        }
        assert_eq!(std::fs::read_to_string(two.path().join("a.txt")).unwrap(), "two");
        assert!(!two.path().join("b.txt").exists() && !two.path().join("c.txt").exists());
        // Asked in the project open, by its id or its root, it's done
        let b = two.path().to_string_lossy().replace('\\', "/");
        call("explorer_save", serde_json::json!({ "path": "a.txt", "contents": "mine", "baseHash": base, "project": b })).await.unwrap();
        call("explorer_create", serde_json::json!({ "path": "b.txt", "dir": false, "project": "two-id" })).await.unwrap();
        assert_eq!(std::fs::read_to_string(two.path().join("a.txt")).unwrap(), "mine");
        assert_eq!(std::fs::read_to_string(one.path().join("a.txt")).unwrap(), "one");
    }

    #[tokio::test]
    async fn deleting_moves_it_to_the_computers_trash_and_never_removes_it_for_good() {
        let dir = project(&[("a.txt", "a"), ("b.txt", "b")]);
        let data = TempDir::new().unwrap();
        let (app, _) = crate::app::tests::test_app(data.path());
        app.state::<CurrentProject>().lock().unwrap().path = dir.path().to_string_lossy().into_owned();
        let played = crate::os::play(&app);
        explorer_delete(&app, String::from("a.txt"), None).await.unwrap();
        assert_eq!(played.trashed(), vec![dir.path().join("a.txt")]);
        assert!(!dir.path().join("a.txt").exists());
        played.without_trash();
        let err = explorer_delete(&app, String::from("b.txt"), None).await.unwrap_err();
        assert!(err.contains("trash"), "{err}");
        assert!(dir.path().join("b.txt").is_file(), "kept where there's no trash");
    }
}
