//! The system's file events, as file triggers follow them: a file written in a watched folder, or in a folder made in
//! it, is said to have changed.

use std::time::{Duration, Instant};
use taskproxy::os::{FileChanges, Os};
use taskproxy_e2e::this_computer;

/// What the watch says changed, gathered until `done` (rescans counted as everything), for up to ten seconds.
fn gathered(watch: &mut dyn taskproxy::os::FileWatch, done: impl Fn(&[std::path::PathBuf]) -> bool) -> Vec<std::path::PathBuf> {
    let started = Instant::now();
    let mut seen = Vec::new();
    while !done(&seen) {
        assert!(started.elapsed() < Duration::from_secs(10), "the system never said: {seen:?}");
        match watch.take() {
            FileChanges::Paths(paths) => seen.extend(paths),
            FileChanges::Rescan => panic!("the system asked for everything to be read again"),
        }
        std::thread::yield_now();
    }
    seen
}

#[test]
fn files_written_in_a_watched_folder_are_said_to_change() {
    let os = this_computer();
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let mut watch = os.watch_files(&root).expect("this computer's file events can't be watched");
    std::fs::write(root.join("a.scss"), "a").unwrap();
    gathered(watch.as_mut(), |seen| seen.iter().any(|p| p.ends_with("a.scss")));
    // A folder made after watching began is watched too
    std::fs::create_dir_all(root.join("parts")).unwrap();
    gathered(watch.as_mut(), |seen| seen.iter().any(|p| p.ends_with("parts")));
    std::fs::write(root.join("parts/b.scss"), "b").unwrap();
    gathered(watch.as_mut(), |seen| seen.iter().any(|p| p.ends_with("parts/b.scss") || p.ends_with("parts")));
}
