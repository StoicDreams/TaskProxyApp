---
title: "Logs Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Sources -->

- **Opening it**: Click **Logs** among the project's screens at the bottom of the navigation.
- **Choosing one**: **Log source**, under the header, chooses the source shown, on both tabs. **Add Log Source**, at the header's right (and in the page's middle while there are none), opens a dialog: name the log, then choose where it is, and click **Save Source**. Sources are saved in the project's `.taskproxy/logs/sources.json`, so they're committed with the project and everyone working on it has them.
- **A file**: Choose it from the project's folders: click a folder to go into it, the path above it to go back up, or type part of its name to search the whole project (folders git ignores, as logs usually are, included). Its name is given to the source while it has none. For a file outside the project, type its path from your home folder (`~/`) or a whole path below the picker. It's followed as it grows, and read again from its start when it's replaced or emptied, as logs are when they rotate.
- **A folder's newest file**: Choose the folder the same way (the check button beside a folder chooses it). **Files followed, by name** then offers the patterns of the files in it (such as `*.log`) and their names; the newest file matching is followed until a newer one appears. A pattern can still be typed.
- **A file on a server (SSH)**: Choose one of the project's servers saved on the Servers page, which fills its host, user, port and key file, then give the file's path there; a server can still be typed. Task Proxy runs your computer's own `ssh`, so your SSH settings and agent apply. Give a key file, or leave it empty for your agent; `{VARIABLES}` in it are filled from the project's values, so the key's path can be a variable. It never asks for a password: sign-in that needs one fails, and says so in the log.
- **From a plugin**: A log a plugin set up in this project reads from its service (an Azure App Service, Application Insights, a cloud's log streams), chosen from the logs it lists. Task Proxy asks the plugin for new lines every few seconds while the log is followed or indexed, from where it left off.
- **Edit Source**, at the right of **Log source**, opens the same dialog on the source shown. **Delete Source**, at the dialog's left beside Cancel, takes it out of the project's sources after asking (the log itself is left alone).
- **Trust**: In a project that isn't trusted, only sources inside its folder are read. A source outside it (a path out of the project, a server over SSH, or a plugin's log) says so until the project is trusted. A remote browser can't add one that reads outside the project.
- **Format**: Chosen from the formats there are: how the source's entries are read into fields (time, level, app, message, recipient...). ColdFusion's logs (application, exception, mailsent and the others), JSON lines and plain text are built in. **Edit Formats** opens the project's `.taskproxy/logs/formats.json` in Files (made with an example the first time), where a format names its CSV `columns`, or a `pattern` whose named groups are its fields, where an entry starts (`entryStart`, so a stack trace stays with its entry), which fields hold its `time`, and `derived` patterns that take more fields out of one, such as a form's name out of a path. A format can `extends` another, adding its own fields.
- **Index for searches and reports**: The source is read from its start into an index on this computer (a folder's every matching file, a server's file over SSH, a plugin's log from where it left off), then as it's written while the project is open. A rotated file isn't read twice.
- **With the AI Guide**: Tools' **AI Guide** tab (or **{key:ai.guide}**) offers **Suggest log sources** here: AI reads where the project writes its logs: its logging configuration (such as `appsettings.json`, NLog, log4j, logback, web server and compose files; environment files only by their variables' names), its log files and folders (ignored ones too), its scripts' lines that write to files, and the servers saved on the Servers page (secret values masked). It proposes sources (a file or a folder in the project, or a file on a saved server over SSH), each with a format when one fits and why. They show in a dialog, new and changed ones checked; only those you leave checked are saved, with **Apply**, and your filters and watched patterns stay as they are. It needs the project trusted.

<!-- tab: Live -->

- **Live** is the Logs page's first tab. New lines arrive as they're written, the newest at the bottom. Task Proxy keeps the last 20,000 lines of each source.
- **Levels**: Errors, warnings and information are marked with a bar of their colour, read from words such as `ERROR`, `[warn]` or `level=info`, from exceptions, or from a JSON line's `level`.
- **JSON lines** are shown as their fields, the message first.
- **Filter** by text (any case), by the **Level** chips (Errors, Warnings and errors, Info and up, Debug and up, or Every level), and by the **Since** chips (the last 15 minutes, hour, day or week, or Any time): the time a line says it was written, else when it arrived. How many of the lines kept the filter shows is at the left of the copy buttons.
- **Saved filters**: **Save as Filter**, at the end of the **Saved** chips, opens a dialog to name the filter shown; **Save Filter** keeps it as a chip, saved with the project's sources (a name already used replaces that one). Click a chip to filter by it again, and again to turn it off and see every line.
- **Copying**: Click a line to choose it, with Ctrl or Shift for more, then **Copy Selected**, or **Copy Shown** for every line the filter shows, to paste into a ticket, a commit or a page. What was copied is said under those buttons.
- **Links to lines**: **Copy Link** copies a link to the lines chosen (as `/logs?source=app&line=...&count=3`). Put it in a page, or in a commit or ticket read in Task Proxy, and clicking it opens Logs on that source with those lines chosen. Lines no longer kept here are searched for in **Search and Reports** instead.
- **Clear** empties the list; new lines arrive from then on.
- **Reading back**: The list keeps the newest line in sight as lines arrive, unless lines are chosen, so you can scroll up and read.

<!-- tab: Search and Reports -->

- **Search** the indexed sources with words (any case), `field:value` (a field holding it, such as `to:pat@example.com`), `field=value` (exactly it), `field:*` (any value), `-word` (not it), and "quoted words" together (a quote inside quoted words is written twice: `msg="said ""hi"""`). **Since** limits it to a recent time. The tab reads only sources marked **Index for searches and reports**, and says how far each has been read.
- **Count by** a field, such as `to`, `app` or `level`, lists each value with how many entries have it and their first and last time (the first 30 values). Click a value to add it to the search.
- **Over time** counts by hour, day, week or month as bars, the five values counted most in their own colours. Click a bar to see only its time, and **Every Time** to go back.
- **Entries**: How many were found, and the newest listed, marked by level. Click one to choose it, with Ctrl or Shift for more. Choose some to **Copy Selected**; **Export CSV** saves every entry found, with a column for each field, such as everyone emailed between two dates. An entry naming a file (an exception's `file`) has **Open File**, which opens the project's file of that path in Files. An entry a part's logs search finds (see Parts) has **Open** and the part's name (such as **Open Contact form**), which shows that part: its code, docs, tickets, scripts and recent commits. When the part has a ticket link to a plugin's Create page, **New Ticket in** that link's name opens it with the first line as the summary and the entries chosen as the description.
- **Reports**: **Save as Report**, at the end of the **Reports** chips, opens a dialog to name the search shown; **Save Report** keeps it as a chip, saved in the project's `.taskproxy/logs/reports.json` and committed with it. Click a report's chip to search it again, and again to clear the search. **Edit Report** (while a report is shown) renames it, and **Delete Report** there takes it away after asking; the entries are kept.
- **No sources indexed yet**: Until a source is marked **Index for searches and reports**, the tab says so and offers **Edit Source** on the source shown.
- Entry times are the ones the log wrote, as it wrote them; an entry without one has the time it was read.

<!-- tab: Watching -->

- **Watched patterns**: Open **Watched patterns** on the Live tab and click **Watch a Pattern**: type a pattern such as `Exception` and click **Watch**. A new line of the source shown that has it (any case) raises an alert in Task Proxy, at most one every ten seconds for each pattern. Each pattern's **Edit** (at its row's right) opens the same dialog to change it; **Stop Watching**, at the dialog's left, stops watching it after asking.
- **Runbooks**: Choose a page as a pattern's **Runbook** in its dialog (or **No runbook**), and its alert offers **Open Runbook**, which opens that page, such as the runbook for that failure.

<!-- /tabs -->
