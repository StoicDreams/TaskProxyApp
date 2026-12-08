<webui-tabs theme="info" transition-timing="200">
    <webui-button slot="tabs">Nav Manager</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **Organizing Pages**: Click **Add Page** to create a new custom page layout, or **Add Folder** to organize your pages hierarchically. You can also right-click a page or folder in the navigation to add, rename, move or delete pages there, or use **New Page** at the bottom of the navigation.
        - **Editing Navigation**: Select a page or folder in the preview list to rename it or change its icon using the integrated Icon Search component.
        - **Reordering**: Drag and drop items in the navigation list to reorder them or nest pages inside folders. From the keyboard, select a page with Tab and press {key:list.moveUp} or {key:list.moveDown} to move it.
        - **Deleting Pages**: **Delete** on a page asks whether to remove only its link, or to delete the page too. A page deleted has its file moved to the system's trash when you save.
        - **Committing Changes**: Click **Save** or press {key:save} to apply the new navigation structure, or **Cancel** to revert any unsaved drag-and-drop operations.
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">Page Editor</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        - **Segments**: Custom pages are made of segments. Click **Add** to add one.
        - **Live Editing**: Click the pencil icon on a segment to enter edit mode. Choose its type at the top: **segment** for text, a heading from **h1** to **h6**, or **line break**. A segment can hold standard markdown and Web UI components.
        - **Deleting**: Click **Delete** while editing a segment to remove it. **Undo Delete** above the page puts it back where it was, and **Revert** in the top bar brings it back until the page is saved.
        - **Page Layout**: Content that is not a heading or line break is kept in a segment. When a page opens, any loose content is wrapped in a segment that runs until the next heading, line break, or segment.
        - **Variables**: `{NAME}` placeholders show the values of your Page, Project or Global variables when the page is drawn, and scripts on the page get them too.
        - **Writing Help**: Open the help bubble on any page for a guide to markdown, page scripts, variables, and the Web UI components a page can use.
        - **Reordering & Saving**: Drag a segment by its pencil to reorder content, use **Move Up** and **Move Down** in a segment's editor, or focus a segment's edit button and press {key:list.moveUp} or {key:list.moveDown}. Press {key:save} or click **Save** in the top or bottom toolbar to commit the full page layout.
        - **Pictures & Videos**: Paste a picture into a segment's editor, or drop files onto a segment. They are kept in `.taskproxy/media` and shown in the page.
        </webui-page-segment>
    </webui-content>
</webui-tabs>
