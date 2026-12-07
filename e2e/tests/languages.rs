//! Language packs' needs and servers found and checked on the real computer.

use taskproxy_e2e::this_computer;

#[test]
fn git_is_found_on_the_path_its_check_run_and_its_version_read() {
    this_computer();
    assert!(taskproxy::e2e::need_met("git", &["--version"], Some(r"^git version \d")), "git isn't installed");
    assert!(!taskproxy::e2e::need_met("git", &["--version"], Some(r"^git version 999\.")), "too old");
    assert!(!taskproxy::e2e::need_met("no-such-program-for-task-proxy", &[], None), "missing");
    let git = taskproxy::e2e::find_program("git", &[]).expect("git on the PATH");
    assert!(git.is_file());
}
