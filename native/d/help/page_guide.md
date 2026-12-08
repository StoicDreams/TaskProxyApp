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
        - **Move**: Click **Move Up** or **Move Down** in a segment's editor, drag a segment by its pencil, or focus the pencil and press Alt+Up or Alt+Down.
        - **Duplicate, Split and Merge**: **Duplicate** adds a copy after the segment. **Split** cuts it in two where the caret is. **Merge Down** joins the next segment into it.
        - **Segment menu**: Right-click a segment's pencil to add a segment above or below it, duplicate, move, merge or delete it without opening its editor.
        - **Title**: Click the page title at the top of the window to change the title and subtitle.
        - **Save**: Press Ctrl+S (Cmd+S on a Mac), or click **Save** in the top or bottom bar. It is only on while the page has changes. Closing a segment's editor does not save the page.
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
        Segments are written in markdown. Leave a blank line between paragraphs, lists, and code blocks.

        | Write | To get |
        | --- | --- |
        | `**bold**` or `__bold__` | **bold** |
        | `*italic*` or `_italic_` | *italic* |
        | `~~struck out~~` | ~~struck out~~ |
        | `` `code` `` | `code` |
        | `[Task Proxy](https://www.taskproxy.com)` | a link |
        | `![Logo](https://example.com/logo.png "A title")` | an image, with an optional title |
        | `:rocket:` | :rocket: an emoji, by name |
        | `\*not italic\*` | \*not italic\* |

        **Headings** start with one to six `#` and a space. Give each heading its own segment by choosing **h1** to **h6**, so the page keeps its outline.

        ```md:Headings
        # Page heading
        ## Section
        ### Subsection
        ```

        **Lists** start with `-` or `*` for bullets, or a number and a period. Indent an item to nest it.

        ```md:Lists
        - Install the tools
          - Node.js
          - PowerShell
        - Clone the repo

        1. Build
        2. Test
        3. Release
        ```

        **Quotes** start with `>`, and a line of `---` draws a line across the segment.

        ```md:Quotes and lines
        > Commit early, commit often.

        ---
        ```

        **Callouts** are quotes whose first line is `[!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]` or `[!CAUTION]`, as GitHub shows them.

        ```md:Callouts
        > [!WARNING]
        > Pushing to main releases.
        ```

        **Tabs** show parts of a segment one at a time. Each tab starts with a `<!-- tab: Name -->` line, between `<!-- tabs -->` and `<!-- /tabs -->` (`<!-- tabs: side -->` puts the tabs down the side). A tab with `(os: windows)`, `(os: macos)` or `(os: linux)` after its name opens on that computer, and the tab you choose is kept for the page. Code in a tab runs as any other.

        ```md:Tabs
        <!-- tabs -->
        <!-- tab: Windows (os: windows) -->
        Install with winget.
        <!-- tab: Linux (os: linux) -->
        Install with your package manager.
        <!-- /tabs -->
        ```

        **Inputs** set a page variable where it's used, so a page reads as steps: fill this in, then run that. The value is the variable the **Variables** tool shows under **Page**, and the page's scripts get it as `$Episode`. `kind` is `text` (the default), `message` (several lines), `choice` with `options: a, b, c`, or `file` with `filter: *.ps1` (a file of the project).

        ~~~md:Inputs
        ```taskproxy-input
        variable: Episode
        label: Episode
        kind: text
        ```
        ~~~

        **Including another file** shows a markdown file's content in its place, so shared steps are written once: a file of the project (from the page's own file, as `../../docs/steps.md`), or one of Web UI's documents at `https://cdn.myfi.ws/d/`.

        ~~~md:Including a file
        ```taskproxy-include
        src: ../../docs/steps.md
        ```
        ~~~

        **Tables** use `|` between cells, with a line of dashes under the header.

        ```md:Tables
        | Environment | Url |
        | --- | --- |
        | Dev | https://dev.example.com |
        | Prod | https://example.com |
        ```

        **Code blocks** start and end with three backticks. Name the language after the opening backticks to color the code, and add a colon and a label to title the block. Every code block has a copy button.

        ````md:Code blocks
        ```json:appsettings.json
        { "logging": "debug" }
        ```
        ````
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">Scripts & Variables</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        A code block in `powershell`, `pwsh`, or `ps1` gets a run button. Scripts run in your project's folder, and their output shows in the Terminals drawer. The first time you run a project's scripts, Task Proxy asks whether you trust the project.

        Name the step in the line just above the block, since the run button takes its name from that line.

        ````md:A step with a script
        Install the tools

        ```pwsh
        npm install
        ```
        ````

        **Variables in scripts**: Give a variable a default with `$Name = 'value'`. When a variable named `Name` has a value in the Page, Project, or Global scope, Task Proxy puts that value in its place before the script runs. The code block shows the value it will use, and long values are partly hidden.

        ```pwsh:Variables in a script
        $Branch = 'main'
        $DeployUrl = 'https://dev.example.com'
        git checkout $Branch
        ```

        **Variables in text**: Write a variable's name in capitals with underscores, inside curly braces, to show its value in the page. For example, `{MY_VARIABLE}` shows the value of `my_variable`.

        **Asking for values**: An input bound to a name with `data-bind` makes a Page variable, which scripts on the page can use. Text typed into this input replaces the default in `$Version = '1.0.0'`:

        ```html:An input for a script
        <webui-input-text label="Version" data-bind="Version"></webui-input-text>
        ```

        Use the Variables drawer to manage Project and Global variables, and environments for different sets of values.
        </webui-page-segment>
    </webui-content>

    <webui-button slot="tabs">HTML & Components</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
        Segments can hold HTML, including the Web UI components below, mixed with markdown. Put a blank line between a component's tags and markdown inside it.

        ```html:A component holding markdown
        <webui-alert show variant="warning">

        Run **Build** before **Release**.

        </webui-alert>
        ```

        Pages can come from any project you open, so Task Proxy removes scripts, styles, frames, and event attributes such as `onclick` before showing them.

        Choose a component to see how to use it, with live examples you can copy.
        </webui-page-segment>
        <webui-components nohash exclude="app-template webui-alerts webui-app webui-app-config webui-components webui-data-loader webui-dialogs webui-drawer webui-feedback webui-myfi-dev-settings webui-myfi-info webui-myfi-storage-consent webui-nav webui-nav-group webui-openapi webui-page-footer webui-page-help webui-page-not-found webui-page-requires webui-poweredby webui-restrict-to-role webui-site-settings webui-standard-methods webui-stoic-dreams-logo webui-stoic-social-links"></webui-components>
    </webui-content>
</webui-tabs>
