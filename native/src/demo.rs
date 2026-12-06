//! The made-up project TaskProxy.com's loops and videos show, made for real: a git repository on branch `feature/cart-discounts` with the same pages, scripts and uncommitted
//! changes, its navigation and variables, and the environments dev, staging and prod.

// (Without the recorder, only its test uses it)
#![cfg_attr(not(feature = "record"), allow(dead_code))]

use std::path::Path;
use std::process::Command;

pub const NAME: &str = "Acme Storefront";

pub const ONBOARDING: &str = "3f1c2a9e-6b1d-4c55-9d3a-1a7e0c2b5f01";
pub const RELEASE: &str = "7a4e8b10-2c3d-4f6a-8e9b-0c1d2e3f4a02";
pub const HEALTH: &str = "b5d6e7f8-9a0b-4c1d-8e2f-3a4b5c6d7e03";
pub const DEPLOY: &str = "c8d9e0f1-a2b3-4c5d-9e6f-7a8b9c0d1e04";

const ONBOARDING_PAGE: &str = r#"---
title: "Team Onboarding"
subtitle: "Get set up on Acme Storefront"
---

### Welcome to the team

This page lives in the repository at `.taskproxy/pages`, so everyone who opens the project in Task Proxy sees the same steps. Edit it like any other doc, and commit the change for the rest of the team.

1. Ask your lead for access to the **Acme** GitHub organization.
2. Set your `github_pat` variable on the **Variables** tab of **Tools** so Task Proxy can push and pull.
3. Run the steps below, top to bottom.

<!-- segment -->

### Install the tools

Installs the packages the storefront needs. Run it again whenever `package.json` changes.

```pwsh
npm install
```

<!-- segment -->

### Point the app at your environment

The API address comes from the **apiBaseUrl** variable, so switching environments on the **Variables** tab changes what this script writes.

```pwsh
$apiBaseUrl = 'https://dev.api.acme.test'
Set-Content .env.local "API_BASE_URL=$apiBaseUrl"
Write-Host "Using $apiBaseUrl" -ForegroundColor Green
```

<!-- segment -->

### Start the storefront

```pwsh
npm run dev
```
"#;

const RELEASE_PAGE: &str = r#"---
title: "Release Checklist"
subtitle: "Ship a new version of the storefront"
---

### Before you release

- All tests pass on `main`.
- The changelog lists every **Feature** and **Bug** since the last release.
- Product has signed off on the release notes.

<!-- segment -->

### Run the tests

```pwsh
npm test
```

<!-- segment -->

### Bump the version

```pwsh
$releaseType = 'patch'
npm version $releaseType --no-git-tag-version
```
"#;

const HEALTH_PAGE: &str = r#"---
title: "Health Check"
subtitle: "Is the storefront up?"
---

### Check every service

```pwsh
$apiBaseUrl = 'https://dev.api.acme.test'
Invoke-RestMethod "$apiBaseUrl/health"
```
"#;

const DEPLOY_PAGE: &str = r#"---
title: "Deploy"
subtitle: "Publish to an environment"
---

### Deploy the current branch

```pwsh
$environment = 'dev'
$deployToken = ''
./scripts/deploy.ps1 -Environment $environment -Token $deployToken
```
"#;

const TEST_SCRIPT: &str = r#"<#
.SYNOPSIS
Runs the storefront test suites.
#>
[CmdletBinding()]
param(
    [ValidateSet('unit', 'e2e', 'all')]
    [string]$Suite = 'unit',
    [string]$Filter = '',
    [switch]$Watch
)

$args = @('run', "test:$Suite")
if ($Filter) { $args += @('--', '-g', $Filter) }
if ($Watch) { $args += '--watch' }

Write-Host "Running $Suite tests" -ForegroundColor Cyan
npm @args
"#;

const DEPLOY_SCRIPT: &str = r#"[CmdletBinding()]
param(
    [ValidateSet('dev', 'staging', 'prod')]
    [string]$Environment = 'dev',
    [string]$Token,
    [switch]$SkipBuild
)

$answer = Read-Host "Deploy the current branch to $Environment? [y/N]"
if ($answer -ne 'y') { Write-Host 'Cancelled'; exit 1 }

if (-not $SkipBuild) { npm run build }
Write-Host "Deploying to $Environment" -ForegroundColor Cyan
./tools/publish.ps1 -Target $Environment -Token $Token
"#;

const CLEAN_SCRIPT: &str = "# Removes build output and caches.\nRemove-Item -Recurse -Force dist, .cache -ErrorAction SilentlyContinue\nWrite-Host 'Clean' -ForegroundColor Green\n";

const README_BEFORE: &str = "# Acme Storefront\n\nThe web storefront for Acme, built with Vite.\n\n## Getting started\n\n1. Install Node 22.\n2. Run `npm install`.\n3. Run `npm run dev`.\n\n## Scripts\n\n| Script | What it does |\n|---|---|\n| `npm run dev` | Starts the dev server |\n| `npm test` | Runs the unit tests |\n";

const README_AFTER: &str = "# Acme Storefront\n\nThe web storefront for Acme, built with Vite.\n\n## Getting started\n\nOpen this repository in [Task Proxy](https://www.taskproxy.com) and follow the **Team Onboarding** page.\nIt installs the tools and points the app at your environment for you.\n\n## Scripts\n\n| Script | What it does |\n|---|---|\n| `npm run dev` | Starts the dev server |\n| `npm test` | Runs the unit tests |\n| `npm run test:e2e` | Runs the browser tests |\n";

const CART_BEFORE: &str = "export function cartTotal(items) {\n    let total = 0;\n    for (const item of items) {\n        total += item.price;\n    }\n    return total;\n}\n";

const CART_AFTER: &str = "export function cartTotal(items, discount = 0) {\n    let total = 0;\n    for (const item of items) {\n        total += item.price * item.quantity;\n    }\n    return Math.max(0, total - discount);\n}\n";

const CHECKOUT_TEST: &str = "import { test, expect } from 'vitest';\nimport { cartTotal } from '../src/cart.js';\n\ntest('quantities count toward the total', () => {\n    expect(cartTotal([{ price: 5, quantity: 2 }])).toBe(10);\n});\n\ntest('a discount never makes the total negative', () => {\n    expect(cartTotal([{ price: 5, quantity: 1 }], 20)).toBe(0);\n});\n";

const NAV_BEFORE: &str = "{\n  \"links\": [\"Home\", \"Shop\", \"Cart\"]\n}\n";
const NAV_AFTER: &str = "{\n  \"links\": [\"Home\", \"Shop\", \"Deals\", \"Cart\"]\n}\n";

/// What the test script prints, with the colours a terminal shows, and the pause before each part (milliseconds).
/// The dev server's start, as a favorite's run shows it: `npm run dev` with Vite
/// ready, left running.
pub const DEV_RUN: &[(u64, &str)] = &[
    (300, "\r\n> acme-storefront@1.4.2 dev\r\n> vite\r\n\r\n"),
    (500, "  \x1b[32m\x1b[1mVITE\x1b[22m v6.0.7\x1b[39m  \x1b[2mready in \x1b[0m\x1b[1m412\x1b[22m\x1b[2m\x1b[0m ms\x1b[22m\r\n\r\n"),
    (120, "  \x1b[32m➜\x1b[39m  \x1b[1mLocal\x1b[22m:   \x1b[36mhttp://localhost:\x1b[1m5173\x1b[22m/\x1b[39m\r\n"),
    (120, "  \x1b[32m➜\x1b[39m  \x1b[2mNetwork: use \x1b[22m\x1b[1m--host\x1b[22m\x1b[2m to expose\x1b[22m\r\n"),
];

/// Favorites as the `favorites` loop starts with them: Run tests and Clean, from the project's script
/// files, shown in it.
pub fn favorites(root: &str) -> serde_json::Value {
    let favorite = |id: &str, name: &str, icon: &str, path: &str| {
        serde_json::json!({
            "id": id, "name": name, "icon": { "name": icon }, "project": root, "source": { "kind": "file", "path": path },
            "params": [], "scopes": { "page": true, "project": true, "global": true }, "projects": [root], "preview": "",
        })
    };
    serde_json::json!([
        favorite("tests", "Run tests", "test|theme:info|fill|backing", ".taskproxy/scripts/test.ps1"),
        favorite("clean", "Clean", "eraser|theme:warning|fill|backing", ".taskproxy/scripts/clean.ps1"),
    ])
}

pub const TEST_RUN: &[(u64, &str)] = &[
    (0, "\x1b[36mRunning e2e tests\x1b[0m\r\n"),
    (300, "\r\n> acme-storefront@1.4.2 test:e2e\r\n> playwright test -g checkout\r\n\r\n"),
    (0, "Running 6 tests using 3 workers\r\n\r\n"),
    (300, "  \x1b[32m✓\x1b[0m  1 checkout.spec.ts:8:1 › the cart shows each item \x1b[2m(812ms)\x1b[0m\r\n"),
    (250, "  \x1b[32m✓\x1b[0m  2 checkout.spec.ts:16:1 › quantities count toward the total \x1b[2m(640ms)\x1b[0m\r\n"),
    (250, "  \x1b[32m✓\x1b[0m  3 checkout.spec.ts:25:1 › a discount lowers the total \x1b[2m(701ms)\x1b[0m\r\n"),
    (250, "  \x1b[32m✓\x1b[0m  4 checkout.spec.ts:33:1 › a discount never makes the total negative \x1b[2m(588ms)\x1b[0m\r\n"),
    (250, "  \x1b[32m✓\x1b[0m  5 checkout.spec.ts:41:1 › an empty cart cannot check out \x1b[2m(430ms)\x1b[0m\r\n"),
    (250, "  \x1b[32m✓\x1b[0m  6 checkout.spec.ts:50:1 › payment errors are shown \x1b[2m(955ms)\x1b[0m\r\n"),
    (200, "\r\n  \x1b[32m6 passed\x1b[0m \x1b[2m(4.1s)\x1b[0m\r\n"),
];

/// The Task Manager's processes, as `list_processes` gives them: a dev server in an editor's terminal, a Storybook
/// server left running after its terminal closed, and the usual desktop processes around them (made up: a recording
/// never shows the computer's). `now` is seconds since 1970.
pub fn processes(now: u64, root: &str) -> serde_json::Value {
    const MB: u64 = 1024 * 1024;
    let home = "/home/sam";
    let design = format!("{home}/code/design-system");
    let proc = |pid: u32, parent: Option<u32>, name: &str, extra: serde_json::Value| {
        let mut p = serde_json::json!({
            "pid": pid, "parent": parent, "name": name, "command": name, "exe": format!("/usr/bin/{name}"), "folder": home,
            "started": now - 5400, "cpu": 0.1, "memory": 40 * MB, "status": "Sleeping", "ports": [], "terminal": false,
            "orphan": false, "taskProxy": false, "project": null,
        });
        if let (Some(p), Some(extra)) = (p.as_object_mut(), extra.as_object()) {
            p.extend(extra.clone());
        }
        p
    };
    serde_json::json!({
        "cpuCount": 8, "cpu": 21.0, "memoryTotal": 32768 * MB, "memoryUsed": 11264 * MB, "portsRead": true,
        "processes": [
            proc(1000, None, "systemd", serde_json::json!({ "command": "/usr/lib/systemd/systemd --user", "exe": "/usr/lib/systemd/systemd", "started": now - 30000 })),
            proc(1100, Some(1000), "pipewire", serde_json::json!({ "started": now - 29900, "memory": 18 * MB })),
            proc(1150, Some(1000), "firefox", serde_json::json!({ "cpu": 3.2, "memory": 1450 * MB, "started": now - 20000 })),
            proc(1200, Some(1000), "code", serde_json::json!({ "command": "code", "cpu": 1.8, "memory": 620 * MB, "folder": root, "project": NAME, "started": now - 9000 })),
            proc(1210, Some(1200), "bash", serde_json::json!({ "folder": root, "project": NAME, "started": now - 8900 })),
            proc(1220, Some(1210), "node", serde_json::json!({ "command": "node node_modules/.bin/vite --port 5173", "folder": root, "project": NAME, "terminal": true, "ports": [5173], "cpu": 0.6, "memory": 210 * MB, "started": now - 8800 })),
            proc(1230, Some(1220), "esbuild", serde_json::json!({ "command": "esbuild --service --ping", "folder": root, "project": NAME, "terminal": true, "memory": 24 * MB, "started": now - 8790 })),
            proc(1300, Some(1000), "node", serde_json::json!({ "command": "node node_modules/.bin/storybook dev -p 6006", "folder": design, "project": "Design System", "terminal": true, "orphan": true, "ports": [6006], "cpu": 4.1, "memory": 540 * MB, "started": now - 26000 })),
            proc(1310, Some(1300), "esbuild", serde_json::json!({ "command": "esbuild --service --ping", "folder": design, "project": "Design System", "terminal": true, "memory": 22 * MB, "started": now - 25990 })),
            proc(1400, Some(1000), "Task Proxy", serde_json::json!({ "exe": "/opt/task-proxy/task-proxy", "taskProxy": true, "cpu": 0.8, "memory": 310 * MB, "started": now - 7000 })),
            proc(1410, Some(1400), "pwsh", serde_json::json!({ "command": "pwsh -NoLogo -File PowerShell/RunTests.ps1", "folder": root, "project": NAME, "taskProxy": true, "cpu": 9.5, "memory": 160 * MB, "started": now - 40 })),
        ],
    })
}

/// What AI "writes" in the loops, by the model asked (each integration has a model of its own in the demo): a commit
/// message, a code review, and a part of the release page.
pub const AI_REPLIES: &[(&str, &str)] = &[
    // Suggested titles, subtitles and places for imported markdown files
    ("opus", r#"[{"file":"docs/architecture.md","title":"Architecture","subtitle":"How the storefront fits together","navPath":["Guides"]},{"file":"docs/contributing.md","title":"Contributing","subtitle":"Branches, pull requests, and tests","navPath":["Guides"]},{"file":"docs/runbooks/deploy.md","title":"Deploy to Production","subtitle":"Ship a tagged release","navPath":["Runbooks"]},{"file":"docs/runbooks/rollback.md","title":"Roll Back a Release","subtitle":"Return to the last good tag","navPath":["Runbooks"]}]"#),
    ("qwen2.5-coder:7b", "Apply discounts to the cart total\n\nFeature: The cart total takes an optional discount, and never goes below zero\nFeature: The nav links to the new Deals page\nBug: Item quantities were left out of the cart total\nTests: checkout.test.js covers quantities and discounts"),
    ("sonnet", "## Summary\n\nThe cart now counts quantities and takes a discount, and the new tests cover both. Two things to look at before merging.\n\n## Findings\n\n1. **src/cart.js**: `item.quantity` is used without a default, so an item saved before this change (with no quantity) makes the total `NaN`. Use `item.quantity ?? 1`.\n2. **src/cart.js**: a negative `discount` raises the total. Clamp it with `Math.max(0, discount)`, or reject it.\n3. **tests/checkout.test.js**: add a case for an item with no quantity, which would have caught the first finding.\n\n## Looks good\n\n- `Math.max(0, total - discount)` keeps the total from going below zero.\n- The README now points new developers at the Team Onboarding page."),
    ("llama3.2:3b", "Check these before tagging a release:\n\n- All tests pass on `main`, and CI is green for the last push.\n- The changelog lists every **Feature** and **Bug** since the last release.\n- Product has signed off on the release notes.\n\nThen tag and publish it:\n\n1. Run **Bump the version** below, and commit the change as `Release 1.5.0`.\n2. Push the tag with `git push --tags`, which deploys it to **staging**.\n3. Check the storefront on staging, then run the **Deploy** page for `prod`."),
];

/// AI set up for the loops that show it: providers named as the web demo's (Ollama, Claude Code) whose command only
/// prints the answer kept in `answers` for the model asked, after a moment as a model takes (nothing reaches a real
/// provider); every integration on, each with its model.
pub fn ai_settings(answers: &str) -> (serde_json::Value, serde_json::Value) {
    let command = format!("Start-Sleep -Milliseconds 1800; Get-Content -Raw -LiteralPath (Join-Path '{answers}' ($env:TASKPROXY_AI_MODEL + '.md'))");
    let providers = serde_json::json!({ "providers": [
        { "id": "ollama", "name": "Ollama", "kind": "command", "command": command, "models": [{ "id": "qwen2.5-coder:7b", "name": "" }, { "id": "llama3.2:3b", "name": "" }] },
        { "id": "claude", "name": "Claude Code", "kind": "command", "command": command, "models": [{ "id": "sonnet", "name": "Claude Sonnet" }, { "id": "opus", "name": "Claude Opus" }] },
    ] });
    let app_data = serde_json::json!({
        "app-ai-integrations": { "git": true, "review": true, "pages": true, "scripts": true, "files": true, "markdown": true },
        "app-ai-models": {
            "default": { "provider": "ollama", "model": "qwen2.5-coder:7b" },
            "pages": { "provider": "ollama", "model": "llama3.2:3b" },
            "review": { "provider": "claude", "model": "sonnet" },
            "markdown": { "provider": "claude", "model": "opus" },
        },
    });
    (providers, app_data)
}

/// The navigation, as `.taskproxy/Navigation.json` holds it.
pub fn navigation() -> serde_json::Value {
    serde_json::json!([
        { "name": "Team Onboarding", "icon": "circle_user-plus|theme:primary|backing|inverted", "url": format!("/{ONBOARDING}"), "children": null },
        { "name": "Release Checklist", "icon": "circle_list-check|theme:success|backing|inverted", "url": format!("/{RELEASE}"), "children": null },
        { "name": "Operations", "icon": "badge_server|backing|inverted|theme:info|bordered", "url": null, "children": [
            { "name": "Health Check", "icon": "heart-pulse", "url": format!("/{HEALTH}"), "children": null },
            { "name": "Deploy", "icon": "rocket", "url": format!("/{DEPLOY}"), "children": null },
        ] },
    ])
}

/// The project's variable values and environments, as its data keeps them (`_environments`, as Variables does).
pub fn project_data() -> serde_json::Value {
    let env = |name: &str, api: &str, release: &str| serde_json::json!({ "name": name, "variables": { "apiBaseUrl": api, "environment": name, "releaseType": release } });
    serde_json::json!({
        "_environments": [
            env("dev", "https://dev.api.acme.test", "patch"),
            env("staging", "https://staging.api.acme.test", "patch"),
            env("prod", "https://api.acme.test", "minor"),
        ],
        "_activeEnvironment": "dev",
        "apiBaseUrl": "https://dev.api.acme.test",
        "environment": "dev",
        "releaseType": "patch",
    })
}

fn write(root: &Path, path: &str, text: &str) -> Result<(), String> {
    let file = root.join(path);
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(|err| format!("{}: {err}", dir.display()))?;
    }
    std::fs::write(&file, text).map_err(|err| format!("{}: {err}", file.display()))
}

fn git(root: &Path, args: &[&str]) -> Result<(), String> {
    let out = Command::new("git")
        .args(["-c", "user.name=Sam Rivera", "-c", "user.email=sam@acme.test", "-c", "commit.gpgsign=false", "-c", "init.defaultBranch=main"])
        .args(args)
        .current_dir(root)
        .output()
        .map_err(|err| format!("git couldn't run: {err}"))?;
    if out.status.success() { Ok(()) } else { Err(format!("git {}: {}", args.join(" "), String::from_utf8_lossy(&out.stderr))) }
}

/// Adds `origin` named by `shown` (as the Git Controller shows it, a GitHub address), which git and libgit2 read as
/// `remote` (a folder beside it, through `url.<remote>.insteadOf`), so a recording shows no temporary folder and
/// never reaches GitHub.
fn add_remote(dir: &Path, remote: &str, shown: &str) -> Result<(), String> {
    git(dir, &["remote", "add", "origin", shown])?;
    git(dir, &["config", &format!("url.{remote}.insteadOf"), shown])
}

/// Where the demo project's remote is: a bare repository beside it.
pub fn remote_of(root: &Path) -> String {
    root.with_file_name(".acme-storefront-remote.git").to_string_lossy().replace('\\', "/")
}

/// A square logo for a demo project, as an image in its repo would be.
fn logo(background: &str, art: &str) -> String {
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="14" fill="{background}"/>{art}</svg>"#)
}

/// The images in Acme Storefront that could be its icon.
pub const STOREFRONT_IMAGES: [(&str, &str); 4] = [
    ("assets/brand/storefront-logo.svg", r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="14" fill="#0f766e"/><path d="M12 16h6l6 24h22l5-17H21" fill="none" stroke="#fff" stroke-width="4" stroke-linecap="round" stroke-linejoin="round"/><circle cx="27" cy="48" r="3.5" fill="#fbbf24"/><circle cx="43" cy="48" r="3.5" fill="#fbbf24"/></svg>"##),
    ("assets/brand/storefront-mono.svg", r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="14" fill="#111827"/><path d="M12 16h6l6 24h22l5-17H21" fill="none" stroke="#e5e7eb" stroke-width="4" stroke-linecap="round" stroke-linejoin="round"/><circle cx="27" cy="48" r="3.5" fill="#e5e7eb"/><circle cx="43" cy="48" r="3.5" fill="#e5e7eb"/></svg>"##),
    ("public/favicon.svg", r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="14" fill="#f59e0b"/><text x="32" y="43" font-family="Arial, sans-serif" font-size="30" font-weight="700" text-anchor="middle" fill="#fff">A</text></svg>"##),
    ("src/assets/empty-cart.svg", r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64"><rect width="64" height="64" rx="14" fill="#e5e7eb"/><path d="M12 16h6l6 24h22l5-17H21" fill="none" stroke="#6b7280" stroke-width="4" stroke-linecap="round" stroke-linejoin="round"/></svg>"##),
];

/// The team's other projects: each a git repository with its logo, and changes
/// or commits to push as the tiles show them.
pub const OTHER_PROJECTS: [(&str, &str); 3] = [("Acme Mobile", "acme-mobile"), ("Design System", "design-system"), ("Payments API", "payments-api")];

/// Makes the other projects beside `root`: Acme Mobile with a change, the others clean.
pub fn make_others(root: &Path) -> Result<Vec<(String, String)>, String> {
    let arts = [
        ("#7c3aed", r##"<rect x="21" y="10" width="22" height="44" rx="5" fill="none" stroke="#fff" stroke-width="4"/><circle cx="32" cy="46" r="2.5" fill="#fff"/><rect x="27" y="15" width="10" height="3" rx="1.5" fill="#c4b5fd"/>"##),
        ("#e11d48", r##"<circle cx="24" cy="26" r="10" fill="#fde68a"/><circle cx="40" cy="26" r="10" fill="#93c5fd" fill-opacity=".9"/><circle cx="32" cy="40" r="10" fill="#fff" fill-opacity=".85"/>"##),
        ("#1d4ed8", r##"<rect x="10" y="18" width="44" height="28" rx="5" fill="none" stroke="#fff" stroke-width="4"/><rect x="10" y="25" width="44" height="5" fill="#fff"/><rect x="16" y="36" width="12" height="4" rx="2" fill="#fbbf24"/>"##),
    ];
    let mut made = Vec::new();
    for ((name, folder), (background, art)) in OTHER_PROJECTS.iter().zip(arts) {
        let dir = root.with_file_name(folder);
        write(&dir, "README.md", &format!("# {name}\n"))?;
        write(&dir, "assets/logo.svg", &logo(background, art))?;
        write(&dir, ".taskproxy/Project.json", "{\n  \"icon\": \"assets/logo.svg\"\n}\n")?;
        git(&dir, &["init", "-q"])?;
        git(&dir, &["add", "-A"])?;
        git(&dir, &["commit", "-q", "-m", "Feature: The first commit"])?;
        if *folder == "acme-mobile" {
            write(&dir, "README.md", &format!("# {name}\n\nThe app for iOS and Android.\n"))?;
        }
        made.push((name.to_string(), dir.to_string_lossy().replace('\\', "/")));
    }
    Ok(made)
}

/// A workspace of the team's repositories (a project whose folder holds several, which the Git Controller's Repo
/// list chooses between): the storefront as the demo makes it, checkout-api with two changes and three commits to
/// pull, and ui-kit with one to push, each with a remote of its own beside the workspace. Its path.
pub fn make_workspace(beside: &Path) -> Result<String, String> {
    let base = beside.with_file_name("acme-platform");
    make(&base.join("storefront"))?;
    for (folder, changes, behind, ahead) in [("checkout-api", 2, 3, 0), ("ui-kit", 0, 0, 1)] {
        let dir = base.join(folder);
        let remote = base.with_file_name(format!(".acme-{folder}-remote.git")).to_string_lossy().replace('\\', "/");
        write(&dir, "README.md", &format!("# {folder}\n"))?;
        git(&dir, &["init", "-q"])?;
        git(&dir, &["add", "-A"])?;
        git(&dir, &["commit", "-q", "-m", "Feature: The first commit"])?;
        git(&dir, &["init", "-q", "--bare", &remote])?;
        add_remote(&dir, &remote, &format!("https://github.com/acme/{folder}.git"))?;
        git(&dir, &["push", "-q", "-u", "origin", "main"])?;
        let other = base.with_file_name(format!(".acme-{folder}-teammate"));
        git(&dir, &["clone", "-q", &remote, &other.to_string_lossy()])?;
        for n in 0..behind {
            write(&other, &format!("notes/{n}.md"), "A teammate's change.\n")?;
            git(&other, &["add", "-A"])?;
            git(&other, &["commit", "-q", "-m", "Docs: A teammate's change"])?;
        }
        if behind > 0 {
            git(&other, &["push", "-q"])?;
        }
        let _ = std::fs::remove_dir_all(&other);
        for n in 0..ahead {
            write(&dir, &format!("src/{n}.js"), "export {};\n")?;
            git(&dir, &["add", "-A"])?;
            git(&dir, &["commit", "-q", "-m", "Feature: A component"])?;
        }
        for n in 0..changes {
            write(&dir, &format!("src/change{n}.js"), "export {};\n")?;
        }
        git(&dir, &["fetch", "-q"])?;
    }
    Ok(base.to_string_lossy().replace('\\', "/"))
}

/// CI results for the demo's projects, as the project tiles show them, given in place of asking
/// GitHub or GitLab.
pub fn ci_results(root: &str, others: &[(String, String)]) -> serde_json::Value {
    let actions = "https://github.com/acme/storefront/actions";
    let mut results = serde_json::json!({
        root: { "state": "success", "service": "GitHub Actions", "url": actions },
        // The project's repos, as the Git Controller's Repo list shows them
        "repo:storefront": { "state": "success", "service": "GitHub Actions", "url": actions },
        "repo:checkout-api": { "state": "failure", "service": "GitHub Actions", "url": actions },
        "repo:ui-kit": { "state": "running", "service": "GitHub Actions", "url": actions },
    });
    let states = [("running", "GitHub Actions", "https://github.com/acme/mobile/actions"), ("success", "GitLab CI/CD", "https://gitlab.com/acme/design-system/-/pipelines"), ("failure", "GitHub Actions", "https://github.com/acme/payments-api/actions")];
    for ((_, path), (state, service, url)) in others.iter().zip(states) {
        results[path] = serde_json::json!({ "state": state, "service": service, "url": url });
    }
    results
}

/// Makes the demo project in `root` (an empty folder): committed as it was, on its branch, with its changes left
/// uncommitted.
pub fn make(root: &Path) -> Result<(), String> {
    std::fs::create_dir_all(root).map_err(|err| err.to_string())?;
    let pages = [(ONBOARDING, ONBOARDING_PAGE), (RELEASE, RELEASE_PAGE), (HEALTH, HEALTH_PAGE), (DEPLOY, DEPLOY_PAGE)];
    for (id, text) in pages {
        write(root, &format!(".taskproxy/pages/{id}.md"), text)?;
    }
    write(root, ".taskproxy/Navigation.json", &serde_json::to_string_pretty(&navigation()).unwrap_or_default())?;
    write(root, ".taskproxy/Variables.json", "[\n  \"apiBaseUrl|text|https://dev.api.acme.test\",\n  \"environment|text|dev\",\n  \"releaseType|text|patch\"\n]\n")?;
    write(root, ".taskproxy/scripts/test.ps1", TEST_SCRIPT)?;
    write(root, ".taskproxy/scripts/deploy.ps1", DEPLOY_SCRIPT)?;
    write(root, ".taskproxy/scripts/clean.ps1", CLEAN_SCRIPT)?;
    write(root, "docs/architecture.md", "# Architecture\n\nThe storefront is a Vite app that talks to the Acme API.\n\n- `src/` holds the app.\n- `tests/` holds the unit and browser tests.\n")?;
    write(root, "docs/contributing.md", "# Contributing\n\n1. Branch from `main`.\n2. Keep each pull request to one change.\n3. Add a test for every bug you fix.\n")?;
    write(root, "docs/runbooks/deploy.md", "# deploy\n\nDeploy with `./scripts/deploy.ps1 -Environment prod`.\n")?;
    write(root, "docs/runbooks/rollback.md", "# rollback\n\nRedeploy the last good tag.\n")?;
    write(root, ".gitignore", "node_modules/\ndist/\n")?;
    write(root, "README.md", README_BEFORE)?;
    write(root, "src/cart.js", CART_BEFORE)?;
    write(root, "src/nav.json", NAV_BEFORE)?;
    // Its icon, an image in the repo, as Settings' icon picker keeps it
    for (path, svg) in STOREFRONT_IMAGES {
        write(root, path, svg)?;
    }
    write(root, ".taskproxy/Project.json", "{\n  \"icon\": \"assets/brand/storefront-logo.svg\"\n}\n")?;
    git(root, &["init", "-q"])?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "Feature: The storefront's first pages"])?;
    git(root, &["branch", "bug/checkout-rounding"])?;
    git(root, &["checkout", "-q", "-b", "feature/cart-discounts"])?;
    // Its remote a bare repository beside it, so fetches stay on this computer: the branch pushed, then two commits
    // made here (ahead 2), and one pushed from another clone (behind 1, once fetched)
    let remote = remote_of(root);
    git(root, &["init", "-q", "--bare", &remote])?;
    add_remote(root, &remote, "https://github.com/acme/storefront.git")?;
    git(root, &["push", "-q", "origin", "main", "bug/checkout-rounding"])?;
    git(root, &["push", "-q", "-u", "origin", "feature/cart-discounts"])?;
    let other = root.with_file_name(".acme-storefront-teammate");
    git(root, &["clone", "-q", "-b", "feature/cart-discounts", &remote, &other.to_string_lossy()])?;
    write(&other, "docs/discounts.md", "# Discounts\n\nA discount lowers the cart total, never below zero.\n")?;
    git(&other, &["add", "-A"])?;
    git(&other, &["commit", "-q", "-m", "Docs: How discounts apply"])?;
    git(&other, &["push", "-q"])?;
    let _ = std::fs::remove_dir_all(&other);
    write(root, "src/discounts.js", "export const percentOff = (total, percent) => total * (1 - percent / 100);\n")?;
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", "Feature: Percent-off discounts"])?;
    write(root, "src/discounts.js", "export const percentOff = (total, percent) => Math.max(0, total * (1 - percent / 100));\n")?;
    git(root, &["commit", "-q", "-am", "Bug: A discount over 100% made the total negative"])?;
    git(root, &["fetch", "-q"])?;

    write(root, "README.md", README_AFTER)?;
    write(root, "src/cart.js", CART_AFTER)?;
    write(root, "src/nav.json", NAV_AFTER)?;
    write(root, "tests/checkout.test.js", CHECKOUT_TEST)?;
    // What a .gitignore leaves out, shown dimmed in Files
    write(root, "dist/index.html", "<!doctype html>\n")?;
    write(root, "node_modules/.package-lock.json", "{}\n")?;
    Ok(())
}


/// Commits everything in the demo project, as `message`.
pub fn commit_all(root: &Path, message: &str) -> Result<(), String> {
    git(root, &["add", "-A"])?;
    git(root, &["commit", "-q", "-m", message])
}

/// Makes a branch in the demo project where it is, without switching to it.
pub fn branch(root: &Path, name: &str) -> Result<(), String> {
    git(root, &["branch", name])
}

/// Where the Jira plugin's demo screens are: its publish script writes them into the TaskProxyPlugins checkout beside
/// this repository (or `TASKPROXY_PLUGINS_ROOT`).
pub fn jira_root() -> std::path::PathBuf {
    match std::env::var_os("TASKPROXY_PLUGINS_ROOT") {
        Some(root) => std::path::PathBuf::from(root).join("plugins/jira"),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("../../TaskProxyPlugins/plugins/jira"),
    }
}

/// The Jira plugin shown in `app` with its demo's screens in place of running it: its
/// pages, its answers to the actions the loops take, and its card for a branch named for an issue.
pub fn show_jira(app: &taskproxy::app::AppCtx) -> Result<(), String> {
    let root = jira_root();
    let read = |name: &str| -> Result<serde_json::Value, String> {
        let path = root.join(name);
        let text = std::fs::read_to_string(&path).map_err(|err| format!("The Jira demo screens weren't found ({}: {err}). Run scripts/publish.ps1 in TaskProxyPlugins, or set TASKPROXY_PLUGINS_ROOT.", path.display()))?;
        serde_json::from_str(&text).map_err(|err| err.to_string())
    };
    let manifest = read("plugin.json")?;
    let screen = |name: &str| read(&format!("demo/{name}.json"));
    let screens: std::collections::HashMap<&str, serde_json::Value> = [
        ("issues", screen("issues")?), ("all", screen("all")?), ("issue", screen("issue")?), ("views", screen("views")?),
        ("editor", screen("view-editor")?), ("added", screen("view-editor-added")?), ("create", screen("create")?),
        ("statusOptions", screen("status-options")?), ("comments", screen("comments")?), ("mentions", screen("mentions")?),
    ]
    .into_iter()
    .collect();
    let card = screen("branch-card")?;
    let render_screens = screens.clone();
    let render = move |_: &str, page: &str, params: &serde_json::Value| {
        let name = if page == "views" && !params["edit"].is_null() { "editor" } else { page };
        render_screens.get(name).cloned().unwrap_or(serde_json::Value::Null)
    };
    let action = move |_: &str, request: &serde_json::Value| {
        let page = request["page"].as_str().unwrap_or_default();
        let go = |page: &str, params: serde_json::Value| serde_json::json!({ "navigate": { "page": page, "params": params } });
        match request["action"].as_str().unwrap_or_default() {
            // From a list, an issue opens beside it, as split view is on until the user turns it off
            "open" => serde_json::json!({ "navigate": { "page": "issue", "params": { "key": request["params"]["key"] }, "side": page == "issues" || page == "all" } }),
            "list.search" | "list.sort" => go(page, serde_json::json!({})),
            "cell.options" => screens["statusOptions"].clone(),
            "cell.comments" => screens["comments"].clone(),
            "users.suggest" => screens["mentions"].clone(),
            "views.edit" => go("views", serde_json::json!({ "edit": "1" })),
            "draft.add" => serde_json::json!({ "ui": screens["added"] }),
            _ => serde_json::json!({}),
        }
    };
    // The branch's issue, once a branch named for it is checked out
    let cards = move |app: &taskproxy::app::AppCtx| {
        let path = taskproxy::shell_view::open_project(app).map(|p| p.path).unwrap_or_default();
        let branch = Command::new("git").args(["-C", &path, "rev-parse", "--abbrev-ref", "HEAD"]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
        if branch.starts_with("ATL-142") { vec![serde_json::json!({ "id": "jira", "name": "Jira", "card": card })] } else { Vec::new() }
    };
    let mut entry = manifest.clone();
    for field in ["manifest", "manifestSignature", "wasm", "wasmSignature"] {
        entry[field] = serde_json::json!("");
    }
    entry["apiVersion"] = serde_json::json!(1);
    taskproxy::shell_view::testing::show_plugins(app, vec![manifest], render, action, cards, serde_json::json!([entry]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_demo_project_has_its_pages_and_changes_on_its_branch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("acme-storefront");
        make(&root).unwrap();
        let status = Command::new("git").args(["status", "--porcelain", "--branch"]).current_dir(&root).output().unwrap();
        let status = String::from_utf8_lossy(&status.stdout);
        assert!(status.starts_with("## feature/cart-discounts"), "{status}");
        for change in [" M README.md", " M src/cart.js", " M src/nav.json", "?? tests/"] {
            assert!(status.contains(change), "{change} in {status}");
        }
        let page = taskproxy::services::page_format::parse(&std::fs::read_to_string(root.join(format!(".taskproxy/pages/{ONBOARDING}.md"))).unwrap());
        assert_eq!((page.title.as_str(), page.segments.len()), ("Team Onboarding", 4));
        assert_eq!(navigation()[2]["children"].as_array().map(Vec::len), Some(2));
        // Its remote shows as GitHub's, and libgit2 (as the app reads it) fetches from the folder beside it
        let repo = git2::Repository::open(&root).unwrap();
        let origin = repo.find_remote("origin").unwrap();
        assert_eq!(origin.url(), Some(remote_of(&root).as_str()));
        let config = std::fs::read_to_string(root.join(".git/config")).unwrap();
        assert!(config.contains("url = https://github.com/acme/storefront.git"), "{config}");
    }
}
