//! The log of every command a remote browser sent: when, which browser, which command, and whether it worked.
//! Arguments are never logged, since they can carry values a browser set, such as a secret. The last 1000 are
//! kept, in `remote-log.enc`.

use crate::prelude::*;
use std::collections::VecDeque;
use std::sync::LazyLock;

/// Of those, the most that say who connected and what was changed, which reading never pushes out.
const KEEP_CHANGES: usize = KEEP * 4 / 5;

const FILE: &str = "remote-log.enc";
pub(crate) const KEEP: usize = 1000;
/// Errors are cut to this many characters.
const ERROR_CHARS: usize = 300;
/// A command's name is cut to this many characters: longer than any command's.
const CMD_CHARS: usize = 80;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Entry {
    pub at: u64,
    /// The browser's code, as the Settings panel shows it.
    #[serde(default)]
    pub browser: String,
    #[serde(default)]
    pub browser_name: String,
    pub cmd: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(crate) struct AuditLog {
    entries: VecDeque<Entry>,
    /// Whether there are entries not saved yet.
    #[serde(skip)]
    dirty: bool,
    /// Set when the saved log couldn't be read (and wasn't moved aside), as when the keychain didn't answer. It's
    /// never saved then, since this log would replace the one saved.
    #[serde(skip)]
    unread: bool,
}

/// Whether an entry is a command that only reads (a View one).
fn only_read(entry: &Entry) -> bool {
    READS.contains(entry.cmd.as_str())
}

/// The commands a View browser may send.
static READS: LazyLock<std::collections::HashSet<&'static str>> = LazyLock::new(|| {
    use crate::commands::{Access, COMMANDS};
    COMMANDS.iter().filter(|(_, access)| matches!(access, Access::BrowserOnly | Access::Browser(super::browsers::Level::View))).map(|(name, _)| *name).collect()
});

impl AuditLog {
    pub(crate) fn record(&mut self, mut entry: Entry) {
        if let Some(error) = &entry.error
            && error.chars().count() > ERROR_CHARS
        {
            entry.error = Some(error.chars().take(ERROR_CHARS).collect::<String>() + "…");
        }
        // (A command's name is whatever the browser sent, which needn't be a command's: megabytes of it, kept a
        // thousand times over and saved, would fill this computer's memory and disk)
        if entry.cmd.chars().count() > CMD_CHARS {
            entry.cmd = entry.cmd.chars().take(CMD_CHARS).collect::<String>() + "…";
        }
        self.entries.push_back(entry);
        // (The oldest that only read goes first: a thousand reads, a few seconds' worth, took every trace of who
        // connected and what they changed)
        while self.entries.len() > KEEP {
            let changes = self.entries.iter().filter(|kept| !only_read(kept)).count();
            let goes = self.entries.iter().position(|kept| only_read(kept) == (changes <= KEEP_CHANGES)).unwrap_or(0);
            self.entries.remove(goes);
        }
        self.dirty = true;
    }

    /// The entries, the latest first.
    pub(crate) fn latest(&self) -> Vec<Entry> {
        self.entries.iter().rev().cloned().collect()
    }

    /// The log as JSON to save, when it changed since it was last saved.
    fn take_changes(&mut self) -> Option<String> {
        if !self.dirty || self.unread {
            return None;
        }
        self.dirty = false;
        serde_json::to_string(self).ok()
    }
}

/// Reads the saved log into `log`, at startup. A log that couldn't be parsed was moved aside, so starting blank loses
/// nothing; any other failure leaves the log unread, which is never saved.
pub(crate) async fn load_into(app: &AppCtx, log: &Mutex<AuditLog>) {
    let read = load(app).await;
    let Ok(mut current) = log.lock() else {
        return;
    };
    match read {
        Ok(read) => *current = read,
        Err(err) => {
            eprintln!("{}", err);
            if !err.starts_with(crate::appdata::PRESERVED) {
                current.unread = true;
            }
        }
    }
}

pub(crate) async fn load(app: &AppCtx) -> Result<AuditLog, String> {
    let bytes = get_data_from_local_storage(app, FILE).await?;
    if bytes.is_empty() {
        return Ok(AuditLog::default());
    }
    // A log that can't be parsed is moved aside, as the other saved files are, rather than written over by the next save
    parse_or_preserve(&app_data_dir(app)?.join(FILE), &bytes)
}

/// Saves the log if it changed. Called on the autosave interval and on close, not after every command.
pub(crate) async fn save(app: &AppCtx, log: &Mutex<AuditLog>) -> Result<(), String> {
    // (Read once it's this save's turn, so a save begun earlier never lands after this one with fewer entries)
    crate::appdata::in_save_order(app, FILE, async {
        let json = log.lock().map_err(|err| err.to_string())?.take_changes();
        let Some(json) = json else {
            return Ok(());
        };
        let saved = save_json_to_local_storage("Remote log", app, json, FILE).await.map(|_| ());
        // (Not saved: still to save, so the next autosave tries again)
        if saved.is_err()
            && let Ok(mut log) = log.lock()
        {
            log.dirty = true;
        }
        saved
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(n: u64) -> Entry {
        Entry {
            at: n,
            browser: "ABC-DEF".into(),
            browser_name: "Firefox".into(),
            cmd: "get_runs".into(),
            ok: true,
            error: None,
        }
    }

    #[test]
    fn keeps_the_last_1000_the_latest_first() {
        let mut log = AuditLog::default();
        for n in 0..(KEEP as u64 + 5) {
            log.record(entry(n));
        }
        let latest = log.latest();
        assert_eq!(latest.len(), KEEP);
        assert_eq!(latest[0].at, KEEP as u64 + 4);
        assert_eq!(latest[KEEP - 1].at, 5);
    }

    /// However much a browser reads, who connected and what was changed stays, up to most of the log.
    #[test]
    fn reads_never_push_out_what_was_changed() {
        let mut log = AuditLog::default();
        log.record(Entry { cmd: "connect".into(), ..entry(1) });
        log.record(Entry { cmd: "write_project_file".into(), ..entry(2) });
        for n in 3..(KEEP as u64 * 2) {
            log.record(entry(n));
        }
        let latest = log.latest();
        assert_eq!(latest.len(), KEEP);
        assert_eq!(latest[KEEP - 1].cmd, "connect");
        assert_eq!(latest[KEEP - 2].cmd, "write_project_file");
        for n in 0..(KEEP as u64) {
            log.record(Entry { cmd: "connect".into(), ..entry(n) });
        }
        let latest = log.latest();
        assert_eq!((latest.len(), latest.iter().filter(|e| e.cmd == "connect").count()), (KEEP, KEEP_CHANGES));
    }

    /// Saving the log waits for a save of it begun before and still writing, then writes it as it is by then: the older
    /// copy, landing last, lost the entries recorded since.
    #[tokio::test]
    async fn the_log_saved_lands_after_an_older_save_with_every_entry() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let log = Arc::new(Mutex::new(AuditLog::default()));
        log.lock().unwrap().record(entry(1));
        let old = serde_json::to_string(&*log.lock().unwrap()).unwrap();
        let older = {
            let app = app.clone();
            async move { save_json_to_local_storage("Remote log", &app, old, FILE).await.map(|_| ()).unwrap() }
        };
        log.lock().unwrap().record(entry(2));
        let saved = {
            let (app, log) = (app.clone(), log.clone());
            async move { save(&app, &log).await }
        };
        crate::appdata::tests::lands_after_an_older_save(&app, FILE, older, saved).await.unwrap();
        assert_eq!(load(&app).await.unwrap().latest().len(), 2);
    }

    /// A name sent as a command's that is far longer than any command's is cut, not kept whole a thousand times.
    #[test]
    fn a_long_command_name_is_cut() {
        let mut log = AuditLog::default();
        log.record(Entry { cmd: "é".repeat(5000), ..entry(1) });
        log.record(entry(2));
        let latest = log.latest();
        assert_eq!(latest[1].cmd.chars().count(), CMD_CHARS + 1);
        assert_eq!(latest[0].cmd, "get_runs", "a command's own name is kept whole");
        assert!(crate::commands::COMMANDS.iter().all(|(name, _)| name.len() <= CMD_CHARS));
    }

    #[test]
    fn long_errors_are_cut() {
        let mut log = AuditLog::default();
        log.record(Entry {
            ok: false,
            error: Some("x".repeat(1000)),
            ..entry(1)
        });
        assert_eq!(
            log.latest()[0].error.as_ref().unwrap().chars().count(),
            ERROR_CHARS + 1
        );
    }

    #[test]
    fn a_log_saved_by_the_old_remote_access_still_reads() {
        let old = r#"{"entries":[{"at":1,"deviceId":"d1","deviceName":"Pixel","cmd":"get_runs","ok":true}]}"#;
        let read: AuditLog = serde_json::from_str(old).unwrap();
        assert_eq!(read.latest()[0].cmd, "get_runs");
        assert_eq!(read.latest()[0].browser_name, "");
    }

    /// A save that failed is tried again on the next autosave, rather than the entries counting as saved.
    #[tokio::test]
    async fn a_log_that_could_not_be_saved_is_saved_next_time() {
        let app = crate::app::AppCtx::builder().build(Err(String::from("no folder")), crate::app::tests::TestHost::default());
        let log = Mutex::new(AuditLog::default());
        log.lock().unwrap().record(entry(1));
        assert!(save(&app, &log).await.is_err());
        assert!(log.lock().unwrap().take_changes().is_some(), "still to save");
    }

    /// A saved log that can't be parsed is moved aside, not written over by the next save.
    #[tokio::test]
    async fn a_log_that_cannot_be_read_is_kept_aside() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        save_json_to_local_storage("Remote log", &app, String::from("{\"entries\": 5}"), FILE).await.unwrap();
        assert!(load(&app).await.unwrap_err().starts_with(crate::appdata::PRESERVED));
        assert!(!dir.path().join(FILE).exists());
        assert!(dir.path().join(format!("{FILE}.unreadable")).exists());
    }

    /// A saved log that couldn't be read, and wasn't moved aside, is never written over by the log kept since.
    #[tokio::test]
    async fn a_log_that_could_not_be_read_is_never_saved_over() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let saved = b"not a log this key can read".to_vec();
        std::fs::write(dir.path().join(FILE), &saved).unwrap();
        let log = Mutex::new(AuditLog::default());
        load_into(&app, &log).await;
        log.lock().unwrap().record(entry(1));
        assert!(save(&app, &log).await.is_ok());
        assert_eq!(std::fs::read(dir.path().join(FILE)).unwrap(), saved);
        assert!(!dir.path().join(format!("{FILE}.unreadable")).exists());
        assert_eq!(log.lock().unwrap().latest(), vec![entry(1)], "still shown");
    }

    #[test]
    fn saves_only_what_changed() {
        let mut log = AuditLog::default();
        assert!(log.take_changes().is_none());
        log.record(entry(1));
        let json = log.take_changes().unwrap();
        assert!(log.take_changes().is_none());
        let read: AuditLog = serde_json::from_str(&json).unwrap();
        assert_eq!(read.latest(), vec![entry(1)]);
    }
}
