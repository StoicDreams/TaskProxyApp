//! The Task Manager on the real computer's processes.
#![cfg(unix)]

use std::process::Command;
use taskproxy_e2e::*;

/// The process `pid` as the Task Manager lists it.
async fn listed(pid: u32) -> serde_json::Value {
    let list = taskproxy::e2e::task_manager_list(false).await.unwrap();
    list["processes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|process| process["pid"] == pid)
        .cloned()
        .unwrap_or_else(|| panic!("{pid} isn't listed"))
}

#[tokio::test]
async fn the_list_has_this_process_marked_as_task_proxy_with_its_own_numbers() {
    this_computer();
    let list = taskproxy::e2e::task_manager_list(false).await.unwrap();
    let me = listed(std::process::id()).await;
    assert_eq!(me["taskProxy"], true);
    assert!(me["memory"].as_u64().unwrap() > 0);
    assert!(list["memoryTotal"].as_u64() >= list["memoryUsed"].as_u64());
    assert!(list["cpuCount"].as_u64().unwrap() >= 1);
}

#[tokio::test]
async fn stopping_with_children_ends_the_whole_tree_and_never_this_process() {
    this_computer();
    let mut child = Command::new("sh").args(["-c", "sleep 60 & echo $!; sleep 60; wait"]).stdout(std::process::Stdio::piped()).spawn().unwrap();
    let chunks = read_on_a_thread(Box::new(child.stdout.take().unwrap()));
    let text = text_until(&chunks, |text| text.contains('\n'));
    let grandchild: i32 = text.trim().parse().unwrap();
    let pid = child.id();
    let started = listed(pid).await["started"].as_u64().unwrap();
    let me = listed(std::process::id()).await["started"].as_u64().unwrap();
    assert!(taskproxy::e2e::task_manager_stop(pid, started + 1, true, false).await.unwrap_err().contains("already ended"));
    assert!(
        taskproxy::e2e::task_manager_stop(std::process::id(), me, false, true)
            .await
            .unwrap_err()
            .contains("Task Proxy runs in that process")
    );
    let message = taskproxy::e2e::task_manager_stop(pid, started, true, false).await.unwrap();
    assert!(message.contains("it started"), "{}", message);
    child.wait().unwrap();
    wait_for_end(grandchild);
}

#[tokio::test]
async fn force_close_ends_a_process_that_ignores_being_asked() {
    this_computer();
    // (Its loop ends by itself after two minutes, so a test failing before it's closed leaves nothing running for good)
    let mut child = Command::new("sh").args(["-c", "trap '' TERM; echo ready; i=0; while [ $i -lt 120 ]; do sleep 1; i=$((i + 1)); done"]).stdout(std::process::Stdio::piped()).spawn().unwrap();
    let chunks = read_on_a_thread(Box::new(child.stdout.take().unwrap()));
    text_until(&chunks, |text| text.contains("ready"));
    let pid = child.id();
    let started = listed(pid).await["started"].as_u64().unwrap();
    taskproxy::e2e::task_manager_stop(pid, started, false, false).await.unwrap();
    assert!(child.try_wait().unwrap().is_none(), "it ignored SIGTERM");
    let message = taskproxy::e2e::task_manager_stop(pid, started, true, true).await.unwrap();
    assert!(message.starts_with("Closed ") && message.contains(&format!("({})", pid)), "{}", message);
    child.wait().unwrap();
}
