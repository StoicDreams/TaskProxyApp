use crate::prelude::*;
use ignore::WalkBuilder;

/// Directories that never contain project files worth listing.
pub(crate) const COMMON_SKIP_DIRS: &[&str] = &["target", "dist", "build", "node_modules", ".git"];

/// The PATH with the user's tool folders added at its end: `~/.local/bin`, where Claude Code's installer puts `claude`,
/// and `~/.cargo/bin`, where rustup and the tools installed with it go. Installers add these to shell profiles, which
/// an app started from the desktop doesn't read, and PowerShell doesn't load with `-NoProfile`. None when both are
/// already there.
pub(crate) fn with_user_tool_dirs(
    path: &std::ffi::OsStr,
    home: &Path,
) -> Option<std::ffi::OsString> {
    let mut paths: Vec<PathBuf> = std::env::split_paths(path).collect();
    let mut changed = false;
    for dir in [
        home.join(".local").join("bin"),
        home.join(".cargo").join("bin"),
    ] {
        if !paths.contains(&dir) {
            paths.push(dir);
            changed = true;
        }
    }
    if !changed {
        return None;
    }
    std::env::join_paths(paths).ok()
}

/// The environment a script starts with: the user's as a new session would have it now (`user_env`), so a tool
/// another script just installed is found, with `env` over it.
pub(crate) async fn user_script_env(
    os: &Arc<dyn crate::os::Os>,
    env: &[(String, String)],
) -> Vec<(String, String)> {
    let os = os.clone();
    let user = task::spawn_blocking(move || os.user_env())
        .await
        .unwrap_or_default();
    let mut out: Vec<(String, String)> = user
        .into_iter()
        .filter_map(|(name, value)| Some((name, value?)))
        .collect();
    for (name, value) in env {
        out.retain(|(n, _)| n != name);
        out.push((name.clone(), value.clone()));
    }
    out
}

/// Whether a value is a folder inside a mounted AppImage: this one's, or one an older copy started this one from.
fn in_appimage(value: &str, appdir: Option<&str>) -> bool {
    appdir.is_some_and(|appdir| !appdir.is_empty() && value.starts_with(appdir))
        || value.contains("/.mount_")
}

/// Variables an AppImage's AppRun sets only for the programs it bundles, which don't mean anything elsewhere.
const APPIMAGE_ONLY: &[&str] = &[
    "APPDIR",
    "APPIMAGE",
    "ARGV0",
    "OWD",
    "GST_REGISTRY_REUSE_PLUGIN_SCANNER",
    "PYTHONDONTWRITEBYTECODE",
    "APPIMAGELAUNCHER_DISABLE",
];

/// The changes that give a program the computer's own environment rather than the AppImage's: each variable to set
/// to a new value, or to remove (None). An AppImage puts its bundled libraries, programs, Python, GTK and GStreamer
/// first in variables that every program Task Proxy starts inherits, so `xdg-open`, the browser, and the tools in a
/// script would load the bundle's copies and fail. Entries inside the AppImage are dropped, and the rest are kept.
/// Outside an AppImage nothing changes.
pub(crate) fn host_env_changes(
    vars: impl IntoIterator<Item = (String, String)>,
) -> Vec<(String, Option<String>)> {
    let vars: Vec<(String, String)> = vars.into_iter().collect();
    let appdir = vars
        .iter()
        .find(|(name, _)| name == "APPDIR")
        .map(|(_, value)| value.clone());
    let in_appimage_run = appdir.is_some() || vars.iter().any(|(name, _)| name == "APPIMAGE");
    if !in_appimage_run {
        return Vec::new();
    }
    let mut changes = Vec::new();
    for (name, value) in vars {
        if APPIMAGE_ONLY.contains(&name.as_str()) {
            changes.push((name, None));
            continue;
        }
        if !in_appimage(&value, appdir.as_deref()) {
            continue;
        }
        let kept: Vec<&str> = value
            .split(':')
            .filter(|part| !part.is_empty() && !in_appimage(part, appdir.as_deref()))
            .collect();
        // Each folder appears once, in its first place, since nested AppImages repeat the same ones.
        let mut seen = std::collections::HashSet::new();
        let kept: Vec<&str> = kept.into_iter().filter(|part| seen.insert(*part)).collect();
        changes.push((name, (!kept.is_empty()).then(|| kept.join(":"))));
    }
    changes
}

/// `host_env_changes` for this process, worked out once.
pub(crate) fn host_env() -> &'static [(String, Option<String>)] {
    static CHANGES: std::sync::OnceLock<Vec<(String, Option<String>)>> = std::sync::OnceLock::new();
    CHANGES.get_or_init(|| {
        if cfg!(target_os = "linux") {
            host_env_changes(std::env::vars())
        } else {
            Vec::new()
        }
    })
}

/// `text` as a PowerShell single-quoted string, quotes and all: every quote PowerShell ends one at (`'` and the
/// typographic `‘ ’ ‚ ‛`) doubled, so nothing in it can end the string.
pub fn powershell_quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('\'');
    for c in text.chars() {
        if matches!(c, '\'' | '\u{2018}' | '\u{2019}' | '\u{201A}' | '\u{201B}') {
            out.push(c);
        }
        out.push(c);
    }
    out.push('\'');
    out
}

/// Whether this computer's file system tells paths apart only by more than case (Windows' and macOS' do not).
pub const PATHS_IGNORE_CASE: bool = cfg!(any(windows, target_os = "macos"));

/// `path` as paths are compared on this computer: forward slashes, and lower case only where case doesn't tell
/// paths apart (Windows, macOS). On Linux `/w/shop` and `/w/Shop` are different projects.
pub fn path_key(path: &str) -> String {
    path_key_for(path, PATHS_IGNORE_CASE)
}

/// `path` with forward slashes, lower case when `ignore_case`.
pub fn path_key_for(path: &str, ignore_case: bool) -> String {
    let path = path.replace('\\', "/");
    if ignore_case { path.to_lowercase() } else { path }
}

/// Whether `a` and `b` name the same path on this computer (see `path_key`).
pub fn same_path(a: &str, b: &str) -> bool {
    path_key(a) == path_key(b)
}

pub(crate) fn get_hash_code(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let hash_result = hasher.finalize();
    let hash_result = general_purpose::STANDARD.encode(hash_result);
    URL_SAFE_NO_PAD.encode(hash_result)
}

pub(crate) fn to_json<T: Serialize>(value: &T) -> Result<String, String> {
    let json = serde_json::ser::to_string_pretty(value).map_err(|err| format!("{}", err))?;
    Ok(json)
}

/// Validate a path received from the UI, returning it only if it stays below its base directory.
pub(crate) fn safe_relative_path(path: &str) -> Result<PathBuf, String> {
    let invalid = || format!("Invalid path: {}", path);
    let normalized = path.replace('\\', "/");
    if normalized.starts_with('/') {
        return Err(invalid());
    }
    let mut result = PathBuf::new();
    for part in normalized.split('/') {
        match part {
            "" | "." => continue,
            ".." => return Err(invalid()),
            _ => {
                #[cfg(target_os = "windows")]
                if part.contains(':') {
                    return Err(invalid());
                }
                result.push(part);
            }
        }
    }
    if result.as_os_str().is_empty() {
        return Err(invalid());
    }
    Ok(result)
}

/// Writing into `.git` could install hooks or change configuration, which run as code.
pub(crate) fn targets_git_dir(path: &Path) -> bool {
    path.components().any(|part| {
        // Windows ignores trailing dots and spaces in names, and GIT~1 is the short name of .git.
        let name = part.as_os_str().to_string_lossy();
        let name = name.trim_end_matches(['.', ' ']);
        name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case("git~1")
    })
}

/// Confirm a path does not leave the root through a symbolic link.
pub(crate) fn ensure_inside_root(root: &Path, target: &Path) -> Result<(), String> {
    let outside = || format!("Path is outside of the project: {}", target.display());
    let root = fs::canonicalize(root).map_err(|err| err.to_string())?;
    let mut existing = target;
    while fs::symlink_metadata(existing).is_err() {
        // (A `..` after a folder that isn't there yet climbs once it's made: `root/new/../../x` is outside)
        if matches!(existing.components().next_back(), Some(std::path::Component::ParentDir)) {
            return Err(outside());
        }
        existing = existing.parent().ok_or_else(outside)?;
    }
    let resolved = fs::canonicalize(existing).map_err(|_| outside())?;
    if resolved.starts_with(&root) {
        Ok(())
    } else {
        Err(outside())
    }
}

/// The text of the project file `relative` (from `root`), only the project's own once links are followed: a
/// repository can bring a link to anywhere (`~/.ssh`, say), and what's read from a project's files reaches screens,
/// AI and other computers.
pub(crate) fn read_project_text(root: &Path, relative: impl AsRef<Path>) -> io::Result<String> {
    let file = root.join(relative);
    if ensure_inside_root(root, &file).is_err() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "it leads outside the project"));
    }
    // (A device or pipe is never one of a project's files, and reading one may never end)
    if !fs::metadata(&file)?.is_file() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "it isn't a file"));
    }
    fs::read_to_string(file)
}

/// The git repository whose folder is `folder`, refused when its own settings put its working folder elsewhere
/// (`core.worktree`): a project copied with its `.git` could have a pull, a switch or a restore write files anywhere
/// in the user's home (2026-12-22).
pub(crate) fn open_repo(folder: impl AsRef<Path>) -> Result<git2::Repository, git2::Error> {
    let folder = folder.as_ref();
    let repository = git2::Repository::open(folder)?;
    if let Some(work) = repository.workdir() {
        let real = |path: &Path| fs::canonicalize(path).ok();
        let asked = real(if folder.file_name().is_some_and(|name| name == ".git") { folder.parent().unwrap_or(folder) } else { folder });
        if asked.is_none() || real(work) != asked {
            return Err(git2::Error::from_str("This repository's settings put its files in another folder (core.worktree), so it was left alone."));
        }
    }
    Ok(repository)
}

/// The repository `path` is in, looked for upward, held to its own folder as `open_repo` holds it.
pub(crate) fn find_repo(path: impl AsRef<Path>) -> Result<git2::Repository, git2::Error> {
    let path = path.as_ref();
    match path.ancestors().find(|folder| folder.join(".git").exists()) {
        Some(folder) => open_repo(folder),
        None => Err(git2::Error::from_str("It isn't in a git repository.")),
    }
}

/// `text` with what can't be seen, or changes how the rest reads, written out as `\u{202E}`: control, bidirectional and
/// zero-width characters. For what someone is asked to allow, so it reads as what will be done (2026-12-22).
pub fn plainly(text: &str) -> String {
    let hidden = |c: char| {
        (c.is_control() && c != '\n' && c != '\t')
            || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}' | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
    };
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if hidden(c) { out.push_str(&format!("\\u{{{:X}}}", c as u32)) } else { out.push(c) }
    }
    out
}

/// `target`'s path from `root`, as it really is: links followed as far as it exists (the rest as given, never `..`).
/// None when it's outside `root`. A path's own words can't be trusted to say where it is: `g/hooks/x`, `g` a link
/// to `.git`, is `.git/hooks/x`.
pub(crate) fn real_relative(root: &Path, target: &Path) -> Option<PathBuf> {
    let root = fs::canonicalize(root).ok()?;
    let mut existing = target;
    let mut rest = Vec::new();
    let real = loop {
        if fs::symlink_metadata(existing).is_ok() {
            break fs::canonicalize(existing).ok()?;
        }
        rest.push(existing.components().next_back()?);
        existing = existing.parent()?;
    };
    let mut resolved = real;
    for part in rest.iter().rev() {
        match part {
            std::path::Component::Normal(name) => resolved.push(name),
            std::path::Component::CurDir => {}
            _ => return None,
        }
    }
    resolved.strip_prefix(&root).ok().map(Path::to_path_buf)
}

/// Whether `target` is inside a `.git` folder once links are followed, or can't be placed inside `root` at all. A
/// path's words can't say: `g/config`, `g` a link a repository brought to `.git`, is `.git/config`.
pub(crate) fn reaches_git_dir(root: &Path, target: &Path) -> bool {
    real_relative(root, target).is_none_or(|real| targets_git_dir(&real))
}

/// Replace a file in one step, so a crash mid-write cannot leave it truncated. The file keeps its permissions (a
/// script saved from Files lost its executable bit). A link is replaced by the file, never written through: where it
/// leads is not for this to judge.
pub(crate) fn write_atomic(path: &Path, contents: &[u8]) -> io::Result<()> {
    write_atomic_as(path, contents, false)
}

/// `write_atomic`, for a file only this user may read, whatever the one it replaces allowed.
pub(crate) fn write_private(path: &Path, contents: &[u8]) -> io::Result<()> {
    write_atomic_as(path, contents, true)
}

/// Opens the new file written beside `path` before it takes its place.
fn open_beside(temp: &Path, only_ours: bool) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if only_ours {
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    }
    #[cfg(not(unix))]
    let _ = only_ours;
    options.open(temp)
}

fn write_atomic_as(path: &Path, contents: &[u8], private: bool) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let temp = path.with_file_name(format!(".{}.{}.tmp", name, Uuid::now_v7().simple()));
    let write_result = (|| {
        let replaced = fs::symlink_metadata(path).ok().filter(|replaced| replaced.is_file());
        // (One that takes another's place is only this user's until it has the other's permissions, which may be private)
        let mut file = open_beside(&temp, private || replaced.is_some())?;
        io::Write::write_all(&mut file, contents)?;
        file.sync_all()?;
        if !private
            && let Some(replaced) = replaced
        {
            fs::set_permissions(&temp, replaced.permissions())?;
        }
        fs::rename(&temp, path)
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    write_result
}

/// A count with thousands apart: 1,234,567.
pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Write one of a project's own files (`.taskproxy/...`) in one step, refusing a path a link leads outside the
/// project: a repository can bring `.taskproxy` (or a file in it) as a link to anywhere.
pub(crate) fn write_in_project(root: &Path, file: &Path, contents: &[u8]) -> io::Result<()> {
    if ensure_inside_root(root, file).is_err() {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "it leads outside the project"));
    }
    write_atomic(file, contents)
}

/// Visit every file below a project root. Honors `.gitignore` and never follows symbolic links.
pub(crate) fn walk_project_files(
    root: &Path,
    skip_dirs: &'static [&'static str],
    mut visit: impl FnMut(&Path),
) {
    let walker = WalkBuilder::new(root)
        .hidden(false)
        .follow_links(false)
        .git_global(false)
        .require_git(false)
        .parents(false)
        .filter_entry(move |entry| {
            let is_dir = entry.file_type().is_some_and(|kind| kind.is_dir());
            let name = entry.file_name().to_string_lossy();
            !(is_dir && entry.depth() > 0 && skip_dirs.contains(&name.as_ref()))
        })
        .build();
    for entry in walker.flatten() {
        if entry.file_type().is_some_and(|kind| kind.is_file()) {
            visit(entry.path());
        }
    }
}

/// Whether `text` matches the glob `pattern`: `*` any run of characters, and `?` any one character when `question`
/// (otherwise a plain `?`); `ignore_case` compares ASCII letters case aside. One pass with a backtrack to the last
/// `*`, so it takes time in proportion to pattern times text (2026-12-09: the recursive match tried both ways at every
/// `*`, and a project's `*a*a*a*a*a*a*a*a*b` against a long name hung the log threads and script starts).
pub(crate) fn glob_match(pattern: &str, text: &str, question: bool, ignore_case: bool) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let same = |a: char, b: char| if ignore_case { a.eq_ignore_ascii_case(&b) } else { a == b };
    let (mut pi, mut ti) = (0, 0);
    // (The last `*` seen, and where in the text it was tried to end)
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if pi < p.len() && ((question && p[pi] == '?') || same(p[pi], t[ti])) {
            pi += 1;
            ti += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

#[cfg(test)]
mod tests {

    /// An error's causes follow it, one it already says left out.
    #[test]
    fn an_errors_causes_are_said_after_it() {
        #[derive(Debug)]
        struct Failed(&'static str, Option<Box<Failed>>);
        impl std::fmt::Display for Failed {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.0)
            }
        }
        impl std::error::Error for Failed {
            fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
                self.1.as_deref().map(|e| e as _)
            }
        }
        let err = Failed("sending failed", Some(Box::new(Failed("failed", Some(Box::new(Failed("certificate expired", None)))))));
        assert_eq!(super::with_causes(&err), "sending failed: certificate expired");
    }

    /// (2026-12-09) A pattern of many `*`s against a long name that nearly matches ends at once.
    #[test]
    fn globs_with_many_stars_end_on_long_names() {
        let pattern = format!("{}b", "*a".repeat(20));
        let name = "a".repeat(255);
        assert!(!glob_match(&pattern, &name, true, true));
        assert!(!glob_match(&pattern, &name, false, false));
        assert!(glob_match(&pattern, &format!("{name}b"), true, true));
    }

    #[test]
    fn globs_keep_their_wildcards_and_case() {
        assert!(glob_match("*.LOG", "app.log", true, true));
        assert!(!glob_match("*.LOG", "app.log", false, false));
        assert!(glob_match("a?c", "abc", true, false));
        assert!(!glob_match("a?c", "abc", false, false));
        assert!(glob_match("a?c", "a?c", false, false));
        assert!(glob_match("", "", true, true));
        assert!(!glob_match("", "x", true, true));
        assert!(glob_match("**", "", true, true));
        assert!(!glob_match("a*a", "a", true, true));
        assert!(glob_match("*é*", "café.txt", false, false));
        assert!(glob_match("b*d*.ps1", "build.ps1", false, false));
        assert!(!glob_match("*.ps1", "build.ps1.bak", false, false));
    }

    #[test]
    fn powershell_strings_hold_every_quote_that_would_end_them() {
        assert_eq!(powershell_quoted("it's"), "'it''s'");
        assert_eq!(powershell_quoted("x\u{2019};calc;\u{2019}"), "'x\u{2019}\u{2019};calc;\u{2019}\u{2019}'");
        assert_eq!(powershell_quoted("\u{2018}\u{201A}\u{201B}"), "'\u{2018}\u{2018}\u{201A}\u{201A}\u{201B}\u{201B}'");
    }

    use super::*;

    /// A repository whose settings put its files in another folder is refused, however it's found; an ordinary one, a
    /// submodule and a linked worktree open.
    #[test]
    fn a_repository_working_in_another_folder_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("home/project");
        fs::create_dir_all(root.join("src")).unwrap();
        let repo = git2::Repository::init(&root).unwrap();
        assert!(open_repo(&root).is_ok() && open_repo(root.join(".git")).is_ok() && find_repo(root.join("src")).is_ok());
        let who = git2::Signature::now("Sam", "sam@example.com").unwrap();
        let tree = repo.find_tree(repo.treebuilder(None).unwrap().write().unwrap()).unwrap();
        repo.commit(Some("HEAD"), &who, &who, "Start", &tree, &[]).unwrap();
        let linked = dir.path().join("linked");
        repo.worktree("linked", &linked, None).unwrap();
        assert!(open_repo(&linked).is_ok(), "a linked worktree");
        // As git keeps a submodule: its own folder names the parent's `.git/modules`, which names it back
        let inner = root.join("sub");
        let kept = root.join(".git/modules/sub");
        git2::Repository::init_opts(&inner, git2::RepositoryInitOptions::new().no_reinit(true)).unwrap();
        fs::create_dir_all(kept.parent().unwrap()).unwrap();
        fs::rename(inner.join(".git"), &kept).unwrap();
        fs::write(inner.join(".git"), "gitdir: ../.git/modules/sub\n").unwrap();
        git2::Config::open(&kept.join("config")).unwrap().set_str("core.worktree", "../../../sub").unwrap();
        assert!(open_repo(&inner).is_ok(), "a submodule");
        repo.config().unwrap().set_str("core.worktree", "../..").unwrap();
        for refused in [open_repo(&root), open_repo(root.join(".git")), find_repo(root.join("src"))] {
            assert!(refused.err().is_some_and(|err| err.message().contains("core.worktree")));
        }
    }

    /// What someone is asked to allow shows the characters that hide or turn round the rest.
    #[test]
    fn hidden_characters_are_written_out() {
        assert_eq!(plainly("rm \u{202e}txt.sh\u{200b}\r"), "rm \\u{202E}txt.sh\\u{200B}\\u{D}");
        assert_eq!(plainly("Ünïcode, 日本語 and 👍\n\tkept"), "Ünïcode, 日本語 and 👍\n\tkept");
    }

    /// A project's file is read only when it's a file: a link out of the project, or a folder, isn't.
    #[test]
    fn only_a_projects_own_files_are_read() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.json"), "[]").unwrap();
        fs::create_dir(dir.path().join("folder")).unwrap();
        assert_eq!(read_project_text(dir.path(), "a.json").unwrap(), "[]");
        assert_eq!(read_project_text(dir.path(), "none.json").unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(read_project_text(dir.path(), "folder").is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/dev/zero", dir.path().join("endless.json")).unwrap();
            assert!(read_project_text(dir.path(), "endless.json").is_err());
            // (A pipe nothing writes to is never waited for)
            let pipe = std::ffi::CString::new(dir.path().join("pipe.json").to_string_lossy().as_bytes()).unwrap();
            // SAFETY: a path of this test's own, ended with a nul
            assert_eq!(unsafe { libc::mkfifo(pipe.as_ptr(), 0o600) }, 0);
            let (answered, answer) = std::sync::mpsc::channel();
            let root = dir.path().to_path_buf();
            std::thread::spawn(move || answered.send(read_project_text(&root, "pipe.json").is_err()));
            assert!(answer.recv_timeout(std::time::Duration::from_secs(20)).expect("answered at once"));
        }
    }

    /// A private file is only this user's to read, even over one others could.
    #[cfg(unix)]
    #[test]
    fn a_private_file_is_only_this_users() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("data.enc");
        fs::write(&file, "old").unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        write_private(&file, b"new").unwrap();
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        write_atomic(&file, b"kept").unwrap();
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }

    /// Paths differ by case only where the file system tells them apart: on Linux, not on Windows or macOS.
    #[test]
    fn paths_are_compared_by_case_as_the_computer_does() {
        assert_eq!(path_key_for("C:\\W\\Shop", true), "c:/w/shop");
        assert_eq!(path_key_for("/w/Shop", false), "/w/Shop");
        assert!(same_path("/w/shop", "\\w\\shop"));
        assert_eq!(same_path("/w/shop", "/w/Shop"), PATHS_IGNORE_CASE);
    }

    #[test]
    fn relative_paths_stay_below_their_base() {
        assert_eq!(
            safe_relative_path("a/b.md").unwrap(),
            PathBuf::from("a").join("b.md")
        );
        assert_eq!(
            safe_relative_path("a\\b.md").unwrap(),
            PathBuf::from("a").join("b.md")
        );
        assert!(safe_relative_path("name..with..dots.md").is_ok());
        for bad in [
            "",
            ".",
            "../x",
            "a/../../x",
            "a\\..\\x",
            "/etc/passwd",
            "\\x",
        ] {
            assert!(safe_relative_path(bad).is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn git_directory_is_detected_at_any_depth() {
        assert!(targets_git_dir(Path::new(".git/hooks/pre-commit")));
        assert!(targets_git_dir(Path::new("sub/.GIT/config")));
        assert!(!targets_git_dir(Path::new(".github/workflows/a.yml")));
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_cannot_escape_the_root() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let secret = outside.path().join("secret.txt");
        fs::write(&secret, "x").unwrap();
        std::os::unix::fs::symlink(&secret, root.path().join("link.txt")).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("dir")).unwrap();
        std::os::unix::fs::symlink(outside.path().join("nope"), root.path().join("dangling"))
            .unwrap();
        assert!(ensure_inside_root(root.path(), &root.path().join("link.txt")).is_err());
        assert!(ensure_inside_root(root.path(), &root.path().join("dir/new.txt")).is_err());
        assert!(ensure_inside_root(root.path(), &root.path().join("dangling")).is_err());
        assert!(ensure_inside_root(root.path(), &root.path().join("new/file.txt")).is_ok());
    }

    #[test]
    fn atomic_write_replaces_content_and_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub/file.txt");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"two");
        assert_eq!(fs::read_dir(path.parent().unwrap()).unwrap().count(), 1);
    }

    /// A file written over keeps its permissions (a script stays executable). A link is replaced by the file, and
    /// what it led to is left as it was.
    #[cfg(unix)]
    #[test]
    fn a_file_written_over_keeps_its_permissions_and_a_link_is_never_written_through() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("build.sh");
        fs::write(&script, "echo one").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o750)).unwrap();
        write_atomic(&script, b"echo two").unwrap();
        assert_eq!(fs::read_to_string(&script).unwrap(), "echo two");
        assert_eq!(fs::metadata(&script).unwrap().permissions().mode() & 0o777, 0o750);

        let link = dir.path().join("link.sh");
        std::os::unix::fs::symlink("build.sh", &link).unwrap();
        write_atomic(&link, b"echo three").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().is_file(), "the link became the file");
        assert_eq!(fs::read_to_string(&link).unwrap(), "echo three");
        assert_eq!(fs::read_to_string(&script).unwrap(), "echo two", "what it led to is as it was");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2, "no temp file left");
    }

    /// What's written beside a private file before it takes its place can't be read by others meanwhile.
    #[cfg(unix)]
    #[test]
    fn the_new_file_written_beside_a_private_one_is_private_from_the_start() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let file = open_beside(&dir.path().join(".key.tmp"), true).unwrap();
        assert_eq!(file.metadata().unwrap().permissions().mode() & 0o777, 0o600);
        let key = dir.path().join("key");
        write_private(&key, b"one").unwrap();
        write_atomic(&key, b"two").unwrap();
        assert_eq!(fs::metadata(&key).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn walker_skips_ignored_paths_and_keeps_hidden_project_folders() {
        let dir = tempfile::tempdir().unwrap();
        for file in [
            "a.md",
            ".taskproxy/scripts/b.ps1",
            "target/c.md",
            "ignored/d.md",
        ] {
            let path = dir.path().join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        fs::write(dir.path().join(".gitignore"), "ignored/\n").unwrap();
        let mut found = Vec::new();
        walk_project_files(dir.path(), COMMON_SKIP_DIRS, |path| {
            let relative = path.strip_prefix(dir.path()).unwrap();
            found.push(relative.to_string_lossy().replace('\\', "/"));
        });
        found.sort();
        assert_eq!(found, [".gitignore", ".taskproxy/scripts/b.ps1", "a.md"]);
    }

    #[test]
    fn git_folders_are_recognized_under_any_spelling() {
        for path in [
            ".git",
            "a/.git/b",
            ".GIT/config",
            "a/.git./b",
            "a/.git /b",
            "GIT~1/config",
            "git~1",
        ] {
            assert!(targets_git_dir(Path::new(path)), "{}", path);
        }
        for path in [
            ".github/workflows",
            "a/.gitignore",
            "src/git/x",
            "my.git.txt",
        ] {
            assert!(!targets_git_dir(Path::new(path)), "{}", path);
        }
    }

    #[test]
    fn atomic_writes_replace_the_file_and_create_folders() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("deep/folder/file.txt");
        write_atomic(&path, b"first, and longer").unwrap();
        write_atomic(&path, b"second").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
        let names: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, ["file.txt"]);
    }

    #[test]
    fn paths_inside_the_root_are_accepted_even_before_they_exist() {
        let dir = tempfile::tempdir().unwrap();
        assert!(ensure_inside_root(dir.path(), &dir.path().join("new/folder/file.txt")).is_ok());
    }

    /// A `..` after a folder not made yet leads out once the folders are made (`create_dir_all` makes `new`, then
    /// climbs twice), so it's refused, though nothing on the way exists to say so.
    #[test]
    fn climbing_out_past_a_folder_not_made_yet_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir_all(&root).unwrap();
        assert!(ensure_inside_root(&root, &root.join("new/../../outside.txt")).is_err());
        assert!(ensure_inside_root(&root, &root.join("new/../inside.txt")).is_err(), "a climb past one not made yet isn't followed");
        assert!(ensure_inside_root(&root, &root.join("new/inside.txt")).is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_out_of_the_root_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir_all(&root).unwrap();
        std::os::unix::fs::symlink(dir.path(), root.join("up")).unwrap();
        assert!(ensure_inside_root(&root, &root.join("up/x.txt")).is_err());
        std::os::unix::fs::symlink(&root, root.join("self")).unwrap();
        assert!(ensure_inside_root(&root, &root.join("self/x.txt")).is_ok());
    }

    #[test]
    fn counts_have_their_thousands_apart() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(1234567), "1,234,567");
    }

    #[cfg(unix)]
    #[test]
    fn a_project_file_behind_a_taskproxy_link_out_of_the_project_isnt_written() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let elsewhere = dir.path().join("elsewhere");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join(".taskproxy")).unwrap();
        let err = write_in_project(&root, &root.join(".taskproxy/parts.json"), b"{}").unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert!(!elsewhere.join("parts.json").exists());

        let inside = tempfile::tempdir().unwrap();
        write_in_project(inside.path(), &inside.path().join(".taskproxy/parts.json"), b"{}").unwrap();
        assert_eq!(fs::read_to_string(inside.path().join(".taskproxy/parts.json")).unwrap(), "{}");
    }

    #[test]
    fn project_ids_are_stable_and_safe_for_file_names() {
        let id = get_hash_code("/repo/path");
        assert_eq!(id, get_hash_code("/repo/path"));
        assert_ne!(id, get_hash_code("/repo/other"));
        assert!(
            id.chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        );
    }
}

#[cfg(test)]
mod host_env_tests {
    use super::*;

    fn vars(list: &[(&str, &str)]) -> Vec<(String, String)> {
        list.iter()
            .map(|(name, value)| (name.to_string(), value.to_string()))
            .collect()
    }

    #[test]
    fn outside_an_appimage_nothing_changes() {
        assert!(
            host_env_changes(vars(&[
                ("PATH", "/usr/bin"),
                ("LD_LIBRARY_PATH", "/opt/lib")
            ]))
            .is_empty()
        );
    }

    #[test]
    fn an_appimages_folders_are_dropped_and_the_computers_kept() {
        let changes = host_env_changes(vars(&[
            ("APPDIR", "/tmp/.mount_Task PBDGEEi"),
            ("APPIMAGE", "/home/me/Applications/Task Proxy.appimage"),
            (
                "PATH",
                "/tmp/.mount_Task PBDGEEi/usr/bin/:/tmp/.mount_Task PcGoghl/usr/bin/:/usr/local/bin:/usr/bin:/usr/local/bin",
            ),
            ("LD_LIBRARY_PATH", "/tmp/.mount_Task PBDGEEi/usr/lib/"),
            (
                "XDG_DATA_DIRS",
                "/tmp/.mount_Task PBDGEEi/usr/share/:/usr/share:/tmp/.mount_Task PcGoghl/usr/share:/usr/share",
            ),
            ("PYTHONHOME", "/tmp/.mount_Task PBDGEEi/usr/"),
            (
                "GIO_MODULE_DIR",
                "/tmp/.mount_Task PBDGEEi//usr/lib/gio/modules",
            ),
            ("PYTHONDONTWRITEBYTECODE", "1"),
            ("HOME", "/home/me"),
            ("GTK_THEME", "Adwaita:dark"),
        ]));
        let get = |name: &str| {
            changes
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };
        // Folders from this mount and older nested ones go, and repeats of the computer's own are kept once.
        assert_eq!(
            get("PATH"),
            Some(Some("/usr/local/bin:/usr/bin".to_string()))
        );
        assert_eq!(get("XDG_DATA_DIRS"), Some(Some("/usr/share".to_string())));
        // Variables that only pointed into the AppImage are removed.
        assert_eq!(get("LD_LIBRARY_PATH"), Some(None));
        assert_eq!(get("PYTHONHOME"), Some(None));
        assert_eq!(get("GIO_MODULE_DIR"), Some(None));
        assert_eq!(get("APPDIR"), Some(None));
        assert_eq!(get("APPIMAGE"), Some(None));
        assert_eq!(get("PYTHONDONTWRITEBYTECODE"), Some(None));
        // The computer's own settings stay as they are.
        assert_eq!(get("HOME"), None);
        assert_eq!(get("GTK_THEME"), None);
    }
}

/// An error's text with each of its causes after it, none said twice: many libraries' own text leaves out the cause
/// that says what's wrong (2026-12-15: "error performing TLS handshake", for an expired certificate).
pub(crate) fn with_causes(err: &(dyn std::error::Error + 'static)) -> String {
    let mut said = err.to_string();
    let mut at = err.source();
    while let Some(err) = at {
        let more = err.to_string();
        if !said.contains(&more) {
            said = format!("{said}: {more}");
        }
        at = err.source();
    }
    said
}

/// Makes aws-lc-rs the TLS provider for every HTTPS client, once: reqwest is built without one of its own
/// (`rustls-no-provider`), so a client made before it is set can't reach any https address (2026-12-04: the native
/// app's had none at all, since only the Tauri updater turned TLS on). Not ring: rustls deprecated its ring provider
/// for having no post-quantum key exchange. Call it before making a client.
pub(crate) fn use_tls() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    }
}

#[cfg(test)]
mod tls_tests {
    /// Every build has a TLS backend for reqwest of its own, with or without the Tauri app (2026-12-04: the native
    /// app's https requests all failed): `tls_backend_rustls` only exists with one, so this doesn't build without.
    #[test]
    fn https_clients_are_built_with_rustls_whatever_the_build() {
        super::use_tls();
        assert!(reqwest::Client::builder().tls_backend_rustls().https_only(true).build().is_ok());
        // With post-quantum key exchange offered first, as rustls's own default
        let provider = rustls::crypto::CryptoProvider::get_default().expect("a provider");
        assert_eq!(provider.kx_groups.first().map(|g| g.name()), Some(rustls::NamedGroup::X25519MLKEM768));
    }
}
