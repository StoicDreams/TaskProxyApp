---
title: "Documentation & Navigation Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: The Navigation -->

- **Docked**: The navigation shows down the window's side, with the project picker, the project's pages, its screens' buttons and the Task Proxy logo. At its bottom, the first button moves it to the window's other side, the second hides it, and the last closes it.
- **Each project's Git status**: The project picker marks each project with its files changed and its commits behind and ahead. A commit, push, pull or fetch, made here or in any other program, shows within about a second, and an edited file within a few.
- **Hidden**: While the navigation isn't showing, the Task Proxy logo sits in the favorites bar's corner on the navigation's side, with the project picker beside it. Click the logo for the start menu: the same pages and screens in a panel sized to them, opening on that side. Going anywhere from it, pressing Escape, or clicking anywhere else closes it. A page's last lines scroll up clear of the logo.
- **Its side**: **Set navigation to right** (or left), in the navigation or the start menu, moves the navigation, the logo, the project picker and the start menu to that side.
- **Docking it again**: The start menu's top has the same controls. **Dock navigation** shows the navigation down the window's side again.

<!-- tab: Nav Manager -->

- **Opening it**: Choose **Manage Navigation** from a page's **Page** menu, or from the right-click menu of any page or folder in the navigation.
- **Organizing Pages**: Click **Add Page** at the top right to add a link to a new page, or **Add Folder** to add a folder to hold pages. Both go at the end of the list, chosen, ready to name at the right.
- **From the navigation**: Right-click a page in the navigation for **Open**, **New Page After**, **Rename Page**, **Move Up**, **Move Down** and **Delete Page**, or a folder for **New Page in Folder** and **Rename Folder**. A page's **Page** menu, in its top bar, has **New Page**, **Rename Page** and **Delete Page** too. These are saved at once.
- **Editing Navigation**: Click a page or folder in the list to change its **Name**, or its icon by searching the icons below it.
- **Reordering**: Drag an item in the list to move it. While you drag, dashed boxes show where it can land: before or after a folder, at a folder's start or end, or at the end of the navigation. Dropped on the bottom half of a folder, it goes first in that folder. From the keyboard, select an item with Tab and press {key:list.moveUp} or {key:list.moveDown} to move it.
- **Deleting**: Choose an item and click **Delete** at the bottom of its details. It asks first: a folder goes with everything in it (their pages' files are kept), and a page asks whether to **Remove Link Only**, or **Delete Page** too, which moves its file to the system's trash when you save.
- **Saving Changes**: While there are changes, a warning says so. Click **Save** (top right) or press {key:save} to keep the new navigation, or **Revert** to undo every change since the last save.

<!-- tab: Page Editor -->

- **Segments**: Pages are made of segments. **Add** in the top bar adds one at the start of the page, and **Add** in the bottom bar one at the end.
- **Editing**: Click the pencil beside a segment to edit it, and again to stop. Choose its type at the top: **Segment** for text, a heading from **H1** to **H6**, or **Line Break**. A segment holds markdown, edited beside its preview (**View**: **Both**, **Markdown** or **Preview**); see the page guide in the help bubble for what it can show.
- **The editor's bar**: **Move Up**, **Move Down**, **Add Below**, **Duplicate**, **Split** (in two at the caret), **Merge Down** (joins the next segment into this one) and **Delete**. Right-click the pencil for the same, with **Add Above**, without opening the editor.
- **Undoing**: While a segment is edited, the button under its pencil puts that segment back as it is saved. **Undo Delete** above the page brings back a deleted segment where it was. **Revert** in the top bar asks, then discards every unsaved change to the page.
- **Page Layout**: Content that is not a heading or line break is kept in a segment. When a page opens, any loose content is wrapped in a segment that runs until the next heading, line break, or segment.
- **Variables**: `{NAME}` placeholders show the values of your Page, Project or Global variables when the page is drawn, and scripts on the page get them too.
- **Writing Help**: Open the help bubble on any page for a guide to markdown, page scripts, variables, and everything else a page can show.
- **Reordering & Saving**: Drag a segment by its pencil to move it, use **Move Up** and **Move Down**, or focus a segment's pencil and press {key:list.moveUp} or {key:list.moveDown}. Press {key:save} or click **Save** in the top or bottom bar to save the page.
- **Pictures & Videos**: Paste a picture into a segment's editor, or drop files onto a segment. They are kept in `.taskproxy/media` and shown in the page.

<!-- tab: Pages Side by Side -->

- **Splitting the page area**: Drag a page, a plugin's page or a screen from the navigation onto the page area: near a pane's edge it opens in a new pane on that side, in a pane's middle in a new tab there. A page's right-click menu in the navigation has **Open in a New Tab** and **Open to the Side** too.
- **Tabs and focus**: Each pane shows its tabs while there's more than one pane or tab. The pane last clicked has focus: the window's title is its page's, and links in the navigation open in it: in a new tab once the page area is split, in place of its page while it isn't. A page already open in a tab is shown there rather than opened twice.
- **Kept per project**: The panes and their tabs come back when the project opens again on this computer. See the page help for dragging tabs, sizing panes and closing them.

<!-- /tabs -->
