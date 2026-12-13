//! What to do when restoring a .NET project's packages fails, said beside .NET's own error, which says what went wrong
//! but not what to do:
//!
//! - GitHub Packages refused it: which variables the project's `nuget.config` signs in with and whether this project
//!   sets them, and what a token needs (a classic one, with `read:packages`, authorized for the organization's SSO).
//!   .NET says only that the request "could not be authenticated" or was forbidden, 2026-12-11.
//! - A package downgrade (NU1109): the project's central versions are older than one a project it references needs,
//!   such as one in another repository that's newer: raise them, or pull this repository's newer versions.

use regex::Regex;
use std::path::Path;
use std::sync::LazyLock;

/// GitHub Packages' NuGet feed of an owner: `https://nuget.pkg.github.com/opynhealth/...`.
static FEED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https://nuget\.pkg\.github\.com/([^/\s']+)/").unwrap());
/// The status GitHub answered with: `Response status code does not indicate success: 403 (Forbidden)`.
static STATUS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"status code does not indicate success: (401|403)").unwrap());
/// The package refused: `Failed to retrieve information about 'Opyn.Core.Infrastructure'`.
static PACKAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Failed to retrieve information about '([^']+)'").unwrap());
/// A variable a `nuget.config` reads: `%GH_PAT%`.
static VARIABLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"%([A-Za-z_][A-Za-z0-9_]*)%").unwrap());

/// What to do about `text` (what .NET printed) when it's GitHub Packages refusing the project at `root`'s restore,
/// with `env` the project's variables passed to its programs; none when it isn't.
pub fn explain(root: &Path, env: &[(String, String)], text: &str) -> Option<String> {
    let said: Vec<String> = [refused(root, env, text), downgraded(root, text), vulnerable(root, text)].into_iter().flatten().collect();
    (!said.is_empty()).then(|| said.join(" "))
}

/// A package downgrade: `Detected package downgrade: X from 1.0.26 to centrally defined 1.0.24`.
static DOWNGRADE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Detected package downgrade: (\S+) from (\S+) to centrally defined (\S+?)\.?(?:\s|$)").unwrap());

/// What to do about the packages the project at `root` pins lower than a project it references needs.
fn downgraded(root: &Path, text: &str) -> Option<String> {
    let mut found: Vec<(String, String, String)> = Vec::new();
    for c in DOWNGRADE.captures_iter(text) {
        let entry = (c[1].to_string(), c[2].to_string(), c[3].to_string());
        if !found.contains(&entry) {
            found.push(entry);
        }
    }
    if found.is_empty() {
        return None;
    }
    let listed = found.iter().map(|(name, needed, pinned)| format!("{name} to {needed} (from {pinned})")).collect::<Vec<_>>().join(", ");
    let props = if root.join("Directory.Packages.props").is_file() { "Directory.Packages.props" } else { "the central package versions" };
    Some(format!(
        "A project this one references needs newer packages than this repository's {props} sets (often one in another repository that's been updated since). Pull this repository's latest changes, which may already raise them, or raise {listed} in {props}."
    ))
}

/// A package with a known vulnerability, a warning the project treats as an error (NU1901 to NU1904): `Package
/// 'Microsoft.Extensions.Validation' 10.0.15 has a known high severity vulnerability, https://github.com/advisories/…`.
static VULNERABLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"NU190[1-4]: Warning As Error: Package '([^']+)' (\S+) has a known (\w+) severity vulnerability, (\S+?)(?:\s|$)").unwrap());

/// What to do about packages with known vulnerabilities stopping the restore, each named once with its advisory.
fn vulnerable(root: &Path, text: &str) -> Option<String> {
    let mut found: Vec<(String, String, String, String)> = Vec::new();
    for c in VULNERABLE.captures_iter(text) {
        let entry = (c[1].to_string(), c[2].to_string(), c[3].to_string(), c[4].to_string());
        if !found.iter().any(|f| f.0 == entry.0 && f.1 == entry.1) {
            found.push(entry);
        }
    }
    if found.is_empty() {
        return None;
    }
    let listed = found.iter().map(|(name, version, severity, advisory)| format!("{name} {version} has a known {severity} severity vulnerability ({advisory})")).collect::<Vec<_>>().join("; ");
    let props = if root.join("Directory.Packages.props").is_file() { "Directory.Packages.props" } else { "the project files" };
    Some(format!(
        "{listed}, and the project treats warnings as errors, so the restore stops. Pull this repository's latest changes, which may already raise it, or raise it in {props} to a version the advisory says is fixed (when another package brings it in, raise that package, or add the fixed version of it there)."
    ))
}

/// What to do when GitHub Packages refused the restore.
fn refused(root: &Path, env: &[(String, String)], text: &str) -> Option<String> {
    let owner = FEED.captures(text)?[1].to_string();
    let status = STATUS.captures(text).map(|c| c[1].to_string()).or_else(|| text.contains("could not be authenticated").then(|| String::from("401")))?;
    let package = PACKAGE.captures(text).map(|c| format!("the package {}", &c[1])).unwrap_or_else(|| String::from("its packages"));
    let mut said = Vec::new();
    // Which variables the project's nuget.config signs in with, and whether this project sets them
    let variables = config_variables(root);
    if !variables.is_empty() {
        let named = variables.iter().map(|v| format!("%{v}%")).collect::<Vec<_>>().join(" and ");
        let missing: Vec<&String> = variables.iter().filter(|v| !env.iter().any(|(name, value)| name.eq_ignore_ascii_case(v) && !value.is_empty())).collect();
        said.push(if missing.is_empty() {
            format!("nuget.config signs in to GitHub Packages with {named}, which this project's variables set.")
        } else {
            let names = missing.iter().map(|v| v.as_str()).collect::<Vec<_>>().join(" and ");
            format!("nuget.config signs in to GitHub Packages with {named}. Add {names} to this project's variables in Variables, with Env ticked, or set them on this computer.")
        });
    }
    if status == "401" {
        said.push(format!("GitHub Packages didn't accept the token as a sign-in for {owner}: check the user name and token are right and the token hasn't expired."));
    } else {
        said.push(format!("GitHub Packages took the token, but it may not read {package} of {owner}."));
    }
    said.push(format!(
        "The token must be a classic one (GitHub: Settings, Developer settings, Personal access tokens, Tokens (classic)) with read:packages ticked; fine-grained tokens can't download packages. If {owner} signs in with SSO, choose Configure SSO beside the token and Authorize it for {owner}. Your account also needs read access to the package (or the repository it's published from)."
    ));
    Some(said.join(" "))
}

/// The variables the `nuget.config` at `root` (any case of its name) signs in with, in the order written.
fn config_variables(root: &Path) -> Vec<String> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut variables = Vec::new();
    for entry in entries.flatten() {
        if !entry.file_name().to_string_lossy().eq_ignore_ascii_case("nuget.config") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path()) else { continue };
        // (Only the sign-in's: what's in packageSourceCredentials)
        let Some(from) = text.find("<packageSourceCredentials>") else { continue };
        let to = text[from..].find("</packageSourceCredentials>").map_or(text.len(), |at| from + at);
        for found in VARIABLE.captures_iter(&text[from..to]) {
            if !variables.contains(&found[1].to_string()) {
                variables.push(found[1].to_string());
            }
        }
    }
    variables
}

#[cfg(test)]
mod tests {
    use super::*;

    const CONFIG: &str = "<configuration><packageSources><add key=\"x\" value=\"https://nuget.pkg.github.com/opynhealth/index.json\" /></packageSources><packageSourceCredentials><x><add key=\"Username\" value=\"%GH_USER%\" /><add key=\"ClearTextPassword\" value=\"%GH_PAT%\" /></x></packageSourceCredentials></configuration>";
    const FORBIDDEN: &str = "error NU1301: Failed to retrieve information about 'Opyn.Core.Infrastructure' from remote source 'https://nuget.pkg.github.com/opynhealth/download/opyn.core.infrastructure/index.json'.\nerror NU1301:   Response status code does not indicate success: 403 (Forbidden).";

    /// A refused restore says which variables sign in, whether the project sets them, and what the token needs.
    #[test]
    fn a_package_github_refuses_says_what_the_token_needs() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("nuget.config"), CONFIG).unwrap();
        let set = vec![(String::from("GH_USER"), String::from("me")), (String::from("GH_PAT"), String::from("token"))];
        let said = explain(dir.path(), &set, FORBIDDEN).unwrap();
        assert!(said.contains("with %GH_USER% and %GH_PAT%, which this project's variables set."), "{said}");
        assert!(said.contains("may not read the package Opyn.Core.Infrastructure of opynhealth"), "{said}");
        assert!(said.contains("classic one") && said.contains("read:packages") && said.contains("Authorize it for opynhealth"), "{said}");
        // (One the project doesn't set is named, with where to set it)
        let said = explain(dir.path(), &set[..1], FORBIDDEN).unwrap();
        assert!(said.contains("Add GH_PAT to this project's variables in Variables, with Env ticked"), "{said}");
        // (No token taken: a sign-in to check)
        let said = explain(dir.path(), &set, "warning : Your request could not be authenticated by the GitHub Packages service. https://nuget.pkg.github.com/opynhealth/index.json").unwrap();
        assert!(said.contains("didn't accept the token as a sign-in for opynhealth"), "{said}");
    }

    /// A package downgrade names each package to raise, and where, or to pull the repository's latest.
    #[test]
    fn a_package_downgrade_says_which_versions_to_raise() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Directory.Packages.props"), "<Project />").unwrap();
        let text = "a.csproj : error NU1109: Detected package downgrade: Microsoft.Extensions.Options.DataAnnotations from 10.0.16 to centrally defined 10.0.15. Update the centrally managed package version to a higher version.\nb.csproj : error NU1109: Detected package downgrade: Opyn.Core.Shared from 1.0.26 to centrally defined 1.0.24. Update it.\nc.csproj : error NU1109: Detected package downgrade: Opyn.Core.Shared from 1.0.26 to centrally defined 1.0.24. Update it.";
        let said = explain(dir.path(), &[], text).unwrap();
        assert!(said.contains("Pull this repository's latest changes"), "{said}");
        assert!(said.ends_with("raise Microsoft.Extensions.Options.DataAnnotations to 10.0.16 (from 10.0.15), Opyn.Core.Shared to 1.0.26 (from 1.0.24) in Directory.Packages.props."), "{said}");
    }

    /// A package with a known vulnerability, which a project treating warnings as errors stops at, is named once with
    /// its advisory and what to raise.
    #[test]
    fn a_vulnerable_package_says_what_to_raise() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("Directory.Packages.props"), "<Project />").unwrap();
        let line = "a.csproj : error NU1903: Warning As Error: Package 'Microsoft.Extensions.Validation' 10.0.15 has a known high severity vulnerability, https://github.com/advisories/GHSA-rqwp-67g9-2w53 [x.slnx]";
        let said = explain(dir.path(), &[], &format!("{line}\n{line}\nBuild failed with exit code: 1.")).unwrap();
        assert!(said.starts_with("Microsoft.Extensions.Validation 10.0.15 has a known high severity vulnerability (https://github.com/advisories/GHSA-rqwp-67g9-2w53), and the project treats warnings as errors"), "{said}");
        assert_eq!(said.matches("GHSA-rqwp").count(), 1, "{said}");
        assert!(said.contains("raise it in Directory.Packages.props"), "{said}");
    }

    /// Anything else .NET says is left to say itself.
    #[test]
    fn other_restore_failures_say_nothing_more() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(explain(dir.path(), &[], "error NU1101: Unable to find package Foo. No packages exist with this id in source(s): nuget.org"), None);
        assert_eq!(explain(dir.path(), &[], "error NU1301: Response status code does not indicate success: 403 (Forbidden). https://api.nuget.org/v3/index.json"), None);
    }
}
