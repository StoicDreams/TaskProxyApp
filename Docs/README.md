# Task Proxy

<img src="https://www.taskproxy.com/ms-icon-310x310.png" alt="Stoic Dreams Task Proxy Logo" title="Stoic Dreams Task Proxy Logo" style="float:right;margin-top:-50px;height:60px;width:60px">

[Version: 0.4.35](https://github.com/StoicDreams/TaskProxyApp)

[![Task Proxy GitHub Actions][gh-image]][gh-checks]

[gh-image]: https://github.com/stoicdreams/taskproxyapp/actions/workflows/deploy.yml/badge.svg
[gh-checks]: https://github.com/stoicdreams/taskproxyapp/actions?query=branch%3Amain

**Supercharge Your Developer Workflow**

Task Proxy is a lightweight, cross-platform developer tool designed to manage documentation, scripts, and productivity features. It helps organize, simplify, and automate your workflows without adding friction. Built in [Rust](https://www.rust-lang.org/), its window drawn with [Fabric UI](https://github.com/Wyrdloom/FabricUI), Task Proxy is fast and reliable on Windows, Mac, and Linux.

## Why Choose Task Proxy?

- **Zero-Friction Collaboration:** Configurations and custom pages are stored within a `.taskproxy` folder in your project root. Everything stays perfectly synced and easily shared via your version control system.
- **Bulletproof Security:** Manage and store secrets for scripts and API connections securely. Task Proxy encrypts sensitive data via your OS's native credential manager, keeping it safely outside your repository.
- **Precision Context:** Scope variables to Global, Project, or Page levels, ensuring your data and secrets are only accessible exactly where they are needed.

## Core Capabilities

- **Project Management:** Create, add, and switch between multiple isolated workspaces instantly.
- **Git Controller:** Authenticate via Personal Access Tokens (PAT) to commit, sync, fetch, push, pull, branch, and stash directly from the UI, featuring a built-in diff viewer, and a script of your choice that runs before each commit.
- **Files & Terminal Manager:** Browse, search and edit every file of the project. Open a PowerShell (`.ps1`) script to get an input for each of its parameters, and run it in a live terminal.
- **Docs & Nav Management:** Manage standard repository markdown files (e.g., `readme.md`) and create custom, modular Task Proxy pages using live data bindings and components.

## Example Workflows

- **Centralized Team Hubs:** Create modular Task Proxy Pages within your project to provide onboarding documentation, run health-check scripts, and show dynamic reports.
- **Automated Pipelines:** Utilize the integrated Script and Terminal Managers to queue and execute command flows in a specified sequence.
- **Live Documentation Editing:** Manage project documentation with side-by-side live rendering.

## Scripts That Open Terminals

A script Task Proxy runs can open more terminals in the Terminal Manager, rather than terminal windows of their own, such as one for each site it starts. Task Proxy gives every script it runs a `TaskProxy` PowerShell module with `Start-TaskProxyTerminal`. Scripts run anywhere else don't have it, so check for it and keep opening windows otherwise:

```powershell
if (Get-Command Start-TaskProxyTerminal -ErrorAction SilentlyContinue) {
    # -Replace stops what is still running in that terminal and waits for it to end first.
    Start-TaskProxyTerminal -Name 'api' -Command "& './run-api.ps1'" -Replace
}
else {
    Start-Process pwsh -ArgumentList '-NoExit', '-Command', "& './run-api.ps1'"
}
```

The terminal opens in the same project as the script, starts in the script's current folder unless you pass `-WorkingDirectory`, and keeps running after the script ends. Without `-Replace`, a terminal that is still running is left alone and the call fails. `Test-TaskProxy` says whether the script was started by Task Proxy.

## Installation

Task Proxy is available for download on [TaskProxy.com](https://www.taskproxy.com/) for Windows, Mac, and Linux.

---

## Development Setup

If you want to build Task Proxy from source or contribute to the project, follow these steps.

### Notes

> All terminal commands examples are written as if starting from the root folder of this solution.

### Rust

Install Rust and the tooling the app needs.

```PowerShell
# Install rustup / rustc / cargo
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
# Linux: the GTK and WebKitGTK the window and its website views need (Arch shown; Debian/Ubuntu: libgtk-3-dev libwebkit2gtk-4.1-dev)
sudo pacman -Syu --needed base-devel gtk3 webkit2gtk-4.1
# Install clippy linter and code formatter
rustup component add clippy rustfmt
```

### Project Layout

Folder | What it is
--- | ---
`services/` | The services (the `taskproxy` crate): everything the app does, without its window.
`native/` | The app: its window and every screen, drawn with [Fabric UI](https://github.com/Wyrdloom/FabricUI).
`items/` | The store behind the built-in Tasks page (the `taskproxy-items` crate): one markdown file for each item.
`e2e/` | The end-to-end tests, which check the real computer and run only on a developer's.
`tools/sign-update/` | Signs the release's update files.
`tools/notices/` | The standard licence texts `PowerShell/Notices.ps1` writes into the third-party notices.

### Run Project

```terminal
cargo run -p taskproxy-native --features web-view
```

### Testing

```terminal
cargo test -p taskproxy --lib
cargo test -p taskproxy-items
cargo test -p taskproxy-native
```

These need nothing of the computer they run on: they play its programs (git, PowerShell), environment, network, sound and video decoders, GPU and fonts, and the app's are built without its web views (`web-view`), so no WebKit is loaded. The end-to-end tests in `e2e/` check the real computer (a shell, PowerShell, systemd, the network, WebKit, the computer's own video decoders) and run only on a developer's computer, on their own:

```terminal
cargo test -p taskproxy-e2e
```

The PowerShell scripts' tests use [Pester](https://pester.dev), which `TestScripts.ps1` installs for your user the first time, and Node.js for the tests of `Minify.ps1`. They run on a developer's computer (`PowerShell/Publish.ps1` runs them before a commit), not in the deploy workflow.

```terminal
pwsh ./PowerShell/TestScripts.ps1
```

---

## Author

**[Erik Gassler](https://www.erikgassler.com) - [Stoic Dreams](https://www.stoicdreams.com)** - Forging solutions for tomorrow's software development.

**Support** - Visit [Stoic Dreams' GitHub Sponsor page](https://github.com/sponsors/StoicDreams) if you would like to provide support to Stoic Dreams.

## License

Licensed under either of, at your option:

- the MIT License ([LICENSE-MIT](../LICENSE-MIT))
- the Apache License, Version 2.0 ([LICENSE-APACHE](../LICENSE-APACHE))

Unless you say otherwise, any contribution you submit for inclusion in this work, as defined in the Apache-2.0 license, is dual licensed as above, without any additional terms or conditions.
