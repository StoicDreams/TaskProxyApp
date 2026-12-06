//! What `webui.proxy.ai` in `app.js` decides for an AI request, for the native screens: whether an integration is
//! on, the instructions sent with it, and the model it starts on. Both scopes are read as the web side keeps them:
//! global in app data (`app-ai-integrations`, `app-ai-instructions`, `app-ai-models`), and the project's own as
//! `_ai: {instructions, models}` in its data.

use serde_json::Value;
use taskproxy::app::AppCtx;
use taskproxy::shell_view::{app_value, project_value};

fn has(text: &Value) -> bool {
    text.as_str().is_some_and(|text| !text.trim().is_empty())
}

/// Whether the integration is turned on in Settings.
pub fn is_on(app: &AppCtx, integration: &str) -> bool {
    app_value(app, "app-ai-integrations")[integration]
        .as_bool()
        .unwrap_or(false)
}

fn project_ai(app: &AppCtx) -> Value {
    project_value(app, "_ai")
        .map(|(_, ai)| ai)
        .unwrap_or(Value::Null)
}

/// The instructions sent after the built-in ones: the shared ones, then the integration's. For each, the project's
/// own are used when it has any, in place of the global ones.
pub fn instructions_for(app: &AppCtx, integration: &str) -> Vec<String> {
    let global = app_value(app, "app-ai-instructions");
    let project = project_ai(app)["instructions"].clone();
    ["shared", integration]
        .iter()
        .filter_map(|block| {
            let text = if has(&project[block]) {
                &project[block]
            } else {
                &global[block]
            };
            has(text).then(|| text.as_str().unwrap_or_default().to_string())
        })
        .collect()
}

/// The model an integration starts on: the project's for it, the project's default, then the same globally.
pub fn default_model(app: &AppCtx, integration: &str) -> Option<Value> {
    let global = app_value(app, "app-ai-models");
    let project = project_ai(app)["models"].clone();
    [
        &project[integration],
        &project["default"],
        &global[integration],
        &global["default"],
    ]
    .into_iter()
    .find(|model| has(&model["provider"]) && has(&model["model"]))
    .cloned()
}

/// A model to write with: its provider and the model's id, and what the picker shows.
#[derive(Clone, Debug, PartialEq)]
pub struct AiModel {
    pub provider: String,
    pub model: String,
    pub label: String,
    /// The provider runs as a command in the project's folder, which the project must be trusted for.
    pub command: bool,
}

/// The models in `ai_settings`' answer, each provider's in its order, leaving out those hidden from the pickers.
pub fn models_of(view: &Value) -> Vec<AiModel> {
    let mut models = Vec::new();
    for provider in view["providers"].as_array().into_iter().flatten() {
        let hidden: Vec<&str> = provider["hidden"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .collect();
        let name = provider["name"].as_str().unwrap_or_default();
        for model in provider["models"].as_array().into_iter().flatten() {
            let Some(id) = model["id"].as_str().filter(|id| !hidden.contains(id)) else {
                continue;
            };
            let shown = model["name"]
                .as_str()
                .filter(|shown| !shown.is_empty())
                .unwrap_or(id);
            models.push(AiModel {
                provider: provider["id"].as_str().unwrap_or_default().to_string(),
                model: id.to_string(),
                label: format!("{name}: {shown}"),
                command: provider["kind"].as_str() == Some("command"),
            });
        }
    }
    models
}

/// The model a request goes to: the one chosen, or the integration's default, when the providers still have it, or
/// else their first.
pub fn pick(
    app: &AppCtx,
    models: &[AiModel],
    chosen: Option<&(String, String)>,
    integration: &str,
) -> Option<AiModel> {
    let wanted = chosen.cloned().or_else(|| {
        default_model(app, integration).map(|model| {
            (
                model["provider"].as_str().unwrap_or_default().to_string(),
                model["model"].as_str().unwrap_or_default().to_string(),
            )
        })
    });
    let found = wanted.and_then(|(provider, model)| {
        models
            .iter()
            .find(|known| known.provider == provider && known.model == model)
    });
    found.or_else(|| models.first()).cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    async fn app() -> (AppCtx, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("repo")).unwrap();
        let app = taskproxy::app::with_app_states(AppCtx::builder()).build(
            Ok(dir.path().join("data")),
            crate::host::NativeHost::default(),
        );
        let path = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        let args =
            taskproxy::commands::Args::new(json!({ "project": { "name": "Repo", "path": path } }))
                .unwrap();
        taskproxy::commands::from_window(&app, "taskproxy", "get_project_data", args)
            .await
            .unwrap();
        (app, dir)
    }

    async fn set(app: &AppCtx, scope: &str, key: &str, value: Value) {
        let (command, args) = if scope == "app" {
            (
                "patch_app_data",
                json!({ "patch": { "set": { key: value } }, "screen": "test" }),
            )
        } else {
            let id = project_value(app, key).unwrap().0;
            (
                "patch_project_data",
                json!({ "id": id, "patch": { "set": { key: value } }, "screen": "test" }),
            )
        };
        taskproxy::commands::from_window(
            app,
            "taskproxy",
            command,
            taskproxy::commands::Args::new(args).unwrap(),
        )
        .await
        .unwrap();
    }

    #[tokio::test]
    async fn the_projects_own_instructions_and_models_come_before_the_global_ones_as_the_web_side_has_them()
     {
        let (app, _dir) = app().await;
        assert!(!is_on(&app, "files"));
        assert!(instructions_for(&app, "files").is_empty());
        assert_eq!(default_model(&app, "files"), None);
        set(&app, "app", "app-ai-integrations", json!({ "files": true })).await;
        set(
            &app,
            "app",
            "app-ai-instructions",
            json!({ "shared": "Global shared", "files": "Global files" }),
        )
        .await;
        set(
            &app,
            "app",
            "app-ai-models",
            json!({ "default": { "provider": "p", "model": "global" } }),
        )
        .await;
        assert!(is_on(&app, "files"));
        assert_eq!(
            instructions_for(&app, "files"),
            vec!["Global shared", "Global files"]
        );
        assert_eq!(
            default_model(&app, "files").unwrap()["model"],
            json!("global")
        );
        set(&app, "project", "_ai", json!({ "instructions": { "files": "Project files", "shared": "  " }, "models": { "files": { "provider": "p", "model": "mine" } } })).await;
        assert_eq!(
            instructions_for(&app, "files"),
            vec!["Global shared", "Project files"]
        );
        assert_eq!(
            default_model(&app, "files").unwrap()["model"],
            json!("mine")
        );
    }
}
