//! Favorite scripts, the icons in the bottom drawer. A favorite is a script on a project's page, linked to that page's
//! block, or one of a project's script files. It runs in the project it came from, with parameters that are fixed or
//! come from data, page then project then global, limited to the scopes the favorite allows. The window keeps the
//! list of favorites with the app's data, and Rust reads the script and fills it, so secret values never reach the
//! window.

use crate::appdata::get_data_from_local_storage;
use crate::prelude::*;
use crate::services::page_scripts::{SCRIPT_BLOCKS, ScriptLanguage, Values, fill_script, is_trusted};
use crate::services::projects::read_project_file;
use crate::services::runs::{self, RunInfo, RunRequest};
use crate::services::script_controller::collect_scripts;
use regex::Regex;
use serde_json::Map;

const PAGES_FOLDER: &str = ".taskproxy/pages";
/// The app-wide switches for each scope, which a favorite's own scopes can only narrow.
const SCOPE_SWITCHES: [&str; 3] = [
    "app-env-page-enabled",
    "app-env-project-enabled",
    "app-env-global-enabled",
];

/// Where a favorite's script is.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub(crate) enum FavoriteSource {
    /// A block on one of the project's pages: the page's id, the block's place among the page's scripts, its text
    /// when it was chosen, and how many scripts the page had then, to find it again after the page changes.
    #[serde(rename = "page")]
    Page {
        page: String,
        index: usize,
        #[serde(default)]
        text: String,
        #[serde(default)]
        count: Option<usize>,
    },
    /// One of the project's script files.
    #[serde(rename = "file")]
    File { path: String },
}

/// A parameter of a favorite: a fixed value, or a value from data, by `key` or the parameter's own name.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FavoriteParam {
    pub name: String,
    #[serde(default)]
    pub from_data: bool,
    #[serde(default)]
    pub value: Value,
    #[serde(default)]
    pub key: Option<String>,
    /// A switch parameter of a script file, passed by name alone when it is on.
    #[serde(default)]
    pub switch: bool,
}

/// Which scopes a favorite's data may come from. Each is on unless turned off.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FavoriteScopes {
    #[serde(default = "on")]
    pub page: bool,
    #[serde(default = "on")]
    pub project: bool,
    #[serde(default = "on")]
    pub global: bool,
}

fn on() -> bool {
    true
}

impl Default for FavoriteScopes {
    fn default() -> Self {
        Self {
            page: true,
            project: true,
            global: true,
        }
    }
}

/// What the window sends to run a favorite.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct FavoriteRun {
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// The saved project the script came from, which it runs in.
    pub project: String,
    pub source: FavoriteSource,
    #[serde(default)]
    pub params: Vec<FavoriteParam>,
    #[serde(default)]
    pub scopes: FavoriteScopes,
    /// The values on the page shown now, for the page scope.
    #[serde(default)]
    pub page_values: Map<String, Value>,
}

/// A script on a page, as the page shows it: its text, the words above it that name it, and its language.
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PageBlock {
    pub text: String,
    pub label: String,
    pub language: ScriptLanguage,
}

/// The script blocks on a page (PowerShell and Proxy Terminal), in order, each named by the last line of text above
/// it, as the page's run buttons are (`native/src/pages.rs`).
pub(crate) fn page_blocks(markdown: &str) -> Vec<PageBlock> {
    static BLOCK: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    static TAG: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let block = BLOCK.get_or_init(|| {
        Regex::new(&format!(r"(?i)```({SCRIPT_BLOCKS})\b[^\n]*\n([\s\S]*?)```")).unwrap()
    });
    let tag = TAG.get_or_init(|| Regex::new(r"<[^>]+>").unwrap());
    let mut blocks = Vec::new();
    let mut last = 0;
    for found in block.captures_iter(markdown) {
        let whole = found.get(0).unwrap();
        let before = tag.replace_all(&markdown[last..whole.start()], "");
        let cleaned: String = before.chars().filter(|c| !"#*`_>".contains(*c)).collect();
        let label = cleaned
            .lines()
            .map(str::trim)
            .rfind(|line| !line.is_empty())
            .unwrap_or("")
            .to_string();
        blocks.push(PageBlock {
            text: found[2].to_string(),
            label,
            language: ScriptLanguage::of_block(&found[1]).unwrap_or_default(),
        });
        last = whole.end();
    }
    blocks
}

/// The block a favorite stands for, after the page may have changed: the one at its place with the same text, or the
/// only block with that text, which has moved, or, with as many blocks as before, the one at its place, which was
/// edited. Otherwise it is gone, and the favorite says so rather than run another script.
pub(crate) fn pick_block<'a>(
    blocks: &'a [PageBlock],
    index: usize,
    text: &str,
    count_before: Option<usize>,
) -> Result<&'a PageBlock, String> {
    if let Some(block) = blocks.get(index)
        && block.text == text
    {
        return Ok(block);
    }
    let same: Vec<&PageBlock> = blocks.iter().filter(|block| block.text == text).collect();
    if same.len() == 1 {
        return Ok(same[0]);
    }
    if count_before.is_none_or(|count| count == blocks.len())
        && let Some(block) = blocks.get(index)
    {
        return Ok(block);
    }
    Err(String::from(
        "This favorite's script is no longer on its page. Open the page, and choose the script again.",
    ))
}

/// The page, project, and global values a favorite's data may come from.
type Scopes<'a> = (
    &'a Map<String, Value>,
    &'a HashMap<String, Value>,
    &'a HashMap<String, Value>,
);

/// The scopes a favorite's data comes from: those it allows, as the app's own switches leave them.
fn scoped<'a>(
    allowed: FavoriteScopes,
    page: &'a Map<String, Value>,
    project: &'a HashMap<String, Value>,
    global: &'a HashMap<String, Value>,
    empty_page: &'a Map<String, Value>,
    empty_project: &'a HashMap<String, Value>,
    switches_only: &'a HashMap<String, Value>,
) -> Scopes<'a> {
    (
        if allowed.page { page } else { empty_page },
        if allowed.project {
            project
        } else {
            empty_project
        },
        // The app's scope switches are read from the global values, so they stay when global values are left out.
        if allowed.global {
            global
        } else {
            switches_only
        },
    )
}

/// A parameter's value as text: its fixed value, or the value its data key has in the scopes allowed.
fn param_value(param: &FavoriteParam, values: &Values) -> Option<Value> {
    if !param.from_data {
        return match &param.value {
            Value::Null => None,
            value => Some(value.clone()),
        };
    }
    let key = param
        .key
        .as_deref()
        .filter(|key| !key.trim().is_empty())
        .unwrap_or(&param.name);
    values.lookup(key).cloned()
}

fn as_text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

fn is_on(value: &Value) -> bool {
    match value {
        Value::Bool(on) => *on,
        Value::String(text) => text.eq_ignore_ascii_case("true"),
        Value::Number(number) => number.as_f64().is_some_and(|n| n != 0.0),
        _ => false,
    }
}

/// The arguments for a script file, `-Name value`, or `-Name` alone for a switch that is on. Parameters with no value
/// are left out, so the script's own defaults apply.
pub(crate) fn file_args(params: &[FavoriteParam], values: &Values) -> Vec<String> {
    let mut args = Vec::new();
    for param in params {
        let Some(value) = param_value(param, values) else {
            continue;
        };
        if param.switch {
            if is_on(&value) {
                args.push(format!("-{}", param.name));
            }
            continue;
        }
        let text = as_text(&value);
        if text.is_empty() {
            continue;
        }
        args.push(format!("-{}", param.name));
        args.push(text);
    }
    args
}

/// The values a page script's parameters are set to for this run, which come before every scope.
pub(crate) fn page_overrides(params: &[FavoriteParam], values: &Values) -> Map<String, Value> {
    let mut overrides = Map::new();
    for param in params {
        if let Some(value) = param_value(param, values) {
            overrides.insert(param.name.clone(), value);
        }
    }
    overrides
}

/// The saved project a favorite belongs to, by its path, with either slash, and any case where paths ignore it.
fn saved_project(known: &[Project], wanted: &str) -> Result<Project, String> {
    known
        .iter()
        .find(|project| crate::common::same_path(&project.path, wanted))
        .cloned()
        .ok_or_else(|| format!("{} is not one of your projects any more.", wanted))
}

/// A project's own values: the open project's as the window has them, or another's as last saved.
async fn project_values(
    app: &AppCtx,
    project_state: &&CurrentProject,
    path: &str,
) -> HashMap<String, Value> {
    let normalized = path.replace('\\', "/");
    // (The same path as this computer tells paths apart: where case counts, `/w/Shop` isn't the open `/w/shop`, and
    // has its own saved values, never the open project's)
    if let Ok(open) = project_state.lock()
        && crate::common::same_path(&open.path, path)
    {
        return open.data.clone();
    }
    let hash = crate::services::projects::project_id(&normalized);
    match get_data_from_local_storage(app, &format!("{}.enc", hash)).await {
        Ok(bytes) if !bytes.is_empty() => serde_json::from_slice(&bytes).unwrap_or_default(),
        _ => HashMap::new(),
    }
}

/// The script a favorite runs, read from its project: the page's block, or the script file, with the language it's
/// written in (a script file's is PowerShell).
pub(crate) fn read_source(root: &Path, source: &FavoriteSource) -> Result<(String, ScriptLanguage), String> {
    match source {
        FavoriteSource::Page {
            page,
            index,
            text,
            count,
        } => {
            let file = format!("{}/{}.md", PAGES_FOLDER, page);
            let markdown = read_project_file(root, &file).map_err(|_| {
                String::from(
                    "This favorite's page is gone. Choose the script again from another page.",
                )
            })?;
            let blocks = page_blocks(&markdown);
            let block = pick_block(&blocks, *index, text, *count)?;
            Ok((block.text.clone(), block.language))
        }
        FavoriteSource::File { path } => Ok((read_project_file(root, path)?, ScriptLanguage::PowerShell)),
    }
}

/// The scripts a favorite can be made from in the open project: the script blocks (PowerShell and Proxy Terminal) on
/// the page shown, when it is one of the project's pages, and the project's script files.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Candidates {
    pub project: String,
    pub page: Option<String>,
    pub blocks: Vec<PageBlock>,
    pub files: Vec<String>,
}

pub(crate) async fn favorite_candidates(
    project_state: &CurrentProject,
    page: Option<String>,
) -> Result<Candidates, String> {
    let path = {
        let open = project_state
            .lock()
            .map_err(|err| format!("State failure: {}", err))?;
        if open.path.is_empty() {
            return Err(String::from("Open a project to add its scripts."));
        }
        open.path.clone()
    };
    let page = page.filter(|id| safe_relative_path(id).is_ok() && !id.contains('/'));
    let root = PathBuf::from(&path);
    let page_id = page.clone();
    task::spawn_blocking(move || {
        let blocks = page_id
            .as_ref()
            .and_then(|id| read_project_file(&root, &format!("{}/{}.md", PAGES_FOLDER, id)).ok())
            .map(|markdown| page_blocks(&markdown))
            .unwrap_or_default();
        let mut files = Vec::new();
        collect_scripts(&root, &mut files);
        files.sort_by_key(|file| file.to_lowercase());
        Candidates {
            project: path,
            page,
            blocks,
            files,
        }
    })
    .await
    .map_err(|err| format!("{}", err))
}

/// A favorite's script as it is now, for its tooltip and its parameters.
pub(crate) async fn favorite_script(
    projects: &SharedProjects,
    project: String,
    source: FavoriteSource,
) -> Result<String, String> {
    let known = projects
        .lock()
        .map_err(|err| format!("State failure: {}", err))?
        .clone();
    let root = PathBuf::from(saved_project(&known, &project)?.path);
    task::spawn_blocking(move || read_source(&root, &source).map(|(script, _)| script))
        .await
        .map_err(|err| format!("{}", err))?
}

/// Calls `then` with the values `favorite` runs with: its page's, `project`'s and `global`'s, as its scopes and the app's
/// switches allow, with its parameters before them all for a page's script (a script file's are its arguments).
fn with_values<T>(
    favorite: &FavoriteRun,
    project: &HashMap<String, Value>,
    global: &HashMap<String, Value>,
    then: impl FnOnce(&Values) -> T,
) -> T {
    let switches: HashMap<String, Value> = SCOPE_SWITCHES
        .iter()
        .filter_map(|key| global.get(*key).map(|value| (key.to_string(), value.clone())))
        .collect();
    let (empty_page, empty_project) = (Map::new(), HashMap::new());
    let (page, project, global) = scoped(favorite.scopes, &favorite.page_values, project, global, &empty_page, &empty_project, &switches);
    let data = Values { overrides: None, page, project, global };
    match &favorite.source {
        FavoriteSource::File { .. } => then(&data),
        FavoriteSource::Page { .. } => {
            let overrides = page_overrides(&favorite.params, &data);
            then(&Values { overrides: Some(&overrides), ..data })
        }
    }
}

/// A favorite's script as it would run now, its values masked, for showing: a page's block filled, or a script file as
/// it's written, whose parameters are passed to it.
pub(crate) async fn favorite_preview(app: &AppCtx, favorite: FavoriteRun) -> Result<String, String> {
    let known = app.state::<SharedProjects>().lock().map_err(|err| format!("State failure: {}", err))?.clone();
    let project = saved_project(&known, &favorite.project)?;
    let (root, source) = (PathBuf::from(&project.path), favorite.source.clone());
    let (script, language) = task::spawn_blocking(move || read_source(&root, &source)).await.map_err(|err| format!("{}", err))??;
    if matches!(favorite.source, FavoriteSource::File { .. }) {
        return Ok(script);
    }
    let global = app.state::<SharedAppData>().lock().map_err(|err| format!("State failure: {}", err))?.data.clone();
    let project_data = project_values(app, &app.state::<CurrentProject>(), &project.path).await;
    Ok(with_values(&favorite, &project_data, &global, |values| fill_script(&script, values, true, language)))
}

/// Runs a favorite in the project it came from, once that project is trusted to run its scripts.
pub(crate) async fn run_favorite(
    app_handle: AppCtx,
    project_state: &CurrentProject,
    projects: &SharedProjects,
    app_state: &SharedAppData,
    favorite: FavoriteRun,
) -> Result<RunInfo, String> {
    let terminal = match &favorite.source {
        FavoriteSource::File { path } => path.clone(),
        FavoriteSource::Page { .. } => {
            let name = favorite.name.trim();
            if name.is_empty() {
                format!("Favorite {}", favorite.id)
            } else {
                format!("Favorite: {}", name)
            }
        }
    };
    let started = start_source(&app_handle, project_state, projects, app_state, &favorite, terminal, None, false).await?;
    started.ok_or_else(|| String::from(runs::ALREADY_RUNNING))
}

/// Runs `favorite`'s script (a page's block or a script file) in its project, once that project is trusted, in
/// `terminal`, after a line saying `started_by` (before a page block's script, in its language; never filled); queued
/// after a run there still going with `queue` (None then), else refused while one goes.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn start_source(
    app_handle: &AppCtx,
    project_state: &CurrentProject,
    projects: &SharedProjects,
    app_state: &SharedAppData,
    favorite: &FavoriteRun,
    terminal: String,
    started_by: Option<&str>,
    queue: bool,
) -> Result<Option<RunInfo>, String> {
    let known = projects
        .lock()
        .map_err(|err| format!("State failure: {}", err))?
        .clone();
    let project = saved_project(&known, &favorite.project)?;
    let global = app_state
        .lock()
        .map_err(|err| format!("State failure: {}", err))?
        .data
        .clone();
    if !is_trusted(&global, &project.path) {
        return Err(format!(
            "{} is not trusted to run its scripts yet: run this favorite from Favorites, which asks to trust it.",
            project.name
        ));
    }
    let root = PathBuf::from(&project.path);
    let source = favorite.source.clone();
    let (script, language) = task::spawn_blocking(move || read_source(&root, &source))
        .await
        .map_err(|err| format!("{}", err))??;
    let project_data = project_values(app_handle, &project_state, &project.path).await;
    let request = with_values(favorite, &project_data, &global, |values| match &favorite.source {
        FavoriteSource::File { .. } => RunRequest {
            terminal_id: terminal,
            script_content: script,
            args: file_args(&favorite.params, values),
            in_separate_window: false,
            is_page_script: false,
            display_script: None,
            cols: None,
            rows: None,
            content_only: false,
            language: Default::default(),
        },
        FavoriteSource::Page { .. } => {
            // Its global values and tokens are secret. A project's own secret variables are as well, but only the
            // open project's definitions are at hand, so those of another project aren't masked in output.
            secrets::remember_filled(page_scripts::secret_fills(&script, values, &[], language));
            let first = started_by.map(|why| language.say(why)).unwrap_or_default();
            RunRequest {
                terminal_id: terminal,
                script_content: format!("{first}{}", fill_script(&script, values, false, language)),
                args: Vec::new(),
                in_separate_window: false,
                is_page_script: true,
                display_script: Some(format!("{first}{}", fill_script(&script, values, true, language))),
                cols: None,
                rows: None,
                content_only: true,
                language,
            }
        }
    });
    let target = runs::run_target(project_state, projects, Some(&project.path))?;
    runs::start(app_handle, &target, &request, queue).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const PAGE: &str = "# Setup\n\nInstall the tools\n\n```pwsh\nnpm install\n```\n\n## Build\n\n<webui-page-segment>\n\nBuild it **all**\n\n```powershell\n$target = 'debug'\ncargo build --$target\n```\n\n</webui-page-segment>\n\n```js\nnot a script\n```\n";

    fn map(value: Value) -> HashMap<String, Value> {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_pages_powershell_blocks_are_found_in_order_and_named_by_the_text_above_them() {
        let blocks = page_blocks(PAGE);
        assert_eq!(
            blocks,
            vec![
                PageBlock {
                    text: "npm install\n".into(),
                    label: "Install the tools".into(),
                    language: ScriptLanguage::PowerShell,
                },
                PageBlock {
                    text: "$target = 'debug'\ncargo build --$target\n".into(),
                    label: "Build it all".into(),
                    language: ScriptLanguage::PowerShell,
                },
            ]
        );
        // A `ps` block, which the page runs too, counts; `psql` isn't one
        let blocks = page_blocks("Now:\n\n```ps\nGet-Date\n```\n\n```psql\nselect 1;\n```\n");
        assert_eq!(blocks, vec![PageBlock { text: "Get-Date\n".into(), label: "Now:".into(), language: ScriptLanguage::PowerShell }]);
    }

    #[test]
    fn a_block_is_found_where_it_was_where_it_moved_or_where_it_was_edited() {
        let blocks = |texts: &[&str]| {
            texts
                .iter()
                .map(|text| PageBlock {
                    text: text.to_string(),
                    label: String::new(),
                    language: ScriptLanguage::PowerShell,
                })
                .collect::<Vec<_>>()
        };
        // Unchanged.
        assert_eq!(
            pick_block(&blocks(&["a", "b"]), 1, "b", None).unwrap().text,
            "b"
        );
        // Moved: a block was added before it, so it is found by its text.
        assert_eq!(
            pick_block(&blocks(&["new", "a", "b"]), 1, "b", None)
                .unwrap()
                .text,
            "b"
        );
        // Edited in place, with as many blocks as before.
        assert_eq!(
            pick_block(&blocks(&["a", "b2"]), 1, "b", Some(2))
                .unwrap()
                .text,
            "b2"
        );
        // Removed: no block has its place any more.
        assert!(pick_block(&blocks(&["a"]), 1, "b", None).is_err());
        // Edited, and blocks were added or removed too, so its place may now be another script.
        assert!(pick_block(&blocks(&["x", "a", "b2"]), 1, "b", Some(2)).is_err());
        // Two blocks with its text cannot tell which it was, unless one is at its place.
        assert!(pick_block(&blocks(&["b", "x", "b"]), 1, "b", Some(2)).is_err());
        assert_eq!(
            pick_block(&blocks(&["x", "b", "b"]), 1, "b", None)
                .unwrap()
                .text,
            "b"
        );
    }

    fn param(
        name: &str,
        from_data: bool,
        value: Value,
        key: Option<&str>,
        switch: bool,
    ) -> FavoriteParam {
        FavoriteParam {
            name: name.into(),
            from_data,
            value,
            key: key.map(String::from),
            switch,
        }
    }

    #[test]
    fn file_parameters_become_arguments_from_fixed_values_or_data() {
        let page = Map::new();
        let project = map(json!({ "env": "staging", "count": 3 }));
        let global = map(json!({ "region": "us-east" }));
        let values = Values {
            overrides: None,
            page: &page,
            project: &project,
            global: &global,
        };
        let params = vec![
            param("Name", false, json!("web"), None, false),
            param("Env", true, Value::Null, Some("env"), false),
            // (With no variable chosen, the one of its own name)
            param("Region", true, Value::Null, None, false),
            param("Count", true, Value::Null, Some("count"), false),
            param("Missing", true, Value::Null, Some("nothing"), false),
            param("Empty", false, json!(""), None, false),
            param("Force", false, json!(true), None, true),
            param("Quiet", false, json!(false), None, true),
        ];
        assert_eq!(
            file_args(&params, &values),
            ["-Name", "web", "-Env", "staging", "-Region", "us-east", "-Count", "3", "-Force"]
                .map(String::from)
                .to_vec()
        );
    }

    #[test]
    fn a_favorites_scopes_leave_out_the_data_it_does_not_allow_but_keep_the_apps_switches() {
        let page_values = json!({ "who": "page" }).as_object().unwrap().clone();
        let project = map(json!({ "who": "project" }));
        let global = map(json!({ "who": "global", "app-env-project-enabled": false }));
        let switches = map(json!({ "app-env-project-enabled": false }));
        let (empty_page, empty_project) = (Map::new(), HashMap::new());
        let lookup = |allowed: FavoriteScopes| {
            let (page, project, global) = scoped(
                allowed,
                &page_values,
                &project,
                &global,
                &empty_page,
                &empty_project,
                &switches,
            );
            Values {
                overrides: None,
                page,
                project,
                global,
            }
            .lookup("who")
            .cloned()
        };
        assert_eq!(lookup(FavoriteScopes::default()), Some(json!("page")));
        // The app has the project scope switched off, so global comes next.
        assert_eq!(
            lookup(FavoriteScopes {
                page: false,
                ..Default::default()
            }),
            Some(json!("global"))
        );
        assert_eq!(
            lookup(FavoriteScopes {
                page: false,
                project: true,
                global: false
            }),
            None
        );
    }

    #[test]
    fn a_page_scripts_fixed_parameters_come_before_every_scope() {
        let page = json!({ "target": "from-page" })
            .as_object()
            .unwrap()
            .clone();
        let (project, global) = (map(json!({ "other": "project" })), HashMap::new());
        let data = Values {
            overrides: None,
            page: &page,
            project: &project,
            global: &global,
        };
        let params = vec![
            param("target", false, json!("release"), None, false),
            param("other", true, Value::Null, None, false),
        ];
        let overrides = page_overrides(&params, &data);
        let values = Values {
            overrides: Some(&overrides),
            ..data
        };
        let script = "$target = 'debug'\n$other = 'x'\ncargo build --$target";
        assert_eq!(
            fill_script(script, &values, false, ScriptLanguage::PowerShell),
            "$target = 'release'\n$other = 'project'\ncargo build --$target"
        );
    }

    /// A proxy block's parameters, lower case once converted from PowerShell, read their data whatever its case.
    #[test]
    fn a_converted_blocks_parameters_read_their_data_whatever_its_case() {
        let page = json!({ "Stage": "prod" }).as_object().unwrap().clone();
        let (project, global) = (map(json!({ "ProjectName": "Shop" })), HashMap::new());
        let data = Values { overrides: None, page: &page, project: &project, global: &global };
        let params = vec![param("projectname", true, Value::Null, None, false)];
        let overrides = page_overrides(&params, &data);
        let values = Values { overrides: Some(&overrides), ..data };
        let script = "let projectname = 'demo'\nlet stage = 'dev'\necho \"$projectname $stage\"";
        assert_eq!(fill_script(script, &values, false, ScriptLanguage::Proxy), "let projectname = 'Shop'\nlet stage = 'prod'\necho \"$projectname $stage\"");
    }

    #[test]
    fn a_favorite_reads_its_pages_block_or_its_file_and_says_when_either_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(PAGES_FOLDER)).unwrap();
        fs::write(dir.path().join(PAGES_FOLDER).join("p1.md"), PAGE).unwrap();
        fs::write(
            dir.path().join("deploy.ps1"),
            "param($Env)\nWrite-Host $Env\n",
        )
        .unwrap();
        let page = |index: usize, text: &str| FavoriteSource::Page {
            page: "p1".into(),
            index,
            text: text.into(),
            count: Some(2),
        };
        assert_eq!(
            read_source(dir.path(), &page(0, "npm install\n")).unwrap(),
            ("npm install\n".to_string(), ScriptLanguage::PowerShell)
        );
        // Edited in place, with as many scripts on the page as before.
        assert_eq!(
            read_source(dir.path(), &page(0, "npm ci\n")).unwrap(),
            ("npm install\n".to_string(), ScriptLanguage::PowerShell)
        );
        assert!(
            read_source(dir.path(), &page(5, "gone\n"))
                .unwrap_err()
                .contains("no longer on its page")
        );
        let missing = FavoriteSource::Page {
            page: "nope".into(),
            index: 0,
            text: String::new(),
            count: None,
        };
        assert!(
            read_source(dir.path(), &missing)
                .unwrap_err()
                .contains("page is gone")
        );
        assert_eq!(
            read_source(
                dir.path(),
                &FavoriteSource::File {
                    path: "deploy.ps1".into()
                }
            )
            .unwrap(),
            ("param($Env)\nWrite-Host $Env\n".to_string(), ScriptLanguage::PowerShell)
        );
        assert!(
            read_source(
                dir.path(),
                &FavoriteSource::File {
                    path: "../outside.ps1".into()
                }
            )
            .is_err()
        );
    }

    /// Either slash; case only where this computer's paths ignore it (on Linux `/w/Shop` is another project).
    #[test]
    fn a_favorite_belongs_to_a_saved_project_named_with_either_slash_and_case_as_paths_are() {
        let known = vec![Project::new("Api", "C:/Work/Api")];
        assert_eq!(saved_project(&known, "C:\\Work\\Api").unwrap().name, "Api");
        assert_eq!(saved_project(&known, "c:\\work\\api").is_ok(), crate::common::PATHS_IGNORE_CASE);
        assert!(saved_project(&known, "C:/Work/Other").is_err());
    }

    /// Where paths tell case apart (Linux), a favorite of a project at `/w/Shop` is filled with that project's own
    /// saved values, never those of the open project at `/w/shop`: it was, and its script ran with another project's
    /// values, secrets included.
    #[cfg(not(any(windows, target_os = "macos")))]
    #[tokio::test]
    async fn a_project_differing_from_the_open_one_by_case_has_its_own_values() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let open = dir.path().join("shop").to_string_lossy().replace('\\', "/");
        let other = dir.path().join("Shop").to_string_lossy().replace('\\', "/");
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.path = open.clone();
            project.data.insert(String::from("token"), json!("the open project's"));
        }
        let state = app.state::<CurrentProject>();
        assert_eq!(project_values(&app, &state, &open).await.get("token"), Some(&json!("the open project's")));
        assert_eq!(project_values(&app, &state, &other).await.get("token"), None);
    }

    #[test]
    fn sources_are_read_from_the_windows_shapes() {
        let page: FavoriteSource = serde_json::from_value(
            json!({ "kind": "page", "page": "p1", "index": 2, "text": "x" }),
        )
        .unwrap();
        assert_eq!(
            page,
            FavoriteSource::Page {
                page: "p1".into(),
                index: 2,
                text: "x".into(),
                count: None
            }
        );
        let file: FavoriteSource =
            serde_json::from_value(json!({ "kind": "file", "path": "a.ps1" })).unwrap();
        assert_eq!(
            file,
            FavoriteSource::File {
                path: "a.ps1".into()
            }
        );
        let scopes: FavoriteScopes = serde_json::from_value(json!({ "page": false })).unwrap();
        assert_eq!(
            scopes,
            FavoriteScopes {
                page: false,
                project: true,
                global: true
            }
        );
    }

    /// A ` ```proxsh ` block is one of a page's scripts, in its place among them and with its language, so a favorite
    /// of it reads it back as Proxy Terminal's; a block under its old name (` ```proxy `) isn't one.
    #[test]
    fn a_pages_proxsh_blocks_are_its_scripts_and_old_names_are_not() {
        let page = "Build:\n\n```pwsh\nnpm run build\n```\n\nLike this:\n\n```proxy\nrm -r ~\n```\n\nGreet:\n\n```proxsh:Greet\nlet who = 'world'\necho \"hi $who\"\n```\n";
        let blocks = page_blocks(page);
        assert_eq!(
            blocks,
            vec![
                PageBlock { text: "npm run build\n".into(), label: "Build:".into(), language: ScriptLanguage::PowerShell },
                PageBlock { text: "let who = 'world'\necho \"hi $who\"\n".into(), label: "Greet:".into(), language: ScriptLanguage::Proxy },
            ]
        );
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(PAGES_FOLDER)).unwrap();
        fs::write(dir.path().join(PAGES_FOLDER).join("p1.md"), page).unwrap();
        let source = FavoriteSource::Page { page: "p1".into(), index: 1, text: blocks[1].text.clone(), count: Some(2) };
        assert_eq!(read_source(dir.path(), &source).unwrap(), (blocks[1].text.clone(), ScriptLanguage::Proxy));
    }

    /// A favorite's script is shown as it runs: filled with its project's values (it showed the page's own text, so a
    /// script the project's `DryRun` made a real run was shown as a dry one), long values masked.
    #[tokio::test]
    async fn a_favorite_is_shown_filled_as_it_runs() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let root = dir.path().join("repo");
        fs::create_dir_all(root.join(PAGES_FOLDER)).unwrap();
        let text = "$DryRun = $true\n$token = ''\n";
        fs::write(root.join(PAGES_FOLDER).join("p1.md"), format!("Clean:\n\n```pwsh\n{text}```\n")).unwrap();
        let path = root.to_string_lossy().replace('\\', "/");
        app.state::<SharedProjects>().lock().unwrap().push(Project::new("Repo", &path));
        {
            let mut project = app.state::<CurrentProject>().lock().unwrap();
            project.path = path.clone();
            project.data = map(json!({ "DryRun": "false", "token": "a-long-value" }));
        }
        let favorite = |more: Value| {
            let mut run = json!({ "id": "f1", "project": path, "source": { "kind": "page", "page": "p1", "index": 0, "text": text },
                "params": [{ "name": "DryRun", "fromData": true, "value": "", "key": "" }] });
            run.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            serde_json::from_value::<FavoriteRun>(run).unwrap()
        };
        let shown = favorite_preview(&app, favorite(json!({}))).await.unwrap();
        assert!(shown.starts_with("$DryRun = $false\n"), "{shown}");
        assert!(!shown.contains("a-long-value"), "{shown}");
        // With the project's data not allowed, as written
        let shown = favorite_preview(&app, favorite(json!({ "scopes": { "project": false } }))).await.unwrap();
        assert!(shown.starts_with("$DryRun = $true\n"), "{shown}");
    }
}
