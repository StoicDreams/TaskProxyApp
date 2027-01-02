---
title: "Files Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Browsing -->

- **The tree**: Every file and folder in the project, folders first. Click a folder to open it, and a file to open it in a tab. The arrow keys move through the tree, Right and Left open and close folders, and Enter opens what is selected.
- **Ignored files**: Files and folders a `.gitignore` leaves out, such as build output and `node_modules`, are shown dimmed. Turn on **Hide ignored** to leave them out of the tree. A folder's files are only read when you open it, so a large ignored folder costs nothing until then.
- **Finding files**: Type in **Find files by name** to list the files whose names match, from anywhere in the project. `*` and `?` work as wildcards.
- **Searching every file**: **Search Every File** above the tree, or **{key:search.open}**, opens the title bar's Search with **All Files** on and the editor's selection to search for (**{key:search.open}** turns on **All Pages** too). There it can search only this file, the page, all pages, or pending changes instead, and **Search Across Projects** searches and replaces in many saved projects' files at once, in Git Across Repos.
- **Split views**: Drag a tab near the top, right, bottom or left of the file shown to split it that way, with that file in the new half; dropped in the middle of another pane, it moves to that pane's tabs. A tab's menu has **Split Right** and **Split Down** too, in a pane with more than one tab. Drag the edge between panes to size them. The pane you last used has focus: Find, Save and the editor's other tools work on its file, and the tree shows it. A file shows in one pane at a time: opening one that another pane holds shows it there and gives that pane focus. A pane closes with its last tab, and the panes are kept with the project.
- **Tabs**: Right-click a tab, or press **Shift+F10** on it, for **Close**, **Close Others**, **Close to the Left**, **Close to the Right** and **Close All**. Choosing a tab shows its file in the tree, opening its folders. Changes not saved are kept, and come back when the file opens again.
- **Changes**: Files changed since the last commit are marked **M** (changed), **A** (new), or **D** (deleted), and so are the folders holding them.
- **Refresh**: Above the tree, beside **New File** and **New Folder**, lists the open folders again and reads the open files again, for changes made outside Task Proxy. Both are also checked when you come back to the window. Open files are checked every second as well, so one changed by another program, or by an AI agent in Terminals, shows its new text by itself. **Refresh File**, above the file, checks it at once.

<!-- tab: Viewing & Editing -->

- **Text files** open in the editor, with line numbers and highlighting for the file's language, the C# in Razor files (`.razor`, `.cshtml`) included. Markdown, HTML, SVG, and Web UI icon files can also be shown drawn with **Preview**, the same as in the Git Controller. Click a box in a markdown file's task list in Preview to tick it in the file's text, then save the file as after any edit. Images, video, audio, and PDFs are shown as they are. A picture you can see through is shown on a checkerboard, so faint or dark parts can be seen. One sound or video plays at a time: with two panes showing them, the pane you use plays its own.
- **Editing**: **Tab** and **Shift+Tab** indent and outdent the selected lines, and **Enter** keeps the line's indent. A file's own tabs or spaces and line endings are kept. **{key:editor.undo}** undoes and **{key:editor.redo}** redoes, a word at a time.
- **Multiple cursors**: **Alt+Click** adds a cursor. **{key:editor.cursorAbove}** and **{key:editor.cursorBelow}** add one above or below. **{key:editor.addNextMatch}** selects the word, then adds the next match of it, and **{key:editor.selectAllMatches}** selects every match. **Alt+Shift+drag** selects the same columns on each line. What you type, delete, or paste goes to every cursor, and **Escape** goes back to one.
- **Folding**: The arrows in the margin fold and open a block. **{key:editor.fold}** folds the block at the cursor and **{key:editor.unfold}** opens it. **{key:editor.foldAll}** folds every block and **{key:editor.unfoldAll}** opens them all. A folded block opens when the cursor goes inside it. With a language pack's server running for the file, the blocks fold as the language means them (regions, comment blocks, lists of imports, long strings), asked for as the file opens and again once you pause editing; without one, they're found from brackets and indentation.
- **Find and replace**: **{key:files.find}** finds, with **Match Case**, **Whole Word** and **Pattern** (a regular expression); **Enter** or **{key:files.findNext}** goes to the next match and **Shift+Enter** or **{key:files.findPrevious}** the one before. **{key:files.replace}** also replaces, one match at a time or all at once (a pattern's `$1` fills in its groups). **{key:files.goToLine}** goes to a line, or `line:column`. **Escape** closes the bar.
- **Saving**: **Save** (above the file, at the right) or **{key:save}** saves the file shown. **Revert** drops your changes and shows the file as it is on disk.
- **Running scripts**: A PowerShell script (`.ps1`) gets an input for each parameter of its `param()` block, a switch for each `[switch]`, and the command it runs, which **Full path** shows from the project's folder or with the whole path, and **Copy Command** copies. **Run** runs it in the Terminals panel with those values. In a project not yet trusted, it asks first, with **Trust Project and Run**. With changes, it reads **Save and Run** and saves them first, since the saved file is what runs. Each script's values are kept with the project, and **Clear Params** clears them.
- **Write with AI**: Any text file can be written or changed with AI, once **Files** (or **Scripts**, for PowerShell scripts) is turned on in Settings under AI. Say what to change, and the answer replaces the file's text as a change you can check, undo with **{key:editor.undo}**, save, or revert.
- **Word wrap**: Long lines wrap to the editor's width. **{key:files.wordWrap}**, or **Word Wrap** beside the file's path above it, turns it off and on, for every open file.
- **Minimap**: In place of the scrollbar, each file shows a small picture of its code, with the part in view marked. Click it to go there, or drag the marked part to scroll. **Minimap** beside the file's path turns it off and on for every open file. A narrow editor shows the scrollbar. Every open file is highlighted to its end in the background (its first 50,000 lines), so its colors are there before you scroll or switch to it.
- **Code coverage**: Once the project's tests ran with coverage (the **Tests** page's **Coverage** tab), the line numbers of a covered file are coloured, in the gutter only (the code keeps its own background): **green** covered (the tests ran it, every branch on it taken), **orange** partly covered (some of its branches never ran), and **red** where a failing test failed in the tests' latest run, with or without coverage: the test's own line and the lines its failure names in the project's files (a Rust panic's `src/x.rs:12:5`, a .NET or Python stack line, a Vitest or Pester failure line). Red wins over the others and goes once the test passes. Lines no test ran, and lines with nothing to measure (comments, declarations, code the run didn't build), keep the gutter as it is. **Show Coverage**'s tooltip says the same. The tones are see-through, so the numbers read on them. **Show Coverage** beside the file's path (or **Show Coverage in Files** on the Coverage tab) turns them off and on, for every file; they're on to begin with. As you edit, the colours move with the lines you add or remove, and a line you change loses its colour, since the run didn't see it so. A file saved with changes since the run shows no coverage colours until the tests run with coverage again.
- **Unsaved changes** are marked with a dot on the file's tab and in the tree. They are kept with the project, even when you leave the page, close the tab, open another project, or restart Task Proxy, until you save or revert them. A save, new file, rename or delete asked in one project that hasn't been done when another opens isn't done in that one: it says another project was opened first.
- **Changed on disk**: If a file changed outside Task Proxy after you began changing it, saving says so, with **Reload** to show it as it is on disk now, or **Overwrite** to save yours over it. The same choice shows as soon as Task Proxy sees the change. A file with no changes of yours is shown as it is now, with your place in it kept.
- **Large files**: Text files of 5 MB or more are shown read-only. Files over 20 MB say they're too large to show as text.

<!-- tab: Language Support -->

- **Language packs**: Install a language's pack from the **Languages** tab of the **Plugins** tool. Each pack shows whether its language server is installed, and runs the steps that install it in the Terminals panel. Packs are signed, and Task Proxy never installs a server by itself.
- **Trust**: A language server reads the project and can run its code, so it only starts in a project you trust. The editor offers **Trust and Start** in one you don't yet. When the language's server isn't installed, or fails to start, **Open Languages** opens the Languages tab.
- **As you type**: Suggestions show after a `.` and as you type a name. **{key:editor.complete}** asks for them, the arrows choose, and **Enter** or **Tab** puts one in. A call's parameters show as you type it.
- **Errors and warnings** are underlined, marked beside the scrollbar, and listed under **Problems**, below the file. Point at one to read it, along with what the language server says about the code there. **Fix** beside a problem makes the language server's own fix for it (Biome's, ESLint's or rust-analyzer's quick fixes, say), shown only where the server has one: point at it to see what it does. **Fix All** beside a file's name makes every fix the server can make in that file at once, where it offers that. **Fix with AI** opens a problem's file and writes it with AI, asked to fix only that problem and change nothing else; **Fix All with AI** beside a file's name asks it to fix all of that file's problems. Every fix goes into the file unsaved, for you to check and save.
- **Going places**: **{key:files.definition}** goes to the definition, in this file or another, and **{key:files.back}** goes back, **{key:files.forward}** forward. **{key:files.references}** lists the references, to open each. **{key:files.goToSymbol}** lists what the file defines, even without a language pack.
- **Changing code**: **{key:files.renameSymbol}** (or **Rename Symbol**) renames a symbol everywhere: other files open in tabs with the changes, to review and save. **{key:files.format}** formats the file. Both need the language's pack. When a file changes while the language server works out a rename or formatting, nothing is changed, and it says so, to do again.
- **Right-click** in the editor for all of these, and **Cut**, **Copy**, and **Paste**. **Go to Definition**, **Find References** and **Rename Symbol** also show as buttons beside the language server's name while it runs and offers them.

<!-- tab: Files & Folders -->

- **New File** and **New Folder** make one in the selected folder. Type its name in the dialog and press Enter or **Create**, or Escape or **Cancel** to cancel. **Rename** and **Delete** ask in a dialog too; a deleted entry goes to the system's trash. A name with `/` in it makes the folders it names too.
- **Right-click** a file or folder for **New File**, **New Folder**, **Rename**, **Delete**, **Copy File**, **Copy Path**, **Reveal in File Manager**, **Open Terminal Here**, which opens a terminal in that folder in the Terminals panel, and **Open in VS Code**, which opens the project there at that file. **F2** renames and **Delete** deletes what is selected.
- **Sharing a file with another app**: Drag a file or folder from the tree, or a picture from its Preview, out of Task Proxy's window and drop it in a chat, an email or a folder: the other app gets a copy. If the other app's window is over Task Proxy's, drag to the edge of Task Proxy's window first, then to the other app. Or choose **Copy File** (**Copy Folder** for a folder) from its menu, its tab's menu or its picture's menu, and paste it there. The file goes as it is saved, without changes you haven't saved yet. A remote browser has neither, as the files are on the other computer.
- **Convert to Proxy Terminal**: Right-click a PowerShell script (`.ps1`) for **Convert to Proxy Terminal**, which translates it to Proxy Terminal's own language and saves it beside it as `name.proxsh`, chosen in the tree. Its first line, `# proxsh: powershell`, makes it run with PowerShell's behaviors (True and False in capitals, hashtable keys in any case, exit code 0 unless it calls `exit`, and the like), so it does what the `.ps1` did, with Proxy Terminal's [differences from PowerShell](https://www.stoicdreams.com/products/proxy-terminal/powershell). When a `name.proxsh` is there already, it asks before replacing it. A script that can't be translated yet says why, with each problem's line, above the tree, and nothing is written.
- **Moving**: Drag a file or folder onto a folder to move it there. Its open tab and unsaved changes move with it.
- **Deleting** asks first, then moves the file or folder to your computer's trash, so it can be restored from there.
- Task Proxy never changes anything inside a `.git` folder, and never reaches outside the project, even through a link.

<!-- tab: Terminals -->

- **Accessing Terminals**: Open **Tools** at the right of the header, then **Terminals**, to see the scripts running and those that ran.
- **Process Control**: Choose a script from the **Script** list to view its output. Click **Stop** to stop it the way Ctrl+C does in a terminal. If it is still running a few seconds later, it is forced to end. **Kill All** asks first, then ends every running script straight away.
- **Output**: **Select All** copies all of the terminal's output, and **Clear Output** empties it. **View** shows the script and the terminal side by side, or one at a time. **Remove** takes a finished page script off the list, and **Remove Finished Page Scripts** takes them all.
- **Writing Scripts**: Under **Script Content:**, write or change a saved script and **Run** it (the last button), which saves your changes first. **Save** keeps the changes, **Save As** asks for a name and saves it as a new file (never over one of that name), **Reset** puts it back as saved, and **Clear Params** clears its parameters' values. The bar over the script names what runs it: **PowerShell**, **Windows PowerShell** or **Proxy Terminal**. A run with no script file of its own, such as a commit's **Before Commit**, shows what it ran, to read and copy only. **Run on** chooses to run it on another of your computers connected with the same project. If the script's file changed since it was shown (a pull, an editor), saving or running doesn't write over it: an alert says so, with **Reload** (asked first, dropping your changes) and **Save Anyway**.
- **A Real Terminal**: Scripts run in a terminal, so colors, progress bars, and redrawn output look the way they do in your own terminal.
- **Answering Prompts**: When a script asks a question, such as `Read-Host` or a "Continue? [Y/N]" prompt, click the terminal and type your answer. Ctrl+C copies selected text, and otherwise stops the script.
- **Queue**: With **Queue** on (above the script), a script run from Terminals, Files or Parts while another runs in the project waits for it to end. **Separate Window** runs scripts in a terminal window of their own.
- **Filtering**: **Live**, **Saved**, **Page**, **Running**, **All Running** and **Finished** filter the scripts listed: the live terminal for commands typed in it, the project's saved scripts, the scripts run from the project's pages, those running in this project or any, and those that ended.
- **Nothing to Install**: Task Proxy runs scripts itself with Proxy Terminal, which is built into it, so no terminal or PowerShell needs installing. When PowerShell 7 is installed, scripts run with that unless **Run PowerShell Scripts With** in Settings says otherwise. A script that uses something Proxy Terminal can't translate says what and on which line; on Windows, the Windows PowerShell that comes with it runs that script instead.

<!-- tab: Scripts That Open Terminals -->

A script that starts other scripts, such as one that launches a dev server for each site, can open them as terminals in the **Terminals** panel instead of terminal windows of their own. You can watch, answer, and stop each one there.

Every script Task Proxy runs gets the `TaskProxy` PowerShell module, with two commands:

- **`Start-TaskProxyTerminal`** opens a terminal in the Terminals panel that runs a command. It returns once the command has started, and the terminal keeps running after your script ends.
- **`Test-TaskProxy`** says whether the script was started by Task Proxy.

| Parameter | What it does |
|---|---|
| `-Name` | The terminal's name in the Terminals panel. Required. |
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

<!-- /tabs -->
