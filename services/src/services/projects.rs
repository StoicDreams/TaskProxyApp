use crate::prelude::*;

const NAVIGATION_FILE: &str = "Navigation.json";
const VARIABLES_FILE: &str = "Variables.json";
const EMPTY_LIST: &str = "[]";

/// What the shared project files contained when last loaded or written, per project: one of the app's states, so two
/// apps (or two tests' apps) never take each other's for their own. These files are committed with the project, so
/// they can change on disk at any time.
#[derive(Clone, Default)]
pub(crate) struct ProjectFileBaselines(Arc<Mutex<HashMap<String, FileBaselines>>>);

/// The app's baselines of its projects' shared files.
fn baselines_of(app: &AppCtx) -> ProjectFileBaselines {
    app.state::<ProjectFileBaselines>().clone()
}

#[derive(Clone)]
struct FileBaselines {
    navigation: String,
    variables: String,
}

#[derive(Debug, PartialEq)]
enum DiskFile {
    Missing,
    Parsed(String),
    Unparseable,
}

#[derive(Debug, PartialEq)]
enum SaveAction {
    Skip,
    Write,
    Conflict,
}

/// The project's list `file` in `.taskproxy`, only when it's the project's own: read as the project opens, trusted or
/// not, and a link to a device never ended (2026-12-22).
fn read_list_file<T: DeserializeOwned + Serialize>(root: &Path, path: &Path) -> (DiskFile, Vec<T>) {
    let content = match crate::common::read_project_text(root, path) {
        Ok(content) => content,
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            return (DiskFile::Missing, Vec::new());
        }
        Err(_) => return (DiskFile::Unparseable, Vec::new()),
    };
    match serde_json::from_str::<Vec<T>>(&content) {
        Ok(items) => match to_json(&items) {
            Ok(json) => (DiskFile::Parsed(json), items),
            Err(_) => (DiskFile::Unparseable, Vec::new()),
        },
        Err(_) => (DiskFile::Unparseable, Vec::new()),
    }
}

fn plan_file_save(baseline: &str, memory: &str, disk: &DiskFile) -> SaveAction {
    if memory == baseline {
        return SaveAction::Skip;
    }
    match disk {
        DiskFile::Unparseable => SaveAction::Conflict,
        DiskFile::Missing if memory == EMPTY_LIST => SaveAction::Skip,
        DiskFile::Missing => SaveAction::Write,
        DiskFile::Parsed(json) if json == memory => SaveAction::Skip,
        DiskFile::Parsed(json) if json == baseline => SaveAction::Write,
        DiskFile::Parsed(_) => SaveAction::Conflict,
    }
}

fn save_list_file<T: DeserializeOwned + Serialize>(
    root: &Path,
    path: &Path,
    baseline: &mut String,
    memory: &str,
) -> Result<(), String> {
    let (disk, _) = read_list_file::<T>(root, path);
    match plan_file_save(baseline, memory, &disk) {
        SaveAction::Skip => {}
        SaveAction::Write => crate::common::write_in_project(root, path, memory.as_bytes())
            .map_err(|err| format!("Error saving {}: {}", path.display(), err))?,
        SaveAction::Conflict => {
            return Err(format!(
                "{} was not saved because the file changed on disk or could not be read. Fix the file if needed, then restart Task Proxy to load it.",
                path.display()
            ));
        }
    }
    *baseline = memory.to_string();
    Ok(())
}

fn save_project_files(
    baselines: &ProjectFileBaselines,
    id: &str,
    root: &Path,
    navigation: String,
    variables: String,
) -> Result<(), String> {
    let data_root = root.join(".taskproxy");
    let nav_file = data_root.join(NAVIGATION_FILE);
    let var_file = data_root.join(VARIABLES_FILE);
    let mut baselines = baselines
        .0
        .lock()
        .map_err(|err| format!("File baseline failure: {}", err))?;
    let baseline = baselines.entry(id.to_string()).or_insert_with(|| {
        let (_, nav_items) = read_list_file::<ProjectNavItem>(root, &nav_file);
        let (_, var_items) = read_list_file::<String>(root, &var_file);
        FileBaselines {
            navigation: to_json(&nav_items).unwrap_or_else(|_| EMPTY_LIST.to_string()),
            variables: to_json(&var_items).unwrap_or_else(|_| EMPTY_LIST.to_string()),
        }
    });
    let nav_result =
        save_list_file::<ProjectNavItem>(root, &nav_file, &mut baseline.navigation, &navigation);
    let var_result = save_list_file::<String>(root, &var_file, &mut baseline.variables, &variables);
    match (nav_result, var_result) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(err), Ok(())) | (Ok(()), Err(err)) => Err(err),
        (Err(nav_err), Err(var_err)) => Err(format!("{}\n{}", nav_err, var_err)),
    }
}

/// Read the shared project files and record them as the new baseline.
fn load_project_files(baselines: &ProjectFileBaselines, id: &str, root: &Path) -> (Vec<ProjectNavItem>, Vec<String>) {
    let data_root = root.join(".taskproxy");
    let (_, navigation) = read_list_file::<ProjectNavItem>(root, &data_root.join(NAVIGATION_FILE));
    let (_, variables) = read_list_file::<String>(root, &data_root.join(VARIABLES_FILE));
    if let Ok(mut baselines) = baselines.0.lock() {
        baselines.insert(
            id.to_string(),
            FileBaselines {
                navigation: to_json(&navigation).unwrap_or_else(|_| EMPTY_LIST.to_string()),
                variables: to_json(&variables).unwrap_or_else(|_| EMPTY_LIST.to_string()),
            },
        );
    }
    (navigation, variables)
}

fn reload_files_from_disk(baselines: &ProjectFileBaselines, mut data: ProjectData) -> ProjectData {
    let root = &PathBuf::from(&data.path);
    let data_root = root.join(".taskproxy");
    let memory_nav = to_json(&data.navigation).unwrap_or_default();
    let memory_vars = to_json(&data.variables).unwrap_or_default();
    let Ok(mut baselines) = baselines.0.lock() else {
        return data;
    };
    let Some(baseline) = baselines.get_mut(&data.id) else {
        return data;
    };
    if memory_nav == baseline.navigation {
        let (disk, items) = read_list_file::<ProjectNavItem>(root, &data_root.join(NAVIGATION_FILE));
        if disk != DiskFile::Unparseable {
            baseline.navigation = to_json(&items).unwrap_or_else(|_| EMPTY_LIST.to_string());
            data.navigation = items;
        }
    }
    if memory_vars == baseline.variables {
        let (disk, items) = read_list_file::<String>(root, &data_root.join(VARIABLES_FILE));
        if disk != DiskFile::Unparseable {
            baseline.variables = to_json(&items).unwrap_or_else(|_| EMPTY_LIST.to_string());
            data.variables = items;
        }
    }
    data
}

/// The id a project is known by (its saved values are `{id}.enc`), from its path written with either slash: one
/// path must give one id wherever it's worked out (2026-12-09: some places hashed a Windows path as written, so a
/// project's terminals and saved values were looked for under another id than the open project's).
pub(crate) fn project_id(path: &str) -> String {
    get_hash_code(&path.replace('\\', "/"))
}

/// Sent to every window when another project opens, or the open one closes (its `path` null), whichever one did it:
/// there is one open project, and a remote browser's screen and this computer's window both show it.
pub const PROJECT_SWITCHED: &str = "project-switched";

/// Opens a project, as a window asks: its variables are synced, and every window hears when it's another than before.
pub(crate) async fn open_project(app: &AppCtx, project: Project) -> Result<ProjectData, String> {
    let before = crate::shell_view::open_project_path(app);
    let data = get_project_data(app.clone(), app.state(), project).await?;
    crate::remote::variable_sync::opened(app);
    if before.as_deref() != Some(data.path.as_str()) {
        crate::events::send(app, PROJECT_SWITCHED, serde_json::json!({ "path": data.path }));
    }
    Ok(data)
}

pub(crate) async fn get_project_data(
    app_handle: AppCtx,
    state: &CurrentProject,
    mut project: Project,
) -> Result<ProjectData, String> {
    project.path = project.path.replace('\\', "/");
    let project_hash = project_id(&project.path);
    let current_project = {
        let project_state = state
            .lock()
            .map_err(|err| format!("get_project_data State failure: {}", err))?;
        project_state.to_owned()
    };
    if project_hash == current_project.id {
        return Ok(current_project);
    }
    let mut data = ProjectData::new();
    data.id = project_hash.clone();
    data.path = project.path.clone();
    let (navigation, variables, docs) = {
        let id = project_hash.clone();
        let path = project.path.clone();
        let baselines = baselines_of(&app_handle);
        task::spawn_blocking(move || {
            let (navigation, variables) = load_project_files(&baselines, &id, Path::new(&path));
            (navigation, variables, get_project_docs(&path))
        })
        .await
        .map_err(|err| format!("{}", err))?
    };
    data.navigation = navigation;
    data.variables = variables;
    data.docs = docs;
    if let Ok(decrypted) =
        get_data_from_local_storage(&app_handle, &format!("{}.cp.enc", project_hash)).await
        && !decrypted.is_empty()
        && let Ok(current_page) = String::from_utf8(decrypted)
    {
        data.current_page = current_page;
    }
    // Its saved values read, and the project left saved, in turn with every other save of either: a change a screen
    // sent for a project not open is written to its saved values in its turn (`shared_data::apply_project_patch`), so
    // it lands before this read or once the project left is saved, never between to be written over.
    let turns = crate::appdata::project_save_turns(&app_handle, &[&project_hash, &current_project.id]).await;
    // A file that couldn't be read leaves the open project as it was: carrying on with blank values would let the
    // next save write over them. One that can't be parsed is moved aside, so blank values lose nothing.
    let values_file = format!("{}.enc", project_hash);
    let decrypted = get_data_from_local_storage(&app_handle, &values_file)
        .await
        .map_err(|err| {
            format!(
                "The project's saved values couldn't be read, so it wasn't opened. {}",
                err
            )
        })?;
    if !decrypted.is_empty() {
        let path = app_data_dir(&app_handle)?.join(&values_file);
        if let Ok(project_variables) =
            parse_or_preserve::<HashMap<String, Value>>(&path, &decrypted)
        {
            data.data = project_variables;
        }
    }
    // The project being left is saved as it is at the moment it is replaced, so a change that reached it while this
    // one loaded, such as from a remote browser, is saved with it.
    let leaving = {
        let mut project_state = state
            .lock()
            .map_err(|err| format!("get_project_data State failure: {}", err))?;
        std::mem::replace(&mut *project_state, data.clone())
    };
    if !leaving.id.is_empty() {
        // The project closed, so its language servers stop.
        if leaving.path != data.path {
            crate::services::lsp::stop_others(&app_handle, &data.path);
        }
        // (After every save of it begun before: an older copy landing after this one would put older values back.
        // Its turn is held already, unless another project was opened meanwhile)
        if leaving.id == current_project.id {
            _ = persist_project_data(leaving, &app_handle).await;
        } else {
            drop(turns);
            let id = leaving.id.clone();
            _ = crate::appdata::in_project_save_order(&app_handle, &id, persist_project_data(leaving, &app_handle)).await;
        }
    }
    Ok(data)
}

pub(crate) fn current_project_path(
    state: &&CurrentProject,
    context: &str,
) -> Result<PathBuf, String> {
    let project_state = state
        .lock()
        .map_err(|err| format!("{}: State failure: {}", context, err))?;
    if project_state.path.is_empty() {
        return Err(format!("{}: Project not loaded.", context));
    }
    Ok(PathBuf::from(project_state.path.replace('\\', "/")))
}

pub(crate) async fn get_project_file(
    state: &CurrentProject,
    file_path: String,
) -> Result<String, String> {
    let root = current_project_path(&state, GET_FILE_CONTEXT)?;
    let result = task::spawn_blocking(move || read_project_file(&root, &file_path)).await;
    result.map_err(|err| format!("{}", err))?
}

/// A project file's size in bytes, for the file preview, which streams the file itself from services/file_server.rs.
pub(crate) async fn get_project_file_size(
    state: &CurrentProject,
    file_path: String,
) -> Result<u64, String> {
    let root = current_project_path(&state, GET_FILE_CONTEXT)?;
    let result = task::spawn_blocking(move || {
        let file = project_file_path(&root, &file_path)
            .map_err(|err| format!("{}: {}", GET_FILE_CONTEXT, err))?;
        fs::metadata(file)
            .map(|metadata| metadata.len())
            .map_err(|err| format!("{}: {}", GET_FILE_CONTEXT, err))
    })
    .await;
    result.map_err(|err| format!("{}", err))?
}

const GET_FILE_CONTEXT: &str = "Get Project File";
/// The largest file read as text. Larger files, such as videos, would be read whole into memory first.
pub(crate) const TEXT_MAX_BYTES: u64 = 20 * 1024 * 1024;
const SAVE_FILE_CONTEXT: &str = "Save Project File Failed";

/// An existing file inside the project, from a path relative to its root, never one of git's own: `.git/config` can
/// hold a remote's address with its password or token in it, and these files reach the file server and browsers.
pub(crate) fn project_file_path(root: &Path, file_path: &str) -> Result<PathBuf, String> {
    let relative = safe_relative_path(file_path)?;
    let file = root.join(&relative);
    if !file.is_file() {
        return Err(String::from("File not found"));
    }
    ensure_inside_root(root, &file)?;
    if targets_git_dir(&relative) || crate::common::reaches_git_dir(root, &file) {
        return Err(String::from("Files inside .git aren't read here."));
    }
    Ok(file)
}

/// The frontend treats "File not found" as a page that has not been created yet, and "too large" or a UTF-8 error
/// as a file to preview rather than show as text.
pub(crate) fn read_project_file(root: &Path, file_path: &str) -> Result<String, String> {
    let file = project_file_path(root, file_path)
        .map_err(|err| format!("{}: {}", GET_FILE_CONTEXT, err))?;
    let size = fs::metadata(&file)
        .map(|metadata| metadata.len())
        .unwrap_or(0);
    if size > TEXT_MAX_BYTES {
        return Err(format!(
            "{}: File is too large to show as text ({} MB or more)",
            GET_FILE_CONTEXT,
            TEXT_MAX_BYTES / 1024 / 1024
        ));
    }
    fs::read_to_string(file).map_err(|err| format!("Failed to load file: {}", err))
}

/// Writes a project file as `save_project_file` does, unless it changed since it was read (`base`, `whole_files`).
/// The file's new hash.
fn write_project_file(root: &Path, file_path: &str, contents: &str, base: &super::whole_files::Base) -> Result<String, String> {
    let error = |err: String| format!("{}: {}", SAVE_FILE_CONTEXT, err);
    let relative = safe_relative_path(file_path).map_err(error)?;
    if targets_git_dir(&relative) {
        return Err(error(String::from("Cannot write inside a .git folder.")));
    }
    if relative.extension().is_none() {
        return Err(error(String::from("File path is missing a file extension")));
    }
    let file = root.join(&relative);
    ensure_inside_root(root, &file).map_err(error)?;
    if crate::common::reaches_git_dir(root, &file) {
        return Err(error(String::from("Cannot write inside a .git folder.")));
    }
    let mut contents = contents.to_string();
    if !contents.ends_with('\n') {
        contents.push('\n');
    }
    // (Written whole, so a crash can't leave it cut short; a refusal as it changed since it was read is said as it is,
    // for the screen to tell it from other failures)
    super::whole_files::save_bytes(root, &relative.to_string_lossy(), contents.as_bytes(), base)
        .map_err(|err| if super::whole_files::is_conflict(&err) { err } else { error(err) })
}

/// Saves a file of the open project the person edited, unless it changed since it was read (`base`: the hash of the
/// text read, or `whole_files::NO_FILE` for a new file), as by a pull or another screen, unless `force`. A save sent
/// without it wrote over the file as it was then. `{note, hash}`: what to say, and the file's new hash.
pub(crate) async fn save_project_file(
    state: &CurrentProject,
    file_path: String,
    contents: String,
    base: String,
    force: bool,
) -> Result<serde_json::Value, String> {
    let root = current_project_path(&state, SAVE_FILE_CONTEXT)?;
    let base = super::whole_files::Base::new(base, force);
    let result =
        task::spawn_blocking(move || write_project_file(&root, &file_path, &contents, &base)).await;
    let hash = result.map_err(|err| format!("{}", err))??;
    Ok(serde_json::json!({ "note": "File saved", "hash": hash }))
}

/// Create or load a project from the given path.
pub(crate) async fn add_project(
    app_handle: AppCtx,
    state: &SharedProjects,
    name: &str,
) -> Result<String, String> {
    let Some(file_path) = app_handle
        .host()
        .pick_folders(false)
        .await
        .and_then(|paths| paths.into_iter().next())
    else {
        return Err(String::from("Folder selection cancelled"));
    };
    let project_path = file_path.to_string_lossy().replace('\\', "/");
    let mut project_name = name.trim().to_string();
    if project_name.is_empty() {
        let path = PathBuf::from(&project_path);
        if let Some(folder_name) = path.file_name().and_then(|n| n.to_str()) {
            project_name = folder_name.to_string();
        } else {
            return Err(String::from(
                "Could not determine project name from folder.",
            ));
        }
    }
    let project = Project::new(&project_name, &project_path);
    let vec_projects = {
        let mut projects = state
            .lock()
            .map_err(|err| format!("add_project State failure: {}", err))?;
        let path_exists = projects
            .iter()
            .any(|item| crate::common::same_path(&item.path, &project_path));
        if path_exists {
            return Err(String::from(
                "The selected folder is already used by an existing project.",
            ));
        }
        let name_exists = projects
            .iter()
            .any(|item| item.name.eq_ignore_ascii_case(&project_name));
        if name_exists {
            return Err(String::from(
                "A project with this name already exists. Please choose a different name or folder.",
            ));
        }
        projects.push(project);
        sort_projects(&mut projects);
        projects.to_vec()
    };
    save_projects_to_local_storage(&app_handle, &vec_projects).await?;
    Ok(String::from("Project Successfully Added"))
}

pub(crate) async fn add_projects_multi(
    app_handle: AppCtx,
    state: &SharedProjects,
) -> Result<Vec<String>, String> {
    let Some(file_paths) = app_handle.host().pick_folders(true).await else {
        return Err(String::from("Folder selection cancelled"));
    };
    let mut results = Vec::new();
    let mut vec_projects_to_save = None;
    {
        let mut projects = state
            .lock()
            .map_err(|err| format!("add_projects_multi State failure: {}", err))?;
        let mut added_any = false;
        for file_path in file_paths {
            let project_path = file_path.to_string_lossy().replace('\\', "/");
            let path_buf = PathBuf::from(&project_path);
            let project_name =
                if let Some(folder_name) = path_buf.file_name().and_then(|n| n.to_str()) {
                    folder_name.to_string()
                } else {
                    results.push(format!(
                        "Error: Could not determine project name from folder {}",
                        project_path
                    ));
                    continue;
                };
            let path_exists = projects
                .iter()
                .any(|item| crate::common::same_path(&item.path, &project_path));
            if path_exists {
                results.push(format!("Skipped '{}': Folder already used.", project_name));
                continue;
            }
            let name_exists = projects
                .iter()
                .any(|item| item.name.eq_ignore_ascii_case(&project_name));
            if name_exists {
                results.push(format!("Skipped '{}': Name already exists.", project_name));
                continue;
            }
            projects.push(Project::new(&project_name, &project_path));
            added_any = true;
            results.push(format!("Added '{}'", project_name));
        }
        if added_any {
            sort_projects(&mut projects);
            vec_projects_to_save = Some(projects.to_vec());
        }
    }
    if let Some(vec_projects) = vec_projects_to_save {
        save_projects_to_local_storage(&app_handle, &vec_projects).await?;
    }
    Ok(results)
}

fn sort_projects(projects: &mut [Project]) {
    projects.sort_by_cached_key(|project| project.name.to_lowercase());
}

/// Example greeting to test interaction from JavaScript to Rust
pub(crate) fn greet(name: &str) -> String {
    format!("Hello, {}! You've been greeted from Rust!", name)
}

pub(crate) fn get_projects(state: &SharedProjects) -> Result<Vec<Project>, String> {
    let projects = state
        .lock()
        .map_err(|err| format!("get_projects State failure: {}", err))?;
    Ok(projects.to_vec())
}

/// Create or load a project from the given path.
pub(crate) async fn load_projects(
    state: &SharedProjects,
    app_handle: AppCtx,
) -> Result<Vec<Project>, String> {
    let loaded_projects = get_projects_from_local_storage(&app_handle)
        .await
        .map_err(|err| format!("Failed to load projects: {}", err))?;
    let mut projects = state
        .lock()
        .map_err(|err| format!("load_projects State failure: {}", err))?;
    *projects = loaded_projects.clone();
    Ok(loaded_projects)
}

pub(crate) async fn save_project_data(
    data: ProjectData,
    app_handle: AppCtx,
) -> Result<String, String> {
    // (Kept and written in turn with every other save of the project's data: one begun before, landing after this one,
    // would put older values back on disk)
    let id = data.id.clone();
    crate::appdata::in_project_save_order(&app_handle, &id, async {
        if let Some(state) = app_handle.try_state::<CurrentProject>()
            && let Ok(mut project_state) = state.lock()
        {
            // A save for a project that is no longer current must not replace the current one.
            if project_state.id == data.id {
                *project_state = data.clone();
            }
        }
        persist_project_data(data, &app_handle).await
    })
    .await
}

/// Write project data to disk without changing the in-memory project.
pub(crate) async fn persist_project_data(
    data: ProjectData,
    app_handle: &AppCtx,
) -> Result<String, String> {
    if data.id.is_empty() {
        return Err(String::from(
            "Project data is not associated with any project.",
        ));
    }
    if data.path.is_empty() {
        return Err(String::from("Project data is missing path."));
    }
    let mut errors = Vec::new();
    let id = data.id.clone();
    let root = PathBuf::from(&data.path);
    let navigation = to_json(&data.navigation)?;
    let variables = to_json(&data.variables)?;
    let baselines = baselines_of(app_handle);
    let file_result =
        task::spawn_blocking(move || save_project_files(&baselines, &id, &root, navigation, variables))
            .await
            .map_err(|err| format!("{}", err))?;
    if let Err(err) = file_result {
        errors.push(err);
    }
    if let Err(err) = save_json_to_local_storage(
        "Project current page",
        app_handle,
        data.current_page.clone(),
        &format!("{}.cp.enc", data.id),
    )
    .await
    {
        errors.push(err);
    }
    let secrets = serde_json::to_string(&data.data).map_err(|err| err.to_string())?;
    if let Err(err) = save_json_to_local_storage(
        "Project secrets",
        app_handle,
        secrets,
        &format!("{}.enc", data.id),
    )
    .await
    {
        errors.push(err);
    }
    if errors.is_empty() {
        Ok(String::from("Project data saved"))
    } else {
        Err(errors.join("\n"))
    }
}

/// Forget the current project, after saving it.
pub(crate) async fn clear_current_project(
    app_handle: AppCtx,
    state: &CurrentProject,
) -> Result<String, String> {
    // (In its turn from before it's let go until it's saved, as `get_project_data` saves a project left: a change sent
    // for it meanwhile is written to its saved values after, not before to be written over)
    let open = state.lock().map(|project| project.id.clone()).unwrap_or_default();
    let turns = crate::appdata::project_save_turns(&app_handle, &[&open]).await;
    let current = {
        let mut project_state = state
            .lock()
            .map_err(|err| format!("clear_current_project State failure: {}", err))?;
        std::mem::replace(&mut *project_state, ProjectData::new())
    };
    if !current.id.is_empty() {
        crate::events::send(&app_handle, PROJECT_SWITCHED, serde_json::json!({ "path": null }));
        crate::services::lsp::stop_others(&app_handle, "");
        if current.id == open {
            _ = persist_project_data(current, &app_handle).await;
        } else {
            drop(turns);
            let id = current.id.clone();
            _ = crate::appdata::in_project_save_order(&app_handle, &id, persist_project_data(current, &app_handle)).await;
        }
    }
    Ok(String::from("Project closed"))
}

/// Pick up changes to shared project files, such as those made by a git pull.
/// Files with unsaved edits in memory are left alone.
pub(crate) async fn reload_project_files(app: &AppCtx) -> Result<ProjectData, String> {
    let state = app.state::<CurrentProject>();
    let baselines = baselines_of(app);
    let data = {
        let project_state = state
            .lock()
            .map_err(|err| format!("reload_project_files State failure: {}", err))?;
        project_state.clone()
    };
    if data.id.is_empty() {
        return Ok(data);
    }
    let before = (to_json(&data.navigation)?, to_json(&data.variables)?);
    let mut reloaded = task::spawn_blocking(move || reload_files_from_disk(&baselines, data))
        .await
        .map_err(|err| format!("{}", err))?;
    let mut project_state = state
        .lock()
        .map_err(|err| format!("reload_project_files State failure: {}", err))?;
    if project_state.id == reloaded.id {
        // A change made while the files were read, such as a page added to the navigation, is newer than what was
        // read, so it stays, and is what the window is told.
        if to_json(&project_state.navigation)? == before.0 {
            project_state.navigation = reloaded.navigation.clone();
        } else {
            reloaded.navigation = project_state.navigation.clone();
        }
        if to_json(&project_state.variables)? == before.1 {
            project_state.variables = reloaded.variables.clone();
        } else {
            reloaded.variables = project_state.variables.clone();
        }
    }
    Ok(reloaded)
}

pub(crate) async fn rename_project(
    app_handle: AppCtx,
    state: &SharedProjects,
    path: &str,
    new_name: &str,
) -> Result<String, String> {
    let path = path.replace('\\', "/");
    let new_name_trimmed = new_name.trim().to_string();
    if new_name_trimmed.is_empty() {
        return Err(String::from("Project name cannot be empty."));
    }
    let vec_projects = {
        let mut projects = state
            .lock()
            .map_err(|err| format!("rename_project State failure: {}", err))?;
        let name_exists = projects.iter().any(|item| {
            item.name.eq_ignore_ascii_case(&new_name_trimmed)
                && !crate::common::same_path(&item.path, &path)
        });
        if name_exists {
            return Err(String::from(
                "A project with this name already exists. Please choose a different name.",
            ));
        }
        if let Some(project) = projects
            .iter_mut()
            .find(|item| crate::common::same_path(&item.path, &path))
        {
            project.name = new_name_trimmed;
        } else {
            return Err(String::from("Project not found."));
        }
        sort_projects(&mut projects);
        projects.to_vec()
    };
    save_projects_to_local_storage(&app_handle, &vec_projects).await?;
    Ok(String::from("Project Successfully Renamed"))
}

pub(crate) async fn remove_project(
    app_handle: AppCtx,
    state: &SharedProjects,
    path: &str,
) -> Result<String, String> {
    let path = path.replace('\\', "/");
    let vec_projects = {
        let mut projects = state
            .lock()
            .map_err(|err| format!("remove_project State failure: {}", err))?;
        let initial_len = projects.len();
        projects.retain(|item| !crate::common::same_path(&item.path, &path));
        if projects.len() == initial_len {
            return Err(String::from("Project not found."));
        }
        projects.to_vec()
    };
    save_projects_to_local_storage(&app_handle, &vec_projects).await?;
    Ok(String::from("Project Successfully Removed"))
}

pub(crate) fn get_project_docs(project_path: &str) -> Vec<String> {
    const SKIP_DIRS: &[&str] = &[
        ".taskproxy",
        "target",
        "dist",
        "build",
        "node_modules",
        ".git",
    ];
    let root = PathBuf::from(project_path);
    let mut docs = Vec::new();
    walk_project_files(&root, SKIP_DIRS, |path| {
        if path
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            && let Ok(relative_path) = path.strip_prefix(&root)
        {
            // The frontend compares these paths, and joins them with forward slashes.
            docs.push(relative_path.to_string_lossy().replace('\\', "/"));
        }
    });
    docs.sort();
    docs
}

pub(crate) async fn search_project_files(
    state: &CurrentProject,
    filter: String,
    display: Option<String>,
) -> Result<Vec<DropdownOption>, String> {
    let project_path = {
        let project_state = state
            .lock()
            .map_err(|err| format!("search_project_files State failure: {}", err))?;
        if project_state.path.is_empty() {
            return Err(String::from("Project not loaded."));
        }
        project_state.path.clone()
    };
    let display_format = display.unwrap_or_default();
    let patterns: Vec<String> = filter
        .split('|')
        .map(|s| s.trim().replace('\\', "/").to_lowercase())
        .filter(|s| !s.is_empty() && !s.contains("..") && !s.starts_with('/') && !s.contains(':'))
        .collect();
    if patterns.is_empty() {
        return Ok(Vec::new());
    }
    let result = task::spawn_blocking(move || {
        let root = fs::canonicalize(&project_path).unwrap_or_else(|_| PathBuf::from(&project_path));
        let mut matches = Vec::new();
        collect_filtered_files(&root, &patterns, &display_format, &mut matches);
        matches.sort_by_cached_key(|item| item.display.to_lowercase());
        matches
    })
    .await
    .map_err(|err| format!("Search task failed: {}", err))?;
    Ok(result)
}

fn collect_filtered_files(
    root: &Path,
    patterns: &[String],
    display_format: &str,
    results: &mut Vec<DropdownOption>,
) {
    const SKIP_DIRS: &[&str] = &[
        ".taskproxy",
        "target",
        "dist",
        "build",
        "node_modules",
        ".git",
        "bin",
        "obj",
        ".vs",
        ".vscode",
    ];
    walk_project_files(root, SKIP_DIRS, |path| {
        let Ok(relative_path) = path.strip_prefix(root) else {
            return;
        };
        let rel_str = relative_path.to_string_lossy().replace('\\', "/");
        let file_name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let rel_lower = rel_str.to_lowercase();
        let is_match = patterns.iter().any(|pat| {
            if pat.contains('/') {
                wildcard_match(pat, &rel_lower)
            } else {
                wildcard_match(pat, &file_name)
            }
        });
        if is_match {
            let display = format_option_display(relative_path, &rel_str, display_format);
            results.push(DropdownOption {
                value: rel_str,
                display,
            });
        }
    });
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    // (`*` only, by case: `?` is a plain character in a dropdown's file patterns)
    crate::common::glob_match(pattern, text, false, false)
}

fn format_option_display(rel_path: &Path, rel_str: &str, format: &str) -> String {
    if format.trim().is_empty() {
        return rel_str.to_string();
    }
    let file_stem = rel_path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let ext = rel_path
        .extension()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = rel_path
        .parent()
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    let path_no_ext = if parent.is_empty() {
        file_stem.clone()
    } else {
        format!("{}/{}", parent, file_stem)
    };
    format
        .replace("[path]", &path_no_ext)
        .replace("[file]", &file_stem)
        .replace("[parent]", &parent)
        .replace("[ext]", &ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project's data with `value` as its `region`, by id and folder.
    fn project_with(id: &str, path: &str, value: &str) -> ProjectData {
        let mut data = ProjectData::new();
        data.id = id.into();
        data.path = path.into();
        data.data.insert(String::from("region"), serde_json::json!(value));
        data
    }

    /// The `region` saved for project `id`.
    async fn saved_region(app: &AppCtx, id: &str) -> Value {
        let bytes = get_data_from_local_storage(app, &format!("{id}.enc")).await.unwrap();
        serde_json::from_slice::<HashMap<String, Value>>(&bytes).unwrap()["region"].clone()
    }

    /// A save of project `id` begun before, writing `old` once let go.
    fn older_save(app: &AppCtx, id: &str, path: &str) -> impl std::future::Future<Output = ()> + Send + 'static {
        let (app, old) = (app.clone(), project_with(id, path, "old"));
        async move {
            persist_project_data(old, &app).await.unwrap();
        }
    }

    /// Each save of a project's data (the window's save, closing the project, and leaving it for another) waits for a
    /// save of it begun before and still writing, so the newer values are what's left on disk: written at once, the
    /// older save landed after and put the older values back.
    #[tokio::test]
    async fn every_save_of_a_projects_data_lands_after_an_older_one() {
        use crate::appdata::tests::lands_after_an_older_save;
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(&dir.path().join("data"));
        let root = dir.path().join("repo").to_string_lossy().replace('\\', "/");
        std::fs::create_dir_all(&root).unwrap();
        let file = |id: &str| -> &'static str { Box::leak(format!("{id}.enc").into_boxed_str()) };
        // The window's save
        let save = {
            let app = app.clone();
            let new = project_with("save-order-1", &root, "new");
            async move { save_project_data(new, app).await.unwrap() }
        };
        lands_after_an_older_save(&app, file("save-order-1"), older_save(&app, "save-order-1", &root), save).await;
        assert_eq!(saved_region(&app, "save-order-1").await, "new");
        // Closing the project
        *app.state::<CurrentProject>().lock().unwrap() = project_with("save-order-2", &root, "new");
        let close = {
            let app = app.clone();
            async move { clear_current_project(app.clone(), app.state()).await.unwrap() }
        };
        lands_after_an_older_save(&app, file("save-order-2"), older_save(&app, "save-order-2", &root), close).await;
        assert_eq!(saved_region(&app, "save-order-2").await, "new");
        // Leaving it for another project
        *app.state::<CurrentProject>().lock().unwrap() = project_with("save-order-3", &root, "new");
        let other = dir.path().join("other").to_string_lossy().replace('\\', "/");
        std::fs::create_dir_all(&other).unwrap();
        let open_other = {
            let app = app.clone();
            async move { get_project_data(app.clone(), app.state(), Project::new("Other", &other)).await.unwrap() }
        };
        lands_after_an_older_save(&app, file("save-order-3"), older_save(&app, "save-order-3", &root), open_other).await;
        assert_eq!(saved_region(&app, "save-order-3").await, "new");
    }

    /// Two apps keep their own baselines of a project's shared files: one app's save of a project never becomes what
    /// another app with the same project takes as unchanged on disk (they were kept for the whole process, by the
    /// project's id, so the second app wrote over a file changed since it read it).
    #[test]
    fn two_apps_keep_their_own_baselines_of_a_projects_files() {
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = (ProjectFileBaselines::default(), ProjectFileBaselines::default());
        let data_root = dir.path().join(".taskproxy");
        fs::create_dir_all(&data_root).unwrap();
        fs::write(data_root.join(VARIABLES_FILE), r#"["start|text|"]"#).unwrap();
        // Both apps open the project, then the first saves a change
        load_project_files(&one, "shared-id", dir.path());
        load_project_files(&two, "shared-id", dir.path());
        let first = to_json(&vec!["first|text|".to_string()]).unwrap();
        save_project_files(&one, "shared-id", dir.path(), EMPTY_LIST.to_string(), first.clone()).unwrap();
        // The second, still at the start, is refused rather than writing over the first's change
        let second = to_json(&vec!["second|text|".to_string()]).unwrap();
        assert!(save_project_files(&two, "shared-id", dir.path(), EMPTY_LIST.to_string(), second).is_err());
        assert_eq!(fs::read_to_string(data_root.join(VARIABLES_FILE)).unwrap(), first);
    }

    /// A path written with backslashes is the same project, under the same id, as with slashes.
    #[test]
    fn a_projects_id_is_the_same_for_either_slash() {
        assert_eq!(project_id("C:\\work\\shop"), project_id("C:/work/shop"));
        assert_eq!(project_id("C:/work/shop"), get_hash_code("C:/work/shop"));
        assert_ne!(project_id("C:/work/shop"), project_id("C:/work/blog"));
    }

    fn parsed(json: &str) -> DiskFile {
        DiskFile::Parsed(json.to_string())
    }

    #[test]
    fn unchanged_memory_never_overwrites_the_file() {
        // A teammate's change arrived through git pull while memory is unchanged.
        assert_eq!(
            plan_file_save("old", "old", &parsed("pulled")),
            SaveAction::Skip
        );
        // The file has merge conflicts, which load as an empty list.
        assert_eq!(
            plan_file_save(EMPTY_LIST, EMPTY_LIST, &DiskFile::Unparseable),
            SaveAction::Skip
        );
    }

    #[test]
    fn edits_are_written_only_over_the_version_they_started_from() {
        assert_eq!(
            plan_file_save("old", "edit", &parsed("old")),
            SaveAction::Write
        );
        assert_eq!(
            plan_file_save("old", "edit", &parsed("edit")),
            SaveAction::Skip
        );
        assert_eq!(
            plan_file_save("old", "edit", &parsed("pulled")),
            SaveAction::Conflict
        );
        assert_eq!(
            plan_file_save("old", "edit", &DiskFile::Unparseable),
            SaveAction::Conflict
        );
    }

    #[test]
    fn empty_lists_do_not_create_files_in_untouched_projects() {
        assert_eq!(
            plan_file_save("old", EMPTY_LIST, &DiskFile::Missing),
            SaveAction::Skip
        );
        assert_eq!(
            plan_file_save(EMPTY_LIST, "edit", &DiskFile::Missing),
            SaveAction::Write
        );
    }

    #[test]
    fn new_project_files_are_written_and_the_folder_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let variables = to_json(&vec!["a|text|".to_string()]).unwrap();
        save_project_files(
            &ProjectFileBaselines::default(),
            "new-project",
            dir.path(),
            EMPTY_LIST.to_string(),
            variables.clone(),
        )
        .unwrap();
        let data_root = dir.path().join(".taskproxy");
        assert_eq!(
            fs::read_to_string(data_root.join(VARIABLES_FILE)).unwrap(),
            variables
        );
        assert!(!data_root.join(NAVIGATION_FILE).exists());
    }

    #[test]
    fn untouched_project_gets_no_taskproxy_folder() {
        let dir = tempfile::tempdir().unwrap();
        save_project_files(
            &ProjectFileBaselines::default(),
            "untouched",
            dir.path(),
            EMPTY_LIST.to_string(),
            EMPTY_LIST.to_string(),
        )
        .unwrap();
        assert!(!dir.path().join(".taskproxy").exists());
    }

    #[test]
    fn conflicted_file_is_left_untouched_and_reports_an_error() {
        let baselines = ProjectFileBaselines::default();
        let dir = tempfile::tempdir().unwrap();
        let data_root = dir.path().join(".taskproxy");
        fs::create_dir_all(&data_root).unwrap();
        let conflicted = "<<<<<<< HEAD\n[]\n=======\n[]\n>>>>>>> other\n";
        fs::write(data_root.join(VARIABLES_FILE), conflicted).unwrap();
        let (_, variables) = load_project_files(&baselines, "conflicted", dir.path());
        assert!(variables.is_empty());
        save_project_files(
            &baselines,
            "conflicted",
            dir.path(),
            EMPTY_LIST.to_string(),
            EMPTY_LIST.to_string(),
        )
        .unwrap();
        let edited = to_json(&vec!["a|text|".to_string()]).unwrap();
        assert!(
            save_project_files(&baselines, "conflicted", dir.path(), EMPTY_LIST.to_string(), edited).is_err()
        );
        assert_eq!(
            fs::read_to_string(data_root.join(VARIABLES_FILE)).unwrap(),
            conflicted
        );
    }

    #[test]
    fn reload_picks_up_pulled_changes_but_keeps_unsaved_edits() {
        let baselines = ProjectFileBaselines::default();
        let dir = tempfile::tempdir().unwrap();
        let data_root = dir.path().join(".taskproxy");
        fs::create_dir_all(&data_root).unwrap();
        fs::write(data_root.join(VARIABLES_FILE), r#"["a|text|"]"#).unwrap();
        let (_, variables) = load_project_files(&baselines, "reload", dir.path());
        let mut data = ProjectData::new();
        data.id = "reload".to_string();
        data.path = dir.path().to_string_lossy().into_owned();
        data.variables = variables;
        fs::write(data_root.join(VARIABLES_FILE), r#"["pulled|text|"]"#).unwrap();
        let reloaded = reload_files_from_disk(&baselines, data.clone());
        assert_eq!(reloaded.variables, ["pulled|text|"]);
        let mut edited = reloaded;
        edited.variables = vec!["edit|text|".to_string()];
        fs::write(data_root.join(VARIABLES_FILE), r#"["again|text|"]"#).unwrap();
        assert_eq!(reload_files_from_disk(&baselines, edited).variables, ["edit|text|"]);
    }

    #[test]
    fn project_files_are_read_from_inside_the_project() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".taskproxy/pages")).unwrap();
        fs::write(dir.path().join(".taskproxy/pages/a.md"), "# A").unwrap();
        assert_eq!(
            read_project_file(dir.path(), ".taskproxy/pages/a.md").unwrap(),
            "# A"
        );
        assert_eq!(
            read_project_file(dir.path(), ".taskproxy\\pages\\a.md").unwrap(),
            "# A"
        );
    }

    #[test]
    fn files_too_large_for_text_are_refused_before_reading() {
        let dir = tempfile::tempdir().unwrap();
        let file = fs::File::create(dir.path().join("movie.mp4")).unwrap();
        file.set_len(TEXT_MAX_BYTES + 1).unwrap();
        let err = read_project_file(dir.path(), "movie.mp4").unwrap_err();
        assert!(err.contains("too large to show as text"), "{}", err);
        assert!(project_file_path(dir.path(), "../outside.mp4").is_err());
        assert_eq!(
            project_file_path(dir.path(), "missing.mp4").unwrap_err(),
            "File not found"
        );
    }

    #[test]
    fn a_missing_file_reports_the_error_the_frontend_expects() {
        let dir = tempfile::tempdir().unwrap();
        let err = read_project_file(dir.path(), "missing.md").unwrap_err();
        assert!(err.ends_with("File not found"));
        fs::create_dir_all(dir.path().join("folder.md")).unwrap();
        assert!(
            read_project_file(dir.path(), "folder.md")
                .unwrap_err()
                .ends_with("File not found")
        );
    }

    #[test]
    fn a_file_that_is_not_text_reports_a_different_error() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("bin.md"), b"\xFF\xFE").unwrap();
        let err = read_project_file(dir.path(), "bin.md").unwrap_err();
        assert!(!err.contains("File not found"));
    }

    #[test]
    fn paths_that_leave_the_project_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir_all(&root).unwrap();
        fs::write(dir.path().join("secret.md"), "x").unwrap();
        for path in ["../secret.md", "/etc/passwd", "a/../../secret.md", ""] {
            assert!(read_project_file(&root, path).is_err(), "{}", path);
            assert!(write_project_file(&root, path, "x", &super::super::whole_files::Base::unchecked()).is_err(), "{}", path);
        }
    }

    #[cfg(unix)]
    #[test]
    fn symbolic_links_cannot_reach_outside_the_project() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(dir.path().join("outside")).unwrap();
        fs::write(dir.path().join("outside/secret.md"), "x").unwrap();
        std::os::unix::fs::symlink(dir.path().join("outside"), root.join("link")).unwrap();
        assert!(read_project_file(&root, "link/secret.md").is_err());
        assert!(write_project_file(&root, "link/new.md", "x", &super::super::whole_files::Base::unchecked()).is_err());
        assert!(!dir.path().join("outside/new.md").exists());
    }

    /// Git's own files are never read for the window, browsers or the file server, by their path or through a link to
    /// `.git` (its config can hold a remote's password or token).
    #[test]
    fn gits_own_files_are_never_read() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();
        fs::write(dir.path().join(".git/config"), "[remote \"origin\"]\n").unwrap();
        fs::write(dir.path().join("README.md"), "x").unwrap();
        for path in [".git/config", ".GIT/config", "./.git/config"] {
            let err = read_project_file(dir.path(), path).unwrap_err();
            assert!(err.contains(".git") || err.contains("File not found"), "{path}: {err}");
            assert!(project_file_path(dir.path(), path).is_err(), "{path}");
        }
        assert!(project_file_path(dir.path(), ".git/config").unwrap_err().contains(".git"));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(".git", dir.path().join("g")).unwrap();
            assert!(project_file_path(dir.path(), "g/config").unwrap_err().contains(".git"));
        }
        assert_eq!(read_project_file(dir.path(), "README.md").unwrap(), "x");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_the_git_folder_is_never_written_through() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(".git")).unwrap();
        std::os::unix::fs::symlink(".git", dir.path().join("g")).unwrap();
        assert!(write_project_file(dir.path(), "g/config.worktree", "[core]", &super::super::whole_files::Base::unchecked()).is_err());
        assert!(!dir.path().join(".git/config.worktree").exists());
        write_project_file(dir.path(), "kept.md", "fine", &super::super::whole_files::Base::unchecked()).unwrap();
    }

    #[test]
    fn saving_creates_folders_and_ends_with_a_newline() {
        let dir = tempfile::tempdir().unwrap();
        write_project_file(dir.path(), ".taskproxy/pages/new.md", "# New", &super::super::whole_files::Base::unchecked()).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join(".taskproxy/pages/new.md")).unwrap(),
            "# New\n"
        );
        write_project_file(dir.path(), "kept.md", "line\n", &super::super::whole_files::Base::unchecked()).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("kept.md")).unwrap(),
            "line\n"
        );
    }

    /// A file the person edited is saved only over the file as it was read: changed since (a pull, another screen) the
    /// save is refused and the newer file kept; a new file never goes over one made meanwhile; a save without the
    /// hash it was read with is refused (one without it wrote over the file as it was then).
    #[tokio::test]
    async fn a_project_file_is_saved_only_over_the_file_as_read() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _host) = crate::app::tests::test_app(&dir.path().join("data"));
        let root = dir.path().join("repo");
        fs::create_dir_all(root.join(".taskproxy/scripts")).unwrap();
        app.state::<CurrentProject>().lock().unwrap().path = root.to_string_lossy().into_owned();
        let save = |args: serde_json::Value| {
            let app = app.clone();
            async move { crate::commands::from_window(&app, "taskproxy", "save_project_file", crate::commands::Args::new(args).unwrap()).await }
        };
        let file = root.join(".taskproxy/scripts/build.ps1");
        let path = ".taskproxy/scripts/build.ps1";
        fs::write(&file, "Write-Host theirs\n").unwrap();
        let read = super::super::whole_files::hash_of(b"Write-Host ours\n");
        assert!(save(serde_json::json!({ "filePath": path, "contents": "Write-Host mine" })).await.is_err());
        let refused = save(serde_json::json!({ "filePath": path, "contents": "Write-Host mine", "base": read })).await.unwrap_err();
        assert!(super::super::whole_files::is_conflict(&refused), "{refused}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "Write-Host theirs\n");
        let now = super::super::whole_files::hash_of(b"Write-Host theirs\n");
        let saved = save(serde_json::json!({ "filePath": path, "contents": "Write-Host mine", "base": now })).await.unwrap();
        assert_eq!(saved["hash"].as_str(), Some(super::super::whole_files::hash_of(&fs::read(&file).unwrap()).as_str()));
        let refused = save(serde_json::json!({ "filePath": path, "contents": "Write-Host new", "base": super::super::whole_files::NO_FILE })).await.unwrap_err();
        assert!(super::super::whole_files::is_conflict(&refused), "{refused}");
        assert_eq!(fs::read_to_string(&file).unwrap(), "Write-Host mine\n");
    }

    #[test]
    fn saving_replaces_the_whole_file_and_leaves_no_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.md"), "a much longer original file\n").unwrap();
        write_project_file(dir.path(), "a.md", "short", &super::super::whole_files::Base::unchecked()).unwrap();
        assert_eq!(
            fs::read_to_string(dir.path().join("a.md")).unwrap(),
            "short\n"
        );
        let names: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, ["a.md"]);
    }

    #[test]
    fn saving_inside_git_or_without_an_extension_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        for path in [
            ".git/hooks/pre-commit.sh",
            "sub/.GIT/config.txt",
            "no_extension",
        ] {
            assert!(
                write_project_file(dir.path(), path, "x", &super::super::whole_files::Base::unchecked()).is_err(),
                "{}",
                path
            );
        }
        assert!(!dir.path().join(".git").exists());
    }

    #[test]
    fn docs_are_found_sorted_and_with_forward_slashes() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("docs/deep")).unwrap();
        fs::create_dir_all(dir.path().join("node_modules/pkg")).unwrap();
        fs::create_dir_all(dir.path().join(".taskproxy/pages")).unwrap();
        for file in [
            "README.md",
            "docs/deep/b.MD",
            "docs/a.md",
            "notes.txt",
            "node_modules/pkg/x.md",
            ".taskproxy/pages/p.md",
        ] {
            fs::write(dir.path().join(file), "x").unwrap();
        }
        assert_eq!(
            get_project_docs(dir.path().to_str().unwrap()),
            ["README.md", "docs/a.md", "docs/deep/b.MD"]
        );
    }

    #[test]
    fn wildcards_match_names() {
        for (pattern, text, expected) in [
            ("*", "anything", true),
            ("*.ps1", "build.ps1", true),
            ("*.ps1", "build.ps1.bak", false),
            ("build*", "build.ps1", true),
            ("b*d*.ps1", "build.ps1", true),
            ("b*x*", "build", false),
            ("exact.txt", "exact.txt", true),
            ("exact.txt", "other.txt", false),
            ("a*a", "a", false),
            ("*é*", "café.txt", true),
        ] {
            assert_eq!(
                wildcard_match(pattern, text),
                expected,
                "{} {}",
                pattern,
                text
            );
        }
    }

    #[test]
    fn searches_match_file_names_or_paths_and_skip_build_output() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("scripts")).unwrap();
        fs::create_dir_all(dir.path().join("bin")).unwrap();
        for file in ["scripts/a.ps1", "b.ps1", "bin/c.ps1", "d.txt"] {
            fs::write(dir.path().join(file), "x").unwrap();
        }
        let search = |patterns: &[&str]| {
            let patterns: Vec<String> = patterns.iter().map(|p| p.to_string()).collect();
            let mut results = Vec::new();
            collect_filtered_files(dir.path(), &patterns, "", &mut results);
            let mut values: Vec<String> = results.into_iter().map(|r| r.value).collect();
            values.sort();
            values
        };
        assert_eq!(search(&["*.ps1"]), ["b.ps1", "scripts/a.ps1"]);
        assert_eq!(search(&["scripts/*"]), ["scripts/a.ps1"]);
        assert_eq!(search(&["*.txt", "b.*"]), ["b.ps1", "d.txt"]);
    }

    #[test]
    fn display_formats_fill_in_parts_of_the_path() {
        let path = Path::new("scripts/deploy.ps1");
        assert_eq!(
            format_option_display(path, "scripts/deploy.ps1", ""),
            "scripts/deploy.ps1"
        );
        assert_eq!(
            format_option_display(
                path,
                "scripts/deploy.ps1",
                "[file] ([ext]) in [parent] = [path]"
            ),
            "deploy (ps1) in scripts = scripts/deploy"
        );
        assert_eq!(
            format_option_display(Path::new("top.ps1"), "top.ps1", "[path]"),
            "top"
        );
    }

    #[test]
    fn projects_sort_by_name_ignoring_case() {
        let mut projects = vec![
            Project::new("beta", "/b"),
            Project::new("Alpha", "/a"),
            Project::new("gamma", "/g"),
        ];
        sort_projects(&mut projects);
        let names: Vec<&str> = projects.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["Alpha", "beta", "gamma"]);
    }

    /// On a computer whose paths tell case apart (Linux), removing `/w/Shop` leaves the project at `/w/shop`.
    #[cfg(not(any(windows, target_os = "macos")))]
    #[tokio::test]
    async fn removing_a_project_leaves_one_whose_path_differs_by_case() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let state: SharedProjects = Arc::new(Mutex::new(vec![Project::new("shop", "/w/shop"), Project::new("Shop", "/w/Shop")]));
        remove_project(app.clone(), &state, "\\w\\Shop").await.unwrap();
        let left: Vec<String> = state.lock().unwrap().iter().map(|p| p.path.clone()).collect();
        assert_eq!(left, ["/w/shop"]);
    }
}
