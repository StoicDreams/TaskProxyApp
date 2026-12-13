---
title: "Git Across Repos Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Choosing Projects -->

- **Opening it**: Click **Git Across Repos** in the Git Controller, or in Settings beside Your projects.
- **All projects**: Every saved project.
- **A group**: A saved group, such as Websites or Services, chosen beside the switch. **New Group** opens a dialog to name one; **Make Group** makes it, then **Choose Projects** ticks the ones it holds, and **Done Choosing** when they are. **Edit Group** renames the group chosen, and **Delete Group**, at that dialog's left, deletes it after asking; its projects stay saved.
- **Picked**: The projects you tick under **Choose Projects**. Switch to **A group** and **New Group** to save the ones picked as a group.
- **Which repo**: Each project is worked on in the repo its Git Controller has chosen, or its first repo when none is.
- **The table**: Below the tabs (or, with none chosen, what to do first), a row for each project chosen: its repo, branch, changed files, commits ahead and behind, CI, and the result of the last action, each filled in as it's read. Click a column's title to sort by it. Click a row to read the whole result, and for **Open in Git Controller**, **New Pull Request** and **Open Pull Request**.

<!-- tab: Status, Pull & Push, Branch -->

- **Status**: Ahead and behind compare with the last fetch. **Fetch All**, at the header's right, fetches every saved project's remotes first, and **Refresh** beside it reads each project's status again.
- **Pull & Push**: **Pull All** pulls each project's branch from the branch it tracks, and **Push All** pushes it to origin, with each project's own token.
- **Branch**: Choose a branch the projects have, or type a new one, then **Check Out in Each**. Each project checks out its own branch of that name when it has one, else origin's, else a new branch from the one checked out. Uncommitted work is never overwritten; that project says so in its row.

<!-- tab: Commit -->

- **Reviewing**: Write the message, then **Review Changes** to list each project's changes. Untick a project or a file to leave it out, and click **Diff** beside a file to see what changed. Files a project's Git Controller always leaves out stay out. **Review Again** reads them again.
- **Committing**: **Commit in N Projects** commits through the commit queue, the same as the Git Controller, so each project's Run Before Commit script runs first with the values chosen in its Git Controller, in trusted projects only. A script with a value still to fill in says so in its project, which isn't committed. Each commit is checked for secrets first, as the Git Controller's are: a project whose commit would take one isn't committed, and its row says where each is; deal with them on that project's Git Controller **Secrets** tab.

<!-- tab: Pull Requests -->

- **Opening them**: Opens a pull request in each project at once, from the branch checked out there, through a git hosting plugin that opens them, such as GitHub. Push the branches first.
- **What they say**: Type a **Title** and **Description**, or leave the title blank for each to use its own, from its one commit or its branch's name. **Merge into** is each repository's default branch when blank. **Open as drafts** opens them as drafts. With more than one such plugin installed, **Open them with** chooses which.
- **Sending**: Click **Open N Pull Requests**, then **Open Them** in the dialog that asks. Each opens with its own project's sign-in for the plugin, so set the plugin up in each project first. A branch that already has one open is named in its row, not opened again, and a branch that isn't pushed, or has nothing new, says so. Click a row, then **Open Pull Request** to see it in the browser.
- **One at a time**: Click a project's row, then **New Pull Request** to open that project on its git hosting plugin's New pull request page, where its AI can write the description.

<!-- tab: Scripts -->

- **Project script**: Run one of each project's own scripts by its path in the project, such as `PowerShell/Build.ps1`, found among the open project's `.ps1` files or typed.
- **Command**: Or type a command, such as `dotnet build`, to run in each project.
- **Running**: **Run in Each** runs it in a terminal of each project's own, so each one's output is kept apart in the Terminals panel. Projects run scripts only once trusted; a project that isn't says so in its row.

<!-- tab: Search & Replace -->

- **Opening it**: Click the **Search & Replace** tab, or **Search Across Projects** in the title bar's Search, which brings what you typed and how you searched with it.
- **Searching**: Type what to **Find**, then **Search** or Enter. It searches the files of every project chosen above (all projects, a group, or the ones picked) as Files searches one: files a `.gitignore` leaves out, `.git`, and files that aren't text or are over 5 MB are left out, and no secret value is ever found. **Match Case**, **Whole Word** and **Pattern** (a regular expression) choose how it matches, and **Files to search** and **Files to leave out** take patterns such as `src/**, *.rs`, separated by commas.
- **Results**: Grouped by project, then by file, each line with its number. Click a line to open it in that project's Files, with the match marked; a project that isn't open opens first.
- **Previewing a replacement**: Type what to **Replace with** (with **Pattern** on, `$1` or `${name}` puts in what a group matched), then **Preview Replace**. Each project lists the files it would change and how many times; click **Changes** beside a file to see its lines before and after. Untick a project or a file to leave it out. Nothing changes until you replace.
- **Replacing**: **Replace in N Files** writes the changes into the files ticked, each project's result in its row. A file that changed after the preview is left alone and named in its row; preview again to include it. It replaces what the preview showed: change **Find**, how it matches, or **Replace with** afterwards, and it waits for **Preview Again**. Matches inside a secret value are never replaced.
- **Commit and Push**: Once replaced, write one message, then **Commit** to commit the files replaced in each project, or **Commit and Push** to push each one after. Only the files replaced are committed, each through its project's commit queue with its Run Before Commit script, as **Commit** does. A file outside a project's chosen repo can't be committed there, and its row says so.

<!-- tab: Running -->

- **Four at a time**: Four projects run at once, and the rest wait their turn. A failure in one stops none of the others, and each project's result shows in its row as it ends. A bar shows how many are done.
- **Protected environments**: When a project's environment is marked protected, a script or Run Before Commit there asks before it runs.
- **Cancel**: Stops the projects still waiting, and the scripts and commits running. A pull, push or checkout already going finishes.

<!-- /tabs -->
