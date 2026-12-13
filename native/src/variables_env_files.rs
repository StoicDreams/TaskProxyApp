//! Environments beside `.env` files and each other (a child of `variables.rs`, drawn in Manage): a project's `.env`
//! file read into an environment (its names defined as the project's variables, secrets by their names), an
//! environment saved as a `.env` file where the person chooses (never in the project, so never committed), and every
//! project variable compared across the environments: missing ones, and a secret with the same value in two.

use super::{Variables, key_of, sorted};
use fabric_ui::Ui;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A `.env` file read to import, once it's read: the project it was read from (its path), and the file's path and its
/// names and values (read off the window's thread), or why not.
type Read = Arc<Mutex<Option<(String, Result<(String, Vec<(String, String)>), String>)>>>;
/// The `.env` files found, with the project (its path) they were looked for in, once they're found.
type Found = Arc<Mutex<Option<(String, Vec<String>)>>>;

/// What's read for Manage's `.env` parts: the project's `.env` files, and a file read to import.
#[derive(Default)]
pub struct EnvFiles {
    pub files: Found,
    /// The project they were last asked for: another opened since asks again.
    asked_for: Option<String>,
    pub chosen: usize,
    pub into: usize,
    /// A file read to import, with the project it was read from.
    pub read: Read,
    pub comparing: bool,
}

/// A `.env` file's names and values, in order: `NAME=value`, `export NAME=value`, values quoted with `"` (escapes
/// read) or `'` (as written), a quoted value going on over the lines after it to the one that closes it, an unquoted
/// value ending at ` #`; blank lines and `#` comments left out. In one pass, however long or odd the file.
pub fn parse_env(text: &str) -> Vec<(String, String)> {
    let lines: Vec<&str> = text.lines().collect();
    // The first line from each on holding a `"`, and a `'`: where a value quoted and left open there ends (found
    // from the end once, so a file of lines each opening a quote isn't read again from each)
    let mut closing: Vec<[Option<usize>; 2]> = vec![[None, None]; lines.len() + 1];
    for at in (0..lines.len()).rev() {
        let after = closing[at + 1];
        closing[at] = [if lines[at].contains('"') { Some(at) } else { after[0] }, if lines[at].contains('\'') { Some(at) } else { after[1] }];
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let line = lines[at].trim();
        at += 1;
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let line = line.strip_prefix("export ").map(str::trim_start).unwrap_or(line);
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '-') {
            continue;
        }
        let mut value = value.trim().to_string();
        // (Left open on its line, a quoted value takes the lines after it up to the one closing it, when one does: a
        // key's lines were read as names, and the value cut at its first line)
        if let Some(quote) = value.chars().next().filter(|q| *q == '"' || *q == '\'')
            && !value[1..].contains(quote)
            && let Some(end) = closing[at][usize::from(quote == '\'')]
        {
            for next in &lines[at..=end] {
                value.push('\n');
                value.push_str(next);
            }
            value.truncate(value.trim_end().len());
            at = end + 1;
        }
        let value = if let Some(inner) = value.strip_prefix('"').and_then(|v| v.rfind('"').map(|end| &v[..end])) {
            unescape(inner)
        } else if let Some(inner) = value.strip_prefix('\'').and_then(|v| v.rfind('\'').map(|end| &v[..end])) {
            inner.to_string()
        } else {
            value.split(" #").next().unwrap_or_default().trim().to_string()
        };
        out.push((key.to_string(), value));
    }
    out
}

/// A double-quoted value's escapes read in one pass, left to right: `\n` a line break, `\"` a quote, `\\` a
/// backslash, any other backslash kept as written. (One replace after another read `\\n`, a backslash and an n, as a
/// line break, so a Windows path such as `C:\new` came back broken.)
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('"') => out.push('"'),
            Some('\\') => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

/// Whether a name says its value is secret (a token, key, password or the like).
pub fn looks_secret(name: &str) -> bool {
    let upper = name.to_uppercase();
    ["TOKEN", "SECRET", "PASSWORD", "PASSWD", "PWD", "KEY", "PRIVATE", "CREDENTIAL", "AUTH", "CONNECTION"].iter().any(|w| upper.contains(w))
}

/// Names and values as a `.env` file: a value with spaces, `#`, quotes or line breaks in double quotes, escaped.
pub fn write_env(rows: &[(String, String)]) -> String {
    let mut out = String::new();
    for (key, value) in rows {
        let plain = !value.is_empty() && !value.chars().any(|c| c.is_whitespace() || "#\"'\\$`".contains(c));
        if plain || value.is_empty() {
            out.push_str(&format!("{key}={value}\n"));
        } else {
            let escaped = value.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n");
            out.push_str(&format!("{key}=\"{escaped}\"\n"));
        }
    }
    out
}

/// A row of the comparison: a variable, each environment's value (None when it has none), and whether it's secret.
#[derive(Clone, Debug, PartialEq)]
pub struct Compared {
    pub key: String,
    pub values: Vec<Option<String>>,
    pub secret: bool,
}

impl Compared {
    /// What's worth a look: missing in some environment, or a secret the same in two.
    pub fn problems(&self, names: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        let missing: Vec<&str> = names.iter().zip(&self.values).filter(|(_, v)| v.is_none()).map(|(n, _)| n.as_str()).collect();
        if !missing.is_empty() && missing.len() < names.len() {
            out.push(format!("missing in {}", missing.join(", ")));
        }
        if self.secret {
            for (i, a) in self.values.iter().enumerate() {
                for (j, b) in self.values.iter().enumerate().skip(i + 1) {
                    if a.is_some() && a == b {
                        out.push(format!("the same in {} and {}", names[i], names[j]));
                    }
                }
            }
        }
        out
    }
}

/// Every project variable (`definitions`) across `environments`, the active one's from the project's values now.
pub fn compare(definitions: &[String], environments: &[Value], active: &str, now: &HashMap<String, String>) -> Vec<Compared> {
    sorted(definitions.to_vec())
        .iter()
        .map(|d| {
            let key = key_of(d).to_string();
            let secret = d.split('|').nth(1).is_some_and(|t| t.trim() == "secret");
            let values = environments
                .iter()
                .map(|e| {
                    let own = if e["name"] == active { now.get(&key).cloned() } else { e["variables"][key.as_str()].as_str().map(String::from) };
                    own.filter(|v| !v.is_empty())
                })
                .collect();
            Compared { key, values, secret }
        })
        .collect()
}

impl Variables {
    /// Manage's `.env` parts and the comparison.
    pub(super) fn env_files_ui(&mut self, ui: &mut Ui) {
        let (environments, active) = self.environments();
        let names: Vec<String> = environments.iter().filter_map(|e| e["name"].as_str().map(String::from)).collect();
        let project = taskproxy::shell_view::open_project_path(&self.app).unwrap_or_default();
        // A file read to import: into the environment chosen, in the project it was read from (2026-12-10: one opened
        // while it was read got its names and values)
        if let Some((read_from, read)) = self.env_files.read.lock().ok().and_then(|mut r| r.take()) {
            match read {
                Ok((path, _)) if read_from != project => {
                    self.note = Some((format!("{path} wasn't imported, as another project was opened while it was read. Import it again there."), fabric_ui::Variant::Warning));
                }
                Ok((path, rows)) => {
                    let into = names.get(self.env_files.into).cloned().unwrap_or_else(|| active.clone());
                    self.import_env(&path, rows, &into);
                }
                Err(err) => self.note = Some((format!("The file couldn't be read: {err}"), fabric_ui::Variant::Error)),
            }
        }
        // (Asked again for each project opened: the files listed were the first project's, and imported from the one
        // open by their paths)
        if self.env_files.asked_for.as_deref() != Some(project.as_str()) {
            self.env_files.asked_for = Some(project.clone());
            self.env_files.chosen = 0;
            let (app, files, wake, project) = (self.app.clone(), self.env_files.files.clone(), self.wake.clone(), project.clone());
            crate::ui::spawn_command(app.turns(), false, async move {
                let found = match taskproxy::commands::Args::new(json!({ "filter": ".env*", "display": "" })) {
                    Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "search_project_files", args).await,
                    Err(err) => Err(err),
                };
                let list: Vec<String> = found.ok().and_then(|v| v.as_array().cloned()).unwrap_or_default().iter().filter_map(|i| i["value"].as_str().or(i["id"].as_str()).or(i.as_str()).map(|p| p.replace('\\', "/"))).collect();
                if let Ok(mut files) = files.lock() {
                    *files = Some((project, list));
                }
                wake();
            });
        }
        let files = self.env_files.files.lock().ok().and_then(|f| f.clone()).filter(|(read_for, _)| self.env_files.asked_for.as_deref() == Some(read_for.as_str())).map(|(_, list)| list);
        ui.horizontal_wrapped(|ui| {
            match &files {
                None => {
                    ui.weak("Looking for the project's .env files…");
                }
                Some(files) if files.is_empty() => {
                    ui.weak("The project has no .env files.");
                }
                Some(files) => {
                    let labels: Vec<&str> = files.iter().map(String::as_str).collect();
                    ui.combo(".env file", &mut self.env_files.chosen, &labels);
                    let env_labels: Vec<&str> = names.iter().map(String::as_str).collect();
                    if self.env_files.into >= names.len() {
                        self.env_files.into = names.iter().position(|n| *n == active).unwrap_or(0);
                    }
                    ui.combo("Into environment", &mut self.env_files.into, &env_labels);
                    if crate::widgets::button(ui, "Import", "primary").clicked()
                        && let Some(path) = files.get(self.env_files.chosen).cloned()
                    {
                        let (app, read, wake, from) = (self.app.clone(), self.env_files.read.clone(), self.wake.clone(), project.clone());
                        crate::ui::spawn_command(app.turns(), false, async move {
                            let got = match taskproxy::commands::Args::new(json!({ "filePath": path.clone() })) {
                                Ok(args) => taskproxy::commands::from_window(&app, crate::host::WINDOW, "get_project_file", args).await,
                                Err(err) => Err(err),
                            };
                            let rows = got.map(|v| (path, parse_env(v.as_str().unwrap_or_default())));
                            if let Ok(mut read) = read.lock() {
                                *read = Some((from, rows));
                            }
                            wake();
                        });
                    }
                }
            }
            if crate::widgets::button(ui, &format!("Save {active} as .env"), "secondary").clicked() {
                self.export_env(&active);
            }
        });
        ui.small("Saving writes the file where you choose, never into the project, so its secrets aren't committed.");
        // Every variable across the environments, Compare at the right
        if crate::widgets::action_row(ui, |_| {}, &[crate::widgets::Action::icon(if self.env_files.comparing { "Hide Comparison" } else { "Compare Environments" }, "layers", "")]).1[0].clicked() {
            self.env_files.comparing = !self.env_files.comparing;
        }
        if self.env_files.comparing {
            self.compare_ui(ui, &environments, &active, &names);
        }
    }

    /// The project's values now, by name.
    fn values_now(&self) -> HashMap<String, String> {
        self.project_rows().into_iter().collect()
    }

    fn compare_ui(&mut self, ui: &mut Ui, environments: &[Value], active: &str, names: &[String]) {
        let Some((_, definitions)) = self.project_definitions() else { return };
        let rows = compare(&definitions, environments, active, &self.values_now());
        if rows.is_empty() {
            ui.weak("The project has no variables yet.");
            return;
        }
        for row in &rows {
            let cells: Vec<String> = names
                .iter()
                .zip(&row.values)
                .map(|(n, v)| match v {
                    None => format!("{n}: (none)"),
                    Some(_) if row.secret => format!("{n}: ******"),
                    Some(v) => format!("{n}: {v}"),
                })
                .collect();
            let problems = row.problems(names);
            ui.horizontal_wrapped(|ui| {
                ui.label(&row.key);
                ui.weak(&cells.join("   "));
                if !problems.is_empty() {
                    crate::widgets::alert(ui, &problems.join("; "), "warning", false);
                }
            });
        }
    }

    /// Reads `rows` (the `.env` file `path`'s names and values) into environment `into`: each name defined as a
    /// project variable when it isn't (a secret by its name), and its value set there (and now, when `into` is active).
    pub(super) fn import_env(&mut self, path: &str, rows: Vec<(String, String)>, into: &str) {
        if rows.is_empty() {
            self.note = Some((format!("{path} has no NAME=value lines."), fabric_ui::Variant::Warning));
            return;
        }
        let Some((_, mut definitions)) = self.project_definitions() else { return };
        let (mut environments, active) = self.environments();
        // (By a set of the names defined: looking through the list for each name took minutes for a long file)
        let mut defined: std::collections::HashSet<String> = definitions.iter().map(|d| key_of(d).to_string()).collect();
        for (key, _) in &rows {
            if defined.insert(key.clone()) {
                definitions.push(format!("{key}|{}|", if looks_secret(key) { "secret" } else { "text" }));
            }
        }
        let mut set = Map::new();
        for env in environments.iter_mut().filter(|e| e["name"] == into) {
            if !env["variables"].is_object() {
                env["variables"] = json!({});
            }
            for (key, value) in &rows {
                env["variables"][key.as_str()] = Value::String(value.clone());
            }
        }
        if into == active {
            for (key, value) in &rows {
                set.insert(key.clone(), Value::String(value.clone()));
            }
        }
        set.insert(String::from("_environments"), Value::Array(environments));
        self.patch_project(json!({ "set": set, "fields": { "variables": sorted(definitions) } }), Some(format!("Imported {} values from {path} into {into}", rows.len())));
    }

    /// Saves environment `name`'s values as a `.env` file where the person chooses.
    fn export_env(&mut self, name: &str) {
        let (environments, active) = self.environments();
        let rows: Vec<(String, String)> = if name == active {
            self.project_rows().into_iter().filter(|(_, v)| !v.is_empty()).collect()
        } else {
            environments.iter().find(|e| e["name"] == name).and_then(|e| e["variables"].as_object().cloned()).unwrap_or_default().into_iter().filter_map(|(k, v)| v.as_str().filter(|v| !v.is_empty()).map(|v| (k, v.to_string()))).collect()
        };
        let text = write_env(&rows);
        let headers = HashMap::from([(String::from("x-export-title"), crate::pages::bar::encode_component(name)), (String::from("x-export-kind"), String::from("env"))]);
        let (app, inbox, wake) = (self.app.clone(), self.inbox.clone(), self.wake.clone());
        crate::ui::spawn_command(app.turns(), false, async move {
            let saved = taskproxy::commands::from_window(&app, crate::host::WINDOW, "export_save", taskproxy::commands::Args::raw(text.into_bytes(), headers)).await;
            if let Ok(mut inbox) = inbox.lock() {
                inbox.push(match saved {
                    Ok(Value::String(file)) => Ok(format!("Saved {file}")),
                    Ok(_) => Ok(String::new()),
                    Err(err) => Err(err),
                });
            }
            wake();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_files_are_read_and_written_back() {
        let text = "# Comment\nexport API_URL=https://api.example.com\nDB_PASSWORD=\"p@ss word\\n2\"\nNAME='it''s'\nPLAIN=value # a note\n\nbad line\n=nokey\nEMPTY=\n";
        let rows = parse_env(text);
        assert_eq!(rows, vec![
            (String::from("API_URL"), String::from("https://api.example.com")),
            (String::from("DB_PASSWORD"), String::from("p@ss word\n2")),
            (String::from("NAME"), String::from("it''s")),
            (String::from("PLAIN"), String::from("value")),
            (String::from("EMPTY"), String::new()),
        ]);
        assert_eq!(parse_env(&write_env(&rows)), rows);
        assert!(looks_secret("DB_PASSWORD") && looks_secret("stripeApiKey") && !looks_secret("API_URL"));
    }

    /// A value with a backslash before an n (a Windows path) is written and read back as it was: it came back with a
    /// line break in it.
    #[test]
    fn a_backslash_before_an_n_is_read_back_as_written() {
        let rows = vec![(String::from("HOME_DIR"), String::from("C:\\new\\tools")), (String::from("MIXED"), String::from("a\\\"b\nc\\"))];
        assert_eq!(parse_env(&write_env(&rows)), rows);
        assert_eq!(parse_env("RAW=\"C:\\temp\""), vec![(String::from("RAW"), String::from("C:\\temp"))], "an escape it doesn't know is kept");
    }

    /// A quoted value over several lines (a key's, say) is read whole, and its lines aren't read as names of their own;
    /// a quote left open with none closing it is read on its own line, as before, leaving the lines after it be.
    #[test]
    fn a_quoted_value_over_several_lines_is_read_whole() {
        let text = "BEFORE=1\nPRIVATE_KEY=\"-----BEGIN KEY-----\nMIIEabc=\nQQ==\n-----END KEY-----\"\nNOTE='one\ntwo' # kept apart\nAFTER=2\n";
        assert_eq!(parse_env(text), vec![
            (String::from("BEFORE"), String::from("1")),
            (String::from("PRIVATE_KEY"), String::from("-----BEGIN KEY-----\nMIIEabc=\nQQ==\n-----END KEY-----")),
            (String::from("NOTE"), String::from("one\ntwo")),
            (String::from("AFTER"), String::from("2")),
        ]);
        assert_eq!(parse_env("OPEN=\"never closed\nNEXT=3\n"), vec![(String::from("OPEN"), String::from("\"never closed")), (String::from("NEXT"), String::from("3"))]);
    }

    /// A `.env` file read while another project was opened isn't imported into that one (2026-12-10: its names were
    /// defined, and its values set, in the project opened meanwhile).
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_read_while_another_project_opened_isnt_imported_there() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        std::fs::create_dir_all(dir.path().join("second")).unwrap();
        let path = dir.path().join("second").to_string_lossy().replace('\\', "/");
        let args = taskproxy::commands::Args::new(json!({ "project": { "name": "second", "path": path } })).unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
        let shown = Arc::new(Mutex::new(Variables::new(app.clone(), Arc::new(|| {}))));
        // (Read from the first project, landing once the second is open)
        *shown.lock().unwrap().env_files.read.lock().unwrap() = Some((String::from("/elsewhere/first"), Ok((String::from(".env"), vec![(String::from("API_TOKEN"), String::from("t1"))]))));
        let drawn = shown.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.lock().unwrap().env_files_ui(ui));
        harness.set_size(fabric_ui::vec2(900.0, 600.0)).step();
        crate::ui::settled(&mut harness).await;
        let (_, definitions) = taskproxy::shell_view::project_variables(&app).unwrap();
        assert!(definitions.is_empty(), "nothing defined in the project open now: {definitions:?}");
        assert!(shown.lock().unwrap().note.as_ref().is_some_and(|(n, _)| n.contains("another project was opened")));
    }

    /// The `.env` files offered are the open project's: they were looked for once, so another project opened since
    /// offered the first one's.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_env_files_offered_are_the_open_projects() {
        let dir = tempfile::tempdir().unwrap();
        let app = taskproxy::app::with_app_states(taskproxy::app::AppCtx::builder()).build(Ok(dir.path().join("data")), crate::host::TestHost::default());
        let open = |name: &'static str| {
            let app = app.clone();
            let root = dir.path().join(name);
            async move {
                std::fs::create_dir_all(&root).unwrap();
                std::fs::write(root.join(format!(".env.{name}")), "A=1\n").unwrap();
                let path = root.to_string_lossy().replace('\\', "/");
                let args = taskproxy::commands::Args::new(json!({ "project": { "name": name, "path": path } })).unwrap();
                taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args).await.unwrap();
            }
        };
        open("first").await;
        let shown = Arc::new(Mutex::new(Variables::new(app.clone(), Arc::new(|| {}))));
        let drawn = shown.clone();
        let mut harness = fabric_ui::Harness::new(move |ui| drawn.lock().unwrap().env_files_ui(ui));
        harness.set_size(fabric_ui::vec2(900.0, 600.0)).step();
        let offered = |harness: &mut fabric_ui::Harness<'_>, file: &str| {
            let started = std::time::Instant::now();
            while harness.query(fabric_ui::Role::ComboBox, ".env file").is_none_or(|c| !c.value.as_deref().unwrap_or_default().contains(file)) {
                assert!(started.elapsed() < std::time::Duration::from_secs(60), "{file} offered: {}", harness.tree().dump());
                harness.step();
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        };
        offered(&mut harness, ".env.first");
        open("second").await;
        offered(&mut harness, ".env.second");
    }

    #[test]
    fn environments_are_compared_for_missing_values_and_shared_secrets() {
        let definitions = vec![String::from("token|secret|"), String::from("url|text|")];
        let envs = vec![json!({ "name": "dev", "variables": { "token": "t1", "url": "dev.example.com" } }), json!({ "name": "prod", "variables": { "token": "t1" } })];
        let now = HashMap::from([(String::from("token"), String::from("t1")), (String::from("url"), String::from("dev.example.com"))]);
        let rows = compare(&definitions, &envs, "dev", &now);
        let names = vec![String::from("dev"), String::from("prod")];
        assert_eq!(rows[0].key, "token");
        assert_eq!(rows[0].problems(&names), ["the same in dev and prod"]);
        assert_eq!(rows[1].values, vec![Some(String::from("dev.example.com")), None]);
        assert_eq!(rows[1].problems(&names), ["missing in prod"]);
    }
}
