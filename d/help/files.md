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
            - **Editing**: **Tab** and **Shift+Tab** indent and outdent the selected lines, and **Enter** keeps the line's indent. A file's own tabs or spaces and line endings are kept.
            - **Find and replace**: **Ctrl+F** finds, with **Aa** to match case and **.\*** for a regular expression. **Ctrl+H** also replaces, one match at a time or all at once. **Ctrl+G** goes to a line.
            - **Saving**: **Save** or **Ctrl+S** saves the file shown. **Revert** drops your changes and shows the file as it is on disk.
            - **Unsaved changes** are marked with a dot on the file's tab and in the tree. They are kept with the project, even when you leave the page, close the tab, or restart Task Proxy, until you save or revert them.
            - **Changed on disk**: If a file changed outside Task Proxy after you began changing it, saving asks before it replaces it. A file with no changes of yours is shown as it is now.
            - **Large files**: Text files of 5 MB or more are shown read-only. Files over 20 MB are shown as files rather than text.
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
