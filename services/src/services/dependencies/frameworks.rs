//! .NET target frameworks: the ones a project builds for (`net10.0`, `netstandard2.0`, `net48`), and whether a NuGet
//! package's version supports them, read from the frameworks its dependency groups name. A newer major of an ASP.NET
//! Core package supports only the newer .NET (11.0.1 only `net11.0`), so offering the newest version broke every
//! `net10.0` project updated to it, 2026-12-11: a version is offered only when it supports each framework built for.

use serde_json::Value;
use std::path::Path;

/// A target framework, as NuGet compares them.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Framework {
    /// .NET 5 and later (`net10.0`, `net10.0-windows`).
    Net(u32, u32),
    /// .NET Core (`netcoreapp3.1`).
    Core(u32, u32),
    Standard(u32, u32),
    /// .NET Framework (`net48`, `net4.6.2`), as its version's three digits (`480`, `462`).
    Classic(u32),
}

/// .NET Framework's version as three digits: `48` is 4.8 (`480`), `462` is 4.6.2.
fn classic(digits: &str) -> Option<Framework> {
    let digits = digits.replace('.', "");
    let n: u32 = digits.parse().ok()?;
    Some(Framework::Classic(match digits.len() {
        1 => n * 100,
        2 => n * 10,
        _ => n,
    }))
}

fn major_minor(text: &str) -> Option<(u32, u32)> {
    let mut parts = text.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next().map_or(Some(0), |m| m.parse().ok())?;
    Some((major, minor))
}

/// A framework as a project or a package's dependency group names it: short (`net10.0`, `netstandard2.0`, `net48`)
/// or long (`.NETCoreApp3.1`, `.NETStandard2.0`, `.NETFramework4.6.2`). None for one it doesn't know.
fn read(text: &str) -> Option<Framework> {
    let text = text.trim().to_ascii_lowercase();
    // (A platform after the version, net10.0-windows, is the same .NET)
    let text = text.split('-').next().unwrap_or_default();
    if let Some(v) = text.strip_prefix(".netcoreapp").or_else(|| text.strip_prefix("netcoreapp")) {
        let (major, minor) = major_minor(v)?;
        return Some(if major >= 5 { Framework::Net(major, minor) } else { Framework::Core(major, minor) });
    }
    if let Some(v) = text.strip_prefix(".netstandard").or_else(|| text.strip_prefix("netstandard")) {
        let (major, minor) = major_minor(v)?;
        return Some(Framework::Standard(major, minor));
    }
    if let Some(v) = text.strip_prefix(".netframework") {
        return classic(v);
    }
    let v = text.strip_prefix("net")?;
    if v.contains('.') {
        let (major, minor) = major_minor(v)?;
        return if major >= 5 { Some(Framework::Net(major, minor)) } else { classic(v) };
    }
    classic(v)
}

/// Whether a project built for `project` can use what a package built for `group`.
fn can_use(project: Framework, group: Framework) -> bool {
    use Framework::*;
    match (project, group) {
        (Net(a, b), Net(c, d)) => (c, d) <= (a, b),
        (Net(..), Core(..) | Standard(..)) => true,
        (Core(a, b), Core(c, d)) => (c, d) <= (a, b),
        (Core(a, b), Standard(c, d)) => (c, d) <= if (a, b) >= (3, 0) { (2, 1) } else { (2, 0) },
        (Standard(a, b), Standard(c, d)) => (c, d) <= (a, b),
        (Classic(a), Classic(b)) => b <= a,
        (Classic(a), Standard(c, d)) => a >= 461 && (c, d) <= (2, 0),
        _ => false,
    }
}

/// Whether a package version whose dependency groups name `groups` supports every one of `projects`: a version
/// naming no groups, or a group with no framework, supports any; a framework not known is taken as supported.
pub fn supports(groups: &[String], projects: &[String]) -> bool {
    if groups.is_empty() || groups.iter().any(|g| g.trim().is_empty() || g.eq_ignore_ascii_case("any")) {
        return true;
    }
    let groups: Vec<Framework> = groups.iter().filter_map(|g| read(g)).collect();
    projects.iter().all(|p| match read(p) {
        Some(project) => groups.iter().any(|g| can_use(project, *g)),
        None => true,
    })
}

/// The frameworks a project file (or `Directory.Build.props`) says it builds for: `TargetFramework`, or each of
/// `TargetFrameworks`. Values made of MSBuild properties (`$(...)`) are left out.
pub fn in_project(text: &str) -> Vec<String> {
    static TARGET: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"<TargetFrameworks?>([^<]*)</TargetFrameworks?>").expect("a target"));
    let mut out: Vec<String> = TARGET
        .captures_iter(text)
        .flat_map(|c| c[1].split(';').map(|f| f.trim().to_string()).collect::<Vec<_>>())
        .filter(|f| !f.is_empty() && !f.contains("$("))
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The frameworks the project at `project` (a `.csproj`) builds for: its own, or those its nearest
/// `Directory.Build.props` (within `root`) sets.
pub fn of_project(root: &Path, project: &Path, text: &str) -> Vec<String> {
    let own = in_project(text);
    if !own.is_empty() {
        return own;
    }
    project
        .ancestors()
        .skip(1)
        .take_while(|a| a.starts_with(root))
        .find_map(|a| crate::common::read_project_text(root, a.join("Directory.Build.props")).ok().map(|t| in_project(&t)).filter(|f| !f.is_empty()))
        .unwrap_or_default()
}

/// The versions a NuGet registration answer lists that are unlisted, and each listed version's dependency groups'
/// frameworks, from its pages written into it.
pub fn registration_versions(pages: &[Value]) -> Vec<(String, bool, Vec<String>)> {
    pages
        .iter()
        .flat_map(|page| page["items"].as_array().into_iter().flatten())
        .filter_map(|item| {
            let entry = &item["catalogEntry"];
            let version = entry["version"].as_str()?.to_string();
            let listed = entry["listed"].as_bool().unwrap_or(true);
            let groups = entry["dependencyGroups"].as_array().into_iter().flatten().map(|g| g["targetFramework"].as_str().unwrap_or_default().to_string()).collect();
            Some((version, listed, groups))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(list: &[&str]) -> Vec<String> {
        list.iter().map(|x| x.to_string()).collect()
    }

    /// ASP.NET Core 11's packages support only .NET 11, so a .NET 10 project is never offered them; one built for
    /// several frameworks needs each supported.
    #[test]
    fn a_version_is_offered_only_when_it_supports_each_framework_built_for() {
        let eleven = s(&["net11.0"]);
        let ten = s(&["net10.0"]);
        assert!(!supports(&eleven, &s(&["net10.0"])));
        assert!(supports(&ten, &s(&["net10.0"])));
        assert!(supports(&ten, &s(&["net11.0"])), "a newer .NET uses an older one's");
        assert!(supports(&s(&[".NETStandard2.0"]), &s(&["net10.0", "net48"])));
        assert!(!supports(&s(&[".NETStandard2.1"]), &s(&["net48"])));
        assert!(!supports(&s(&[".NETFramework4.8"]), &s(&["net472"])));
        assert!(supports(&s(&["net45"]), &s(&["net472"])));
        assert!(!supports(&s(&["net8.0", ".NETStandard2.1"]), &s(&["net10.0", "net48"])));
        assert!(supports(&s(&["net8.0", ".NETFramework4.6.2"]), &s(&["net10.0-windows", "net48"])));
        assert!(supports(&s(&[".NETCoreApp3.1"]), &s(&["net6.0"])));
        assert!(supports(&s(&[""]), &s(&["net10.0"])), "a group with no framework is any");
        assert!(supports(&[], &s(&["net10.0"])), "a version naming no groups is any");
        assert!(supports(&eleven, &[]), "a project's frameworks not known");
        assert!(supports(&eleven, &s(&["uap10.0"])), "a framework not known is supported");
    }

    #[test]
    fn a_projects_frameworks_are_read_from_it_or_its_build_props() {
        assert_eq!(in_project("<PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup>"), s(&["net10.0"]));
        assert_eq!(in_project("<TargetFrameworks>net48; net10.0 ;$(Extra)</TargetFrameworks>"), s(&["net10.0", "net48"]));
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir_all(root.join("src/App")).unwrap();
        std::fs::write(root.join("Directory.Build.props"), "<Project><PropertyGroup><TargetFramework>net10.0</TargetFramework></PropertyGroup></Project>").unwrap();
        let project = root.join("src/App/App.csproj");
        assert_eq!(of_project(root, &project, "<Project Sdk=\"Microsoft.NET.Sdk\" />"), s(&["net10.0"]));
        assert_eq!(of_project(root, &project, "<TargetFramework>net8.0</TargetFramework>"), s(&["net8.0"]));
    }

    #[test]
    fn a_registrations_versions_and_their_frameworks_are_read() {
        let page = serde_json::json!({ "items": [
            { "catalogEntry": { "version": "10.0.2", "listed": true, "dependencyGroups": [{ "targetFramework": "net10.0" }] } },
            { "catalogEntry": { "version": "11.0.1", "dependencyGroups": [{ "targetFramework": "net11.0" }] } },
            { "catalogEntry": { "version": "10.0.0", "listed": false } },
        ] });
        assert_eq!(
            registration_versions(&[page]),
            vec![(String::from("10.0.2"), true, s(&["net10.0"])), (String::from("11.0.1"), true, s(&["net11.0"])), (String::from("10.0.0"), false, Vec::new())]
        );
    }
}
