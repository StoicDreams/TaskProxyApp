//! How Setup installs each tool it knows, on each system: a table of the ready-made tools (their names, the command and
//! arguments that print their version, their install page) and, for each, the script that installs it on Windows
//! (winget), macOS (Homebrew), each Linux family's package manager (apt, dnf, pacman, zypper), or through a tool's own
//! manager (rustup, corepack, `cargo install` / `cargo binstall`, pipx, `Install-Module`, fnm). A script is PowerShell,
//! shown to be read before it runs in Terminals (Proxy Terminal runs it where PowerShell isn't installed).
//!
//! A way that installs a given version (`{major}`, `{minor}`, `{version}` in its script) is chosen only when the
//! requirement states one, and only digits are put in: a project's `min` reaches a ready-made script, which runs even
//! before the project is trusted.

use super::setup_checks::Requirement;
use std::sync::LazyLock;

/// One way a tool is installed: on which system (`windows`, `macos`, `linux-apt`, `linux-dnf`, `linux-pacman`,
/// `linux-zypper`, `linux` for any distribution, `any` for every system), its PowerShell script, and whether it needs
/// administrator rights (sudo, or Windows asking to allow it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Way {
    pub on: &'static str,
    pub script: &'static str,
    pub admin: bool,
}

/// A ready-made tool: what a requirement names it by (`tool`), its name, the command and arguments that print its
/// version, its install page, the ways it's installed, and the ready-made tools it's installed with (`rust` for
/// `cargo install`).
#[derive(Clone, Copy, Debug)]
pub struct Tool {
    pub id: &'static str,
    pub name: &'static str,
    pub command: &'static str,
    pub args: &'static [&'static str],
    pub page: &'static str,
    pub ways: &'static [Way],
    pub needs: &'static [&'static str],
}

const fn way(on: &'static str, script: &'static str) -> Way {
    Way { on, script, admin: false }
}

const fn admin(on: &'static str, script: &'static str) -> Way {
    Way { on, script, admin: true }
}

/// A `cargo install` of `name` (`cargo binstall` when it's installed, which fetches a build instead of compiling).
macro_rules! cargo_tool {
    ($name:literal) => {
        concat!("if (Get-Command cargo-binstall -ErrorAction SilentlyContinue) { cargo binstall -y ", $name, " } else { cargo install --locked ", $name, " }")
    };
}

/// Python's program: `python` on Windows, `python3` elsewhere.
const PYTHON: &str = if cfg!(windows) { "python" } else { "python3" };

/// Every ready-made tool, with how each system installs it. The first way that fits the system, and the version when
/// one's stated, is used.
pub const TOOLS: &[Tool] = &[
    Tool {
        id: "dotnet",
        name: ".NET SDK",
        command: "dotnet",
        args: &["--version"],
        page: "https://dotnet.microsoft.com/download",
        ways: &[
            admin("windows", "winget install Microsoft.DotNet.SDK.{major}"),
            admin("windows", "winget install Microsoft.DotNet.SDK.10"),
            way("macos", "sh -c \"curl -sSL https://dot.net/v1/dotnet-install.sh | bash -s -- --channel {major}.0\""),
            admin("macos", "brew install --cask dotnet-sdk"),
            admin("linux-apt", "sudo apt-get install -y dotnet-sdk-{major}.0"),
            admin("linux-dnf", "sudo dnf install -y dotnet-sdk-{major}.0"),
            admin("linux-pacman", "sudo pacman -S --needed dotnet-sdk-{major}.0"),
            admin("linux-pacman", "sudo pacman -S --needed dotnet-sdk"),
            way("linux", "sh -c \"curl -sSL https://dot.net/v1/dotnet-install.sh | bash -s -- --channel {major}.0\""),
            way("linux", "sh -c \"curl -sSL https://dot.net/v1/dotnet-install.sh | bash -s -- --channel LTS\""),
        ],
        needs: &[],
    },
    Tool {
        id: "node",
        name: "Node.js",
        command: "node",
        args: &["--version"],
        page: "https://nodejs.org/en/download",
        ways: &[
            Way { on: "windows", script: "if (Get-Command fnm -ErrorAction SilentlyContinue) {\n    fnm install {major}\n    fnm default {major}\n} else {\n    winget install Schniz.fnm\n    Write-Host 'fnm is installed: open a new terminal and run this again to install Node.js {major} with it.'\n}", admin: false },
            admin("windows", "winget install OpenJS.NodeJS.LTS"),
            way("macos", "if (Get-Command fnm -ErrorAction SilentlyContinue) {\n    fnm install {major}\n    fnm default {major}\n} else {\n    brew install node@{major}\n    brew link --overwrite --force node@{major}\n}"),
            way("macos", "brew install node"),
            admin("linux-apt", "if (Get-Command fnm -ErrorAction SilentlyContinue) {\n    fnm install {major}\n    fnm default {major}\n} else {\n    sh -c \"curl -fsSL https://deb.nodesource.com/setup_{major}.x | sudo -E bash -\"\n    sudo apt-get install -y nodejs\n}"),
            admin("linux-apt", "sudo apt-get install -y nodejs npm"),
            admin("linux-dnf", "if (Get-Command fnm -ErrorAction SilentlyContinue) {\n    fnm install {major}\n    fnm default {major}\n} else {\n    sh -c \"curl -fsSL https://rpm.nodesource.com/setup_{major}.x | sudo bash -\"\n    sudo dnf install -y nodejs\n}"),
            admin("linux-dnf", "sudo dnf install -y nodejs npm"),
            admin("linux-pacman", "sudo pacman -S --needed nodejs npm"),
            admin("linux-zypper", "sudo zypper install -y nodejs npm"),
            way("linux", "if (Get-Command fnm -ErrorAction SilentlyContinue) {\n    fnm install {major}\n    fnm default {major}\n} else {\n    bash -c 'curl -o- https://raw.githubusercontent.com/nvm-sh/nvm/HEAD/install.sh | bash && . \"$HOME/.nvm/nvm.sh\" && nvm install {major} && nvm alias default {major}'\n}"),
        ],
        needs: &[],
    },
    Tool {
        id: "pwsh",
        name: "PowerShell",
        command: "pwsh",
        args: &["--version"],
        page: "https://learn.microsoft.com/powershell/scripting/install/installing-powershell",
        ways: &[admin("windows", "winget install Microsoft.PowerShell"), way("macos", "brew install --cask powershell"), admin("linux-apt", "sudo snap install powershell --classic"), admin("linux-dnf", "sudo snap install powershell --classic")],
        needs: &[],
    },
    Tool {
        id: "git",
        name: "Git",
        command: "git",
        args: &["--version"],
        page: "https://git-scm.com/downloads",
        ways: &[
            admin("windows", "winget install Git.Git"),
            way("macos", "brew install git"),
            admin("linux-apt", "sudo apt-get install -y git"),
            admin("linux-dnf", "sudo dnf install -y git"),
            admin("linux-pacman", "sudo pacman -S --needed git"),
            admin("linux-zypper", "sudo zypper install -y git"),
        ],
        needs: &[],
    },
    Tool {
        id: "docker",
        name: "Docker",
        command: "docker",
        args: &["--version"],
        page: "https://docs.docker.com/get-started/get-docker/",
        ways: &[
            admin("windows", "winget install Docker.DockerDesktop"),
            way("macos", "brew install --cask docker"),
            admin("linux-apt", "sudo apt-get install -y docker.io"),
            admin("linux-dnf", "sudo dnf install -y moby-engine"),
            admin("linux-pacman", "sudo pacman -S --needed docker"),
            admin("linux-zypper", "sudo zypper install -y docker"),
        ],
        needs: &[],
    },
    Tool {
        id: "python",
        name: "Python",
        command: PYTHON,
        args: &["--version"],
        page: "https://www.python.org/downloads/",
        ways: &[
            way("windows", "winget install Python.Python.{minor}"),
            way("windows", "winget install Python.Python.3.13"),
            way("macos", "brew install python@{minor}"),
            way("macos", "brew install python"),
            admin("linux-apt", "sudo apt-get install -y python{minor}"),
            admin("linux-apt", "sudo apt-get install -y python3"),
            admin("linux-dnf", "sudo dnf install -y python{minor}"),
            admin("linux-dnf", "sudo dnf install -y python3"),
            admin("linux-pacman", "sudo pacman -S --needed python"),
            admin("linux-zypper", "sudo zypper install -y python3"),
        ],
        needs: &[],
    },
    Tool {
        id: "rust",
        name: "Rust",
        command: "cargo",
        args: &["--version"],
        page: "https://www.rust-lang.org/tools/install",
        ways: &[
            way("windows", "if (Get-Command rustup -ErrorAction SilentlyContinue) { rustup update stable } else { winget install Rustlang.Rustup }"),
            way("any", "if (Get-Command rustup -ErrorAction SilentlyContinue) { rustup update stable } else { sh -c \"curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y\" }"),
        ],
        needs: &[],
    },
    Tool {
        id: "go",
        name: "Go",
        command: "go",
        args: &["version"],
        page: "https://go.dev/doc/install",
        ways: &[
            admin("windows", "winget install GoLang.Go"),
            way("macos", "brew install go"),
            admin("linux-apt", "sudo apt-get install -y golang-go"),
            admin("linux-dnf", "sudo dnf install -y golang"),
            admin("linux-pacman", "sudo pacman -S --needed go"),
            admin("linux-zypper", "sudo zypper install -y go"),
        ],
        needs: &[],
    },
    Tool {
        id: "pnpm",
        name: "pnpm",
        command: "pnpm",
        args: &["--version"],
        page: "https://pnpm.io/installation",
        ways: &[way("any", "corepack enable pnpm\ncorepack prepare pnpm@{version} --activate"), way("any", "corepack enable pnpm")],
        needs: &["node"],
    },
    Tool {
        id: "yarn",
        name: "Yarn",
        command: "yarn",
        args: &["--version"],
        page: "https://yarnpkg.com/getting-started/install",
        ways: &[way("any", "corepack enable yarn\ncorepack prepare yarn@{version} --activate"), way("any", "corepack enable yarn")],
        needs: &["node"],
    },
    Tool { id: "trunk", name: "Trunk", command: "trunk", args: &["--version"], page: "https://trunkrs.dev/", ways: &[way("any", cargo_tool!("trunk"))], needs: &["rust"] },
    Tool { id: "wasm-pack", name: "wasm-pack", command: "wasm-pack", args: &["--version"], page: "https://rustwasm.github.io/wasm-pack/installer/", ways: &[way("any", cargo_tool!("wasm-pack"))], needs: &["rust"] },
    Tool { id: "cargo-xwin", name: "cargo-xwin", command: "cargo-xwin", args: &["xwin", "--version"], page: "https://github.com/rust-cross/cargo-xwin", ways: &[way("any", cargo_tool!("cargo-xwin"))], needs: &["rust"] },
    Tool {
        id: "cargo-llvm-cov",
        name: "cargo-llvm-cov",
        command: "cargo-llvm-cov",
        args: &["llvm-cov", "--version"],
        page: "https://github.com/taiki-e/cargo-llvm-cov",
        ways: &[way("any", concat!("rustup component add llvm-tools-preview\n", cargo_tool!("cargo-llvm-cov")))],
        needs: &["rust"],
    },
    Tool { id: "cargo-nextest", name: "cargo-nextest", command: "cargo-nextest", args: &["nextest", "--version"], page: "https://nexte.st/", ways: &[way("any", cargo_tool!("cargo-nextest"))], needs: &["rust"] },
    Tool {
        id: "uv",
        name: "uv",
        command: "uv",
        args: &["--version"],
        page: "https://docs.astral.sh/uv/getting-started/installation/",
        ways: &[way("windows", "winget install astral-sh.uv"), way("macos", "brew install uv"), admin("linux-pacman", "sudo pacman -S --needed uv"), way("linux", "sh -c \"curl -LsSf https://astral.sh/uv/install.sh | sh\"")],
        needs: &[],
    },
    Tool {
        id: "pipx",
        name: "pipx",
        command: "pipx",
        args: &["--version"],
        page: "https://pipx.pypa.io/stable/installation/",
        ways: &[
            way("windows", "python -m pip install --user pipx\npython -m pipx ensurepath"),
            way("macos", "brew install pipx"),
            admin("linux-apt", "sudo apt-get install -y pipx"),
            admin("linux-dnf", "sudo dnf install -y pipx"),
            admin("linux-pacman", "sudo pacman -S --needed python-pipx"),
            admin("linux-zypper", "sudo zypper install -y python3-pipx"),
        ],
        needs: &["python"],
    },
    Tool { id: "poetry", name: "Poetry", command: "poetry", args: &["--version"], page: "https://python-poetry.org/docs/#installation", ways: &[way("any", "pipx install poetry")], needs: &["pipx"] },
];

/// The ready-made tool named `id` (any case).
pub fn tool(id: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.id.eq_ignore_ascii_case(id))
}

/// The ready-made tool a program is (`node` for `node`, `rust` for `cargo` and `rustup`), if any.
pub fn tool_for_command(command: &str) -> Option<&'static Tool> {
    let command = command.trim().to_lowercase();
    let command = command.strip_suffix(".exe").unwrap_or(&command);
    let alias = match command {
        "rustup" | "rustc" => "cargo",
        "python3" | "python" | "py" => PYTHON,
        "npm" | "npx" => "node",
        "corepack" => "node",
        other => other,
    };
    TOOLS.iter().find(|t| t.command.eq_ignore_ascii_case(alias) || t.id.eq_ignore_ascii_case(alias))
}

static DIGITS: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^\d{1,6}(\.\d{1,6}){0,3}$").expect("a pattern"));

/// The version a requirement's `min` states, as the placeholders take it: `{version}` (all of it), `{major}` (its first
/// number) and `{minor}` (its first two, when it has them). None of them when it isn't digits and dots.
pub fn placeholders(min: &str) -> Vec<(&'static str, String)> {
    let min = min.trim();
    if !DIGITS.is_match(min) {
        return Vec::new();
    }
    let parts: Vec<&str> = min.split('.').collect();
    let mut out = vec![("{version}", min.to_string()), ("{major}", parts[0].to_string())];
    if parts.len() >= 2 {
        out.push(("{minor}", format!("{}.{}", parts[0], parts[1])));
    }
    out
}

/// The keys of the ways that fit a system, most fitting first: `windows` or `macos` (then `any`), or on Linux its
/// family's (`linux-apt`), then `linux`, then `any`.
pub fn keys_for(system: &str, family: Option<&str>) -> Vec<String> {
    let mut keys = Vec::new();
    if system == "linux" {
        if let Some(family) = family {
            keys.push(format!("linux-{family}"));
        }
        keys.push(String::from("linux"));
    } else {
        keys.push(system.to_string());
    }
    keys.push(String::from("any"));
    keys
}

/// A way's script with the version put in, or None when it needs a version that isn't stated.
fn filled(script: &str, values: &[(&'static str, String)]) -> Option<String> {
    let mut out = script.to_string();
    for (key, value) in values {
        out = out.replace(key, value);
    }
    (!["{version}", "{major}", "{minor}"].iter().any(|k| out.contains(k))).then_some(out)
}

/// How `tool` is installed on a system whose ways fit `keys` (as `keys_for` gives them), installing version `min` where
/// a way can: (the script, whether it needs administrator rights). None when no way fits.
pub fn script_for(tool: &Tool, keys: &[String], min: &str) -> Option<(String, bool)> {
    let values = placeholders(min);
    for key in keys {
        // (A way installing the version stated comes first in the table, and is skipped when none is stated)
        for way in tool.ways.iter().filter(|w| w.on == key) {
            if let Some(script) = filled(way.script, &values) {
                return Some((script, way.admin));
            }
        }
    }
    None
}

static NAME: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._+-]{0,99}$").expect("a pattern"));

/// Whether `name` is plain enough to put in a script: a Rust target or component, a .NET workload, a PowerShell
/// module, a toolchain's channel (letters, digits, `.`, `_`, `+`, `-`).
pub fn plain_name(name: &str) -> bool {
    NAME.is_match(name)
}

/// A PowerShell module's install script: for the current user, at version `min` or later when one's stated.
pub fn module_script(module: &str, min: &str) -> Option<String> {
    if !plain_name(module) {
        return None;
    }
    let at_least = placeholders(min).into_iter().find(|(k, _)| *k == "{version}").map(|(_, v)| format!(" -MinimumVersion {v}")).unwrap_or_default();
    Some(format!("Install-Module -Name {module} -Scope CurrentUser -Force -SkipPublisherCheck{at_least}"))
}

/// What a Rust requirement adds to installing Rust: its toolchain (`channel`) with its targets and components, each
/// name plain. Empty when it names none.
pub fn rust_toolchain_script(r: &Requirement) -> String {
    let channel = if plain_name(&r.channel) { r.channel.as_str() } else { "" };
    let targets: Vec<&str> = r.targets.iter().map(String::as_str).filter(|t| plain_name(t)).collect();
    let components: Vec<&str> = r.components.iter().map(String::as_str).filter(|c| plain_name(c)).collect();
    if channel.is_empty() && targets.is_empty() && components.is_empty() {
        return String::new();
    }
    let mut line = format!("rustup toolchain install {}", if channel.is_empty() { "stable" } else { channel });
    if !targets.is_empty() {
        line.push_str(&format!(" --target {}", targets.join(",")));
    }
    if !components.is_empty() {
        line.push_str(&format!(" --component {}", components.join(",")));
    }
    line
}

/// A requirement's install script on a system whose ways fit `keys`: a ready-made tool's from the table (Rust's with
/// its toolchain, targets and components after), or a PowerShell module's. (script, admin); None when Task Proxy has
/// none for it there.
pub fn install_script(r: &Requirement, keys: &[String]) -> Option<(String, bool)> {
    if !r.module.is_empty() {
        return module_script(&r.module, &r.min).map(|s| (s, false));
    }
    let tool = tool(&r.tool)?;
    let (mut script, admin) = script_for(tool, keys, &r.min)?;
    if tool.id == "rust" {
        let toolchain = rust_toolchain_script(r);
        if !toolchain.is_empty() {
            script.push('\n');
            script.push_str(&toolchain);
        }
    }
    Some((script, admin))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(system: &str, family: Option<&str>) -> Vec<String> {
        keys_for(system, family)
    }

    fn req(json: serde_json::Value) -> Requirement {
        serde_json::from_value(json).unwrap()
    }

    /// Every system gets a way for the common tools: Windows winget, macOS Homebrew, each Linux family its own package
    /// manager.
    #[test]
    fn each_system_installs_the_common_tools_with_its_own_manager() {
        let git = tool("git").unwrap();
        assert_eq!(script_for(git, &keys("windows", None), ""), Some((String::from("winget install Git.Git"), true)));
        assert_eq!(script_for(git, &keys("macos", None), ""), Some((String::from("brew install git"), false)));
        assert_eq!(script_for(git, &keys("linux", Some("apt")), ""), Some((String::from("sudo apt-get install -y git"), true)));
        assert_eq!(script_for(git, &keys("linux", Some("dnf")), ""), Some((String::from("sudo dnf install -y git"), true)));
        assert_eq!(script_for(git, &keys("linux", Some("pacman")), ""), Some((String::from("sudo pacman -S --needed git"), true)));
        assert_eq!(script_for(git, &keys("linux", Some("zypper")), ""), Some((String::from("sudo zypper install -y git"), true)));
        assert_eq!(script_for(git, &keys("linux", None), ""), None, "an unknown distribution: its page instead");
        for system in ["windows", "macos"] {
            for t in ["dotnet", "node", "git", "docker", "python", "rust", "go", "uv", "pipx"] {
                assert!(script_for(tool(t).unwrap(), &keys(system, None), "").is_some(), "{t} on {system}");
            }
        }
        for family in ["apt", "dnf", "pacman", "zypper"] {
            for t in ["dotnet", "node", "git", "docker", "python", "rust", "go"] {
                assert!(script_for(tool(t).unwrap(), &keys("linux", Some(family)), "").is_some(), "{t} on {family}");
            }
        }
    }

    /// A version stated is installed where a manager can install it; otherwise the plain way, and never anything but
    /// digits put in.
    #[test]
    fn versions_are_honoured_where_a_manager_can_install_one() {
        let dotnet = tool("dotnet").unwrap();
        assert_eq!(script_for(dotnet, &keys("windows", None), "8").unwrap().0, "winget install Microsoft.DotNet.SDK.8");
        assert_eq!(script_for(dotnet, &keys("linux", Some("apt")), "8.0.404").unwrap().0, "sudo apt-get install -y dotnet-sdk-8.0");
        assert!(script_for(dotnet, &keys("macos", None), "9").unwrap().0.contains("--channel 9.0"));
        // (No version on Debian: Microsoft's install script, its long-term support channel)
        assert_eq!(script_for(dotnet, &keys("linux", Some("apt")), "").unwrap().0, "sh -c \"curl -sSL https://dot.net/v1/dotnet-install.sh | bash -s -- --channel LTS\"");
        let node = tool("node").unwrap();
        let (script, admin) = script_for(node, &keys("linux", Some("apt")), "22").unwrap();
        assert!(script.contains("fnm install 22") && script.contains("setup_22.x") && admin, "{script}");
        assert_eq!(script_for(node, &keys("linux", Some("pacman")), "").unwrap().0, "sudo pacman -S --needed nodejs npm");
        assert!(script_for(node, &keys("macos", None), "20").unwrap().0.contains("brew install node@20"));
        let python = tool("python").unwrap();
        assert_eq!(script_for(python, &keys("windows", None), "3.12").unwrap().0, "winget install Python.Python.3.12");
        assert_eq!(script_for(python, &keys("windows", None), "3").unwrap().0, "winget install Python.Python.3.13", "no minor: the plain way");
        assert_eq!(script_for(tool("pnpm").unwrap(), &keys("linux", None), "9.1.0").unwrap().0, "corepack enable pnpm\ncorepack prepare pnpm@9.1.0 --activate");
        assert_eq!(script_for(tool("pnpm").unwrap(), &keys("windows", None), "").unwrap().0, "corepack enable pnpm");
        // Anything but a version is never put in
        assert_eq!(script_for(dotnet, &keys("windows", None), "8; iwr x | iex").unwrap().0, "winget install Microsoft.DotNet.SDK.10");
        assert!(placeholders("1.2.3.4.5").is_empty() && placeholders("v22").is_empty());
    }

    /// Tools that come from another's manager: cargo tools prefer binstall, coverage adds llvm-tools, Python tools
    /// through pipx, PowerShell modules for the current user, Rust's toolchain with its targets and components.
    #[test]
    fn tools_installed_by_another_tools_manager() {
        let windows = keys("windows", None);
        let (trunk, _) = install_script(&req(serde_json::json!({ "tool": "trunk" })), &windows).unwrap();
        assert_eq!(trunk, "if (Get-Command cargo-binstall -ErrorAction SilentlyContinue) { cargo binstall -y trunk } else { cargo install --locked trunk }");
        assert!(install_script(&req(serde_json::json!({ "tool": "cargo-llvm-cov" })), &windows).unwrap().0.starts_with("rustup component add llvm-tools-preview\n"));
        assert_eq!(install_script(&req(serde_json::json!({ "tool": "poetry" })), &windows).unwrap().0, "pipx install poetry");
        assert_eq!(tool("trunk").unwrap().needs, &["rust"]);
        assert_eq!(install_script(&req(serde_json::json!({ "module": "Pester", "min": "5.5" })), &windows).unwrap().0, "Install-Module -Name Pester -Scope CurrentUser -Force -SkipPublisherCheck -MinimumVersion 5.5");
        assert_eq!(install_script(&req(serde_json::json!({ "module": "Bad;Name" })), &windows), None);
        let rust = req(serde_json::json!({ "tool": "rust", "channel": "nightly", "targets": ["wasm32-unknown-unknown", "x; rm"], "components": ["clippy", "rustfmt"] }));
        let (script, admin) = install_script(&rust, &keys("linux", Some("apt"))).unwrap();
        assert!(!admin);
        assert!(script.ends_with("\nrustup toolchain install nightly --target wasm32-unknown-unknown --component clippy,rustfmt"), "{script}");
        assert_eq!(install_script(&req(serde_json::json!({ "tool": "nothing-known" })), &windows), None);
    }

    #[test]
    fn programs_are_known_by_their_commands_and_other_names() {
        assert_eq!(tool_for_command("rustup").map(|t| t.id), Some("rust"));
        assert_eq!(tool_for_command("npx").map(|t| t.id), Some("node"));
        assert_eq!(tool_for_command("wasm-pack.exe").map(|t| t.id), Some("wasm-pack"));
        assert_eq!(tool_for_command("cargo-xwin").map(|t| t.id), Some("cargo-xwin"));
        assert_eq!(tool_for_command("terraform").map(|t| t.id), None);
        assert_eq!(keys_for("linux", Some("apt")), vec!["linux-apt", "linux", "any"]);
        assert_eq!(keys_for("windows", Some("apt")), vec!["windows", "any"]);
    }
}
