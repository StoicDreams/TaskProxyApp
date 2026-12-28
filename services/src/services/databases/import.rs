//! Another project's connections, to set the same one up here without typing it again (2026-12-28): each saved
//! project's `.taskproxy/databases.json` read for the New Connection dialog, with how each password's variable stands
//! here, and the passwords this project has no value for copied from there, never given to a screen. A SQLite file is
//! in its own project's folder, so its connections aren't offered.

use super::{Connection, DATABASES_FILE, Databases};
use crate::app::AppCtx;
use crate::remote::variable_sync::environments;
use crate::services::git_controller::read_saved_project_values;
use crate::services::shared_data::DataPatch;
use crate::services::variable_names::{spelled_alike, value_named};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// How a password variable another project's connection names stands in the open project.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PasswordHere {
    /// It has a value here, the other project's too, or one the other project has none to compare with.
    Ready,
    /// It has a value here that isn't the other project's.
    Differs,
    /// It has none here, and the other project's can be copied.
    CanCopy,
    /// Neither has one.
    Unset,
}

/// A connection another project has.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OtherConnection {
    /// The project it's in: its name and folder.
    pub project: String,
    pub path: String,
    /// The environment chosen there.
    pub active: String,
    pub connection: Connection,
    /// Each password variable it names.
    pub passwords: BTreeMap<String, PasswordHere>,
}

/// Every other saved project's connections, and the projects whose connections couldn't be read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Others {
    pub connections: Vec<OtherConnection>,
    pub unread: Vec<String>,
}

fn same_folder(a: &str, b: &str) -> bool {
    a.replace('\\', "/") == b.replace('\\', "/")
}

/// The other saved projects' connections.
pub async fn databases_others(app: &AppCtx) -> Result<Others, String> {
    let (open, here, _, global) = crate::services::page_requests::current(app)?;
    let projects: Vec<_> = crate::shell_view::projects(app).into_iter().filter(|p| !same_folder(&p.path, &open)).collect();
    let read = tokio::task::spawn_blocking(move || {
        projects.into_iter().map(|p| {
            let databases = crate::services::whole_files::read_json::<Databases>(Path::new(&p.path), DATABASES_FILE).map(|(databases, _)| databases);
            (p.name, p.path, databases)
        }).collect::<Vec<_>>()
    })
    .await
    .map_err(|err| err.to_string())?;
    let mut others = Others::default();
    for (project, path, databases) in read {
        let connections: Vec<Connection> = match databases {
            Ok(databases) => databases.connections.into_iter().filter(|c| c.kind != "sqlite").collect(),
            Err(_) => {
                others.unread.push(project);
                continue;
            }
        };
        if connections.is_empty() {
            continue;
        }
        // (Values that can't be read are none to copy: the connection itself still can be)
        let there = read_saved_project_values(app, &path).await.unwrap_or_default();
        let active = environments(&there).1;
        for connection in connections {
            let named = connection.environments.values().map(|p| p.password.clone()).filter(|name| !name.is_empty());
            let passwords = named.map(|name| {
                let stands = stands(&name, &here, &there, &global);
                (name, stands)
            }).collect();
            others.connections.push(OtherConnection { project: project.clone(), path: path.clone(), active: active.clone(), connection, passwords });
        }
    }
    Ok(others)
}

/// How the password variable `name` stands here, beside the other project's (`there`).
fn stands(name: &str, here: &HashMap<String, Value>, there: &HashMap<String, Value>, global: &HashMap<String, Value>) -> PasswordHere {
    match (value_named(name, here, global), value_named(name, there, global)) {
        (Some(ours), Some(theirs)) if ours != theirs => PasswordHere::Differs,
        (Some(_), _) => PasswordHere::Ready,
        (None, Some(_)) => PasswordHere::CanCopy,
        (None, None) => PasswordHere::Unset,
    }
}

/// What gives the open project (`id`) the values saved project `from` has for the password variables `names`, each
/// defined as a secret, and only where this project has none: in each environment, that environment's value there, or
/// with `everywhere` (one place for every environment) the one in use there.
pub(crate) async fn password_patch(app: &AppCtx, id: &str, from: &str, names: &[String], everywhere: bool) -> Result<DataPatch, String> {
    let known = crate::shell_view::projects(app).into_iter().find(|p| same_folder(&p.path, from));
    let known = known.ok_or("That project isn't one of Task Proxy's any more.")?;
    let there = read_saved_project_values(app, &known.path).await?;
    let project = crate::appdata::get_state_data::<crate::datatypes::ProjectData>(app).ok().filter(|p| p.id == id).ok_or("Another project was opened meanwhile, so no password was copied.")?;
    let global = crate::services::page_requests::current(app)?.3;
    patch(&project.data, &project.variables, &there, &global, names, everywhere).map_err(|name| format!("{} has no value for {name} any more.", known.name))
}

/// `password_patch` for the values given; the variable the other project has no value for when there's one.
fn patch(here: &HashMap<String, Value>, definitions: &[String], there: &HashMap<String, Value>, global: &HashMap<String, Value>, names: &[String], everywhere: bool) -> Result<DataPatch, String> {
    let none = HashMap::new();
    let (mut ours, active, _) = environments(here);
    let (theirs, their_active, _) = environments(there);
    let mut definitions = definitions.to_vec();
    let mut patch = DataPatch::default();
    for name in names {
        // (It has one here by now, set meanwhile: kept)
        if value_named(name, here, global).is_some() {
            continue;
        }
        let in_use = value_named(name, there, &none).ok_or_else(|| name.clone())?;
        let of = |env: &str| -> Option<String> {
            if env.eq_ignore_ascii_case(&their_active) {
                return Some(in_use.clone());
            }
            let kept = theirs.iter().find(|e| e["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(env)))?;
            let kept: HashMap<String, Value> = kept["variables"].as_object()?.clone().into_iter().collect();
            value_named(name, &kept, &none)
        };
        // As it's spelled here when it's defined already
        let key_of = |d: &String| d.split('|').next().unwrap_or_default().trim().to_string();
        let defined = definitions.iter().map(key_of).find(|key| key == name).or_else(|| definitions.iter().map(key_of).find(|key| spelled_alike(key, name)));
        let key = defined.unwrap_or_else(|| {
            definitions.push(format!("{name}|secret|"));
            name.clone()
        });
        for env in &mut ours {
            let env_name = env["name"].as_str().unwrap_or_default().to_string();
            // (The environment in use always gets one: a query there would have none otherwise)
            let value = of(&env_name).or_else(|| (everywhere || env_name == active).then(|| in_use.clone()));
            let Some(value) = value else { continue };
            if !env["variables"].is_object() {
                env["variables"] = json!({});
            }
            if env["variables"][&key].as_str().unwrap_or_default().is_empty() {
                env["variables"][&key] = json!(value);
            }
            if env_name == active {
                patch.set.insert(key.clone(), env["variables"][&key].clone());
            }
        }
    }
    if !patch.set.is_empty() {
        definitions.sort_by_key(|d| d.to_lowercase());
        patch.set.insert(String::from("_environments"), Value::Array(ours));
        patch.set.insert(String::from("_activeEnvironment"), json!(active));
        patch.fields.insert(String::from("variables"), json!(definitions));
    }
    Ok(patch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::datatypes::{CurrentProject, Project, ProjectData, SharedProjects};
    use crate::services::projects::{persist_project_data, project_id};

    fn values(value: Value) -> HashMap<String, Value> {
        serde_json::from_value(value).unwrap()
    }

    /// Other projects' connections are offered with how each password stands here, never its value; a project whose
    /// file can't be read is named, and SQLite's, the open project's own, and a stranger's aren't offered.
    #[tokio::test]
    async fn other_projects_connections_are_offered_without_their_passwords() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let path = |name: &str| dir.path().join(name).to_string_lossy().replace('\\', "/");
        let file = r#"{ "connections": [
            { "id": "shop", "name": "Shop", "kind": "postgres", "environments": { "*": { "host": "db", "password": "SHOP_PW" } } },
            { "id": "local", "name": "Local", "kind": "sqlite", "environments": { "*": { "file": "a.db" } } }
        ] }"#;
        for (name, text) in [("here", file), ("there", file), ("broken", "{"), ("empty", "")] {
            std::fs::create_dir_all(dir.path().join(name).join(".taskproxy")).unwrap();
            if !text.is_empty() {
                std::fs::write(dir.path().join(name).join(DATABASES_FILE), text).unwrap();
            }
            app.state::<SharedProjects>().lock().unwrap().push(Project::new(name, &path(name)));
        }
        let there = ProjectData { id: project_id(&path("there")), path: path("there"), data: values(json!({ "SHOP_PW": "made-up-value" })), ..ProjectData::new() };
        persist_project_data(there, &app).await.unwrap();
        {
            let mut open = app.state::<CurrentProject>().lock().unwrap();
            (open.id, open.path) = (project_id(&path("here")), path("here"));
        }
        let others = databases_others(&app).await.unwrap();
        assert_eq!(others.unread, ["broken"]);
        assert_eq!(others.connections.iter().map(|o| (o.project.as_str(), o.connection.id.as_str())).collect::<Vec<_>>(), [("there", "shop")]);
        assert_eq!(others.connections[0].passwords, BTreeMap::from([(String::from("SHOP_PW"), PasswordHere::CanCopy)]));
        assert!(!serde_json::to_string(&others).unwrap().contains("made-up-value"));
        // Its password copied, into the open project only, and only from a saved one
        let id = project_id(&path("here"));
        let names = [String::from("SHOP_PW")];
        let copied = password_patch(&app, &id, &path("there"), &names, true).await.unwrap();
        assert_eq!(copied.set["SHOP_PW"], "made-up-value");
        assert_eq!(copied.fields["variables"], json!(["SHOP_PW|secret|"]));
        assert!(password_patch(&app, "another", &path("there"), &names, true).await.is_err());
        assert!(password_patch(&app, &id, "/elsewhere", &names, true).await.is_err());
        assert!(password_patch(&app, &id, &path("empty"), &names, true).await.unwrap_err().contains("no value for SHOP_PW"));
    }

    #[test]
    fn a_password_with_another_value_here_is_told_apart() {
        let (one, two, none) = (values(json!({ "PW": "a" })), values(json!({ "PW": "b" })), HashMap::new());
        assert_eq!(stands("PW", &one, &one, &none), PasswordHere::Ready);
        assert_eq!(stands("PW", &one, &two, &none), PasswordHere::Differs);
        assert_eq!(stands("PW", &one, &none, &none), PasswordHere::Ready);
        assert_eq!(stands("PW", &none, &one, &none), PasswordHere::CanCopy);
        assert_eq!(stands("PW", &none, &none, &one), PasswordHere::Ready, "a global one is both's");
        assert_eq!(stands("PW", &none, &none, &none), PasswordHere::Unset);
    }

    /// Each environment here gets its own value from there, one it already has is kept, and one that isn't there gets
    /// a value only when the connection is one place for every environment.
    #[test]
    fn a_password_is_copied_for_each_environment() {
        let there = values(json!({ "PW": "dev-one", "_activeEnvironment": "Dev", "_environments": [
            { "name": "Dev", "variables": { "PW": "dev-one" } }, { "name": "prod", "variables": { "PW": "prod-one" } }
        ] }));
        let here = values(json!({ "_activeEnvironment": "dev", "_environments": [
            { "name": "dev", "variables": {} }, { "name": "prod", "variables": {} }, { "name": "test", "variables": {} }, { "name": "kept", "variables": { "PW": "ours" } }
        ] }));
        let names = [String::from("PW")];
        let in_envs = |everywhere| {
            let patch = patch(&here, &[String::from("A|text|")], &there, &HashMap::new(), &names, everywhere).unwrap();
            assert_eq!(patch.set["PW"], "dev-one", "the environment in use");
            assert_eq!(patch.fields["variables"], json!(["A|text|", "PW|secret|"]));
            patch.set["_environments"].as_array().unwrap().iter().map(|e| e["variables"]["PW"].as_str().unwrap_or_default().to_string()).collect::<Vec<_>>()
        };
        assert_eq!(in_envs(false), ["dev-one", "prod-one", "", "ours"]);
        assert_eq!(in_envs(true), ["dev-one", "prod-one", "dev-one", "ours"]);
        // One set here meanwhile is never written over
        let set = values(json!({ "PW": "mine" }));
        assert_eq!(patch(&set, &[], &there, &HashMap::new(), &names, true).unwrap(), DataPatch::default());
    }
}
