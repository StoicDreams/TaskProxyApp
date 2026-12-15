---
title: "Dependencies Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Dependencies -->

- **Opening it**: Click **Dependencies** among the project's screens at the bottom of the navigation.
- **Repos**: A project whose folder holds several repositories (and isn't one itself) shows each beside **Repos**, to tick the ones whose dependencies are checked, shown and updated: the same choice as the Tests page's, kept with the project (all of them until you choose). Ticking a repository checks again; unticking one only hides its dependencies.
- **Checking**: **Check Dependencies**, at the header's right (**Check Again** once checked), lists every dependency the project's `package.json`, `Cargo.toml`, `.csproj`, `Directory.Packages.props` (NuGet's central package management, whose projects name packages without versions; an update sets the version there) and `requirements.txt` files name (in any folder, git-ignored ones left out), with the version used (from the lock file where there is one), the newest that fits its range, and the newest of all. It asks each registry (npm, crates.io, NuGet, PyPI) and osv.dev about the packages named, from this computer.
- **Kept with the project**: A check's results are saved in the project's `.taskproxy/dependencies.json`, so the page shows them the next time it or the project opens, with when the check was made beside the totals, until you **Check Again**. Commit the file and your team sees them too. Nothing is looked up to show them, but they follow the project as it is now: a dependency updated since shows its new version, one removed is gone, and one added since is counted as **not checked yet**. If no registry can be reached, the last check stays.
- **Once a day**: **Check Once a Day**, in the first box under the header (for this project, on this computer) checks again a day after the last check, whichever screen is open. When something is vulnerable, the alerts say how many, and the count is added to the Tools button's.
- **Vulnerable**: A version with a security notice shows the notice's id in red; hover over it for what it says and the version that fixes it.
- **Other notices**: An advisory that isn't a vulnerability, such as a crate no longer maintained, shows its id in amber, and isn't counted as vulnerable, shown under **Vulnerable** or raised as an alert.
- **A notice's details**: Click a notice's id (or **+N** for the rest) to open it: what it is, the version used and the one that fixes it, its severity, dates and other names, its full text, and links to read more. **Previous** and **Next** go through the dependency's other notices, and **Open on OSV** opens its page on osv.dev.
- **Showing**: The **Show** chips, in the box beside it, narrow the list to those with an update, those vulnerable, or those with a major update waiting; the **Manager** chips to one package manager's.
- **Each row**: A table row: the dependency's name, its package manager and the file naming it (and **dev** for a development dependency), the version used, the newest in its range, the newest of all with a **patch**, **minor** or **major** badge for how big the update is, its notices, how its last update went, and its update buttons at the right. Click a column's title to sort by it.
- **Updating one**: **In Range** at a row's right updates to the newest version its range takes, and **To Newest** past it. Hover over either for the command it runs. Each first opens **Update … to …**, showing the release notes between the version used and the new one (from the package's GitHub releases, where its registry names a repository), with **Read More** for its changelog or releases page.
- **On a Branch of Its Own**: Switches to a new branch named `deps/` with the package and version before updating, and puts a commit message for the update in the Git Controller, to read and commit.
- **Run the Tests After**: Runs the project's tests once the update ends (`npm test`, `cargo test`, `dotnet test` or `python -m pytest`). Both choices are kept for the project.
- **Running**: **Update**, at the dialog's right, runs the package manager (`npm install`, `cargo update`/`cargo add`, `dotnet add package`, `pip install`) in Terminals, in the folder of the file naming it. The row's **Last Update** then shows **Updating…**, then **Updated**, **Updated, tests passed**, or that it failed, with its exit code. Once updated, the row shows the version it's at now and offers no update it has already had (a newer one is still offered), and a vulnerability that version fixes is gone.
- **Update … in Range**, at the header's right beside Check Again, updates every one that can, without asking about each.
- **Trusted projects**: Updates run only in a trusted project. Where it isn't yet, you're asked to trust it, and what you asked for goes ahead once you do. In a protected environment you're asked first. Run the project's tests after, if you didn't choose to, and **Check Again**.

<!-- /tabs -->
