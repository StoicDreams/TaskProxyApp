<webui-tabs theme="info" transition-timing="200">
    <webui-button slot="tabs">Browsing</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
            - **The tree**: Every file and folder in the project, folders first. Click a folder to open it, and a file to open it in a tab. The arrow keys move through the tree, Right and Left open and close folders, and Enter opens what is selected.
            - **Ignored files**: Files and folders a `.gitignore` leaves out, such as build output and `node_modules`, are shown dimmed. Turn on **Hide ignored** to leave them out of the tree. A folder's files are only read when you open it, so a large ignored folder costs nothing until then.
            - **Finding files**: Type in **Find files by name** to list the files whose names match, from anywhere in the project. `*` and `?` work as wildcards.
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
</webui-tabs>
