//! Runbooks: a project's pages marked `runbook: true` in their front matter, walked through step by step when
//! something breaks, each run kept as a record in `.taskproxy/runbooks/` (committed with the project): when it
//! started and ended, each step done or not and when, the scripts it ran and how they ended, and the notes made on
//! the way, which starts the write-up after. A runbook not run for `STALE_DAYS` is flagged for a check.

use crate::app::AppCtx;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

/// Where a project keeps its runbooks' records.
pub const RECORDS: &str = ".taskproxy/runbooks";
/// A runbook not run for this long is flagged for a check.
pub const STALE_DAYS: i64 = 90;

/// Whether a page's front matter marks it a runbook.
pub fn is_runbook(fields: &[(String, String)]) -> bool {
    fields.iter().any(|(k, v)| k.eq_ignore_ascii_case("runbook") && v.trim().eq_ignore_ascii_case("true"))
}

/// A step as a run went: done (when), the scripts it ran and how each ended, and its notes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Step {
    /// What the step is: its first line.
    pub title: String,
    pub done: String,
    /// The scripts it ran: their terminals and exit codes (none while running).
    pub runs: Vec<(String, Option<i64>)>,
    pub notes: String,
}

/// A runbook's run, as kept.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Record {
    /// The page's id and title.
    pub page: String,
    pub title: String,
    pub started: String,
    pub ended: String,
    pub steps: Vec<Step>,
}

/// A record written as markdown, readable as it is in the repository: a heading per step.
pub fn record_text(r: &Record) -> String {
    let done = r.steps.iter().filter(|s| !s.done.is_empty()).count();
    let mut out = format!("---\npage: \"{}\"\n---\n\n# {}\n\nStarted {}, ended {}. {done} of {} steps done.\n", r.page, r.title.replace('"', "'"), r.started, r.ended, r.steps.len());
    for (i, s) in r.steps.iter().enumerate() {
        out.push_str(&format!("\n## {}. {}\n\n", i + 1, if s.title.is_empty() { "Step" } else { &s.title }));
        out.push_str(&if s.done.is_empty() { String::from("Not done.\n") } else { format!("Done {}.\n", s.done) });
        for (terminal, exit) in &s.runs {
            out.push_str(&match exit {
                Some(0) => format!("- Ran {terminal}: finished.\n"),
                Some(code) => format!("- Ran {terminal}: failed (exit code {code}).\n"),
                None => format!("- Ran {terminal}: still running when the run ended.\n"),
            });
        }
        if !s.notes.trim().is_empty() {
            out.push_str(&format!("\n{}\n", s.notes.trim()));
        }
    }
    out
}

/// A record's file name: the page's id, then when it started (`2026-12-07 0930`), so a page's last run sorts last.
fn record_name(page: &str, started: &str) -> String {
    let stamp: String = started.chars().map(|c| if c == ':' { '-' } else { c }).collect();
    format!("{page} {stamp}.md")
}

/// Keeps a runbook's run as a record in the open project. Its file's path from the project's folder.
pub async fn runbook_record(app: &AppCtx, record: Record) -> Result<String, String> {
    let kept = keep_record(app, &record)?;
    // (The team told, where the project's set to)
    let done = record.steps.iter().filter(|s| !s.done.is_empty()).count();
    super::team_notify::runbook_finished(app, &record.title, done, record.steps.len()).await;
    Ok(kept)
}

/// Writes a run's record into the project.
fn keep_record(app: &AppCtx, record: &Record) -> Result<String, String> {
    // (A time only, as `2026-12-08T09:30:00.000Z`: nothing in it can name another folder)
    if record.started.is_empty() || !record.started.chars().all(|c| c.is_ascii_digit() || matches!(c, '-' | ':' | 'T' | '.' | 'Z' | '+' | ' ')) {
        return Err(String::from("A record needs the time its run started."));
    }
    if record.page.is_empty() || !record.page.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err(String::from("A record needs its page's id."));
    }
    let root = super::logs::root(app)?;
    let relative = format!("{RECORDS}/{}", record_name(&record.page, &record.started));
    // (The records' folder may be a link a repository brought, leading out of the project)
    crate::common::ensure_inside_root(&root, &root.join(&relative)).map_err(|_| String::from("The project's runbooks folder leads outside the project, so the run wasn't kept."))?;
    crate::common::write_atomic(&root.join(&relative), record_text(record).as_bytes()).map_err(|err| format!("The run couldn't be kept: {err}"))?;
    Ok(relative)
}

/// The open project's runbooks: `[{id, title, lastRun, stale}]`, by title.
pub fn runbooks_list(app: &AppCtx) -> Result<Value, String> {
    let root = super::logs::root(app)?;
    Ok(Value::Array(list(&root, crate::clock::now().naive_local().date())))
}

fn list(root: &Path, today: chrono::NaiveDate) -> Vec<Value> {
    // (Only the project's own: a repository can bring the records' or the pages' folder, or a page, as a link to
    // anywhere)
    let records_dir = root.join(RECORDS);
    let records: Vec<String> = if crate::common::ensure_inside_root(root, &records_dir).is_ok() {
        std::fs::read_dir(records_dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()
    } else {
        Vec::new()
    };
    let mut out: Vec<Value> = super::page_format::page_files(root)
        .into_iter()
        .filter_map(|(id, path)| {
            let page = super::page_format::parse(&std::fs::read_to_string(path).ok()?);
            if !is_runbook(&page.fields) {
                return None;
            }
            let last = records.iter().filter(|r| r.starts_with(&format!("{id} "))).max().map(|r| r[id.len() + 1..].trim_end_matches(".md").to_string());
            let day = last.as_deref().and_then(|l| chrono::NaiveDate::parse_from_str(l.get(..10)?, "%Y-%m-%d").ok());
            let stale = day.is_none_or(|d| (today - d).num_days() > STALE_DAYS);
            Some(json!({ "id": id, "title": page.title, "lastRun": last, "stale": stale }))
        })
        .collect();
    out.sort_by_key(|p| p["title"].as_str().unwrap_or_default().to_lowercase());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A record's start time can only be a time: one naming folders (`..`) is refused, never written outside the
    /// project's records.
    #[test]
    fn a_records_time_cant_name_another_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path = root.to_string_lossy().to_string();
        let bad = Record { page: String::from("p1"), title: String::from("T"), started: String::from("x/../../../../escaped"), ..Default::default() };
        assert!(keep_record(&app, &bad).is_err());
        assert!(!dir.path().join("escaped.md").exists());
        let good = Record { started: String::from("2026-12-08T09:30:00.000Z"), ..bad };
        assert!(keep_record(&app, &good).unwrap().starts_with(".taskproxy/runbooks/p1 2026-12-08T09-30-00.000Z"));
    }

    #[cfg(unix)]
    #[test]
    fn a_record_is_never_written_through_a_link_out_of_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let root = dir.path().join("repo");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(root.join(".taskproxy")).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::os::unix::fs::symlink(&outside, root.join(RECORDS)).unwrap();
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path = root.to_string_lossy().to_string();
        let record = Record { page: String::from("p1"), started: String::from("2026-12-08T09:30:00.000Z"), ..Default::default() };
        assert!(keep_record(&app, &record).is_err());
        assert_eq!(std::fs::read_dir(&outside).unwrap().count(), 0);
    }

    #[test]
    fn a_record_reads_as_markdown_with_each_step() {
        let record = Record {
            page: String::from("abc-1"),
            title: String::from("Payments down"),
            started: String::from("2026-12-07 09:30"),
            ended: String::from("2026-12-07 09:55"),
            steps: vec![
                Step { title: String::from("Check the gateway"), done: String::from("09:35"), runs: vec![(String::from("Repo: Payments down: Check"), Some(0))], notes: String::from("Gateway answered slowly.") },
                Step { title: String::from("Restart"), done: String::new(), runs: vec![(String::from("Repo: Payments down: Restart"), Some(1))], notes: String::new() },
            ],
        };
        let text = record_text(&record);
        assert!(text.contains("1 of 2 steps done."), "{text}");
        assert!(text.contains("## 1. Check the gateway\n\nDone 09:35.\n- Ran Repo: Payments down: Check: finished.\n\nGateway answered slowly."), "{text}");
        assert!(text.contains("## 2. Restart\n\nNot done.\n- Ran Repo: Payments down: Restart: failed (exit code 1)."), "{text}");
        assert_eq!(record_name("abc-1", "2026-12-07 09:30"), "abc-1 2026-12-07 09-30.md");
        assert!(is_runbook(&[(String::from("Runbook"), String::from("true"))]) && !is_runbook(&[]));
    }

    /// Runbooks and their records are only the project's own: a pages or records folder that's a link out of it isn't
    /// read.
    #[cfg(unix)]
    #[test]
    fn runbooks_through_links_out_of_the_project_are_never_listed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("repo");
        let outside = dir.path().join("outside");
        std::fs::create_dir_all(outside.join("pages")).unwrap();
        std::fs::create_dir_all(outside.join("records")).unwrap();
        std::fs::write(outside.join("pages/p1.md"), "---\ntitle: \"Away\"\nrunbook: \"true\"\n---\n").unwrap();
        std::fs::write(outside.join("records/own 2026-12-01 09-00.md"), "").unwrap();
        std::fs::create_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::fs::write(root.join(".taskproxy/pages/own.md"), "---\ntitle: \"Own\"\nrunbook: \"true\"\n---\n").unwrap();
        std::os::unix::fs::symlink(outside.join("records"), root.join(RECORDS)).unwrap();
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let listed = list(&root, today);
        assert_eq!(listed.len(), 1);
        assert_eq!((listed[0]["id"].as_str(), listed[0]["lastRun"].as_str()), (Some("own"), None), "the linked records aren't read");
        std::fs::remove_dir_all(root.join(".taskproxy/pages")).unwrap();
        std::os::unix::fs::symlink(outside.join("pages"), root.join(".taskproxy/pages")).unwrap();
        assert!(list(&root, today).is_empty(), "the linked pages aren't read");
    }

    #[test]
    fn runbook_pages_are_listed_with_their_last_run_and_flagged_when_stale() {
        let dir = tempfile::tempdir().unwrap();
        let pages = dir.path().join(".taskproxy/pages");
        std::fs::create_dir_all(&pages).unwrap();
        std::fs::create_dir_all(dir.path().join(RECORDS)).unwrap();
        std::fs::write(pages.join("p1.md"), "---\ntitle: \"Payments down\"\nrunbook: \"true\"\n---\n\nCheck.\n").unwrap();
        std::fs::write(pages.join("p2.md"), "---\ntitle: \"Notes\"\n---\n\nNot one.\n").unwrap();
        std::fs::write(pages.join("p3.md"), "---\ntitle: \"Disk full\"\nrunbook: \"true\"\n---\n\nClear.\n").unwrap();
        std::fs::write(dir.path().join(RECORDS).join("p1 2026-11-01 09-00.md"), "").unwrap();
        std::fs::write(dir.path().join(RECORDS).join("p1 2026-12-01 09-00.md"), "").unwrap();
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 7).unwrap();
        let listed = list(dir.path(), today);
        assert_eq!(listed.len(), 2);
        assert_eq!((listed[0]["title"].as_str(), listed[0]["stale"].as_bool()), (Some("Disk full"), Some(true)));
        assert_eq!((listed[1]["lastRun"].as_str(), listed[1]["stale"].as_bool()), (Some("2026-12-01 09-00"), Some(false)));
    }
}
