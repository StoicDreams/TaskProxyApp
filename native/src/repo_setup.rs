//! Git repositories made for the demo project (recordings) and for tests, with libgit2 as the app reads them: no git
//! program is run, and neither the user's nor the system's git configuration is read for what's made (each commit is
//! signed by the `Author` given, each repository starts on `main`).

use git2::{BranchType, IndexAddOption, Oid, Repository, RepositoryInitOptions, Signature};
use std::path::Path;

/// Who commits: the demo's Sam Rivera, or a test's.
#[derive(Clone, Copy, Debug)]
pub struct Author {
    pub name: &'static str,
    pub email: &'static str,
}

/// A test's commits.
#[cfg(test)]
pub const TEST: Author = Author { name: "Test", email: "test@example.com" };

fn err(what: &str, path: &Path, err: git2::Error) -> String {
    format!("git {what} in {}: {}", path.display(), err.message())
}

fn open(dir: &Path) -> Result<Repository, String> {
    Repository::open(dir).map_err(|e| err("open", dir, e))
}

impl Author {
    fn signature(&self) -> Result<Signature<'static>, String> {
        Signature::now(self.name, self.email).map_err(|e| e.message().to_string())
    }

    /// Makes `dir` a repository on `main` with nothing committed.
    pub fn init(&self, dir: &Path) -> Result<(), String> {
        self.init_on(dir, "main")
    }

    /// Makes `dir` a repository on `branch` with nothing committed.
    pub fn init_on(&self, dir: &Path, branch: &str) -> Result<(), String> {
        RepositoryInitOptions::new().initial_head(branch).and_then(|options| Repository::init_opts(dir, options)).map(|_| ()).map_err(|e| err("init", dir, e))
    }

    /// Makes `dir` a bare repository on `main`, as a remote is.
    pub fn init_bare(&self, dir: &Path) -> Result<(), String> {
        RepositoryInitOptions::new().bare(true).initial_head("main").and_then(|options| Repository::init_opts(dir, options)).map(|_| ()).map_err(|e| err("init --bare", dir, e))
    }

    /// Stages everything in `dir`, as `git add -A`: new, changed and removed files, leaving out what's ignored.
    pub fn add_all(&self, dir: &Path) -> Result<(), String> {
        let repo = open(dir)?;
        let mut index = repo.index().map_err(|e| err("add", dir, e))?;
        index.add_all(["*"], IndexAddOption::DEFAULT, None).map_err(|e| err("add", dir, e))?;
        index.update_all(["*"], None).map_err(|e| err("add", dir, e))?;
        index.write().map_err(|e| err("add", dir, e))
    }

    /// Commits what's staged in `dir` as `message`, on the branch checked out.
    pub fn commit(&self, dir: &Path, message: &str) -> Result<Oid, String> {
        let repo = open(dir)?;
        let mut index = repo.index().map_err(|e| err("commit", dir, e))?;
        let tree = index.write_tree().map_err(|e| err("commit", dir, e))?;
        let tree = repo.find_tree(tree).map_err(|e| err("commit", dir, e))?;
        let parent = repo.head().ok().and_then(|head| head.peel_to_commit().ok());
        let signature = self.signature()?;
        repo.commit(Some("HEAD"), &signature, &signature, message, &tree, &parent.iter().collect::<Vec<_>>()).map_err(|e| err("commit", dir, e))
    }

    /// Stages everything in `dir` and commits it as `message`.
    pub fn commit_all(&self, dir: &Path, message: &str) -> Result<Oid, String> {
        self.add_all(dir)?;
        self.commit(dir, message)
    }

    /// Makes branch `name` at the commit checked out, without switching to it.
    pub fn branch(&self, dir: &Path, name: &str) -> Result<(), String> {
        let repo = open(dir)?;
        let head = repo.head().and_then(|head| head.peel_to_commit()).map_err(|e| err("branch", dir, e))?;
        repo.branch(name, &head, false).map(|_| ()).map_err(|e| err("branch", dir, e))
    }

    /// Makes branch `name` at the commit checked out and switches to it, keeping what's changed (`checkout -b`).
    pub fn switch_new(&self, dir: &Path, name: &str) -> Result<(), String> {
        self.branch(dir, name)?;
        open(dir)?.set_head(&format!("refs/heads/{name}")).map_err(|e| err("checkout -b", dir, e))
    }

    /// Puts every tracked file in `dir` back as committed (`checkout -- .`), leaving untracked files.
    #[cfg(test)]
    pub fn restore(&self, dir: &Path) -> Result<(), String> {
        open(dir)?.checkout_head(Some(git2::build::CheckoutBuilder::new().force())).map_err(|e| err("checkout -- .", dir, e))
    }

    /// Adds remote `name` at `url`.
    pub fn add_remote(&self, dir: &Path, name: &str, url: &str) -> Result<(), String> {
        open(dir)?.remote(name, url).map(|_| ()).map_err(|e| err("remote add", dir, e))
    }

    /// Sets `key` to `value` in `dir`'s own configuration.
    pub fn set_config(&self, dir: &Path, key: &str, value: &str) -> Result<(), String> {
        open(dir)?.config().and_then(|mut config| config.set_str(key, value)).map_err(|e| err("config", dir, e))
    }

    /// Pushes `branches` to `origin`, and with `upstream` has each follow what it was pushed to (`push -u`).
    pub fn push(&self, dir: &Path, branches: &[&str], upstream: bool) -> Result<(), String> {
        let repo = open(dir)?;
        let mut origin = repo.find_remote("origin").map_err(|e| err("push", dir, e))?;
        let specs: Vec<String> = branches.iter().map(|b| format!("refs/heads/{b}:refs/heads/{b}")).collect();
        origin.push(&specs, None).map_err(|e| err("push", dir, e))?;
        // (What was pushed, as the remote's branches are seen here)
        for branch in branches {
            let commit = repo.revparse_single(&format!("refs/heads/{branch}")).map_err(|e| err("push", dir, e))?.id();
            repo.reference(&format!("refs/remotes/origin/{branch}"), commit, true, "push").map_err(|e| err("push", dir, e))?;
            if upstream {
                repo.find_branch(branch, BranchType::Local).and_then(|mut b| b.set_upstream(Some(&format!("origin/{branch}")))).map_err(|e| err("push -u", dir, e))?;
            }
        }
        Ok(())
    }

    /// Clones `remote` (a folder) into `dir`, on `branch` (else the remote's own).
    pub fn clone(&self, remote: &str, dir: &Path, branch: Option<&str>) -> Result<(), String> {
        let mut builder = git2::build::RepoBuilder::new();
        if let Some(branch) = branch {
            builder.branch(branch).map_err(|e| err("clone", dir, e))?;
        }
        builder.clone(remote, dir).map(|_| ()).map_err(|e| err("clone", dir, e))
    }

    /// Fetches `origin`'s branches.
    pub fn fetch(&self, dir: &Path) -> Result<(), String> {
        let repo = open(dir)?;
        let mut origin = repo.find_remote("origin").map_err(|e| err("fetch", dir, e))?;
        origin.fetch(&[] as &[&str], None, None).map_err(|e| err("fetch", dir, e))
    }
}

/// The branch checked out in `dir`.
pub fn current_branch(dir: &Path) -> Result<String, String> {
    let repo = open(dir)?;
    let head = repo.find_reference("HEAD").map_err(|e| err("rev-parse", dir, e))?;
    let target = head.symbolic_target().ok().flatten().map(String::from).unwrap_or_default();
    Ok(target.strip_prefix("refs/heads/").unwrap_or(&target).to_string())
}

/// Each commit's subject in `dir`, newest first, from the commit checked out (`log --format=%s`).
#[cfg(test)]
pub fn subjects(dir: &Path) -> Vec<String> {
    let repo = open(dir).unwrap();
    let mut walk = repo.revwalk().unwrap();
    walk.push_head().unwrap();
    walk.map(|oid| repo.find_commit(oid.unwrap()).unwrap().summary().ok().flatten().unwrap_or_default().to_string()).collect()
}

/// What's changed in `dir` against what's committed, as `status --porcelain` names them (` M a.txt`, `?? new/`,
/// untracked folders as one entry).
#[cfg(test)]
pub fn changes(dir: &Path) -> Vec<String> {
    let repo = open(dir).unwrap();
    let mut options = git2::StatusOptions::new();
    options.include_untracked(true).recurse_untracked_dirs(false);
    let statuses = repo.statuses(Some(&mut options)).unwrap();
    statuses
        .iter()
        .map(|entry| {
            let s = entry.status();
            let code = if s.is_wt_new() {
                "??"
            } else if s.is_index_new() {
                "A "
            } else if s.is_index_modified() {
                "M "
            } else if s.is_wt_modified() {
                " M"
            } else if s.is_wt_deleted() {
                " D"
            } else {
                "  "
            };
            format!("{code} {}", entry.path().unwrap_or_default())
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A repository made, committed in, branched, pushed to a remote folder and fetched from, by libgit2 alone.
    #[test]
    fn a_repository_is_made_committed_branched_pushed_and_fetched_without_git() {
        let dir = tempfile::tempdir().unwrap();
        let (work, remote, other) = (dir.path().join("work"), dir.path().join("remote.git"), dir.path().join("other"));
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(work.join("a.txt"), "a\n").unwrap();
        std::fs::write(work.join(".gitignore"), "out/\n").unwrap();
        std::fs::create_dir_all(work.join("out")).unwrap();
        std::fs::write(work.join("out/left.txt"), "ignored\n").unwrap();
        TEST.init(&work).unwrap();
        TEST.commit_all(&work, "First").unwrap();
        assert_eq!(subjects(&work), ["First"]);
        assert!(changes(&work).is_empty(), "ignored files left out: {:?}", changes(&work));
        TEST.branch(&work, "kept").unwrap();
        TEST.switch_new(&work, "feature").unwrap();
        assert_eq!(current_branch(&work).unwrap(), "feature");
        std::fs::write(work.join("a.txt"), "changed\n").unwrap();
        std::fs::write(work.join("b.txt"), "b\n").unwrap();
        assert_eq!(changes(&work), [" M a.txt", "?? b.txt"]);
        TEST.restore(&work).unwrap();
        assert_eq!(std::fs::read_to_string(work.join("a.txt")).unwrap(), "a\n");
        // Pushed to a bare remote, cloned, committed on there and fetched back
        TEST.init_bare(&remote).unwrap();
        TEST.add_remote(&work, "origin", &remote.to_string_lossy()).unwrap();
        TEST.push(&work, &["main", "feature"], true).unwrap();
        TEST.clone(&remote.to_string_lossy(), &other, Some("feature")).unwrap();
        assert_eq!(current_branch(&other).unwrap(), "feature");
        std::fs::write(other.join("c.txt"), "c\n").unwrap();
        TEST.commit_all(&other, "Theirs").unwrap();
        TEST.push(&other, &["feature"], false).unwrap();
        TEST.fetch(&work).unwrap();
        let repo = Repository::open(&work).unwrap();
        let theirs = repo.find_reference("refs/remotes/origin/feature").unwrap().peel_to_commit().unwrap();
        assert_eq!(theirs.summary().unwrap(), Some("Theirs"));
        let upstream = repo.find_branch("feature", BranchType::Local).unwrap().upstream().unwrap();
        assert_eq!(upstream.name().unwrap(), "origin/feature");
        assert_eq!(theirs.author().name().ok(), Some("Test"));
    }
}
