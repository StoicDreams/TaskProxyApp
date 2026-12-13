//! .NET projects as `dotnet test` sees them: which are test projects, the test framework each runs, the extensions it
//! references (its own `PackageReference`s, those `Directory.Build.props`/`.targets` give it, and central package
//! management's `GlobalPackageReference`s), and which runner `global.json` chooses: VSTest, or Microsoft.Testing.Platform
//! (MTP) when its `test.runner` says so.
//!
//! Project files are read as XML, not evaluated by MSBuild: a reference under a condition counts when the condition is
//! one of the usual ones (`IsTestProject`, the project's name, MSTest.Sdk's `UsingMSTestSdk`), and not otherwise.

use super::super::{relative_to, xml};
use std::path::{Path, PathBuf};

/// The extensions of .NET project files.
pub const PROJECT_FILES: &[&str] = &["csproj", "fsproj", "vbproj"];

/// Packages only a test project references (lower case): a test platform's adapter or runner, or a framework's package
/// for test projects (not the ones libraries of test helpers reference, such as `xunit.v3.extensibility.core`).
const TEST_PACKAGES: &[&str] = &[
    "microsoft.net.test.sdk",
    "xunit.runner.visualstudio",
    "xunit.v3",
    "xunit.v3.mtp-v1",
    "xunit.v3.mtp-v2",
    "xunit.v3.mtp-off",
    "xunit.v3.core",
    "xunit.v3.core.mtp-v1",
    "xunit.v3.core.mtp-v2",
    "mstest",
    "mstest.testadapter",
    "nunit3testadapter",
    "tunit",
];

/// The package of Microsoft's TRX report under MTP.
pub const TRX_PACKAGE: &str = "Microsoft.Testing.Extensions.TrxReport";
/// The package of Microsoft's code coverage under MTP.
pub const COVERAGE_PACKAGE: &str = "Microsoft.Testing.Extensions.CodeCoverage";
/// The package of coverlet under MTP.
const COVERLET_MTP: &str = "coverlet.mtp";
/// The package of coverlet under VSTest (`--collect 'XPlat Code Coverage'`).
pub const COVERLET_COLLECTOR: &str = "coverlet.collector";
/// Packages and SDKs that bring Microsoft's TRX report and code coverage with them: MSTest's metapackage and SDK, and
/// TUnit's package.
const WITH_MICROSOFT_EXTENSIONS: &[&str] = &["mstest", "mstest.sdk", "tunit"];

/// Which runs `dotnet test`'s tests.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Runner {
    VsTest,
    /// Microsoft.Testing.Platform, chosen in `global.json`: `dotnet test` takes `--solution`/`--project`, and each
    /// framework its own filter.
    Mtp,
}

/// The test framework a project runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    XunitV3,
    Xunit,
    MsTest,
    NUnit,
    TUnit,
    Other,
}

/// A .NET project file, as far as running its tests needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Project {
    /// From the project's root, with forward slashes.
    pub path: String,
    /// The assembly it builds (`AssemblyName`, else the file's name).
    pub assembly: String,
    /// The packages it references, its own and those given to it, in lower case.
    pub packages: Vec<String>,
    /// Its SDKs, in lower case (`microsoft.net.sdk.razor`, `mstest.sdk`).
    pub sdks: Vec<String>,
    pub is_test: bool,
    pub kind: Kind,
}

impl Project {
    /// The project file at `path` (in the project at `root`), when it can be read.
    pub fn read(root: &Path, path: &Path) -> Option<Project> {
        let text = std::fs::read_to_string(path).ok()?;
        let doc = xml::parse(&text).ok()?;
        let project = Some(&doc).filter(|e| e.name == "Project")?;
        let name = path.file_stem()?.to_string_lossy().to_string();
        let mut facts = Facts { name: name.clone(), is_test_project: false, mstest_sdk: false };
        let mut sdks: Vec<String> = Vec::new();
        for sdk in project.attr("Sdk").into_iter().flat_map(|s| s.split(';')) {
            sdks.push(sdk_name(sdk));
        }
        let mut found = Vec::new();
        project.descendants("Sdk", &mut found);
        project.descendants("Import", &mut found);
        for e in found {
            if let Some(sdk) = e.attr("Name").filter(|_| e.name == "Sdk").or_else(|| e.attr("Sdk")) {
                sdks.push(sdk_name(sdk));
            }
        }
        sdks.dedup();
        facts.mstest_sdk = sdks.iter().any(|s| s == "mstest.sdk");
        let mut properties = Vec::new();
        project.descendants("PropertyGroup", &mut properties);
        let property = |name: &str| properties.iter().filter_map(|g| g.child(name)).map(|e| e.text().trim().to_string()).next_back();
        facts.is_test_project = property("IsTestProject").is_some_and(|v| v.eq_ignore_ascii_case("true"));
        let assembly = property("AssemblyName").filter(|a| !a.is_empty() && !a.contains("$(")).unwrap_or(name);
        let mut packages = references(project, &facts, "PackageReference");
        let dir = path.parent().unwrap_or(root);
        // (What the files it imports reference, as a repo's shared Test.targets gives its test projects their framework)
        packages.extend(imported_references(root, project, dir, &facts, &mut vec![path.to_path_buf()]));
        for file in given_by(root, dir, "Directory.Build.props").into_iter().chain(given_by(root, dir, "Directory.Build.targets")) {
            if let Some(given) = std::fs::read_to_string(&file).ok().and_then(|t| xml::parse(&t).ok()) {
                packages.extend(references(&given, &facts, "PackageReference"));
            }
        }
        for file in given_by(root, dir, "Directory.Packages.props") {
            if let Some(given) = std::fs::read_to_string(&file).ok().and_then(|t| xml::parse(&t).ok()) {
                packages.extend(references(&given, &facts, "GlobalPackageReference"));
            }
        }
        packages.sort();
        packages.dedup();
        let is_test = facts.is_test_project || facts.mstest_sdk || packages.iter().any(|p| TEST_PACKAGES.contains(&p.as_str()));
        let kind = kind_of(&packages, &sdks);
        Some(Project { path: relative_to(root, &path.to_string_lossy()), assembly, packages, sdks, is_test, kind })
    }

    /// Whether it references `package` (by any letters' case).
    pub fn has(&self, package: &str) -> bool {
        self.packages.iter().any(|p| p.eq_ignore_ascii_case(package))
    }

    fn with_microsoft_extensions(&self) -> bool {
        WITH_MICROSOFT_EXTENSIONS.iter().any(|w| self.has(w) || self.sdks.iter().any(|s| s == w))
    }

    /// The option making it write a TRX report under MTP: xUnit.net v3's own, else Microsoft's when it's referenced.
    pub fn trx_option(&self) -> Option<&'static str> {
        if self.kind == Kind::XunitV3 {
            return Some("--report-xunit-trx");
        }
        (self.has(TRX_PACKAGE) || self.with_microsoft_extensions()).then_some("--report-trx")
    }

    /// The options making it collect Cobertura coverage under MTP, into `out` when the tool lets it be named: coverlet's
    /// MTP extension, else Microsoft's code coverage; None when it references neither.
    pub fn mtp_coverage(&self, out: &Path) -> Option<String> {
        if self.has(COVERLET_MTP) {
            return Some(String::from(" --coverlet --coverlet-output-format cobertura"));
        }
        (self.has(COVERAGE_PACKAGE) || self.with_microsoft_extensions()).then(|| format!(" --coverage --coverage-output-format cobertura --coverage-output {}", super::super::q(&out.to_string_lossy())))
    }
}

/// The SDK's name, lower case, without a version (`MSTest.Sdk/3.8.2` is `mstest.sdk`).
fn sdk_name(sdk: &str) -> String {
    sdk.trim().split('/').next().unwrap_or_default().to_lowercase()
}

/// What a condition can be read against.
struct Facts {
    name: String,
    is_test_project: bool,
    mstest_sdk: bool,
}

/// The packages `project` references with `element`s (`PackageReference`, `GlobalPackageReference`) whose conditions,
/// and their `ItemGroup`'s, hold for the project `facts` describe.
fn references(project: &xml::Element, facts: &Facts, element: &str) -> Vec<String> {
    let mut out = Vec::new();
    for group in project.elements().filter(|e| e.name == "ItemGroup") {
        if !holds(group.attr("Condition"), facts) {
            continue;
        }
        for item in group.elements().filter(|e| e.name == element) {
            if let Some(include) = item.attr("Include").filter(|_| holds(item.attr("Condition"), facts)) {
                out.extend(include.split(';').map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()));
            }
        }
    }
    out
}

/// Whether an MSBuild condition holds for the project `facts` describe: none, or the usual ones read; one this can't
/// read doesn't.
fn holds(condition: Option<&str>, facts: &Facts) -> bool {
    let Some(condition) = condition.map(str::trim).filter(|c| !c.is_empty()) else { return true };
    // (ASCII's lower case only: it keeps every letter's length, so places found in it are the same in `condition`)
    let lower = condition.to_ascii_lowercase();
    if lower.contains(" or ") {
        return split_words(condition, " or ").iter().any(|part| holds(Some(part), facts));
    }
    if lower.contains(" and ") {
        return split_words(condition, " and ").iter().all(|part| holds(Some(part), facts));
    }
    let part = condition.trim().trim_start_matches('(').trim_end_matches(')').trim();
    read_condition(part, facts).unwrap_or(false)
}

/// `text` split at `word` (lower case, with its spaces) in any letters' case.
fn split_words(text: &str, word: &str) -> Vec<String> {
    // (ASCII's lower case: Unicode's can change a letter's length (`İ`), and the places found then aren't `text`'s, so
    // cutting `text` at them panicked)
    let lower = text.to_ascii_lowercase();
    let mut parts = Vec::new();
    let mut from = 0;
    while let Some(at) = lower[from..].find(word) {
        parts.push(text[from..from + at].to_string());
        from += at + word.len();
    }
    parts.push(text[from..].to_string());
    parts
}

/// One comparison or name test: `'$(IsTestProject)' == 'true'`, `$(MSBuildProjectName.EndsWith('Tests'))`, …
fn read_condition(part: &str, facts: &Facts) -> Option<bool> {
    let quoted = |text: &str| -> Option<String> {
        let start = text.find('\'')? + 1;
        let end = text[start..].find('\'')? + start;
        Some(text[start..end].to_string())
    };
    if let Some(rest) = part.find("$(MSBuildProjectName.").map(|at| &part[at + "$(MSBuildProjectName.".len()..]) {
        let value = quoted(rest)?;
        let negated = part.starts_with('!');
        let result = if rest.starts_with("EndsWith(") {
            facts.name.ends_with(&value)
        } else if rest.starts_with("StartsWith(") {
            facts.name.starts_with(&value)
        } else if rest.starts_with("Contains(") {
            facts.name.contains(&value)
        } else {
            return None;
        };
        return Some(result != negated);
    }
    let (left, right, equal) = if let Some((l, r)) = part.split_once("!=") {
        (l, r, false)
    } else if let Some((l, r)) = part.split_once("==") {
        (l, r, true)
    } else {
        return None;
    };
    let (left, right) = (left.trim().trim_matches('\''), right.trim().trim_matches('\''));
    let (variable, value) = if left.starts_with("$(") { (left, right) } else { (right, left) };
    let actual = match variable {
        "$(IsTestProject)" => facts.is_test_project.to_string(),
        "$(UsingMSTestSdk)" => facts.mstest_sdk.to_string(),
        "$(MSBuildProjectName)" => facts.name.clone(),
        _ => return None,
    };
    Some(actual.eq_ignore_ascii_case(value) == equal)
}

/// The `file`s MSBuild gives a project in `dir` (inside the project at `root`): the nearest one up to the root, and
/// those above it it imports in turn (`GetPathOfFileAbove`).
/// The package references of the files `project` (in `dir`) imports, and of the files they import, each read once.
/// An import is followed when its path is plain or starts with `$(MSBuildThisFileDirectory)`, and stays in the project.
fn imported_references(root: &Path, project: &xml::Element, dir: &Path, facts: &Facts, seen: &mut Vec<PathBuf>) -> Vec<String> {
    let mut imports = Vec::new();
    project.descendants("Import", &mut imports);
    let mut packages = Vec::new();
    for import in imports {
        let Some(written) = import.attr("Project") else { continue };
        let written = written.trim().replace("$(MSBuildThisFileDirectory)", "").replace('\\', "/");
        if written.is_empty() || written.contains("$(") {
            continue;
        }
        let Ok(file) = dir.join(&written).canonicalize() else { continue };
        if !file.starts_with(root.canonicalize().unwrap_or_else(|_| root.to_path_buf())) || seen.contains(&file) || !file.is_file() {
            continue;
        }
        seen.push(file.clone());
        let Some(doc) = std::fs::read_to_string(&file).ok().and_then(|t| xml::parse(&t).ok()) else { continue };
        packages.extend(references(&doc, facts, "PackageReference"));
        let next = file.parent().map(Path::to_path_buf).unwrap_or_else(|| dir.to_path_buf());
        packages.extend(imported_references(root, &doc, &next, facts, seen));
    }
    packages
}

fn given_by(root: &Path, dir: &Path, file: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut at = Some(dir.to_path_buf());
    while let Some(folder) = at {
        if !folder.starts_with(root) {
            break;
        }
        let candidate = folder.join(file);
        if candidate.is_file() {
            let goes_on = std::fs::read_to_string(&candidate).is_ok_and(|t| t.contains("GetPathOfFileAbove") || t.contains("GetDirectoryNameOfFileAbove"));
            out.push(candidate);
            if !goes_on {
                break;
            }
        }
        at = folder.parent().map(Path::to_path_buf);
    }
    out
}

/// The framework the packages and SDKs name.
fn kind_of(packages: &[String], sdks: &[String]) -> Kind {
    let any = |test: &dyn Fn(&str) -> bool| packages.iter().any(|p| test(p));
    if any(&|p| p.starts_with("xunit.v3") && !p.contains("extensibility") && !p.contains("assert") && !p.contains("common")) {
        Kind::XunitV3
    } else if any(&|p| p == "tunit") {
        Kind::TUnit
    } else if sdks.iter().any(|s| s == "mstest.sdk") || any(&|p| p.starts_with("mstest")) {
        Kind::MsTest
    } else if any(&|p| p.starts_with("nunit")) {
        Kind::NUnit
    } else if any(&|p| p == "xunit" || p == "xunit.core" || p == "xunit.runner.visualstudio") {
        Kind::Xunit
    } else {
        Kind::Other
    }
}

/// The project's test projects, from its root (each project file under it, a few folders deep, that's a test project).
pub fn test_projects(root: &Path) -> Vec<Project> {
    let mut found: Vec<Project> = ignore::WalkBuilder::new(root)
        .max_depth(Some(6))
        .build()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| PROJECT_FILES.contains(&x.to_string_lossy().as_ref())))
        .filter_map(|e| Project::read(root, e.path()))
        .filter(|p| p.is_test)
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// The runner `dotnet test` uses for `target` (a solution or project, from `root`), which it's run from: MTP when the
/// nearest `global.json` from `root` up says `"test": { "runner": "Microsoft.Testing.Platform" }`. The SDK reads it
/// from the folder it runs in up, never from the project's: one beside the project (a repository's, in a project
/// holding several) was read, its runner's arguments given to a `dotnet test` running the other, 2026-12-11.
pub fn runner_for(root: &Path, _target: &str) -> Runner {
    for folder in root.ancestors() {
        if let Ok(text) = std::fs::read_to_string(folder.join("global.json")) {
            return if chooses_mtp(&text) { Runner::Mtp } else { Runner::VsTest };
        }
    }
    Runner::VsTest
}

/// Whether a `global.json`'s text chooses MTP (comments allowed, as the SDK allows them).
pub fn chooses_mtp(text: &str) -> bool {
    let read: serde_json::Value = serde_json::from_str(&without_comments(text)).unwrap_or_default();
    read["test"]["runner"].as_str().is_some_and(|r| r.eq_ignore_ascii_case("Microsoft.Testing.Platform"))
}

/// JSON `text` without `//` and `/* */` comments outside strings.
fn without_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(c) = chars.next() {
        if in_string {
            out.push(c);
            if c == '\\' {
                out.extend(chars.next());
            } else if c == '"' {
                in_string = false;
            }
            continue;
        }
        match (c, chars.peek()) {
            ('"', _) => {
                in_string = true;
                out.push(c);
            }
            ('/', Some('/')) => {
                for c in chars.by_ref() {
                    if c == '\n' {
                        out.push('\n');
                        break;
                    }
                }
            }
            ('/', Some('*')) => {
                chars.next();
                let mut last = ' ';
                for c in chars.by_ref() {
                    if last == '*' && c == '/' {
                        break;
                    }
                    last = c;
                }
            }
            _ => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A condition holding letters whose lower case is longer (`İ`) is still split at its `or`s and `and`s: split by
    /// places found in its lower case, it was cut where it has no such place, and panicked (a project file from
    /// anywhere is read as its project is listed).
    #[test]
    fn a_condition_with_letters_that_grow_in_lower_case_is_split_at_its_words() {
        assert_eq!(split_words("\u{130}\u{130}\u{130}\u{130} OR b or c", " or "), ["\u{130}\u{130}\u{130}\u{130}", "b", "c"]);
        let facts = Facts { name: String::from("Shop.Tests"), is_test_project: true, mstest_sdk: false };
        assert!(holds(Some("'$(X)' == '\u{130}\u{130}\u{130}\u{130}' Or '$(IsTestProject)' == 'true'"), &facts));
        assert!(!holds(Some("'$(X)' == '\u{130}\u{130}\u{130}\u{130}' And '$(IsTestProject)' == 'true'"), &facts));
    }

    fn write(root: &Path, path: &str, text: &str) {
        let full = root.join(path);
        std::fs::create_dir_all(full.parent().unwrap()).unwrap();
        std::fs::write(full, text).unwrap();
    }

    /// `global.json`'s `test.runner` chooses MTP, comments and all; without it (or with VSTest named) it's VSTest.
    #[test]
    fn global_json_chooses_the_runner() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "Shop.slnx", "<Solution />");
        assert_eq!(runner_for(root, "Shop.slnx"), Runner::VsTest);
        write(root, "global.json", "{\n  // The runner\n  \"sdk\": { \"version\": \"2.0.100\" },\n  /* MTP */ \"test\": { \"runner\": \"Microsoft.Testing.Platform\" }\n}");
        assert_eq!(runner_for(root, "Shop.slnx"), Runner::Mtp);
        write(root, "tests/Shop.Tests/Shop.Tests.csproj", "<Project />");
        assert_eq!(runner_for(root, "tests/Shop.Tests/Shop.Tests.csproj"), Runner::Mtp, "the one where dotnet runs");
        // (One beside the project isn't read by a dotnet run from the root, so it isn't here either)
        write(root, "tests/global.json", "{ \"test\": { \"runner\": \"VSTest\" } }");
        assert_eq!(runner_for(root, "tests/Shop.Tests/Shop.Tests.csproj"), Runner::Mtp, "not the project's own");
        std::fs::remove_file(root.join("global.json")).unwrap();
        write(root, "repo/global.json", "{ \"test\": { \"runner\": \"Microsoft.Testing.Platform\" } }");
        write(root, "repo/tests/A.Tests/A.Tests.csproj", "<Project />");
        assert_eq!(runner_for(root, "repo/tests/A.Tests/A.Tests.csproj"), Runner::VsTest, "a repository's own below the root");
        assert_eq!(runner_for(&root.join("repo"), "tests/A.Tests/A.Tests.csproj"), Runner::Mtp, "run from the repository");
        assert!(!chooses_mtp("{ \"sdk\": { \"rollForward\": \"latestMajor\" } }"));
    }

    /// Test projects are found by their own references, by those Directory.Build.props gives them (under a condition
    /// on their name or IsTestProject) and central package management's global references, and by MSTest.Sdk; a Razor
    /// test project is one like any other, and a library of test helpers isn't one.
    #[test]
    fn test_projects_are_found_however_they_reference_their_framework() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "src/Shop/Shop.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="Newtonsoft.Json" /></ItemGroup></Project>"#);
        write(root, "src/Helpers/Helpers.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="xunit.v3.extensibility.core" /></ItemGroup></Project>"#);
        write(root, "tests/Directory.Build.props", r#"<Project><ItemGroup Condition="$(MSBuildProjectName.EndsWith('.Tests'))"><PackageReference Include="Microsoft.NET.Test.Sdk" /><PackageReference Include="NUnit3TestAdapter" /></ItemGroup></Project>"#);
        write(root, "tests/Shop.Tests/Shop.Tests.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="NUnit" /></ItemGroup></Project>"#);
        write(root, "tests/Shop.Benchmarks/Shop.Benchmarks.csproj", r#"<Project Sdk="Microsoft.NET.Sdk" />"#);
        write(root, "tests/Shop.MsTests/Shop.MsTests.csproj", r#"<Project Sdk="MSTest.Sdk/2.0.0"><PropertyGroup><AssemblyName>Shop.Ms</AssemblyName></PropertyGroup></Project>"#);
        write(root, "web/Directory.Packages.props", r#"<Project><ItemGroup Condition="'$(IsTestProject)' == 'true'"><GlobalPackageReference Include="Microsoft.NET.Test.Sdk" /></ItemGroup></Project>"#);
        write(root, "web/Web.Tests/Web.Tests.csproj", r#"<Project Sdk="Microsoft.NET.Sdk.Razor"><PropertyGroup><IsTestProject>true</IsTestProject></PropertyGroup><ItemGroup><PackageReference Include="bunit" /><PackageReference Include="xunit.v3" /></ItemGroup></Project>"#);
        write(root, "web/Web/Web.csproj", r#"<Project Sdk="Microsoft.NET.Sdk.Razor" />"#);
        let found: Vec<(String, Kind, String)> = test_projects(root).into_iter().map(|p| (p.path, p.kind, p.assembly)).collect();
        assert_eq!(found, vec![
            (String::from("tests/Shop.MsTests/Shop.MsTests.csproj"), Kind::MsTest, String::from("Shop.Ms")),
            (String::from("tests/Shop.Tests/Shop.Tests.csproj"), Kind::NUnit, String::from("Shop.Tests")),
            (String::from("web/Web.Tests/Web.Tests.csproj"), Kind::XunitV3, String::from("Web.Tests")),
        ]);
        let razor = Project::read(root, &root.join("web/Web.Tests/Web.Tests.csproj")).unwrap();
        assert!(razor.sdks.contains(&String::from("microsoft.net.sdk.razor")) && razor.has("Microsoft.NET.Test.Sdk"));
    }

    /// A project's references include those of the files it imports (`<Import Project="..\..\Test.targets" />`, and the
    /// files they import in turn): a repo's test projects given xunit.v3 by a shared targets file were taken for no
    /// framework, so Task Proxy asked to add Microsoft's TRX package to each and never asked xUnit for its own TRX.
    #[test]
    fn references_of_imported_files_count() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "Test.targets", r#"<Project xmlns="http://schemas.microsoft.com/developer/msbuild/2003"><Import Project="$(MSBuildThisFileDirectory)More.targets" /><ItemGroup><PackageReference Include="xunit.v3" /></ItemGroup></Project>"#);
        write(root, "More.targets", r#"<Project><ItemGroup><PackageReference Include="Microsoft.NET.Test.Sdk" /></ItemGroup><Import Project="Test.targets" /></Project>"#);
        write(root, "tests/Shop.Tests/Shop.Tests.csproj", r#"<Project Sdk="Microsoft.NET.Sdk"><PropertyGroup><IsTestProject>true</IsTestProject></PropertyGroup><Import Project="..\..\Test.targets" /><Import Project="..\..\Missing.targets" /></Project>"#);
        let project = Project::read(root, &root.join("tests/Shop.Tests/Shop.Tests.csproj")).unwrap();
        assert_eq!(project.kind, Kind::XunitV3);
        assert!(project.has("Microsoft.NET.Test.Sdk"), "the imported file's own import counts too");
        assert_eq!(project.trx_option(), Some("--report-xunit-trx"));
    }

    /// Under MTP, xUnit.net v3 writes its own TRX and the others Microsoft's when they reference it (MSTest's SDK and
    /// TUnit bring it); coverage is coverlet's MTP extension or Microsoft's, and none from coverlet.collector.
    #[test]
    fn a_projects_trx_and_coverage_options_follow_its_references() {
        let project = |packages: &[&str], sdks: &[&str], kind: Kind| Project {
            path: String::from("T/T.csproj"),
            assembly: String::from("T"),
            packages: packages.iter().map(|p| p.to_lowercase()).collect(),
            sdks: sdks.iter().map(|s| s.to_string()).collect(),
            is_test: true,
            kind,
        };
        let out = Path::new("/r/cov.xml");
        let xunit = project(&["xunit.v3", "coverlet.collector"], &[], Kind::XunitV3);
        assert_eq!((xunit.trx_option(), xunit.mtp_coverage(out)), (Some("--report-xunit-trx"), None));
        let nunit = project(&["nunit", "nunit3testadapter"], &[], Kind::NUnit);
        assert_eq!(nunit.trx_option(), None);
        let nunit = project(&["nunit", "microsoft.testing.extensions.trxreport", "coverlet.mtp"], &[], Kind::NUnit);
        assert_eq!((nunit.trx_option(), nunit.mtp_coverage(out).as_deref()), (Some("--report-trx"), Some(" --coverlet --coverlet-output-format cobertura")));
        let mstest = project(&[], &["mstest.sdk"], Kind::MsTest);
        assert_eq!(mstest.trx_option(), Some("--report-trx"));
        assert_eq!(mstest.mtp_coverage(out).as_deref(), Some(" --coverage --coverage-output-format cobertura --coverage-output '/r/cov.xml'"));
    }
}
