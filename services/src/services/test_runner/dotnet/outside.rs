//! Coverage of .NET tests measured from outside, by Microsoft's `dotnet-coverage` tool around `dotnet test`: for test
//! projects that reference none of their runner's coverage packages, which are left as they are (2026-12-30: a team's
//! own scripts collect it this way, and its runner's package would have been added to every one of its projects). Only
//! the project's own assemblies are measured, not its test projects': with none named, the SDK and MSBuild running the
//! tests were measured too, a report of 30 MB with none of the project in it.

use super::projects::Project;
use super::q;
use std::path::{Path, PathBuf};

/// Finds the tool as `$dotnetCoverage`: on the PATH, else where `dotnet tool install --global` puts it (a new install's
/// folder isn't on the PATH of an app already open); empty when it isn't installed.
const FIND: &str = "$dotnetCoverage = 'dotnet-coverage'\nif (-not (Get-Command $dotnetCoverage -ErrorAction SilentlyContinue)) { $dotnetCoverage = Join-Path $HOME '.dotnet/tools/dotnet-coverage' }\nif (-not (Get-Command $dotnetCoverage -ErrorAction SilentlyContinue)) { $dotnetCoverage = '' }";
/// Says whether the tool is installed: `ready` or `missing`.
pub const LOOK: &str = "$dotnetCoverage = 'dotnet-coverage'\nif (-not (Get-Command $dotnetCoverage -ErrorAction SilentlyContinue)) { $dotnetCoverage = Join-Path $HOME '.dotnet/tools/dotnet-coverage' }\nif (Get-Command $dotnetCoverage -ErrorAction SilentlyContinue) { 'ready' } else { 'missing' }";
pub const INSTALL: &str = "& dotnet tool install --global dotnet-coverage";

/// The file a run leaves in its folder when the tool wasn't there: its tests ran without coverage.
const NOT_INSTALLED: &str = "dotnet-coverage-missing";
const SETTINGS: &str = "dotnet-coverage.xml";

/// Whether the run that wrote in `dir` found no `dotnet-coverage`.
pub fn wasnt_installed(dir: &Path) -> bool {
    dir.join(NOT_INSTALLED).is_file()
}

fn xml(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The tool's settings: the assemblies under `root` are measured, those of its test `projects` not.
fn settings(root: &Path, projects: &[Project]) -> String {
    // (Opened through a link, the assemblies are named by either path)
    let mut roots: Vec<PathBuf> = vec![root.to_path_buf()];
    roots.extend(std::fs::canonicalize(root).ok().filter(|real| real != root));
    let line = |pattern: String| format!("        <ModulePath>{}</ModulePath>\n", xml(&pattern));
    let include: String = roots
        .iter()
        .map(|r| {
            let path = r.to_string_lossy().trim_start_matches(r"\\?\").replace('\\', "/");
            line(format!(r"^{}[\\/].*", path.trim_end_matches('/').split('/').map(regex::escape).collect::<Vec<_>>().join(r"[\\/]")))
        })
        .collect();
    let exclude: String = projects.iter().map(|p| line(format!(r".*[\\/]{}\.(dll|exe)$", regex::escape(&p.assembly)))).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<Configuration>\n  <CodeCoverage>\n    <ModulePaths>\n      <Include>\n{include}      </Include>\n      <Exclude>\n{exclude}      </Exclude>\n    </ModulePaths>\n    <EnableStaticManagedInstrumentation>False</EnableStaticManagedInstrumentation>\n    <EnableDynamicManagedInstrumentation>True</EnableDynamicManagedInstrumentation>\n  </CodeCoverage>\n</Configuration>\n"
    )
}

/// The PowerShell a run writing in `dir` starts with: the tool found, or its absence said and left in `dir`. Its
/// settings are written there (not written, the tool says so in the run's output).
pub fn prepare(root: &Path, projects: &[Project], dir: &Path) -> Vec<String> {
    let _ = std::fs::write(dir.join(SETTINGS), settings(root, projects));
    let mut lines: Vec<String> = FIND.lines().map(String::from).collect();
    lines.push(format!("if (-not $dotnetCoverage) {{ Write-Host \"dotnet-coverage isn't installed: the tests run without coverage.\"; Set-Content -LiteralPath {} -Value '' }}", q(&dir.join(NOT_INSTALLED).to_string_lossy())));
    lines
}

/// `line` (a `& dotnet test …`) run by the tool, its report written in `folder` (in the run's own), or as it is when
/// the tool isn't installed.
pub fn around(line: &str, folder: &Path) -> Vec<String> {
    let test = line.strip_prefix("& dotnet ").unwrap_or(line);
    let settings = folder.parent().unwrap_or(folder).join(SETTINGS);
    // (`--` ends the tool's own options: without it, `dotnet test`'s `--output` was read as the report's)
    let with = format!("'collect', '--nologo', '-s', {}, '-f', 'cobertura', '-o', {}, '--', 'dotnet'", q(&settings.to_string_lossy()), q(&folder.join("coverage.cobertura.xml").to_string_lossy()));
    vec![
        String::from("$run = 'dotnet'; $with = @()"),
        format!("if ($dotnetCoverage) {{ $run = $dotnetCoverage; $with = @({with}) }}"),
        format!("& $run @with {test}"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only what's under the project's root is measured, its test projects' own assemblies not, names with letters a
    /// pattern or XML reads specially as they are.
    #[test]
    fn the_projects_own_assemblies_are_measured() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("R&D (new)");
        std::fs::create_dir_all(root.join("tests")).unwrap();
        let file = root.join("tests/Shop.Tests.csproj");
        std::fs::write(&file, r#"<Project Sdk="Microsoft.NET.Sdk"><ItemGroup><PackageReference Include="xunit.v3" /></ItemGroup></Project>"#).unwrap();
        let text = settings(&root, &[Project::read(&root, &file).unwrap()]);
        let patterns: Vec<regex::Regex> = text.lines().filter_map(|l| l.trim().strip_prefix("<ModulePath>")?.strip_suffix("</ModulePath>")).map(|p| regex::Regex::new(&p.replace("&amp;", "&")).unwrap()).collect();
        let (excluded, included) = patterns.split_last().unwrap();
        let measured = |path: &str| included.iter().any(|r| r.is_match(path)) && !excluded.is_match(path);
        let at = |path: &str| root.join(path).to_string_lossy().to_string();
        assert!(measured(&at("src/bin/Debug/Shop.dll")) && measured(&at("tests/bin/Shop.dll")));
        assert!(measured(&at("src/bin/Debug/Shop.dll").replace('/', "\\")), "a Windows path's separators");
        assert!(!measured(&at("tests/bin/Shop.Tests.dll")) && !measured("/usr/share/dotnet/sdk/MSBuild.dll"), "{text}");
        assert!(text.contains("&amp;D") && !text.contains("&D"), "{text}");
    }

    /// Proxy Terminal runs these scripts where PowerShell isn't installed.
    #[test]
    fn proxy_terminal_can_run_them() {
        let dir = tempfile::tempdir().unwrap();
        let mut lines = prepare(dir.path(), &[], dir.path());
        lines.extend(around("& dotnet test --project 'a b' --output Detailed", &dir.path().join("dotnet-outside-0")));
        for script in [LOOK.to_string(), lines.join("\n")] {
            assert!(proxsh::translate::powershell(&script).is_ok(), "{script}");
        }
    }
}
