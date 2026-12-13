//! A project's own files that a screen reads whole and saves whole (`.taskproxy/parts.json`, `setup.json`, the logs'
//! `sources.json`...). A screen keeps the copy it read for as long as it's open, while git, another screen, another
//! computer or an agent can change the file meanwhile, so each read answers with the hash of the bytes read (`hash`),
//! the screen sends it back as `base` with its save, and a save whose base is no longer the file's is refused with
//! `CONFLICT` rather than writing over the newer file. The screen then asks: Reload (read the file again, its own
//! changes lost) or Save Anyway (`force`).

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::Path;
use std::sync::Mutex;

/// The hash of a file that isn't there.
pub const NO_FILE: &str = "none";

/// How a refused save's error starts, for a screen to tell it from other errors (`is_conflict`).
pub const CONFLICT: &str = "Changed on disk:";

/// Checking a file's hash and writing it happen under this lock, so two saves can't both pass the check.
static SAVING: Mutex<()> = Mutex::new(());

/// What a read answers: the file's value (its fields at the top) and the hash of the bytes it was read from.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Read<T> {
    #[serde(flatten)]
    pub value: T,
    pub hash: String,
}

/// The base a save is sent with: the hash the screen read, and whether to write over a newer file (`force`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Base {
    pub hash: String,
    pub force: bool,
}

impl Base {
    pub fn new(hash: impl Into<String>, force: bool) -> Self {
        Self { hash: hash.into(), force }
    }

    /// Written whatever the file holds now: for what the person chose to write over, and saves made here, not from
    /// a screen's copy.
    pub fn unchecked() -> Self {
        Self { hash: String::new(), force: true }
    }
}

/// Whether `error` is a save refused because the file changed since it was read.
pub fn is_conflict(error: &str) -> bool {
    error.starts_with(CONFLICT)
}

/// The hash of `bytes`, as every read and save gives it.
pub fn hash_of(bytes: &[u8]) -> String {
    super::explorer::hash_of(bytes)
}

/// The file's bytes (None when it isn't there) and their hash, read once.
pub(crate) fn read_bytes(file: &Path) -> std::io::Result<(Option<Vec<u8>>, String)> {
    match std::fs::read(file) {
        Ok(bytes) => {
            let hash = hash_of(&bytes);
            Ok((Some(bytes), hash))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok((None, NO_FILE.to_string())),
        Err(err) => Err(err),
    }
}

/// The project file `name` (from `root`) read as JSON with the hash of what was read; none there: the default. Only
/// the project's own file: one that's a link out of the project (a repository can bring one to anywhere) is refused,
/// never read.
pub(crate) fn read_json<T: DeserializeOwned + Default>(root: &Path, name: &str) -> Result<(T, String), String> {
    let file = root.join(name);
    if crate::common::ensure_inside_root(root, &file).is_err() {
        return Err(format!("{name} leads outside the project, so it isn't read."));
    }
    let (bytes, hash) = read_bytes(&file).map_err(|err| format!("{name} can't be read: {err}"))?;
    let value = match bytes {
        Some(bytes) => serde_json::from_slice(&bytes).map_err(|err| format!("{name} can't be read: {err}"))?,
        None => T::default(),
    };
    Ok((value, hash))
}

/// Writes `value` as the project file `name` (from `root`, never through a link out of the project), unless the file
/// changed since the screen read it (its hash isn't `base.hash`) and `base.force` isn't set. The new hash.
pub(crate) fn save_json<T: Serialize>(root: &Path, name: &str, value: &T, base: &Base) -> Result<String, String> {
    let text = serde_json::to_string_pretty(value).map_err(|err| err.to_string())? + "\n";
    save_bytes(root, name, text.as_bytes(), base)
}

/// Writes `bytes` as the project file `name`, as `save_json` does.
pub(crate) fn save_bytes(root: &Path, name: &str, bytes: &[u8], base: &Base) -> Result<String, String> {
    let file = root.join(name);
    if crate::common::ensure_inside_root(root, &file).is_err() {
        return Err(format!("{name} can't be saved: it leads outside the project"));
    }
    let _saving = SAVING.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !base.force {
        let (_, now) = read_bytes(&file).map_err(|err| format!("{name} can't be read: {err}"))?;
        if now != base.hash {
            return Err(conflict(name));
        }
    }
    crate::common::write_in_project(root, &file, bytes).map_err(|err| format!("{name} can't be saved: {err}"))?;
    Ok(hash_of(bytes))
}

/// The project's file holding the team's ticket format (where a commit message names a ticket: the Git Controller's
/// tickets).
pub const TICKETS_FILE: &str = ".taskproxy/tickets.json";

/// The open project's ticket format as its file has it (none: `{}`), with the file's hash, which a save is sent with.
pub fn ticket_format(app: &crate::app::AppCtx) -> Result<Read<serde_json::Value>, String> {
    let (value, hash): (serde_json::Value, String) = read_json(&super::logs::root(app)?, TICKETS_FILE)?;
    let value = if value.is_object() { value } else { serde_json::json!({}) };
    Ok(Read { value: serde_json::json!({ "format": value }), hash })
}

/// Saves the open project's ticket format (an object), unless the file changed since `base` was read. The new hash.
pub fn ticket_format_save(app: &crate::app::AppCtx, format: serde_json::Value, base: &Base) -> Result<String, String> {
    if !format.is_object() {
        return Err(String::from("The ticket format is an object of its settings."));
    }
    save_json(&super::logs::root(app)?, TICKETS_FILE, &format, base)
}

/// The refusal for `name`.
pub fn conflict(name: &str) -> String {
    format!("{CONFLICT} {name} changed since it was read (by git, another screen or another computer). Reload it to see the change, or Save Anyway to write over it.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
    struct List {
        items: Vec<String>,
    }

    const NAME: &str = ".taskproxy/list.json";

    #[test]
    fn a_missing_file_reads_as_the_default_with_the_no_file_hash() {
        let dir = tempfile::tempdir().unwrap();
        let (list, hash) = read_json::<List>(dir.path(), NAME).unwrap();
        assert_eq!((list, hash.as_str()), (List::default(), NO_FILE));
    }

    #[test]
    fn a_save_from_an_older_read_is_refused_and_the_newer_file_kept() {
        let dir = tempfile::tempdir().unwrap();
        let first = save_json(dir.path(), NAME, &List { items: vec![String::from("a")] }, &Base::new(NO_FILE, false)).unwrap();
        let (read, hash) = read_json::<List>(dir.path(), NAME).unwrap();
        assert_eq!((read.items.len(), hash.as_str()), (1, first.as_str()));
        // (Someone else's save lands in between)
        std::fs::write(dir.path().join(NAME), "{\"items\":[\"theirs\"]}\n").unwrap();
        let err = save_json(dir.path(), NAME, &List { items: vec![String::from("mine")] }, &Base::new(&first, false)).unwrap_err();
        assert!(is_conflict(&err), "{err}");
        assert_eq!(std::fs::read_to_string(dir.path().join(NAME)).unwrap(), "{\"items\":[\"theirs\"]}\n");
        // (Saved Anyway it's written over, and the new hash given)
        let forced = save_json(dir.path(), NAME, &List { items: vec![String::from("mine")] }, &Base::new(&first, true)).unwrap();
        assert_eq!(read_json::<List>(dir.path(), NAME).unwrap(), (List { items: vec![String::from("mine")] }, forced));
    }

    #[test]
    fn a_new_file_is_refused_when_one_appeared_since() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join(".taskproxy")).unwrap();
        std::fs::write(dir.path().join(NAME), "{}").unwrap();
        assert!(is_conflict(&save_json(dir.path(), NAME, &List::default(), &Base::new(NO_FILE, false)).unwrap_err()));
    }

    /// Each command saving a whole project file a screen read: a save from a read older than the file on disk is
    /// refused and leaves the file as it was; one from the file as it is now is saved and answers the new hash.
    #[tokio::test]
    async fn every_whole_file_save_is_refused_over_a_newer_file_and_answers_its_new_hash() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/logs")).unwrap();
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path = root.to_string_lossy().into_owned();
        let call = |name: &'static str, args: serde_json::Value| {
            let app = app.clone();
            async move { crate::commands::from_window(&app, "taskproxy", name, crate::commands::Args::new(args).unwrap()).await }
        };
        let saves = [
            ("parts_list", "parts_save", ".taskproxy/parts.json", serde_json::json!({ "parts": { "parts": [{ "id": "web", "name": "Web" }] } })),
            ("setup_list", "setup_save", ".taskproxy/setup.json", serde_json::json!({ "setup": { "requirements": [{ "tool": "node" }] } })),
            ("logs_settings", "logs_save_settings", ".taskproxy/logs/sources.json", serde_json::json!({ "settings": { "sources": [] } })),
            ("logs_formats", "logs_save_formats", ".taskproxy/logs/formats.json", serde_json::json!({ "formats": [] })),
            ("logs_reports", "logs_save_reports", ".taskproxy/logs/reports.json", serde_json::json!({ "reports": { "reports": [{ "name": "Errors" }] } })),
            ("triggers_status", "triggers_save", ".taskproxy/triggers.json", serde_json::json!({ "triggers": { "triggers": [] } })),
            ("project_services", "project_services_save", ".taskproxy/services.json", serde_json::json!({ "services": { "services": [] } })),
            ("servers_list", "servers_save", ".taskproxy/servers.json", serde_json::json!({ "servers": { "servers": [] } })),
            ("databases_list", "databases_save", ".taskproxy/databases.json", serde_json::json!({ "databases": { "connections": [] } })),
            ("tickets_format", "tickets_format_save", TICKETS_FILE, serde_json::json!({ "format": { "place": "end" } })),
        ];
        for (read, save, file, mut args) in saves {
            let file = root.join(file);
            std::fs::write(&file, "{}\n").unwrap();
            let then = call(read, serde_json::json!({})).await.expect(read)["hash"].as_str().unwrap().to_string();
            assert_eq!(then, hash_of(b"{}\n"), "{read}");
            // (A pull changes it meanwhile)
            std::fs::write(&file, "{ }\n").unwrap();
            args["base"] = serde_json::json!(then);
            let refused = call(save, args.clone()).await.expect_err(save);
            assert!(is_conflict(&refused), "{save}: {refused}");
            assert_eq!(std::fs::read_to_string(&file).unwrap(), "{ }\n", "{save} wrote over the newer file");
            let now = call(read, serde_json::json!({})).await.expect(read)["hash"].as_str().unwrap().to_string();
            args["base"] = serde_json::json!(now);
            let saved = call(save, args).await.expect(save);
            assert_eq!(saved.as_str(), Some(hash_of(&std::fs::read(&file).unwrap()).as_str()), "{save} answers the new hash");
        }
    }

    /// An agent's file is saved over only as it was read; a new one never over one made meanwhile.
    #[tokio::test]
    async fn an_agent_is_saved_only_over_its_file_as_read() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(root.join(".taskproxy/agents")).unwrap();
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path = root.to_string_lossy().into_owned();
        let call = |name: &'static str, args: serde_json::Value| {
            let app = app.clone();
            async move { crate::commands::from_window(&app, "taskproxy", name, crate::commands::Args::new(args).unwrap()).await }
        };
        let file = root.join(".taskproxy/agents/tidy.json");
        std::fs::write(&file, "{\"name\":\"Tidy\",\"instructions\":\"Tidy up.\"}\n").unwrap();
        let then = call("agents_list", serde_json::json!({})).await.unwrap()["hashes"]["tidy"].as_str().unwrap().to_string();
        let theirs = "{\"name\":\"Tidy\",\"instructions\":\"Theirs.\"}\n";
        std::fs::write(&file, theirs).unwrap();
        let agent = serde_json::json!({ "name": "Tidy", "instructions": "Mine." });
        let refused = call("agents_save", serde_json::json!({ "agent": agent, "id": "tidy", "base": then })).await.unwrap_err();
        assert!(is_conflict(&refused), "{refused}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), theirs);
        let now = call("agents_list", serde_json::json!({})).await.unwrap()["hashes"]["tidy"].as_str().unwrap().to_string();
        let saved = call("agents_save", serde_json::json!({ "agent": agent, "id": "tidy", "base": now })).await.unwrap();
        assert_eq!((saved["id"].as_str(), saved["hash"].as_str()), (Some("tidy"), Some(hash_of(&std::fs::read(&file).unwrap()).as_str())));
    }

    #[test]
    fn a_read_answers_with_its_fields_and_hash_together() {
        let read = Read { value: List { items: vec![String::from("a")] }, hash: String::from("h") };
        assert_eq!(serde_json::to_value(&read).unwrap(), serde_json::json!({ "items": ["a"], "hash": "h" }));
    }
}
