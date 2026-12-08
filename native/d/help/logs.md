<webui-tabs theme="info" transition-timing="200">
    <webui-button slot="tabs">Sources</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
            - **Opening it**: Click **Logs** among the project's screens at the bottom of the navigation.
            - **Add Source**: Name the log, then choose where it is. Sources are saved in the project's `.taskproxy/logs/sources.json`, so they're committed with the project and everyone working on it has them.
            - **A file**: A path from the project's folder, from your home folder (`~/`), or a whole path. It's followed as it grows, and read again from its start when it's replaced or emptied, as logs are when they rotate.
            - **A folder's newest file**: The newest file in the folder whose name matches (`*.log` unless you say), followed until a newer one appears.
            - **A file on a server (SSH)**: The server, user, port and the file's path there. Task Proxy runs your computer's own `ssh`, so your SSH settings and agent apply. Give a key file, or leave it empty for your agent; `{VARIABLES}` in it are filled from the project's values, so the key's path can be a variable. It never asks for a password: sign-in that needs one fails, and says so in the log.
            - **Edit Source** changes the source shown, or deletes it from the project's sources (the log itself is left alone).
            - **Format**: How the source's entries are read into fields (time, level, app, message, recipient...). ColdFusion's logs (application, exception, mailsent and the others), JSON lines and plain text are built in. **Edit Formats** opens the project's `.taskproxy/logs/formats.json` in Files (made with an example the first time), where a format names its CSV `columns`, or a `pattern` whose named groups are its fields, where an entry starts (`entryStart`, so a stack trace stays with its entry), which fields hold its `time`, and `derived` patterns that take more fields out of one, such as a form's name out of a path. A format can `extends` another, adding its own fields.
            - **Index for searches and reports**: The source is read from its start into an index on this computer (a folder's every matching file, a server's file over SSH), then as it's written while the project is open. A rotated file isn't read twice.
        </webui-page-segment>
    </webui-content>
    <webui-button slot="tabs">Reading</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
            - **Live**: New lines arrive as they're written, the newest at the bottom. Task Proxy keeps the last 20,000 lines of each source.
            - **Levels**: Errors, warnings and information are marked with a bar of their colour, read from words such as `ERROR`, `[warn]` or `level=info`, from exceptions, or from a JSON line's `level`.
            - **JSON lines** are shown as their fields, the message first.
            - **Filter** by text (any case), by level (that level and above), and by time: the time a line says it was written, else when it arrived.
            - **Saved filters**: Name the filter shown and click **Save Filter** to keep it as a button, saved with the project's sources.
            - **Copying**: Click a line to choose it, with Ctrl or Shift for more, then **Copy Selected**, or **Copy Shown** for every line the filter shows, to paste into a ticket, a commit or a page.
        </webui-page-segment>
    </webui-content>
    <webui-button slot="tabs">Search and Reports</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
            - **Search** the indexed sources with words (any case), `field:value` (a field holding it, such as `to:pat@example.com`), `field=value` (exactly it), `field:*` (any value), `-word` (not it), and "quoted words" together. **Since** limits it to a recent time.
            - **Count by** a field, such as `to`, `app` or `level`, lists each value with how many entries have it and their first and last time. Click a value to search for it.
            - **Over time** counts by hour, day, week or month as bars, the five values counted most in their own colours. Click a bar to see only its time, and **Every Time** to go back.
            - **Entries**: The newest are listed, marked by level. Choose some to **Copy Selected**; **Export CSV** saves every entry found, with a column for each field, such as everyone emailed between two dates. An entry naming a file (an exception's `file`) has **Open File**, which opens the project's file of that path in Files.
            - **Reports**: Name a search and click **Save Report** to keep it as a button, saved in the project's `.taskproxy/logs/reports.json` and committed with it. **Remove Report** takes the one shown away.
            - Entry times are the ones the log wrote, as it wrote them; an entry without one has the time it was read.
        </webui-page-segment>
    </webui-content>
    <webui-button slot="tabs">Watching</webui-button>
    <webui-content slot="content" nodetach>
        <webui-page-segment>
            - **Watched patterns**: Under **Watched patterns** on the Live tab, add a pattern such as `Exception` and click **Watch**. A new line of the source shown that has it (any case) raises an alert in Task Proxy, at most one every ten seconds for each pattern.
        </webui-page-segment>
    </webui-content>
</webui-tabs>
