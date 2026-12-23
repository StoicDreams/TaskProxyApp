//! The project's search: each place searched, its options, and secrets never found.

use super::*;

fn commit(repo: &git2::Repository) {
    let sig = git2::Signature::now("Test", "test@example.com").unwrap();
    let mut index = repo.index().unwrap();
    index.add_all(["*"].iter(), git2::IndexAddOption::DEFAULT, None).unwrap();
    index.write().unwrap();
    let tree = repo.find_tree(index.write_tree().unwrap()).unwrap();
    let parents: Vec<git2::Commit> = repo.head().ok().and_then(|h| h.peel_to_commit().ok()).into_iter().collect();
    let parents: Vec<&git2::Commit> = parents.iter().collect();
    repo.commit(Some("HEAD"), &sig, &sig, "x", &tree, &parents).unwrap();
}

/// A project with two pages, two files and a pending change, each saying "deploy".
fn project() -> (tempfile::TempDir, std::path::PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
    std::fs::create_dir_all(root.join("src")).unwrap();
    std::fs::write(root.join(".taskproxy/pages/p1.md"), "---\ntitle: \"Deploying\"\n---\n\nIntro.\n\n<!-- segment -->\n\nRun deploy.ps1 to Deploy.\n").unwrap();
    std::fs::write(root.join(".taskproxy/pages/p2.md"), "---\ntitle: \"Notes\"\n---\n\nNothing about it.\n\n<!-- segment -->\n\nA deploy note.\n").unwrap();
    std::fs::write(root.join("src/main.rs"), "fn deploy() {}\n").unwrap();
    std::fs::write(root.join("README.md"), "deployment guide\nkey: tok-secret-123\n").unwrap();
    let repo = git2::Repository::init(&root).unwrap();
    commit(&repo);
    std::fs::write(root.join("src/main.rs"), "fn deploy() {}\nfn deploy_again() {}\n").unwrap();
    (dir, root)
}

fn ask(text: &str, scopes: &[&str]) -> Ask {
    Ask { text: text.to_string(), scopes: scopes.iter().map(|s| s.to_string()).collect(), page: Some(String::from("p1")), file: Some(String::from("src/main.rs")), ..Default::default() }
}

fn labels(found: &Value) -> Vec<(String, String, usize)> {
    found["groups"].as_array().unwrap().iter().map(|g| (g["scope"].as_str().unwrap().to_string(), g["label"].as_str().unwrap().to_string(), g["matches"].as_array().unwrap().len())).collect()
}

/// Each place finds what's in it and nothing outside it.
#[test]
fn each_place_finds_its_own() {
    let (_dir, root) = project();
    let s = |scopes: &[&str]| labels(&search(&root, &ask("deploy", scopes), None, &[]).unwrap());
    assert_eq!(s(&["page"]), vec![(String::from("page"), String::from("This Page"), 3)], "case aside, its front matter's title too: Deploying, deploy, Deploy");
    assert_eq!(s(&["pages"]), vec![(String::from("page"), String::from("Deploying"), 3), (String::from("page"), String::from("Notes"), 1)]);
    assert_eq!(s(&["page", "pages"]), vec![(String::from("page"), String::from("This Page"), 3), (String::from("page"), String::from("Notes"), 1)], "the page shown once");
    assert_eq!(s(&["file"]), vec![(String::from("file"), String::from("This File"), 2)]);
    let files = s(&["files"]);
    assert!(files.iter().any(|g| g.1 == "README.md") && files.iter().any(|g| g.1 == "src/main.rs") && !files.iter().any(|g| g.1.starts_with(".git/")), "{files:?}");
    assert!(s(&["pages", "files"]).iter().all(|g| !g.1.starts_with(".taskproxy/pages/")), "a page found once, as a page");
    assert!(s(&["files"]).iter().any(|g| g.1.starts_with(".taskproxy/pages/")), "without All Pages, its file is a file");
    assert_eq!(s(&["changes"]), vec![(String::from("changes"), String::from("src/main.rs"), 1)], "only the changed line");
    let change = &search(&root, &ask("deploy", &["changes"]), None, &[]).unwrap()["groups"][0]["matches"][0];
    assert_eq!((change["line"].as_u64(), change["text"].as_str()), (Some(1), Some("deploy")));
}

/// A page's match says its segment; Match Case, Whole Word and Pattern; include and exclude patterns.
#[test]
fn options_and_patterns_narrow_it() {
    let (_dir, root) = project();
    let found = search(&root, &ask("Deploy", &["page"]), None, &[]).unwrap();
    let matches = found["groups"][0]["matches"].as_array().unwrap();
    assert_eq!((matches[0]["segment"].as_u64(), matches[2]["segment"].as_u64()), (Some(0), Some(1)), "the title in the first, the step in the second");
    let case = Ask { case_sensitive: true, ..ask("Deploy", &["page"]) };
    assert_eq!(labels(&search(&root, &case, None, &[]).unwrap())[0].2, 2, "Deploying and Deploy, not deploy");
    let word = Ask { whole_word: true, ..ask("deploy", &["files"]) };
    assert!(!labels(&search(&root, &word, None, &[]).unwrap()).iter().any(|g| g.1 == "README.md"), "deployment isn't the word");
    let pattern = Ask { regex: true, ..ask("deploy_\\w+", &["files"]) };
    assert_eq!(labels(&search(&root, &pattern, None, &[]).unwrap()), vec![(String::from("files"), String::from("src/main.rs"), 1)]);
    assert!(search(&root, &Ask { regex: true, ..ask("(", &["files"]) }, None, &[]).is_err());
    let only = Ask { include: String::from("src/**"), ..ask("deploy", &["files"]) };
    assert_eq!(labels(&search(&root, &only, None, &[]).unwrap()).len(), 1);
    let without = Ask { exclude: String::from("*.md"), ..ask("deploy", &["files"]) };
    assert!(!labels(&search(&root, &without, None, &[]).unwrap()).iter().any(|g| g.1.ends_with(".md")));
}

/// A secret value is never found, nor shown around another match.
#[test]
fn secrets_are_never_found() {
    let (_dir, root) = project();
    let secrets = vec![String::from("tok-secret-123")];
    assert!(labels(&search(&root, &ask("tok-secret", &["files"]), None, &secrets).unwrap()).is_empty());
    let around = search(&root, &ask("key", &["files"]), None, &secrets).unwrap();
    assert!(!around.to_string().contains("tok-secret-123"), "{around}");
    assert_eq!(search(&root, &ask("", &["files"]), None, &[]).unwrap()["groups"], json!([]));
}

/// Pages are searched inside the project only: a pages folder that's a link out of it finds nothing there.
#[cfg(unix)]
#[test]
fn pages_through_a_link_out_of_the_project_are_never_searched() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    let outside = dir.path().join("notes");
    std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("private.md"), "deploy keys are kept here\n").unwrap();
    std::os::unix::fs::symlink(&outside, root.join(".taskproxy/pages")).unwrap();
    let all = Ask { page: Some(String::from("private")), ..ask("deploy", &["page", "pages"]) };
    assert_eq!(search(&root, &all, None, &[]).unwrap()["groups"], json!([]));
}

/// A page's matches are each placed in their segment, counted once down the page (counted again from the top for each
/// match, a long page of many matches took time by its lines times its matches).
#[test]
fn a_pages_matches_are_placed_in_their_segments_reading_it_once() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("repo");
    std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
    let many = 1_500;
    let mut text = String::from("---\ntitle: \"Long\"\n---\n\n");
    for n in 0..many {
        text.push_str(&format!("deploy {n}\n\n<!-- segment -->\n\n"));
    }
    std::fs::write(root.join(".taskproxy/pages/long.md"), &text).unwrap();
    let found = search(&root, &Ask { page: Some(String::from("long")), ..ask("deploy", &["page"]) }, None, &[]).unwrap();
    let matches = found["groups"][0]["matches"].as_array().unwrap();
    assert_eq!(matches.len(), many);
    for (n, m) in matches.iter().enumerate() {
        assert_eq!(m["segment"], json!(n), "match {n}");
        assert_eq!(m["segment"], json!(segment_of(&text, m["line"].as_u64().unwrap() as usize)));
    }
    // (The check above reads it per match; the search itself must not have)
    SEGMENT_LINES_READ.with(|read| read.set(0));
    let again = search(&root, &Ask { page: Some(String::from("long")), ..ask("deploy", &["page"]) }, None, &[]).unwrap();
    assert_eq!(again, found);
    assert!(SEGMENT_LINES_READ.with(|read| read.get()) <= text.lines().count(), "the page is read once to place its matches");
}

/// A search whose asker asked again since is given up, and one of another asker, or of none, is not.
#[test]
fn a_newer_search_ends_the_one_before_it() {
    let (dir, root) = project();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let run = |asker: &str, number: u64| search_unless(&root, &ask("deploy", &["files"]), None, &[], || superseded(&app, asker, number));
    let first = begin(&app, "window");
    assert!(run("window", first).is_ok());
    let second = begin(&app, "window");
    assert!(run("window", first).unwrap_err().contains("newer search"));
    begin(&app, "other");
    assert!(run("window", second).is_ok());
    let any = begin(&app, "");
    begin(&app, "");
    assert!(run("", any).is_ok());
}
