//! Every dependency of the open project in one list: npm (`package.json`, versions from `package-lock.json`), Cargo
//! (`Cargo.toml`, versions from `Cargo.lock`), NuGet (`*.csproj`'s `PackageReference`s) and pip
//! (`requirements.txt`), found in the project's folder and its folders (git-ignored ones left out). Each is looked up
//! in its registry for the newest version that fits its range and the newest overall, and in OSV
//! (`api.osv.dev`) for notices against the version used, with the version that fixes each. An update runs the package
//! manager's own command in Terminals, in the folder of the file that names it: on a branch of its own if asked (the
//! commit message drafted), and with the project's tests run after if asked. Before updating, the release notes
//! between the two versions are read (`dependency_notes`): the releases of the package's GitHub repository, as its
//! registry names it, else a link to its changelog.

use crate::app::AppCtx;
use crate::os::{HttpGet, HttpSend};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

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
            out.push(Dependency { manager: "npm", file: file.to_string(), name: name.clone(), range, current, dev });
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
            out.push(Dependency { manager: "cargo", file: file.to_string(), name: package, range, current, dev });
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
            Some(Dependency { manager: "nuget", file: file.to_string(), name: c[1].to_string(), range, current, dev: false })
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
            Some(Dependency { manager: "pip", file: file.to_string(), name, range, current, dev: false })
        })
        .collect()
}

/// The largest manifest or lock file read (a big workspace's lock file is a few megabytes).
const MOST_MANIFEST: u64 = 20 * 1024 * 1024;

/// Every dependency the project's files name (git-ignored folders, such as `node_modules` and `target`, left out).
pub fn find(root: &Path) -> Vec<Dependency> {
    let mut out = Vec::new();
    for entry in ignore::WalkBuilder::new(root).build().flatten().take(100_000) {
        if !entry.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let path = entry.path();
        let Ok(relative) = path.strip_prefix(root) else { continue };
        let relative = relative.to_string_lossy().replace('\\', "/");
        let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        // (Only the files it reads, and none too big to be one: a project can hold gigabytes of data and builds)
        let known = matches!(name.as_str(), "package.json" | "Cargo.toml" | "requirements.txt") || name.ends_with(".csproj");
        if !known || entry.metadata().map_or(true, |m| m.len() > MOST_MANIFEST) {
            continue;
        }
        let read = |p: &Path| std::fs::metadata(p).ok().filter(|m| m.len() <= MOST_MANIFEST).and_then(|_| std::fs::read_to_string(p).ok());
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
            n if n.ends_with(".csproj") => out.extend(read_nuget(&relative, &text)),
            _ => {}
        }
    }
    out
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
        "nuget" => format!("dotnet add package {} --version {}", a(&d.name), a(to)),
        _ => format!("pip install {}", a(&format!("{}=={to}", d.name))),
    })
}

/// Looks one dependency up: `{manager, file, name, range, current, dev, inRange, newest, step, vulnerable: [{id,
/// summary, fixed, ...advisory}], notices: [{id, summary, kind, ...advisory}], update?}` (see `advisory`): `notices` are informational advisories (a crate no
/// longer maintained), never counted as vulnerable.
async fn look_up(app: &AppCtx, d: Dependency) -> Value {
    let os = crate::os::of(app);
    let (url, headers) = registry(d.manager, &d.name);
    let answer = os.http_get(HttpGet { url, headers, most: MOST, https_only: true, timeout: Duration::from_secs(20) }).await;
    let versions = answer.ok().filter(|a| a.is_success()).and_then(|a| serde_json::from_slice::<Value>(&a.body).ok()).map(|a| versions_in(d.manager, &a)).unwrap_or_default();
    let current = version(&d.current);
    let newest = versions.iter().max().cloned();
    let in_range = versions.iter().filter(|v| fits(d.manager, &d.range, v)).max().cloned();
    let step_to = match (&current, &newest) {
        (Some(c), Some(n)) => step(c, n),
        _ => "",
    };
    // Notices against the version used
    let (mut vulnerable, mut notices) = (Vec::new(), Vec::new());
    if !d.current.is_empty() {
        let body = json!({ "version": d.current, "package": { "name": d.name, "ecosystem": ecosystem(d.manager) } }).to_string();
        let send = HttpSend { method: String::from("POST"), url: String::from("https://api.osv.dev/v1/query"), headers: vec![(String::from("Content-Type"), String::from("application/json"))], body: body.into_bytes(), most: MOST, timeout: Duration::from_secs(20), via: None };
        if let Ok(reply) = os.http_send(send).await
            && let Ok(found) = serde_json::from_slice::<Value>(&reply.body)
        {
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
    let newer = |v: &semver::Version| current.as_ref().is_some_and(|c| v > c);
    let target = in_range.as_ref().filter(|r| newer(r)).or(newest.as_ref().filter(|n| newer(n)));
    let update = target.and_then(|t| update_command(&d, &t.to_string()));
    let update_in_range = in_range.as_ref().filter(|r| newer(r)).and_then(|r| update_command(&d, &r.to_string()));
    json!({
        "manager": d.manager, "file": d.file, "name": d.name, "range": d.range, "current": d.current, "dev": d.dev,
        "inRange": in_range.map(|v| v.to_string()), "newest": newest.map(|v| v.to_string()), "step": step_to,
        "vulnerable": vulnerable, "notices": notices, "update": update, "updateInRange": update_in_range,
    })
}

/// What's shown of OSV entry `v` when its notice is opened: `{id, summary, details, aliases, published, modified,
/// severity, references: [url], url}`, the references only web addresses, and `url` its page on osv.dev.
fn advisory(v: &Value) -> Value {
    let text = |key: &str| v[key].as_str().unwrap_or_default().to_string();
    let id = text("id");
    let aliases: Vec<&str> = v["aliases"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let references: Vec<&str> = v["references"].as_array().into_iter().flatten().filter_map(|r| r["url"].as_str()).filter(|u| u.starts_with("https://") || u.starts_with("http://")).collect();
    let severity: Vec<String> = v["severity"].as_array().into_iter().flatten().filter_map(|s| Some(format!("{} {}", s["type"].as_str()?, s["score"].as_str()?))).collect();
    let url = if id.is_empty() { String::new() } else { format!("https://osv.dev/vulnerability/{}", encode_component(&id)) };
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

/// Every dependency of the open project, looked up (a few at once).
pub async fn dependencies_list(app: AppCtx) -> Result<Value, String> {
    let root = super::logs::root(&app)?;
    let found = crate::app::spawn_blocking(move || find(&root)).await.map_err(|e| e.to_string())?;
    let mut rows = vec![Value::Null; found.len()];
    for (start, chunk) in found.chunks(AT_ONCE).enumerate() {
        let mut looks = tokio::task::JoinSet::new();
        for (i, d) in chunk.iter().cloned().enumerate() {
            let app = app.clone();
            looks.spawn(async move { (start * AT_ONCE + i, look_up(&app, d).await) });
        }
        while let Some(done) = looks.join_next().await {
            let (at, row) = done.map_err(|e| e.to_string())?;
            rows[at] = row;
        }
    }
    Ok(json!({ "dependencies": rows }))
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

/// What updating runs, in PowerShell from the project's folder: onto a branch of its own first (`branch`), the
/// update in the folder of the file, then (`test`) the project's tests, the last one's exit code the run's.
pub fn update_script(folder: &str, command: &str, manager: &str, branch: Option<&str>, test: bool) -> String {
    let q = crate::common::powershell_quoted;
    let mut lines = Vec::new();
    if let Some(branch) = branch {
        lines.push(format!("git -C {} switch -c {}", q(folder), q(branch)));
        lines.push(String::from("if ($LASTEXITCODE) { exit $LASTEXITCODE }"));
    }
    lines.push(format!("Set-Location -LiteralPath {}", q(folder)));
    lines.push(command.to_string());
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
    let dependency = crate::app::spawn_blocking(move || find(&root).into_iter().find(|d| (d.file.clone(), d.name.clone()) == wanted))
        .await
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("{file} names no dependency {name}."))?;
    let command = update_command(&dependency, &to).ok_or_else(|| format!("{name} isn't a package's name: it would be read as an option."))?;
    super::page_scripts::require_confirmed_in(&app, &[None], confirmed).await?;
    let folder = crate::common::safe_relative_path(&file).map_err(|_| format!("{file} isn't a path inside the project."))?;
    let folder = folder.parent().map(|p| p.to_string_lossy().replace('\\', "/")).filter(|p| !p.is_empty()).unwrap_or_else(|| String::from("."));
    let target = super::runs::run_target(app.state(), app.state(), None)?;
    super::runs::require_trusted(&app, &target)?;
    let terminal = format!("Update: {}", dependency.name);
    let branch_name = branch.then(|| update_branch(&dependency.name, &to));
    let script = update_script(&folder, &command, dependency.manager, branch_name.as_deref(), test);
    // (On a branch of its own: the commit message drafted for the Git Controller)
    if branch_name.is_some() {
        let from = if dependency.current.is_empty() { String::new() } else { format!(" from {}", dependency.current) };
        let _ = crate::plugins::commands::set_commit_message(&app, &format!("Update {}{from} to {to}", dependency.name), "dependencies").await;
    }
    super::runs::run_script(app.clone(), app.state(), app.state(), app.state(), terminal.clone(), script, Vec::new(), false, None, None, None, Some(true), Some(false), None).await?;
    Ok(terminal)
}

#[cfg(test)]
mod tests;
