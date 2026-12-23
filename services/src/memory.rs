//! Gives memory the app is done with back to the computer. On Linux, the C library keeps what a thread freed for that
//! thread to use again, and work here runs on many threads for a moment each: a search or a project's scan left
//! hundreds of megabytes held that nothing used (2026-12-22: 0.8 GB of the 1.2 GB an app left open for days had).

/// How much more than was left the last time is worth giving back.
#[cfg(any(all(target_os = "linux", target_env = "gnu"), test))]
const WORTH_IT: usize = 64 * 1024 * 1024;

/// Whether `now` bytes held are enough more than the `left` after the last time to look for what can be given back.
#[cfg(any(all(target_os = "linux", target_env = "gnu"), test))]
fn worth_it(now: usize, left: usize) -> bool {
    now >= left.saturating_add(WORTH_IT)
}

/// The bytes of memory a process holds that aren't files', from its `/proc/self/status`.
#[cfg(any(all(target_os = "linux", target_env = "gnu"), test))]
fn held(status: &str) -> Option<usize> {
    let line = status.lines().find_map(|line| line.strip_prefix("RssAnon:"))?;
    line.trim().strip_suffix("kB")?.trim().parse::<usize>().ok().map(|kb| kb * 1024)
}

/// Looks once a minute, on a thread of its own, for as long as the app runs, and gives back what's held and not used
/// when there's more held than before. Nothing on systems whose C library does so itself.
pub fn give_back_unused() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        let looking = std::thread::Builder::new().name(String::from("give-back-memory")).spawn(|| {
            let now = || std::fs::read_to_string("/proc/self/status").ok().as_deref().and_then(held);
            let mut left = 0;
            loop {
                std::thread::sleep(std::time::Duration::from_secs(60));
                let Some(holding) = now() else { return };
                if worth_it(holding, left) {
                    // SAFETY: may be called at any time from any thread; it takes the allocator's own locks
                    unsafe { libc::malloc_trim(0) };
                    left = now().unwrap_or(holding);
                } else {
                    left = left.min(holding);
                }
            }
        });
        if let Err(err) = looking {
            eprintln!("Memory not used can't be given back while the app runs: {err}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whats_held_is_read_and_looked_at_only_once_it_has_grown() {
        assert_eq!(held("Name:\tapp\nVmRSS:\t  900 kB\nRssAnon:\t  131072 kB\nRssFile:\t 5 kB\n"), Some(128 * 1024 * 1024));
        assert_eq!(held("Name:\tapp\n"), None);
        assert!(worth_it(128 * 1024 * 1024, 0));
        assert!(worth_it(200 * 1024 * 1024, 136 * 1024 * 1024));
        assert!(!worth_it(199 * 1024 * 1024, 136 * 1024 * 1024));
    }
}
