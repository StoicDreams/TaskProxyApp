---
title: "Git Controller Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Committing & Syncing -->

- **Choosing a Repo**: **Repo**, under the title, chooses which repository in the project to work on, when it has more than one. **Refresh**, at the right of that row, reads its changes again. When the window is narrow, the row's buttons go under the choice.
- **Viewing Changes**: Click on a file name in the pending changes list to load a side-by-side diff comparison of the modifications. Use the up and down arrow keys to move through the files. The file list and the comparison scroll separately.
- **The file shown**: **Open in Files** opens it in Files. Markdown, HTML, SVG and Web UI icon files can be shown drawn with **Preview**, or as text with **Raw**. **Show Full File** shows the whole file, not only the lines changed and those around them. Pictures, video and audio are shown as they are. Plugins set up in the project, such as GitHub's, can show notes about the file above it, and cards about the branch at the top.
- **Choosing Files**: Each file's row shows whether it goes into the commit, what changed (a small badge), its name, folder and size, and at its end **Revert** (or **Delete** for a new file), which asks first. Each file starts as **Include**, so it goes into the next commit. Choose **Exclude** to leave it out of this commit, or **Ignore** to always leave it out until you include it again.
- **Finding Files**: Type in **Filter files** to show only files whose path contains that text. **Toggle All** includes or excludes every file shown, and leaves ignored files alone.
- **Committing**: Enter a commit message and click **Commit**. **Files to Commit** and **Lines Changed** show what the commit will contain.
- **Running a Script First**: Choose a PowerShell script in your project under **Run Before Commit**, such as one that builds, tests, or updates version numbers. Its parameters show below it, with a toggle for each switch, a list for each set of choices, and a field for the rest. Task Proxy remembers the script and values for each repo. When you commit, the script runs first in the Terminals panel, and the file list refreshes to show what it changed. If the script fails, writes an error, or a command in it fails, nothing is committed and its output stays open. If it succeeds, the panel closes and the commit goes ahead, including the files the script changed. While it runs, **Cancel** beside it stops it, and stopping it in the Terminals panel does the same, so nothing is committed. Choose **Nothing** to stop running a script. In a project not yet trusted, committing asks first, with **Trust Project and Commit**, since the script can do anything your user account can. In a protected environment, it asks before the script runs.
- **Syncing**: Click **Sync** to automatically pull remote changes and push your local commits. Enable the **Sync after commit** toggle to automate this immediately following a commit.
- **Queueing Commits**: Turn on **Queue** and each commit waits its turn, so commits run one at a time, in the order you made them. A queued commit keeps the message, files, script, and Sync after commit choice it was made with. A queued commit's script runs in the project it was made in, even when another project is open by then. A repo with a commit waiting shows **Currently Queued**, and **Cancel Queue** takes it out. The **Queue** tab (with the number waiting, such as **Queue (2)**) lists every queued and running commit, in every project, with how the recent ones ended. The queue lasts until Task Proxy closes.
- **Remote Operations**: Use **Fetch** to check for updates, **Pull** to safely merge remote changes, **Push** to send local commits, or **Force Pull** to overwrite all local changes with the remote branch.
- **Beside your tools**: At the right of the title, **Open in GitKraken** opens the repo chosen in GitKraken, and **Open in VS Code** the project in VS Code, when they're installed. **Git Across Repos** beside them does the same pull, branch, commit, push or script in many projects at once.

<!-- tab: Tickets & Time -->

- **Choosing Tickets**: With a ticket plugin set up in the project (such as Jira), **Tickets** beside the commit message lists your open tickets, with a search. Choosing one puts its key in the message, which is how the service links the commit, and shows it as a chip beside **Tickets**; the chip's remove button leaves it out of the commit.
- **Naming Tickets**: The key goes at the start, unless **Name tickets** says the team's way: **At the End** of the first line, a **Trailer Line** such as `Refs: PROJ-12`, or a **Template** for the first line, like `[{ref}] {message}`. The trailers and templates teams use most are offered in a list, and another can be typed. **Save Format**, at the right, keeps it in the project's `.taskproxy/tickets.json` for everyone; until then a line says it isn't saved yet.
- **After Pushing**: Once the commit is made with **Sync after commit** on, the ticket gets a note with the commit's id, link and message. When its plugin can move it (a Jira transition, an Azure Boards state), **Once pushed, move … to** chooses where it goes after that note; **Leave It** keeps it where it is.
- **Timing**: Each listed ticket's clock starts a timer on it, shown in the header with its key and time: click it to pause or go on. A plugin's page can start the timer too, as Jira's issues do with **Start Timer**.
- **Stopping**: The timer's stop button asks for the minutes (as timed, to correct if you like) and what was done: **Log Time** (at the right) logs it to the ticket, **Keep for Later** keeps it with the day's entries, **Discard** (at the left) drops it after asking, and **Keep Timing** goes back. Logging that fails says why in the dialog. **Lower the remaining estimate** (on unless you turn it off) takes the time logged off the ticket's estimate.
- **Entries**: **Entries (…)** in the header lists the time kept for later, to edit (minutes and what was done), remove (each one's button at its row's right), and **Send … Entries** together; what sending said shows in the dialog. It shows this week's time per ticket and day in hours, with **Copy the Week** for a timesheet.
- **Away**: Away from the computer for 10 minutes (no key or pointer anywhere, as the system says), the timer pauses from when you left, and on your return asks whether to count the time away (**Count It**) or not (**Leave It Out**).
- **Branches**: A ticket you choose or time here is linked to the branch checked out. With **Move the timer with the branch** on, checking out a branch linked to another ticket moves the timer to that ticket, keeping the time so far with the day's entries.

<!-- tab: Branch Management -->

- **Switching Branches**: Locate the target branch in the Branches table and click **Switch**. Uncommitted changes must be stashed or committed first.
- **Creating Branches**: Click **New Branch** at the right of the Branches title to branch off the branch checked out, or **New** next to another branch to branch off it. Name it in the dialog and click **Create**; the new branch is checked out.
- **Merging**: Click **Merge** on a target branch, and confirm, to merge its changes into your currently active branch.
- **Deleting**: Click **Delete** to remove a local branch. This only cleans up your local environment and will **not** delete the branch from the remote repository. A branch with commits no other branch has asks again first, since deleting it loses them.

<!-- tab: Stashing & Reverting -->

- **Stashing**: Click **Stash** to temporarily save your uncommitted modifications and clean your working directory.
- **Pop Stash**: Click **Pop Stash** to restore the most recently stashed changes back into your working directory.
- **Revert All**: Click **Revert All**, and confirm, to permanently discard all uncommitted changes, modified tracked files, and untracked additions. Files you always leave out of commits, and other repositories inside this one, are kept.
- **Revert Single File**: Click **Revert** beside a changed file (or **Delete** beside a new one), and confirm, to discard that file's changes.
- **.gitignore files**: The **Ignore** tab edits the repo's `.gitignore` files, one pattern per line: choose one, change it, and **Save** it, or **Revert** to the text saved. **New .gitignore** opens a dialog to make one for a folder chosen from the repo's folders (or typed; empty for the top level), with **Create**. **Check a path** says whether git ignores a file or folder, chosen from the repo's files, ignored ones included, or typed, with **Check**.

<!-- tab: Authentication -->

- **Setting a PAT**: Enter your Personal Access Token in the **Auth** tab and click **Save Token** to enable remote operations (Push, Pull, Fetch). A token saved shows only its start and end. Set **Server** to the server it is for, such as `gitlab.example.com`; it is github.com when left empty. The token is only ever sent to that server, and only over https, so a repo whose remote names another server never receives it.
- **Scoping**: Under **Scope**, choose **Project Level** to apply the token only to the current project, or **Global Level** to use it across all Task Proxy projects.
- **Deleting a PAT**: Click **Delete Token** to remove the token saved at the scope chosen. It is off when that scope has none.

<!-- tab: AI -->

- **Write with AI**: With AI on for Git commit messages (Settings, **AI**), **Write with AI** under the message writes it from the files you include, following your instructions. Change it as you like before committing.
- **Review**: With AI on for code reviews, a **Review** tab sits beside Commit. Review the changes included for the next commit, or the entire project, and add what to look for this time. A large review is done in parts and joined into one report. It keeps going while you work on other pages or projects, and the tab shows it still working when you come back.
- **The report**: Kept with the project, through other pages, projects, and restarts, until you **Clear** it or review that repo again. Copy it, or **Save as Page** to keep it in the project's navigation under **Reviews**.

<!-- tab: Maintenance -->

- **What takes the room**: The **Maintenance** tab lists every file in the repository's history, largest first: its versions, their size together, the largest, and whether it was deleted since. **Read Again** reads it again.
- **Remove from History**: Tick files and click **Remove from History** to take them out of every commit of every local branch and tag, as if never added. They stay on disk, untracked (add them to `.gitignore`).
- **Start History Again**: Makes the branch checked out one commit holding its files now.
- **Compact Repository**: Lets go of what no branch or tag refers to any more, so the folder shrinks (it runs git's own `gc`, so git must be installed).
- **Force Push**: Sends every local branch and tag over origin's. Everyone else working on the repository must then clone it afresh, or reset to it.
- Each asks first, and needs every change committed. What each branch was is noted in `.git/taskproxy-rewrite.log`, so it can be put back (`git branch -f name <commit>`) until you compact.

<!-- /tabs -->
