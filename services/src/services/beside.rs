//! Working beside a team's own tools: the open project, a file of it (at a line), or one of its repositories opened in
//! VS Code or GitKraken, started as the user would start them (their environment now, in a group of their own, so
//! they carry on when Task Proxy closes). Only from this computer's window.

use crate::app::AppCtx;
use crate::os::{Os, Spec};
use std::path::Path;

/// The tools Task Proxy opens things in: their id, name, command, and where they're installed when not on the PATH.
pub(crate) fn tool(id: &str) -> Option<(&'static str, &'static str, Vec<String>)> {
    match id {
        "vscode" => Some((
            "VS Code",
            "code",
            vec![
                String::from("~/AppData/Local/Programs/Microsoft VS Code/bin/code.cmd"),
                String::from("/Applications/Visual Studio Code.app/Contents/Resources/app/bin/code"),
                String::from("/usr/share/code/bin/code"),
                String::from("/snap/bin/code"),
                String::from("/var/lib/flatpak/exports/bin/com.visualstudio.code"),
            ],
        )),
        "gitkraken" => Some((
            "GitKraken",
            "gitkraken",
            vec![
                String::from("~/AppData/Local/gitkraken/gitkraken.exe"),
                String::from("/Applications/GitKraken.app/Contents/MacOS/GitKraken"),
                String::from("/usr/share/gitkraken/gitkraken"),
                String::from("/snap/bin/gitkraken"),
                String::from("/var/lib/flatpak/exports/bin/com.axosoft.GitKraken"),
            ],
        )),
        _ => None,
    }
}

/// The arguments that open `root` (the project's folder), a `file` of it at `line`, or the repository `repo` (a folder
/// of the project, "" for its root), in `tool`.
pub(crate) fn args_for(tool: &str, root: &Path, file: Option<&str>, line: Option<u32>, repo: Option<&str>) -> Vec<String> {
    let inside = |p: &str| root.join(p).to_string_lossy().to_string();
    match tool {
        "gitkraken" => vec![String::from("--path"), inside(repo.unwrap_or_default())],
        _ => {
            let mut args = vec![root.to_string_lossy().to_string()];
            if let Some(file) = file.filter(|f| !f.is_empty()) {
                args.push(String::from("-g"));
                args.push(match line {
                    Some(line) => format!("{}:{line}", inside(file)),
                    None => inside(file),
                });
            }
            args
        }
    }
}

/// Opens the open project (a `file` of it at `line`, or its repository `repo`) in `tool` (`vscode` or `gitkraken`).
pub async fn open_in_tool(app: &AppCtx, tool_id: String, file: Option<String>, line: Option<u32>, repo: Option<String>) -> Result<(), String> {
    let (name, command, paths) = tool(&tool_id).ok_or_else(|| format!("Task Proxy can't open things in {tool_id}."))?;
    let root = super::logs::root(app).map_err(|_| String::from("Open a project first."))?;
    for path in file.iter().chain(repo.iter()).filter(|p| !p.is_empty()) {
        crate::common::safe_relative_path(path).map_err(|_| format!("{path} isn't a path inside the project."))?;
    }
    let os = crate::os::of(app);
    let vars = super::project_env::for_project(app, &root).await;
    crate::app::spawn_blocking(move || {
        let program = super::languages::find_program(os.as_ref(), command, &paths).ok_or_else(|| format!("{name} isn't installed on this computer (Task Proxy looked for {command})."))?;
        let spec = Spec::new(program.to_string_lossy()).args(args_for(&tool_id, &root, file.as_deref(), line, repo.as_deref())).cwd(&root).project_vars(&vars).own_group();
        start(os.as_ref(), &spec).map_err(|err| format!("{name} couldn't be started: {err}"))
    })
    .await
    .map_err(|err| err.to_string())?
}

/// Starts `spec`, waited for on a thread of its own so it's never left a zombie.
fn start(os: &dyn Os, spec: &Spec) -> Result<(), String> {
    let mut started = os.start_blocking(spec).map_err(|err| err.to_string())?;
    std::thread::spawn(move || started.process.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_or_repository_is_opened_with_its_tools_arguments() {
        let root = Path::new("/work/shop");
        assert_eq!(args_for("vscode", root, None, None, None), ["/work/shop"]);
        assert_eq!(args_for("vscode", root, Some("src/app.ts"), Some(12), None), ["/work/shop", "-g", "/work/shop/src/app.ts:12"]);
        assert_eq!(args_for("gitkraken", root, None, None, Some("libs/ui")), ["--path", "/work/shop/libs/ui"]);
        assert_eq!(args_for("gitkraken", root, None, None, None), ["--path", "/work/shop/"]);
        assert!(tool("emacs").is_none());
    }

    /// The tool is found on the PATH a new session gets and started in the project's folder; one not installed says so.
    #[tokio::test]
    async fn vs_code_is_started_at_the_file_and_a_missing_tool_says_so() {
        let dir = tempfile::tempdir().unwrap();
        let (app, _) = crate::app::tests::test_app(dir.path());
        let root = dir.path().join("repo");
        std::fs::create_dir_all(&root).unwrap();
        app.state::<crate::datatypes::CurrentProject>().lock().unwrap().path = root.to_string_lossy().to_string();
        let played = crate::os::play(&app);
        let missing = open_in_tool(&app, String::from("vscode"), None, None, None).await.unwrap_err();
        assert!(missing.contains("VS Code isn't installed"), "{missing}");
        played.program("code", |_| 0);
        open_in_tool(&app, String::from("vscode"), Some(String::from("src/app.ts")), Some(3), None).await.unwrap();
        let call = played.calls_of("code").pop().unwrap();
        assert_eq!(call.args, [root.to_string_lossy().to_string(), String::from("-g"), format!("{}:3", root.join("src/app.ts").to_string_lossy())]);
        let outside = open_in_tool(&app, String::from("vscode"), Some(String::from("../secret")), None, None).await.unwrap_err();
        assert!(outside.contains("isn't a path inside"), "{outside}");
    }
}
