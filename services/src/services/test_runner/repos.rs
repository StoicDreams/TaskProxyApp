//! The repositories a project's tests are found and run in. A project whose folder is a repository (or holds none) is
//! one, its root, as it always was. A folder holding several repositories (a team's, cloned side by side) has each of
//! them found and run on its own, from its own folder, as its tools expect (its `package.json`, its solution, its
//! `global.json`): from the folder above, .NET read none of a repository's `global.json` and Vitest found no
//! `package.json`, 2026-12-11. Only the repositories chosen on the Tests page (`REPOS_KEY`, every one until chosen)
//! are found and run. A test of a repository is named from the project's root (`opyn-ui/tests/a.test.ts`), so each
//! repository's tests are its own in the tree, their history and coverage.

use super::{Outcome, TestCase};
use std::path::{Path, PathBuf};

/// The project's data key holding the repositories chosen, by folder: none set is every one. One choice for the
/// pages that work by repository (Tests and Dependencies): the repositories worked in.
pub const REPOS_KEY: &str = "_repos";
/// Where Tests kept the choice before Dependencies shared it, read when the shared one isn't set.
const TESTS_REPOS_KEY: &str = "_testsRepos";

/// The repositories the open project at `root` works in (`scope`): those chosen, or its root when it has none to
/// choose by.
pub fn chosen(app: &crate::app::AppCtx, root: &Path) -> Vec<String> {
    let read = |key: &str| crate::shell_view::project_value(app, key).and_then(|(_, v)| v.as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect::<Vec<_>>()));
    let picked = read(REPOS_KEY).or_else(|| read(TESTS_REPOS_KEY));
    scope(&of(root), picked.as_deref())
}

/// The repositories in the project at `root` its tests can be chosen by, each by its folder from the root: none when
/// the root is a repository itself (its tests are found from it, nested ones and all) or holds none.
pub fn of(root: &Path) -> Vec<String> {
    if root.join(".git").exists() {
        return Vec::new();
    }
    let mut repos: Vec<String> = crate::services::git_controller::find_git_repos(root).into_iter().map(|r| r.replace('\\', "/")).filter(|r| !r.is_empty()).collect();
    repos.sort();
    // (A repository inside another, a submodule, is found with it)
    let outer: Vec<String> = repos.iter().filter(|r| !repos.iter().any(|o| r.starts_with(&format!("{o}/")))).cloned().collect();
    outer
}

/// The folders the project at `root`'s tests are found and run in, from its root: `""` (the root) when it has no
/// repositories to choose by, else those of `all` that `chosen` names (every one when it names none it has).
pub fn scope(all: &[String], chosen: Option<&[String]>) -> Vec<String> {
    if all.is_empty() {
        return vec![String::new()];
    }
    match chosen {
        Some(chosen) => all.iter().filter(|r| chosen.contains(r)).cloned().collect(),
        None => all.to_vec(),
    }
}

/// The folder of the repository `repo` (`""` the root's) of the project at `root`.
pub fn folder(root: &Path, repo: &str) -> PathBuf {
    if repo.is_empty() { root.to_path_buf() } else { root.join(repo) }
}

/// `path`, from the repository `repo`'s folder, from the project's root.
pub fn path(repo: &str, path: &str) -> String {
    if repo.is_empty() || path.is_empty() || Path::new(path).is_absolute() { path.to_string() } else { format!("{repo}/{path}") }
}

/// `path` from the project's root, from the repository `repo`'s folder: none when it isn't in it.
pub fn within(repo: &str, path: &str) -> Option<String> {
    if repo.is_empty() {
        return Some(path.to_string());
    }
    path.strip_prefix(&format!("{repo}/")).map(String::from)
}

/// A test listed in the repository `repo`, named from the project's root.
pub fn named(mut test: TestCase, repo: &str) -> TestCase {
    if repo.is_empty() {
        return test;
    }
    test.repo = repo.to_string();
    test.unit = path(repo, &test.unit);
    test.group = path(repo, &test.group);
    test.file = test.file.map(|f| path(repo, &f));
    test.id = TestCase::id_of(test.framework, &test.unit, &test.suite, &test.name);
    test
}

/// A test as its repository's own tools name it, from the repository's folder (`named` undone).
pub fn local(test: &TestCase) -> TestCase {
    let mut test = test.clone();
    let repo = std::mem::take(&mut test.repo);
    if repo.is_empty() {
        return test;
    }
    let strip = |text: &str| within(&repo, text).unwrap_or_else(|| text.to_string());
    test.unit = strip(&test.unit);
    test.group = strip(&test.group);
    test.file = test.file.as_deref().map(strip);
    test.id = TestCase::id_of(test.framework, &test.unit, &test.suite, &test.name);
    test
}

/// A test's id from its repository's folder (`framework|unit|path`), from the project's root.
pub fn id(repo: &str, id: &str) -> String {
    if repo.is_empty() {
        return id.to_string();
    }
    let mut parts = id.splitn(3, '|');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(framework), Some(unit), Some(rest)) => format!("{framework}|{}|{rest}", path(repo, unit)),
        _ => id.to_string(),
    }
}

/// An outcome read in the repository `repo`, from the project's root: its test's id, and the file it failed in.
pub fn outcome(mut outcome: Outcome, repo: &str) -> Outcome {
    outcome.id = id(repo, &outcome.id);
    outcome.file = outcome.file.map(|f| path(repo, &f));
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::test_runner::{Framework, Verdict};

    /// A folder holding repositories has them to choose by, the chosen ones (every one until chosen) found and run; a
    /// repository itself is one, its root.
    #[test]
    fn a_folder_of_repositories_is_chosen_from_and_a_repository_is_one() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        for repo in ["opyn-ui", "opyn-developer", "opyn-iris-server"] {
            git2::Repository::init(root.join(repo)).unwrap();
        }
        let all = of(root);
        git2::Repository::init(root.join("opyn-ui/vendor/lib")).unwrap();
        assert_eq!(all, vec!["opyn-developer", "opyn-iris-server", "opyn-ui"]);
        assert_eq!(of(root), all, "a submodule is found with its repository");
        assert_eq!(scope(&all, None), all);
        assert_eq!(scope(&all, Some(&[String::from("opyn-ui"), String::from("gone")])), vec!["opyn-ui"]);
        assert_eq!(scope(&all, Some(&[])), Vec::<String>::new());
        git2::Repository::init(root).unwrap();
        assert_eq!(of(root), Vec::<String>::new());
        assert_eq!(scope(&of(root), None), vec![String::new()]);
    }

    /// A repository's test is named from the project's root, and back again to run it there; its results too.
    #[test]
    fn a_repositorys_tests_are_named_from_the_project_and_run_from_the_repository() {
        let listed = TestCase::new(Framework::Vitest, "tests/a.test.ts", "tests/a.test.ts", vec![String::from("cart")], "adds", Some(String::from("tests/a.test.ts")), Some(3), "cart adds", Vec::new());
        let test = named(listed.clone(), "opyn-ui");
        assert_eq!((test.unit.as_str(), test.group.as_str(), test.file.as_deref(), test.repo.as_str()), ("opyn-ui/tests/a.test.ts", "opyn-ui/tests/a.test.ts", Some("opyn-ui/tests/a.test.ts"), "opyn-ui"));
        assert_eq!(test.id, TestCase::id_of(Framework::Vitest, "opyn-ui/tests/a.test.ts", &[String::from("cart")], "adds"));
        assert_eq!(local(&test), listed);
        assert_eq!(id("opyn-ui", &listed.id), test.id);
        let ran = Outcome { id: listed.id.clone(), verdict: Verdict::Failed, ms: None, message: None, file: Some(String::from("src/cart.ts")), line: Some(9) };
        let ran = outcome(ran, "opyn-ui");
        assert_eq!((ran.id.as_str(), ran.file.as_deref()), (test.id.as_str(), Some("opyn-ui/src/cart.ts")));
        // (The root's own are as they were)
        assert_eq!(named(listed.clone(), ""), listed);
        assert_eq!(within("opyn-ui", "opyn-ui/src/a.ts").as_deref(), Some("src/a.ts"));
        assert_eq!(within("opyn-ui", "opyn-developer/src/a.ts"), None);
    }
}
