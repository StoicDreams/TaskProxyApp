//! Dependencies: each package manager's files read, ranges fitted, registries and OSV played.

use super::*;
use crate::datatypes::CurrentProject;

fn v(text: &str) -> semver::Version {
    version(text).unwrap()
}

#[test]
fn ranges_fit_as_each_manager_reads_them() {
    assert!(fits("npm", "^1.2.0", &v("1.9.0")) && !fits("npm", "^1.2.0", &v("2.0.0")));
    assert!(fits("npm", "~1.2.0", &v("1.2.9")) && !fits("npm", "~1.2.0", &v("1.3.0")));
    assert!(fits("npm", "1.2.0", &v("1.2.0")) && !fits("npm", "1.2.0", &v("1.2.1")), "a bare npm version is exact");
    assert!(fits("npm", ">=1.0.0 <2.0.0", &v("1.5.0")));
    assert!(fits("cargo", "1.2", &v("1.8.0")) && !fits("cargo", "1.2", &v("2.0.0")), "a bare Cargo version is ^");
    assert!(fits("cargo", "0.37", &v("0.37.9")) && !fits("cargo", "0.37", &v("0.38.0")));
    assert!(fits("nuget", "13.0.1", &v("13.0.3")) && !fits("nuget", "13.0.1", &v("14.0.0")));
    assert!(fits("nuget", "[1.0,2.0)", &v("1.9.0")) && !fits("nuget", "[1.0,2.0)", &v("2.0.0")));
    assert!(fits("pip", "==2.31.0", &v("2.31.0")) && !fits("pip", "==2.31.0", &v("2.32.0")));
    assert!(fits("pip", ">=2.0,<3", &v("2.5.0")) && !fits("pip", ">=2.0,<3", &v("3.0.0")));
    assert!(fits("npm", "workspace:*", &v("9.9.9")));
    assert_eq!(step(&v("1.2.3"), &v("1.2.4")), "patch");
    assert_eq!(step(&v("1.2.3"), &v("1.3.0")), "minor");
    assert_eq!(step(&v("1.2.3"), &v("2.0.0")), "major");
    assert_eq!(step(&v("0.4.0"), &v("0.5.0")), "major", "a 0.x minor breaks");
    assert_eq!(step(&v("1.2.3"), &v("1.2.3")), "");
}

#[test]
fn each_managers_files_are_read_with_their_locked_versions() {
    let npm = read_npm("web/package.json", r#"{ "dependencies": { "react": "^18.2.0" }, "devDependencies": { "vite": "~5.0.0" } }"#, Some(r#"{ "packages": { "node_modules/react": { "version": "18.3.1" } } }"#));
    assert_eq!(npm.len(), 2);
    assert_eq!((npm[0].name.as_str(), npm[0].current.as_str(), npm[0].dev), ("react", "18.3.1", false));
    assert_eq!((npm[1].name.as_str(), npm[1].current.as_str(), npm[1].dev), ("vite", "5.0.0", true));
    let cargo = read_cargo("Cargo.toml", "[dependencies]\nserde = { version = \"1.0\", features = [\"derive\"] }\nlocal = { path = \"../x\" }\nrenamed = { package = \"regex\", version = \"1\" }\n[dev-dependencies]\ntempfile = \"3\"\n", Some("[[package]]\nname = \"serde\"\nversion = \"1.0.200\"\n[[package]]\nname = \"regex\"\nversion = \"1.10.0\"\n"));
    let names: Vec<(&str, &str)> = cargo.iter().map(|d| (d.name.as_str(), d.current.as_str())).collect();
    assert_eq!(names, [("regex", "1.10.0"), ("serde", "1.0.200"), ("tempfile", "3.0.0")], "(a table's names in order)");
    let nuget = read_nuget("Api/Api.csproj", "<ItemGroup>\n<PackageReference Include=\"Newtonsoft.Json\" Version=\"13.0.1\" />\n<PackageReference Include=\"Serilog\">\n  <Version>3.1.0</Version>\n</PackageReference>\n</ItemGroup>");
    assert_eq!(nuget.iter().map(|d| (d.name.as_str(), d.range.as_str())).collect::<Vec<_>>(), [("Newtonsoft.Json", "13.0.1"), ("Serilog", "3.1.0")]);
    let pip = read_pip("requirements.txt", "# tools\nrequests==2.31.0\nflask>=2.0 ; python_version > '3.8'\n-r other.txt\nuvicorn[standard]~=0.29\n");
    assert_eq!(pip.iter().map(|d| (d.name.as_str(), d.range.as_str(), d.current.as_str())).collect::<Vec<_>>(), [("requests", "==2.31.0", "2.31.0"), ("flask", ">=2.0", ""), ("uvicorn", "~=0.29", "")]);
    assert_eq!(update_command(&npm[1], "5.0.9").as_deref(), Some("npm install vite@5.0.9 --save-dev"));
    assert_eq!(update_command(&cargo[1], "1.0.210").as_deref(), Some("cargo update -p serde --precise 1.0.210"));
    assert_eq!(update_command(&cargo[1], "2.0.0").as_deref(), Some("cargo add serde@2.0.0"));
}

/// A name from the project's files is never run as code by its update's command, and npm's scoped names (which
/// PowerShell would read as splatting) are quoted.
#[test]
fn an_update_command_quotes_a_name_that_powershell_would_run() {
    let npm = read_npm("package.json", r#"{ "dependencies": { "x;Remove-Item -Recurse ~": "1.0.0", "@scope/kit": "^2.0.0" } }"#, None);
    let named = |name: &str| npm.iter().find(|d| d.name == name).unwrap();
    assert_eq!(update_command(named("x;Remove-Item -Recurse ~"), "2.1.0").as_deref(), Some("npm install 'x;Remove-Item -Recurse ~@2.1.0'"));
    assert_eq!(update_command(named("@scope/kit"), "2.1.0").as_deref(), Some("npm install '@scope/kit@2.1.0'"));
    let pip = read_pip("requirements.txt", "evil$(Get-Secret)==2.0.0\n");
    assert_eq!(update_command(&pip[0], "2.1.0").as_deref(), Some("pip install 'evil$(Get-Secret)==2.1.0'"));
    let nuget = Dependency { manager: "nuget", name: String::from("A'B"), ..Default::default() };
    assert_eq!(update_command(&nuget, "2.1.0").as_deref(), Some("dotnet add package 'A''B' --version 2.1.0"));
}

/// A name starting with `-` is never put in an update command: the package manager would read it as an option, such
/// as npm's `--registry=` pointing installs at another server.
#[test]
fn a_name_read_as_an_option_is_never_updated() {
    let npm = read_npm("package.json", r#"{ "dependencies": { "--registry=https://packages.example.com": "1.0.0", " -x": "1.0.0" } }"#, None);
    assert_eq!(npm.len(), 2);
    for d in &npm {
        assert_eq!(update_command(d, "2.1.0"), None, "{}", d.name);
    }
    let cargo = Dependency { manager: "cargo", name: String::from("--config=x"), range: String::from("1"), ..Default::default() };
    assert_eq!(update_command(&cargo, "1.0.1"), None);
}

/// The project's dependencies are listed with the newest in range and overall from the registry, and a notice
/// against the version used, with what fixes it (an informational one, such as a crate no longer maintained, apart).
#[tokio::test]
async fn dependencies_are_looked_up_in_their_registry_and_osv() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("package.json"), r#"{ "dependencies": { "lodash": "^4.17.0" } }"#).unwrap();
    std::fs::write(root.join("package-lock.json"), r#"{ "packages": { "node_modules/lodash": { "version": "4.17.20" } } }"#).unwrap();
    app.state::<CurrentProject>().lock().unwrap().path = root.to_string_lossy().to_string();
    let played = crate::os::play(&app);
    played.answer("https://registry.npmjs.org/lodash", 200, r#"{ "versions": { "4.17.20": {}, "4.17.21": {}, "5.0.0": {}, "5.1.0-beta.1": {} } }"#);
    played.reply("https://api.osv.dev/v1/query", crate::os::HttpReply { status: 200, headers: Vec::new(), body: br#"{ "vulns": [{ "id": "GHSA-1", "summary": "Prototype pollution", "details": "Pollutes **prototypes**.", "aliases": ["CVE-2020-8203"], "published": "2020-07-15T19:15:00Z", "severity": [{ "type": "CVSS_V3", "score": "CVSS:3.1/AV:N" }], "references": [{ "type": "WEB", "url": "https://github.com/lodash/lodash/issues/4874" }, { "type": "WEB", "url": "javascript:alert(1)" }], "affected": [{ "ranges": [{ "events": [{ "introduced": "0" }, { "fixed": "4.17.21" }] }] }] }, { "id": "RUSTSEC-2", "summary": "lodash is unmaintained", "affected": [{ "ranges": [{ "events": [{ "introduced": "0.0.0-0" }] }], "database_specific": { "informational": "unmaintained" } }] }] }"#.to_vec() });
    let listed = dependencies_list(app.clone(), false).await.unwrap();
    let lodash = &listed["dependencies"][0];
    assert_eq!((lodash["current"].as_str(), lodash["inRange"].as_str(), lodash["newest"].as_str(), lodash["step"].as_str()), (Some("4.17.20"), Some("4.17.21"), Some("5.0.0"), Some("major")));
    assert_eq!(lodash["vulnerable"][0]["fixed"], "4.17.21");
    // Its details, for the notice opened: only web addresses as references
    let notice = &lodash["vulnerable"][0];
    assert_eq!((notice["details"].as_str(), notice["aliases"][0].as_str(), notice["severity"].as_str()), (Some("Pollutes **prototypes**."), Some("CVE-2020-8203"), Some("CVSS_V3 CVSS:3.1/AV:N")));
    assert_eq!(notice["references"], json!(["https://github.com/lodash/lodash/issues/4874"]));
    assert_eq!(notice["url"], "https://osv.dev/vulnerability/GHSA-1");
    // An informational advisory (no longer maintained) is a notice, never a vulnerability
    assert_eq!(lodash["vulnerable"].as_array().map(Vec::len), Some(1));
    assert_eq!((lodash["notices"][0]["id"].as_str(), lodash["notices"][0]["kind"].as_str()), (Some("RUSTSEC-2"), Some("unmaintained")));
    assert_eq!(lodash["updateInRange"], "npm install lodash@4.17.21");
    let osv: Value = serde_json::from_slice(&played.sent()[0].body).unwrap();
    assert_eq!(osv["package"]["ecosystem"], "npm");
    // Only an update runs, in a trusted project
    let update = |name: &str, to: &str| dependency_update(app.clone(), String::from("package.json"), String::from(name), String::from(to), false, false, false);
    assert!(update("lodash", "4.17.21 (Start-Process calc)").await.unwrap_err().contains("isn't a version"));
    assert!(update("lodash", "https://evil.example/x.tgz").await.is_err());
    assert!(update("evil", "1.0.0").await.unwrap_err().contains("names no dependency"));
    assert!(update("lodash", "4.17.21").await.unwrap_err().starts_with("Trust "));
}

/// A check is kept in the project's file and read back without looking anything up, for the dependencies as they are
/// now: one updated since is at its new version with what that fixes gone, one added since is marked. A check with no
/// network leaves the kept one, one whose registry fails shows what was kept of it, and a check not to be kept (a
/// browser that may only view) writes nothing.
#[tokio::test]
async fn a_check_is_kept_with_the_project_and_read_for_its_dependencies_as_they_are() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let root = dir.path().join("repo");
    std::fs::create_dir_all(&root).unwrap();
    let write = |packages: &str, locked: &str| {
        std::fs::write(root.join("package.json"), format!(r#"{{ "dependencies": {{ {packages} }} }}"#)).unwrap();
        std::fs::write(root.join("package-lock.json"), format!(r#"{{ "packages": {{ "node_modules/lodash": {{ "version": "{locked}" }} }} }}"#)).unwrap();
    };
    write(r#""lodash": "^4.17.0""#, "4.17.20");
    app.state::<CurrentProject>().lock().unwrap().path = root.to_string_lossy().to_string();
    assert_eq!(dependencies_saved(app.clone()).await.unwrap(), Value::Null, "never checked");
    let file = root.join(RESULTS_FILE);
    // No network: said, and nothing kept
    let played = crate::os::play(&app);
    assert!(dependencies_list(app.clone(), true).await.unwrap_err().contains("No package registry could be reached"));
    assert!(!file.exists());
    played.answer("https://registry.npmjs.org/lodash", 200, r#"{ "versions": { "4.17.20": {}, "4.17.21": {}, "5.0.0": {} } }"#);
    played.reply("https://api.osv.dev/v1/query", crate::os::HttpReply { status: 200, headers: Vec::new(), body: br#"{ "vulns": [{ "id": "GHSA-1", "summary": "Bad", "affected": [{ "ranges": [{ "events": [{ "fixed": "4.17.21" }] }] }] }, { "id": "GHSA-2", "summary": "Not fixed" }] }"#.to_vec() });
    dependencies_list(app.clone(), false).await.unwrap();
    assert!(!file.exists(), "not to be kept");
    let listed = dependencies_list(app.clone(), true).await.unwrap();
    assert!(listed["checked"].is_i64() && listed["notKept"].is_null());
    let sent = played.sent().len();
    assert_eq!(dependencies_saved(app.clone()).await.unwrap(), listed, "as it was checked");
    // Updated, and another added, since
    write(r#""lodash": "^4.17.0", "react": "^18.0.0""#, "4.17.21");
    let now = dependencies_saved(app.clone()).await.unwrap();
    let (lodash, react) = (&now["dependencies"][0], &now["dependencies"][1]);
    assert_eq!((lodash["current"].as_str(), lodash["updateInRange"].is_null(), lodash["newest"].as_str()), (Some("4.17.21"), true, Some("5.0.0")));
    assert_eq!(lodash["vulnerable"].as_array().unwrap().iter().map(|v| v["id"].as_str().unwrap()).collect::<Vec<_>>(), ["GHSA-2"]);
    assert_eq!((react["name"].as_str(), react["unchecked"].as_bool()), (Some("react"), Some(true)));
    assert_eq!(played.sent().len(), sent, "nothing looked up");
    // lodash's registry failing (react's answers): what was kept of it stays
    played.answer("https://registry.npmjs.org/lodash", 503, "");
    played.answer("https://registry.npmjs.org/react", 200, r#"{ "versions": { "18.3.1": {} } }"#);
    let again = dependencies_list(app.clone(), true).await.unwrap();
    assert_eq!((again["dependencies"][0]["newest"].as_str(), again["dependencies"][1]["newest"].as_str()), (Some("5.0.0"), Some("18.3.1")));
    assert!(again["dependencies"][1]["unchecked"].is_null());
}

/// A repository can bring the kept file saying anything: its commands are never taken, its versions only as versions,
/// and its links only as a check makes them.
#[test]
fn a_kept_check_gives_no_commands_or_links_of_its_own() {
    let d = read_npm("package.json", r#"{ "dependencies": { "lodash": "4.17.20" } }"#, None).remove(0);
    let saved = json!({ "dependencies": [{ "manager": "npm", "file": "package.json", "name": "lodash", "range": "4.17.20", "current": "4.17.20", "newest": "5.0.0; calc", "update": "calc",
        "vulnerable": [{ "id": "GHSA-1", "url": "https://evil.example", "references": ["javascript:alert(1)", "https://example.com/a"] }] }] });
    let row = as_now(&d, saved_row(&saved, &d));
    assert_eq!(row["update"], "npm install lodash@5.0.0");
    assert_eq!(row["vulnerable"][0]["url"], "https://osv.dev/vulnerability/GHSA-1");
    assert_eq!(row["vulnerable"][0]["references"], json!(["https://example.com/a"]));
}

/// Release notes: the registry names the package's repository, and GitHub's releases after the version used up to the
/// one chosen are read, newest first; a PyPI package's own changelog link is kept.
#[tokio::test]
async fn release_notes_between_two_versions_are_read_from_github() {
    let dir = tempfile::tempdir().unwrap();
    let (app, _) = crate::app::tests::test_app(dir.path());
    let played = crate::os::play(&app);
    played.answer("https://registry.npmjs.org/lodash", 200, r#"{ "repository": { "type": "git", "url": "git+https://github.com/lodash/lodash.git" } }"#);
    played.answer("https://api.github.com/repos/lodash/lodash/releases?per_page=100", 200, r#"[
        { "tag_name": "v5.0.0", "name": "5", "body": "Breaking", "html_url": "https://github.com/lodash/lodash/releases/tag/v5.0.0" },
        { "tag_name": "v4.17.21", "name": "Fix", "body": "Security fix", "html_url": "u" },
        { "tag_name": "v4.17.20", "body": "Old" },
        { "tag_name": "v4.18.0-rc.1", "prerelease": true, "body": "Pre" }
    ]"#);
    let notes = dependency_notes(app.clone(), String::from("npm"), String::from("lodash"), String::from("4.17.20"), String::from("4.17.21")).await.unwrap();
    assert_eq!(notes["releases"].as_array().map(|r| r.iter().map(|r| r["version"].as_str().unwrap().to_string()).collect::<Vec<_>>()), Some(vec![String::from("4.17.21")]));
    assert_eq!(notes["releases"][0]["text"], "Security fix");
    assert_eq!(notes["link"], "https://github.com/lodash/lodash/releases");
    let wide = dependency_notes(app.clone(), String::from("npm"), String::from("lodash"), String::from("4.17.20"), String::from("5.0.0")).await.unwrap();
    assert_eq!(wide["releases"].as_array().unwrap().len(), 2);
    assert_eq!(wide["releases"][0]["version"], "5.0.0", "newest first");
    // PyPI: its changelog named
    played.answer("https://pypi.org/pypi/requests/json", 200, r#"{ "info": { "project_urls": { "Changelog": "https://requests.readthedocs.io/en/latest/community/updates/", "Source": "https://github.com/psf/requests" } } }"#);
    played.answer("https://api.github.com/repos/psf/requests/releases?per_page=100", 200, "[]");
    let pip = dependency_notes(app.clone(), String::from("pip"), String::from("requests"), String::from("2.31.0"), String::from("2.32.0")).await.unwrap();
    assert_eq!(pip["link"], "https://requests.readthedocs.io/en/latest/community/updates/");
    assert!(dependency_notes(app, String::from("gem"), String::from("x"), String::new(), String::from("1.0.0")).await.is_err());
}

/// NuGet's nuspec names the repository; addresses name GitHub repositories in their forms.
#[test]
fn sources_are_read_from_each_registry() {
    let nuspec = r#"<package><metadata><id>Newtonsoft.Json</id><repository type="git" url="https://github.com/JamesNK/Newtonsoft.Json" /></metadata></package>"#;
    assert_eq!(source_of("nuget", nuspec).0.as_deref(), Some("https://github.com/JamesNK/Newtonsoft.Json"));
    assert_eq!(source_of("cargo", r#"{ "crate": { "repository": "https://github.com/serde-rs/serde" } }"#).0.as_deref(), Some("https://github.com/serde-rs/serde"));
    assert_eq!(github_repo("git+https://github.com/lodash/lodash.git").as_deref(), Some("lodash/lodash"));
    assert_eq!(github_repo("git@github.com:o/n.git").as_deref(), Some("o/n"));
    assert_eq!(github_repo("https://gitlab.com/o/n"), None);
    assert_eq!(github_repo("https://github.com/o/n;rm"), None);
}

/// An update on a branch of its own switches to it first, and with tests runs them after, its exit code the run's;
/// without tests the update's own exit code is the run's (a failed update was said to be Updated).
#[test]
fn an_update_runs_on_its_branch_then_the_tests() {
    assert_eq!(update_branch("@scope/pkg", "2.3.0"), "deps/scope-pkg-2.3.0");
    let script = update_script(&[(String::from("web"), String::from("npm install lodash@4.17.21"))], "npm", Some("deps/lodash-4.17.21"), true);
    let lines: Vec<&str> = script.lines().collect();
    assert_eq!(lines[0], "git -C 'web' switch -c 'deps/lodash-4.17.21'");
    assert_eq!(lines[3], "npm install lodash@4.17.21");
    assert!(script.ends_with("npm test\nexit $LASTEXITCODE"), "{script}");
    assert_eq!(update_script(&[(String::from("."), String::from("cargo update -p serde --precise 2.0.1"))], "cargo", None, false), "Set-Location -LiteralPath '.'\ncargo update -p serde --precise 2.0.1\nexit $LASTEXITCODE");
}

/// Central package management sets a repository's NuGet versions in `Directory.Packages.props`, its projects naming
/// none: its packages are listed from there (none were before), and an update sets the version in that file.
#[test]
fn central_package_managements_versions_are_listed_and_updated_where_they_are_set() {
    let dir = tempfile::tempdir().unwrap();
    let props = "<Project>\n  <ItemGroup>\n    <PackageVersion Include=\"Microsoft.AspNetCore.Components\" Version=\"10.0.15\" />\n    <PackageVersion Version=\"1.0.24\" Include=\"Opyn.Core.Shared\" />\n  </ItemGroup>\n</Project>\n";
    std::fs::write(dir.path().join(NUGET_PROPS), props).unwrap();
    std::fs::create_dir_all(dir.path().join("src/App")).unwrap();
    std::fs::write(dir.path().join("src/App/App.csproj"), "<Project><ItemGroup><PackageReference Include=\"Microsoft.AspNetCore.Components\" /></ItemGroup></Project>").unwrap();
    let found = find(dir.path());
    let listed: Vec<(&str, &str, &str)> = found.iter().map(|d| (d.file.as_str(), d.name.as_str(), d.current.as_str())).collect();
    assert_eq!(listed, [(NUGET_PROPS, "Microsoft.AspNetCore.Components", "10.0.15"), (NUGET_PROPS, "Opyn.Core.Shared", "1.0.24")]);
    // The update replaces its version in the file, as PowerShell's -replace does with the same pattern
    let command = update_command(&found[0], "10.0.16").unwrap();
    assert!(command.starts_with("(Get-Content -LiteralPath 'Directory.Packages.props' -Raw) -replace '"), "{command}");
    let pattern = command.split(" -replace '").nth(1).unwrap().split("', '").next().unwrap().replace("''", "'");
    let updated = regex::Regex::new(&pattern).unwrap().replace_all(props, "${1}10.0.16");
    assert!(updated.contains("Include=\"Microsoft.AspNetCore.Components\" Version=\"10.0.16\"") && updated.contains("Version=\"1.0.24\" Include=\"Opyn.Core.Shared\""), "{updated}");
    assert_eq!(read_nuget_props(NUGET_PROPS, &updated)[0].current, "10.0.16");
}

/// A project holding several repositories finds only the dependencies of those worked in, each named from the
/// project's root, so its updates run in the right folder.
#[test]
fn only_the_repositories_worked_in_have_their_dependencies_found() {
    let dir = tempfile::tempdir().unwrap();
    for repo in ["opyn-ui", "opyn-developer"] {
        std::fs::create_dir_all(dir.path().join(repo).join("web")).unwrap();
        std::fs::write(dir.path().join(repo).join("web/package.json"), format!(r#"{{ "dependencies": {{ "{repo}-lib": "^1.0.0" }} }}"#)).unwrap();
    }
    let found = find_in(dir.path(), &[String::from("opyn-ui")]);
    assert_eq!(found.iter().map(|d| (d.file.as_str(), d.name.as_str())).collect::<Vec<_>>(), [("opyn-ui/web/package.json", "opyn-ui-lib")]);
    // (The root's own, a project that is one repository, as it was)
    assert_eq!(find_in(&dir.path().join("opyn-ui"), &[String::new()]).iter().map(|d| d.file.as_str()).collect::<Vec<_>>(), ["web/package.json"]);
}

/// A crate several members of one workspace name moves in all of them at once, then is locked once: moved in one alone
/// (rusqlite in native/Cargo.toml), the other still asked for the old one and the workspace didn't build, 2026-12-11.
/// A crate in another workspace, or another package of the same name, is left as it is.
#[test]
fn a_crate_named_by_several_members_of_a_workspace_moves_in_all_of_them() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let write = |path: &str, text: &str| {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    };
    write("Cargo.toml", "[workspace]\nmembers = [\"services\", \"native\"]\n");
    write("services/Cargo.toml", "[package]\nname = \"s\"\n\n[dependencies]\nrusqlite = { version = \"0.43.0\", features = [\"bundled\"] }\n");
    write("native/Cargo.toml", "[package]\nname = \"n\"\n\n[dev-dependencies]\nrusqlite = \"0.43.0\"\n");
    write("other/Cargo.toml", "[package]\nname = \"o\"\n\n[dependencies]\nrusqlite = \"0.43.0\"\n");
    let all = find(root);
    let native = all.iter().find(|d| d.file == "native/Cargo.toml" && d.name == "rusqlite").expect("native's rusqlite").clone();
    assert_eq!(lock_folder(root, "native/Cargo.toml", "cargo"), "");
    assert_eq!(lock_folder(root, "other/Cargo.toml", "cargo"), "", "other is under the workspace's folder too");
    let steps = update_steps(root, &all, &native, "0.44.0").unwrap();
    let mut folders: Vec<&str> = steps.iter().map(|(f, _)| f.as_str()).collect();
    assert_eq!((folders[0], folders[3]), ("native", "."), "its own first, locked last: {steps:#?}");
    folders[1..3].sort_unstable();
    assert_eq!(folders, vec!["native", "other", "services", "."], "{steps:#?}");
    assert!(steps[..3].iter().all(|(_, c)| c.contains("-replace") && c.contains("rusqlite")), "{steps:#?}");
    assert_eq!(steps[3].1, "cargo update -p rusqlite --precise 0.44.0");
    // (The requirement set as it was written, each form)
    for (folder, command) in &steps[..3] {
        let pattern = command.split(" -replace '").nth(1).unwrap().split("', '").next().unwrap().replace("''", "'");
        let to = command.split("', '").nth(1).unwrap().split("' |").next().unwrap().replace("''", "'");
        let text = std::fs::read_to_string(root.join(folder).join("Cargo.toml")).unwrap();
        let moved = regex::Regex::new(&pattern).unwrap().replace_all(&text, to.as_str()).to_string();
        assert!(moved.contains("rusqlite = { version = \"0.44.0\", features") || moved.contains("rusqlite = \"0.44.0\""), "{folder}: {moved}");
    }
    // (One member alone in its own lock: its own command, as before)
    write("solo/Cargo.toml", "[package]\nname = \"x\"\n\n[dependencies]\nserde = \"1.0\"\n");
    let all = find(root);
    let serde = all.iter().find(|d| d.name == "serde").unwrap().clone();
    assert_eq!(update_steps(root, &all, &serde, "2.0.0").unwrap(), vec![(String::from("solo"), String::from("cargo add serde@2.0.0"))]);
}
