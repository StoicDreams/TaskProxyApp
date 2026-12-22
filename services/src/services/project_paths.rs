//! The open project's files and folders, for screens to offer as choices rather than ask for a typed path: a
//! folder's own entries (to go through the project as a tree), or every entry under it whose path holds the words
//! searched for, filtered by kind and extension (`project_paths`).

use crate::app::AppCtx;
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::{Component, Path};

/// The most entries walked looking for matches.
const MOST_WALKED: usize = 50_000;
/// The most matches kept before the nearest are chosen.
const MOST_MATCHES: usize = 2_000;

/// What's asked for.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PathQuery {
    /// The folder looked in, from the project's ("" for the project's own).
    pub dir: String,
    /// Words every path found holds; none: `dir`'s own entries (or, with `extensions`, every file under it having one).
    pub search: String,
    /// Whether files are given (always, when only folders would be wrong to give: they're how a tree is gone through).
    pub files: bool,
    /// Whether folders are given when searching (a folder's own entries always include its folders).
    pub folders: bool,
    /// Only files ending with one of these (`.ps1`), ignoring case; none: any.
    pub extensions: Vec<String>,
    /// What git ignores and hidden entries too (logs usually are), `.git` still left out.
    pub ignored: bool,
    /// Hidden entries (`.env`, `.github/`) that git doesn't ignore too, as Files shows them.
    pub hidden: bool,
    pub limit: Option<usize>,
    /// Another saved project's folder to look in (a chat's), in place of the open project's.
    pub root: Option<String>,
}

impl Default for PathQuery {
    fn default() -> Self {
        PathQuery { dir: String::new(), search: String::new(), files: true, folders: true, extensions: Vec::new(), ignored: false, hidden: false, limit: None, root: None }
    }
}

/// A path of the project's: inside it, never whole or climbing out.
pub fn inside(path: &str) -> bool {
    let p = Path::new(path.trim());
    !path.trim().is_empty() && p.components().all(|c| matches!(c, Component::Normal(_) | Component::CurDir))
}

/// The entries `query` asks for under `root`, as `[{path, name, folder}]` (paths from `root`): a folder's own
/// entries folders first, else the nearest `root` first (folders before files beside them). Links aren't followed. A
/// folder's own entries listed with those git ignores say which are (`ignored`), as Files dims them.
pub fn paths_in(root: &Path, query: &PathQuery) -> Result<Vec<Value>, String> {
    let dir = query.dir.trim().trim_matches('/').replace('\\', "/");
    if !dir.is_empty() && !inside(&dir) {
        return Err(format!("{dir} isn't a folder inside the project."));
    }
    let base = root.join(&dir);
    // (A link inside the project can lead out of it)
    if crate::common::ensure_inside_root(root, &base).is_err() {
        return Err(format!("{dir} isn't a folder inside the project."));
    }
    if !base.is_dir() {
        return Err(format!("{} isn't a folder of the project.", if dir.is_empty() { "The project's folder" } else { &dir }));
    }
    let limit = query.limit.unwrap_or(30).min(1_000);
    let words: Vec<String> = query.search.to_lowercase().split_whitespace().map(|w| w.replace('\\', "/")).collect();
    let extensions: Vec<String> = query.extensions.iter().map(|e| e.trim().to_lowercase()).filter(|e| !e.is_empty()).collect();
    let listing = words.is_empty() && extensions.is_empty();
    let mut walk = ignore::WalkBuilder::new(&base);
    walk.require_git(false).max_depth(if listing { Some(1) } else { None });
    if query.ignored {
        walk.standard_filters(false);
    }
    if query.ignored || query.hidden {
        walk.hidden(false).filter_entry(|e| e.file_name() != ".git");
    }
    let kept_by_git = (listing && query.ignored).then(|| super::explorer::visible_children(root, Path::new(&dir)));
    let mut found: Vec<(usize, bool, String, String)> = Vec::new();
    for entry in walk.build().flatten().take(MOST_WALKED) {
        let Ok(within) = entry.path().strip_prefix(root) else { continue };
        let path = within.to_string_lossy().replace('\\', "/");
        if path.is_empty() || entry.path() == base {
            continue;
        }
        let folder = entry.file_type().is_some_and(|t| t.is_dir());
        let wanted = if folder {
            listing || query.folders
        } else {
            query.files && (extensions.is_empty() || extensions.iter().any(|e| path.to_lowercase().ends_with(e.as_str())))
        };
        let lower = path.to_lowercase();
        if wanted && words.iter().all(|w| lower.contains(w.as_str())) {
            found.push((path.matches('/').count(), !folder, lower, path));
            if found.len() >= MOST_MATCHES {
                break;
            }
        }
    }
    found.sort();
    Ok(found
        .into_iter()
        .take(limit)
        .map(|(_, file, _, path)| {
            let name = path.rsplit('/').next().unwrap_or_default().to_string();
            let ignored = kept_by_git.as_ref().is_some_and(|kept| !kept.contains(Path::new(&path)));
            json!({ "path": path, "name": name, "folder": !file, "ignored": ignored })
        })
        .collect())
}

/// `paths_in` in the open project.
pub fn project_paths(app: &AppCtx, query: PathQuery) -> Result<Vec<Value>, String> {
    let root = match query.root.as_deref().filter(|r| !r.trim().is_empty()) {
        // (Only a project of Task Proxy's, or the one open, never any folder named)
        Some(root) if crate::shell_view::projects(app).into_iter().map(|p| p.path).chain(crate::shell_view::open_project_path(app)).any(|p| p.replace('\\', "/") == root.replace('\\', "/")) => std::path::PathBuf::from(root),
        Some(root) => return Err(format!("{root} isn't one of Task Proxy's projects.")),
        None => super::logs::root(app)?,
    };
    paths_in(&root, &query)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for file in ["site/forms/contact.cfm", "site/forms/order.cfm", "scripts/Deploy.ps1", "site/forms/Contact.Tests.ps1", "built/contact.js", "logs/app.log", ".taskproxy/x.ps1", "README.md"] {
            std::fs::create_dir_all(dir.path().join(file).parent().unwrap()).unwrap();
            std::fs::write(dir.path().join(file), "x").unwrap();
        }
        std::fs::write(dir.path().join(".gitignore"), "built/\nlogs/\n").unwrap();
        dir
    }

    fn shown(root: &Path, query: PathQuery) -> Vec<String> {
        paths_in(root, &query).unwrap().iter().map(|p| format!("{}{}", p["path"].as_str().unwrap(), if p["folder"] == true { "/" } else { "" })).collect()
    }

    #[test]
    fn another_saved_projects_files_are_listed_but_never_a_folder_that_isnt_one() {
        let data = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(data.path());
        let saved = project();
        let other = project();
        app.state::<crate::datatypes::SharedProjects>().lock().unwrap().push(crate::datatypes::Project::new("Saved", &saved.path().to_string_lossy()));
        let listed = project_paths(&app, PathQuery { root: Some(saved.path().to_string_lossy().to_string()), ..Default::default() }).unwrap();
        assert!(listed.iter().any(|p| p["path"] == "README.md"), "{listed:?}");
        let refused = project_paths(&app, PathQuery { root: Some(other.path().to_string_lossy().to_string()), ..Default::default() }).unwrap_err();
        assert!(refused.contains("isn't one of Task Proxy's projects"), "{refused}");
    }

    #[test]
    fn a_folders_own_entries_are_listed_folders_first() {
        let dir = project();
        assert_eq!(shown(dir.path(), PathQuery::default()), ["scripts/", "site/", "README.md"], "ignored and hidden left out");
        assert_eq!(shown(dir.path(), PathQuery { dir: String::from("site/forms"), ..Default::default() }), ["site/forms/contact.cfm", "site/forms/Contact.Tests.ps1", "site/forms/order.cfm"]);
        assert_eq!(shown(dir.path(), PathQuery { files: false, ..Default::default() }), ["scripts/", "site/"]);
        assert_eq!(shown(dir.path(), PathQuery { ignored: true, ..Default::default() }), [".taskproxy/", "built/", "logs/", "scripts/", "site/", ".gitignore", "README.md"]);
        assert_eq!(shown(dir.path(), PathQuery { hidden: true, ..Default::default() }), [".taskproxy/", "scripts/", "site/", ".gitignore", "README.md"], "hidden ones that git keeps");
        let ignored = |folder: &str| -> Vec<String> {
            let listed = paths_in(dir.path(), &PathQuery { dir: String::from(folder), ignored: true, ..Default::default() }).unwrap();
            listed.iter().filter(|p| p["ignored"] == true).map(|p| p["path"].as_str().unwrap().to_string()).collect()
        };
        assert_eq!(ignored(""), ["built", "logs"], "those git ignores say so");
        assert_eq!(ignored("logs"), ["logs/app.log"], "and what's in them");
        assert!(ignored("site/forms").is_empty());
        assert!(paths_in(dir.path(), &PathQuery { dir: String::from("../x"), ..Default::default() }).is_err());
        assert!(paths_in(dir.path(), &PathQuery { dir: String::from("README.md"), ..Default::default() }).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_leading_out_of_the_project_is_never_listed() {
        let dir = project();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("private.txt"), "x").unwrap();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("away")).unwrap();
        assert!(paths_in(dir.path(), &PathQuery { dir: String::from("away"), ..Default::default() }).is_err());
        assert!(paths_in(dir.path(), &PathQuery { dir: String::from("away"), search: String::from("private"), ..Default::default() }).is_err());
    }

    #[test]
    fn paths_are_found_by_their_words_and_extensions() {
        let dir = project();
        assert_eq!(shown(dir.path(), PathQuery { search: String::from("contact"), ..Default::default() }), ["site/forms/contact.cfm", "site/forms/Contact.Tests.ps1"]);
        assert_eq!(shown(dir.path(), PathQuery { search: String::from("FORMS"), ..Default::default() }), ["site/forms/", "site/forms/contact.cfm", "site/forms/Contact.Tests.ps1", "site/forms/order.cfm"], "nearest first, folders first");
        assert_eq!(shown(dir.path(), PathQuery { search: String::from("forms"), folders: false, ..Default::default() }).len(), 3);
        assert_eq!(shown(dir.path(), PathQuery { extensions: vec![String::from(".PS1")], folders: false, ..Default::default() }), ["scripts/Deploy.ps1", "site/forms/Contact.Tests.ps1"]);
        assert_eq!(shown(dir.path(), PathQuery { search: String::from("app"), ignored: true, ..Default::default() }), ["logs/app.log"]);
        assert_eq!(shown(dir.path(), PathQuery { search: String::from("s"), limit: Some(2), ..Default::default() }).len(), 2);
    }
}
