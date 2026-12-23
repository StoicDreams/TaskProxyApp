//! Every dependency of the open project in one list: npm (`package.json`, versions from `package-lock.json`), Cargo
//! (`Cargo.toml`, versions from `Cargo.lock`), NuGet (`*.csproj`'s `PackageReference`s, and central package
//! management's `Directory.Packages.props` `PackageVersion`s, whose projects name packages without versions) and pip
//! (`requirements.txt`), found in the project's folder and its folders (git-ignored ones left out). Each is looked up
//! in its registry for the newest version that fits its range and the newest overall, and in OSV
//! (`api.osv.dev`) for notices against the version used, with the version that fixes each. An update runs the package
//! manager's own command in Terminals, in the folder of the file that names it: on a branch of its own if asked (the
//! commit message drafted), and with the project's tests run after if asked. Before updating, the release notes
//! between the two versions are read (`dependency_notes`): the releases of the package's GitHub repository, as its
//! registry names it, else a link to its changelog. A check's results are kept with the project (`RESULTS_FILE`), so
//! they're shown when it's next opened (`dependencies_saved`), here or on a teammate's computer.

use crate::app::AppCtx;
use crate::os::{HttpGet, HttpSend};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

/// The project's file keeping its last check: `{checked, dependencies}`, when it was made (ms) and its rows as
/// `look_up` gives them.
pub const RESULTS_FILE: &str = ".taskproxy/dependencies.json";

/// The most dependencies looked up at once.
const AT_ONCE: usize = 8;
/// The most of a registry's answer read.
const MOST: usize = 8 * 1024 * 1024;

/// A dependency as a project's file names it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dependency {
    /// `npm`, `cargo`, `nuget` or `pip`.
    pub manager: &'static str,
    /// The file naming it, from the project's folder.
    pub file: String,
    pub name: String,
    /// The range the file asks for (`^1.2.0`, `1.2`, `13.0.1`, `==2.31.0`).
    pub range: String,
    /// The version used: locked or installed, else the range's own version.
    pub current: String,
    pub dev: bool,
    /// The .NET frameworks it must support (NuGet's: its project's, or every project's under central package
    /// management's file), none when not known.
    pub frameworks: Vec<String>,
}

/// A version's numbers, a pre-release's left out (and never offered).
fn version(text: &str) -> Option<semver::Version> {
    let text = text.trim().trim_start_matches(['v', '=', '^', '~', '>', '<', ' ']);
    let parts: Vec<&str> = text.split(['.', '-', '+']).collect();
    let n = |i: usize| parts.get(i).and_then(|p| p.parse::<u64>().ok());
    let v = semver::Version::new(n(0)?, n(1).unwrap_or(0), n(2).unwrap_or(0));
    Some(v)
}

/// Whether `v` fits `range` as its package manager reads it: npm's and Cargo's ranges (a bare version is `^` for
/// Cargo, exact for npm), NuGet's (a bare version: that version or later), pip's (`==`, `>=`, `~=`).
pub fn fits(manager: &str, range: &str, v: &semver::Version) -> bool {
    let range = range.trim();
    if range.is_empty() || range == "*" || range == "latest" || range.starts_with("workspace:") || range.starts_with("file:") || range.contains("://") {
        return true;
    }
    match manager {
        "pip" => {
            let parts: Vec<&str> = range.split(',').map(str::trim).collect();
            parts.iter().all(|p| {
                if let Some(rest) = p.strip_prefix("==") {
                    version(rest).is_some_and(|r| r == *v)
                } else if let Some(rest) = p.strip_prefix(">=") {
                    version(rest).is_some_and(|r| *v >= r)
                } else if let Some(rest) = p.strip_prefix("~=") {
                    version(rest).is_some_and(|r| *v >= r && v.major == r.major)
                } else if let Some(rest) = p.strip_prefix('<') {
                    version(rest.trim_start_matches('=')).is_some_and(|r| *v < r)
                } else {
                    true
                }
            })
        }
        "nuget" => {
            if range.starts_with('[') || range.starts_with('(') {
                // ([1.0,2.0) and the like: inside its bounds)
                let inner = range.trim_matches(['[', ']', '(', ')']);
                let mut bounds = inner.split(',');
                let low = bounds.next().and_then(version);
                let high = bounds.next().and_then(version);
                low.is_none_or(|l| *v >= l) && high.is_none_or(|h| if range.ends_with(']') { *v <= h } else { *v < h })
            } else {
                version(range).is_some_and(|r| *v >= r && v.major == r.major)
            }
        }
        _ => {
            let bare = range.chars().next().is_some_and(|c| c.is_ascii_digit());
            let text = if bare && manager == "npm" { format!("={range}") } else { range.split_whitespace().collect::<Vec<_>>().join(", ") };
            semver::VersionReq::parse(&text).is_ok_and(|req| req.matches(v))
        }
    }
}

/// How far `to` is from `from`: `major`, `minor`, `patch`, or empty when it isn't newer.
pub fn step(from: &semver::Version, to: &semver::Version) -> &'static str {
    if to <= from {
        ""
    } else if to.major != from.major || (from.major == 0 && to.minor != from.minor) {
        "major"
    } else if to.minor != from.minor {
        "minor"
    } else {
        "patch"
    }
}

/// npm's dependencies in `package.json`, with the versions `package-lock.json` (beside it) installed.
pub fn read_npm(file: &str, text: &str, lock: Option<&str>) -> Vec<Dependency> {
    let Ok(json) = serde_json::from_str::<Value>(text) else { return Vec::new() };
    let lock: Value = lock.and_then(|l| serde_json::from_str(l).ok()).unwrap_or(Value::Null);
    let mut out = Vec::new();
    for (section, dev) in [("dependencies", false), ("devDependencies", true)] {
        for (name, range) in json[section].as_object().into_iter().flatten() {
            let range = range.as_str().unwrap_or_default().to_string();
            let locked = lock["packages"][format!("node_modules/{name}")]["version"].as_str().or(lock["dependencies"][name]["version"].as_str());
            let current = locked.map(String::from).or_else(|| version(&range).map(|v| v.to_string())).unwrap_or_default();
            out.push(Dependency { manager: "npm", file: file.to_string(), name: name.clone(), range, current, dev, frameworks: Vec::new() });
        }
    }
    out
}

/// Cargo's dependencies in `Cargo.toml` (and its workspace's), with the versions `Cargo.lock` locked.
pub fn read_cargo(file: &str, text: &str, lock: Option<&str>) -> Vec<Dependency> {
    let Ok(doc) = text.parse::<toml::Table>() else { return Vec::new() };
    let locked: BTreeMap<String, String> = lock
        .and_then(|l| l.parse::<toml::Table>().ok())
        .and_then(|t| t.get("package").and_then(|p| p.as_array()).cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|p| Some((p.get("name")?.as_str()?.to_string(), p.get("version")?.as_str()?.to_string())))
        .collect();
    let mut out = Vec::new();
    let mut section = |table: Option<&toml::Value>, dev: bool| {
        for (name, spec) in table.and_then(|t| t.as_table()).into_iter().flatten() {
            // (A path, git or workspace dependency has no registry version)
            let range = match spec {
                toml::Value::String(v) => v.clone(),
                toml::Value::Table(t) if t.contains_key("path") || t.contains_key("git") || t.contains_key("workspace") => continue,
                toml::Value::Table(t) => t.get("version").and_then(|v| v.as_str()).unwrap_or_default().to_string(),
                _ => continue,
            };
            let package = match spec {
                toml::Value::Table(t) => t.get("package").and_then(|p| p.as_str()).unwrap_or(name).to_string(),
                _ => name.clone(),
            };
            let current = locked.get(&package).cloned().or_else(|| version(&range).map(|v| v.to_string())).unwrap_or_default();
            out.push(Dependency { manager: "cargo", file: file.to_string(), name: package, range, current, dev, frameworks: Vec::new() });
        }
    };
    section(doc.get("dependencies"), false);
    section(doc.get("dev-dependencies"), true);
    section(doc.get("workspace").and_then(|w| w.get("dependencies")), false);
    out
}

/// NuGet's `PackageReference`s in a `.csproj`.
pub fn read_nuget(file: &str, text: &str) -> Vec<Dependency> {
    static REF: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"(?s)<PackageReference\s+(?:[^>]*?\s)?Include="([^"]+)"[^>]*?(?:Version="([^"]*)"[^>]*?)?/?>(?:\s*<Version>([^<]*)</Version>)?"#).expect("a reference"));
    REF.captures_iter(text)
        .filter_map(|c| {
            let range = c.get(2).or(c.get(3)).map(|m| m.as_str().to_string())?;
            let current = version(&range).map(|v| v.to_string()).unwrap_or_default();
            Some(Dependency { manager: "nuget", file: file.to_string(), name: c[1].to_string(), range, current, dev: false, frameworks: Vec::new() })
        })
        .collect()
}

/// The name of central package management's file, where a repository's NuGet versions are set for its projects.
pub const NUGET_PROPS: &str = "Directory.Packages.props";

/// Central package management's `PackageVersion`s in a `Directory.Packages.props` (its projects' `PackageReference`s
/// name no version, so they were never listed, 2026-12-11).
pub fn read_nuget_props(file: &str, text: &str) -> Vec<Dependency> {
    static ELEMENT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"<PackageVersion\b[^>]*>"#).expect("an element"));
    static ATTRIBUTE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"\b(Include|Version)="([^"]*)""#).expect("an attribute"));
    ELEMENT
        .find_iter(text)
        .filter_map(|m| {
            let (mut name, mut range) = (None, None);
            for c in ATTRIBUTE.captures_iter(m.as_str()) {
                match &c[1] {
                    "Include" => name = Some(c[2].to_string()),
                    _ => range = Some(c[2].to_string()),
                }
            }
            let (name, range) = (name?, range?);
            let current = version(&range).map(|v| v.to_string()).unwrap_or_default();
            Some(Dependency { manager: "nuget", file: file.to_string(), name, range, current, dev: false, frameworks: Vec::new() })
        })
        .collect()
}

/// pip's requirements, a line each (`name==1.2`, `name>=1.0`, comments and options left out).
pub fn read_pip(file: &str, text: &str) -> Vec<Dependency> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or_default().trim())
        .filter(|l| !l.is_empty() && !l.starts_with('-'))
        .filter_map(|l| {
            let at = l.find(['=', '>', '<', '~', '!', ';', '[', ' ']).unwrap_or(l.len());
            let name = l[..at].trim().to_string();
            let range = l[at..].split(';').next().unwrap_or_default().trim().trim_start_matches(|c: char| c == '[' || c.is_alphanumeric() || c == ']').trim().to_string();
            if name.is_empty() {
                return None;
            }
            let current = range.strip_prefix("==").and_then(version).map(|v| v.to_string()).unwrap_or_default();
            Some(Dependency { manager: "pip", file: file.to_string(), name, range, current, dev: false, frameworks: Vec::new() })
        })
        .collect()
}

/// The largest manifest or lock file read (a big workspace's lock file is a few megabytes).
const MOST_MANIFEST: u64 = 20 * 1024 * 1024;

/// Every dependency the project's files name (git-ignored folders, such as `node_modules` and `target`, left out).
pub fn find(root: &Path) -> Vec<Dependency> {
    let mut out = Vec::new();
    // (Each .NET project's frameworks, by its folder from the root: what its packages must support)
    let mut projects: Vec<(String, Vec<String>)> = Vec::new();
    for entry in ignore::WalkBuilder::new(root).build().flatten().take(100_000) {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.path();
        let Ok(relative) = path.strip_prefix(root) else { continue };
        let relative = relative.to_string_lossy().replace('\\', "/");
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        // (Only the files it reads, and none too big to be one: a project can hold gigabytes of data and builds)
        let known = matches!(name.as_str(), "package.json" | "Cargo.toml" | "requirements.txt" | NUGET_PROPS) || name.ends_with(".csproj");
        if !known || entry.metadata().map_or(true, |m| m.len() > MOST_MANIFEST) {
            continue;
        }
        // (A lock file beside it that's a link out of the project isn't read)
        let read = |p: &Path| std::fs::metadata(p).ok().filter(|m| m.len() <= MOST_MANIFEST).and_then(|_| crate::common::read_project_text(root, p).ok());
        let sibling = |n: &str| read(&path.with_file_name(n));
        let Some(text) = read(path) else { continue };
        match name.as_str() {
            "package.json" => out.extend(read_npm(&relative, &text, sibling("package-lock.json").as_deref())),
            "Cargo.toml" => {
                // (The lock file is the workspace's, beside this one or above it)
                let lock = path.ancestors().skip(1).take_while(|a| a.starts_with(root)).find_map(|a| read(&a.join("Cargo.lock")));
                out.extend(read_cargo(&relative, &text, lock.as_deref()));
            }
            "requirements.txt" => out.extend(read_pip(&relative, &text)),
            NUGET_PROPS => out.extend(read_nuget_props(&relative, &text)),
            n if n.ends_with(".csproj") => {
                let frameworks = frameworks::of_project(root, path, &text);
                let folder = relative.rsplit_once('/').map_or("", |(f, _)| f).to_string();
                projects.push((folder, frameworks.clone()));
                out.extend(read_nuget(&relative, &text).into_iter().map(|d| Dependency { frameworks: frameworks.clone(), ..d }));
            }
            _ => {}
        }
    }
    // (Central package management sets the versions of every project under its file, so each must be supported)
    for d in out.iter_mut().filter(|d| d.manager == "nuget" && d.file.rsplit('/').next() == Some(NUGET_PROPS)) {
        let folder = d.file.rsplit_once('/').map_or("", |(f, _)| f);
        let mut all: Vec<String> = projects.iter().filter(|(p, _)| folder.is_empty() || p == folder || p.starts_with(&format!("{folder}/"))).flat_map(|(_, f)| f.clone()).collect();
        all.sort();
        all.dedup();
        d.frameworks = all;
    }
    out
}

/// Every dependency of the repositories in `scope` of the project at `root` (`test_runner::repos`: `""` its root),
/// each found in its repository's folder and named from the project's root.
pub fn find_in(root: &Path, scope: &[String]) -> Vec<Dependency> {
    use super::test_runner::repos;
    scope
        .iter()
        .flat_map(|repo| find(&repos::folder(root, repo)).into_iter().map(move |d| Dependency { file: repos::path(repo, &d.file), ..d }))
        .collect()
}

/// NuGet's registration of a package: each version's dependency groups' frameworks, and whether it's listed.
async fn nuget_registration(os: &dyn crate::os::Os, name: &str) -> Option<Vec<(String, bool, Vec<String>)>> {
    let get = |url: String| async move {
        let answer = os.http_get(HttpGet { url, headers: Vec::new(), most: MOST, https_only: true, timeout: Duration::from_secs(20) }).await.ok().filter(|a| a.is_success())?;
        serde_json::from_slice::<Value>(&answer.body).ok()
    };
    let index = get(format!("https://api.nuget.org/v3/registration5-semver1/{}/index.json", name.to_lowercase())).await?;
    let mut pages = Vec::new();
    // (A package with many versions lists its pages by address, newest last: the newest few are enough to choose from)
    let listed: Vec<&Value> = index["items"].as_array().into_iter().flatten().collect();
    for page in listed.iter().rev().take(8) {
        if page["items"].is_array() {
            pages.push((*page).clone());
        } else if let Some(url) = page["@id"].as_str().filter(|u| u.starts_with("https://api.nuget.org/")) {
            pages.push(get(url.to_string()).await?);
        }
    }
    Some(frameworks::registration_versions(&pages))
}

/// Where a package's versions are listed, and how they're read from it.
fn registry(manager: &str, name: &str) -> (String, Vec<(String, String)>) {
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    match manager {
        "npm" => (format!("https://registry.npmjs.org/{}", name.replace('/', "%2F")), vec![(String::from("Accept"), String::from("application/vnd.npm.install-v1+json"))]),
        "cargo" => (format!("https://crates.io/api/v1/crates/{}/versions", enc(name)), Vec::new()),
        "nuget" => (format!("https://api.nuget.org/v3-flatcontainer/{}/index.json", name.to_lowercase()), Vec::new()),
        _ => (format!("https://pypi.org/pypi/{}/json", enc(name)), Vec::new()),
    }
}

/// A registry's answer read as the package's released versions (yanked ones left out).
pub fn versions_in(manager: &str, answer: &Value) -> Vec<semver::Version> {
    let texts: Vec<String> = match manager {
        "npm" => answer["versions"].as_object().map(|v| v.keys().cloned().collect()).unwrap_or_default(),
        "cargo" => answer["versions"].as_array().into_iter().flatten().filter(|v| v["yanked"] != true).filter_map(|v| v["num"].as_str().map(String::from)).collect(),
        "nuget" => answer["versions"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(String::from)).collect(),
        _ => answer["releases"].as_object().map(|r| r.keys().cloned().collect()).unwrap_or_default(),
    };
    texts.iter().filter(|t| !t.contains('-') && !t.chars().any(|c| c.is_ascii_alphabetic())).filter_map(|t| version(t)).collect()
}

/// OSV's name for a package manager's packages.
fn ecosystem(manager: &str) -> &'static str {
    match manager {
        "npm" => "npm",
        "cargo" => "crates.io",
        "nuget" => "NuGet",
        _ => "PyPI",
    }
}

/// An argument of an update command as PowerShell reads it: as written when it's only a package's name and version
/// characters, else quoted, so a name from the project's files (`x;Remove-Item ...`, or npm's `@scope/name`, which
/// PowerShell would read as splatting `$scope`) is never run as code.
fn argument(text: &str) -> String {
    let plain = !text.is_empty() && !text.starts_with(['@', '-']) && text.chars().all(|c| c.is_ascii_alphanumeric() || "._-+/@=".contains(c));
    if plain { text.to_string() } else { crate::common::powershell_quoted(text) }
}

/// The command that updates a dependency to `to`, run in the folder of the file naming it. None for a name starting
/// with `-`, which no package has: quoted, PowerShell won't run it, but the package manager would still read it as
/// one of its options (`--registry=...`).
pub fn update_command(d: &Dependency, to: &str) -> Option<String> {
    if d.name.trim_start().starts_with('-') {
        return None;
    }
    let a = argument;
    Some(match d.manager {
        "npm" => format!("npm install {}{}", a(&format!("{}@{to}", d.name)), if d.dev { " --save-dev" } else { "" }),
        "cargo" if fits("cargo", &d.range, &version(to).unwrap_or(semver::Version::new(0, 0, 0))) => format!("cargo update -p {} --precise {}", a(&d.name), a(to)),
        "cargo" => format!("cargo add {}{}", a(&format!("{}@{to}", d.name)), if d.dev { " --dev" } else { "" }),
        // (Central package management's version, set in its file: `dotnet add package` needs a project, and the file
        // is beside none. The name matched as it is, its regular expression's own characters escaped)
        "nuget" if d.file.rsplit('/').next() == Some(NUGET_PROPS) => {
            let file = crate::common::powershell_quoted(NUGET_PROPS);
            let pattern = crate::common::powershell_quoted(&format!(r#"(<PackageVersion\b[^>]*\bInclude="{}"[^>]*\bVersion=")[^"]*"#, regex::escape(&d.name)));
            format!("(Get-Content -LiteralPath {file} -Raw) -replace {pattern}, {} | Set-Content -LiteralPath {file} -NoNewline", crate::common::powershell_quoted(&format!("${{1}}{to}")))
        }
        "nuget" => format!("dotnet add package {} --version {}", a(&d.name), a(to)),
        _ => format!("pip install {}", a(&format!("{}=={to}", d.name))),
    })
}

/// Looks one dependency up: `{manager, file, name, range, current, dev, inRange, newest, step, vulnerable: [{id,
/// summary, fixed, ...advisory}], notices: [{id, summary, kind, ...advisory}], update?}` (see `advisory`): `notices` are informational advisories (a crate no
/// longer maintained), never counted as vulnerable. With it, whether its registry answered, and whether OSV did.
async fn look_up(app: &AppCtx, d: &Dependency) -> (Value, bool, bool) {
    let os = crate::os::of(app);
    let (url, headers) = registry(d.manager, &d.name);
    let answer = os.http_get(HttpGet { url, headers, most: MOST, https_only: true, timeout: Duration::from_secs(20) }).await;
    // (A package a registry says it doesn't have, as a private one, is an answer too)
    let registry_answered = answer.as_ref().is_ok_and(|a| a.is_success() || a.status == 404);
    let mut versions = answer.ok().filter(|a| a.is_success()).and_then(|a| serde_json::from_slice::<Value>(&a.body).ok()).map(|a| versions_in(d.manager, &a)).unwrap_or_default();
    // (Only NuGet versions listed and supporting each framework the projects build for are offered: the newest
    // ASP.NET Core packages support only the newest .NET)
    if d.manager == "nuget"
        && let Some(registered) = nuget_registration(os.as_ref(), &d.name).await
    {
        versions.retain(|v| {
            let found = registered.iter().find(|(text, _, _)| version(text).as_ref() == Some(v) && !text.contains('-'));
            found.is_none_or(|(_, listed, groups)| *listed && frameworks::supports(groups, &d.frameworks))
        });
    }
    let newest = versions.iter().max().cloned();
    let in_range = versions.iter().filter(|v| fits(d.manager, &d.range, v)).max().cloned();
    // Notices against the version used
    let (mut vulnerable, mut notices) = (Vec::new(), Vec::new());
    let mut osv_answered = d.current.is_empty();
    if !d.current.is_empty() {
        let body = json!({ "version": d.current, "package": { "name": d.name, "ecosystem": ecosystem(d.manager) } }).to_string();
        let send = HttpSend { method: String::from("POST"), url: String::from("https://api.osv.dev/v1/query"), headers: vec![(String::from("Content-Type"), String::from("application/json"))], body: body.into_bytes(), most: MOST, timeout: Duration::from_secs(20), via: None, trust_cert: false };
        if let Ok(reply) = os.http_send(send).await
            && (200..300).contains(&reply.status)
            && let Ok(found) = serde_json::from_slice::<Value>(&reply.body)
        {
            osv_answered = true;
            for v in found["vulns"].as_array().into_iter().flatten() {
                let fixed = v["affected"].as_array().into_iter().flatten().flat_map(|a| a["ranges"].as_array().into_iter().flatten()).flat_map(|r| r["events"].as_array().into_iter().flatten()).filter_map(|e| e["fixed"].as_str()).next().unwrap_or_default();
                let mut notice = advisory(v);
                notice["fixed"] = json!(fixed);
                // (RustSec's informational advisories, such as a crate no longer maintained, aren't vulnerabilities)
                match informational(v) {
                    Some(kind) => {
                        notice["kind"] = json!(kind);
                        notices.push(notice);
                    }
                    None => vulnerable.push(notice),
                }
            }
        }
    }
    (row(d, in_range, newest, vulnerable, notices), registry_answered, osv_answered)
}

/// Dependency `d`'s row, from the newest version its range takes, the newest of all, and what's said against the
/// version it's at: its updates (and their commands) worked out here.
fn row(d: &Dependency, in_range: Option<semver::Version>, newest: Option<semver::Version>, vulnerable: Vec<Value>, notices: Vec<Value>) -> Value {
    let current = version(&d.current);
    let step_to = match (&current, &newest) {
        (Some(c), Some(n)) => step(c, n),
        _ => "",
    };
    let newer = |v: &semver::Version| current.as_ref().is_some_and(|c| v > c);
    let target = in_range.as_ref().filter(|r| newer(r)).or(newest.as_ref().filter(|n| newer(n)));
    let update = target.and_then(|t| update_command(d, &t.to_string()));
    let update_in_range = in_range.as_ref().filter(|r| newer(r)).and_then(|r| update_command(d, &r.to_string()));
    json!({
        "manager": d.manager, "file": d.file, "name": d.name, "range": d.range, "current": d.current, "dev": d.dev,
        "inRange": in_range.map(|v| v.to_string()), "newest": newest.map(|v| v.to_string()), "step": step_to,
        "vulnerable": vulnerable, "notices": notices, "update": update, "updateInRange": update_in_range,
    })
}

/// Dependency `d`'s row from a kept check's row for it (`saved`), as the project is now: one updated since is at its
/// new version, with no update it's had and nothing said that its version fixes. Only what was looked up is taken
/// from the file (a repository can bring one saying anything): its versions as versions, its links as `advisory`
/// makes them, and its commands never. One the check didn't have, added since, is marked `unchecked`.
fn as_now(d: &Dependency, saved: Option<&Value>) -> Value {
    let Some(saved) = saved else {
        let mut row = row(d, None, None, Vec::new(), Vec::new());
        row["unchecked"] = json!(true);
        return row;
    };
    let current = version(&d.current);
    let read = |key: &str| saved[key].as_str().and_then(version);
    // (At a version later than any the check found: that's the newest known)
    let newest = read("newest").max(current.clone());
    let same_range = saved["range"] == d.range.as_str();
    let in_range = if same_range { read("inRange").max(current.clone()) } else { newest.clone().filter(|n| fits(d.manager, &d.range, n)) };
    let moved = saved["current"] != d.current.as_str();
    let listed = |key: &str| -> Vec<Value> {
        let notices = saved[key].as_array().into_iter().flatten().filter(|n| n.is_object());
        notices
            .filter(|n| !moved || n["fixed"].as_str().and_then(version).zip(current.as_ref()).is_none_or(|(fixed, at)| fixed > *at))
            .map(|n| {
                let mut notice = n.clone();
                let id = n["id"].as_str().unwrap_or_default();
                notice["url"] = json!(osv_page(id));
                let web = |u: &&Value| u.as_str().is_some_and(|u| u.starts_with("https://") || u.starts_with("http://"));
                notice["references"] = n["references"].as_array().into_iter().flatten().filter(web).cloned().collect();
                notice
            })
            .collect()
    };
    let mut row = row(d, in_range, newest, listed("vulnerable"), listed("notices"));
    if saved["unchecked"] == true {
        row["unchecked"] = json!(true);
    }
    row
}

/// The kept check's row for `d`: of its file, manager and name, the one for its kind (dev or not) and range first.
fn saved_row<'a>(saved: &'a Value, d: &Dependency) -> Option<&'a Value> {
    let rows = saved["dependencies"].as_array().into_iter().flatten();
    rows.filter(|r| r["file"] == d.file.as_str() && r["manager"] == d.manager && r["name"] == d.name.as_str()).max_by_key(|r| (r["dev"] == d.dev, r["range"] == d.range.as_str()))
}

/// The open project's last check as its file keeps it (`RESULTS_FILE`), for its dependencies as they are now:
/// `{checked, dependencies}`, or null when none was kept. Nothing is looked up.
pub async fn dependencies_saved(app: AppCtx) -> Result<Value, String> {
    let root = super::logs::root(&app)?;
    let scope = super::test_runner::repos::chosen(&app, &root);
    crate::app::spawn_blocking(move || {
        let (saved, _): (Value, String) = super::whole_files::read_json(&root, RESULTS_FILE)?;
        if !saved["dependencies"].is_array() {
            return Ok(Value::Null);
        }
        let rows: Vec<Value> = find_in(&root, &scope).iter().map(|d| as_now(d, saved_row(&saved, d))).collect();
        Ok(json!({ "checked": saved["checked"].as_i64(), "dependencies": rows }))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// OSV entry `id`'s page on osv.dev ("" for none).
fn osv_page(id: &str) -> String {
    if id.is_empty() { String::new() } else { format!("https://osv.dev/vulnerability/{}", encode_component(id)) }
}

/// What's shown of OSV entry `v` when its notice is opened: `{id, summary, details, aliases, published, modified,
/// severity, references: [url], url}`, the references only web addresses, and `url` its page on osv.dev.
fn advisory(v: &Value) -> Value {
    let text = |key: &str| v[key].as_str().unwrap_or_default().to_string();
    let id = text("id");
    let aliases: Vec<&str> = v["aliases"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let references: Vec<&str> = v["references"].as_array().into_iter().flatten().filter_map(|r| r["url"].as_str()).filter(|u| u.starts_with("https://") || u.starts_with("http://")).collect();
    let severity: Vec<String> = v["severity"].as_array().into_iter().flatten().filter_map(|s| Some(format!("{} {}", s["type"].as_str()?, s["score"].as_str()?))).collect();
    let url = osv_page(&id);
    json!({
        "id": id, "summary": text("summary"), "details": text("details"), "aliases": aliases, "published": text("published"),
        "modified": text("modified"), "severity": severity.join(", "), "references": references, "url": url,
    })
}

/// `text` safe in a URL's path.
fn encode_component(text: &str) -> String {
    text.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// What kind of informational advisory OSV entry `v` is (RustSec's `unmaintained`, `unsound`, `notice`), or None for a
/// vulnerability.
fn informational(v: &Value) -> Option<String> {
    v["affected"].as_array().into_iter().flatten().find_map(|a| {
        [&a["database_specific"], &a["ecosystem_specific"]].into_iter().find_map(|d| d["informational"].as_str().filter(|k| !k.is_empty()).map(String::from))
    })
}

/// Every dependency of the open project, looked up (a few at once): `{checked, dependencies}`, kept in the project's
/// `RESULTS_FILE` if `keep` (a browser that may only view changes no file), with `notKept` saying why when it
/// couldn't be. One whose registry or OSV didn't answer shows what the kept check says of it, or is marked
/// `unchecked`. When no registry answered at all (no network), it fails and the kept check stays.
pub async fn dependencies_list(app: AppCtx, keep: bool) -> Result<Value, String> {
    let root = super::logs::root(&app)?;
    // (Only the repositories worked in, in a project holding several: those chosen, as Tests has them)
    let scope = super::test_runner::repos::chosen(&app, &root);
    let folder = root.clone();
    let (found, saved) = crate::app::spawn_blocking(move || {
        let saved = super::whole_files::read_json::<Value>(&folder, RESULTS_FILE).map(|(v, _)| v).unwrap_or_default();
        (find_in(&folder, &scope), saved)
    })
    .await
    .map_err(|e| e.to_string())?;
    let mut reached = found.is_empty();
    let mut rows = vec![Value::Null; found.len()];
    for (start, chunk) in found.chunks(AT_ONCE).enumerate() {
        let mut looks = tokio::task::JoinSet::new();
        for (i, d) in chunk.iter().cloned().enumerate() {
            let app = app.clone();
            looks.spawn(async move {
                let looked = look_up(&app, &d).await;
                (start * AT_ONCE + i, d, looked)
            });
        }
        while let Some(done) = looks.join_next().await {
            let (at, d, (mut row, registry_answered, osv_answered)) = done.map_err(|e| e.to_string())?;
            reached |= registry_answered;
            if !(registry_answered && osv_answered) {
                match saved_row(&saved, &d) {
                    Some(kept) => row = as_now(&d, Some(kept)),
                    None => row["unchecked"] = json!(true),
                }
            }
            rows[at] = row;
        }
    }
    if !reached {
        return Err(String::from("No package registry could be reached, so nothing was checked. Check this computer's network connection, then check again."));
    }
    let mut listed = json!({ "checked": chrono::Utc::now().timestamp_millis(), "dependencies": rows });
    if keep {
        let results = listed.clone();
        let kept = crate::app::spawn_blocking(move || super::whole_files::save_json(&root, RESULTS_FILE, &results, &super::whole_files::Base::unchecked())).await.map_err(|e| e.to_string())?;
        if let Err(err) = kept {
            listed["notKept"] = json!(err);
        }
    }
    Ok(listed)
}

/// The most releases' notes read, and the most of each kept.
const MOST_NOTES: usize = 30;
const MOST_NOTE_CHARS: usize = 8_000;

/// Where a package's metadata says its source and changelog are: `(repository, changelog)` addresses, from the
/// registry's answer for the package (npm's whole document, crates.io's crate, PyPI's JSON, a NuGet package's nuspec
/// as text).
pub fn source_of(manager: &str, answer: &str) -> (Option<String>, Option<String>) {
    let url = |v: &Value| v.as_str().map(str::trim).filter(|u| u.starts_with("https://") || u.starts_with("git+https://") || u.starts_with("git://")).map(String::from);
    match manager {
        "nuget" => {
            let attr = |tag: &str, name: &str| {
                let at = answer.find(&format!("<{tag} "))?;
                let rest = &answer[at..answer[at..].find('>').map(|e| at + e)?];
                let start = rest.find(&format!("{name}=\""))? + name.len() + 2;
                Some(rest[start..start + rest[start..].find('"')?].to_string())
            };
            let element = |tag: &str| {
                let start = answer.find(&format!("<{tag}>"))? + tag.len() + 2;
                Some(answer[start..start + answer[start..].find(&format!("</{tag}>"))?].trim().to_string())
            };
            (attr("repository", "url").or_else(|| element("projectUrl")), None)
        }
        _ => {
            let Ok(value) = serde_json::from_str::<Value>(answer) else { return (None, None) };
            match manager {
                "npm" => (url(&value["repository"]["url"]).or_else(|| url(&value["repository"])), None),
                "cargo" => (url(&value["crate"]["repository"]), None),
                _ => {
                    let urls = &value["info"]["project_urls"];
                    let named = |names: &[&str]| urls.as_object().and_then(|m| m.iter().find(|(k, _)| names.iter().any(|n| k.eq_ignore_ascii_case(n))).and_then(|(_, v)| url(v)));
                    (named(&["Source", "Source Code", "Repository", "Code", "GitHub"]), named(&["Changelog", "Changes", "Release notes", "Release Notes", "History"]))
                }
            }
        }
    }
}

/// A GitHub repository's `owner/name`, from an address naming it (`git+https://github.com/o/n.git`).
pub fn github_repo(address: &str) -> Option<String> {
    let rest = address.split("github.com").nth(1)?.trim_start_matches([':', '/']);
    let mut parts = rest.split(['/', '#', '?']).filter(|p| !p.is_empty());
    let (owner, name) = (parts.next()?, parts.next()?.trim_end_matches(".git"));
    let ok = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
    (ok(owner) && ok(name)).then(|| format!("{owner}/{name}"))
}

/// The version a release's tag names (`v2.3.0`, `pkg@2.3.0`, `release-2.3.0`).
fn tag_version(tag: &str) -> Option<semver::Version> {
    let start = tag.find(|c: char| c.is_ascii_digit())?;
    version(&tag[start..])
}

/// The releases after `from` up to `to`, newest first: `[{version, name, text, url}]`, from GitHub's list.
pub fn releases_between(releases: &Value, from: &str, to: &str) -> Vec<Value> {
    let (Some(from), Some(to)) = (version(from), version(to)) else { return Vec::new() };
    let mut found: Vec<(semver::Version, Value)> = releases
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| r["draft"] != true && r["prerelease"] != true)
        .filter_map(|r| {
            let v = tag_version(r["tag_name"].as_str()?)?;
            (v > from && v <= to).then(|| {
                let text: String = r["body"].as_str().unwrap_or_default().chars().take(MOST_NOTE_CHARS).collect();
                (v.clone(), json!({ "version": v.to_string(), "name": r["name"].as_str().unwrap_or_default(), "text": text, "url": r["html_url"].as_str().unwrap_or_default() }))
            })
        })
        .collect();
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.truncate(MOST_NOTES);
    found.into_iter().map(|(_, r)| r).collect()
}

/// What changed in a dependency from version `from` to `to`: `{releases: [{version, name, text, url}], link}`, the
/// GitHub releases between them where the registry names a GitHub repository, and a page to read more (its
/// changelog or releases). Nothing found: both empty.
pub async fn dependency_notes(app: AppCtx, manager: String, name: String, from: String, to: String) -> Result<Value, String> {
    let os = crate::os::of(&app);
    let enc = |s: &str| url::form_urlencoded::byte_serialize(s.as_bytes()).collect::<String>();
    let manager: &'static str = match manager.as_str() {
        "npm" => "npm",
        "cargo" => "cargo",
        "nuget" => "nuget",
        "pip" => "pip",
        other => return Err(format!("{other} isn't a package manager Task Proxy reads.")),
    };
    if version(&to).is_none() {
        return Err(format!("{to} isn't a version."));
    }
    let address = match manager {
        "npm" => format!("https://registry.npmjs.org/{}", name.replace('/', "%2F")),
        "cargo" => format!("https://crates.io/api/v1/crates/{}", enc(&name)),
        "nuget" => format!("https://api.nuget.org/v3-flatcontainer/{0}/{1}/{0}.nuspec", enc(&name.to_lowercase()), enc(&to)),
        _ => format!("https://pypi.org/pypi/{}/json", enc(&name)),
    };
    let get = |url: String, headers: Vec<(String, String)>| {
        let os = os.clone();
        async move {
            os.http_get(HttpGet { url, headers, most: MOST, https_only: true, timeout: Duration::from_secs(20) })
                .await
                .ok()
                .filter(|a| a.is_success())
                .map(|a| String::from_utf8_lossy(&a.body).into_owned())
        }
    };
    let (repository, changelog) = get(address, Vec::new()).await.map(|text| source_of(manager, &text)).unwrap_or((None, None));
    let repo = repository.as_deref().and_then(github_repo);
    let mut releases = Vec::new();
    if let Some(repo) = &repo
        && let Some(text) = get(format!("https://api.github.com/repos/{repo}/releases?per_page=100"), vec![(String::from("Accept"), String::from("application/vnd.github+json"))]).await
        && let Ok(list) = serde_json::from_str::<Value>(&text)
    {
        releases = releases_between(&list, &from, &to);
    }
    let link = changelog.or_else(|| repo.map(|r| format!("https://github.com/{r}/releases"))).or(repository).unwrap_or_default();
    Ok(json!({ "releases": releases, "link": link }))
}

/// The command running a manager's project's tests, in the folder of the file naming its dependencies.
pub fn test_command(manager: &str) -> &'static str {
    match manager {
        "npm" => "npm test",
        "cargo" => "cargo test",
        "nuget" => "dotnet test",
        _ => "python -m pytest",
    }
}

/// A branch's name for updating `name` to `to`: `deps/name-to`, with anything git wouldn't take as `-`.
pub fn update_branch(name: &str, to: &str) -> String {
    let clean = |s: &str| s.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).collect::<String>().trim_matches(['-', '.']).to_string();
    format!("deps/{}-{}", clean(name), clean(to))
}

/// The folder, from the project's, holding the lock file that `file`'s dependencies are locked in: its Cargo
/// workspace's or npm workspaces' root (the nearest folder above whose `Cargo.toml` has `[workspace]`, or whose
/// `package.json` names `workspaces`), else its own.
pub fn lock_folder(root: &Path, file: &str, manager: &str) -> String {
    let own = file.rsplit_once('/').map_or("", |(folder, _)| folder);
    let (manifest, marks): (&str, fn(&str) -> bool) = match manager {
        "cargo" => ("Cargo.toml", |text| text.lines().any(|l| l.trim() == "[workspace]")),
        "npm" => ("package.json", |text| serde_json::from_str::<Value>(text).is_ok_and(|v| v.get("workspaces").is_some())),
        _ => return own.to_string(),
    };
    let mut folder = Some(own);
    while let Some(at) = folder {
        if std::fs::read_to_string(root.join(at).join(manifest)).is_ok_and(|text| marks(&text)) {
            return at.to_string();
        }
        folder = (!at.is_empty()).then(|| at.rsplit_once('/').map_or("", |(up, _)| up));
    }
    own.to_string()
}

/// What updating `d` to `to` runs, as `(folder, command)` steps from the project's folder: its own update, and with it
/// every file locked in the same lock file naming the same package, so they move together. A crate one member of a
/// workspace moved alone left another asking for the old one: two versions of rusqlite link SQLite twice, which
/// Cargo refuses, so the workspace didn't build, 2026-12-11. Crates outside every file's range are set in each
/// `Cargo.toml` first, then locked once (`cargo add` resolves at once, which fails while another asks for the old
/// one). None when `d` has no update command.
pub fn update_steps(root: &Path, all: &[Dependency], d: &Dependency, to: &str) -> Option<Vec<(String, String)>> {
    let folder_of = |file: &str| file.rsplit_once('/').map_or_else(|| String::from("."), |(f, _)| if f.is_empty() { String::from(".") } else { f.to_string() });
    let lock = lock_folder(root, &d.file, d.manager);
    let mut together = vec![d];
    for other in all {
        if other.manager == d.manager && other.name == d.name && other.file != d.file && !together.iter().any(|t| t.file == other.file) && lock_folder(root, &other.file, other.manager) == lock {
            together.push(other);
        }
    }
    if together.len() == 1 {
        return Some(vec![(folder_of(&d.file), update_command(d, to)?)]);
    }
    let target = version(to)?;
    if d.manager == "cargo" {
        let precise = format!("cargo update -p {} --precise {}", argument(&d.name), argument(to));
        if d.name.trim_start().starts_with('-') {
            return None;
        }
        let lock = if lock.is_empty() { String::from(".") } else { lock };
        let mut steps: Vec<(String, String)> = together.iter().filter(|t| !fits("cargo", &t.range, &target)).map(|t| (folder_of(&t.file), cargo_requirement(&t.name, to))).collect();
        steps.push((lock, precise));
        return Some(steps);
    }
    together.iter().map(|t| update_command(t, to).map(|c| (folder_of(&t.file), c))).collect()
}

/// The PowerShell setting crate `name`'s version requirement to `to` in the `Cargo.toml` here, wherever it names it
/// (`name = "1.0"`, `name = { version = "1.0", ... }`), without locking it.
fn cargo_requirement(name: &str, to: &str) -> String {
    let file = crate::common::powershell_quoted("Cargo.toml");
    let pattern = crate::common::powershell_quoted(&format!(r#"(?m)^(\s*{}\s*=\s*(?:\{{[^}}\r\n]*?\bversion\s*=\s*)?")[^"]*""#, regex::escape(name)));
    format!("(Get-Content -LiteralPath {file} -Raw) -replace {pattern}, {} | Set-Content -LiteralPath {file} -NoNewline", crate::common::powershell_quoted(&format!("${{1}}{to}\"")))
}

/// What updating runs, in PowerShell from the project's folder: onto a branch of its own first (`branch`), each step's
/// command in its folder (stopping at one that fails), then (`test`) the project's tests in the last step's folder,
/// the last command's exit code the run's.
pub fn update_script(steps: &[(String, String)], manager: &str, branch: Option<&str>, test: bool) -> String {
    let q = crate::common::powershell_quoted;
    let mut lines = Vec::new();
    if let Some(branch) = branch {
        lines.push(format!("git -C {} switch -c {}", q(steps.first().map_or(".", |(f, _)| f.as_str())), q(branch)));
        lines.push(String::from("if ($LASTEXITCODE) { exit $LASTEXITCODE }"));
    }
    // (From the project's folder each time: steps' folders are from it)
    let home = String::from("$home_folder = (Get-Location).ProviderPath");
    if steps.len() > 1 {
        lines.push(home);
    }
    for (i, (folder, command)) in steps.iter().enumerate() {
        if i > 0 {
            lines.push(String::from("if ($LASTEXITCODE) { exit $LASTEXITCODE }"));
            lines.push(format!("Set-Location -LiteralPath (Join-Path $home_folder {})", q(folder)));
        } else {
            lines.push(format!("Set-Location -LiteralPath {}", q(folder)));
        }
        lines.push(command.clone());
    }
    if test {
        lines.push(String::from("if ($LASTEXITCODE) { exit $LASTEXITCODE }"));
        lines.push(String::from("Write-Host 'Running the tests after the update…'"));
        lines.push(test_command(manager).to_string());
    }
    // (Always the last command's exit code: a script run with -File that ends on a failing command exits 0, and a
    // failed update was said to be Updated)
    lines.push(String::from("exit $LASTEXITCODE"));
    lines.join("\n")
}

/// Updates a dependency: its manager's command (`command`, as `dependencies_list` gave it) run in Terminals in the
/// folder of the file naming it (`file`), in a trusted project. Only an update command is run.
pub async fn dependency_update(app: AppCtx, file: String, name: String, to: String, confirmed: bool, branch: bool, test: bool) -> Result<String, String> {
    // (A version only, and a dependency the file names: the command is made here, never taken as sent)
    if to.is_empty() || !to.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')) || version(&to).is_none() {
        return Err(format!("{to} isn't a version."));
    }
    let root = super::logs::root(&app)?;
    let wanted = (file.replace('\\', "/"), name.clone());
    crate::common::safe_relative_path(&file).map_err(|_| format!("{file} isn't a path inside the project."))?;
    let (version_to, named) = (to.clone(), name.clone());
    let (dependency, steps) = crate::app::spawn_blocking(move || {
        let all = find(&root);
        let dependency = all.iter().find(|d| (d.file.clone(), d.name.clone()) == wanted).cloned()?;
        let steps = update_steps(&root, &all, &dependency, &version_to);
        Some((dependency, steps))
    })
    .await
    .map_err(|e| e.to_string())?
    .ok_or_else(|| format!("{file} names no dependency {named}."))?;
    let steps = steps.ok_or_else(|| format!("{name} isn't a package's name: it would be read as an option."))?;
    super::page_scripts::require_confirmed_in(&app, &[None], confirmed).await?;
    let target = super::runs::run_target(app.state(), app.state(), None)?;
    super::runs::require_trusted(&app, &target)?;
    let terminal = format!("Update: {}", dependency.name);
    let branch_name = branch.then(|| update_branch(&dependency.name, &to));
    let script = update_script(&steps, dependency.manager, branch_name.as_deref(), test);
    // (On a branch of its own: the commit message drafted for the Git Controller)
    if branch_name.is_some() {
        let from = if dependency.current.is_empty() { String::new() } else { format!(" from {}", dependency.current) };
        let _ = crate::plugins::commands::set_commit_message(&app, &format!("Update {}{from} to {to}", dependency.name), "dependencies").await;
    }
    super::runs::run_script(app.clone(), app.state(), app.state(), app.state(), terminal.clone(), script, Vec::new(), false, None, None, None, Some(true), Some(false), None).await?;
    Ok(terminal)
}

pub mod frameworks;

#[cfg(test)]
mod tests;
