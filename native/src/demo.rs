//! The made-up project TaskProxy.com's loops and videos show, made for real: a git repository on branch `feature/cart-discounts` with the same pages, scripts and uncommitted
//! changes, its navigation and variables, and the environments dev, staging and prod.

// (Without the recorder, only its test uses it)
#![cfg_attr(not(feature = "record"), allow(dead_code))]

use crate::repo_setup::Author;
use std::path::Path;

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

if (-not $SkipBuild) {
    npm run build
    if ($LASTEXITCODE -ne 0) { throw "The build failed with exit code $LASTEXITCODE." }
}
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

/// The dev server's start, as a favorite's run shows it: `npm run dev` with Vite ready, left running, with the pause
/// before each part (milliseconds).
pub const DEV_RUN: &[(u64, &str)] = &[
    (300, "\r\n> acme-storefront@2.4.2 dev\r\n> vite\r\n\r\n"),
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

/// What the test script prints, with the colours a terminal shows, and the pause before each part (milliseconds).
pub const TEST_RUN: &[(u64, &str)] = &[
    (0, "\x1b[36mRunning e2e tests\x1b[0m\r\n"),
    (300, "\r\n> acme-storefront@2.4.2 test:e2e\r\n> playwright test -g checkout\r\n\r\n"),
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
    // The AI Guide's parts for the project, each with its code, docs and scripts
    ("haiku", r#"[{"name":"Cart","group":"Storefront","description":"Totals the cart, with quantities and discounts.","code":["src/cart.js","src/discounts.js","tests/checkout.test.js"],"docs":["/7a4e8b10-2c3d-4f6a-8e9b-0c1d2e3f4a02"],"scripts":[".taskproxy/scripts/test.ps1"],"reason":"src/cart.js and src/discounts.js total the cart, and tests/checkout.test.js tests them"},{"name":"Navigation","group":"Storefront","code":["src/nav.json"],"reason":"src/nav.json lists the site's links"},{"name":"Deploys","group":"Operations","code":["docs/runbooks"],"docs":["/c8d9e0f1-a2b3-4c5d-9e6f-7a8b9c0d1e04"],"scripts":[".taskproxy/scripts/deploy.ps1"],"reason":"the deploy and rollback runbooks, and scripts/deploy.ps1"}]"#),
    // Suggested titles, subtitles and places for imported markdown files
    ("opus", r#"[{"file":"docs/architecture.md","title":"Architecture","subtitle":"How the storefront fits together","navPath":["Guides"]},{"file":"docs/contributing.md","title":"Contributing","subtitle":"Branches, pull requests, and tests","navPath":["Guides"]},{"file":"docs/runbooks/deploy.md","title":"Deploy to Production","subtitle":"Ship a tagged release","navPath":["Runbooks"]},{"file":"docs/runbooks/rollback.md","title":"Roll Back a Release","subtitle":"Return to the last good tag","navPath":["Runbooks"]}]"#),
    ("qwen2.5-coder:7b", "Apply discounts to the cart total\n\nFeature: The cart total takes an optional discount, and never goes below zero\nFeature: The nav links to the new Deals page\nBug: Item quantities were left out of the cart total\nTests: checkout.test.js covers quantities and discounts"),
    ("sonnet", "## Summary\n\nThe cart now counts quantities and takes a discount, and the new tests cover both. Two things to look at before merging.\n\n## Findings\n\n1. **src/cart.js**: `item.quantity` is used without a default, so an item saved before this change (with no quantity) makes the total `NaN`. Use `item.quantity ?? 1`.\n2. **src/cart.js**: a negative `discount` raises the total. Clamp it with `Math.max(0, discount)`, or reject it.\n3. **tests/checkout.test.js**: add a case for an item with no quantity, which would have caught the first finding.\n\n## Looks good\n\n- `Math.max(0, total - discount)` keeps the total from going below zero.\n- The README now points new developers at the Team Onboarding page."),
    ("llama3.2:3b", "Check these before tagging a release:\n\n- All tests pass on `main`, and CI is green for the last push.\n- The changelog lists every **Feature** and **Bug** since the last release.\n- Product has signed off on the release notes.\n\nThen tag and publish it:\n\n1. Run **Bump the version** below, and commit the change as `Release 2.5.0`.\n2. Push the tag with `git push --tags`, which deploys it to **staging**.\n3. Check the storefront on staging, then run the **Deploy** page for `prod`."),
];

/// AI set up for the loops that show it: providers named as the web demo's (Ollama, Claude Code) whose command only
/// prints the answer for the model asked, after a moment as a model takes, run by the PowerShell `play_ai` plays
/// (nothing reaches a real provider); every integration on, each with its model.
pub fn ai_settings(answers: &str) -> (serde_json::Value, serde_json::Value) {
    let command = format!("Start-Sleep -Milliseconds 1800; Get-Content -Raw -LiteralPath (Join-Path '{answers}' ($env:TASKPROXY_AI_MODEL + '.md'))");
    let providers = serde_json::json!({ "providers": [
        { "id": "ollama", "name": "Ollama", "kind": "command", "command": command, "models": [{ "id": "qwen2.5-coder:7b", "name": "" }, { "id": "llama3.2:3b", "name": "" }] },
        { "id": "claude", "name": "Claude Code", "kind": "command", "command": command, "models": [{ "id": "sonnet", "name": "Claude Sonnet" }, { "id": "opus", "name": "Claude Opus" }, { "id": "haiku", "name": "Claude Haiku" }] },
    ] });
    let app_data = serde_json::json!({
        "app-ai-integrations": { "git": true, "review": true, "pages": true, "scripts": true, "files": true, "markdown": true, "ai-chat": true, "ai-guide": true },
        "app-ai-models": {
            "default": { "provider": "ollama", "model": "qwen2.5-coder:7b" },
            "pages": { "provider": "ollama", "model": "llama3.2:3b" },
            "review": { "provider": "claude", "model": "sonnet" },
            "markdown": { "provider": "claude", "model": "opus" },
            "ai-guide": { "provider": "claude", "model": "haiku" },
            "ai-chat": { "provider": "claude", "model": "opus" },
        },
    });
    (providers, app_data)
}

/// Claude Code's own command for the demo's Claude Code, which a chat runs as a conversation (`chat_claude_code`
/// plays it).
pub const CHAT_COMMAND: &str = "claude -p --model {model}";

/// Plays Claude Code answering a chat, in `chat_command`'s stream-json: it says what it will change, asks to edit
/// `src/cart.js`, edits it when allowed, and says what it did. Nothing runs or reaches a real provider.
fn chat_claude_code(call: &mut taskproxy::os::Call) -> i32 {
    use serde_json::{Value, json};
    const RAN_AS: &str = "claude-opus-5-5";
    let out = |call: &mut taskproxy::os::Call, message: Value| call.print(&format!("{message}\n"));
    // Text as it's written, a few words at a time
    let write = |call: &mut taskproxy::os::Call, text: &str| {
        for word in text.split_inclusive(' ') {
            out(call, json!({ "type": "stream_event", "event": { "type": "content_block_delta", "delta": { "type": "text_delta", "text": word } } }));
            std::thread::sleep(std::time::Duration::from_millis(45));
        }
    };
    let edit = json!({ "file_path": "src/cart.js", "old_string": "item.quantity", "new_string": "(item.quantity ?? 1)" });
    while let Some(line) = call.read_line() {
        let Ok(message) = serde_json::from_str::<Value>(&line) else { continue };
        match message["type"].as_str() {
            Some("control_request") => out(call, json!({ "type": "control_response", "response": { "subtype": "success", "request_id": message["request_id"], "response": { "models": [{ "value": "opus", "resolvedModel": RAN_AS }] } } })),
            Some("user") => {
                out(call, json!({ "type": "system", "subtype": "init", "session_id": "6f1c2a3b-4d5e-4f60-8a7b-9c0d1e2f3a4b", "model": RAN_AS }));
                std::thread::sleep(std::time::Duration::from_millis(900));
                let text = "An item saved without a quantity makes the total `NaN`. I'll count it as 1.";
                write(call, text);
                out(call, json!({ "type": "assistant", "message": { "model": RAN_AS, "content": [{ "type": "text", "text": text }, { "type": "tool_use", "id": "toolu_1", "name": "Edit", "input": edit }] } }));
                out(call, json!({ "type": "control_request", "request_id": "edit-1", "request": { "subtype": "can_use_tool", "tool_name": "Edit", "input": edit } }));
            }
            Some("control_response") => {
                let allowed = message["response"]["response"]["behavior"] == "allow";
                if allowed && let Some(file) = call.cwd.as_ref().map(|dir| dir.join("src/cart.js")) && let Ok(code) = std::fs::read_to_string(&file) {
                    let _ = std::fs::write(&file, code.replace("item.quantity", "(item.quantity ?? 1)"));
                }
                out(call, json!({ "type": "user", "message": { "content": [{ "type": "tool_result", "tool_use_id": "toolu_1", "content": if allowed { "Edited src/cart.js." } else { "Refused." } }] } }));
                std::thread::sleep(std::time::Duration::from_millis(500));
                write(call, if allowed { "Done: `src/cart.js` counts an item with no quantity as 1." } else { "I left `src/cart.js` as it was." });
                out(call, json!({ "type": "result", "subtype": "success", "is_error": false, "result": "Done." }));
            }
            _ => {}
        }
    }
    0
}

/// Plays the PowerShell `ai_settings`' command runs in, for `app`: after a moment, as a model takes, it prints
/// `AI_REPLIES`' answer for the model asked (`TASKPROXY_AI_MODEL`), so nothing runs or reaches a real provider.
pub fn play_ai(app: &taskproxy::app::AppCtx) {
    taskproxy::os::play(app).pwsh(|mut call| {
        if call.args.iter().any(|arg| arg.contains("--input-format stream-json")) {
            return chat_claude_code(&mut call);
        }
        let model = call.var("TASKPROXY_AI_MODEL").unwrap_or_default().to_string();
        let Some((_, answer)) = AI_REPLIES.iter().find(|(asked, _)| *asked == model) else {
            call.eprint(&format!("No answer for {model}"));
            return 1;
        };
        for _ in 0..36 {
            if call.killed() {
                return 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        call.print(answer);
        0
    });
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

/// Who makes the demo's commits.
const SAM: Author = Author { name: "Sam Rivera", email: "sam@acme.test" };

/// Adds `origin` named by `shown` (as the Git Controller shows it, a GitHub address), which git and libgit2 read as
/// `remote` (a folder beside it, through `url.<remote>.insteadOf`), so a recording shows no temporary folder and
/// never reaches GitHub.
fn add_remote(dir: &Path, remote: &str, shown: &str) -> Result<(), String> {
    SAM.add_remote(dir, "origin", shown)?;
    SAM.set_config(dir, &format!("url.{remote}.insteadOf"), shown)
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
        SAM.init(&dir)?;
        SAM.commit_all(&dir, "Feature: The first commit")?;
        if *folder == "acme-mobile" {
            write(&dir, "README.md", &format!("# {name}\n\nThe app for iOS and Android.\n"))?;
        }
        made.push((name.to_string(), dir.to_string_lossy().replace('\\', "/")));
    }
    Ok(made)
}

/// The API's old address, which every project of the team's names, for the Search & Replace loop.
pub const OLD_API: &str = "api.acme-legacy.test";

/// A settings file naming the API's old address in each of the team's projects at `paths`, committed.
pub fn share_old_api(paths: &[String]) -> Result<(), String> {
    for path in paths {
        let dir = Path::new(path);
        write(dir, "config/api.json", &format!("{{\n  \"apiUrl\": \"https://{OLD_API}/v2\",\n  \"timeoutSeconds\": 30\n}}\n"))?;
        SAM.commit_all(dir, "Feature: Read the API's address from config/api.json")?;
    }
    Ok(())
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
        SAM.init(&dir)?;
        SAM.commit_all(&dir, "Feature: The first commit")?;
        SAM.init_bare(Path::new(&remote))?;
        add_remote(&dir, &remote, &format!("https://github.com/acme/{folder}.git"))?;
        SAM.push(&dir, &["main"], true)?;
        let other = base.with_file_name(format!(".acme-{folder}-teammate"));
        SAM.clone(&remote, &other, None)?;
        for n in 0..behind {
            write(&other, &format!("notes/{n}.md"), "A teammate's change.\n")?;
            SAM.commit_all(&other, "Docs: A teammate's change")?;
        }
        if behind > 0 {
            SAM.push(&other, &["main"], false)?;
        }
        let _ = std::fs::remove_dir_all(&other);
        for n in 0..ahead {
            write(&dir, &format!("src/{n}.js"), "export {};\n")?;
            SAM.commit_all(&dir, "Feature: A component")?;
        }
        for n in 0..changes {
            write(&dir, &format!("src/change{n}.js"), "export {};\n")?;
        }
        SAM.fetch(&dir)?;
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
    SAM.init(root)?;
    SAM.commit_all(root, "Feature: The storefront's first pages")?;
    SAM.branch(root, "bug/checkout-rounding")?;
    SAM.switch_new(root, "feature/cart-discounts")?;
    // Its remote a bare repository beside it, so fetches stay on this computer: the branch pushed, then two commits
    // made here (ahead 2), and one pushed from another clone (behind 1, once fetched)
    let remote = remote_of(root);
    SAM.init_bare(Path::new(&remote))?;
    add_remote(root, &remote, "https://github.com/acme/storefront.git")?;
    SAM.push(root, &["main", "bug/checkout-rounding"], false)?;
    SAM.push(root, &["feature/cart-discounts"], true)?;
    let other = root.with_file_name(".acme-storefront-teammate");
    SAM.clone(&remote, &other, Some("feature/cart-discounts"))?;
    write(&other, "docs/discounts.md", "# Discounts\n\nA discount lowers the cart total, never below zero.\n")?;
    SAM.commit_all(&other, "Docs: How discounts apply")?;
    SAM.push(&other, &["feature/cart-discounts"], false)?;
    let _ = std::fs::remove_dir_all(&other);
    write(root, "src/discounts.js", "export const percentOff = (total, percent) => total * (1 - percent / 100);\n")?;
    SAM.commit_all(root, "Feature: Percent-off discounts")?;
    write(root, "src/discounts.js", "export const percentOff = (total, percent) => Math.max(0, total * (1 - percent / 100));\n")?;
    SAM.commit_all(root, "Bug: A discount over 100% made the total negative")?;
    SAM.fetch(root)?;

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
    SAM.commit_all(root, message).map(|_| ())
}

/// Makes a branch in the demo project where it is, without switching to it.
pub fn branch(root: &Path, name: &str) -> Result<(), String> {
    SAM.branch(root, name)
}

/// Where a plugin of TaskProxyPlugins is, its demo's screens in its `demo/` folder: its publish script writes them
/// into the TaskProxyPlugins checkout beside this repository (or `TASKPROXY_PLUGINS_ROOT`).
pub fn plugin_root(id: &str) -> std::path::PathBuf {
    match std::env::var_os("TASKPROXY_PLUGINS_ROOT") {
        Some(root) => std::path::PathBuf::from(root).join("plugins").join(id),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("../../TaskProxyPlugins/plugins").join(id),
    }
}

/// Theme package `id` from TaskProxyPlugins' `themes/` folder (beside this repository, or `TASKPROXY_PLUGINS_ROOT`),
/// installed in `app` as the Themes tab installs one: kept in its data folder's `themes/`, and read again.
pub fn install_theme_package(app: &taskproxy::app::AppCtx, id: &str) -> Result<(), String> {
    let root = match std::env::var_os("TASKPROXY_PLUGINS_ROOT") {
        Some(root) => std::path::PathBuf::from(root),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("../../TaskProxyPlugins"),
    };
    let path = root.join("themes").join(id).join("package.json");
    let text = std::fs::read_to_string(&path).map_err(|err| format!("The {id} theme package wasn't found ({}: {err}). Set TASKPROXY_PLUGINS_ROOT to the TaskProxyPlugins checkout.", path.display()))?;
    let folder = app.data_dir()?.join("themes");
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    std::fs::write(folder.join(format!("{id}.json")), text).map_err(|e| e.to_string())?;
    // (The installed packages read again from this app's data folder, as removing one does)
    taskproxy::app::block_on(async { taskproxy::commands::from_window(app, crate::host::WINDOW, "theme_remove", taskproxy::commands::Args::new(serde_json::json!({ "id": "none" }))?).await }).map(|_| ())
}

/// A file of plugin `id`'s, as JSON (`plugin.json`, or `demo/<screen>.json`).
fn plugin_file(id: &str, name: &str) -> Result<serde_json::Value, String> {
    let path = plugin_root(id).join(name);
    let text = std::fs::read_to_string(&path).map_err(|err| format!("The {id} plugin's demo screens weren't found ({}: {err}). Run scripts/publish.ps1 in TaskProxyPlugins, or set TASKPROXY_PLUGINS_ROOT.", path.display()))?;
    serde_json::from_str(&text).map_err(|err| err.to_string())
}

/// Plugin `id`'s demo screens, by the names given (each `demo/<name>.json`).
fn plugin_screens(id: &str, names: &[&'static str]) -> Result<std::collections::HashMap<&'static str, serde_json::Value>, String> {
    names.iter().map(|name| Ok((*name, plugin_file(id, &format!("demo/{name}.json"))?))).collect()
}

/// The branch checked out in the open project.
fn open_branch(app: &taskproxy::app::AppCtx) -> String {
    let path = taskproxy::shell_view::open_project_path(app).unwrap_or_default();
    crate::repo_setup::current_branch(Path::new(&path)).unwrap_or_default()
}

/// Shows plugin `manifest` in `app` with `render` and `action` in place of running it, listed in the catalog too.
fn show_plugin(
    app: &taskproxy::app::AppCtx,
    manifest: serde_json::Value,
    render: impl Fn(&str, &str, &serde_json::Value) -> serde_json::Value + Send + Sync + 'static,
    action: impl Fn(&str, &serde_json::Value) -> serde_json::Value + Send + Sync + 'static,
    cards: impl Fn(&taskproxy::app::AppCtx) -> Vec<serde_json::Value> + Send + Sync + 'static,
) -> Result<(), String> {
    let mut entry = manifest.clone();
    for field in ["manifest", "manifestSignature", "wasm", "wasmSignature"] {
        entry[field] = serde_json::json!("");
    }
    entry["apiVersion"] = serde_json::json!(1);
    taskproxy::shell_view::testing::show_plugins(app, vec![manifest], render, action, cards, serde_json::json!([entry]))
}

/// The Jira plugin shown in `app` with its demo's screens in place of running it: its
/// pages, its answers to the actions the loops take, and its card for a branch named for an issue.
pub fn show_jira(app: &taskproxy::app::AppCtx) -> Result<(), String> {
    show_jira_with(app, false)
}

/// The Jira plugin as `show_jira` shows it, its issue offering Start Timer too when `timer` is set, as the plugin
/// does where Task Proxy's plugin spec has `timer.start` (its demo's screens are drawn for an older spec, without it).
pub fn show_jira_with(app: &taskproxy::app::AppCtx, timer: bool) -> Result<(), String> {
    let manifest = plugin_file("jira", "plugin.json")?;
    let mut screens = plugin_screens("jira", &["issues", "all", "issue", "views", "view-editor", "view-editor-added", "create", "status-options", "comments", "mentions"])?;
    let card = plugin_file("jira", "demo/branch-card.json")?;
    if timer && let Some(issue) = screens.get_mut("issue") {
        with_start_timer(issue);
    }
    let render_screens = screens.clone();
    let render = move |_: &str, page: &str, params: &serde_json::Value| {
        let name = if page == "views" && !params["edit"].is_null() { "view-editor" } else { page };
        render_screens.get(name).cloned().unwrap_or(serde_json::Value::Null)
    };
    let action = move |_: &str, request: &serde_json::Value| {
        let page = request["page"].as_str().unwrap_or_default();
        let go = |page: &str, params: serde_json::Value| serde_json::json!({ "navigate": { "page": page, "params": params } });
        match request["action"].as_str().unwrap_or_default() {
            // From a list, an issue opens beside it, as split view is on until the user turns it off
            "open" => serde_json::json!({ "navigate": { "page": "issue", "params": { "key": request["params"]["key"] }, "side": page == "issues" || page == "all" } }),
            "list.search" | "list.sort" => go(page, serde_json::json!({})),
            "cell.options" => screens["status-options"].clone(),
            "cell.comments" => screens["comments"].clone(),
            "users.suggest" => screens["mentions"].clone(),
            "views.edit" => go("views", serde_json::json!({ "edit": "1" })),
            "draft.add" => serde_json::json!({ "ui": screens["view-editor-added"] }),
            _ => serde_json::json!({}),
        }
    };
    // The branch's issue, once a branch named for it is checked out
    let cards = move |app: &taskproxy::app::AppCtx| {
        if open_branch(app).starts_with("ATL-142") { vec![serde_json::json!({ "id": "jira", "name": "Jira", "card": card })] } else { Vec::new() }
    };
    show_plugin(app, manifest, render, action, cards)
}

/// Adds Start Timer to the issue screen's toolbar as the Jira plugin draws it (`pages.rs`), for the header's timer on
/// the issue: its key and summary from the screen's heading. Whether it found the toolbar.
fn with_start_timer(screen: &mut serde_json::Value) -> bool {
    fn heading(screen: &serde_json::Value) -> Option<String> {
        match screen {
            serde_json::Value::Object(map) if map.get("type").and_then(|t| t.as_str()) == Some("heading") => map.get("text").and_then(|t| t.as_str()).map(String::from),
            serde_json::Value::Object(map) => map.values().find_map(heading),
            serde_json::Value::Array(list) => list.iter().find_map(heading),
            _ => None,
        }
    }
    fn add(screen: &mut serde_json::Value, key: &str, title: &str) -> bool {
        match screen {
            serde_json::Value::Object(map) => {
                if map.get("type").and_then(|t| t.as_str()) == Some("toolbar")
                    && let Some(children) = map.get_mut("children").and_then(|c| c.as_array_mut())
                    && children.iter().any(|c| c["action"]["id"] == "issue.refresh")
                {
                    if !children.iter().any(|c| c["action"]["label"] == "Start Timer") {
                        children.push(serde_json::json!({ "type": "button", "action": { "id": "", "label": "Start Timer", "icon": "clock", "host": { "type": "timer.start", "key": key, "title": title } } }));
                    }
                    return true;
                }
                map.values_mut().any(|v| add(v, key, title))
            }
            serde_json::Value::Array(list) => list.iter_mut().any(|v| add(v, key, title)),
            _ => false,
        }
    }
    let shown = heading(screen).unwrap_or_default();
    let (key, title) = shown.split_once(' ').unwrap_or(("ATL-142", "Show CI status on the dashboard"));
    let (key, title) = (key.to_string(), title.to_string());
    add(screen, &key, &title)
}

/// The branch the GitHub plugin's demo is on, for its issue #12 and pull request #31.
pub const GITHUB_BRANCH: &str = "12-fix-login-timeout";
/// The file the GitHub plugin's demo has review comments on.
pub const GITHUB_FILE: &str = "crates/auth/src/login.rs";

const LOGIN_RS: &str = "use std::time::{Duration, Instant};\n\npub struct Login {\n    client: Client,\n}\n\nimpl Login {\n    pub fn start(&self, account: &Account) -> Result<Session> {\n        let timeout = Duration::from_secs(10);\n        let started = Instant::now();\n        loop {\n            match self.client.poll(account) {\n                Ok(session) => return Ok(session),\n                Err(Error::Pending) if started.elapsed() < timeout => {\n                    std::thread::sleep(POLL_INTERVAL);\n                }\n                Err(error) => return Err(error),\n            }\n        }\n    }\n}\n";

/// The demo project on the GitHub plugin's demo branch (`GITHUB_BRANCH`), with `GITHUB_FILE` changed as its pull
/// request changes it and not yet committed, and nothing else uncommitted.
pub fn github_branch(root: &Path) -> Result<(), String> {
    write(root, GITHUB_FILE, LOGIN_RS)?;
    commit_all(root, "Feature: Discounts")?;
    SAM.switch_new(root, GITHUB_BRANCH)?;
    let changed = LOGIN_RS
        .replace("let timeout = Duration::from_secs(10);", "let timeout = self.settings.request_timeout().unwrap_or(DEFAULT_TIMEOUT);")
        .replace("                    std::thread::sleep", "                    self.progress.tick();\n                    std::thread::sleep");
    write(root, GITHUB_FILE, &changed)
}

/// Adds `label` to issue `number`'s labels in a list of the GitHub plugin's, or takes it off, as GitHub does when it's
/// chosen in the list: the pill's text, and what its options and action are sent with.
fn toggle_label(node: &mut serde_json::Value, number: &str, label: &str) {
    match node {
        serde_json::Value::Object(map) => {
            if map.get("type").and_then(|t| t.as_str()) == Some("select") && map["action"]["id"] == "issue.labels.set" && map["action"]["params"]["number"] == number {
                let mut current: Vec<String> = map["action"]["params"]["current"].as_array().into_iter().flatten().filter_map(|l| l.as_str().map(String::from)).collect();
                if let Some(at) = current.iter().position(|l| l == label) {
                    current.remove(at);
                } else {
                    current.push(label.to_string());
                }
                map.insert(String::from("text"), serde_json::json!(if current.is_empty() { String::from("No labels") } else { current.join(", ") }));
                for key in ["action", "options"] {
                    if let Some(params) = map.get_mut(key).and_then(|a| a.get_mut("params")) {
                        params["current"] = serde_json::json!(current);
                    }
                }
                return;
            }
            for value in map.values_mut() {
                toggle_label(value, number, label);
            }
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(|item| toggle_label(item, number, label)),
        _ => {}
    }
}

/// The GitHub plugin shown in `app` with its demo's screens in place of running it: its pages, its answers to the
/// actions the loops take, its card for `GITHUB_BRANCH`, and its review comments on `GITHUB_FILE` (`fileNotes`).
pub fn show_github(app: &taskproxy::app::AppCtx) -> Result<(), String> {
    let manifest = plugin_file("github", "plugin.json")?;
    let screens = plugin_screens("github", &[
        "issues", "all-issues", "issue", "labels-options", "mentions", "new-issue", "pulls", "pull", "new-pull", "new-pull-drafted",
        "actions", "run", "log", "log-search", "dispatch", "releases", "release", "new-release", "file-notes",
    ])?;
    let card = plugin_file("github", "demo/branch-card.json")?;
    // (My issues as labels chosen in place change it)
    let issues = std::sync::Arc::new(std::sync::Mutex::new(screens["issues"].clone()));
    let (render_screens, render_issues) = (screens.clone(), issues.clone());
    let render = move |_: &str, page: &str, params: &serde_json::Value| {
        if page == "issues" {
            return render_issues.lock().map(|i| i.clone()).unwrap_or_default();
        }
        let name = if page == "log" && params["q"].as_str().is_some_and(|q| !q.is_empty()) { "log-search" } else { page };
        render_screens.get(name).cloned().unwrap_or(serde_json::Value::Null)
    };
    let action = move |_: &str, request: &serde_json::Value| {
        // (Asked for its notes about a file shown in the Git Controller)
        if let Some(path) = request["fileNotes"]["path"].as_str() {
            return if path == GITHUB_FILE { screens["file-notes"].clone() } else { serde_json::Value::Null };
        }
        let mut params = request["params"].as_object().cloned().unwrap_or_default();
        let to = params.remove("to").and_then(|to| to.as_str().map(String::from)).unwrap_or_default();
        match request["action"].as_str().unwrap_or_default() {
            "go" => serde_json::json!({ "navigate": { "page": to, "params": params } }),
            "side" => serde_json::json!({ "navigate": { "page": to, "params": params, "side": true } }),
            "issue.labels.options" => screens["labels-options"].clone(),
            "issue.labels.set" => {
                if let (Some(number), Some(label), Ok(mut issues)) = (params.get("number").and_then(|n| n.as_str()), request["form"]["value"].as_str(), issues.lock()) {
                    toggle_label(&mut issues, number, label);
                }
                serde_json::json!({ "refresh": true })
            }
            "people.suggest" => screens["mentions"].clone(),
            "pr.ai" => serde_json::json!({ "ui": screens["new-pull-drafted"] }),
            "log.search" => {
                params.insert(String::from("q"), request["form"]["q"].clone());
                serde_json::json!({ "navigate": { "page": "log", "params": params } })
            }
            _ => serde_json::json!({}),
        }
    };
    let cards = move |app: &taskproxy::app::AppCtx| {
        if open_branch(app) == GITHUB_BRANCH { vec![serde_json::json!({ "id": "github", "name": "GitHub", "card": card })] } else { Vec::new() }
    };
    show_plugin(app, manifest, render, action, cards)
}

/// The TeamDynamix tickets the `commit-ticket` loop lists: `(id, title)`, referenced as `TDX#id` (made up).
pub const TDX_TICKETS: [(u64, &str); 3] = [
    (48213, "Cart total leaves out item quantities"),
    (48190, "A large discount code makes the cart total negative"),
    (48177, "Add a Deals link to the storefront's menu"),
];

/// The Task Story plugin shown in `app`, with its demo's screens: a project connected, and a solution changed in both
/// places to choose from.
pub fn show_task_story(app: &taskproxy::app::AppCtx) -> Result<(), String> {
    let manifest = plugin_file("task-story", "plugin.json")?;
    let screens = plugin_screens("task-story", &["connect", "preview", "synced", "sync", "item", "item-chosen"])?;
    // (Which shows on its Sync page: one to choose, or all in step once connecting started)
    let started = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (render_screens, render_started) = (screens.clone(), started.clone());
    let render = move |_: &str, page: &str, params: &serde_json::Value| {
        let name = match page {
            "connect" if params["where"].is_string() => "preview",
            "sync" if render_started.load(std::sync::atomic::Ordering::SeqCst) => "synced",
            other => other,
        };
        render_screens.get(name).cloned().unwrap_or(serde_json::Value::Null)
    };
    let action = move |_: &str, request: &serde_json::Value| match request["action"].as_str().unwrap_or_default() {
        "preview" => serde_json::json!({ "navigate": { "page": "connect", "params": { "where": request["form"]["where"] } } }),
        "start" => {
            started.store(true, std::sync::atomic::Ordering::SeqCst);
            serde_json::json!({ "navigate": { "page": "sync" } })
        }
        "open-item" => serde_json::json!({ "navigate": { "page": "item", "params": request["params"] } }),
        "keep" => serde_json::json!({ "ui": screens["item-chosen"] }),
        _ => serde_json::json!({}),
    };
    show_plugin(app, manifest, render, action, |_| Vec::new())
}

/// The TeamDynamix plugin shown in `app` (its manifest from TaskProxyPlugins), answering in place of running it:
/// `TDX_TICKETS` as the user's open tickets, the statuses a ticket can move to, and a commit's note or time logged
/// taken as done. Nothing reaches a TeamDynamix server.
pub fn show_teamdynamix(app: &taskproxy::app::AppCtx) -> Result<(), String> {
    let manifest = plugin_file("teamdynamix", "plugin.json")?;
    let render = |_: &str, _: &str, _: &serde_json::Value| serde_json::Value::Null;
    let action = |_: &str, request: &serde_json::Value| {
        if let Some(input) = request.get("tickets") {
            let search = input["search"].as_str().unwrap_or_default().to_lowercase();
            let listed: Vec<serde_json::Value> = TDX_TICKETS
                .iter()
                .filter(|(id, title)| search.is_empty() || title.to_lowercase().contains(&search) || id.to_string().contains(&search))
                .map(|(id, title)| serde_json::json!({ "key": id.to_string(), "title": title, "url": format!("https://acme.teamdynamix.test/TDNext/Apps/42/Tickets/TicketDet?TicketID={id}"), "reference": format!("TDX#{id}") }))
                .collect();
            return serde_json::Value::Array(listed);
        }
        if request.get("ticketMoves").is_some() {
            return serde_json::json!([{ "id": "in-process", "name": "In Process" }, { "id": "resolved", "name": "Resolved" }, { "id": "closed", "name": "Closed" }]);
        }
        serde_json::json!({})
    };
    show_plugin(app, manifest, render, action, |_| Vec::new())
}

/// Where the demo's ColdFusion server keeps its logs, as the `logs-*` loops' sources name them.
pub const CF_LOGS: &str = "/opt/coldfusion/cfusion/logs";

/// ColdFusion's application and mailsent logs for the last week up to `now` (local time), as the server writes
/// them: `(application.log, mailsent.log)`. Made up, the same each time for the same `now`.
pub fn coldfusion_logs(now: chrono::NaiveDateTime) -> (String, String) {
    const HEADER: &str = "\"Severity\",\"ThreadID\",\"Date\",\"Time\",\"Application\",\"Message\"\n";
    let line = |level: &str, thread: &str, at: chrono::NaiveDateTime, app: &str, message: &str| {
        format!("\"{level}\",\"{thread}\",\"{}\",\"{}\",\"{app}\",\"{message}\"\n", at.format("%m/%d/%y"), at.format("%H:%M:%S"))
    };
    let people = ["dana.ortiz@acme.test", "lee.park@acme.test", "sam.rivera@acme.test", "pat.nguyen@acme.test", "jo.kim@acme.test"];
    let subjects = ["Your request was received", "Scholarship application received", "Event sign-up confirmed", "Password reset"];
    let (mut application, mut mail) = (String::from(HEADER), String::from(HEADER));
    // Every 47 minutes for a week, oldest first: forms submitted and mailed, with a contact form failing on
    // uploads now and then (more in the last day), and a slow query or two
    let steps = 7 * 24 * 60 / 47;
    for i in 0..steps {
        let at = now - chrono::Duration::minutes(47 * (steps - i) as i64);
        let thread = format!("ajp-nio-8016-exec-{}", i % 9 + 1);
        let who = people[i % people.len()];
        match i % 11 {
            0 | 5 => application.push_str(&line("Error", &thread, at, "FORMS", "Element FILEUPLOAD is undefined in FORM. The specific sequence of files included or processed is: /var/www/forms/contact.cfm, line: 42 ")),
            3 => application.push_str(&line("Warning", &thread, at, "FORMS", "Query getSubmissions took 4210 ms. The specific sequence of files included or processed is: /var/www/admin/reports.cfm, line: 88 ")),
            _ => application.push_str(&line("Information", &thread, at, "FORMS", &format!("Form submitted: contact by {who}"))),
        }
        if i % 3 == 0 {
            let subject = subjects[i % subjects.len()];
            mail.push_str(&line("Information", "scheduler-2", at + chrono::Duration::seconds(4), "", &format!("Mail: '{subject}' From:'forms@acme.test' To:'{who}' was successfully sent using mail.acme.test")));
        }
    }
    (application, mail)
}

/// The log sources the `logs-*` loops read: the server's application and mailsent logs over SSH, indexed with
/// ColdFusion's format, as `.taskproxy/logs/sources.json` keeps them.
pub fn log_sources() -> serde_json::Value {
    let source = |id: &str, name: &str, file: &str| serde_json::json!({ "id": id, "name": name, "kind": "ssh", "path": format!("{CF_LOGS}/{file}"), "host": "forms1.acme.test", "user": "deploy", "format": "coldfusion", "index": true });
    serde_json::json!({
        "sources": [source("application", "forms1: application.log", "application.log"), source("mailsent", "forms1: mailsent.log", "mailsent.log")],
        "filters": [{ "name": "Upload errors", "text": "FILEUPLOAD", "level": "error" }],
    })
}

/// The Tests loop's Vitest set-up: its config, so the Tests tool finds Vitest in the storefront.
pub const VITEST_CONFIG: &str = "import { defineConfig } from 'vitest/config';\n\nexport default defineConfig({ test: { include: ['tests/**/*.test.js'] } });\n";
/// The storefront's tests as `vitest list --json` names them, from `tests/checkout.test.js` (`CHECKOUT_TEST`).
pub const STOREFRONT_TESTS: [&str; 2] = ["quantities count toward the total", "a discount never makes the total negative"];
/// The Tests coverage loop's packages: Vitest and its coverage package, so coverage can be collected.
pub const VITEST_PACKAGE_JSON: &str = "{\n  \"name\": \"storefront\",\n  \"devDependencies\": {\n    \"vitest\": \"^2.3.0\",\n    \"@vitest/coverage-v8\": \"^2.3.0\"\n  }\n}\n";
/// Vitest's Run with Coverage button on the Coverage tab.
pub const RUN_WITH_COVERAGE: &str = "Run Vitest with Coverage";
/// The test the Tests loop's run fails, its message and the line it points to.
pub const FAILING_TEST: &str = "a discount never makes the total negative";
const FAILING_LINE: u32 = 9;

/// Plays PowerShell for `app` as the Tests tool asks it, so nothing runs: `vitest list --json` lists the storefront's
/// tests, and a run prints Vitest's output (each part after a pause when `paced`, for a recording) and writes its JSON
/// report, the discount test failing at its `toBe`.
pub fn play_tests(app: &taskproxy::app::AppCtx, paced: bool) {
    let played = taskproxy::os::play(app);
    played.pwsh(move |mut call| {
        let root = call.cwd.clone().unwrap_or_default().to_string_lossy().replace('\\', "/");
        let file = format!("{root}/tests/checkout.test.js");
        if let Some(command) = call.arg_after("-Command").map(String::from) {
            if command.contains("vitest list") {
                let list: Vec<serde_json::Value> = STOREFRONT_TESTS.iter().map(|name| serde_json::json!({ "name": name, "file": file })).collect();
                call.print(&serde_json::Value::Array(list).to_string());
            }
            return 0;
        }
        let script = std::fs::read_to_string(call.arg_after("-File").unwrap_or_default()).unwrap_or_default();
        let pause = |ms: u64| if paced { std::thread::sleep(std::time::Duration::from_millis(ms)) };
        call.print("\r\n \x1b[1;46m RUN \x1b[0m \x1b[36mv2.3.0\x1b[0m storefront\r\n\r\n");
        pause(700);
        call.print(" \x1b[32m✓\x1b[0m tests/checkout.test.js > quantities count toward the total \x1b[2m3ms\x1b[0m\r\n");
        pause(500);
        call.print(&format!(" \x1b[31m×\x1b[0m tests/checkout.test.js > {FAILING_TEST} \x1b[2m5ms\x1b[0m\r\n   \x1b[31m→ expected -15 to be +0\x1b[0m\r\n\r\n"));
        pause(400);
        call.print(" \x1b[2mTest Files\x1b[0m  \x1b[1;31m1 failed\x1b[0m (1)\r\n \x1b[2m     Tests\x1b[0m  \x1b[1;31m1 failed\x1b[0m | \x1b[1;32m1 passed\x1b[0m (2)\r\n");
        // A run with coverage writes its lcov: the cart's lines run, its discount's branch partly, discounts.js never
        if let Some(at) = script.find("--coverage.reportsDirectory='") {
            let rest = &script[at + "--coverage.reportsDirectory='".len()..];
            let folder = std::path::PathBuf::from(rest[..rest.find('\'').unwrap_or(rest.len())].replace("''", "'"));
            let lcov = format!("SF:{root}/src/cart.js\nDA:1,2\nBRDA:1,0,0,1\nBRDA:1,0,1,1\nDA:2,2\nDA:3,2\nDA:4,3\nDA:6,2\nBRDA:6,1,0,2\nBRDA:6,1,1,0\nend_of_record\nSF:{root}/src/discounts.js\nDA:1,0\nend_of_record\n");
            let _ = std::fs::create_dir_all(&folder).and_then(|_| std::fs::write(folder.join("lcov.info"), lcov));
        }
        if let Some(at) = script.find("--outputFile.json='") {
            let rest = &script[at + "--outputFile.json='".len()..];
            let out = rest[..rest.find('\'').unwrap_or(rest.len())].replace("''", "'");
            let message = format!("AssertionError: expected -15 to be +0 // Object.is equality\n    at {file}:{FAILING_LINE}:61");
            let report = serde_json::json!({ "testResults": [{ "name": file, "assertionResults": [
                { "ancestorTitles": [], "title": STOREFRONT_TESTS[0], "status": "passed", "duration": 3, "failureMessages": [] },
                { "ancestorTitles": [], "title": FAILING_TEST, "status": "failed", "duration": 5, "failureMessages": [message] }
            ] }] });
            let _ = std::fs::write(out, report.to_string());
        }
        1
    });
}

/// Plays the demo's ColdFusion server for `app`'s `ssh`, so nothing reaches a server: `tail -n` gives a log's last
/// lines then a new entry now and then while it's followed, and `tail -c +N` its whole file from byte N, as the
/// index reads it.
pub fn play_log_server(app: &taskproxy::app::AppCtx) {
    let now = crate::clock::now().naive_local();
    let (application, mail) = coldfusion_logs(now);
    let played = taskproxy::os::play(app);
    played.program("ssh", move |mut call| {
        let command = call.args.last().cloned().unwrap_or_default();
        let text = if command.contains("mailsent.log") { mail.clone() } else { application.clone() };
        if let Some(from) = command.strip_prefix("tail -c +").and_then(|rest| rest.split(' ').next()).and_then(|n| n.parse::<usize>().ok()) {
            call.print(text.get(from.saturating_sub(1)..).unwrap_or_default());
            // (Following on, as `tail -F` does, until the index stops)
            call.wait_until_ended();
        } else {
            let lines: Vec<&str> = text.lines().collect();
            call.print(&lines[lines.len().saturating_sub(60)..].join("\n"));
            call.print("\n");
            // (New entries as the server writes them, while it's followed)
            let mut n = 0;
            while !call.killed() && n < 40 {
                std::thread::sleep(std::time::Duration::from_millis(900));
                let at = crate::clock::now().naive_local();
                let entry = if n % 4 == 2 {
                    format!("\"Error\",\"ajp-nio-8016-exec-3\",\"{}\",\"{}\",\"FORMS\",\"Element FILEUPLOAD is undefined in FORM. The specific sequence of files included or processed is: /var/www/forms/contact.cfm, line: 42 \"\n", at.format("%m/%d/%y"), at.format("%H:%M:%S"))
                } else {
                    format!("\"Information\",\"ajp-nio-8016-exec-{}\",\"{}\",\"{}\",\"FORMS\",\"Form submitted: contact by jo.kim@acme.test\"\n", n % 9 + 1, at.format("%m/%d/%y"), at.format("%H:%M:%S"))
                };
                call.print(&entry);
                n += 1;
            }
            call.wait_until_ended();
        }
        0
    });
}

/// A runbook the team follows when the forms server's mail stops, as the `runbook` loop starts it.
pub const RUNBOOK: &str = "d4e5f6a7-b8c9-4d0e-9f1a-2b3c4d5e6f05";

pub const RUNBOOK_PAGE: &str = r#"---
title: "Mail Stopped Sending"
subtitle: "When form emails stop going out"
runbook: true
---

## Check the mail log

Open **Logs**, choose **forms1: mailsent.log**, and look for the last mail sent.

<!-- segment -->

## Restart the mail spool

Restart ColdFusion's mail spool on the server, which sends what was waiting:

```pwsh
ssh deploy@forms1.acme.test 'sudo systemctl restart cf-mail-spool'
```

<!-- segment -->

## Tell the help desk

Note the time in the ticket, and tell the help desk mail is going out again.
"#;

/// The demo project's Tasks: a feature, problems with their solutions (one problem's all done, ready to publish as a
/// story), and a task, made with the item store into the project's `.taskproxy/data/`, as Task Proxy keeps them.
pub fn make_tasks(root: &Path) -> Result<(), String> {
    use taskproxy::services::tasks::items::{Kind, Status, Store};
    const NOW: &str = "2026-12-08T09:00:00Z";
    let mut store = Store::open(root.join(taskproxy::services::tasks::DATA_DIR)).map_err(|err| err.to_string())?;
    let mut add = |kind: Kind, name: &str, tags: &[String], status: Option<Status>, fields: &[(&str, &str)]| -> Result<String, String> {
        let mut item = store.new_item(kind, name, tags, NOW);
        item.set_status(status);
        for (field, text) in fields {
            item.set_field(field, text);
        }
        let tag = item.own_tag();
        store.save(item).map_err(|err| err.to_string())?;
        Ok(tag)
    };
    // As the flow has it: a problem (no status), solutions proposed for it, one chosen and the rest cancelled, and
    // tasks for the work on the one chosen
    let rounding = add(Kind::Problem, "Cart total rounds the wrong way", &[], None, &[
        ("Summary", "A cart of three items at $0.10 each shows a total of $0.31."),
        ("Who", "Customers buying several cheap items, mostly on the sale page."),
        ("How", "1. Add three $0.10 stickers to the cart.\n2. Open the cart: the total reads $0.31."),
    ])?;
    add(Kind::Solution, "Add up the cart in cents", std::slice::from_ref(&rounding), Some(Status::Done), &[("Summary", "Prices are kept and added as whole cents, and shown as dollars only at the end."), ("Testing", "A cart of three $0.10 items totals $0.30.")])?;
    add(Kind::Solution, "Round each line before adding", &[rounding], Some(Status::Cancelled), &[("Summary", "Rounding each line still drifts with quantities; adding in cents replaced it.")])?;
    let discounts = add(Kind::Problem, "Discount codes can't be stacked", &[], None, &[("Summary", "A customer with a sale code and a loyalty code can only use one.")])?;
    let in_order = add(Kind::Solution, "Apply codes in order, never below zero", std::slice::from_ref(&discounts), Some(Status::InProgress), &[("Summary", "Each code applies to what the one before left.")])?;
    add(Kind::Task, "Sort codes by when they apply", std::slice::from_ref(&in_order), Some(Status::Done), &[("Summary", "Sale codes first, then loyalty codes.")])?;
    add(Kind::Task, "Stop the total at zero", &[in_order], Some(Status::Planned), &[("Summary", "A code worth more than what's left takes it to zero, never below.")])?;
    let search = add(Kind::Problem, "Search misses product codes", &[String::from("bug")], None, &[("Summary", "Searching SKU-1042 finds nothing, though the product exists.")])?;
    add(Kind::Solution, "Index product codes as words", &[search], Some(Status::Concept), &[("Summary", "Codes are split at their dashes and kept whole, so SKU-1042 and 1042 both find it.")])?;
    let certificate = add(Kind::Problem, "Staging goes down when its certificate runs out", &[], None, &[("Summary", "Testers see a certificate warning, then nothing, once a year.")])?;
    let renew = add(Kind::Solution, "Renew it a month before it runs out", std::slice::from_ref(&certificate), Some(Status::Planned), &[("Summary", "A reminder a month ahead, and the renewal scripted.")])?;
    add(Kind::Task, "Renew the staging certificate", &[String::from("blocked"), renew], Some(Status::Planned), &[("Summary", "It runs out on the 20th.")])?;
    Ok(())
}

/// Plays the computer the Setup loop checks: an Ubuntu (so Node.js and Docker install with apt), Node.js 20 where the
/// project needs 22, no Docker, and Git; PowerShell runs each install, after which Node.js is 22 and Docker is there.
/// Nothing is installed: each install prints as apt does.
pub fn play_setup(app: &taskproxy::app::AppCtx) {
    use std::sync::atomic::{AtomicBool, Ordering};
    let played = taskproxy::os::play(app);
    played.set_os_release("NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\n");
    let updated = std::sync::Arc::new(AtomicBool::new(false));
    let node = updated.clone();
    played.program("node", move |mut call| {
        call.print(if node.load(Ordering::SeqCst) { "v22.12.0\n" } else { "v20.11.1\n" });
        0
    });
    played.program("git", |mut call| {
        call.print("git version 2.47.1\n");
        0
    });
    // (Docker only once it's installed)
    let computer = played.clone();
    played.pwsh(move |mut call| {
        let script = call.arg_after("-File").and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let (package, version) = if script.contains("nodejs") {
            ("nodejs", "22.12.0-1nodesource1")
        } else if script.contains("docker") {
            ("docker.io", "27.3.1-0ubuntu1")
        } else {
            return 0;
        };
        let get = format!("Get:1 http://archive.ubuntu.com/ubuntu noble/main amd64 {package} {version}\r\n");
        let set = format!("Setting up {package} ({version}) ...\r\n");
        for (pause, text) in [(300, "Reading package lists... Done\r\n"), (400, "Building dependency tree... Done\r\n"), (300, get.as_str()), (900, set.as_str()), (300, "\x1b[32mDone.\x1b[0m\r\n")] {
            std::thread::sleep(std::time::Duration::from_millis(pause));
            call.print(text);
        }
        if package == "nodejs" {
            updated.store(true, Ordering::SeqCst);
        } else {
            computer.program("docker", |mut call| {
                call.print("Docker version 27.3.1, build ce12230\n");
                0
            });
        }
        0
    });
}

/// The storefront's npm packages, as the Dependencies and Triggers loops have them.
pub const PACKAGE_JSON: &str = "{\n  \"name\": \"acme-storefront\",\n  \"private\": true,\n  \"dependencies\": {\n    \"axios\": \"^1.6.0\",\n    \"express\": \"^4.21.0\",\n    \"lodash\": \"^4.17.15\",\n    \"react\": \"^18.2.0\",\n    \"react-dom\": \"^18.2.0\"\n  },\n  \"devDependencies\": {\n    \"vite\": \"^5.4.0\",\n    \"vitest\": \"^2.1.0\"\n  }\n}\n";

/// What the Dependencies loop shows checked: the storefront's npm packages, lodash and axios with notices against the
/// versions used (played, as `dependencies_list` answers: nothing reaches npm or osv.dev).
pub fn dependency_rows() -> serde_json::Value {
    let row = |name: &str, range: &str, current: &str, in_range: &str, newest: &str, step: &str, dev: bool, vulnerable: serde_json::Value| {
        let update_in_range = (in_range != current).then(|| format!("npm install {name}@{in_range}"));
        let update = update_in_range.clone().or_else(|| (newest != current).then(|| format!("npm install {name}@{newest}")));
        serde_json::json!({ "manager": "npm", "file": "package.json", "name": name, "range": range, "current": current, "dev": dev,
            "inRange": in_range, "newest": newest, "step": step, "vulnerable": vulnerable, "update": update, "updateInRange": update_in_range })
    };
    let none = serde_json::json!([]);
    serde_json::json!({ "dependencies": [
        row("axios", "^1.6.0", "1.6.0", "1.7.9", "1.7.9", "minor", false, serde_json::json!([{ "id": "GHSA-8hc4-vh64-cxmj", "summary": "Server-side request forgery in axios", "fixed": "1.7.4" }])),
        row("express", "^4.21.0", "4.21.2", "4.21.2", "5.0.1", "major", false, none.clone()),
        row("lodash", "^4.17.15", "4.17.20", "4.17.21", "4.17.21", "patch", false, serde_json::json!([{ "id": "GHSA-35jh-r3h4-6jhm", "summary": "Command injection in lodash's template", "fixed": "4.17.21" }])),
        row("react", "^18.2.0", "18.2.0", "18.3.1", "19.0.0", "major", false, none.clone()),
        row("react-dom", "^18.2.0", "18.2.0", "18.3.1", "19.0.0", "major", false, none.clone()),
        row("vite", "^5.4.0", "5.4.11", "5.4.11", "6.0.3", "major", true, none.clone()),
        row("vitest", "^2.1.0", "2.1.8", "2.1.8", "2.1.8", "", true, none),
    ] })
}

/// Plays the services the Services loop starts: each prints as it starts, then the line its health check waits for,
/// and runs until stopped. Nothing runs.
pub fn play_services(app: &taskproxy::app::AppCtx) {
    taskproxy::os::play(app).pwsh(|mut call| {
        let script = call.arg_after("-File").and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default();
        let lines: &[(u64, &str)] = if script.contains("docker compose up db") {
            &[(200, "\x1b[36mdb-1\x1b[0m  | PostgreSQL init process complete; ready for start up.\r\n"), (700, "\x1b[36mdb-1\x1b[0m  | LOG:  listening on IPv4 address \"0.0.0.0\", port 5432\r\n"), (400, "\x1b[36mdb-1\x1b[0m  | LOG:  database system is ready to accept connections\r\n")]
        } else if script.contains("npm run api") {
            &[(200, "\r\n> acme-api@1.4.0 api\r\n> node server.js\r\n\r\n"), (800, "Connected to postgres://localhost:5432/acme\r\n"), (300, "\x1b[32mAPI listening\x1b[0m on http://localhost:5000\r\n")]
        } else if script.contains("npm run dev") {
            &[(200, "\r\n> acme-storefront@1.4.0 dev\r\n> vite\r\n\r\n"), (900, "  \x1b[32mVITE v5.4.11\x1b[0m  ready in 412 ms\r\n\r\n  ➜  Local:   http://localhost:5173/\r\n  ➜  Network: use --host to expose\r\n")]
        } else {
            &[]
        };
        for (pause, text) in lines {
            std::thread::sleep(std::time::Duration::from_millis(*pause));
            call.print(text);
        }
        // (Running until stopped, or for as long as a loop could want it: one left running would keep the recorder
        // from ending, as its runtime waits for it)
        for _ in 0..600 {
            if call.killed() {
                return 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        0
    });
}

/// The services the Services loop starts, as `.taskproxy/services.json` holds them: the API waits for the database,
/// and the web app for the API, each healthy once its output says so (no ports: nothing binds this computer's).
pub const SERVICES_JSON: &str = r#"{
  "compose": false,
  "services": [
    { "id": "web", "name": "Web", "run": "npm run dev", "health": { "line": "ready in" }, "after": ["api"] },
    { "id": "api", "name": "API", "run": "npm run api", "health": { "line": "API listening" }, "after": ["db"] },
    { "id": "db", "name": "Database", "run": "docker compose up db", "health": { "line": "ready to accept connections" } }
  ]
}
"#;

/// The demo's orders database: a SQLite file in the project, filled by the loops through the app's own query command
/// (`ORDERS_SQL`), with nothing reaching a database server.
pub const ORDERS_DB: &str = "db/orders.db";

pub const ORDERS_SQL: &str = "CREATE TABLE customers (id INTEGER PRIMARY KEY, name TEXT, email TEXT);
CREATE TABLE orders (id INTEGER PRIMARY KEY, customer TEXT, total REAL, status TEXT, placed TEXT);
INSERT INTO customers VALUES (1, 'Jo Kim', 'jo.kim@acme.test'), (2, 'Dana Ortiz', 'dana.ortiz@acme.test'), (3, 'Priya Shah', 'priya.shah@acme.test'), (4, 'Sam Rivera', 'sam@acme.test');
INSERT INTO orders VALUES (1048, 'Jo Kim', 128.40, 'paid', '2026-12-09 09:41'), (1047, 'Dana Ortiz', 42.00, 'shipped', '2026-12-09 08:15'), (1046, 'Priya Shah', 310.75, 'shipped', '2026-12-08 17:52'), (1045, 'Sam Rivera', 18.99, 'refunded', '2026-12-08 14:03'), (1044, 'Jo Kim', 76.20, 'delivered', '2026-12-08 10:27'), (1043, 'Dana Ortiz', 219.00, 'delivered', '2026-12-07 16:40'), (1042, 'Priya Shah', 54.50, 'delivered', '2026-12-07 11:12'), (1041, 'Sam Rivera', 96.30, 'delivered', '2026-12-06 15:58');";

/// The connection to it, as `.taskproxy/databases.json` keeps it.
pub fn orders_connection() -> serde_json::Value {
    serde_json::json!({ "connections": [{ "id": "orders", "name": "Orders", "kind": "sqlite", "environments": { "*": { "file": ORDERS_DB } } }] })
}

/// A page with a query block on the orders database, as the `page-query` loop runs it.
pub const QUERY: &str = "e1f2a3b4-c5d6-4e7f-8a9b-0c1d2e3f4a06";

pub const QUERY_PAGE: &str = r##"---
title: "Orders Today"
subtitle: "What customers ordered, from the orders database"
---

### Recent orders

The newest orders, from the **Orders** connection in the active environment.

```taskproxy-query:Recent orders
@connection Orders
SELECT id, customer, total, status, placed FROM orders ORDER BY placed DESC
```
"##;

/// The demo's VPN profile, shaped as AWS Client VPN's: its certificate authority a throwaway made for the demo (no
/// key kept), and a server never reached (the loop plays connecting).
pub const VPN_PROFILE_NAME: &str = "acme-vpn.ovpn";

pub const VPN_PROFILE: &str = "client
dev tun
proto udp
remote cvpn-endpoint-0a1b2c3d4e5f.prod.clientvpn.us-east-1.amazonaws.com 443
remote-random-hostname
nobind
remote-cert-tls server
cipher AES-256-GCM
auth-user-pass
reneg-sec 0
<ca>
-----BEGIN CERTIFICATE-----
MIIBazCCARKgAwIBAgIUaiyr8ymM3UK1YOYxWLXmIxOtgPYwCgYIKoZIzj0EAwIw
GzEZMBcGA1UEAwwQQWNtZSBEZW1vIFZQTiBDQTAgFw0yNjEyMDkwOTM0NTRaGA8y
MTI2MTExNTA5MzQ1NFowGzEZMBcGA1UEAwwQQWNtZSBEZW1vIFZQTiBDQTBZMBMG
ByqGSM49AgEGCCqGSM49AwEHA0IABAzk/Nb0R9GEi8O2Dw2dwP+8Rjv2cTnDeHdG
/pzDS0fM1iKXqez5dHIBB+/aFSabFtmbKNdmdG2zboQcUMKQX1qjMjAwMB0GA1Ud
DgQWBBQaxENBKEPBNpEvx4cO+JkBF6T0QTAPBgNVHRMBAf8EBTADAQH/MAoGCCqG
SM49BAMCA0cAMEQCIAdk6Qa8NiQeD6CRzOXDcIG+Am19jRw5OWwkm7axA/zCAiB4
pD245E6wK7HN/ox5UXKJiKt8LxxWqxpRBx0+kZEvzg==
-----END CERTIFICATE-----
</ca>
";

/// What the demo's agent's model answers, a step at a time: the first answer, then the next as each tool returns.
pub const AGENT_STEPS: &[&str] = &[
    r#"{"tool": "git_log", "args": {"limit": 5}}"#,
    r#"{"tool": "read_file", "args": {"path": "README.md"}}"#,
    r#"{"done": "Since the last release: discounts lower the cart total, never below zero; item quantities count in the total; and the nav links to the new Deals page. The README now points new developers at Team Onboarding."}"#,
];

/// An agent that asks before it writes, as the `agents-approve` loop runs it, and its model's answers.
pub const CHANGELOG_AGENT: &str = r#"{ "name": "Changelog", "instructions": "Add the work merged since the last release to CHANGELOG.md.", "tools": ["git_log", "write_file"] }"#;

pub const CHANGELOG_STEPS: &[&str] = &[
    r#"{"tool": "git_log", "args": {"limit": 5}}"#,
    r##"{"tool": "write_file", "args": {"path": "CHANGELOG.md", "text": "# Changelog\n\n## Unreleased\n\n- Discounts lower the cart total, never below zero\n- Item quantities count in the cart total\n- The nav links to the new Deals page\n"}}"##,
    r#"{"done": "Added the three unreleased changes to CHANGELOG.md."}"#,
];

/// Plays the PowerShell the demo's AI command runs in, for an agent's job: after a moment, as a model takes, the
/// answer of `steps` for the step it's on (how many tools have returned in the prompt), so nothing reaches a provider.
pub fn play_agent(app: &taskproxy::app::AppCtx, steps: &'static [&'static str]) {
    taskproxy::os::play(app).pwsh(move |mut call| {
        let prompt = call.read_input();
        let at = prompt.matches("returned, as data").count();
        for _ in 0..24 {
            if call.killed() {
                return 1;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        call.print(steps.get(at).or(steps.last()).copied().unwrap_or_default());
        0
    });
}

/// Where the made-up JavaScript language server is on the played computer.
pub const LSP_SERVER: &str = "/usr/local/bin/typescript-language-server";

/// The language pack the files-language loop has installed (installed packs are read as they are).
pub fn language_pack() -> serde_json::Value {
    serde_json::json!({ "id": "javascript", "name": "JavaScript", "version": "2.1.0", "description": "JavaScript, with typescript-language-server.",
        "languages": [{ "id": "javascript", "extensions": [".js", ".mjs"] }],
        "server": { "command": "typescript-language-server", "args": ["--stdio"], "paths": [LSP_SERVER], "check": ["--version"] } })
}

/// Plays the pack's server on `played`: answers its check, initialize, and every other request with nothing, and
/// warns about `item.quantity` in cart.js when it's opened.
pub fn play_language_server(played: &taskproxy::os::Played) {
    played.program(LSP_SERVER, |mut call| {
        use std::io::Read;
        if call.args.iter().any(|a| a == "--version") {
            call.print("4.3.3\n");
            return 0;
        }
        loop {
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") {
                match call.stdin.read(&mut byte) {
                    Ok(1) => head.push(byte[0]),
                    _ => return 0,
                }
            }
            let len = String::from_utf8_lossy(&head).lines().find_map(|l| l.strip_prefix("Content-Length:").and_then(|n| n.trim().parse::<usize>().ok())).unwrap_or(0);
            let mut body = vec![0u8; len];
            if call.stdin.read_exact(&mut body).is_err() {
                return 0;
            }
            let Ok(m) = serde_json::from_slice::<serde_json::Value>(&body) else { continue };
            let reply = match (m["method"].as_str().unwrap_or_default(), m.get("id").cloned()) {
                ("exit", _) => return 0,
                ("initialize", Some(id)) => Some(serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": { "capabilities": { "textDocumentSync": 1, "hoverProvider": true, "definitionProvider": true, "referencesProvider": true }, "serverInfo": { "name": "typescript-language-server", "version": "4.3.3" } } })),
                ("textDocument/didOpen", None) if m["params"]["textDocument"]["uri"].as_str().is_some_and(|u| u.ends_with("src/cart.js")) => Some(serde_json::json!({ "jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": { "uri": m["params"]["textDocument"]["uri"], "diagnostics": [{
                    "range": { "start": { "line": 3, "character": 30 }, "end": { "line": 3, "character": 43 } }, "severity": 2, "source": "ts",
                    "message": "item.quantity is undefined for items saved before quantities: use item.quantity ?? 1." }] } })),
                (_, Some(id)) => Some(serde_json::json!({ "jsonrpc": "2.0", "id": id, "result": null })),
                _ => None,
            };
            if let Some(reply) = reply {
                let text = reply.to_string();
                call.print(&format!("Content-Length: {}\r\n\r\n{text}", text.len()));
            }
        }
    });
}

/// A page with a request block on the orders API, as the `page-request` loop sends it.
pub const ORDERS: &str = "e6f7a8b9-c0d1-4e2f-8a3b-4c5d6e7f8a07";

pub const ORDERS_PAGE: &str = r##"---
title: "Orders API"
subtitle: "Check the orders the API returns"
---

### Recent open orders

Sends the request from this computer, with the environment's API address. Choose another environment in Variables to ask staging or prod.

```taskproxy-request:Recent orders
GET {apiBaseUrl}/orders?status=open&limit=3
Accept: application/json
```
"##;

/// What the played API answers it.
pub const ORDERS_JSON: &str = r#"{"total":3,"orders":[{"id":"A-1042","customer":"Dana Ortiz","items":2,"total":58.4,"status":"open"},{"id":"A-1041","customer":"Lee Park","items":1,"total":19.99,"status":"open"},{"id":"A-1039","customer":"Jo Kim","items":4,"total":112.0,"status":"open"}]}"#;

/// The storefront's own logs in its `logs` folder, a file a day as JSON lines, for the logs-add-source loop.
pub fn make_app_logs(root: &Path) -> Result<(), String> {
    let now = crate::clock::now().naive_local();
    let entries = [("info", "GET /cart 200"), ("info", "POST /checkout 201"), ("warn", "Slow query: products by code (812 ms)"), ("error", "Payment gateway timed out after 30 s"), ("info", "GET /deals 200")];
    for days in [2i64, 1, 0] {
        let day = now - chrono::Duration::days(days);
        let mut text = String::new();
        for (i, (level, message)) in entries.iter().enumerate() {
            let at = day - chrono::Duration::minutes(60 - i as i64 * 7);
            text.push_str(&serde_json::json!({ "time": at.format("%Y-%m-%dT%H:%M:%S").to_string(), "level": level, "message": message }).to_string());
            text.push('\n');
        }
        write(root, &format!("logs/web-{}.log", day.format("%Y-%m-%d")), &text)?;
    }
    Ok(())
}

/// Large files committed to the demo project and deleted since, as a repository that once held a video and a data
/// export: what the git-maintenance loop finds taking room in its history. Only those paths are committed, so the
/// demo's changes waiting to be committed stay as they are (zeros: the history counts their size uncompressed).
pub fn make_large_history(root: &Path) -> Result<(), String> {
    let e = |err: git2::Error| err.to_string();
    let repo = git2::Repository::open(root).map_err(e)?;
    let sam = git2::Signature::now(SAM.name, SAM.email).map_err(e)?;
    let commit = |index: &mut git2::Index, message: &str| -> Result<(), String> {
        index.write().map_err(e)?;
        let tree = repo.find_tree(index.write_tree().map_err(e)?).map_err(e)?;
        let parent = repo.head().and_then(|h| h.peel_to_commit()).map_err(e)?;
        repo.commit(Some("HEAD"), &sam, &sam, message, &tree, &[&parent]).map(|_| ()).map_err(e)
    };
    let mut index = repo.index().map_err(e)?;
    let files = [("assets/promo-video.mp4", 50_646_000usize), ("data/products-export.csv", 10_066_000)];
    for (path, bytes) in files {
        let file = root.join(path);
        std::fs::create_dir_all(file.parent().ok_or("No folder for a large file")?).map_err(|err| err.to_string())?;
        std::fs::write(&file, vec![b'0'; bytes]).map_err(|err| err.to_string())?;
        index.add_path(Path::new(path)).map_err(e)?;
    }
    commit(&mut index, "Feature: The launch promo video, and the product export it was cut from")?;
    for (path, _) in files {
        std::fs::remove_file(root.join(path)).map_err(|err| err.to_string())?;
        index.remove_path(Path::new(path)).map_err(e)?;
    }
    let _ = std::fs::remove_dir(root.join("data"));
    commit(&mut index, "Feature: Stream the promo video from the CDN")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A label chosen in the GitHub demo's list is added to that issue's pill, or taken off when it has it.
    #[test]
    fn a_label_chosen_in_the_github_list_is_added_or_taken_off() {
        let pill = |n: &str, current: &[&str]| serde_json::json!({ "type": "select", "text": current.join(", "), "action": { "id": "issue.labels.set", "params": { "number": n, "current": current } }, "options": { "id": "issue.labels.options", "params": { "number": n, "current": current } } });
        let mut list = serde_json::json!({ "type": "table", "rows": [{ "cells": [pill("12", &["bug"])] }, { "cells": [pill("18", &["docs"])] }] });
        toggle_label(&mut list, "12", "enhancement");
        assert_eq!(list["rows"][0]["cells"][0], pill("12", &["bug", "enhancement"]));
        assert_eq!(list["rows"][1]["cells"][0], pill("18", &["docs"]));
        toggle_label(&mut list, "12", "bug");
        assert_eq!(list["rows"][0]["cells"][0], pill("12", &["enhancement"]));
    }

    #[test]
    fn the_demo_tasks_have_a_problem_ready_to_publish() {
        let dir = tempfile::tempdir().unwrap();
        make_tasks(dir.path()).unwrap();
        let store = taskproxy::services::tasks::items::Store::open(dir.path().join(taskproxy::services::tasks::DATA_DIR)).unwrap();
        assert_eq!(store.len(), 12);
        // As the flow has it: no problem carries a status, and every task is work on a solution or a feature
        assert!(store.of_kind(taskproxy::services::tasks::items::Kind::Problem).iter().all(|p| p.status().is_none()));
        let problem = store.items().into_iter().find(|i| i.name == "Cart total rounds the wrong way").unwrap().id.clone();
        assert!(store.publishable(&problem));
        assert_eq!(store.solutions_of(&problem).len(), 2);
    }

    #[test]
    fn the_demo_project_has_its_pages_and_changes_on_its_branch() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("acme-storefront");
        make(&root).unwrap();
        assert_eq!(crate::repo_setup::current_branch(&root).unwrap(), "feature/cart-discounts");
        let changes = crate::repo_setup::changes(&root);
        for change in [" M README.md", " M src/cart.js", " M src/nav.json", "?? tests/"] {
            assert!(changes.iter().any(|c| c == change), "{change} in {changes:?}");
        }
        // Two commits ahead of its remote branch, and one behind once fetched
        let repo = git2::Repository::open(&root).unwrap();
        let (local, upstream) = (repo.revparse_single("HEAD").unwrap().id(), repo.revparse_single("refs/remotes/origin/feature/cart-discounts").unwrap().id());
        assert_eq!(repo.graph_ahead_behind(local, upstream).unwrap(), (2, 1));
        let page = taskproxy::services::page_format::parse(&std::fs::read_to_string(root.join(format!(".taskproxy/pages/{ONBOARDING}.md"))).unwrap());
        assert_eq!((page.title.as_str(), page.segments.len()), ("Team Onboarding", 4));
        assert_eq!(navigation()[2]["children"].as_array().map(Vec::len), Some(2));
        // Its remote shows as GitHub's, and libgit2 (as the app reads it) fetches from the folder beside it
        let repo = git2::Repository::open(&root).unwrap();
        let origin = repo.find_remote("origin").unwrap();
        assert_eq!(origin.url().ok(), Some(remote_of(&root).as_str()));
        let config = std::fs::read_to_string(root.join(".git/config")).unwrap();
        assert!(config.contains("url = https://github.com/acme/storefront.git"), "{config}");
    }
}

