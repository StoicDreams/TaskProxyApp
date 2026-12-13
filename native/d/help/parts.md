---
title: "Parts Help"
subtitle: ""
---

<!-- tabs -->
<!-- tab: Parts -->

- **Opening it**: Click **Parts** among the project's screens at the bottom of the navigation.
- **A part** is anything you look into as one: an app, a form, a service. The page lists them as cards under their groups, each with what it has, **Edit** and **Open**; the part opened shows beside the list, everything about it together. When the window is too narrow for both, one shows at a time, with a strip at its side that shows the other. With many parts, **Find a part** narrows them by name, group or description. With none yet, the page says what parts are, with **Add Part**.
- **Errors**: Its errors in the last 14 days, counted by day, from the logs indexed on the Logs page, with the newest listed. Its log search finds them, with `level=error` added. **Open in Logs** shows its search on the Logs page's Search and Reports tab. The other way round, an entry there that its search finds has a button that opens the part here.
- **Recent commits** that changed its code, from whichever repository holds it, nested ones included.
- **Docs**, **Tickets** and **Scripts** are buttons: a docs page opens, a ticket link opens its plugin's page, the app's screen or the web address, and a script runs in Terminals (asking first in a protected environment). With a ticket search, **Tickets** also lists the open tickets it finds, each opening in your browser.
- **Code**: Its files and folders, each with **Open in Files**. A pattern is listed as it is.
- **Edit** is at the right of a part's name in its view too. **Delete Part** is in the Edit dialog, beside **Cancel**: it asks first, and the part's code, logs and pages are left as they are.

<!-- tab: Adding Parts -->

- **Add Part** (at the top right of the page, or **Edit** on a part) opens a dialog where everything is chosen from the project's own, and nothing needs remembering. **Save Part** stays at its bottom right while the rest scrolls, and needs only a name.
- **About**: Its name, a group (Apps, Forms...; the groups other parts use are offered with a click) and a description of what it is, in markdown. Drag pictures, videos or other files from your file manager onto the description: each is copied into the project's `.taskproxy/files/part-<id>` folder and its markdown goes where you let go; the part's view shows them.
- **Code**: Go through the project's folders (click a folder to go into it, the path above to go back up) or type part of a path to search them, then click a file, or a folder's check button, to add it. Each one chosen shows as a chip with a button removing it. A pattern such as `site/forms/contact*` can still be typed and added with **Add “…” as typed**.
- **Suggestions**: Choosing a folder offers a name from it (**Name it …**), the scripts inside it (**Add script …**), and the project's pages that name it (**Add page …**). Each is added only with its own click; the close button beside them dismisses them.
- **Docs**: Find the project's pages by title or nav folder and click one to add it.
- **Scripts**: The project's PowerShell scripts (`.ps1`) are listed to click; type to narrow them.
- **Logs**: Choose a **Source** and a **Field** the log index knows, then click one of its values (with how many entries have it) to add it to the search, such as `form=contact`. How many indexed entries the search finds shows as you go. A search can still be typed in **Log search** (see the Logs page's help for what it takes). Only sources marked **Index for searches and reports** on the Logs page are searched.
- **Tickets**: **Ticket search** lists, in the part's view, the open tickets the project's ticket plugins (Jira, Azure DevOps) find by that search, everyone's, not only yours; the dialog shows the ones it finds now. **Add a link** offers the ticket plugins' pages and the app's screens, named for you; a web address (or an app route starting with `/`) can be added with a **Link name** and **Add Link** instead. A link to a plugin's Create page, such as `/plugin/jira/create?project=SHOP`, also gives the part's log entries **New Ticket in** its name, which opens it filled with the entries chosen.
- Parts are saved in the project's `.taskproxy/parts.json`, committed with it. A long list can be written by a script of the project's own, for example from its ORM definitions or a folder of forms: the file is plain JSON, `{ "parts": [ { "id", "name", "group", "description", "code": [], "logs", "docs": [], "tickets": [ { "name", "to" } ], "scripts": [], "ticketSearch" } ] }`.
- **With the AI Guide**: Tools' **AI Guide** tab (or **{key:ai.guide}**) offers **Suggest the project's parts** here: AI reads the project's folders, files that route, pages, log formats and scripts (secret values masked), and proposes parts with their code, group, docs pages, log search and scripts. They show in a dialog, new and changed ones checked with why; only those you leave checked are saved, with **Apply**.
- **Save conflicts**: When `.taskproxy/parts.json` changed since Parts read it (a pull, a teammate, another screen), a save doesn't write over it: the dialog closes and an alert under the header says so, your change kept until you choose. **Reload** (at the left, asked first) reads the file again, dropping your change; **Save Anyway** (at the right) writes your change over it.

<!-- /tabs -->
