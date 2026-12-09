---
title: "Setup Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Setup -->

- **Opening it**: Click **Setup** among the project's screens at the bottom of the navigation.
- **When a project opens**: Task Proxy checks it, and says in an alert what this computer is missing.
- **What it shows**: Each thing the project needs on this computer, **Ready**, **Missing** or the **Wrong version**, with what it needs and what was found. Above them, how many are ready on this computer, with **Check Again** and **Install All** at the right. With none listed yet, the page says what requirements are, with **Add Requirement**.
- **Installing**: A tool missing or too old has **Install …** or **Update …** (hover over it for the command it runs), which runs its install step in Terminals, or **Open … Install Page** where the step is a web page. On Linux the step uses your distribution's package manager (apt, dnf or pacman) where Task Proxy knows the package. **Install All** queues every install step. Each is checked again once its install ends; **Check Again** checks everything now.
- **Trusted projects**: A check or install step the project wrote itself runs only once the project is trusted, since it comes from the project's files. The ready-made tools' checks and steps are Task Proxy's own.

<!-- tab: Listing Requirements -->

- **Add Requirement** (at the top right), or **Edit** on one, opens a dialog of choices; **Save Requirement** is at the right, **Cancel** and **Delete Requirement** (asked first) at the left. Choose under **What the project needs**: **A tool Task Proxy knows** (chosen from its list), **Another program** (its name, command and the arguments printing its version), **A variable with a value** (chosen from the project's and global variables), **A file** (found in the project's folders, or typed when it's made later, as `.env`), or **A free port** (chosen from those development servers use, or typed). A tool's oldest and newest versions are optional. **Scripts that need it** are found among the project's `.ps1` files, each shown as a chip.
- **Building them with AI**: On the Setup page, open Tools' **AI Guide** tab and choose **Build the requirements from the project**. AI reads the project's manifests and toolchain files (`package.json`, `.nvmrc`, `Cargo.toml`, `global.json`, `pyproject.toml`, `go.mod`, compose files and the like), its CI workflows, its PowerShell scripts and the programs they start, the setup parts of its README and CONTRIBUTING, and its `setup.json`, each cut short and with every secret's value masked. A dialog, **Update Setup with AI**, then lists what it proposes: each new or changed requirement, checked, with its kind, name and versions, why and from which file, and for a changed one what changes. Requirements listed now that AI didn't find are offered to remove, unchecked. **Apply** saves only what's checked, beside the rest, and checks again; **Cancel** leaves everything as it was. It needs **Setup** turned on in Settings, AI, **Use AI For**, and the project trusted, since its files are sent to your provider. AI sets a version only where a file states it, and its install steps only as web pages to open.
- **Where**: `.taskproxy/setup.json`, committed with the project, so everyone working on it gets the same list. **Open setup.json**, at the top right, opens it in Files once it exists.
- **Ready-made tools** are named alone, with the versions the project takes: `{ "tool": "node", "min": "22" }`. They are `dotnet`, `node`, `pwsh`, `git`, `docker`, `python`, `rust` and `go`. `max` sets the newest it takes (`"max": "9"` takes any 9.x).
- **Any other tool**: its `name`, `command`, the `args` that print its version (`--version` when left out), and `install` steps by system (`windows`, `macos`, `linux`): a command, or a web address to open.
- **Other needs**: `{ "variable": "API_TOKEN" }` must have a value (in Variables), `{ "file": ".env" }` must exist in the project, `{ "port": 5432 }` must be free.
- **Scripts that need it**: `"scripts": ["PowerShell/Build.ps1", "PowerShell/db-*.ps1"]` on a requirement names the project's script files that need it (`*` matches any part of a name). When one of them starts here without it, its terminal says so first, in yellow, and so do the alerts, wherever the script was run from.

<!-- /tabs -->
