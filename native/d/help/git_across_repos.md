<webui-tabs theme="info" transition-timing="200">
    <webui-button slot="tabs">Choosing Projects</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
            - **Opening it**: Click **Git Across Repos** in the Git Controller, or in Settings beside Your projects.
            - **All projects**: Every saved project.
            - **A group**: A saved group, such as Websites or Services. Type a name and click **Make Group**, then **Choose Projects** to tick the ones it holds. **Rename** and **Delete Group** change it in place; deleting a group keeps its projects saved.
            - **Picked**: The projects you tick under **Choose Projects**. **Make Group** saves the ones picked as a group.
            - **Which repo**: Each project is worked on in the repo its Git Controller has chosen, or its first repo when none is.
        </webui-page-segment>
    </webui-content>
    <webui-button slot="tabs">Actions</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
            - **Status**: The table shows each project's repo, branch, changed files, commits ahead and behind, and CI, each row filled in as it's read. Ahead and behind compare with the last fetch; **Fetch All** fetches every saved project's remotes first.
            - **Pull All** and **Push All**: Pull each project's branch from the branch it tracks, or push it to origin, with each project's own token.
            - **Check Out in Each**: Checks out the branch named in each project: its own branch when it has one, else origin's of that name, else a new branch from the one checked out. Uncommitted work is never overwritten; that project says so in its row.
            - **Commit**: Write the message, then **Review Changes** to list each project's changes. Untick a project or a file to leave it out, and click **Diff** beside a file to see what changed. **Commit in N Projects** commits through the commit queue, the same as the Git Controller, so each project's Run Before Commit script runs first with the values chosen in its Git Controller, in trusted projects only. A script with a value still to fill in says so in its project, which isn't committed.
            - **Pull Requests**: Opens a pull request in each project at once, from the branch checked out there, through a git hosting plugin that opens them, such as GitHub. Push the branches first. Type a **Title** and **Description**, or leave the title blank for each to use its own, from its one commit or its branch's name. **Merge into** is each repository's default branch when blank. Click **Open N Pull Requests**, then **Open Them** to confirm. Each opens with its own project's sign-in for the plugin, so set the plugin up in each project first. A branch that already has one open is named in its row, not opened again, and a branch that isn't pushed, or has nothing new, says so. Click a row, then **Open Pull Request** to see it in the browser.
            - **One at a time**: Click a project's row, then **New Pull Request** to open that project on its git hosting plugin's New pull request page, where its AI can write the description. **Open in Git Controller** opens the project's Git Controller.
        </webui-page-segment>
    </webui-content>
    <webui-button slot="tabs">Scripts & Running</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
            - **Scripts**: Run one of each project's own scripts by its path in the project, such as `PowerShell/Build.ps1`, or a command you type, in each project. Each runs in a terminal of its own project, so each one's output is kept apart in the Terminals panel. Projects run scripts only once trusted; a project that isn't says so in its row.
            - **Four at a time**: Four projects run at once, and the rest wait their turn. A failure in one stops none of the others, and each project's result shows in its row as it ends. Click a row to read the whole result.
            - **Cancel**: Stops the projects still waiting, and the scripts and commits running. A pull, push or checkout already going finishes.
        </webui-page-segment>
    </webui-content>
</webui-tabs>
