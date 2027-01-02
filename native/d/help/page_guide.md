---
title: "Page Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Editing Pages -->

A page is a list of segments. Each one is a heading, a line break, or a **segment** of markdown, and the page is saved to `.taskproxy/pages` so it is committed with your project.

- **Edit**: Click the pencil beside a segment. The editor shows the markdown with its preview beside it, updating as you type (**View**: **Both**, **Markdown** or **Preview**, the same for every markdown editor; with one alone, the strip at its side shows the other). A heading or a line shows itself beside its editor.
- **Type**: Choose **segment**, a heading from **h1** to **h6**, or **line break** with the switch at the top. Text carries over when you change the type.
- **Revert**: Click the arrow below the pencil to put the segment back as the page is saved; its editor stays open. It is only on while the segment has changes, which a mark beside the segment shows.
- **Delete**: Click **Delete** in the editor. **Undo Delete** above the page puts it back where it was, and **Revert** in the top bar brings it back until the page is saved.
- **Add**: Click **Add** in the top bar to add a segment at the top, or in the bottom bar to add one at the end. **Add Below** in a segment's editor adds one right after it. A new segment opens ready to type in.
- **Move**: Click **Move Up** or **Move Down** in a segment's editor, drag a segment by its pencil, or focus the pencil and press {key:list.moveUp} or {key:list.moveDown}.
- **Duplicate, Split and Merge**: **Duplicate** adds a copy after the segment. **Split** cuts it in two where the caret is. **Merge Down** joins the next segment into it.
- **Segment menu**: Right-click a segment's pencil to add a segment above or below it, duplicate, move, merge or delete it without opening its editor.
- **Title**: Click the page title at the top of the window to change the title and subtitle.
- **Save**: Press {key:save}, or click **Save** in the top or bottom bar. It is only on while the page has changes. Closing a segment's editor does not save the page.
- **Checkboxes**: Click a box in a task list (`- [ ] Something`), or press Space or Enter while it has the focus, to tick or untick it. The page is saved at once; while it has other unsaved changes, the tick is saved with them. In a file the page includes, that file is changed.
- **Unsaved changes**: Changes are kept until you save or revert them, even when you leave the page, open another project or close Task Proxy. Following a link away asks whether to save them first. **Revert** beside **Save** discards them all.
- **Changed on disk**: A page's file can change while it's shown (a pull, an editor, another computer). Shown the change, the page follows it, keeping yours. Saving over a change it hasn't shown yet doesn't write over it: an alert under the top bar says the file changed, and your changes stay until you choose. **Reload** (at the left, asked first) reads the page again, dropping your changes; **Save Anyway** (at the right) writes the page as it is now over it.
- **Files changed since**: When a page names files of the project (in code, links or paths) that git shows changed after the page last did, a warning above the page names them. Edit and save what's no longer right (**Suggest an Edit** has AI read what changed in those files since the page last did, and draft the page's update to check and save, or revert), or click **It's Still Right**, which notes `checked:` with the day in the page's front matter: the page has changed after them, so the warning goes, and goes for the team once that's committed. A file that changes with every release (a `Cargo.toml` whose version is raised each time) brings it back after each one.
- **Write with AI**: With AI on for pages (Settings, **AI**), **Write with AI** in the top bar rewrites the whole page from what you ask, and the one in a segment's editor writes that segment. Check the draft, then save or revert it.
- **Import**: Choose **Import** in the top bar to bring a file of the project into this page. **Markdown File** adds its content before or after the page's own, its links still leading where they did. **API Description** adds a request for each operation of an OpenAPI or Swagger file (see **Requests**, under **Scripts & Variables**). The file itself isn't changed. Save the page to keep what was added. To bring in a whole folder of markdown as pages, use Settings' **Import** tab.
- **Export**: Choose **Export** in the top bar to save the page as a file, or copy it, as a PDF, a web page (HTML), Markdown without Task Proxy's components, the page's own Web UI Markdown file, or plain text. A copied PDF pastes as a file; copied HTML pastes formatted. Variables are exported as their `{NAME}`, never their values.

**Pages side by side**

- **Split**: Drag a page, a plugin's page or a screen from the navigation (or its icon at the bottom) onto the page area. Dropped near a pane's top, right, bottom or left edge, it opens in a new pane on that side; dropped in a pane's middle, it opens in a new tab there. Right-click a page in the navigation for **Open in a New Tab** or **Open to the Side**.
- **Tabs**: With more than one pane, or more than one tab, each pane shows its tabs above its page. Click a tab to show its page, just as you left it. Drag a tab along its bar to reorder it, or onto another pane's edge or middle to move it there. Right-click a tab for **Close**, **Close Others**, **Split Right** and **Split Down**.
- **Focus**: The pane you last clicked in has focus, outlined. The window's title is its page's title, and links in the navigation, **Search**, the **AI Guide**, **Help**, {key:save} and the page's variables all go with it.
- **Opening pages once split**: While the page area has more than one pane, a page you open from the navigation, Search or the header opens in a new tab of the focused pane, next to the tab shown, rather than in its place. With one pane, it takes the place of the page shown. A link followed inside a page goes on in that page's own tab.
- **One place each**: A page shows in one tab at a time. Going to one that's already open in a tab shows that tab, so a screen such as Files or the Git Controller is only ever in one pane.
- **Sizing and closing**: Drag the line between two panes to size them, or click **Even Out Panes** (left of **Search** in the title bar, while the page area is split) to give every pane in a row the same width and every one in a column the same height. Closing a pane's last tab closes the pane. Closing a tab whose page has unsaved changes asks first, as leaving the page does.
- **Kept**: The panes, their tabs and the pane with focus are kept for each project on this computer, and come back when you open it again.

**Pictures and videos**

- **Paste**: Copy a picture (a screenshot, or Copy Image in a browser) and press Ctrl+V (Cmd+V on a Mac) in a segment's editor. Files copied in a file manager paste the same way when it copies no text with them.
- **Drop**: Drag pictures, videos or other files from your file manager onto a segment. Dropped below every segment, they go into a new segment at the end.
- **Where they go**: Each file is copied into the project's `.taskproxy/media` folder, so it is committed with the page, under a safe name that never replaces another file. The segment gets `![name](../media/name.png)` where the caret is, or at its end: addresses are from the page's own file in `.taskproxy/pages`, so the page shows them in a repository too.
- **In the page**: A picture on a line of its own shows in the page. A video shows a play button and plays in the page: WebM, Matroska, MP4, MOV and IVF videos in VP8, VP9 or AV1, and H.264 or HEVC through the computer's own decoders (on Linux, FFmpeg's, so `ffmpeg` installed), with their sound. A project's video can be any size: it's read from its file as it plays, with up to 4 hours of sound. Other videos say so, with **Open in Files**. Other files become links. Click a picture to open it larger, or right-click it to copy it.
- **From the web**: `![name](https://...)` on a line of its own shows a picture, or plays a video, from a web address (https only, pictures up to 10 MB and videos up to 200 MB, kept in Task Proxy's data folder so they download once). Loading one tells its server your computer's address, so a project not trusted shows the address with **Load from the Web** instead; trusted projects load them. **Show Web Pictures** and **Hide Web Pictures** in the **Page** menu switch it for the project. A website block (see **Websites**, under **Markdown**) waits the same way, with **Load Website**, which switches it on for the project too.
- **Size and posters**: Settings after the address set a picture's or video's largest width, and the picture a video shows until it plays: `![Chart](chart.png "width: 960")`, `![Demo](demo.mp4 "poster: demo.jpg")`. Without a poster, a picture of the same name ending `.jpg` beside the video is used when there is one.
- **Galleries**: Pictures and videos on lines next to each other, with no blank line between them, show as a gallery of thumbnails 200 points wide (or each one's `width`). The name in `[ ]` is the caption under each; a pasted picture has none until you change its name. Click one to open it larger, then go through the rest with **Previous** and **Next**, or the Left and Right keys.

~~~md:A gallery, its thumbnails 300 points wide
![Before](../media/before.png "width: 300")
![After](../media/after.png "width: 300")
~~~

**Pages**

- **New Page**: Choose **New Page** from the **Page** menu in the top bar to add a page after this one, click **New Page** at the bottom of the navigation to add one at the end, or right-click a page or folder in the navigation.
- **Rename and delete**: The **Page** menu and a page's right-click menu in the navigation rename the page (its link and its title) or delete it. A deleted page's file goes to the system's trash, where it can be restored.
- **Move**: Right-click a page or folder in the navigation and choose **Move Up** or **Move Down**, or choose **Manage Navigation** to drag pages into and out of folders.

**The page's file**

A page is a markdown file, `.taskproxy/pages/` and its id, so you can also write one in any editor, or have an AI agent write it. It starts with front matter between `---` lines, and a `<!-- segment -->` line goes between segments.

````md:A page's file
---
title: "Deploy"
subtitle: "From a branch to production"
Version: "1.0.0"
---

## Before you start

<!-- segment -->

Check the pipeline is green.
````

- `title` and `subtitle` are the page's own, shown at the top of the window.
- `runbook: "true"` makes the page a runbook, and `checked:` is the day someone said it's still right.
- Any other name is a Page variable with that value: above, `Version` fills an input, a script's `$Version` and `{VERSION}` in text until it's changed on the page.

Content that is not a heading or line break is kept in a segment. When a page opens, any loose content is wrapped in a segment that runs until the next heading, line break, or segment.

<!-- tab: Markdown -->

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

**Links** go to websites, and inside the project too. A file's address is from the page's own file in `.taskproxy/pages`, so it works in a repository as well.

| Write | To open |
| --- | --- |
| `[Setup](its-id.md)` | another page, by its file's name in `.taskproxy/pages` |
| `[Settings](/settings)` | a screen of Task Proxy |
| `[Guide](../../docs/guide.md)` | a file of the project, in Files |
| `[Install](#install)` | a heading on this page: its words in lower case, a `-` for each space |
| `[Mail us](mailto:team@example.com)` | a new message in your mail app |

A heading goes after another page's address too: `[Install](its-id.md#install)`. Put an address with spaces between `<` and `>`.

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

**Code blocks** start and end with three backticks (or `~~~`). Name the language after the opening backticks to color the code, and add a colon and a title to name the block. Every code block has a copy button; PowerShell and `proxsh` blocks run (see **Scripts & Variables**).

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

**Websites** show in the page in a code block whose language is `web:` and the address, then a colon and the height: in `px`, or in `vh`, a share of the window's height (`80vh` is four fifths of it). It is as wide as the segment, 900 points tall when no height is given (or as tall as you choose in the **Websites in Pages** card, in Tools' **Settings** tool), and the block's text shows above it to say what the site is. A website is shown on its own, apart from Task Proxy: it can't reach Task Proxy, your files or the app's own servers, it keeps its sign-ins and data apart from your browser's (for each project, and each environment unless **Manage Environments** in Variables says to share them), and links that open a new window open in your browser. **Back**, **Forward**, **Reload**, its address and **Open in the browser** are above it, and the address follows the page you're on (type another and press Enter to go to it), and **Reset** goes back to the block's own address, wherever its links have taken it. Drag the edge under it to change its height (or move the edge with **Up** and **Down**); the height is kept with the project on this computer, and the page itself isn't changed. Double-click the edge to go back to the height the block gives.

````md:A website
```web:https://example.com/status:60vh
The team's status page: check it's green before deploying.
```
````

(A `taskproxy-website` block, with `url:` and `height:` lines, is the older way to write one, and still works.) An address without `https://` is taken as https, and `localhost` as http, with its port before the height: `web:localhost:3000:80vh`. For a local site on https, write the `https://`; on Linux its development certificate needn't be trusted first, when the site is on this computer itself (`localhost`, a name ending in `.localhost`, or `127.0.0.1`). Every other site's certificate must be trusted. In a project not trusted, the website waits for **Load Website** (see **Editing Pages**).

Sites that draw with WebGL work, games that draw in the background included. On Linux, those need a WebKitGTK that has its graphics process, as current distributions' do, and `WEBKIT_DISABLE_DMABUF_RENDERER` not set.

The **key** button beside a website's address is for its sign-ins (**Logins**):

- **Save Login…** keeps what's typed in the site's sign-in fields. Give the login a name, and save it. With nothing typed there, type the username and password in the dialog.
- Choose a login's name to fill its username and password into the site, then press the site's own sign-in button. Nothing is filled until you choose it. A site that asks for the username first gets that, then the password when you choose the login again.
- **Edit Login** changes or deletes one.

A login is offered only at the exact address it was saved for: `https://localhost:6082` and `https://localhost:3000` each have their own. A site can have several, and **Offered in** keeps one to a single environment. **Password from** takes the password from a variable instead, so it's kept in one place. Logins are kept encrypted on this computer, not in the project, and aren't shown to a browser connected to it. A few sites show their sign-in fields in a part of the page that can't be filled: copy the username and password there.

**Comments** (`<!-- like this -->`) don't show, except those that make tabs (below) and layout components (see **Layout**). Other HTML tags show only the text inside them (see **HTML & Components**).

**Tabs** show parts of a segment one at a time. Each tab starts with a `<!-- tab: Name -->` line, between `<!-- tabs -->` and `<!-- /tabs -->`. A tab with `(os: windows)`, `(os: macos)` or `(os: linux)` after its name opens on that computer, and the tab you choose is kept for the page. Code in a tab runs as any other.

```md:Tabs
<!-- tabs -->
<!-- tab: Windows (os: windows) -->
Install with winget.
<!-- tab: Linux (os: linux) -->
Install with your package manager.
<!-- /tabs -->
```

Shows as:

<!-- tabs -->
<!-- tab: Windows (os: windows) -->
Install with winget.
<!-- tab: Linux (os: linux) -->
Install with your package manager.
<!-- /tabs -->

**Vertical tabs** go down the left side, which suits many tabs or long names. Start them with `<!-- tabs: side -->` in place of `<!-- tabs -->`; the rest is the same.

```md:Vertical Tabs
<!-- tabs: side -->
<!-- tab: Build -->
Build the project first.
<!-- tab: Test -->
Then run its tests.
<!-- tab: Publish -->
Publish once they pass.
<!-- /tabs -->
```

Shows as:

<!-- tabs: side -->
<!-- tab: Build -->
Build the project first.
<!-- tab: Test -->
Then run its tests.
<!-- tab: Publish -->
Publish once they pass.
<!-- /tabs -->

Inputs and included files work only in a project's pages, so their examples here are code only.

**Including another file** shows a markdown file's content in its place, so shared steps are written once: a file of the project (from the page's own file, as `../../docs/steps.md`), or one of Web UI's documents at `https://cdn.myfi.ws/d/`. A file of the project is shown as it is now: when it changes (a script writing results the page shows), the page shows the change within a second.

~~~md:Including a file
```taskproxy-include
src: ../../docs/steps.md
```
~~~

<!-- tab: Layout -->

Layout components arrange a segment's content, written as comments on lines of their own, as tabs are. Anything can go inside them: text, code that runs, pictures, inputs, tabs, and other components. Each ends with its own closing line.

**Split**: two panes side by side, the bar between them dragged to share the room, as Terminals' Script and Terminal. Where the page is too narrow for both, one shows with a strip at its side named for the other: click it to switch. Each pane starts with `<!-- pane: Name -->`, and scrolls when its content is taller than the split.

```md:A split
<!-- split -->
<!-- pane: Steps -->
1. Build.
2. Deploy.
<!-- pane: Notes -->
Deploys go out at night.
<!-- /split -->
```

Shows as:

<!-- split -->
<!-- pane: Steps -->
1. Build.
2. Deploy.
<!-- pane: Notes -->
Deploys go out at night.
<!-- /split -->

**Split, one side at a time**: `<!-- split: single -->` always shows one pane, however wide the page is, with a button down its side named for the other pane. Click the button to switch to it.

```md:A split showing one side
<!-- split: single -->
<!-- pane: Script -->
The script's steps.
<!-- pane: Output -->
What it printed.
<!-- /split -->
```

Shows as (click **Output** at its side):

<!-- split: single -->
<!-- pane: Script -->
The script's steps.
<!-- pane: Output -->
What it printed.
<!-- /split -->

Options go after `split:`, separated by commas: `vertical` puts one pane above the other, `single` shows one pane at a time, a share such as `30%` sets the first pane's size, and a height such as `400px` fixes the split's height (otherwise it fits the taller pane, up to 600 points). For example `<!-- split: vertical, 30% -->`.

**Columns**: side by side, as many as fit, the rest wrapping below on a narrow page. Each column after the first starts with `<!-- column -->`; `<!-- columns: 2 -->` puts at most two side by side.

```md:Columns
<!-- columns: 3 -->
**Build**: compile and test.
<!-- column -->
**Stage**: deploy to staging.
<!-- column -->
**Release**: deploy to production.
<!-- /columns -->
```

Shows as:

<!-- columns: 3 -->
**Build**: compile and test.
<!-- column -->
**Stage**: deploy to staging.
<!-- column -->
**Release**: deploy to production.
<!-- /columns -->

**Details**: a section hidden until its title is clicked, for what most readers can skip. `(open)` after the title shows it open at first.

```md:Details
<!-- details: Troubleshooting -->
If the build fails, clear the cache first.
<!-- /details -->
```

Shows as:

<!-- details: Troubleshooting -->
If the build fails, clear the cache first.
<!-- /details -->

**Card**: a panel with a heading, to set a part apart. `(icon: name)` after the title adds one of Web UI's icons beside it, such as `rocket`, `bell` or `gear`.

```md:A card
<!-- card: Before You Deploy (icon: rocket) -->
Check the pipeline is green.
<!-- /card -->
```

Shows as:

<!-- card: Before You Deploy (icon: rocket) -->
Check the pipeline is green.
<!-- /card -->

> [!TIP]
> Components nest: a split's pane can hold columns, a card can hold tabs. Close each one with its own line, innermost first. A component that isn't closed takes the rest of the segment.

<!-- tab: Scripts & Variables -->

A code block in `powershell`, `pwsh`, `ps1` or `ps` gets a run button, and so does a `proxsh` block, written in Proxy Terminal's own language. A PowerShell block runs with PowerShell, or with Proxy Terminal's translation as Settings' **Run PowerShell Scripts With** says; a `proxsh` block always runs with Proxy Terminal, built into Task Proxy, so it needs nothing installed. (Before 2026-12-10 these were `proxy` blocks, and `prox` blocks were examples that never ran; both names are now plain code that never runs, so rename a `proxy` block to `proxsh` to keep its run button.) Scripts run in your project's folder, and their output shows in Terminals. The first time you run a project's scripts, Task Proxy asks whether you trust the project. While the project's active environment is protected (Variables, **Manage Environments**), running a script or sending a request asks first, naming the environment; one that looks like it deletes data asks for the environment's name typed.

**Run scripts on**: When another of your computers has this project too, the top bar's **Run scripts on** chooses where the page's scripts run: this computer, or another of your computers connected in Remote Connections with this project open. There, the block as saved on its copy of the page runs, with this page's values, once that computer trusts the project. When the project's environment there is protected, it asks here first, naming that environment and computer. Its output shows in Terminals named for that computer.

The run takes its name from the block's title (`pwsh:Install the tools`, `proxsh:Install the tools`), or else from the line just above the block.

Beside the run button are two more. The star, **Favorite**, opens a dialog to add the script to your favorite scripts, run from the bar at the bottom of the window: name it (it starts as the block's title, or the line above it) and choose whether it shows in this project or in every project, then **Add to Favorites**. A star filled means it's one already: its dialog renames it, or **Remove Favorite** (asked first). Set up its parameters and icon on the **Favorite Scripts** page, opened with the pencil at the start of the favorites bar. The bolt, **Trigger**, opens the Triggers screen's **Add Trigger** dialog with the script as what it runs, to choose when it runs on its own (a schedule, files changing, a git event, the project opening, …); a bolt filled means the project has a trigger for it, and the dialog edits that one. Both find the script on the page as saved, so save a new script first.

````md:A step with a script
Install the tools

```pwsh
npm install
```
````

**Convert to Proxy Terminal**: Click a PowerShell block's **PWSH** label to see it translated to Proxy Terminal's language, in a second block beside it (below it where there isn't room). **Cancel** closes it and changes nothing. **Convert to Proxy** puts the translation in the page in place of the PowerShell block, as a `proxsh` block keeping its title; the page then has unsaved changes, so click **Save** to keep it. A block that can't be translated yet shows each problem with its line, and **Convert to Proxy** is off. The translation starts with the line `# proxsh: powershell`, which makes the block run with PowerShell's behaviors (True and False in capitals, hashtable keys in any case, and the like), so it does what the PowerShell block did. The translation writes variables' names in lower case (`$ProjectName` becomes `let projectname`), and the page's variables and inputs still fill them, since names match whatever their case. Convert a block from the page as shown, not while its segment is being edited.

**Variables in scripts**: Give a variable a default with `$Name = 'value'` (in a `proxsh` block, `let Name = 'value'`). When a variable named `Name` has a value in the Page, Project, or Global scope, Task Proxy puts that value in its place before the script runs; names match whatever their case (`let name` takes `Name`'s value). The code block shows the value it will use, with values longer than six characters partly hidden.

```pwsh:Variables in a script
$Branch = 'main'
$DeployUrl = 'https://dev.example.com'
git checkout $Branch
```

````md:The same in a proxsh block
```proxsh
let Branch = 'main'
git checkout $Branch
```
````

**Variables in text**: Write a variable's name in capitals with underscores, inside curly braces, to show its value in the page. For example, `{MY_VARIABLE}` shows the value of `my_variable`.

**Asking for values**: An input sets a Page variable where the page uses it, so a page reads as steps: fill this in, then run that. It shows as `Version: field` on one line: the field starts 10 characters wide and grows as you type, moving under its label only once it's too wide for the rest of the line. Text typed into this input replaces the default in `$Version = '1.0.0'`. `kind` is `text` (the default), `message` (several lines, the field under its label at the page's width), `choice` with `options: a, b, c`, or `file` with `filter: *.ps1` (a file of the project, chosen from those the filter finds, with a field to narrow them when there are many; the one chosen shows as a chip, removed with its ×). The **Variables** tool shows the value under **Page**. A value in the page's front matter (see **The page's file**, under **Editing Pages**) is what an input starts with.

~~~md:Inputs for a script
```taskproxy-input
variable: Version
label: Version
```

```taskproxy-input
variable: Target
label: Deploy to
kind: choice
options: dev, staging, prod
```

```taskproxy-input
variable: Notes
label: What changed
kind: message
```

```taskproxy-input
variable: Script
label: Script
kind: file
filter: *.ps1
```
~~~

**Requests**: A `taskproxy-request` block calls a web API from the page. Write the method and address, then headers a line each, then a blank line and the body. `{NAME}` is filled from the Page, Project or Global variable of that name (`{API_URL}` finds `apiUrl` too), so the active environment chooses Dev or Prod. The block shows the request as it'll be sent, with secrets partly hidden; **Send Request** sends it from this computer and shows the answer under it: its status, time and size, its headers, and its body: JSON as a tree that folds (**Tree**, or **Raw** as it came), a picture shown. The last answer of each block is kept with the project on this computer (the newest 40, long bodies cut), so it's there after a restart until it's sent again. `@save NAME = where` lines before the request keep a value from the answer as a Page variable for the next request or script: a JSON path such as `data.items[0].id`, or `header:Location`. A block can also be a `curl` command pasted as it is (from a browser's developer tools, say), and **Copy as curl** and **Copy as PowerShell** copy a block for sharing, its secrets as hidden as shown. Requests are sent only in a trusted project, as scripts run: **Send** asks you to trust it first where it isn't, then sends. To start from an API's description, the page bar's **Import**, then **API Description**, lists the project's OpenAPI and Swagger files (JSON or YAML): importing one adds a segment for each operation, with its summary and a request block (the first server's address, required query parameters and headers as `{name}`s, and a JSON body from its example or schema).

~~~md:A request that keeps a token
```taskproxy-request:Sign in
@save TOKEN = data.token
POST {API_URL}/login
Content-Type: application/json

{ "user": "{USER}" }
```
~~~

**Database queries**: A `taskproxy-query` block runs SQL on one of the project's databases, set up on the **Databases** screen (SQL Server, PostgreSQL, MySQL, SQLite or SurrealDB, a place for each environment, passwords from variables). Its first lines may say `@connection Orders`, `@rows 500` and `@timeout 60`. A plain `sql` block runs the same way once the project has a database: on the only one, or on the one you choose when there are several. Write `{name}` without quotes, or `{name = 'example'}` with an example, for a value: it's sent as a parameter, never pasted into the SQL. Each value gets a line under the block, `name: field value`: what's typed in the field (on several lines when it needs them), kept for the block on this computer, or, left empty, the Page, Project or Global variable of its name, in that order, else its example, shown after the field (long ones as `som***com`); a PostgreSQL `DO` block's `DECLARE` lines set to plain values get fields too. **Run Query** shows the results as tables that sort by any column, with **Copy as CSV** and **Export CSV**; **Tables** lists the tables and columns, and **Write with AI** drafts the query from a question. A read can't change anything; a query that changes data asks first, and in a protected environment asks for the environment's name. See the Databases screen's help.

~~~md:A query with a value to fill in
```taskproxy-query:Latest orders
@connection Orders
@rows 50
SELECT id, total FROM orders WHERE customer = {customer = 'Acme'} ORDER BY id DESC
```
~~~

**Stale pages**: A page that names files of the project (as `scripts/deploy.ps1`) changed in git since the page last was shows a note saying which, so you can check it's still right.

**Runbooks**: Add `runbook: "true"` to a page's front matter to make it a runbook: **Start Runbook** in its bar walks through it a step (segment) at a time, with Done and notes for each, and keeps the run as a record. See the Runbooks screen's help.

```md:A runbook's front matter
---
title: "The site is down"
runbook: "true"
---
```

**Who to tell**: A `taskproxy-tell` block names who to tell and how, with the message to send, `{PLACEHOLDERS}` filled from the page's values:

~~~md:Telling the team
```taskproxy-tell
who: #deploys
how: channel
message: Version {VERSION} is out on production.
```
~~~

`how` is `channel` (the project's channel, from Settings' Team Notifications, secrets masked), `email` (with `to:` the address: opens your mail app with the message), or `copy`. The message shows drafted, to edit before **Send to the Channel**, **Write the Email** or **Copy the Message**; **Draft Again** goes back to the draft. In a runbook's run, the step notes who was told and when.

Use the **Variables** tool to manage Project and Global variables, and environments for different sets of values.

<!-- tab: HTML & Components -->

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

Any other tag shows only the text inside it, `<br>` a line break and `<img>` its `alt` text. Web UI's other components (inputs, buttons, data tables) aren't drawn by Task Proxy; use markdown, a `taskproxy-input` block for a value, and a PowerShell or `proxsh` block for an action.

<!-- /tabs -->
