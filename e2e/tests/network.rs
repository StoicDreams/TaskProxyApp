//! This computer's network addresses, and GitHub's and GitLab's CI answers.

use taskproxy_e2e::this_computer;

#[test]
fn this_computer_has_an_address_to_offer() {
    this_computer();
    let addresses = taskproxy::e2e::local_addresses();
    assert!(!addresses.is_empty(), "no network interface with an address");
    assert!(addresses.iter().all(|addr| !addr.is_loopback()));
}

#[tokio::test]
async fn github_answers_for_this_repos_pushed_commit() {
    this_computer();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let (commit, status) = taskproxy::e2e::github_ci_of(root).await.unwrap();
    assert!(status.is_some(), "GitHub returned no runs for {commit}");
}

#[tokio::test]
async fn gitlab_answers_for_a_public_projects_commit() {
    this_computer();
    let status = taskproxy::e2e::gitlab_ci_of_a_public_project().await.unwrap();
    assert!(status.is_some(), "GitLab returned no pipelines");
}
