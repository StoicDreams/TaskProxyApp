<webui-tabs theme="info" transition-timing="200">
    <webui-button slot="tabs">Editing Pages</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        A page is a list of segments. Each one is a heading, a line break, or a **segment** of markdown, and the page is saved to `.taskproxy/pages` so it is committed with your project.

        - **Edit**: Click the pencil beside a segment. The editor opens on the left and the result updates on the right as you type.
        - **Type**: Choose **segment**, a heading from **h1** to **h6**, or **line break** with the switch at the top. Text carries over when you change the type.
        - **Revert**: Click the arrow below the pencil to put the segment back as the page is saved and close the editor. It is only on while the segment has changes, which a mark beside the segment shows.
        - **Delete**: Click **Delete** in the editor. **Undo Delete** above the page puts it back where it was, and **Revert** in the top bar brings it back until the page is saved.
        - **Add**: Click **Add** in the top bar to add a segment at the top, or in the bottom bar to add one at the end. **Add Below** in a segment's editor adds one right after it. A new segment opens ready to type in.
        - **Move**: Click **Move Up** or **Move Down** in a segment's editor, drag a segment by its pencil, or focus the pencil and press {key:list.moveUp} or {key:list.moveDown}.
        - **Duplicate, Split and Merge**: **Duplicate** adds a copy after the segment. **Split** cuts it in two where the caret is. **Merge Down** joins the next segment into it.
        - **Segment menu**: Right-click a segment's pencil to add a segment above or below it, duplicate, move, merge or delete it without opening its editor.
        - **Title**: Click the page title at the top of the window to change the title and subtitle.
        - **Save**: Press {key:save}, or click **Save** in the top or bottom bar. It is only on while the page has changes. Closing a segment's editor does not save the page.
        - **Unsaved changes**: Changes are kept until you save or revert them, even when you leave the page or close Task Proxy. Following a link away asks whether to save them first. **Revert** beside **Save** discards them all.
        - **Write with AI**: With AI on for pages (Settings, **AI**), **Write with AI** in the top bar rewrites the whole page from what you ask, and the one in a segment's editor writes that segment. Check the draft, then save or revert it.
        - **Export**: Choose **Export** in the top bar to save the page as a file, or copy it, as a PDF, a web page (HTML), Markdown without Task Proxy's components, the page's own Web UI Markdown file, or plain text. A copied PDF pastes as a file; copied HTML pastes formatted. Variables are exported as their `{NAME}`, never their values.

        **Pictures and videos**

        - **Paste**: Copy a picture (a screenshot, or Copy Image in a browser) and press Ctrl+V (Cmd+V on a Mac) in a segment's editor. Files copied in a file manager paste the same way when it copies no text with them.
        - **Drop**: Drag pictures, videos or other files from your file manager onto a segment. Dropped below every segment, they go into a new segment at the end.
        - **Where they go**: Each file is copied into the project's `.taskproxy/media` folder, so it is committed with the page, under a safe name that never replaces another file. The segment gets `![name](../media/name.png)` where the caret is, or at its end: addresses are from the page's own file in `.taskproxy/pages`, so the page shows them in a repository too.
        - **In the page**: A picture on a line of its own shows in the page. A video shows a play button and plays in the page: WebM, Matroska, MP4, MOV and IVF videos in VP8, VP9 or AV1, and H.264 or HEVC through the computer's own decoders (on Linux, FFmpeg's, so `ffmpeg` installed), with their sound. Other videos say so, with **Open in Files**. Other files become links. Click a picture to open it larger, or right-click it to copy it.
        - **From the web**: `![name](https://...)` on a line of its own shows a picture, or plays a video, from a web address (https only, pictures up to 10 MB and videos up to 200 MB, kept in Task Proxy's data folder so they download once). Loading one tells its server your computer's address, so a project not trusted shows the address with **Load from the Web** instead; trusted projects load them. **Show Web Pictures** and **Hide Web Pictures** in the **Page** menu switch it for the project.
        - **Size and posters**: Settings after the address set a picture's or video's largest width, and the picture a video shows until it plays: `![Chart](chart.png "width: 960")`, `![Demo](demo.mp4 "poster: demo.jpg")`. Without a poster, a picture of the same name ending `.jpg` beside the video is used when there is one.
        - **Galleries**: Pictures and videos on lines next to each other, with no blank line between them, show as a gallery of thumbnails 200 points wide (or each one's `width`), each opened larger when clicked.

        **Pages**

        - **New Page**: Choose **New Page** from the **Page** menu in the top bar to add a page after this one, click **New Page** at the bottom of the navigation to add one at the end, or right-click a page or folder in the navigation.
        - **Rename and delete**: The **Page** menu and a page's right-click menu in the navigation rename the page (its link and its title) or delete it. A deleted page's file goes to the system's trash, where it can be restored.
        - **Move**: Right-click a page or folder in the navigation and choose **Move Up** or **Move Down**, or choose **Manage Navigation** to drag pages into and out of folders.

        Content that is not a heading or line break is kept in a segment. When a page opens, any loose content is wrapped in a segment that runs until the next heading, line break, or segment.
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">Markdown</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        Segments are written in markdown. Each line shows as a line of its own, as Web UI's pages show them; leave a blank line between paragraphs, lists, tables and code blocks.

        | Write | To get |
        | --- | --- |
        | `**bold**` or `__bold__` | **bold** |
        | `*italic*` or `_italic_` | *italic* |
        | `***both***` | ***both*** |
        | `~~struck out~~` | ~~struck out~~ |
        | `` `code` `` | `code` |
        | `[Task Proxy](https://www.taskproxy.com)` | [Task Proxy](https://www.taskproxy.com) |
        | `<https://www.taskproxy.com>` | <https://www.taskproxy.com> |
        | `:rocket:` | :rocket: (an emoji, by name) |
        | `\*not italic\*` | \*not italic\* |
        | `line<br>break` | line<br>break |

        **Headings** start with one to six `#` and a space (the smallest shown here, so this help keeps its outline).

        ```md:Headings
        # Page heading
        ## Section
        ### Subsection
        ```

        Shows as:

        ### Subsection

        **Lists** start with `-`, `*` or `+` for bullets, or a number and a period. Indent an item two spaces to nest it. `[ ]` and `[x]` after the bullet make a task, shown as a box.

        ```md:Lists
        - Install the tools
          - Node.js
          - PowerShell
        - [x] Clone the repo
        - [ ] Build it

        1. Build
        2. Test
        3. Release
        ```

        Shows as:

        - Install the tools
          - Node.js
          - PowerShell
        - [x] Clone the repo
        - [ ] Build it

        1. Build
        2. Test
        3. Release

        **Quotes** start with `>`. A line of `---`, `***` or `___` draws a line across the segment.

        ```md:Quotes and lines
        > Commit early, commit often.

        ---
        ```

        Shows as:

        > Commit early, commit often.

        ---

        **Callouts** are quotes whose first line is `[!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]` or `[!CAUTION]`, as GitHub shows them.

        ```md:Callouts
        > [!WARNING]
        > Pushing to main releases.
        ```

        Shows as:

        > [!WARNING]
        > Pushing to main releases.

        **Tables** use `|` between cells, with a line of dashes under the header. A colon in that line aligns its column: `:---` left, `:---:` centred, `---:` right.

        ```md:Tables
        | Environment | Url | Servers |
        | --- | --- | ---: |
        | Dev | https://dev.example.com | 1 |
        | Prod | https://example.com | 4 |
        ```

        Shows as:

        | Environment | Url | Servers |
        | --- | --- | ---: |
        | Dev | https://dev.example.com | 1 |
        | Prod | https://example.com | 4 |

        **Code blocks** start and end with three backticks (or `~~~`). Name the language after the opening backticks to color the code, and add a colon and a title to name the block. Every code block has a copy button; PowerShell blocks run (see **Scripts & Variables**).

        ````md:Code blocks
        ```json:appsettings.json
        { "logging": "debug" }
        ```
        ````

        Shows as:

        ```json:appsettings.json
        { "logging": "debug" }
        ```

        **Pictures and videos** on a line of their own show in the page: `![Chart](../media/chart.png)`. See **Editing Pages** for pasting, sizes, posters and galleries. A picture inside a sentence shows its name.

        **Comments** (`<!-- like this -->`) don't show, and other HTML tags show only the text inside them (see **HTML & Components**).

        **Tabs** show parts of a segment one at a time. Each tab starts with a `<!-- tab: Name -->` line, between `<!-- tabs -->` and `<!-- /tabs -->` (`<!-- tabs: side -->` puts the tabs down the side). A tab with `(os: windows)`, `(os: macos)` or `(os: linux)` after its name opens on that computer, and the tab you choose is kept for the page. Code in a tab runs as any other.

        Tabs, inputs and included files show in pages, so their examples here are code only.

        ```md:Tabs
        <!-- tabs -->
        <!-- tab: Windows (os: windows) -->
        Install with winget.
        <!-- tab: Linux (os: linux) -->
        Install with your package manager.
        <!-- /tabs -->
        ```

        **Including another file** shows a markdown file's content in its place, so shared steps are written once: a file of the project (from the page's own file, as `../../docs/steps.md`), or one of Web UI's documents at `https://cdn.myfi.ws/d/`.

        ~~~md:Including a file
        ```taskproxy-include
        src: ../../docs/steps.md
        ```
        ~~~
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">Scripts & Variables</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        A code block in `powershell`, `pwsh`, `ps1` or `ps` gets a run button. Scripts run in your project's folder, and their output shows in Terminals. The first time you run a project's scripts, Task Proxy asks whether you trust the project.

        The run takes its name from the block's title (`pwsh:Install the tools`), or else from the line just above the block.

        ````md:A step with a script
        Install the tools

        ```pwsh
        npm install
        ```
        ````

        **Variables in scripts**: Give a variable a default with `$Name = 'value'`. When a variable named `Name` has a value in the Page, Project, or Global scope, Task Proxy puts that value in its place before the script runs. The code block shows the value it will use, with values longer than six characters partly hidden.

        ```pwsh:Variables in a script
        $Branch = 'main'
        $DeployUrl = 'https://dev.example.com'
        git checkout $Branch
        ```

        **Variables in text**: Write a variable's name in capitals with underscores, inside curly braces, to show its value in the page. For example, `{MY_VARIABLE}` shows the value of `my_variable`.

        **Asking for values**: An input sets a Page variable where the page uses it, so a page reads as steps: fill this in, then run that. Text typed into this input replaces the default in `$Version = '1.0.0'`. `kind` is `text` (the default), `message` (several lines), `choice` with `options: a, b, c`, or `file` with `filter: *.ps1` (a file of the project). The **Variables** tool shows the value under **Page**.

        ~~~md:An input for a script
        ```taskproxy-input
        variable: Version
        label: Version
        kind: text
        ```
        ~~~

        Use the **Variables** tool to manage Project and Global variables, and environments for different sets of values.
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">HTML & Components</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        Pages can come from any project you open, so Task Proxy never runs what a page holds: no scripts, styles, frames or events. These Web UI elements show as they do on the web, with markdown inside them (leave a blank line between an element's tags and the markdown in it):

        - `<webui-alert variant="warning">`: a message in its colour (`info`, `success`, `warning` or `danger`).
        - `<webui-quote theme="primary">`: a quote beside a bar of its colour.
        - `<webui-tabs>`: tabs, each a `<webui-button slot="tabs">` naming it and the `<webui-content slot="content">` after it.
        - `<webui-content src="...">`: one of Web UI's shared documents, read in its place.

        ```html:A message holding markdown
        <webui-alert variant="warning">

        Run **Build** before **Release**.

        </webui-alert>
        ```

        Any other tag shows only the text inside it, `<br>` a line break and `<img>` its `alt` text. Web UI's other components (inputs, buttons, data tables) aren't drawn by Task Proxy; use markdown, a `taskproxy-input` block for a value, and a PowerShell block for an action.
        </webui-page-segment>
    </webui-content>
</webui-tabs>
