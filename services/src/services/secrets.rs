//! Secret values stay on the desktop. What a remote device is sent has each secret replaced by a marker,
//! `{"$secret": true}`, which says a value is set without showing it.
//!
//! Secret values are:
//! - every global variable, as the Variables panel treats them, and the git tokens wherever they are set
//! - project variables defined as `key|secret|...`, in the project's values and in each of its environments
//! - plugin settings marked secret, which `plugin_settings` already never sends
//!
//! A device can set a secret, but never read it back. A patch that carries the marker, as a device sending back
//! what it was shown does, keeps the real value (`restore_markers`).

use crate::prelude::*;
use crate::services::shared_data::DataPatch;
use std::collections::HashSet;

/// The key of the marker that stands in for a secret value.
pub(crate) const MARKER_KEY: &str = "$secret";
/// Variables that hold git tokens.
pub(crate) const TOKEN_KEYS: [&str; 2] = ["git_pat", "github_pat"];
/// Where the Variables panel keeps each environment's project values.
const ENVIRONMENTS_KEY: &str = "_environments";

/// The marker sent in place of a secret value.
pub(crate) fn marker() -> Value {
    serde_json::json!({ MARKER_KEY: true })
}

/// Whether a value is the marker, as a device sends back a secret it was never shown.
pub(crate) fn is_marker(value: &Value) -> bool {
    value.as_object().is_some_and(|object| {
        object.len() == 1 && object.get(MARKER_KEY) == Some(&Value::Bool(true))
    })
}

/// App state, rather than a variable: what the app keeps for itself in app data.
pub fn is_app_key(key: &str) -> bool {
    key.starts_with("app-")
        || key.starts_with("session-")
        || key.starts_with("page-")
        || key == "webui-version"
}

/// The keys defined as secret in variable definitions, `key|type|default`.
pub(crate) fn secret_definitions(definitions: &[String]) -> HashSet<String> {
    definitions
        .iter()
        .filter_map(|definition| {
            let mut parts = definition.split('|');
            let key = parts.next()?.trim();
            (parts.next()?.trim() == "secret" && !key.is_empty()).then(|| key.to_string())
        })
        .collect()
}

/// App data as a remote device is sent it: every global variable's value replaced by the marker.
pub(crate) fn redact_app_data(app: &TaskProxyData) -> TaskProxyData {
    let mut redacted = app.clone();
    for (key, value) in redacted.data.iter_mut() {
        if !is_app_key(key) {
            *value = marker();
        }
    }
    redacted
}

/// The variables whose values a device is never sent: those defined as secret in the project, any that is also
/// a global variable, and the tokens.
pub(crate) fn secret_keys(
    project_definitions: &[String],
    global_definitions: &[String],
) -> HashSet<String> {
    let mut secret = secret_definitions(project_definitions);
    secret.extend(
        global_definitions
            .iter()
            .filter_map(|definition| definition.split('|').next())
            .map(|key| key.trim().to_string())
            .filter(|key| !key.is_empty()),
    );
    secret.extend(TOKEN_KEYS.iter().map(|key| key.to_string()));
    secret
}

/// Replaces the values of `secret` keys in `values`, and in each environment's values, with the marker.
fn redact_values(values: &mut HashMap<String, Value>, secret: &HashSet<String>) {
    for (key, value) in values.iter_mut() {
        if secret.contains(key) {
            *value = marker();
        } else if key == ENVIRONMENTS_KEY {
            redact_environments(value, secret);
        }
    }
}

fn redact_environments(environments: &mut Value, secret: &HashSet<String>) {
    for environment in environments.as_array_mut().into_iter().flatten() {
        if let Some(values) = environment
            .get_mut("variables")
            .and_then(Value::as_object_mut)
        {
            for (key, value) in values.iter_mut() {
                if secret.contains(key) {
                    *value = marker();
                }
            }
        }
    }
}

/// A project's data as a remote device is sent it: its secret variables, any variable that is also a global one,
/// and the tokens replaced by the marker, in its values and in each environment's.
pub(crate) fn redact_project_data(
    project: &ProjectData,
    global_definitions: &[String],
) -> ProjectData {
    let mut redacted = project.clone();
    redact_values(
        &mut redacted.data,
        &secret_keys(&project.variables, global_definitions),
    );
    redacted
}

/// Values too short to stand for a secret on their own, such as `on`, are never masked in output: masking them would
/// hide ordinary words.
const SHORTEST_MASKED: usize = 4;
/// How many filled secret values are remembered for masking run output, newest first.
const MOST_FILLED: usize = 256;

static FILLED: std::sync::LazyLock<Mutex<Vec<String>>> =
    std::sync::LazyLock::new(|| Mutex::new(Vec::new()));

/// Remembers secret values filled into a script that runs, so its output never shows them to a remote device,
/// whichever project they came from.
pub(crate) fn remember_filled(values: impl IntoIterator<Item = String>) {
    let Ok(mut filled) = FILLED.lock() else {
        return;
    };
    for value in values {
        if value.chars().count() < SHORTEST_MASKED {
            continue;
        }
        filled.retain(|known| known != &value);
        filled.insert(0, value);
    }
    filled.truncate(MOST_FILLED);
}

/// A value as text, for masking: strings, numbers and flags.
fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
    .filter(|text| text.chars().count() >= SHORTEST_MASKED)
}

/// The secret values a remote device must never see in output from the global and project values given: every global
/// variable's, the tokens wherever they are set, and the project's secret variables.
fn secret_values(
    global: &HashMap<String, Value>,
    global_definitions: &[String],
    project: &HashMap<String, Value>,
    project_definitions: &[String],
) -> Vec<String> {
    let mut values: Vec<String> = global
        .iter()
        .filter(|(key, _)| !is_app_key(key))
        .filter_map(|(_, value)| value_text(value))
        .collect();
    let secret = secret_keys(project_definitions, global_definitions);
    values.extend(
        project
            .iter()
            .filter(|(key, _)| secret.contains(*key))
            .filter_map(|(_, value)| value_text(value)),
    );
    for environment in project
        .get(ENVIRONMENTS_KEY)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        for (key, value) in environment
            .get("variables")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
        {
            if secret.contains(key)
                && let Some(text) = value_text(value)
            {
                values.push(text);
            }
        }
    }
    values
}

/// Every secret value to mask, the longest first, so one that holds another is masked whole.
fn longest_first(mut values: Vec<String>) -> Vec<String> {
    // (Equal values sorted next to each other, so each is masked once)
    values.sort_by(|a, b| b.len().cmp(&a.len()).then_with(|| a.cmp(b)));
    values.dedup();
    values
}

/// A secret's hint, `abc***xyz`: its first and last three characters, for a value longer than 6 (None for a shorter
/// one, which each place hides its own way). Every hint shown is made here, so `redact_text` knows its form.
pub fn secret_hint(value: &str) -> Option<String> {
    let chars: Vec<char> = value.chars().collect();
    (chars.len() > 6).then(|| format!("{}***{}", chars[..3].iter().collect::<String>(), chars[chars.len() - 3..].iter().collect::<String>()))
}

/// Output as a remote device is sent it: each secret value in it replaced by `***`.
pub(crate) fn redact_text(text: &str, secrets: &[String]) -> String {
    Masker::new(secrets).mask(text).into_owned()
}

/// Every form of some secrets that's masked, worked out once for masking many texts (2026-12-22: a search worked them
/// out again for every line of every file).
#[derive(Clone)]
pub(crate) struct Masker(Vec<String>);

impl Masker {
    pub(crate) fn new(secrets: &[String]) -> Self {
        let mut forms = Vec::with_capacity(secrets.len() * 2);
        for secret in secrets {
            forms.push(secret.clone());
            // (And as JSON writes it, its quotes, backslashes and new lines escaped)
            let written = Value::from(secret.as_str()).to_string();
            let written = &written[1..written.len() - 1];
            if written != secret {
                forms.push(written.to_string());
            }
            // (And its hint, `abc***xyz`, as previews and run details show a secret on this computer: a browser sees
            // none of a secret, not even its ends)
            forms.extend(secret_hint(secret));
        }
        Masker(forms)
    }

    /// The masker for the lines of `text`: only the forms found in it, most often none.
    pub(crate) fn within(&self, text: &str) -> Self {
        Masker(self.0.iter().filter(|form| text.contains(form.as_str())).cloned().collect())
    }

    /// `text` with each form in it replaced by `***`, in the order of the secrets.
    pub(crate) fn mask<'a>(&self, text: &'a str) -> std::borrow::Cow<'a, str> {
        let mut masked = std::borrow::Cow::Borrowed(text);
        for form in &self.0 {
            if masked.contains(form.as_str()) {
                masked = std::borrow::Cow::Owned(masked.replace(form.as_str(), "***"));
            }
        }
        masked
    }
}

/// The secret values the app knows now, for masking output sent to remote devices: those filled into scripts, and
/// those in app data and the open project. Each lock is held alone, and nothing whole is copied.
pub(crate) fn known_values_now(app: &AppCtx) -> Vec<String> {
    let mut values: Vec<String> = FILLED
        .lock()
        .map(|filled| filled.clone())
        .unwrap_or_default();
    let (global, global_definitions) = match app.state::<SharedAppData>().lock() {
        Ok(data) => (
            secret_values(&data.data, &data.variables, &HashMap::new(), &[]),
            data.variables.clone(),
        ),
        Err(_) => (Vec::new(), Vec::new()),
    };
    values.extend(global);
    if let Ok(project) = app.state::<CurrentProject>().lock() {
        values.extend(secret_values(
            &HashMap::new(),
            &global_definitions,
            &project.data,
            &project.variables,
        ));
    }
    longest_first(values)
}

/// The secret values known for a saved project that may not be the open one: those `known_values_now` gives, and the
/// project's own (`data`, its values, its secret variables by `definitions`, its environments'), the longest first.
pub(crate) fn known_values_for(app: &AppCtx, data: &HashMap<String, Value>, definitions: &[String]) -> Vec<String> {
    let mut values = known_values_now(app);
    let global_definitions = app.state::<SharedAppData>().lock().map(|d| d.variables.clone()).unwrap_or_default();
    values.extend(secret_values(&HashMap::new(), &global_definitions, data, definitions));
    longest_first(values)
}

/// A change to app or project data as a remote device is sent it. `project_definitions` and
/// `global_definitions` are those in force after the change.
pub(crate) fn redact_patch(
    patch: &DataPatch,
    app_scope: bool,
    project_definitions: &[String],
    global_definitions: &[String],
) -> DataPatch {
    let mut redacted = patch.clone();
    if app_scope {
        for (key, value) in redacted.set.iter_mut() {
            if !is_app_key(key) {
                *value = marker();
            }
        }
    } else {
        redact_values(
            &mut redacted.set,
            &secret_keys(project_definitions, global_definitions),
        );
    }
    redacted
}

/// Refuses a change from a device that would leave a secret variable no longer secret, since the device could
/// then read its value. Secrets are made ordinary variables on the desktop.
pub(crate) fn keeps_secrets(
    before: &HashSet<String>,
    after: &HashSet<String>,
) -> Result<(), String> {
    let mut lost: Vec<&str> = before
        .iter()
        .filter(|key| !after.contains(*key))
        .map(String::as_str)
        .collect();
    if lost.is_empty() {
        return Ok(());
    }
    lost.sort_unstable();
    Err(format!(
        "{} must stay secret. Change whether a variable is secret on the desktop.",
        lost.join(", ")
    ))
}

/// Puts back the real values wherever `incoming` holds the marker, from the same place in `current`. A marker with
/// nothing real behind it is left out. Returns None when `incoming` is itself the marker, which keeps the value.
pub(crate) fn restore_markers(incoming: &Value, current: Option<&Value>) -> Option<Value> {
    if is_marker(incoming) {
        return current.cloned();
    }
    match incoming {
        Value::Object(object) => Some(Value::Object(
            object
                .iter()
                .filter_map(|(key, value)| {
                    let real = current.and_then(|current| current.get(key));
                    restore_markers(value, real).map(|value| (key.clone(), value))
                })
                .collect(),
        )),
        Value::Array(items) => {
            // Environments are matched by name, since a device can add or reorder them. One whose name is new is the
            // one at its place renamed, when that one's name is gone from what's sent (renamed on a remote screen,
            // its secret values were lost).
            let current_items = current.and_then(Value::as_array);
            let sent_names: Vec<&Value> = items.iter().filter_map(|item| item.get("name")).collect();
            Some(Value::Array(
                items
                    .iter()
                    .enumerate()
                    .filter_map(|(index, item)| {
                        let real = current_items.and_then(|current| match item.get("name") {
                            Some(name) => current
                                .iter()
                                .find(|other| other.get("name") == Some(name))
                                .or_else(|| current.get(index).filter(|at| at.get("name").is_some_and(|was| !sent_names.contains(&was)))),
                            None => current.get(index),
                        });
                        restore_markers(item, real)
                    })
                    .collect(),
            ))
        }
        other => Some(other.clone()),
    }
}

/// Masks every secret known in each text of `value`, keys included. Masking its JSON text instead missed a secret
/// written with escapes (a quote or a backslash in it), and a secret found across an escape broke the JSON.
pub(crate) fn redact_strings(value: &mut Value, known: &[String]) {
    match value {
        Value::String(text) => *text = redact_text(text, known),
        Value::Array(items) => items.iter_mut().for_each(|item| redact_strings(item, known)),
        Value::Object(fields) => {
            let taken = std::mem::take(fields);
            for (key, mut item) in taken {
                redact_strings(&mut item, known);
                fields.insert(redact_text(&key, known), item);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (2026-12-09) A secret's hint is made in one place, so the hint a page's preview or request shows is the one
    /// output sent to a remote device has taken out; short values have none.
    #[test]
    fn a_secrets_hint_is_the_one_redacted() {
        assert_eq!(secret_hint("tok_abc789").as_deref(), Some("tok***789"));
        assert_eq!(secret_hint("héllo wörld").as_deref(), Some("hél***rld"));
        assert_eq!(secret_hint("abcdef"), None);
        for value in ["tok_abc789", "héllo wörld"] {
            let hint = secret_hint(value).unwrap();
            assert_eq!(redact_text(&format!("Bearer {hint}"), &[value.to_string()]), "Bearer ***");
        }
    }

    /// The same value known twice (a global variable's and a filled script's) is masked once: equal values of one
    /// length sorted apart weren't taken out.
    #[test]
    fn each_secret_value_is_kept_once_however_it_was_known() {
        let values = longest_first(vec!["aaaa".into(), "bbbb".into(), "aaaa".into(), "longer".into()]);
        assert_eq!(values, ["longer", "aaaa", "bbbb"]);
    }

    #[test]
    fn output_for_devices_hides_every_secret_value_known() {
        let global = HashMap::from([
            ("deploy_key".to_string(), json!("global-secret-1")),
            ("app-theme".to_string(), json!("dark-theme-name")),
            ("short".to_string(), json!("on")),
        ]);
        let project = HashMap::from([
            ("git_pat".to_string(), json!("ghp_tokenvalue")),
            ("api_key".to_string(), json!("project-secret-2")),
            ("color".to_string(), json!("not-a-secret")),
            (
                "_environments".to_string(),
                json!([{ "variables": { "api_key": "staging-secret-3" } }]),
            ),
        ]);
        let secrets = longest_first(secret_values(
            &global,
            &["deploy_key|text|".into()],
            &project,
            &["api_key|secret|".into()],
        ));
        remember_filled(["filled-from-elsewhere".to_string(), "on".to_string()]);
        let mut all = secrets.clone();
        all.extend(FILLED.lock().unwrap().clone());
        let output = "global-secret-1 ghp_tokenvalue project-secret-2 staging-secret-3 filled-from-elsewhere not-a-secret dark-theme-name on";
        assert_eq!(
            redact_text(output, &longest_first(all)),
            "*** *** *** *** *** not-a-secret dark-theme-name on"
        );
    }
    use serde_json::json;

    const SECRETS: [&str; 5] = [
        "GLOBAL-TOKEN-1",
        "PROJECT-PAT-2",
        "DB-PASSWORD-3",
        "DEV-PASSWORD-4",
        "GLOBAL-KEY-5",
    ];

    fn app() -> TaskProxyData {
        let mut app = TaskProxyData::new();
        app.variables = vec![
            "github_pat|secret|".into(),
            "api_key|secret|".into(),
            "region|text|".into(),
        ];
        app.data = serde_json::from_value(json!({
            "github_pat": "GLOBAL-TOKEN-1", "api_key": "GLOBAL-KEY-5", "region": "us-east",
            "app-current-project": { "value": "/repo", "display": "Repo" }, "app-trusted-projects": ["/repo"],
            "page-path": "/docs", "session-x": 1, "webui-version": "1",
        }))
        .unwrap();
        app
    }

    fn project() -> ProjectData {
        let mut project = ProjectData::new();
        project.id = "p1".into();
        project.path = "/repo".into();
        project.variables = vec!["db_password|secret|".into(), "server|text|localhost".into()];
        project.data = serde_json::from_value(json!({
            "git_pat": "PROJECT-PAT-2", "db_password": "DB-PASSWORD-3", "server": "db.local", "api_key": "GLOBAL-KEY-5",
            "_gitCommitMessages": { "": "work in progress" },
            "_environments": [
                { "name": "dev", "variables": { "db_password": "DEV-PASSWORD-4", "server": "dev.local" } },
                { "name": "prod", "variables": { "server": "prod.local" } },
            ],
        }))
        .unwrap();
        project
    }

    #[test]
    fn only_the_marker_is_the_marker() {
        assert!(is_marker(&marker()));
        assert!(!is_marker(&json!({ "$secret": true, "other": 1 })));
        assert!(!is_marker(&json!({ "$secret": "yes" })));
        assert!(!is_marker(&json!("$secret")));
    }

    #[test]
    fn no_secret_reaches_a_device() {
        let sent = format!(
            "{}{}",
            serde_json::to_string(&redact_app_data(&app())).unwrap(),
            serde_json::to_string(&redact_project_data(&project(), &app().variables)).unwrap()
        );
        for secret in SECRETS {
            assert!(!sent.contains(secret), "{} was sent", secret);
        }
    }

    #[test]
    fn global_variables_are_hidden_and_app_state_is_not() {
        let redacted = redact_app_data(&app());
        for key in ["github_pat", "api_key", "region"] {
            assert!(is_marker(&redacted.data[key]), "{}", key);
        }
        assert_eq!(redacted.data["app-trusted-projects"], json!(["/repo"]));
        assert_eq!(redacted.data["page-path"], json!("/docs"));
        assert_eq!(
            redacted.variables,
            app().variables,
            "which variables exist is not secret"
        );
    }

    #[test]
    fn a_projects_secrets_are_hidden_and_its_other_values_are_not() {
        let redacted = redact_project_data(&project(), &app().variables);
        for key in ["git_pat", "db_password", "api_key"] {
            assert!(is_marker(&redacted.data[key]), "{}", key);
        }
        assert_eq!(redacted.data["server"], json!("db.local"));
        assert_eq!(
            redacted.data["_gitCommitMessages"],
            json!({ "": "work in progress" })
        );
        let environments = &redacted.data["_environments"];
        assert!(is_marker(&environments[0]["variables"]["db_password"]));
        assert_eq!(environments[0]["variables"]["server"], json!("dev.local"));
        assert_eq!(environments[1]["variables"]["server"], json!("prod.local"));
    }

    #[test]
    fn sending_back_the_marker_keeps_the_real_value() {
        let current = project().data["_environments"].clone();
        let mut incoming = redact_project_data(&project(), &[]).data["_environments"].clone();
        // The device changed another value, and added an environment with a secret it set itself.
        incoming[0]["variables"]["server"] = json!("changed.local");
        incoming
            .as_array_mut()
            .unwrap()
            .push(json!({ "name": "test", "variables": { "db_password": "TYPED" } }));
        let restored = restore_markers(&incoming, Some(&current)).unwrap();
        assert_eq!(
            restored[0]["variables"]["db_password"],
            json!("DEV-PASSWORD-4")
        );
        assert_eq!(restored[0]["variables"]["server"], json!("changed.local"));
        assert_eq!(restored[2]["variables"]["db_password"], json!("TYPED"));
        assert_eq!(
            restore_markers(&marker(), Some(&json!("real"))),
            Some(json!("real"))
        );
        // A marker with no value behind it is left out, rather than saved as the marker.
        assert_eq!(restore_markers(&marker(), None), None);
        assert_eq!(
            restore_markers(&json!({ "a": marker(), "b": 1 }), None),
            Some(json!({ "b": 1 }))
        );
    }

    /// An environment renamed (from a remote screen) keeps its secret values: its markers are found under its old
    /// name, at its place, when that name is gone from what's sent. One added beside the others finds none.
    #[test]
    fn a_renamed_environment_keeps_its_secret_values() {
        let current = json!([{ "name": "dev", "variables": { "k": "DEV" } }, { "name": "prod", "variables": { "k": "PROD" } }]);
        let incoming = json!([{ "name": "staging", "variables": { "k": marker() } }, { "name": "prod", "variables": { "k": marker() } }]);
        let restored = restore_markers(&incoming, Some(&current)).unwrap();
        assert_eq!((restored[0]["name"].as_str(), restored[0]["variables"]["k"].as_str()), (Some("staging"), Some("DEV")));
        assert_eq!(restored[1]["variables"]["k"], json!("PROD"));
        // (Added first, with the others still there: nothing of another's is taken)
        let added = json!([{ "name": "test", "variables": { "k": marker() } }, { "name": "dev", "variables": { "k": marker() } }, { "name": "prod", "variables": { "k": marker() } }]);
        let restored = restore_markers(&added, Some(&current)).unwrap();
        assert_eq!(restored[0]["variables"].get("k"), None);
        assert_eq!((restored[1]["variables"]["k"].as_str(), restored[2]["variables"]["k"].as_str()), (Some("DEV"), Some("PROD")));
    }

    #[test]
    fn environments_are_matched_by_name_when_reordered() {
        let current = json!([{ "name": "dev", "variables": { "k": "DEV" } }, { "name": "prod", "variables": { "k": "PROD" } }]);
        let incoming = json!([{ "name": "prod", "variables": { "k": marker() } }, { "name": "dev", "variables": { "k": marker() } }]);
        let restored = restore_markers(&incoming, Some(&current)).unwrap();
        assert_eq!(restored[0]["variables"]["k"], json!("PROD"));
        assert_eq!(restored[1]["variables"]["k"], json!("DEV"));
    }

    #[test]
    fn a_change_sent_to_a_device_hides_its_secrets() {
        let patch: DataPatch = serde_json::from_value(json!({
            "set": { "db_password": "NEW-PASSWORD", "server": "x", "api_key": "K",
                "_environments": [{ "name": "dev", "variables": { "db_password": "DEV", "server": "d" } }] },
            "remove": ["old"], "fields": { "currentPage": "/a" }
        }))
        .unwrap();
        let sent = redact_patch(&patch, false, &project().variables, &app().variables);
        assert!(is_marker(&sent.set["db_password"]));
        assert!(
            is_marker(&sent.set["api_key"]),
            "a global variable's name is secret in a project too"
        );
        assert_eq!(sent.set["server"], json!("x"));
        assert!(is_marker(
            &sent.set["_environments"][0]["variables"]["db_password"]
        ));
        assert_eq!(
            sent.set["_environments"][0]["variables"]["server"],
            json!("d")
        );
        assert_eq!(
            (sent.remove.clone(), sent.fields.clone()),
            (patch.remove.clone(), patch.fields.clone())
        );
        let app_patch: DataPatch = serde_json::from_value(
            json!({ "set": { "region": "eu", "app-current-project": { "value": "/r" } } }),
        )
        .unwrap();
        let sent = redact_patch(&app_patch, true, &[], &[]);
        assert!(
            is_marker(&sent.set["region"]),
            "every global value is secret"
        );
        assert_eq!(sent.set["app-current-project"], json!({ "value": "/r" }));
    }

    #[test]
    fn a_device_cannot_make_a_secret_readable() {
        let before = secret_keys(&project().variables, &app().variables);
        let same = secret_keys(
            &["db_password|secret|".into(), "extra|secret|".into()],
            &app().variables,
        );
        assert!(keeps_secrets(&before, &same).is_ok());
        let made_text = secret_keys(&["db_password|text|".into()], &app().variables);
        assert!(
            keeps_secrets(&before, &made_text)
                .unwrap_err()
                .contains("db_password")
        );
        let global_removed = secret_keys(&project().variables, &["github_pat|secret|".into()]);
        assert_eq!(
            keeps_secrets(&before, &global_removed).unwrap_err(),
            "api_key, region must stay secret. Change whether a variable is secret on the desktop."
        );
    }
}
