//! Scripts' priority and CPU threads, set on real processes.
#![cfg(target_os = "linux")]

use std::time::{Duration, Instant};
use taskproxy_e2e::*;

/// A Linux process's nice value, scheduling class, and the CPUs it may run on.
fn limits_of(pid: u32) -> (i32, i32, Vec<usize>) {
    // SAFETY: getpriority, sched_getscheduler and sched_getaffinity only write the zeroed set passed with its size.
    unsafe {
        let nice = libc::getpriority(libc::PRIO_PROCESS, pid as libc::id_t);
        let class = libc::sched_getscheduler(pid as libc::pid_t);
        let mut set: libc::cpu_set_t = std::mem::zeroed();
        libc::sched_getaffinity(pid as libc::pid_t, std::mem::size_of::<libc::cpu_set_t>(), &mut set);
        let cpus = (0..libc::CPU_SETSIZE as usize).filter(|&cpu| libc::CPU_ISSET(cpu, &set)).collect();
        (nice, class, cpus)
    }
}

#[test]
fn a_limited_script_and_what_it_starts_afterwards_keep_to_its_threads_and_priority() {
    this_computer();
    let allowed = taskproxy::e2e::allowed_cpus();
    let threads = if allowed.len() > 1 { 1 } else { 0 };
    let expected: Vec<usize> = if threads == 0 { allowed.clone() } else { allowed[..threads].to_vec() };
    // The shell starts its second sleep once told to, after the limits are set, as a script starts its tools. The
    // true after it keeps the shell from running that sleep in its own place.
    let mut script = std::process::Command::new("sh")
        .args(["-c", "read go; sleep 5; true"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    taskproxy::e2e::limit_process(script.id(), true, threads).unwrap();
    let (nice, class, cpus) = limits_of(script.id());
    assert_eq!((nice, cpus), (19, expected.clone()));
    assert!(class == libc::SCHED_IDLE || class == libc::SCHED_OTHER);
    use std::io::Write;
    script.stdin.take().unwrap().write_all(b"go\n").unwrap();
    let start = Instant::now();
    let started_after = loop {
        let found = std::fs::read_to_string(format!("/proc/{0}/task/{0}/children", script.id()))
            .ok()
            .and_then(|list| list.split_whitespace().next().and_then(|pid| pid.parse::<u32>().ok()));
        if let Some(pid) = found {
            break pid;
        }
        assert!(start.elapsed() < GUARD, "the script didn't start its sleep");
        std::thread::sleep(Duration::from_millis(20));
    };
    let (child_nice, _, child_cpus) = limits_of(started_after);
    assert_eq!((child_nice, child_cpus), (19, expected));
    let _ = script.kill();
    let _ = script.wait();
}

#[test]
fn normal_with_every_thread_leaves_a_script_as_it_started() {
    this_computer();
    let mut script = std::process::Command::new("sleep").arg("5").spawn().unwrap();
    taskproxy::e2e::limit_process(script.id(), false, 0).unwrap();
    let (nice, _, cpus) = limits_of(script.id());
    assert_eq!((nice, cpus), (limits_of(std::process::id()).0, taskproxy::e2e::allowed_cpus()));
    let _ = script.kill();
    let _ = script.wait();
}
