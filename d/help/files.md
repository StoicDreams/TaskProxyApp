<webui-tabs theme="info" transition-timing="200">
    <webui-button slot="tabs">Browsing</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
            - **The tree**: Every file and folder in the project, folders first. Click a folder to open it, and a file to open it in a tab. The arrow keys move through the tree, Right and Left open and close folders, and Enter opens what is selected.
            - **Ignored files**: Files and folders a `.gitignore` leaves out, such as build output and `node_modules`, are shown dimmed. Turn on **Hide ignored** to leave them out of the tree. A folder's files are only read when you open it, so a large ignored folder costs nothing until then.
            - **Finding files**: Type in **Find files by name** to list the files whose names match, from anywhere in the project. `*` and `?` work as wildcards.
            - **Searching every file**: **Search** above the tree, or **Ctrl+Shift+F**, searches the text of every file in the project, leaving out what `.gitignore` leaves out. **Aa** matches case, **ab** whole words, and **.*** reads it as a regular expression. Matches are listed by file, and clicking one opens the file there. Text selected in the editor is searched for when Search opens.
            - **Tabs**: Right-click a tab, or press **Shift+F10** on it, to close it, the others, those to its left or right, or all of them. Changes not saved are kept, and come back when the file opens again.
            - **Changes**: Files changed since the last commit are marked **M** (changed), **A** (new), or **D** (deleted), and so are the folders holding them.
            - **Refresh**: Lists the open folders again, for changes made outside Task Proxy. They are also checked when you come back to the window.
        </webui-page-segment>
    </webui-content>
    <webui-button slot="tabs">Viewing & Editing</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
            - **Text files** open in the editor, with line numbers and highlighting for the file's language. Markdown, HTML, SVG, and Web UI icon files can also be shown drawn with **Preview**, the same as in the Git Controller. Images, video, audio, and PDFs are shown as they are.
            - **Editing**: **Tab** and **Shift+Tab** indent and outdent the selected lines, and **Enter** keeps the line's indent. A file's own tabs or spaces and line endings are kept. **Ctrl+Z** undoes and **Ctrl+Y** redoes, a word at a time.
            - **Multiple cursors**: **Alt+Click** adds a cursor. **Ctrl+Alt+Up** and **Ctrl+Alt+Down** add one above or below. **Ctrl+D** selects the word, then adds the next match of it, and **Ctrl+Shift+L** selects every match. **Alt+Shift+drag** selects the same columns on each line. What you type, delete, or paste goes to every cursor, and **Escape** goes back to one.
            - **Folding**: The arrows in the margin fold and open a block. **Ctrl+Shift+[** folds the block at the cursor and **Ctrl+Shift+]** opens it. **Ctrl+K Ctrl+0** folds every block and **Ctrl+K Ctrl+J** opens them all. A folded block opens when the cursor goes inside it.
            - **Find and replace**: **Ctrl+F** finds, with **Aa** to match case and **.\*** for a regular expression. **Ctrl+H** also replaces, one match at a time or all at once. **Ctrl+G** goes to a line.
            - **Saving**: **Save** or **Ctrl+S** saves the file shown. **Revert** drops your changes and shows the file as it is on disk.
            - **Running scripts**: A PowerShell script (`.ps1`) gets an input for each parameter of its `param()` block, a switch for each `[switch]`, and the command it runs, which **Full path** shows from the project's folder or with the whole path, and **Copy Command** copies. **Run** runs it in the Terminal Manager with those values. With changes, it reads **Save and Run** and saves them first, since the saved file is what runs. Each script's values are kept with the project, and **Clear Params** clears them.
            - **Write with AI**: Any text file can be written or changed with AI, once **Files** (or **Scripts**, for PowerShell scripts) is turned on in Settings under AI. Say what to change, and the answer replaces the file's text as a change you can check, undo with **Ctrl+Z**, save, or revert.
            - **Word wrap**: Long lines wrap to the editor's width. **Alt+Z** or **Word Wrap** in the editor's status bar turns it off and on, for every open file.
            - **Unsaved changes** are marked with a dot on the file's tab and in the tree. They are kept with the project, even when you leave the page, close the tab, or restart Task Proxy, until you save or revert them.
            - **Changed on disk**: If a file changed outside Task Proxy after you began changing it, saving asks before it replaces it. A file with no changes of yours is shown as it is now.
            - **Large files**: Text files of 5 MB or more are shown read-only. Files over 20 MB are shown as files rather than text.
        </webui-page-segment>
    </webui-content>
    <webui-button slot="tabs">Language Support</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
            - **Language packs**: Install a language's pack from the **Languages** tab of the **Plugins** tool. Each pack shows whether its language server is installed, and runs the steps that install it in the Terminals panel. Packs are signed, and Task Proxy never installs a server by itself.
            - **Trust**: A language server reads the project and can run its code, so it only starts in a project you trust. The editor offers **Trust and Start** in one you don't yet.
            - **As you type**: Suggestions show after a `.` and as you type a name. **Ctrl+Space** asks for them, the arrows choose, and **Enter** or **Tab** puts one in. A call's parameters show as you type it.
            - **Errors and warnings** are underlined, marked beside the scrollbar, and listed under **Problems**. Point at one to read it, along with what the language server says about the code there.
            - **Going places**: **F12** goes to the definition, in this file or another, and **Alt+Left** goes back, **Alt+Right** forward. **Shift+F12** lists the references, to open each. **Ctrl+Shift+O** lists what the file defines, even without a language pack.
            - **Changing code**: **F2** renames a symbol everywhere: other files open in tabs with the changes, to review and save. **Shift+Alt+F** formats the file.
            - **Right-click** in the editor for all of these, and **Cut**, **Copy**, and **Paste**.
        </webui-page-segment>
    </webui-content>
    <webui-button slot="tabs">Files & Folders</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
            - **New File** and **New Folder** make one in the selected folder. Type its name and press Enter, or Escape to cancel. A name with `/` in it makes the folders it names too.
            - **Right-click** a file or folder for **Rename**, **Delete**, **Copy Path**, **Reveal in File Manager**, and **Open Terminal Here**, which opens a terminal in that folder in the Terminals panel. **F2** renames and **Delete** deletes what is selected.
            - **Moving**: Drag a file or folder onto a folder to move it there. Its open tab and unsaved changes move with it.
            - **Deleting** asks first, then moves the file or folder to your computer's trash, so it can be restored from there.
            - Task Proxy never changes anything inside a `.git` folder, and never reaches outside the project, even through a link.
        </webui-page-segment>
    </webui-content>
    <webui-button slot="tabs">Terminal Manager</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **Accessing Terminals**: Click the pager icon (Terminal Manager) in the top-right header to view live and historical terminal outputs.
        - **Process Control**: Select a running script from the dropdown to view its live output. Click **Stop** to stop it the way Ctrl+C does in a terminal. If it is still running a few seconds later, it is forced to end. **Kill All** ends every running script straight away.
        - **A Real Terminal**: Scripts run in a terminal, so colors, progress bars, and redrawn output look the way they do in your own terminal.
        - **Answering Prompts**: When a script asks a question, such as `Read-Host` or a "Continue? [Y/N]" prompt, click the terminal and type your answer. Ctrl+C copies selected text, and otherwise stops the script.
        - **Queue Management**: Scripts that are executed while another terminal is already running will be automatically queued and executed sequentially.
        - **Filtering**: Use the **Page** and **All** toggles to filter the terminal dropdown list between scripts triggered from the current page vs. all historical scripts.
        - **PowerShell Requirement**: Task Proxy requires PowerShell to execute scripts. If PowerShell is not detected, the Terminal Manager will prompt you with automatic or manual installation instructions.
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">Scripts That Open Terminals</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        A script that starts other scripts, such as one that launches a dev server for each site, can open them as terminals in the **Terminal Manager** instead of terminal windows of their own. You can watch, answer, and stop each one there.

        Every script Task Proxy runs gets the `TaskProxy` PowerShell module, with two commands:

        - **`Start-TaskProxyTerminal`** opens a terminal in the Terminal Manager that runs a command. It returns once the command has started, and the terminal keeps running after your script ends.
        - **`Test-TaskProxy`** says whether the script was started by Task Proxy.

        | Parameter | What it does |
        |---|---|
        | `-Name` | The terminal's name in the Terminal Manager. Required. |
        | `-Command` | The PowerShell to run, as you would pass to `pwsh -Command`. Required. |
        | `-WorkingDirectory` | The folder the command starts in. Defaults to the script's current folder. |
        | `-Replace` | Stops what is still running in a terminal of that name and waits for it to end first. Without it, the call fails while that terminal runs. |

        The terminal opens in the same project as the script that opened it.

        **Open a terminal.** Use this in a script only Task Proxy runs.

        ```pwsh:Open a terminal
        Start-TaskProxyTerminal -Name 'api' -Command "& './scripts/run-api.ps1'"
        ```

        **Open a terminal in Task Proxy, and a window anywhere else.** Scripts run outside Task Proxy, such as by teammates who don't use it, don't have the module, so check for it.

        ```pwsh:Works in and out of Task Proxy
        $command = "& './scripts/run-api.ps1'"
        if (Get-Command Start-TaskProxyTerminal -ErrorAction SilentlyContinue) {
            Start-TaskProxyTerminal -Name 'api' -Command $command -Replace
        }
        else {
            Start-Process pwsh -ArgumentList '-NoExit', '-Command', $command
        }
        ```

        **Restart several servers.** `-Replace` stops each one still running from the last time, so running the script again restarts them on free ports.

        ```pwsh:Restart several servers
        $sites = @('web', 'admin', 'api')
        foreach ($site in $sites) {
            Start-TaskProxyTerminal -Name $site -Command "& './run-$site.ps1' -Watch" -WorkingDirectory "$PSScriptRoot/sites/$site" -Replace
        }
        ```

        **Carry on when one fails to open.** The command throws an error that says why, such as a terminal of that name still running.

        ```pwsh:Handle errors
        try {
            Start-TaskProxyTerminal -Name 'worker' -Command 'dotnet run --project ./Worker' | Out-Null
        }
        catch {
            Write-Host "Could not open the worker: $($_.Exception.Message)" -ForegroundColor Red
        }
        ```

        To leave a teammate's script unchanged, write a script of your own that does what theirs does, opening its terminals with `Start-TaskProxyTerminal`, and run yours from Task Proxy.
        </webui-page-segment>
    </webui-content>
</webui-tabs>
