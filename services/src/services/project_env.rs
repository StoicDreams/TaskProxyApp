//! A project's variables passed to programs as environment variables: the names marked in the Variable Manager's
//! Project tab, kept in `.taskproxy/Project.json` as `{"environmentVariables": ["GH_USER", "GH_PAT"]}` (names only,
//! committed with the project; the values stay Task Proxy's, as every project value does). Every program Task Proxy
//! starts in or for a trusted project (its scripts, Terminals, the Tests page, language servers, Setup's checks, AI
//! commands, the tools opened beside it) gets each marked variable that has a value, by the same name, with its value
//! for the project's active environment as a script's variables are filled: the project's value, then the global one,
//! as each scope is switched on, then the variable's default. An untrusted project's programs get none: its
//! Project.json could name any variable.

use crate::prelude::*;
use serde_json::Map;

/// The field of Project.json that names the variables passed.
pub(crate) const SETTING: &str = "environmentVariables";

/// A name a program's environment can hold: not empty, without `=` or a nul.
fn usable_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['=', '\0'])
}

/// The names marked in `settings` (Project.json's), in order, each once.
fn marked_in(settings: &Map<String, Value>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for name in settings.get(SETTING).and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        let name = name.trim();
        if usable_name(name) && !names.iter().any(|known| known == name) {
            names.push(name.to_string());
        }
    }
    names
}

/// The variables the project at `root` passes to programs, as named in its Project.json.
pub(crate) fn marked(root: &Path) -> Vec<String> {
    marked_in(&super::project_icons::read_settings(root))
}

/// Marks (`on`) or unmarks variable `name` of the project at `root`, keeping everything else in Project.json. The names
/// marked after. Writes nothing when nothing changes.
pub(crate) fn set_marked(root: &Path, name: &str, on: bool) -> Result<Vec<String>, String> {
    let name = name.trim();
    if !usable_name(name) {
        return Err(format!("'{name}' can't be an environment variable's name."));
    }
    let mut settings = super::project_icons::settings_to_change(root)?;
    let mut names = marked_in(&settings);
    let had = names.iter().any(|known| known == name);
    if had == on {
        return Ok(names);
    }
    if on {
        names.push(name.to_string());
    } else {
        names.retain(|known| known != name);
    }
    if names.is_empty() {
        settings.remove(SETTING);
    } else {
        settings.insert(SETTING.into(), Value::Array(names.iter().cloned().map(Value::String).collect()));
    }
    let file = super::project_icons::settings_file(root);
    let mut text = serde_json::to_string_pretty(&Value::Object(settings)).map_err(|err| err.to_string())?;
    text.push('\n');
    crate::common::write_in_project(root, &file, text.as_bytes()).map_err(|err| format!("Error saving {}: {}", file.display(), err))?;
    Ok(names)
}

/// Each of `marked` that's one of the project's variables (`definitions`, `key|type|default`) and has a value, with
/// that value: from `project` (its values, the active environment's) then `global` (app data), as a script's
/// variables are filled (`page_scripts::Values`, each scope as it's switched on), else its default. One with no value
/// is left out, so a program sees it unset.
pub(crate) fn resolve(
    marked: &[String],
    definitions: &[String],
    project: &HashMap<String, Value>,
    global: &HashMap<String, Value>,
) -> Vec<(String, String)> {
    let page = Map::new();
    let values = super::page_scripts::Values { overrides: None, page: &page, project, global };
    marked
        .iter()
        .filter_map(|name| {
            let definition = definitions.iter().find(|d| d.split('|').next() == Some(name.as_str()))?;
            let value = values
                .lookup(name)
                .and_then(super::page_scripts::value_text)
                .or_else(|| definition.splitn(3, '|').nth(2).filter(|d| !d.is_empty()).map(String::from))?;
            (!value.contains('\0')).then(|| (name.clone(), value))
        })
        .collect()
}

/// The variable definitions in the project at `root`'s `.taskproxy/Variables.json`.
fn definitions_in(root: &Path) -> Vec<String> {
    crate::common::read_project_text(root, Path::new(".taskproxy").join("Variables.json"))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

/// The open project's marked variables and their values when it's the project at `root`, else None.
fn of_open(app: &AppCtx, root: &Path, marked: &[String], global: &HashMap<String, Value>) -> Option<Vec<(String, String)>> {
    let state = app.try_state::<CurrentProject>()?;
    let project = state.lock().ok()?;
    if project.id.is_empty() || !crate::common::same_path(&project.path, &root.to_string_lossy()) {
        return None;
    }
    Some(resolve(marked, &project.variables, &project.data, global))
}

/// What a program started for the project at `root` gets: its marked variables with their values now (see the
/// module's notes), for the open project from its state, for another from its saved values. None for a project
/// that isn't trusted.
pub(crate) async fn for_project(app: &AppCtx, root: &Path) -> Vec<(String, String)> {
    let names = marked(root);
    if names.is_empty() {
        return Vec::new();
    }
    let Some(global) = trusted_global(app, root) else {
        return Vec::new();
    };
    if let Some(found) = of_open(app, root, &names, &global) {
        return found;
    }
    let path = root.to_string_lossy().replace('\\', "/");
    let Ok(project) = super::git_controller::read_saved_project_values(app, &path).await else {
        return Vec::new();
    };
    resolve(&names, &definitions_in(root), &project, &global)
}

/// `for_project` for the open project, read now (a program started without waiting, such as git or ssh for it).
pub(crate) fn for_open_project(app: &AppCtx) -> Vec<(String, String)> {
    let Some(root) = app.try_state::<CurrentProject>().and_then(|p| p.lock().ok().map(|p| p.path.clone())).filter(|p| !p.is_empty()) else {
        return Vec::new();
    };
    let root = PathBuf::from(root);
    let names = marked(&root);
    if names.is_empty() {
        return Vec::new();
    }
    trusted_global(app, &root).and_then(|global| of_open(app, &root, &names, &global)).unwrap_or_default()
}

/// App data's values when the project at `root` is trusted.
fn trusted_global(app: &AppCtx, root: &Path) -> Option<HashMap<String, Value>> {
    let data = app.try_state::<SharedAppData>()?;
    let data = data.lock().ok()?;
    super::page_scripts::is_trusted(&data.data, &root.to_string_lossy()).then(|| data.data.clone())
}

/// The open project's marked variables (`get_env_variables`).
pub(crate) fn get_env_variables(state: &CurrentProject) -> Result<Vec<String>, String> {
    Ok(marked(&open_root(state)?))
}

/// Marks or unmarks one of the open project's variables (`set_env_variable`), the names marked after. A language
/// server running for it is started again with them.
pub(crate) fn set_env_variable(app: &AppCtx, name: &str, on: bool) -> Result<Vec<String>, String> {
    let root = open_root(app.state::<CurrentProject>())?;
    let names = set_marked(&root, name, on)?;
    super::lsp::env_may_have_changed(app);
    Ok(names)
}

fn open_root(state: &CurrentProject) -> Result<PathBuf, String> {
    let project = state.lock().map_err(|err| format!("State failure: {err}"))?;
    if project.path.is_empty() {
        return Err(String::from("Open a project first."));
    }
    Ok(PathBuf::from(&project.path))
}

impl crate::os::Spec {
    /// The project's variables (`project_env::for_project`) set over the environment it starts with.
    pub fn project_vars(self, vars: &[(String, String)]) -> Self {
        self.envs(vars.iter().map(|(name, value)| (name.clone(), Some(value.clone()))))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    fn map(pairs: &[(&str, Value)]) -> HashMap<String, Value> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    /// Marked variables get the project's value (its active environment's), else the global one, else their
    /// default; an unmarked one, one that isn't the project's, and one with no value are left out; a scope switched
    /// off is passed over.
    #[test]
    fn marked_variables_get_the_values_a_script_would() {
        let definitions: Vec<String> = ["GH_USER|text|", "GH_PAT|secret|", "FEED|text|https://feed", "EMPTY|text|", "OTHER|text|"].map(String::from).to_vec();
        let marked: Vec<String> = ["GH_USER", "GH_PAT", "FEED", "EMPTY", "NOT_DEFINED"].map(String::from).to_vec();
        let project = map(&[("GH_USER", json!("erik")), ("OTHER", json!("unmarked")), ("NOT_DEFINED", json!("x"))]);
        let global = map(&[("GH_PAT", json!("ghp_global")), ("GH_USER", json!("someone"))]);
        assert_eq!(
            resolve(&marked, &definitions, &project, &global),
            vec![
                (String::from("GH_USER"), String::from("erik")),
                (String::from("GH_PAT"), String::from("ghp_global")),
                (String::from("FEED"), String::from("https://feed")),
            ]
        );
        let off = map(&[("GH_PAT", json!("ghp_global")), ("app-env-project-enabled", json!(false))]);
        assert_eq!(
            resolve(&marked[..2], &definitions, &project, &off),
            vec![(String::from("GH_PAT"), String::from("ghp_global"))],
            "the project's scope off"
        );
    }

    /// Marking keeps Project.json's other settings and names each variable once; unmarking the last removes the
    /// field; a name an environment can't hold is refused.
    #[test]
    fn marking_is_kept_in_project_json_beside_its_other_settings() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join(".taskproxy")).unwrap();
        fs::write(root.join(".taskproxy/Project.json"), r#"{ "icon": "logo.png" }"#).unwrap();
        assert_eq!(set_marked(root, "GH_USER", true).unwrap(), vec!["GH_USER"]);
        assert_eq!(set_marked(root, "GH_PAT", true).unwrap(), vec!["GH_USER", "GH_PAT"]);
        assert_eq!(set_marked(root, "GH_PAT", true).unwrap(), vec!["GH_USER", "GH_PAT"]);
        let saved: Value = serde_json::from_str(&fs::read_to_string(root.join(".taskproxy/Project.json")).unwrap()).unwrap();
        assert_eq!(saved, json!({ "icon": "logo.png", "environmentVariables": ["GH_USER", "GH_PAT"] }));
        assert_eq!(marked(root), vec!["GH_USER", "GH_PAT"]);
        set_marked(root, "GH_USER", false).unwrap();
        assert_eq!(set_marked(root, "GH_PAT", false).unwrap(), Vec::<String>::new());
        let saved: Value = serde_json::from_str(&fs::read_to_string(root.join(".taskproxy/Project.json")).unwrap()).unwrap();
        assert_eq!(saved, json!({ "icon": "logo.png" }));
        assert!(set_marked(root, "A=B", true).is_err());
    }

    /// The open project at `root`, trusted, with `GH_USER`, `GH_PAT` and `UNSET` marked in its Project.json.
    pub(crate) fn trusted_project(app: &AppCtx, root: &Path, definitions: &[&str], values: &[(&str, Value)]) {
        fs::create_dir_all(root.join(".taskproxy")).unwrap();
        fs::write(root.join(".taskproxy/Project.json"), r#"{ "environmentVariables": ["GH_USER", "GH_PAT", "UNSET"] }"#).unwrap();
        {
            let state = app.state::<CurrentProject>();
            let mut project = state.lock().unwrap();
            project.id = String::from("p");
            project.path = root.to_string_lossy().into_owned();
            project.variables = definitions.iter().map(|d| d.to_string()).collect();
            project.data = map(values);
        }
        app.state::<SharedAppData>().lock().unwrap().data.insert(
            super::super::page_scripts::TRUSTED_PROJECTS.into(),
            json!([root.to_string_lossy()]),
        );
    }

    /// The open project's marked variables come from its state, and only once it's trusted.
    #[tokio::test]
    async fn the_open_projects_marked_variables_are_given_once_its_trusted() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let root = dir.path().join("project");
        trusted_project(&app, &root, &["GH_USER|text|", "GH_PAT|secret|", "UNSET|text|"], &[("GH_USER", json!("erik")), ("GH_PAT", json!("ghp_1"))]);
        let want = vec![(String::from("GH_USER"), String::from("erik")), (String::from("GH_PAT"), String::from("ghp_1"))];
        assert_eq!(for_project(&app, &root).await, want);
        assert_eq!(for_open_project(&app), want);
        app.state::<SharedAppData>().lock().unwrap().data.remove(super::super::page_scripts::TRUSTED_PROJECTS);
        assert!(for_project(&app, &root).await.is_empty(), "untrusted: none");
    }
}
