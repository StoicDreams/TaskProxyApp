//! Language packs: which language server Task Proxy starts for which files (services/lsp.rs), and how to install it.
//!
//! A pack is a short description, not code: the files it covers, the server's command and settings, and the steps
//! that install or update the server, shown with Run buttons in the Plugins tool's Languages tab. Packs are listed in
//! a catalog beside the plugin catalog, signed with the same key as app updates, and checked before they are saved,
//! so a changed pack on the CDN is never used. Task Proxy never installs a server itself: the steps are the user's to
//! run.
//!
//! Installed packs are kept as their signed JSON in `languages/` in the app-local data folder.
use super::lsp;
use crate::plugins::catalog::{app_public_key, verify};
use crate::prelude::*;
use std::sync::LazyLock;

pub(crate) const CATALOG_URL: &str = "https://cdn.myfi.ws/apps/task-proxy/languages/catalog.json";
/// Packs may only come from here.
const CATALOG_ROOT: &str = "https://cdn.myfi.ws/apps/task-proxy/languages/";
const PACK_MAX_BYTES: usize = 256 * 1024;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PackLanguage {
    /// The LSP language id, such as `rust`.
    pub id: String,
    /// Extensions with their dot, such as `.rs`.
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Whole file names, such as `Cargo.toml`.
    #[serde(default)]
    pub file_names: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PackServer {
    /// The program, found on the PATH (with the user's tool folders) or at one of `paths`.
    pub command: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// Other places the program may be, `~` for the home folder, tried first.
    #[serde(default)]
    pub paths: Vec<String>,
    #[serde(default)]
    pub initialization_options: Option<Value>,
    /// Answers the server's `workspace/configuration` questions.
    #[serde(default)]
    pub settings: Option<Value>,
    /// Arguments that run the program to check the server works, such as `--version`: a program can be found and
    /// still not be the server, as rustup's rust-analyzer before its component is added, or `pwsh` before PowerShell
    /// Editor Services is downloaded. Empty checks only that it is found.
    #[serde(default)]
    pub check: Vec<String>,
}

/// A program the server needs before its own install steps can work, such as rustup for rust-analyzer or the .NET
/// SDK for csharp-ls, and the steps that install it: the Languages tab offers them while it's missing (Erik,
/// 2026-12-04: install steps failed on a computer without them, saying only that a command wasn't found).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PackNeed {
    /// What it's called, as the Languages tab says it: "the .NET 10 SDK".
    pub name: String,
    /// The program, found as a server's is (the user's PATH, then `paths`).
    pub command: String,
    #[serde(default)]
    pub paths: Vec<String>,
    /// Arguments that run it to check it's the one needed, such as `--list-sdks`; it must end well.
    #[serde(default)]
    pub check: Vec<String>,
    /// A pattern a line of the check's output must match (a version, say): without one, ending well is enough.
    #[serde(default)]
    pub expect: Option<String>,
    #[serde(default)]
    pub install: PackSteps,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PackStep {
    pub title: String,
    /// A PowerShell command, run in the Terminal Manager when the user clicks Run.
    pub command: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PackSteps {
    #[serde(default)]
    pub windows: Vec<PackStep>,
    #[serde(default)]
    pub macos: Vec<PackStep>,
    #[serde(default)]
    pub linux: Vec<PackStep>,
}

impl PackSteps {
    fn for_this_os(&self) -> Vec<PackStep> {
        if cfg!(target_os = "windows") {
            self.windows.clone()
        } else if cfg!(target_os = "macos") {
            self.macos.clone()
        } else {
            self.linux.clone()
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LanguagePack {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub homepage: String,
    pub languages: Vec<PackLanguage>,
    pub server: PackServer,
    #[serde(default)]
    pub install: PackSteps,
    #[serde(default)]
    pub update: PackSteps,
    /// What must be installed before `install` can work.
    #[serde(default)]
    pub needs: Vec<PackNeed>,
}

/// A program or path, never a shell line.
fn runs_as_program(command: &str) -> bool {
    !command.is_empty() && !command.chars().any(|ch| "|&;<>`$\"'\n\r".contains(ch))
}

impl LanguagePack {
    pub(crate) fn parse(text: &str) -> Result<LanguagePack, String> {
        let pack: LanguagePack = serde_json::from_str(text)
            .map_err(|err| format!("The language pack could not be read: {}", err))?;
        if !crate::plugins::manifest::is_slug(&pack.id) {
            return Err(format!("{} is not a language pack id.", pack.id));
        }
        if pack.languages.is_empty()
            || pack.languages.iter().any(|language| {
                language.id.is_empty()
                    || language.extensions.iter().any(|ext| !ext.starts_with('.'))
            })
        {
            return Err(format!(
                "{} names no files, or an extension without its dot.",
                pack.name
            ));
        }
        // A program name or path, never a shell line.
        if !runs_as_program(&pack.server.command) {
            return Err(format!("{} has no server command it can run.", pack.name));
        }
        for need in &pack.needs {
            if !runs_as_program(&need.command) {
                return Err(format!("{} needs {}, with no command it can run.", pack.name, need.name));
            }
            if let Some(expect) = &need.expect
                && regex::Regex::new(expect).is_err()
            {
                return Err(format!("{} checks {} with a pattern that can't be read.", pack.name, need.name));
            }
        }
        Ok(pack)
    }

    /// The pack's language id for a file, by its name, then its extension.
    fn language_of(&self, path: &str) -> Option<String> {
        let name = path.rsplit('/').next().unwrap_or(path);
        let lower = name.to_lowercase();
        self.languages
            .iter()
            .find(|language| language.file_names.iter().any(|file| file == name))
            .or_else(|| {
                self.languages.iter().find(|language| {
                    language
                        .extensions
                        .iter()
                        .any(|ext| lower.ends_with(&ext.to_lowercase()))
                })
            })
            .map(|language| language.id.clone())
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LanguageCatalogEntry {
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    /// The extensions it covers, to show before installing.
    #[serde(default)]
    pub extensions: Vec<String>,
    /// Where the pack is, and its signature (minisign's, as base64).
    pub pack: String,
    pub pack_signature: String,
}

/// Checks a downloaded pack against its catalog entry and signature.
pub(crate) fn verify_pack(
    entry: &LanguageCatalogEntry,
    body: &[u8],
    public_key: &str,
) -> Result<LanguagePack, String> {
    verify(body, &entry.pack_signature, public_key).map_err(|_| {
        String::from("The signature does not match, so the language pack was not installed.")
    })?;
    let text =
        std::str::from_utf8(body).map_err(|_| String::from("The language pack is not text."))?;
    let pack = LanguagePack::parse(text)?;
    if pack.id != entry.id || pack.version != entry.version {
        return Err(format!(
            "The catalog lists {} {}, but the download is {} {}.",
            entry.id, entry.version, pack.id, pack.version
        ));
    }
    Ok(pack)
}

/* ---- Installed packs ---- */

/// The installed packs, read once and again after each install or removal.
static INSTALLED: LazyLock<Mutex<Option<Vec<LanguagePack>>>> = LazyLock::new(|| Mutex::new(None));
static FOLDER: LazyLock<Mutex<Option<PathBuf>>> = LazyLock::new(|| Mutex::new(None));

fn folder(app: &AppCtx) -> Result<PathBuf, String> {
    let folder = app
        .data_dir()
        .map_err(|err| format!("Languages: {}", err))?
        .join("languages");
    if let Ok(mut known) = FOLDER.lock() {
        *known = Some(folder.clone());
    }
    Ok(folder)
}

fn read_installed(folder: &Path) -> Vec<LanguagePack> {
    let mut packs: Vec<LanguagePack> = fs::read_dir(folder)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.path().extension().is_some_and(|ext| ext == "json"))
                .filter_map(|entry| fs::read_to_string(entry.path()).ok())
                .filter_map(|text| LanguagePack::parse(&text).ok())
                .collect()
        })
        .unwrap_or_default();
    packs.sort_by(|a, b| a.name.cmp(&b.name));
    packs
}

fn installed() -> Vec<LanguagePack> {
    let mut cache = match INSTALLED.lock() {
        Ok(cache) => cache,
        Err(_) => return Vec::new(),
    };
    if cache.is_none() {
        let folder = FOLDER.lock().ok().and_then(|folder| folder.clone());
        *cache = Some(
            folder
                .map(|folder| read_installed(&folder))
                .unwrap_or_default(),
        );
    }
    cache.clone().unwrap_or_default()
}

fn forget_installed() {
    if let Ok(mut cache) = INSTALLED.lock() {
        *cache = None;
    }
}

/// Finds the installed packs' folder, as the app starts.
pub(crate) fn init(app: &AppCtx) {
    let _ = folder(app);
    forget_installed();
}

/// The installed pack for a file, with the file's language id.
pub(crate) fn pack_for(path: &str) -> Option<(LanguagePack, String)> {
    installed()
        .into_iter()
        .find_map(|pack| pack.language_of(path).map(|language| (pack, language)))
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

/// Where the pack's server is: one of its `paths`, or its command on the PATH with the user's tool folders.
pub(crate) fn find_server(pack: &LanguagePack) -> Option<PathBuf> {
    find_program(&pack.server.command, &pack.server.paths)
}

/// A program by its name or path: at one of `paths` (`~` for the home folder), else on the PATH a program started now
/// gets.
pub(crate) fn find_program(command: &str, paths: &[String]) -> Option<PathBuf> {
    let home = home();
    let expand = |path: &str| match (path.strip_prefix("~/"), &home) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => PathBuf::from(path),
    };
    let executable = |path: &Path| {
        if cfg!(windows) && path.extension().is_none() {
            ["exe", "cmd", "bat"]
                .iter()
                .map(|ext| path.with_extension(ext))
                .find(|path| path.is_file())
        } else {
            path.is_file().then(|| path.to_path_buf())
        }
    };
    if let Some(found) = paths.iter().find_map(|path| executable(&expand(path))) {
        return Some(found);
    }
    let name = command;
    let command = Path::new(name);
    if command.components().count() > 1 {
        return executable(&expand(name));
    }
    // The PATH a program started now gets, with the user's tool folders, so a server installed since Task Proxy
    // started is found
    let path = crate::user_env::user_path();
    std::env::split_paths(&path).find_map(|folder| executable(&folder.join(command)))
}

/// Why a pack's server can't be used.
#[derive(Debug, PartialEq)]
pub(crate) enum ServerProblem {
    Missing,
    /// Found, but its check failed: what it said, or how it ended.
    Fails(String),
}

/// How long a server's check may take.
const CHECK_TIMEOUT: Duration = Duration::from_secs(10);

/// Finds the pack's server, and runs its check when it has one.
pub(crate) fn check_server(pack: &LanguagePack) -> Result<PathBuf, ServerProblem> {
    let program = find_server(pack).ok_or(ServerProblem::Missing)?;
    if pack.server.check.is_empty() {
        return Ok(program);
    }
    run_check(&program, &pack.server.check, &pack.server.command).map_err(ServerProblem::Fails)?;
    Ok(program)
}

/// Runs `program` with `args` to check it, as long as `CHECK_TIMEOUT` at most: what it printed when it ended well,
/// else why it didn't (its last line, or how it ended), `name` saying which program.
pub(crate) fn run_check(program: &Path, args: &[String], name: &str) -> Result<String, String> {
    let mut child = create_command(&program.to_string_lossy())
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|err| err.to_string())?;
    // Read as it runs, so a check that prints a lot can't fill its pipe and wait forever.
    let read = |pipe: Option<Box<dyn io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_string(&mut text);
            }
            text
        })
    };
    let out = read(child.stdout.take().map(|pipe| Box::new(pipe) as Box<dyn io::Read + Send>));
    let err = read(child.stderr.take().map(|pipe| Box::new(pipe) as Box<dyn io::Read + Send>));
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < CHECK_TIMEOUT => std::thread::sleep(Duration::from_millis(20)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("{name} took too long to answer its check."));
            }
        }
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    if status.success() {
        return Ok(out);
    }
    let said = last_line(&err).or_else(|| last_line(&out));
    Err(said.unwrap_or_else(|| match status.code() {
        Some(code) => format!("{name} ended with exit code {code}."),
        None => format!("{name} was stopped."),
    }))
}

/// Whether what a pack needs is installed: found, its check ending well, and a line of what it printed matching
/// what's expected.
pub(crate) fn need_met(need: &PackNeed) -> bool {
    let Some(program) = find_program(&need.command, &need.paths) else { return false };
    if need.check.is_empty() {
        return true;
    }
    let Ok(out) = run_check(&program, &need.check, &need.command) else { return false };
    match need.expect.as_deref().map(regex::Regex::new) {
        Some(Ok(pattern)) => out.lines().any(|line| pattern.is_match(without_colors(line).trim())),
        Some(Err(_)) => false,
        None => true,
    }
}

/// The last line of a program's output with something on it, without the codes that color terminal text.
pub(crate) fn last_line(text: &str) -> Option<String> {
    text.lines()
        .map(|line| without_colors(line).trim().to_string())
        .rfind(|line| !line.is_empty())
}

/// Text without ANSI escape sequences, such as the colors PowerShell puts on its errors.
pub(crate) fn without_colors(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            out.push(ch);
            continue;
        }
        if chars.peek() == Some(&'[') {
            chars.next();
            // Parameters and intermediates, up to the final letter.
            for next in chars.by_ref() {
                if ('@'..='~').contains(&next) {
                    break;
                }
            }
        } else {
            chars.next();
        }
    }
    out
}

/* ---- Downloads ---- */

async fn download(url: &str) -> Result<Vec<u8>, String> {
    if !url.starts_with(CATALOG_ROOT) {
        return Err(format!(
            "The catalog points outside the language catalog: {}",
            url
        ));
    }
    crate::plugins::catalog::download_limited(url, PACK_MAX_BYTES).await
}

pub(crate) fn read_catalog(body: &[u8]) -> Result<Vec<LanguageCatalogEntry>, String> {
    let entries: Vec<Value> = serde_json::from_slice(body)
        .map_err(|err| format!("The language catalog could not be read: {}", err))?;
    Ok(entries
        .into_iter()
        .filter_map(|entry| serde_json::from_value(entry).ok())
        .collect())
}

/* ---- Commands ---- */

/// An installed pack as the Languages tab shows it.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InstalledLanguage {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    pub homepage: String,
    pub extensions: Vec<String>,
    pub command: String,
    /// Where its server was found, or None when it wasn't, or it doesn't run.
    pub server: Option<String>,
    /// Why a server that was found doesn't run, from its check.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
    pub install: Vec<PackStep>,
    pub update: Vec<PackStep>,
    /// What it needs that isn't installed, each with its steps on this computer.
    pub needs: Vec<MissingNeed>,
}

/// Something a pack needs that isn't installed, and the steps that install it here.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MissingNeed {
    pub name: String,
    pub install: Vec<PackStep>,
}

fn shown(pack: &LanguagePack) -> InstalledLanguage {
    let (server, problem) = match check_server(pack) {
        Ok(path) => (Some(path.to_string_lossy().into_owned()), None),
        Err(ServerProblem::Missing) => (None, None),
        Err(ServerProblem::Fails(why)) => (None, Some(why)),
    };
    InstalledLanguage {
        id: pack.id.clone(),
        name: pack.name.clone(),
        version: pack.version.clone(),
        description: pack.description.clone(),
        homepage: pack.homepage.clone(),
        extensions: pack
            .languages
            .iter()
            .flat_map(|language| {
                language
                    .extensions
                    .iter()
                    .chain(language.file_names.iter())
                    .cloned()
            })
            .collect(),
        command: pack.server.command.clone(),
        server,
        problem,
        install: pack.install.for_this_os(),
        update: pack.update.for_this_os(),
        needs: pack
            .needs
            .iter()
            .filter(|need| !need_met(need))
            .map(|need| MissingNeed { name: need.name.clone(), install: need.install.for_this_os() })
            .collect(),
    }
}

pub(crate) async fn language_installed(
    app_handle: AppCtx,
) -> Result<Vec<InstalledLanguage>, String> {
    folder(&app_handle)?;
    task::spawn_blocking(|| installed().iter().map(shown).collect())
        .await
        .map_err(|err| err.to_string())
}

pub(crate) async fn language_catalog() -> Result<Vec<LanguageCatalogEntry>, String> {
    read_catalog(&download(CATALOG_URL).await?)
}

/// Installs, or updates, a pack from the catalog, after checking its signature.
pub(crate) async fn language_install(
    app_handle: AppCtx,
    id: String,
) -> Result<InstalledLanguage, String> {
    let catalog = read_catalog(&download(CATALOG_URL).await?)?;
    let entry = catalog
        .into_iter()
        .find(|entry| entry.id == id)
        .ok_or_else(|| format!("{} is not in the language catalog.", id))?;
    let body = download(&entry.pack).await?;
    let pack = verify_pack(&entry, &body, &app_public_key(&app_handle)?)?;
    let folder = folder(&app_handle)?;
    fs::create_dir_all(&folder).map_err(|err| format!("Languages: {}", err))?;
    write_atomic(&folder.join(format!("{}.json", pack.id)), &body)
        .map_err(|err| format!("Languages: {}", err))?;
    forget_installed();
    // A server started from the old version stops, and starts again from the new one.
    lsp::stop_pack(&pack.id);
    Ok(shown(&pack))
}

pub(crate) async fn language_remove(app_handle: AppCtx, id: String) -> Result<(), String> {
    if !crate::plugins::manifest::is_slug(&id) {
        return Err(format!("{} is not a language pack id.", id));
    }
    let file = folder(&app_handle)?.join(format!("{}.json", id));
    if file.exists() {
        fs::remove_file(&file).map_err(|err| format!("Languages: {}", err))?;
    }
    forget_installed();
    lsp::stop_pack(&id);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a pack needs is met when found, its check ends well and a line of it matches what's expected; a pack
    /// whose need can't run, or whose pattern can't be read, is refused.
    #[test]
    fn a_packs_needs_are_checked_and_shown_when_missing() {
        let need = |command: &str, expect: Option<&str>| PackNeed {
            name: String::from("Git"),
            command: command.into(),
            check: vec![String::from("--version")],
            expect: expect.map(String::from),
            ..PackNeed::default()
        };
        assert!(need_met(&need("git", Some(r"^git version \d"))));
        assert!(!need_met(&need("git", Some(r"^git version 999\."))), "too old");
        assert!(!need_met(&need("no-such-program-for-task-proxy", None)), "missing");
        let pack = |need: &str| format!(r#"{{ "id": "x", "name": "X", "version": "2.0.0", "languages": [{{ "id": "x", "extensions": [".x"] }}], "server": {{ "command": "x" }}, "needs": [{need}] }}"#);
        assert!(LanguagePack::parse(&pack(r#"{ "name": "Git", "command": "git", "expect": "^git" }"#)).is_ok());
        assert!(LanguagePack::parse(&pack(r#"{ "name": "Git", "command": "git; rm -rf ~" }"#)).is_err());
        assert!(LanguagePack::parse(&pack(r#"{ "name": "Git", "command": "git", "expect": "(" }"#)).is_err());
        let missing = shown(&LanguagePack::parse(&pack(r#"{ "name": "Nothing", "command": "no-such-program-for-task-proxy", "install": { "windows": [{ "title": "I", "command": "i" }], "macos": [{ "title": "I", "command": "i" }], "linux": [{ "title": "I", "command": "i" }] } }"#)).unwrap()).needs;
        assert_eq!(missing.len(), 1);
        assert_eq!((missing[0].name.as_str(), missing[0].install.len()), ("Nothing", 1));
    }

    fn pack() -> String {
        serde_json::json!({
            "id": "rust", "name": "Rust", "version": "2.1.0",
            "languages": [{ "id": "rust", "extensions": [".rs"] }, { "id": "toml", "extensions": [".toml"], "fileNames": ["Cargo.lock"] }],
            "server": { "command": "rust-analyzer", "paths": ["~/.cargo/bin/rust-analyzer"] },
            "install": { "linux": [{ "title": "Install", "command": "rustup component add rust-analyzer" }] },
        })
        .to_string()
    }

    #[test]
    fn a_pack_names_the_language_of_each_file() {
        let pack = LanguagePack::parse(&pack()).unwrap();
        assert_eq!(pack.language_of("src/main.rs").as_deref(), Some("rust"));
        assert_eq!(pack.language_of("Cargo.toml").as_deref(), Some("toml"));
        assert_eq!(pack.language_of("Cargo.lock").as_deref(), Some("toml"));
        assert_eq!(pack.language_of("MAIN.RS").as_deref(), Some("rust"));
        assert_eq!(pack.language_of("readme.md"), None);
    }

    #[test]
    fn a_pack_that_could_run_a_shell_line_or_names_no_files_is_refused() {
        let mut value: Value = serde_json::from_str(&pack()).unwrap();
        value["server"]["command"] = Value::from("rust-analyzer; rm -rf ~");
        assert!(LanguagePack::parse(&value.to_string()).is_err());
        let mut value: Value = serde_json::from_str(&pack()).unwrap();
        value["languages"] = serde_json::json!([]);
        assert!(LanguagePack::parse(&value.to_string()).is_err());
        let mut value: Value = serde_json::from_str(&pack()).unwrap();
        value["languages"][0]["extensions"] = serde_json::json!(["rs"]);
        assert!(LanguagePack::parse(&value.to_string()).is_err());
        let mut value: Value = serde_json::from_str(&pack()).unwrap();
        value["id"] = Value::from("../x");
        assert!(LanguagePack::parse(&value.to_string()).is_err());
    }

    #[test]
    fn a_pack_is_only_used_when_its_signature_and_catalog_entry_match() {
        let entry = LanguageCatalogEntry {
            id: String::from("rust"),
            name: String::from("Rust"),
            version: String::from("2.1.0"),
            description: String::new(),
            extensions: vec![String::from(".rs")],
            pack: format!("{}rust/2.1.0/pack.json", CATALOG_ROOT),
            pack_signature: String::from("bm90IGEgc2lnbmF0dXJl"),
        };
        // A signature that isn't one is refused before the pack is read.
        assert!(verify_pack(&entry, pack().as_bytes(), "bm90IGEga2V5").is_err());
    }

    #[test]
    fn installed_packs_are_read_from_their_folder_skipping_what_isnt_one() {
        let folder = std::env::temp_dir().join(format!("languages-{}", Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        fs::write(folder.join("rust.json"), pack()).unwrap();
        fs::write(folder.join("broken.json"), "{").unwrap();
        fs::write(folder.join("notes.txt"), "x").unwrap();
        let packs = read_installed(&folder);
        assert_eq!(
            packs
                .iter()
                .map(|pack| pack.id.as_str())
                .collect::<Vec<_>>(),
            vec!["rust"]
        );
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn the_server_is_found_at_one_of_its_paths_first() {
        let folder = std::env::temp_dir().join(format!("languages-server-{}", Uuid::new_v4()));
        fs::create_dir_all(&folder).unwrap();
        let program = folder.join(if cfg!(windows) {
            "fake-ls.exe"
        } else {
            "fake-ls"
        });
        fs::write(&program, "").unwrap();
        let mut pack = LanguagePack::parse(&pack()).unwrap();
        pack.server.command = String::from("no-such-language-server-anywhere");
        pack.server.paths = vec![folder.join("fake-ls").to_string_lossy().into_owned()];
        assert_eq!(find_server(&pack), Some(program));
        pack.server.paths.clear();
        assert_eq!(find_server(&pack), None);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn what_a_server_says_is_read_without_its_colors() {
        assert_eq!(
            last_line("\u{1b}[31;1mWrite-Error: \u{1b}[31;1mNot downloaded yet.\u{1b}[0m\n\n")
                .as_deref(),
            Some("Write-Error: Not downloaded yet.")
        );
        assert_eq!(last_line(" \n\t\n"), None);
    }

    #[cfg(unix)]
    #[test]
    fn a_server_that_is_found_but_fails_its_check_says_why() {
        // The shell stands in for a server, so no test writes a program and runs it, which a process another test
        // starts at that moment can make fail with "Text file busy".
        let mut pack = LanguagePack::parse(&pack()).unwrap();
        pack.server.command = String::from("no-such-language-server-anywhere");
        pack.server.paths = vec![String::from("/bin/sh")];
        let shell = PathBuf::from("/bin/sh");
        // Without a check, being found is enough.
        assert_eq!(check_server(&pack), Ok(shell.clone()));
        // As rustup's proxy says for a component that isn't installed.
        pack.server.check = vec![
            String::from("-c"),
            String::from("echo starting; echo \"error: Unknown binary 'proxy-ls'\" >&2; exit 1"),
        ];
        assert_eq!(
            check_server(&pack),
            Err(ServerProblem::Fails(String::from(
                "error: Unknown binary 'proxy-ls'"
            )))
        );
        assert_eq!(shown(&pack).server, None);
        assert_eq!(
            shown(&pack).problem.as_deref(),
            Some("error: Unknown binary 'proxy-ls'")
        );
        pack.server.check = vec![String::from("-c"), String::from("echo 'proxy-ls 1.0'")];
        assert_eq!(check_server(&pack), Ok(shell));
        pack.server.check = vec![String::from("-c"), String::from("exit 3")];
        assert_eq!(
            check_server(&pack),
            Err(ServerProblem::Fails(String::from(
                "no-such-language-server-anywhere ended with exit code 3."
            )))
        );
        pack.server.paths = vec![String::from("/no/such/folder/proxy-ls")];
        assert_eq!(check_server(&pack), Err(ServerProblem::Missing));
    }

    #[test]
    fn the_catalog_skips_entries_it_cannot_read() {
        let body = serde_json::json!([
            { "id": "rust", "name": "Rust", "version": "2.1.0", "pack": "x", "packSignature": "y" },
            { "id": "new-kind" },
        ]);
        let entries = read_catalog(body.to_string().as_bytes()).unwrap();
        assert_eq!(entries.len(), 1);
    }
}
