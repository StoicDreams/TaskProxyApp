---
id: "6t9rkd3kjh"
type: "story"
name: "New features"
tags:
  - "problem:new-features"
order: "zm"
created: "2026-12-09T03:27:43Z"
updated: "2026-12-09T03:27:43Z"
problem: "a8v8h46gek"
solutions: ["2mxc70tszy", "50w8a73v3d", "h3xedymk3a", "x2dcbz9xy9", "nd45dx7dr7", "st7cay0vt5", "pg5p7c0mpq", "hd2pad7nm4", "fx3nav8tb2", "pn4spl1tvw", "sv8mn0wbtn", "ag9t0015tb", "lg7a1gd3pq", "bx5pub1ish", "mnj10jfsg3", "9yqz4ew3kw", "wv36wtwg4h", "atv4ajm15s", "2tnhfczrzw", "q80p06svzr", "5832pds2c7", "vvmy2eectp", "b2nx10wqpy", "dfadd1kttj", "g763418mty", "whmt4zznaj", "0ne24nn16e", "vfyzc3cxn5", "dmbk3z4mex", "7qza3gzf7m", "2kdgtwdk54", "pwfjzhtbvs", "y5aza4ga4t", "2m3knzgzkg", "1v0ymwd7xt", "wc75e06ytp", "qp7kkztrmj", "nrcbn5jvq2", "4q0s0yfybz", "9j0bfzmx2h", "qd9p9rngw2", "xr1tb8ke27", "reat9a75rw", "m7bj1e93n6", "fde6s7jaac", "xej38vza1w", "0efysjh6gs", "rxw1n61cex", "b2t1jfagfg", "751dkzmd0s", "8dydm0gcq3", "k7ah1w3xsv", "tf63apvk5z", "n3kn9twv69", "mcycr2aec0", "cnzp2afbkq", "k5q42kfxxd", "bp13j11c23", "wbks5gk1qg", "qkbdrz45qk", "1endbm5hhb", "12czmqzhdp", "p8kccd6yyd", "h5jednakx9", "jmcskhmned", "3hz2zmmd0p", "2k6ttbvtq9", "bk6t0r7q8p", "xyqwrsw3hq", "tskjwh878t", "cwsfp45peh", "crds4z8396", "pemkxrhyea", "ce8p60nt5q", "scvsnywth2", "q7m2c9v4hk", "rd6zsax80g", "8a12pyvwjm", "w8fh61b6dc", "dz3xdv20sj", "mtvrfpyqxk", "75rr5wa1vx", "q0v298ceww", "w833nveb2p", "52e4d163mw", "wf4ecaz5d0", "d1xr6cphp3", "8tsw4nr8zq", "5kqqs182ak", "gynfpy66k8", "59b33eqt7c", "b69f2w8s4v", "hcx5be9264", "meyqnnrccv", "avwd9zvkhw", "wgdcw4ehg9", "srv58jm6hr", "615z3ned2p", "795twc1d3g", "3jfn8af923", "vnfzthn7x2", "v06m440e9s", "t6en0jjpyq", "8syzqrnrrt", "0f9vns5k2d", "eb7y34ve2n", "tjxkew7hhd", "smq0m2nfym", "p0x0g19c1q", "3ycp9z24sa", "7c2k9mpdrw", "64m1tra6qe", "nj2vp62b92", "ke3mrgm6rn", "dkx7bngpj1"]
---

## Implemented

### AI Guide: help on every page, next to Search

#### Summary

(2026-12-08, Erik: an **AI Guide** button next to Search, available everywhere, with page-specific help and general help.) A header button and floating panel: **On this page** offers guided actions that propose changes reviewed in a dialog before saving (Setup: build the requirements; Services: suggest services; Parts: suggest parts; Triggers: suggest triggers; Runbooks: draft a runbook; Agents: suggest agents), and **Ask** answers questions with the page's context (its screen, help, project and page content, secrets masked). A new **AI Guide** integration in Settings' Use AI For.

#### Testing

Check by hand in the running app, with a provider set up and **AI Guide** turned on in Settings, AI, Use AI For:
- With a project open, the sparkles button sits beside Search; it (and **Ctrl+Shift+I**) opens the AI Guide over the page. Move it by its header, size it by its corner, close it and open it again: it's where you left it.
- With AI Guide off in Use AI For, the panel says so with **Open AI Settings**, which opens Settings on its AI tab.
- On Services, Parts, Triggers and Agents (in a trusted project), the card's button asks AI and opens a dialog of proposals: new ones checked with why, changed ones with what changes. Uncheck one, **Apply**: only the checked ones are saved, and the screen shows them. **Cancel** saves nothing.
- On Setup, the card builds the requirements (the Setup page's own dialog); on Runbooks, it opens Draft a Runbook with AI.
- On Files, Logs or a project page, there are no cards, only Ask.
- Ask a question on a project page: the answer knows the page and the screen. Ask a follow-up: it remembers the first. A link such as Setup in the answer goes there.
- Settings' help has an AI Guide tab, and each of those screens' help mentions it.

#### Notes

Tests: services `ai_guide::tests`, each area's `the_guides_*` and `the_guide_proposes_services_without_saving`; native `ai_guide::tests`, `the_ai_guide_proposes_{services,parts,triggers,agents}_and_saves_only_those_checked`, `shell::tests::the_headers_ai_guide_opens_its_panel_with_each_screens_actions`.

### Website loops broken by the UI overhaul

#### Summary

Recording every website loop after the UI overhaul: 67 recorded, 5 failed (`files-search`, `git-review`, `page-import`, `github/actions`, `commit-ticket`) because labels or roles they look for changed. Each is fixed in the app (with a regression test) when something users need was lost, else its steps in `native/src/record.rs` follow the new UI, and each is recorded again to check.

## What was wrong

- `git-review`, `page-import` (and, silently, `ai-commit-message` and `ai-page-draft`): the AI command ran in PowerShell, which the recordings' played computer doesn't have, so AI answered "PowerShell is needed". The recordings now play PowerShell answering the demo's replies (`demo::play_ai`), and the AI loops fail instead of waiting quietly when no draft comes.
- `commit-ticket`: a bug in the app. With the Tickets panel open, the Git Controller's Commit was cut off at the window's bottom and couldn't be reached. The commit column now scrolls when it's taller than the window, the changed files keeping at least 160 high (regression test `commit_scrolls_into_reach_when_the_column_is_taller_than_the_window`).
- `github/actions`: the header's new Search button came first, so the loop opened the Search panel instead of searching the log. It now clicks the Search on the log field's row.
- `files-search`: Files' own search is gone. The loop now uses Files' Search Every File, which opens the header's Search on All Files, searches `cartTotal`, and opens the first match in Files, marked.

#### Testing

- Watch the five loops after Publish re-records them: `files-search`, `git-review`, `page-import`, `github/actions`, `commit-ticket`, and also `ai-commit-message` and `ai-page-draft`, which showed no AI draft before.
- In the Git Controller, open Tickets on a short window and check Commit can be scrolled to and pressed.

### Agents' memory: recall by meaning with embeddings

#### Summary

(2026-12-08, Erik: "Add embeddings with fastembed for meaning-based recall".) Agents' `recall` finds a project's memory notes by what they mean, not only by their words: each note keeps an embedding made with fastembed on this computer, and recall ranks notes by similarity to the search, with word matches still counted.

#### Testing

Check by hand in the running app (a real build, with the network, so the model can download):
- Run an agent with `remember` in a trusted project and have it remember "deploy steps for prod: run Publish.ps1, then tag the release". The first time, the model downloads into the data folder's `fastembed` folder (about 90 MB; if emoji search already downloaded it, nothing more is fetched).
- Once it has downloaded, run an agent with `recall` searching "shipping a new version": it finds that note though no word is shared, and the answer has no "Searched by words only" line.
- Before the model is ready (a fresh data folder, or with the network off), `recall` finds notes holding every word of the search and its answer starts with "Searched by words only", saying why.
- Notes kept before this change are still found after a recall by meaning (they're given their meaning on that first recall), and none are lost.

#### Notes

Services: `services/src/services/embeddings.rs` (the app's one embedder, `Embedder` trait, loaded once, retried after a minute, never in a played build) and the memory in `agents.rs` (`remember` embeds, `recall` ranks by meaning plus a word bonus, embedding older notes in one batch). Help: `native/d/help/agents.md`. Tests: `agents::tests::recall_finds_a_note_by_meaning_with_no_word_in_common`, `the_searchs_words_rank_exact_matches_first`, `old_notes_are_embedded_on_recall_and_kept_losing_none`, `a_note_from_another_model_is_embedded_again`, `recall_without_the_model_matches_words_and_downloads_nothing`, the changed `agents_share_the_projects_memory` and `memory_is_encrypted_kept_from_before_and_loses_nothing_at_once`, and `embeddings::tests`.

### One embedding model for emoji search and agents' memory

#### Summary

Emoji search loads its own copy of the AllMiniLML6V2 model while agents' memory loads another through `embeddings.rs`, so both in use hold it in memory twice. Emoji search moves to the shared embedder, so the model loads once.

#### Testing

- Emoji search by meaning still works once the model downloads: in a project, open the Icons & Emojis picker and search a word no emoji's name holds, such as `love`; at first it matches names only, and once the model has downloaded (about 90 MB, once) hearts come first.
- The model is in memory once: use emoji search and an agent's memory (`remember`/`recall`) in the same run, and check Task Proxy's memory in the Task Manager grows by one model's worth (about 90 MB), not two.

### Terminals no longer shows a script that starts

#### Summary

(2026-12-08, Erik: "the Terminals panel has stopped auto-selecting a script that gets triggered to run.") When a script starts (a page's Run, a favorite, Files' Run, a Part's or Server's command, a trigger, Run Before Commit), Terminals should show its run: its terminal and its script. Found where that stopped, fixed with a regression test, and every path that starts a run checked.

What was wrong, and fixed:
- **The first script after starting the app could lose its place.** Until Terminals was first drawn, the kinds of script its list includes (Live, Saved, Page, Running...) weren't read yet. A script that started then turned on the kind that lists it, and the first draw put back the kinds saved from before, so the list no longer had the run and showed its first script instead. The saved kinds are now read before a run turns one on.
- **A Part's script opened Terminals without choosing its run.** It now opens on the script's run.
- **A screen that doesn't name the project (Files, Parts, Servers, Setup, Services, Triggers, Dependencies, Settings' installs) could get another project's run** of the same name (`scripts/build.ps1` in two projects). Terminals now looks for the open project's run, and waits for that one.
- **Run Before Commit never opened Terminals in the native app.** The web Git Controller opened it on the script when a commit of the repo shown started its script. The native one does that again.

Runs that start on their own (a trigger's schedule or file watch, a project service starting or restarting, an agent's `run_script`, Git Across Repos' scripts in many projects) don't open Terminals, as in the web app: only something you clicked does. They're listed in Terminals (Running, All Running) as before.

#### Testing

Check by hand in the running app, with Terminals closed after starting the app:
- Run a block on a page: Terminals opens on its run, its script beside the terminal. Do it again with Terminals open on another script: it moves to the run.
- With only Saved switched on in Terminals' list (Running off), restart the app and run a page block straight away: Terminals shows the run, and turns on the kind that lists it.
- Run a favorite, a script in Files, a Part's script, a Server's command and a trigger's Run Now: each shows its run.
- In the Git Controller, commit with a Run Before Commit script: Terminals opens on Before Commit while it runs.
- With two projects that both have `scripts/build.ps1` and a run of it in the other project, run it from Files: Terminals shows this project's run.

#### Notes

Tests: native `terminals::tests::a_run_shown_before_the_panel_is_first_drawn_stays_shown`, `terminals::tests::a_script_shown_without_its_project_is_the_open_projects_run`, `shell::tests::a_parts_script_run_opens_terminals_on_its_run`, `git::tests::run_before_commit_asks_to_trust_the_project_then_runs_the_script_with_its_values` (each fails without its fix), and `shell::tests::a_page_script_run_opens_terminals_on_its_run` (a page's Run through the whole window, with Terminals open on another script first).

### Settings without the sidebar of cards

#### Summary

(2026-12-08, Erik: "The sidebar that had the Application Updates only works when there's one or two items. It's bad design to shove a ton of things in a sidebar like that.") Settings' right-hand column of cards (Start With One Job, Team Notifications, Application Updates, Tray Icon, Screen Saver, Plugins) goes: each becomes a tab of its own (Team Notifications, Updates with Plugins, Desktop with Tray Icon and Screen Saver), the chosen tab gets the whole width, and Start With One Job shows as a strip across the top for a project until put away.

Then (Erik: "Use split_collapsing for the Settings to separate tabbed settings that have larger content to display and quick settings that have smaller footprints. The quick settings should display in a grid layout."): Settings is a split, as Terminals' Script | Terminal. On the left, the settings with more to them as tabs: Projects, Import, Team Notifications (only with a project open, in this computer's own window), Security Key, AI, Local Models, Keymap, Danger. On the right, the quick settings as cards in a grid (as many columns as fit, each card in the shortest column): Application Updates, Plugins (**Open Plugins**), Performance, Tray Icon, Screen Saver, with the app's links below. The bar between them drags; **View** at the heading's right shows one side at a time (kept in `app-settings-single`), the other behind a strip, as it does by itself when the window is narrow. Start With One Job is a strip across the top until put away.

#### Testing

Open Settings in the running app:
- Tabs on the left, quick settings cards in a grid on the right; drag the bar between them and the grid's columns follow its width.
- **View** shows one side at a time; the strip at the side shows the other. A narrow window does the same by itself.
- **Open Plugins** opens Tools' Plugins tab; Performance, Tray Icon, Screen Saver and Updates work from their cards.
- **Team Notifications** is a tab while a project is open.

### Fabric UI components in pages, with a Page Help section

#### Summary

(2026-12-08, Erik: "I want pages to support Fabric UI components such as split_collapsing and add a Page Help section that guides users on how to use these components in markdown content.") Page markdown gains components written as HTML comments, as tabs are: a split (side by side, either side alone when narrow, as Terminals' Script | Terminal), and the Page Guide gets a section on writing each.

Done: `native/src/page_layouts.rs` reads and draws four components, in pages, Files' and the Git Controller's Preview of page files, and the app's own pages and help: `<!-- split -->` with `<!-- pane: Name -->` (options `vertical`, `single`, `30%`, `400px`; sized to the taller pane's content up to 600, each pane scrolling past it), `<!-- columns -->` / `<!-- columns: 3 -->` with `<!-- column -->` (as many across as fit, the rest wrapping), `<!-- details: Title -->` (`(open)`), and `<!-- card: Title (icon: rocket) -->`, each closed by its own `/` line, nesting, code in them running and numbered as anywhere. The Page Guide has a **Layout** tab with each one's markdown and the component itself drawn below it.

#### Testing

- Open Help's Page Guide, Layout tab: the split, columns, details and card draw under their examples; drag the split's bar, narrow the window to see one pane with a strip for the other.
- In a project page, put a PowerShell block in a split's pane and run it: it runs and shows in Terminals as any other.
- Edit a segment with a component: the live preview draws it.

### Search and AI Guide named in the header, and pages padded from their edges

#### Summary

(2026-12-08, Erik: "I want the Search button to display Search next it its icon and the AI Guide button to display AI Guide on its button next it its icon." and "Content should always have some padding so buttons/text doesn't sit on edges.") The header's Search and AI Guide buttons show their names beside their icons (`icons::labeled_button`). Every page is drawn 16 points in from its left and right edges and 10 from its top and bottom (`shell::page_inner`), as Tools' panel already was, so no screen's buttons or text sit on the page's edge.

#### Testing

- With a project open, the header shows **Search** and **AI Guide** beside their icons, and the title still fits beside them.
- Open Setup with no requirements: **Add Requirement** sits in from the right edge; check a few other screens (Files, Git Controller, Settings, a page) look right with the padding.

### Page titles late, table cells cut off, nav folders forgotten

#### Summary

Three bugs (2026-12-08, Erik):
- **"The page titles are taking several seconds to update when a new page is loaded."** In the Linux window each part (header, nav, page, favorites, Tools) draws on its own; after a click in the nav only the page and Tools drew again, so the header kept the last page's title until something else drew it. A click in any part now draws the header and favorites again too (`gtk_window::redraws_after`).
- **"Some table cells have content that's getting cutoff."** Dependencies' Newest column is now as wide as its widest version and its step's badge, and Notices shows as many notices as fit, then **+N** naming the rest (`widgets::badges_fitted`); a badge too long for its cell ends with "…" and shows the whole as its tooltip (`widgets::badge_fitted`), as Last Update's do.
- **"Folders, including ones from plugins, should remember their state."** Nav folders opened or closed by hand are kept per project on this computer (`_navOpen`) and read when the project opens.

#### Testing

- Click between screens and pages in the nav: the header's title changes with the page at once.
- Dependencies, Check: a dependency with several notices shows those that fit and **+N** (its tooltip lists the rest); the **major** badge is whole beside its version.
- Open the Jira folder, switch to another project and back, and restart Task Proxy: it's still open. Close it: it stays closed.

### The page area split into panes, several pages at once

#### Summary

(2026-12-08, Erik: "I want the Page view area to support splitting up into sections to hold multiple pages at once. The page title will display the title for whichever page currently has focus. Users should be able to drag-n-drop any page and split an existing panel the same way Files allow splitting to show multiple files. Open pages should be remembered per project.") The page area holds a tree of panes, as Files' split views do: each pane shows a page (a project page, a plugin page, or a screen), dragging a page (a nav link or a pane's tab) onto a pane's edge splits it, the header's title is the focused pane's page, and the panes and their pages are kept per project.

Also (Erik, 2026-12-08): once the page area is split, a page opened from the nav, Search or the header goes into a new tab of the focused pane instead of replacing its page; and the header has **Even Out Panes** left of Search while split, sizing every split so panes in a row share the width and panes in a column the height evenly.

## Done

- The page area is a tree of panes with tabs (`native/src/page_panes.rs`, the tree shared with Files in `native/src/panes.rs`). Each tab keeps its own page (a project page's unsaved changes, a plugin page, a screen); the focused pane's is the shell's, so the header's title, Help, Search, the AI Guide, Ctrl+S and the page's variables follow focus.
- Nav links (and the screens' icons at the bottom of the nav) drag onto a pane's edge to split it, or its middle to add a tab; pane tabs drag the same way, reorder in their bar, and have Close, Close Others, Split Right and Split Down. Nav right-click: Open in a New Tab, Open to the Side.
- A route shows in one tab at a time: going to one open elsewhere shows that tab (so Files, Git Controller and other single screens are in one pane only).
- Closing a tab whose page has unsaved changes asks first (Unsaved Changes); the line between panes sizes them; Even Out Panes evens them.
- A file in Files, like a page in the page area, shows in one pane at a time (Erik, 2026-12-08): opened from the tree while another pane holds it, it shows there and that pane gets focus; panes kept from before with one in two keep it in the first.
- The drag preview now shows while a page is dragged from the nav in the GTK window (the nav holds the pointer while dragging and its moves didn't redraw the page area, so it only flashed at the drop).
- Kept per project on this computer as `_pagePanes` (tree and focused pane), restored when the project opens.
- Websites in pages show from every pane; drafts from pages in two panes no longer undo each other; Run On choices stop listening once let go. Help: the page guide's "Pages side by side" and Documentation & Navigation's "Pages Side by Side" tab.

#### Testing

- Drag a page from the nav onto the right edge of the page area: the preview shows while dragging (GTK window), and the page opens in a new pane on the right; try top, bottom, left and the middle (a new tab).
- Click in each pane: the window title follows the pane clicked, and the focused pane is outlined.
- With the area split, click a page in the nav: it opens as a new tab of the focused pane; click one already open in another pane: that pane gets focus.
- Edit a page in one pane and another in the other pane; both keep their unsaved changes, and Ctrl+S saves only the focused one.
- Close a tab with unsaved changes: Unsaved Changes asks first; Leave Without Saving closes it and the changes come back when the page opens again.
- Drag a pane's tab to another pane's edge or middle, reorder tabs, and try the tab menu's Split Right and Split Down.
- Drag Files into one pane and the Git Controller into another; go to Files from elsewhere: the pane with Files is focused rather than a second Files opening.
- Make three panes with uneven sizes and click Even Out Panes (left of Search).
- In Files, split into two panes, then open from the tree a file the other pane shows: that pane is focused on it, and the file is not added to the focused pane.
- Close and reopen the project (and restart Task Proxy): the panes, tabs and focus come back.
- A page holding a website block, shown in a non-focused pane: its website shows in place.

### Start the screen saver from the header

#### Summary

(2026-12-08, Erik: "Next to the Save button I want a button to enable the current screen saver.") A moon button beside Save, **Start Screen Saver**, starts the screen saver chosen in Settings (its name in the tooltip), as Settings' Start Now does; from a remote screen it starts on this computer's screens.

#### Testing

- Click the moon beside Save: the chosen screen saver shows on every monitor; a key or the mouse brings the screens back.
- Choose another saver in Settings' Screen Saver card: the button's tooltip names it, and it starts that one.

### The AI Guide in Tools

#### Summary

(2026-12-08, Erik: "Move the AI Guide to the Tools") The AI Guide is a Tools tab (sparkles, after Alerts) instead of a header button over the page: the screen's guided actions and the conversation beside the page, following the screen shown. Ctrl+Shift+I (its key) opens its tab, or closes Tools while it shows. Each screen's conversation is kept while switching tabs, until another project opens. The help for it and every screen that offers guided actions says where it is now.

#### Testing

- The header has Search, and no AI Guide button.
- Tools shows an **AI Guide** tab; open it on Setup, Services, Parts, Triggers, Runbooks and Agents: each offers its own action, and a question asked gets its answer there.
- Ctrl+Shift+I opens it, and again closes Tools.

### AI Guide for Logs

#### Summary

(2026-12-08, Erik: "Add AI Guide support for Logs") On the Logs page, the AI Guide offers a guided action that reads the project (where it writes logs, its log configuration, its scripts and services) and proposes log sources (and formats where a log's lines need one), shown in the review dialog, only those checked saved, as Services, Parts, Triggers and Agents do.

## Done

- Tools' **AI Guide** offers **Suggest log sources** on the Logs page. AI is sent the project's log files and log folders (ignored ones too), its logging configuration (appsettings, NLog, log4j, logback, log4net, web.config, web server, compose and systemd files, cut short), environment files' log variables by name only, its scripts' lines that write to files, the saved servers, the log formats there are, and the sources listed now, every secret value masked.
- Its answer is read as sources that can be saved: a file or a folder (with a name pattern) inside the project, or a file on one of the saved servers over SSH (the server's host, user, port and key copied), with a format only when it's one the project has; each checked as saving checks it. Compared with the sources listed now by id, name or place; Apply saves only those checked, keeping filters, watched patterns and their runbooks.
- New log formats aren't proposed; a source gets one of the built-in or project formats, or none.
- Help: the Logs help's Sources tab and the AI Guide help name it.

#### Testing

- Open a trusted project that writes logs (for example one with Serilog or NLog writing to `logs/`), open the Logs page, then Tools' **AI Guide** tab: **Suggest log sources** shows. Choose it: the dialog lists the proposed sources, new ones checked, each with why.
- Uncheck one and choose **Apply**: only the checked ones are added to the Log source list, and your saved filters and watched patterns are still there.
- In a project with servers saved on the Servers page and logs on them, check a proposed SSH source fills that server's host and user.
- In a project that isn't trusted, the action says to trust the project first.

### Publish, plugin installs, Logs' levels and lines, dialogs, tables, Add Link

#### Summary

From Erik's reports, 2026-12-08:
- **"Also publish failed."** `services::tasks::tests::a_problem_is_renamed_tagged_and_published` overflowed its stack: `commands::run` holds a state for every command, too big for a test thread's 2 MB in a debug build. `from_window` and `from_browser` box it now.
- **Publish's log had every error line twice.** PowerShell's transcript writes a program's stderr twice when it runs in a script block. `Invoke-Check` now reads its errors with its output, as text, in all 33 repos' `Publish.ps1`; the shared `Scripts.Tests.ps1` (all 26 copies) checks each line is in the log once.
- **"I installed a plugin and it didn't show up after the install."** The list was read again at the same time as the install, so it came back without it. It's read once the install (or a turn on/off) is done, and the nav's plugin pages are read again.
- **"How does Logs detect the Level?"** Logs and the index (Search and Reports) each had rules of their own; both use `log_reports::level_in` now, which also reads `error:`, `error[E0599]:`, `warning:`, `fatal runtime error:`, `FAILED`, `has overflowed its stack`, PowerShell's `TerminatingError(` and non-zero exit codes.
- **Log lines** alternate their background; errors and warnings are tinted in their colour.
- **"Move Copy Shown button so it's inline with the other buttons"**: button rows at the right gave the last button a row of its own when the text measured a hair wider drawn than summed (`action_row`, every screen).
- **"dialog heights should have an autogrow feature"**: dialogs are as tall as their fields, up to the room the window leaves (FabricUI's new `scroll_area_fitted`, used by `DialogForm`, Import Pages and the Tasks conflict).
- **"All tables ... should have table and cell borders, and alternating row backgrounds."** FabricUI's tables (every `ui.table`) and markdown tables now draw a border round the table, lines between cells, and every other row shaded.
- **"Tasks Add Link Any is not showing Problems"**: it showed the first two dozen items in list order. It shows every match, problems first, then features, then solutions.

#### Testing

- Run Publish: it gets past the Rust tests; a failing step's log in `.logs/` has each error line once.
- Install a plugin from Available or a folder: it shows in Installed at once, chosen.
- Logs on a publish log: Errors shows the `error:`, stack overflow, FAILED and TerminatingError lines; lines alternate shades; Clear, Copy Link, Copy Selected and Copy Shown sit on one row.
- Open Edit Item in Tasks: the dialog is just tall enough for its fields.
- Look at a table (Processes, Dependencies, Git Across Repos, a markdown table in a page): bordered, lines between cells, alternate rows shaded.
- Tasks, Add Link, Any: problems are listed first.

### VPN for a project

#### Summary

(2026-12-08, from the Tasks page; Erik: it's allowed, and he checks the company's profile.) Each project can keep a VPN that only Task Proxy uses: **VPN** among the project's screens (`/vpn`, help `native/d/help/vpn.md`). It's Task Proxy's own OpenVPN client (`services/src/services/vpn/`) with a network stack in the process (smoltcp), so no adapter, route or DNS changes on the computer and no admin rights are needed.

- **Profile:** **Import Profile** chooses the `.ovpn` in the desktop's file dialog; it's kept encrypted in the data folder, never in the project. The username is saved with the project on this computer; the password is a secret variable chosen from a list, or asked each time; a one-time code is asked when the profile has `static-challenge` or the server answers with a challenge.
- **Connecting:** on demand (a database query whose server the VPN reaches, or **Connect**), and off after the minutes unused chosen (15 by default) or with **Disconnect**. The page shows how long it's been connected, its address, the routes and DNS pushed, and why it ended (the server's HALT or RESTART, silence past ping-restart, or a refused password), and the desktop notifies when a session ends.
- **Through it:** database queries (PostgreSQL, SQL Server and MySQL) whose host is in the pushed routes, or a name the VPN's DNS knows, go through a port forward of their own, TLS still checking the database's own name. **Port forwards** (`127.0.0.1:<port>` → host:port, made in a dialog from the project's database connections or typed) are for other tools. Not through it yet: request blocks, log sources (SSH or files), scripts, and SurrealDB (HTTP); a script can use a port forward.

**Supported:** `remote` (several, tried in order), `proto udp` and `proto tcp-client`, `port`, `remote-random-hostname`, inline `<ca>`, `<cert>` and `<key>`, `<tls-crypt>`, `cipher`/`data-ciphers` with AES-256-GCM, `auth-user-pass` (username and password sent in key method 2), `static-challenge` and the server's CRV1 challenge, `reneg-sec`, `verify-x509-name` (name, name-prefix, subject's CN), the server's certificate checked by chain against `<ca>` with its server purpose (`remote-cert-tls server`). From the server: `ifconfig` (subnet and net30), `route`, `route-gateway`, `redirect-gateway`, `dhcp-option DNS`/`DOMAIN`, `dns server ... address`, `peer-id` (P_DATA_V2), `cipher`, `ping`, `ping-restart`, `key-derivation tls-ekm` and `protocol-flags tls-ekm` (else OpenVPN's PRF), `auth-token`/`auth-token-user` (used for new keys), `push-continuation`, `comp-lzo no` and `compress stub`/`stub-v2` framing, `tun-mtu`. New keys when the server asks (soft reset) and after `reneg-sec`, the old key kept for 60 s; EXIT sent on Disconnect.

**Not supported:** SAML (`auth-federate`, AWS's browser sign-in), `tls-auth`, `tls-crypt-v2`, ciphers other than AES-256-GCM, real compression, IPv6 inside the tunnel, HTTP and SOCKS proxies, PKCS #12 and certificates in separate files, `dyn-tls-crypt` (not offered, so the server doesn't use it), and a `static-challenge` code on later new keys when the server pushes no `auth-token` (the code isn't asked again: the session then ends at its first new key).

**Check by hand** (on the real AWS Client VPN profile):
- Import the profile from the AWS VPN Client: it reads (the page's summary shows the endpoint, UDP or TCP, tls-crypt and username and password), or says which directive it can't use.
- Choose the password variable, save, and **Connect**: it connects, showing the address, routes and DNS AWS pushes. If it doesn't, note the message (a TLS error, a refusal, or no answer) for the fix.
- Run a query block against the Test database with the AWS VPN app off: it connects by itself and answers; the rest of the computer still can't reach the database.
- Add a port forward to the Test database and connect a SQL editor to `127.0.0.1:<port>`.
- Leave it unused past the idle minutes and see it disconnect; leave it connected past an hour to see new keys made without a drop (AWS's `reneg-sec`), and past AWS's session timeout to see the session-ended notice.
- If AWS asks for MFA, see the code field by **Connect**.

### Processes: the Task Manager renamed

#### Summary

(The first step of the Tasks page's "Tasks: a built-in task system", so "Tasks" means only that.) The Tools tab that lists the computer's processes is **Processes** now (id `processes`, `Panel::Processes`, `native/src/processes.rs`). Its choices are kept in `app-processes`: until they're first saved there they're read from the Task Manager's `app-task-manager`, which that save removes. A Tools tab kept as `tasks` in a project (`_toolsTab`), or asked for by it, opens Processes (`shell::tool_id`). The command that lets go of the list is `close_processes`; the services file keeps its name (`services/src/services/task_manager.rs`). The website's tutorial is `/tutorials/processes`, with `web.config` redirecting `/tutorials/task-manager`; its loops are renamed `processes*` and are re-recorded by the next Publish, since they still show "Task Manager".

**Check by hand:**
- In a project where Tools was last left on the Task Manager, open Tools: it opens on **Processes**, with the filter, pace and saved filters chosen before.
- Change a choice in Processes, restart, and see it kept.
- After the next Publish, the website's loops (`processes`, `processes-search`, `processes-tree`, `processes-stop`, `processes-filter`, `tools-drawer`, and any showing the Tools tabs) say **Processes**; `https://www.taskproxy.com/tutorials/task-manager` goes to `/tutorials/processes`.

### Parts: a dialog with choices

#### Summary

(2026-12-08, Erik: "expecting users to hand type every detail adds a lot of friction".) The Parts page lists parts as cards by group, each with what it has and **Open**, **Edit** and **Delete** (asked first); with none, a card explains parts and offers **Add Part**. A part's view has **All Parts**, **Edit** and **Delete** above it. **Add Part** and **Edit** open a dialog sized to the window, its sections scrolling and Cancel and Save Part always below:

- **About**: name, group (the groups in use offered with a click), description.
- **Code**: the project's files and folders, gone through as a tree or searched, chosen as removable chips; a pattern can still be added as typed.
- **Suggestions**: a code folder chosen offers a name from it, the `.ps1` scripts inside it, and the pages naming it (`parts_suggest`), each added with its own click.
- **Docs**: the project's pages found by title and nav folder. **Scripts**: the project's `.ps1` files.
- **Logs**: a source and field from the log index, then its values with their counts, added to the search; a live count of the entries the search finds.
- **Tickets**: the open tickets the ticket search finds, shown as you type; **Add a link** offers the ticket plugins' pages and the app's screens, or a named web address.

The pickers are shared (`native/src/pickers.rs`: `PathPicker`, `PagePicker`, `chips`, `Ask`) over the new `project_paths` command (`services/src/services/project_paths.rs`). `.taskproxy/parts.json` keeps its format.

**Check by hand:**
- Add a part in a real project: go through its folders, choose a folder and accept some of its suggestions, pick a page, a script, a log value (with logs indexed) and a ticket link; Save Part; then Open, Edit and Delete it.
- The dialog on a small window: the form scrolls and the buttons stay in sight; long paths in chips end with "…" and show whole as a tooltip.
- The ticket preview with the Jira or Azure DevOps plugin set up.

### Logs: Add Log Source as a dialog with a folder picker

#### Summary

(2026-12-08, Erik: "I should not be typing in a folder".) **Add Log Source** and **Edit Source** open a dialog (`native/src/logs_source.rs`): a file or folder is chosen with the shared picker, going through the project's folders or searching them, what git ignores included (as logs usually are), the name filled from it while empty; a typed path stays below for one outside the project. **Files followed, by name** offers the patterns (`*.log`) and names of the files in the folder chosen. SSH offers the project's saved servers (from the Servers page), filling host, user, port and key file. Plugin logs and the format are choices as before. **Delete Source** is in the dialog, asked first.

**Check by hand:**
- Add a file source and a folder source from a real project's logs folder (one git ignores), and an SSH source from a saved server; follow each.
- A file outside the project typed as `~/...` still saves and follows.
- The dialog on a small window: its fields scroll, its buttons stay in sight.

### TaskProxy.com: fewer steps, job by job

#### Summary

(2026-12-08, from the team feedback on the Tasks page.) A new page on TaskProxy.com, **Fewer Steps** (`/fewer-steps`, under Who It's For, and linked from For Teams), counts each job a team does by hand twice: the steps today with VS Code, GitKraken, Azure DevOps, MobaXterm, OneNote and TeamDynamix, and the steps in Task Proxy, each with a loop.

| Job | Today | Task Proxy | Loop |
|:---|:---:|:---:|:---|
| Check a server's logs | 6 | 3 | `logs-server` |
| Did an email go out? | 6 | 3 | `logs-search` |
| Keep a doc up to date | 5 | 3 | `docs-stale` |
| Link a commit to a ticket | 6 | 3 | `commit-ticket` |
| Follow a runbook | 6 | 4 | `runbook` |
| Find where something is written | 2 | 1 | `search-everywhere` |

The loops are in `native/src/record.rs`, with the demo's ColdFusion logs, played SSH server, TeamDynamix tickets and runbook page in `demo.rs`.

**Check by hand:**
- Read the page as someone on that team would: is each count fair to their tools, and is any step missing on either side?
- Play each loop on the page (or in `webapp/root_files/video/loops/`) and check it shows what its section says.
- `commit-ticket` reads the TeamDynamix plugin's `plugin.json` from the TaskProxyPlugins checkout beside this one, as the Jira loops do.
- The page's table and its six loops at phone width.

### Keymap as a table

#### Summary

(2026-12-08, Erik asked.) Settings' Keymap tab is a table: **Action**, **Where** and **Keys**, each sortable by its header, and then Add (Done and Cancel while you press keys) and Reset. A key the system or Task Proxy keeps for itself shows a **!** with why. The search box above still filters the rows. **Check by hand:** how it reads at your window's width.

### Search

#### Summary

(2026-12-08)

**Opening it:**
- The header's magnifying glass, left of the environment, or Ctrl+Shift+F (`search.open`, everywhere) opens a floating panel over the page.
- It grows open, moves by its header, sizes by its corner, and keeps its place (`app-search-panel`). Escape or the button closes it.

**Where it searches:**
- This Page, All Pages, This File, All Files and Pending Changes, chosen per project (`_search`). An option that doesn't apply isn't shown.
- Match Case, Whole Word, Pattern, and files to search or leave out.
- A page is never listed twice: with All Pages on, All Files leaves `.taskproxy/pages/` out.

**Results:**
- It searches as you type, once typing pauses, through the services' `project_search` (View, off the window's thread), and lets an older answer go.
- Results are grouped with counts. Up, Down and Enter move and open; the panel stays open.
- A result opens the page scrolled to its segment (`Pages::reveal`), the file in Files at the match, or the change in the Git Controller.

**Secrets:** every known secret value is masked before searching, so a secret is never found or shown.

**Files' own search is gone:** its **Search Every File** button opens this one on All Files, with the editor's selection.

**Fixed while there, with a regression test:** plugins had no repository in a project that is itself the repository. Their `currentBranch` came back empty, and so would the ticket timer's "Move the timer with the branch".

**Not done:** Variables, Terminals' output and Navigation as places to search, which the task lists for later.

**Check by hand:**
1. Search with each place on.
2. Open a page result far down a long page, and see it scrolled to.
3. Open a pending change.
4. Search from a remote browser.

### TeamDynamix plugin

#### Summary

(2026-12-08, new in TaskProxyPlugins: `plugins/teamdynamix`, spec 0.1.7; publish it.)

**Settings:**
- **Server** (a server variable, needed for this plugin; a path with `SBTDWebApi` uses the sandbox).
- The ticketing app's number.
- **User name or BEID** and **Password or web services key**: a BEID signs in with `auth/loginadmin`, a user name with `auth`. They're two settings, not four, because every declared variable has to have a value for the plugin to show.

**Pages:** My Tickets (or everyone's), and a ticket beside the list. The ticket shows its feed, a comment box, a status change, and Start Timer.

**Ticket exports:**
- `tickets`: the reference is `TDX#12345`, the plugin's own, since TeamDynamix doesn't link commits.
- `ticket_commit` adds a feed note, and changes the status with `moveTo`. `ticket_moves` lists the statuses it can move to.
- `ticket_comment` adds a feed entry.
- `ticket_time` adds a feed comment, "Spent 1h 30m: …". TeamDynamix's Time API needs a time type, so real time entries aren't done.

**Check by hand** against a real TeamDynamix. None of this was checked against one:
- The status class numbers (New 1, In Process 2, On Hold 5) for open tickets.
- The feed and ticket field names, and the ticket link's address.
- Signing in both ways.

### Logs from a service, through a plugin

#### Summary

(2026-12-08; plugin spec 0.1.7 adds the `logSources` contribution. Publish the SDK.)
- **The exports:** a plugin lists the logs it reads from its service (`log_sources`) and gives a log's new lines from a cursor (`log_lines`).
- **On the Logs page:** a source can be **From a plugin**. It's followed every 5 seconds from its cursor, and indexed for Search and Reports with the cursor kept, so a restart reads on.
- **Trust:** a project's plugin sources wait for it to be trusted, as sources outside its folder do. A browser can't add one through the Logs page.
- **No plugin uses it yet:** Azure App Service and Application Insights each need a plugin.

**Check by hand** once a plugin reads logs: add its log, follow it, and index it.

### Agents: new tickets, coding agents, memory, and more tools

#### Summary

(2026-12-08; plugin spec 0.1.7 adds `ticket_comment`. Jira, Azure DevOps and GitLab answer it; publish them with the SDK.)

**When they run:** a trigger's `tickets` (a search, `*` for any, `ticketsEveryone` for everyone's) runs for each new ticket.
- The plugins are asked every 5 minutes. The first look only notes what's there.
- An agent's job is told what started it ("a new ticket PROJ-12: …").

**Tools:**
- `comment_ticket` comments through the ticket's plugin. `list_tickets` now names each ticket's plugin and key.
- `run_page_script` runs a page's PowerShell block, by the page's title and the block's title or number, filled with the values it gives, as the Run button does. It waits for its end, and asks first in a protected environment.
- `remember` and `recall` are a project's memory, shared by every agent and model. It's kept in Task Proxy's data folder (`agent-memory/`), secrets masked, at most 2,000 notes, found by words, newest first.
  - I didn't use an embedded SurrealDB, as the task suggested looking into: a file is enough for notes found by their words, without SurrealDB's large dependency tree. Worth revisiting if memory needs search by meaning.

**Coding agents:** `"coder": "claude-code"` or `"codex"` hands the agent's instructions to that program.
- It runs in a git worktree of its own (in the data folder) on a new branch `agent/<agent>-<job>`, from the checked-out commit.
- The task is passed quoted, so nothing in it runs. Claude Code runs with `--permission-mode acceptEdits`, Codex with `exec --full-auto`.
- What it changes is committed on the branch, and the worktree goes. Stop stops its run.

**Check by hand:**
1. A coding agent with Claude Code installed: read its branch in the Git Controller.
2. A ticket trigger running an agent on a new Jira issue.
3. An agent commenting on an issue.

### Agents: a manager for them

#### Summary

(2026-12-08, after "I don't see any new UI for managing agents".) The Agents page (Tools, Agents) is now where agents are made and run.
- **A table of agents:** who does each (a model and its tools, or a coding agent), when it runs on its own, **On Here**, and **Run**, **Edit**, **Delete** (to the trash, asked first).
- **New Agent / Edit** open a form for everything in the file: name, instructions, who does it (Settings' models or a coding agent on this computer), tools, which tools need no asking, step and token limits, and when it runs on its own.
- **On its own:** at a time each day or every so many minutes, when the project opens, after a pull, checkout or commit, when files change, for new log entries, when a pipeline fails or passes, or for each new ticket. The agent's file is shared, so it runs only on the computers it's turned **On Here** on (kept per project on each computer), never on every computer at once.
- **Jobs of** shows one agent's jobs.

**Check by hand:**
1. Make an agent with New Agent, run it, then edit it.
2. Give one a time a few minutes ahead, turn it On Here, and see it run.
3. Delete one and find it in the trash.

### Runbooks: who to tell

#### Summary

(2026-12-08)

**The `taskproxy-tell` block:** `who`, `how` (`channel`, `email` or `copy`), `to` for an email, and `message`.
- The message is drafted from the page's values and can be edited before it goes. It's kept only once edited.
- **channel** sends it to the project's Team Notifications webhook, with secrets masked (`team_notify_send`, Work).
- **email** opens the mail app (a `mailto:` address).
- **copy** copies it.
- In a runbook's run, the step notes "Told … at …".

**Fixed while there, with a regression test:** a script run from a runbook step was credited to the step after it. Code blocks are numbered from 1 as drawn, but they were looked up from 0.

**Check by hand:** a runbook step with a channel tell, and Team Notifications set up.

### Stale pages: It's Still Right

#### Summary

(2026-12-08, from Erik's question about the warning on FabricMedia's Publish page.) The warning ("This page names files changed since it last changed…") could only be cleared by changing the page. A page naming a file that changes every release (`Cargo.toml`) brought it back after each one.

**Suggest an Edit** beside it sends Write with AI the page and its named files' diff since the page last changed (`docs_stale_changes`, View, at most 60,000 characters), to draft the update; check and save it, or Revert. **It's Still Right** beside it notes `checked: <day>` in the page's front matter and saves it, so the page has changed after the files it names. It's offered only when the page has no unsaved changes, which it would save with it. **Check by hand:** FabricMedia's Publish page: click It's Still Right, and commit.

### Dependency updates: release notes, a branch, and the tests after

#### Summary

(2026-12-08)

**Before updating:** **Update … in Range / to Newest** first shows the release notes between the version used and the one chosen (`dependency_notes`, View).
- The registry names the package's repository: npm's document, crates.io, PyPI's `project_urls`, or a NuGet nuspec.
- Notes come from that repository's GitHub releases, newest first.
- **Read More** opens the changelog, or the releases page.

**Choices,** kept per project (`_dependenciesUpdate`):
- **On a Branch of Its Own** makes `git switch -c deps/name-version` first, and drafts the commit message (`Update name from a to b`).
- **Run the Tests After** runs `npm test`, `cargo test`, `dotnet test` or `python -m pytest` in the file's folder after the update. The run's exit code is theirs.

The row shows **Updated**, **Updated, tests passed**, or a failure once its run ends. **Update N in Range** still updates them all at once, with no branch or tests.

**Check by hand:** update an npm package with both choices on, and read its notes.

### Time on tickets: the branch, Start Timer, and the remaining estimate

#### Summary

(2026-12-08; plugin spec 0.1.7 draft; Jira and Azure DevOps plugins updated, publish them with the SDK.)

**Following the branch:**
- A ticket chosen or timed in the Git Controller is linked to the branch checked out (`app-ticket-branches`).
- With **Move the timer with the branch** on (`app-ticket-follow-branch`), checking out a branch linked to another ticket moves the timer there. The time so far goes to the day's entries.
- The branch is read every 2 seconds, off the window's thread.

**Start Timer from a plugin:** the new `timer.start` host action. Jira's issues offer **Start Timer** where Task Proxy has spec 0.1.7.

**The remaining estimate:**
- **Lower the remaining estimate** is on by default, in the Log Time dialog and the day's entries (`app-ticket-lower-remaining`). It's sent as `ticket_time`'s `lowerRemaining`.
- Jira logs with `adjustEstimate=auto`, or `leave` when it's off.
- Azure DevOps lowers Remaining Work only when it's on.

**Check by hand:**
1. Start a timer on a ticket from the Git Controller.
2. Check out another branch linked to a second ticket, with following on, and see the timer move.
3. Click Start Timer on a Jira issue.
4. Log time with the estimate switch off, and see Jira's remaining estimate unchanged.

### Plugin spec 0.1.7: a server of your own, and GitLab self-hosted

#### Summary

(2026-12-08, draft. Raise nothing else: `SPEC_VERSIONS` is now 0.1.7.)

**Server variables:** a declared variable with `"server": true` names a server of the user's own that the plugin may reach, as well as its `hosts`. The rules:
- https only, on the port the value names (`manifest::server_of`);
- never a secret;
- optional for a project to count as set up.

This is in `spec/0.1.md` §13 and the spec README.

**GitLab plugin:**
- Its **Server** setting (`gitlab_server`) points it at a company's own GitLab.
- Project remotes are matched on that server over https, `git@` and `ssh://` (with a port).
- The token is only ever sent there. Empty means gitlab.com.
- Its manifest now lists spec `0.1.7`, so releases without it keep the plugin's earlier version.

Publish the SDK's spec docs and the GitLab plugin.

**Check by hand:** a self-hosted GitLab, with its address in Server, listing issues.

### GitLab: issues, merge requests and pipelines

#### Summary

(2026-12-08, in TaskProxyPlugins' GitLab plugin; publish it. The plugin now declares `"ai": ["write"]`.)

**Issues:**
- Filters: search, whose (yours or anyone's), state, labels and milestone.
- An issue opens beside the list, with its description, comments and pictures. Pictures come only from the project's uploads on gitlab.com.
- Title, description, labels and state are edited in place, and comments added.
- **New Issue** names the branch checked out.

**Merge requests:**
- Opened beside the list: commits, the description, and changes file by file with threads beside their lines.
- Reply, Resolve, comment on a line, or comment on the whole merge request.
- **Merge** merges now when the pipeline passed. If it's still running, the merge waits for it to pass. If it failed, merging is refused, with the reason.
- The title and description can be drafted by AI.

**Pipelines:**
- Jobs listed failed first, with Retry.
- A job's log shows where it failed first, then its last 1,000 lines.

The token is only ever sent to gitlab.com.

**Check by hand** against gitlab.com:
- Pictures in an issue: the uploads API may need more than the Developer role.
- Commenting on a line.
- Merging once the pipeline passes. GitLab now prefers `auto_merge` to the `merge_when_pipeline_succeeds` used here.

### Triggers: the system's file events

#### Summary

(2026-12-08) File triggers follow the system's file events (the services' new `Os::watch_files`, with the `notify` crate, added to the notices). Before, they walked the project every 2 seconds.
- The project is read whole once. After that, only what the system says changed is looked at again (`triggers::apply_changes`): a new folder's files, a removed folder's files, and never `.git` or what `.gitignore` leaves out.
- Where the system can't watch (past Linux's limit of folders watched, for one), or its queue overflows, the project is read whole, as before.

Tests: played file events in `triggers::tests`, and the real ones in `e2e/tests/file_events.rs`.

**Check by hand:** in a large project with a file trigger, save a matching file and see it run.

### Azure DevOps: the sprint board and work items edited in place

#### Summary

(2026-12-08, in TaskProxyPlugins' Azure DevOps plugin; publish it.)

**Sprint Board** (page `board`):
- It shows the project's default team's current sprint, in one column per state category (Resolved only when a type has it).
- Each card shows its link, type, title, assignee, hours left and state. Choosing a state moves the card to that state's column.
- **Just mine** (kept per project) and Refresh are above the columns.

**Work items:** opened beside My Work Items or the board, where these are edited in place:
- Assigned To, from the team's members;
- Original Estimate, Remaining Work and Completed Work;
- Story Points, Effort or Size, where the type has them.

The token now also needs **Project and Team (Read)**, to list the team's members.

**Not done:**
- The board always uses the default team.
- Points are typed as numbers, not chosen from a list.

**Check by hand** against a real organization:
1. Move a card to another column.
2. Edit the assignee and the estimates.
3. Clear an estimate.

### Split views: the same file in two panes

#### Summary

(2026-12-08) A file shown in two panes keeps one editor (its text, undo and saving) and a view for each pane: carets, selections and scrolling (`Files::show_view`, with FabricUI's new `CodeEditor::take_view`/`put_view` and `EditorView`). An edit in one pane shows in the other, with that pane's carets clipped into the changed text. FabricUI must be published first. **Check by hand:** split a file into two panes, scroll and place the caret differently in each, type in one, and see the other keep its place.

### The Help bubble over the whole window

#### Summary

**Detach** in the Help panel's header (2026-12-07) opens the help in a borderless window of its own, which follows the page shown, moves by its header and sizes from its corner (through the system), and **Attach** puts it back open, **Close** closes it; detached when Task Proxy closes, it opens detached again. It asks to stay above other windows; on Wayland that's the window menu's **Keep Above Others** (Alt+F3), which KDE remembers. **Check by hand:** detaching, moving and sizing it on KDE Wayland and on Windows, and that it follows page changes.

The Help bubble and its panel move anywhere in the window again (2026-12-07), over the header, nav and Tools, as the web app's did; they still start in the page's corner. Linux draws them as floating surfaces of their own (FabricUI's new `Context::host_window_rect`). **Check by hand:** drag the bubble over the header and nav, open the panel there, and that clicks around it still reach what's under it. A bubble moved before is placed from the window's corner now, so it may sit a little off where it was left.

### Untrusted projects: fixes from review

#### Summary

(2026-12-08) A review of how project files from someone else's repo are handled found these. Each is fixed with a test.
- **Setup could run an untrusted project's own command.**
  - On Linux the step for the package manager (`linux-apt`, …) was picked, but only the project's plain `linux` step counted as its own. So a repo's `linux-apt` step was offered as Install/Update before the project was trusted.
  - A requirement's `min` went into a ready-made step as written (`"min": "8; iwr …"`). It's now used only when it's a version.
- **Log sources could read any file on the computer, or start ssh, just by opening the project.**
  - Opening a project indexes its sources. A repo's `.taskproxy/logs/sources.json` could name `~/.ssh/id_ed25519`, a path outside the project, a link from inside it to a file outside, or a server.
  - These now need the project trusted; until then the source says why it isn't read.
  - The Logs page's settings won't let a browser add or change a source that reads outside the project; it keeps the ones set up on the computer. This isn't a hard wall: a browser at Work in a trusted project can still write `sources.json` with Files, just as it can write a script and run it.
- **An agent's write through a link went where the link led.** A link `g` to `.git` let `write_file g/hooks/pre-commit` through, and a link to `.taskproxy` hid a settings write that should have asked first. Paths are now judged by where they really are.
- **Compose service names went into the command as written.** A service named `"db; iwr …"` would have run that in PowerShell on Start. Names compose wouldn't take are now left out.
- **No more whole-file reads:**
  - The dependency scan read every file in the project whole. It now reads only manifests and lock files, up to 20 MB.
  - An agent's `read_file` read the whole file; it now reads up to 1 MB. `search_files` skips files over 5 MB.

- **What an untrusted page reached on the web without asking:**
  - A local video's `poster: https://…` was downloaded on page open, telling its server this computer's address. Every download from the web now checks the project's choice.
  - A `taskproxy-website` block loaded at once, even at `http://127.0.0.1:…` or a router's address, with its scripts on. It now waits with **Load Website**, which turns on the same choice as **Load from the Web**.
  - An HTML file's Preview loaded the pictures and styles it named from any address. Previews now load only what's in the file itself.
- **What a View browser could see or start:**
  - A script or request preview, sent with any text naming a variable, showed a secret's first and last three characters, and a short secret whole. Browsers now see `***`, here and wherever run details show a secret's ends (`redact_text`).
  - **Check Again** on Setup (`setup_check`) runs each tool to ask its version, and a trusted project's own check commands, so it's now Work.
- **File dialogs from remote screens:** Settings' Keymap **Import** and Plugins' **Install from folder**, clicked from a browser, opened a file dialog on this computer's desktop. They're now hidden on remote screens.

**Check by hand:** open an untrusted clone whose `sources.json` names a file outside it, and confirm the Logs page says to trust the project. Then trust it, and confirm the file is read.

### Plugin sandbox: fixes from review

#### Summary

(2026-12-08) Each fix below has a test.
- **Redirects:** a redirect a plugin followed could lead anywhere: the user's router, a local dev server, or `169.254.169.254`. The plugin then got back what came from there. Redirects now never go to this computer or its network (loopback, private and link-local addresses, `localhost`, single-label names, and `.local`/`.internal`-style names). They still go to public hosts the manifest doesn't name, as GitHub's log downloads need.
- **Hosts:** an allowed host is reached only on port 443. Manifests can't name IP addresses. A plugin can't set `Host`, which could have sent the request to another site behind an allowed host's address.
- **Folder installs:**
  - A plugin from a folder could take a signed plugin's id, and with it the signed plugin's sign-ins, data and projects. That's now refused until the signed one is removed.
  - What's installed is the `plugin.json` the user was shown, not one swapped in since.
- **Time:** a call could run for ever by asking one address after another, since HTTP waits don't count toward its 30 seconds. A call now stops after 5 minutes in all.
- **Variables:** a plugin could declare a project's own `_` keys, getting `_environments` (every environment's values, secrets included). Those keys are now refused.

**Erik to decide** (one done):
- ~~Store per project?~~ Done (Erik: plugin data is saved per project). Each project's values are kept apart in `plugin-<id>.enc`. What was saved before is where each project starts, so nothing is lost. The SDK's and spec's wording are updated too, so publish the SDK with them.
- **Set up without the Plugins drawer?** A project counts as set up when it already has a project variable for every one the plugin declares, without anything done in the Plugins drawer, unlike what Docs/Plugins.md says. Should only sign-ins and the drawer's switch count?
- **Stricter redirects?** Should a redirect be allowed only to hosts the manifest names? That's stricter, but the GitHub plugin would have to list `*.githubusercontent.com` and `*.blob.core.windows.net`, and would need a plugin release.

### FabricMedia: fixes from review

#### Summary

(2026-12-08, in FabricMedia: publish it before a release.) Each fix below has a test.

**Files that ask for impossible amounts.** A damaged or crafted file could make the decoders reserve gigabytes, or panic on overflowing arithmetic, before reading a single sample. Each is now refused or capped:
- **MP4:**
  - a fragment claiming billions of samples is refused (`MOST_SAMPLES`);
  - sample times and durations saturate instead of overflowing;
  - `stsc` runs are sorted and read in step with the chunks.
- **FLAC:** the stream's claimed length no longer sets how much room is reserved ahead.
- **Vorbis:**
  - codebooks with no dimensions or too many values are refused;
  - the end-of-stream granule saturates.
- **Matroska:**
  - timestamps and padding saturate;
  - laced frames can't outnumber the bytes;
  - header stripping is capped at 256 bytes.
- **VP8 and VP9:** frames over 8192 × 8192 pixels are refused before any reference frames are made, and the decoder still decodes the next frame.

**FFmpeg's AAC (Linux).** Sound now takes its channel count from the decoder (`ac`) and checks each plane's size; a channel count the stream misreported used to read past a plane. The codec parameters are freed when a too-large stream is refused.

**Check by hand:** play a few MP4, WebM, FLAC and Ogg files in Files, to confirm nothing that played before is now refused.

### FabricRecorder: fixes from review

#### Summary

(2026-12-08, in FabricRecorder: publish it before a release; Faryn's recording uses it too.) Each fix below has a test.
- Output and input paths go to ffmpeg as `file:…`. Before, a name like `loop:1.mp4` was read as a protocol (`concat:`, `pipe:` and `http:` among them), and one starting with `-` as an option.
- An odd web width (`Encode::Web { width: 1279 }`) failed the whole encode, since x264 needs even sides. It's now made even.
- A video under 2 pixels on a side is refused with a clear error.
- A poster whose frame was the wrong size could truncate the old poster and still say it was written. Now nothing is sent.
- An `Encoder` dropped unfinished, after a failed write, left ffmpeg behind as a zombie. It's now waited for.

### FabricGtk: a window hidden and shown again

#### Summary

(2026-12-08, in FabricUI's FabricGtk.) Hiding a GTK window on Wayland frees its surface. An area that was unmapped in the same turn (a drawer closed, then the window hidden to the tray) kept its subsurface placed against the freed surface. When the window was shown again, restacking sent that freed surface to the compositor, a use-after-free in libwayland. Restacking now checks each area against the window's current surface and drops the stale ones.

This needs Wayland, so there's no unit test. **Check by hand** on KDE Wayland, with the tray icon on:
1. Open the Tools drawer and close it.
2. Hide the window to the tray at once.
3. Show it again.
4. Confirm the page and drawers draw, and the app doesn't crash.

### FabricUI: fixes from review

#### Summary

(2026-12-08, in FabricUI: publish it before a release)
- **Remote frames (another computer's screen, the website's viewer):**
  - A glyph atlas update with no size, too big, or a region outside its atlas went to the GPU as it was and crashed the viewer. A region of near-`u32::MAX` overflowed. Now refused (`AtlasUpdate::from_bytes`), and an atlas the GPU can't hold is skipped.
  - A damaged frame left its images half-changed. Images are now kept only once the whole frame is read, and are capped at 512 MB together.
  - The encoder's image scaling did its size arithmetic in `u32`.
- **FabricGtk:** with Mailbox presenting, the one-second fallback for a hidden window was never armed (the presenter was borrowed where it was read), so frames stopped while the window was hidden.
- **Keymap:**
  - An app chord (`everywhere`) finished while the code editor had focus never fired.
  - A chord stayed waiting through other keys (Ctrl+K, x, Ctrl+0 still fired).
  - Focus leaving the editor didn't end the app keymap's chord.
- **Animation:** `animate_bool_timed` jumped straight to the end when changed after a while with no frames (the Help panel opened with no motion). Harness gained `pass_time`.
- **Code editor:** links in hover and completion help did nothing. Now they're `EditorEvent::LinkClicked`, and Files opens web addresses.
- **Charts:** `chart_number` wrote `-0`; a chart narrower than its axis label drew bars of negative width.
- **Left as they are:** a closing popup's quads are copied each frame it shows (a small copy, needed to draw it going); a closing popup can show other glyphs for its 0.15 s if the atlas restarted meanwhile; hover help is measured as plain text.

### Fixes from reviewing the new code

#### Summary

(2026-12-08) A review of the code written 2026-12-07 and 2026-12-08 found these, each fixed with a test:

**Security**
- A browser could write a runbook record outside the project: the run's start time, sent by the caller, went into the file's name. Now only a time is taken.
- PowerShell quoting in the new code (servers' ssh, triggers, services, dependency updates, a script's terminal folder, Files' terminal, the script runner) doubled only `'`, not the typographic `‘ ’ ‚ ‛` PowerShell also ends a string at. One helper does it everywhere now (`common::powershell_quoted`).
- A dependency update ran a command as sent (`npm install (Start-Process …)` got through the filter). Now the services make the command from a dependency the file names and a version, and it asks first in a protected environment.
- A browser's page values could send a request block's secret to another host (`{API_URL}` set to theirs), and a value with a line end could add a header. Parts are now filled one by one, line ends refused, and from a browser the page's values can't change where it goes; a browser sees none of a secret in what was sent.
- An agent's file tools could follow a link out of the project or reach `.GIT`; writing a script or `.taskproxy/` now always asks; its `run_script` checks trust; a job stops when another project opens (its approval could run a script of the new one).
- A setup check of an untrusted project ran tools from the project's folder (where `rust-toolchain.toml` or `global.json` could name a program of the project's); now from the home folder.
- Triggers ran on their own in a protected environment, and Run Now didn't ask; a trigger could run in a project opened while its moment was worked out.

**Behaviour**
- Watched log patterns raised alerts (and told the team) again for the backlog each time a source was chosen; a project's log lines could land in another's.
- The daily dependency check, failing offline, ran again every frame.
- A request's answer, an import, or an AI-drafted runbook could land in the page or project opened meanwhile; a page's or runbook's AI request lost what was typed when it failed.
- Starting a ticket timer threw away the one going (its time is now kept with the day's entries); a time logged could stop a timer started meanwhile; the entries dialog couldn't close while sending.
- Alerts from triggers, Setup, Dependencies, the Git Controller, plugin pages and Remote Connections skipped the toast and the newest-first order.
- Team Notifications saved settings every frame just by being looked at; several screens showed an empty alert after opening a link.
- Servers' and Git Across Repos' deleting commands now ask for the environment's name typed.
- Answers for another project (parts, servers, ticket lists and format) are left out; agent jobs' leftovers are let go, and a running job is never dropped from the list.
- Work moved off the window's and runtime's threads: agents' file tools, a service's port and process check, the trigger git diff, `git_compact`'s sizes; the per-frame open project reads are now a cheap path read, and a request's JSON tree is read once.

### Plugins: fixes from review

#### Summary

(2026-12-08) A review of the new plugin code found, and these were fixed with tests:
- **GitLab and Azure DevOps:** a pushed commit's note (and a move or close) went to the project of whichever repo was selected then, not the commit's own repo's.
- **GitLab:** the branch card's pipeline was read from the list's answer, which doesn't hold it; the project's own address ended in a slash; a commit message or time comment with a line starting `/` (`/close the old path`) was run by GitLab as a quick action on the issue, and now shows as text.
- **Azure DevOps:** a refused token (203 and a sign-in page) read as a JSON error; project names with other `%` escapes than spaces 404ed; a commit's address went into the comment's HTML unescaped; one deleted work item failed the whole list (`errorPolicy=omit`); a process's own finished states (Completed category, not named Closed or Done) were listed as open.
- **Jira:** a search with a hyphen (`login-page`) was taken for a key and failed the search; a key typed for someone else's issue was never found (now looked up on its own).
- **Time logged:** GitLab (`add_spent_time`, with a note) and Azure DevOps (Completed Work up, Remaining Work down, with a comment) now log the header timer's time; before, they refused it.

### GitLab plugin

#### Summary

(2026-12-08, TaskProxyPlugins `plugins/gitlab`, version 0.1.0, spec 0.1.4 with 0.1.5's `pullRequests` and 0.1.6's `tickets`): one setting, a personal access token (`api` scope); the project comes from the project's git remotes on gitlab.com (https or SSH, subgroups too; self-hosted servers aren't reachable, as a manifest can't name their host). Pages **My Issues** (assigned to you, open), **Merge Requests** (open, those waiting on your review first with **Approve**) and **Pipelines** (recent, a failed or canceled one with **Retry**). Issues are tickets for the Git Controller as `#12`, with a note once the commit is pushed, and **Closed** as the move offered; Git Across Repos' Pull Requests tab opens merge requests (into the default branch, `Draft:` for drafts, answering one already open). The plugin's icon is `code-branch` (Web UI has no GitLab icon: add one to MyFiCDN if wanted). **Check by hand:** publish it, then a real gitlab.com project: the three pages, Approve, Retry, a commit for an issue with Sync, and a merge request from Git Across Repos.

### Azure DevOps plugin

#### Summary

(2026-12-07, TaskProxyPlugins `plugins/azure-devops`, version 0.1.0, spec 0.1.4 with 0.1.5's `pullRequests` and 0.1.6's `tickets`): one setting, a personal access token; the organization and project come from the project's git remotes (dev.azure.com or visualstudio.com, https or SSH). Pages **My Work Items** (yours, not closed), **Pull Requests** (active) and **Pipelines** (recent runs, failures marked). Work items are tickets for the Git Controller as `AB#123` (Azure links the commit), with a comment on the item once the commit is pushed; Git Across Repos' Pull Requests tab opens pull requests through it (into the repository's default branch, answering one already open). **Check by hand:** publish it (TaskProxyPlugins' publish.ps1 and a push), then a real organization: the three pages, a commit for a work item with Sync, and a pull request from Git Across Repos.

(2026-12-08) **My Work Items** changes a work item's state in place (a select asking for its type's states only when clicked, `state.options`/`state.set`, a JSON Patch of `System.State`), and **Pull Requests** lists each one's reviewers and votes (approved, approved with suggestions, waiting for the author, rejected, no vote yet; required ones marked). **Check by hand:** both against a real organization. Both plugins now contribute `gitBranchInfo`: the branch's newest pull request (Azure: state and reviewers' votes) or merge request (GitLab: state and its pipeline) under the Git Controller's branch picker.

(2026-12-08) **Azure Pipelines on the branch dropdowns:** a repo whose `origin` is in Azure Repos (dev.azure.com or `{org}.visualstudio.com`, https or SSH) shows its pushed commit's Azure Pipelines result beside it, as GitHub's and GitLab's do (`ci_status.rs`' `AzureDevOps`: the project's newest 100 builds, those of the repository and commit, the newest of each pipeline). A private project needs the Git Auth token with its Server set to that host (sent as Basic, as Azure DevOps takes a personal access token). **Check by hand:** a real Azure Repos project with a pipeline: running, failed and passed.

### Protected environments everywhere

#### Summary

(2026-12-08) A protected environment now also asks before the Git Controller's **Run Before Commit** (commit sent `confirmed`), and before Git Across Repos' scripts and commits (`repos_script`/`repos_commit` refused with each project's protected environment named, `live (shop)`, read from its saved values; the page asks and sends again `confirmed`); favorites of another project are checked too. A page script, request or Git Across Repos command that looks like it deletes data (`protect::deletes_data`: Remove-Item, rm, DROP/TRUNCATE/DELETE FROM, a DELETE request, `git reset --hard`, force pushes, kubectl/docker/terraform/cloud deletes) asks for the environment's name typed before **Yes**. **Check by hand:** a protected environment with a deleting page script, a Run Before Commit, and Git Across Repos over two projects, one protected. Starting project services (`project_services_start`) and a server's command (`server_run`) ask too (native `Confirm` from the refusal, sent again `confirmed`).

### Team Notifications: agents, log alerts and triggers

#### Summary

(2026-12-08) Settings' **Team Notifications** card adds **Agent jobs ending** (`agents`: an agent's job done, failed or stopped, with the start of its result, from the open project) and **Watched patterns found in the logs** (`logAlerts`: the Logs page's watched-pattern alerts, through the Desktop command `team_notify_log_alert`). A trigger's failed run was already sent with **Scripts failing**, named `Trigger: …`, so that task is done through it. **Check by hand:** a Slack webhook with an agent's job and a watched pattern. Fixed after a review, with a test: a commit message or run output holding `{a variable's name}` had that variable's value filled in and sent to the channel (only secrets were masked); the wording is now filled in one pass, and what commits and runs say is sent as text, so `<!channel>` (Slack) and `@everyone` (Discord) in them no longer call the whole channel (the wording itself still may).

(2026-12-08) **Messages** under the card words each message the team's way (`messages` in `_teamNotify`: `commit`, `run`, `agent`, `log`): its fields (`team_notify::FIELDS`) and project or global variables as `{NAME}` (Web UI's naming, `{TEAM_CHANNEL}` finds `teamChannel`), a preview of each with an example, saved with **Save Messages**. **Check by hand:** a worded commit message in Slack.

(2026-12-08) **Runbooks run** sends a runbook's run when it's finished (`runbook_record`, now async, calls `team_notify::runbook_finished`: its title and how many steps were done), with its own wording (`runbook`).

### Setup: said before it bites

#### Summary

(2026-12-08) A requirement in `.taskproxy/setup.json` can name the script files that need it (`"scripts": ["PowerShell/Build.ps1", "PowerShell/db-*.ps1"]`). When one of the open project's script files starts (however it was started: Terminals, Files, Parts, favorites, triggers, Git Across Repos, or from the queue; checked in `runs::launch`) and a requirement naming it isn't met, its terminal's first line says what's missing in yellow, and the alerts say it too (`setup-missing`). **Check by hand:** a requirement for a tool not installed, naming a script, then run it from Files.

### Time on tickets: away from the computer

#### Summary

(2026-12-08) The header's ticket timer pauses when the computer has had no input for 10 minutes (`AWAY`, the system's idle time as the screen saver's watcher reads it, `screen_saver::system_idle`; where the system can't say, it doesn't pause), counting up to when input stopped and showing `(away)`. On return, **Welcome Back** asks whether to count the time away. A locked screen counts as idle on the systems that stop input then. **Check by hand:** leave the computer for over 10 minutes with a timer going, on KDE Wayland and on Windows.

(2026-12-08) **The day's entries:** stopping the timer offers **Keep for Later** (`app-ticket-entries`); **Entries (N)** in the header opens them to edit minutes and comments, remove, and send together (each through `ticket_log_time`; what failed stays to try again). Time sent is remembered for 60 days (`app-ticket-log`), shown as this week's hours per ticket and day (`week_table`), with **Copy the Week** (tab-separated, for a timesheet). **Check by hand:** keep two stops for later, send them to Jira, paste the week into a spreadsheet.

### Project services: errors marked

#### Summary

(2026-12-08) A project service's terminal (`Service: …`) marks the lines that read as errors (`terminals::is_error_line`: error, fatal, critical, an exception, a panic, a traceback, failed; not `0 errors`) with a dark red background behind cells that have none of their own, wrapped rows included. **Check by hand:** a service printing errors, in Terminals.

### Dependencies checked once a day

#### Summary

(2026-12-08) The Dependencies page's **Check Once a Day** switch (per project, on this computer: `_dependenciesWatch` `{on, at, vulnerable}`) has the shell look the dependencies up again a day after the last check, whatever screen shows (`DependenciesPage::watch` from `header_ui`, not on remote screens). A check finding a new count of vulnerable dependencies says so in the alerts, and the count is added to the Tools button's. **Check by hand:** turn it on in a project with a vulnerable package, restart a day later.

### Requests in pages: the answer's body

#### Summary

(2026-12-08) A request's JSON answer shows as a tree that folds (`requests::json_tree_ui`, the top two levels open, at most 2,000 values, **Tree** | **Raw**); a picture answered is decoded off the window's thread and shown, fitted and never larger than it is; each block's last answer is kept in the project's values here (`_pageAnswers`, the newest 40, bodies cut at 256 KB with a note) and shown again after a restart until sent again. **Check by hand:** a JSON API, an image URL, restart and see both still there.

(2026-12-08) **Importing requests from an OpenAPI file:** the page bar's **Import** chooses **Markdown File** or **API Description**; the latter lists the project's OpenAPI 3 and Swagger 2 files (`services/openapi.rs`: `.json`/`.yaml`/`.yml` starting with `openapi`/`swagger`, YAML read with `yaml-rust`, already in the notices, now a direct dependency of the services) and adds a segment per operation (heading, description, a request block with the first server's address, required query parameters and headers as `{name}`s, a JSON body from its example or schema, `$ref`s followed). Fixed after a review, with tests:
- A path, name or version holding a line break, or a description holding a code fence, could end the request block and put a block of its own on the page (a PowerShell block with Run). Those now show as text.
- YAML aliases of aliases are refused before they're copied out, which could have run the computer out of memory.
- Example bodies are capped at 2,000 values.
- Finding spec files reads only each file's start.

Commands `openapi_files` and `openapi_import` (View). Also: `Notices.ps1` now orders a crate's versions by version, so the notices don't reorder when the dependency graph does (a Pester test). **Check by hand:** import a real API's OpenAPI file and send one of its requests.

### Parts: open tickets in the view

#### Summary

(2026-12-08) A part's **Ticket search** (`ticketSearch` in `parts.json`) lists its open tickets in its view: `tickets_list` with `everyone: true`, which spec 0.1.6's `tickets` now takes (everyone's open tickets matching, not only the user's; the SDK's `TicketsRequest.everyone`, Jira's JQL without the assignee, Azure's WIQL without `@Me`). Each opens in the browser. Also fixed: opening a part's link no longer shows an empty alert. **Check by hand:** publish the plugins; a part with a search matching some of the team's Jira issues.

### Runbooks offered on log alerts

#### Summary

(2026-12-08) Each watched log pattern can name a page (`runbooks` in `.taskproxy/logs/sources.json`, **Runbook for …** beside it on the Logs page); its alert then offers **Open Runbook** in the Alerts panel (`Shell::alert_actions`), which opens the page. **Check by hand:** a runbook page linked to a pattern, then a line with it.

(2026-12-08) **Draft a Runbook with AI** on the Runbooks page (when pages are on in Use AI For): notes of what happened go to `ai_write` (the pages integration and model), and the answer (`# Title`, `## ` steps, `<!-- segment -->` between) becomes a page marked `runbook: "true"` (`runbooks::page_from_answer`), saved, linked at the navigation's end and opened. **Check by hand:** draft one from a real incident's notes with a cloud model and a local one.

### Triggers on new log entries

#### Summary

(2026-12-08) A trigger's `logs` (a search of the indexed logs, as the Logs page's Search and Reports reads one) runs it when a look finds entries newer than the newest seen (`Watched.logs_seen`; the first look only notes where the logs are), saying how many matched. With `agent`, an error in the logs starts an agent's job. **Check by hand:** an indexed source, a trigger on `level:error`, then an error written to it.

(2026-12-08) A trigger's `pipeline` (`failed`, `passed`, `any`) runs it when one of the project's repos' CI (`get_git_repo_ci_status`, GitHub, GitLab or Azure Pipelines, cached) finishes that way for a new run (state or page changed; the first look only notes), and Team Notifications' **Pipelines finishing** says it (`pipeline` wording). Each computer that turns these on asks CI while the project is open. **Check by hand:** a repo whose CI fails, with a trigger and a webhook.

### Agents: token limits, and approving from elsewhere

#### Summary

(2026-12-08) Jobs count about how many tokens they use (`agents::tokens_in`, four characters each, what's sent and answered) and show it; an agent's `maxTokens` stops its job before a step would pass it, and **Day's limit** on the Agents page (`app-agent-day-tokens`) stops every job for the rest of the UTC day once reached (checked before asking the model). The page shows the day's tokens. Waiting jobs now count on Tools on a remote screen too (`agents.watch()` runs there), where Approve works at Work level. **Check by hand:** a small `maxTokens` with a real model, and the day's limit across two jobs.

(2026-12-08) Two more tools: `list_tickets` (`{search, everyone}`, the ticket plugins' open tickets through `plugin_tickets`) and `draft_commit` (`{message}`, the Git Controller's draft for the open project's repo, `plugins::commands::set_commit_message`), neither asking first. **Check by hand:** an agent with both, then the Git Controller.

(2026-12-08) Fixed: an agent's `run_script` ran in a protected environment without asking when the agent had it `alone`. Now it always waits for Approve there, the question naming the environment (`waiting.environment`).

### Agents

#### Summary

A project's **Agents** screen (2026-12-07, `/agents`): agents in `.taskproxy/agents/*.json` (`name`, `instructions`, `tools`, optional `model`, `alone`, `maxSteps`), run by hand in a trusted project as jobs kept in the services (`agents.rs`): the model is asked one step at a time for one JSON object (a tool and its input, or done), through the AI providers (`ai::agent_write`, the system and user prompts sent as they are). Tools: `list_files`, `read_file`, `search_files`, `git_log`, `search_logs` read; `write_file` and `run_script` (a project `.ps1`) change something and wait for **Approve**/**Refuse** unless in `alone`. What tools return is given as data in `<data>` with every secret known masked; a job stops on **Stop**, at its step limit, or after 15 minutes. Jobs show their steps; waiting ones count on Tools. A trigger with `"agent": "<id>"` in place of `run` starts that agent's job on its schedule or event. **Check by hand:** the example agent with a local Ollama model and with a cloud one; a write approved and one refused.

### Time on tickets

#### Summary

(2026-12-07) In the Git Controller's **Tickets**, each ticket's clock starts a timer on it (`app-ticket-timer`, kept across restarts), shown in the header as its key and time: click to pause or go on; its stop button asks the minutes (as timed) and a comment, then **Log Time** sends them through the ticket's plugin (spec 0.1.6's `ticket_time`; Jira writes a worklog), **Discard** drops it, **Keep Timing** goes back. **Check by hand:** time a real Jira issue for a couple of minutes and log it; restart Task Proxy while a timer runs.

### Team Notifications

#### Summary

(2026-12-07) Settings' **Team Notifications** card, for the open project on this computer (`_teamNotify` in its values here): Slack, Microsoft Teams or Discord, the variable holding the channel's incoming webhook address (a secret), and what's sent: **Commits pushed** (from the commit queue once synced: branch, message, tickets, link), **Scripts failing** and **Every script finishing** (the run's last 12 lines, colours removed), every secret known masked. **Send a Test**. Built in rather than as plugins: a webhook needs no sign-in. Each computer chooses whether it sends, so a team isn't told twice. **Check by hand:** a real Slack or Teams webhook: a failing script and a pushed commit.

### Commits linked to tickets

#### Summary

(2026-12-07) Plugin spec 0.1.6 (draft; `SPEC_VERSIONS` raised) adds the `tickets` contribution: `tickets` lists the user's open tickets (`{key, title, url, reference}`) and `ticket_commit` notes a pushed commit on one. The Git Controller shows **Tickets** beside the commit message when a set-up plugin lists any: search, choose one (its reference goes at the message's start), and the commit job carries it (`commit_enqueue`'s `tickets`); once the commit is synced, the commit queue calls `ticket_commit` with the commit's id, branch, message and web address (from `origin`: GitHub, GitLab, Bitbucket, Azure DevOps), and says the note was added (or why not) in the commit's result. The Jira plugin (TaskProxyPlugins: SDK `Ticket`, `TicketsRequest`, `TicketCommitRequest` and their exports; Jira's `tickets.rs`; `plugin.json` contributes `tickets`; spec text in `spec/0.1.md` section 12 and its README) lists your open issues and comments on them. **Check by hand:** publish the SDK and Jira plugin, then pick an issue, commit with Sync, and see the comment in Jira. The test plugin's fixtures weren't rebuilt (its `.wasm` has no `tickets`), so the services test plays the plugin.

(2026-12-08) **The team's format:** **Name tickets** under the ticket search chooses where a chosen ticket's reference goes: At the Start (as before), At the End of the first line, a Trailer Line (`Refs: PROJ-12`, its name set; several tickets share one trailer block) or a Template for the first line (`[{ref}] {message}`). **Save Format** writes `.taskproxy/tickets.json`, committed with the project, so the team shares it. **Check by hand:** each place with a real Jira project, and that Jira still links the commit for the trailer and template forms.

(2026-12-08) **Moving the ticket:** spec 0.1.6 (still a draft) adds `ticket_moves` (`{key}` → `[{id, name}]`) and `moveTo` on `ticket_commit`. A chosen ticket whose plugin can move it gets **Once pushed, move … to** (Leave It, or a place) under the ticket badges; the commit job carries it (`TicketRef.moveTo`) and the plugin moves the ticket after its note. Jira: the issue's transitions, named by the status each goes to; Azure DevOps: the work item type's other states (a JSON Patch of `System.State`). The SDK has `TicketMove`, `TicketMovesRequest` and `ticket_moves`. **Check by hand:** with the plugins published, move a Jira issue to In Review and an Azure work item to Resolved through a synced commit.

### Start With One Job

#### Summary

(2026-12-07) Settings shows a **Start With One Job** card for the open project until a job is chosen (or **Not Now**): **Read Its Logs** (Logs), **Link Its Tickets** (Tools, Plugins), **Keep Its Docs** (Settings' Import tab), **Run Its Services** (Services) and **Check Its Setup** (Setup). Choosing one goes there and puts the card away for that project on this computer (`_startHereDone`). Also: Docker Compose services in Services, failing services counted on Tools. **Check by hand:** a new project shows the card; each button goes where it says.

### Pages that say they're stale

#### Summary

(2026-12-07) A page naming project files (in code spans, links or plain paths, as `scripts/deploy.ps1`) that changed in git after the page last did shows a note over it: which files and when, to check it's still right (closed for the session with its ×). Read from the newest 2,000 commits (`docs_stale`); a page with uncommitted changes isn't flagged. **Check by hand:** change a script a page names, commit, open the page.

### Runbooks

#### Summary

(2026-12-07) A page with `runbook: "true"` in its front matter is a runbook: **Start Runbook** in its bar gives each segment (step) **Step … done** and notes, marks a step done when its script finishes (showing how each of its scripts ended), and **Finish Runbook** keeps the run as markdown in `.taskproxy/runbooks/` ("{page} {date time}.md"). The **Runbooks** screen (`/runbooks`) lists them with their last run, flagging one never run or not run for 90 days. **Check by hand:** a real runbook with two scripts, finished, and its record read in the repository.

### Dependencies

#### Summary

A project's **Dependencies** screen (2026-12-07, `/dependencies`): **Check Dependencies** finds every `package.json` (with `package-lock.json`), `Cargo.toml` (with the workspace's `Cargo.lock`), `.csproj` and `requirements.txt` in the project (git-ignored folders left out), asks npm, crates.io, NuGet and PyPI for each package's versions and osv.dev for notices against the version used, and lists each with the version used, newest in range, newest, the step (patch, minor, major) and its notices (with the fixing version on hover). Filters for outdated, vulnerable, major and by manager. **Update … in Range** / **to Newest** run the manager's own command in Terminals in the file's folder (trusted projects; only those commands). **Check by hand:** a real project of each kind; crates.io's and npm's answers through a real network.

### Triggers: scripts that run on their own

#### Summary

A project's **Triggers** screen (2026-12-07, `/triggers`): triggers from `.taskproxy/triggers.json` (`run` a `.ps1` or command; `schedule` `at`/`weekdays`/`every`, `files` pattern, `git` pull/checkout/commit with `changed`, `open`), each turned on per computer (`_triggersOn` in the project's values here), **Pause every trigger** (`app-triggers-paused`), trusted projects only. The services look at the open project every 2 seconds (`triggers::watch`, started with the app): a schedule's time crossing, matching files' size or time changing (git-ignored files left out), HEAD moving (another branch: checkout; one commit on top: commit, unless FETCH_HEAD moved: pull; else pull), or the project opening. A run queues in "Trigger: Name" and says what started it; a failed run raises an alert; **Run … Now**; each shows its last run. **Check by hand:** a styles trigger while editing, a packages trigger after a real pull, a schedule a minute ahead.

### Project services

#### Summary

A project's **Services** screen (2026-12-07, `/services`): services from `.taskproxy/services.json` (`run` a project `.ps1` or a command, `port`, `health` url/port/line, `after`, `restart`), each run in Terminals as "Service: Name" in a trusted project, started once those it's `after` are healthy, with its state (Starting, Healthy, Failing, Stopped) and why: a taken port says what holds it, a health check that stops answering, or stopping on its own (restarted up to three times a minute with `restart`). **Start All**, **Stop All**, each one's Start/Stop and Show Output. A project's Docker Compose file (`compose.yaml` and the other names Docker reads) adds its services to the list (`docker compose up <name>`, after its `depends_on`, healthy once its first published port opens), unless `"compose": false`; they're never written into services.json. Failing services add to the count on the Tools button. **Start them when this project opens** (kept on this computer, `_servicesOnOpen`) starts them as the project opens, and they stop when another project opens. **Check by hand:** a real API and database with a health URL.

### Setup checks

#### Summary

A project's **Setup** screen (2026-12-07, `/setup`): what it needs, from `.taskproxy/setup.json` (ready-made tools by name with `min`/`max` versions: dotnet, node, pwsh, git, docker, python, rust, go; any other tool by `command`/`args`/`install`; a `variable` with a value, a `file` that exists, a `port` that's free), each checked here as Ready, Missing or Wrong version with what was found. **Install**/**Update** runs the step for this system in Terminals (winget on Windows, brew on macOS, apt, dnf or pacman on Linux by the distribution `/etc/os-release` names (`Os::os_release`), else the tool's install page), **Install All** queues them, and each is checked again when its run ends. A project's own command or install step runs only once it's trusted. **Edit Requirements** opens the file in Files (an example written first). Opening a project checks it, and what's missing is said once in an alert. **Check by hand:** a requirement for an old Node, Update from the page, then Check Again.

### Beside VS Code and GitKraken

#### Summary

(2026-12-07) The Git Controller has **Open in GitKraken** (the repo chosen, `--path`) and **Open in VS Code** (the project) beside Git Across Repos, and Files' right-click menu **Open in VS Code** (the project at that file, `-g`). They're found on the PATH a new session gets, or where they install, and started in a group of their own; one not installed says so. Not on remote screens. A commit can't be opened by either tool's command line, so it's the repo. **Check by hand:** each button with the tools installed.

### Environments you can see

#### Summary

(2026-12-07) The open project's active environment is in the header, beside the icons, with its colour, and is switched there (`Variables::choose_environment`, as the Project tab's dropdown). Variables' **Manage** sets each environment's colour (default: red for prod/production/live, amber for staging/testing, blue otherwise) and **Protected**. In a protected environment a page's script or request, the open project's favorites, and its own script files run from Terminals, Files or Parts ask "Use prod?" first; the services refuse `run_page_script`, `page_request`, `run_favorite` (the open project's) and `run_script` (a project file) without `confirmed`, so a browser or another computer can't skip it. Manage also imports one of the project's `.env` files into an environment (names defined, secrets by name), saves an environment as a `.env` file through the save dialog (never into the project), and **Compare Environments** lists each variable per environment, warning of missing values and secrets shared between two. **Check by hand:** mark prod protected, switch to it from the header, run a page script; import a real `.env`.

### Requests in pages

#### Summary

`taskproxy-request` blocks (2026-12-07): method, address, headers and body as plain text, `{NAME}`s filled by the services from the page's, project's and global values (any spelling: `{API_URL}` finds `apiUrl`), shown with secrets masked, sent from this computer with **Send Request** (trusted projects only; a browser only a block saved on a page, its answer with every secret masked). The answer shows its status, time, size, headers and body (JSON laid out and highlighted, Copy Body), and `@save NAME = path` keeps a value (JSON path or `header:Name`) as a page variable for the next block, listed in Variables' Page scope. A block can be a pasted `curl` command (read as curl reads it, `@save` lines before it), and **Copy as curl** / **Copy as PowerShell** copy a block with its secrets as hidden as shown. The page guide has a section. **Check by hand:** a real API with a token in the project's environment; a chain of two requests; a curl command copied from a browser's developer tools.

### Servers: saved server actions

#### Summary

A project's **Servers** screen (2026-12-07, `/servers`, among the project's screens): servers saved in `.taskproxy/servers.json` (name, host, user, port, key file with `{VARIABLES}`), each with its saved commands (`Name | command`) as buttons. A button runs `ssh -t` in Terminals as "Server: Command", in a trusted project only and only saved commands (a browser may run them at Work), so a password or `sudo` is answered there and the output is kept. Fixed with it: a log source's key path filled only the first place a variable was named. **Check by hand:** save a real server with `uptime`, run it, answer a password prompt in Terminals.

### A log entry opens its part

#### Summary

On the Logs page's Search and Reports tab (2026-12-07), an entry chosen that a part's log search finds (`.taskproxy/parts.json`'s `logs`) has **Open** and the part's name, which shows that part in Parts with its docs, tickets, scripts, code and commits. A part with a ticket link to a plugin's Create page (`Jira | /plugin/jira/create?project=SHOP`) also gives its entries **New Ticket in Jira**, opening Jira's Create Issue with the first line as the summary and the entries chosen in a code block as the description; the Jira plugin (TaskProxyPlugins) now fills its Create Issue from `summary` and `description` and keeps them through choosing the project, so it needs a plugin release. Fixed with it: a part asked for before the Parts page was first drawn was forgotten. **Check by hand:** with a part whose log search finds some entries, choose one, open its part, and make a ticket from it once the Jira plugin is released.

### Links to log lines

#### Summary

The Logs page's **Copy Link** (2026-12-07) copies `/logs?source=…&line=…&count=…` for the lines chosen; followed from a page, it opens Logs on that source, filter cleared, with those lines chosen and in sight, or searches for them in Search and Reports once they've scrolled out of the live view. Fixed with it: the live list jumped back to the newest line every frame, so it couldn't be scrolled up (now only as lines arrive, and not while lines are chosen), and a search asked for before the Search and Reports tab was first drawn (Parts' errors, a link) was replaced by an empty one. **Check by hand:** copy a link, paste it in a page, click it.

### Keymap synced between computers

#### Summary

Settings' Keymap tab has **Sync this keymap with your computers** (2026-12-07). Switched on at both ends, the keymap passes between computers approved for sync as synced variables do; a change on either reaches the other. Only the keymap of the app's settings can ever sync: anything else another computer sends under the app's settings is ignored. **Check by hand:** with two computers approved for sync, switch it on both, change a binding on one, and see it on the other.

### Remote Connections in the Account panel

#### Summary

Remote Connections moved from Settings to Tools' **Account** tab (2026-12-07). Signed in, it shows under "Signed in as ..." as the Settings tab did (turning it on, waiting and approved browsers and computers, Your Computers, Sync Variables). Signed out, it explains what Remote Connections is and offers **Sign In**; signing in or out switches at once, and approvals are kept. A browser asking to connect still reaches the alerts with the panel closed. Settings' remembered tab is now kept by name, and one kept by number before still opens the same tab (Remote Connections' own opens Projects). The help, the services' messages ("in Tools, Account, under Remote Connections"), the website's Remote Connections and Variables tutorials, and the `remote-connections` and `your-computers` loops open the Account panel. **Check by hand:** sign out and in with the panel open; the two loops re-recorded on the next publish.

### The app's own pages in the page format

#### Summary

(2026-12-08, Erik: "Convert these pages to the new Native format so managing these can stay consistent with other Task Proxy standards.") Every file in `native/d/` (help, About, Contact, Privacy, Terms, the first-run pages) is now a page in the page format: front matter, `<!-- segment -->`, `<!-- tabs -->` tab sets and GitHub callouts, no Web UI elements. They're drawn read-only by `native/src/app_pages.rs`, as a project's page draws, with Copy on code and no Run; the first-run pages' controls are `taskproxy-app` blocks. The tab chosen in help is kept app-wide (`app-doc-tabs`). Each help file's text was checked against its screen and brought up to date (Processes, Terminals, Add Log Source, new buttons and tabs), and Privacy and Terms were updated for what now sends data (dated December 8, 2026).

#### Testing

**Check by hand:**
- Open Help on each screen (and the detached Help window): tabs show, the tab you choose is the one shown after a restart, and nothing shows `<!--` or a tag.
- Settings' Help shows Project Management and Utilities & Settings, each under its heading.
- About, Contact, Privacy and Terms (Settings' cards) draw with their titles in the header; About's **Contact** link opens Contact.
- With no key, then no project: the Security Key and First Project pages show their controls (key setter, add project, updates) where they were.
- Read Privacy and Terms through: their new parts are yours to approve.

### Git Controller: Maintenance tab

#### Summary

The Git Controller's **Maintenance** tab (2026-12-07): every file in the history by its size together (libgit2), **Remove from History** (every local branch's commits rewritten without the files ticked, tags moved, annotated ones made again), **Start History Again** (the branch checked out one commit), **Compact Repository** (git's own `reflog expire` and `gc`, which libgit2 can't do: git must be installed), and **Force Push** (every local branch and tag). Each asks first and needs a clean working tree; what each branch was goes to `.git/taskproxy-rewrite.log`. **Check by hand:** on a copy of a real repository with large files: remove one, compact (the folder shrinks), force push to a test remote.

### Split views in Files

#### Summary

Files' file panel splits (2026-12-07): a tab dragged near a pane's top, right, bottom or left splits it that way, dropped in another pane's middle moves there, or **Split Right** and **Split Down** in a tab's menu; the edge between panes sizes them; the pane last used has focus (Find, Save and the editor's tools are its); a pane closes with its last tab; kept with the project (`_explorer`'s `panes`). FabricUI's tab bar now reports a tab dragged off it (`dragging`, `dropped`): publish FabricUI first. **Check by hand:** split across and down, nest splits, drag tabs between panes, size them, restart.

### Keymap

#### Summary

Settings' **Keymap** tab (2026-12-07, the Tasks page's "Keymap manager"):

- **Actions, not keys:** every shortcut is a named action with default bindings (FabricUI's new `Keymap`, `Ui::action`), and screens ask for the action: Save, Files' tools, Go to Definition and the rest, Move Up and Down, Open Terminals, Open or Close Tools (no key by default), Give the Keys Back on another computer's screen, and the code editor's own (Suggest, Undo, Redo, Fold, chords such as Ctrl+K Ctrl+0).
- **The tab:** search, change a binding by pressing it (a second key makes a chord), add, remove, reset, Reset All; a binding another action has in the same place is asked about (Swap or Cancel); keys the system keeps or Terminals' programs need are warned about; VS Code's and JetBrains' sets; Export and Import as a file.
- **Kept** in app data (`app-keymap`), never with a project; Ctrl is Cmd on macOS, so files read on both. Remote screens use this computer's.
- **Shown:** the header's Save tooltip, the editor's right-click menu, plugin reorder handles, another computer's screen's note, and help (`{key:...}` in the help files) say the keys as bound now.
- **Check by hand:** change a few bindings and use them in Files, Pages and the editor; a chord; Import and Export; VS Code's and JetBrains' sets. FabricUI needs publishing first.

### Features the help described, rebuilt

#### Summary

The help described these, and the native app had lost them (2026-12-07):

- **Files' editor:** Ctrl+F find (Match Case, Whole Word, Pattern; Enter, Shift+Enter, F3), Ctrl+H replace and Replace All, Ctrl+G go to line, Ctrl+Shift+O go to symbol (the language server's, else read from the text), F2 rename and Shift+Alt+F format through the language server, and a right-click menu (Cut, Copy, Paste, Select All and the rest).
- **Files' tree:** Up, Down, Home, End, Right (open, then in), Left (close, then up), Enter, F2 (rename) and Delete (delete, asking first); and the tree read again when the window comes back into focus.
- **PDFs** in Files and the Git Controller, in the isolated web view's own viewer.
- **Terminals:** **Queue** and **Separate Window** switches (Files' and Parts' Run follow them).
- **Updates:** checking every 6 hours when that's on, the Updates icon showing how many were found, plugin updates with Task Proxy's, and **Apply Updates** (plugins first, then Task Proxy).
- **Bugs found on the way:** changes saved quickly one after another could land out of order and undo the newer (every screen's data patches now go in order); a test of video previews skipped its check without a file server (now a stand-in address).
- **Check by hand:** a PDF on Linux (WebKitGTK's viewer), Windows and macOS; formatting and renaming with a real language server; the 6-hour check over a day.

### Help and markdown fixes

#### Summary

- **Code block titles** (```` ```pwsh:Deploy the site ````, Web UI's) show as the block's title, where help showed `MD:A`, and a titled PowerShell block in a page now gets its Run button, named by its title.
- **Emoji shortcodes** (`:rocket:`) show as emoji in pages and help again, as Web UI's did; never in code.
- **A Web UI element written as an example in a `code` span** no longer breaks the help or page around it.
- **The page guide** (Help on a page): its Markdown tab shows each example rendered after its code, with task lists, aligned tables, autolinks and line breaks added; its Scripts & Variables tab teaches `taskproxy-input` (Web UI's inputs aren't drawn natively); its HTML tab lists the elements Task Proxy draws, in place of Web UI's component catalog.
- **Check by hand:** read through the page guide's tabs in the app.

### Parts: one view per app or form

#### Summary

The Parts screen (2026-12-07), among the project's screens at the bottom of the navigation, tested with a repository made by libgit2 and a log indexed from a temporary folder:

- **Parts** saved in the project's `.taskproxy/parts.json` (a script of the project's can write it): name, group, description, code paths or patterns, a log search, docs pages, ticket links, scripts.
- **The view:** errors in the last two weeks by day from the log index (with Open in Logs), recent commits that changed its code (nested repositories included), docs and ticket buttons, scripts run in Terminals, code opened in Files.
- **Plain-text logs now read `key=value` pairs as fields**, so `form=contact` finds them.
- **Check by hand:** a real project's parts, a ticket link to the Jira plugin's search, and a script that writes `parts.json`.

### Logs as reports

#### Summary

The Logs page's Search and Reports tab (2026-12-07), tested with real files in temporary folders and a played `ssh`:

- **Formats:** a source's Format (ColdFusion's logs, JSON lines and plain text built in) and the project's own in `.taskproxy/logs/formats.json`, opened by **Edit Formats** (made with an example the first time). ColdFusion's give `level`, `app`, `message`, a mail's `subject`, `from` and `to`, and an exception's `file` and `line`.
- **The index:** sources marked Index for searches and reports are read from their start into the data folder's `log-index/` (a folder's every file, a server's file over SSH from where it was left), then as they're written while the project is open. A rotated file isn't read twice; the oldest go past a million entries.
- **Search, counts and bars:** words, `field:value`, `field=value`, `field:*`, `-word`; counted by a field and by hour, day, week or month (FabricUI's new bar chart, `Ui::bar_chart`); a value or a bar clicked narrows the search.
- **Entries:** the newest listed, Copy Selected, Export CSV of every one found, and Open File for an entry naming a project file.
- **Reports** saved in `.taskproxy/logs/reports.json`.
- **Check by hand:** real ColdFusion logs (their date format and the mail and exception messages match what Task Proxy reads), months of logs (how long the first read takes, how quick a search is, the memory it uses), a server's log over SSH that rotates, and that the bars read well. FabricUI needs publishing first (the chart).

### Logs without a terminal

#### Summary

The Logs page (2026-12-07), among the project's screens at the bottom of the navigation, tested with real files in temporary folders and a played `ssh`:

- **Sources**, saved in the project's `.taskproxy/logs/sources.json`: a file (followed as it grows, read again when rotated), a folder's newest file matching a pattern, or a file on a server through the computer's own `ssh` in batch mode (`tail -F`, a key file whose path may be a `{VARIABLE}`, or the agent; never a password).
- **Reading:** live lines, the last 20,000 kept; a coloured bar for errors, warnings and info; JSON lines as their fields.
- **Filters:** text, level and time (the time a line says, else when it arrived), saved as buttons.
- **Copy Selected** and **Copy Shown**, and **watched patterns** that raise an alert (once every ten seconds per pattern).
- **Check by hand:** a real server over SSH (a key, the agent, a refused sign-in's message), a log that rotates, and that the page keeps up with a busy log. A browser reaching this computer reads log lines with secret values as `***`.

### Pages: the page features Erik's pages used

#### Summary

Every feature the Tasks page's Task Proxy Page Features listed (2026-12-07), tested with a played web, played files and stand-in decoders only. The page guide (Help on a page, **Markdown** tab) describes each.

- **Pictures and videos from the web:** a line of only `![alt](https://...)` shows the picture, or a video with Play, downloaded through the computer and kept in the data folder's `web-media/` (pictures to 10 MB, videos to 200 MB, 2 GB kept). A project not trusted shows the address and **Load from the Web** until switched on; the **Page** menu's **Show/Hide Web Pictures** switches it per project. Check the Marketing project's Media pages, and that a second opening reads from the cache.
- **Galleries, widths and posters:** pictures on lines next to each other are a grid of 200-point thumbnails, clicked to open larger; `"width: 960"` and `"poster: clip.jpg"` after an address (a video's poster is otherwise its name with `.jpg`).
- **Tabs:** `<!-- tabs -->` (or `<!-- tabs: side -->`), `<!-- tab: Name (os: linux) -->`, `<!-- /tabs -->`; the tab chosen is kept per page in the project's `_pageTabs`, else this computer's system's. Web UI's `<webui-tabs data-subscribe="app-os-tab:setTab">` opens on this system's tab too. Check a Tests page's tabs by system on Windows and macOS.
- **Inputs:** a `taskproxy-input` block (`variable`, `label`, `kind: text | message | choice | file`, `options`, `filter`) sets the page variable Variables shows under Page.
- **Including a file:** a `taskproxy-include` block's `src:` (a project file from the page's file, or `https://cdn.myfi.ws/d/...`, now in folders too, such as `content/test-guide.md`).
- **Callouts:** `> [!NOTE]`, `[!TIP]`, `[!IMPORTANT]`, `[!WARNING]`, `[!CAUTION]`, drawn by FabricUI's markdown (in Files' Preview too), which needs FabricUI published before the release.
- **Pages to rewrite** now that these exist (Claude can do it; the old Web UI components show as text): Marketing's Media galleries and tabs, each website's Tests and Release pages (tabs by system, the test guide include, the commit message input), Faryn's reference pictures (width), and the Plugins project's release warning (callout). Besides those:
- `<a href="..." target="_blank">` links: markdown links to web addresses already open in the browser.
- `` and `<span>` wrappers: layout only.
- Faryn's `<img src="../../Art/...">` pictures: `![alt](../../Art/...)` already shows them, since they're files of the project (their width is `"width: 960"` after the address).
- Web UI's components inside code blocks or backticks are fine: they're shown as code.

### Windows: the update, the icon, and Local Models

#### Summary

Fixed after the first native release's update on Windows, and checked only by type-checking and tests here, since there's no Windows computer to run it on:

- **Two copies installed:** the Tauri app's exe was `Task Proxy.exe`, and the first native release's installer added `taskproxy-native.exe` beside it in the same folder. The release workflow now names the exe `Task Proxy.exe` again, so an update replaces it and pinned and Start menu shortcuts keep working, and the installer removes the `taskproxy-native.exe` it left, waiting up to 10 seconds while it closes. After the next update, check that one Task Proxy remains in Apps, the Start menu and the folder, and that a taskbar pin opens the new version.
- **Restarting after an update:** the app said it was restarting, but the installer wasn't asked to start it again (`/R`). Check that the new version opens by itself once the update installs.
- **The generic icon:** the exe now has Task Proxy's icon and its name ("Task Proxy" in Task Manager), and the window sets its icon and the app id the installer gives its shortcuts, so it joins a pinned shortcut's taskbar button. Check the icon in the taskbar, Alt+Tab, Task Manager and Explorer.
- **A console window:** release builds opened a console beside the app. A click in a console starts a selection, which stops the app at its next line of output: maybe why Local Models froze and closed. They no longer have one.
- **Local Models froze and crashed:** nothing on its path was found wrong, including the graphics card read, which has never run on real Windows. The app now writes a crash's cause to `crash.log` in its data folder (`%LOCALAPPDATA%\com.stoic-dreams.task-proxy`), both a panic and a fault Windows ends it for. Open Local Models again after the update. If it still crashes, send `crash.log`, or Event Viewer's Application Error entry for it.

### Work across repos

#### Summary

From the Tasks page: *a change across several repos (a shared library and the apps that use it) means opening each one to pull, check its status, make the same branch and commit, one at a time.*

Done 2026-12-06: **Git Across Repos** (`/repos`), opened from the **Git Across Repos** link under the Git Controller's status, or the button by Settings' **Your projects**. Projects: **All projects**, **A group** (made with **Make Group**, filled with **Choose Projects**, **Rename** and **Delete Group** in place) or **Picked**, kept in `app-repos`; each project is worked on in the repo its Git Controller chose. Tabs (kept per project): **Status** (Refresh, Fetch All), **Pull & Push**, **Branch** (Check Out in Each: its branch, else origin's, else a new one from the branch checked out), **Commit** (Review Changes lists each project's changes with Diff, each project and file ticked or not; commits go through the commit queue with each project's Run Before Commit and its values, in trusted projects) and **Scripts** (a project `.ps1` by path, or a typed command from the desktop only, in trusted projects, each in a terminal of its own project, opening Terminals). The table shows each project's repo, branch, changes, ahead, behind, CI and result, rows filled in as each is read or ends; four run at a time, a failure stops none of the others, and **Cancel** stops what hasn't started and the scripts and commits running. Clicking a row shows its whole result, **Open in Git Controller**, and **New Pull Request (GitHub)**, which opens that project on the GitHub plugin's New pull request page. Done 2026-12-07, as asked: a **Pull Requests** tab opens one in every chosen project at once through a plugin contributing `pullRequests` (plugin spec 0.1.5, a draft: the `open_pull` export, called in each project with that project's own sign-in, values and repo, which need not be the open project). Title (blank: each one's own, from its one commit or its branch), Description, Merge into (blank: the default branch), Open as drafts, then **Open N Pull Requests** and **Open Them** to confirm. One already open for a branch is named, not opened again; a branch not pushed, or with nothing new, says so in its row; a row's **Open Pull Request** opens it in the browser. The GitHub plugin does this (`pulls::open`, its spec stays 0.1.4, since older Task Proxy never calls it). There is no GitLab or Azure DevOps plugin yet. Help, the Native App page, the private notes, the website's For Developers page and a loop (`git-across-repos`) are updated.

Check by hand:

- With two or three real projects sharing a library: Fetch All, then Pull All and Push All against their real remotes (with tokens), and a project with no upstream or a rejected push says why in its row while the others go on.
- Check Out in Each with a branch that exists on origin in one project only; a project with uncommitted changes that would be overwritten says so and stays as it was.
- Commit with Run Before Commit set in one project (with a parameter value saved in its Git Controller, and one with a value missing): the script runs in that project's terminal first; an untrusted project says to trust it.
- Run a project script and a typed command in each: each project's output is its own terminal in Terminals; Cancel during a long script stops it.
- A row's New Pull Request with the GitHub plugin set up in that project opens its New pull request page there (in a project not open, it opens the project first).
- Pull Requests with the GitHub plugin (rebuilt from TaskProxyPlugins and installed, since the published one predates `open_pull`) set up in two projects with pushed branches: each row says "Opened #N" and Open Pull Request shows it on github.com; running it again says each was already open; a project whose branch isn't pushed says so; a fork opens in its parent; a project not set up for GitHub says so in its row.
- Groups survive a restart, and the tab shown is remembered per project.

### Pages UX

#### Summary

From the Tasks page: *Page editing needs some refinement to make it easier for users to create and manage pages/sections/content.* and *Page editing needs expected features such as CTRL+s to save, pasting in images/videos, etc.*

Done 2026-12-06. Friction found by using the editor: no Ctrl+S (in pages, the Navigation Manager, or Files outside its editor); segments could only be added at the page's start or end, moved by dragging or Alt+arrows on a focused pencil, and deleted with no undo; no duplicate, split or merge; no way to make, rename or delete a page without the Navigation Manager, where a new page had no file and deleting a page left its file behind; a new page opened blank with nothing to type in; no pictures or videos beyond typed markdown; and typing the first key into a saved page lost focus (the unsaved warning moved every id in the page, a FabricUI scroll area bug, fixed there). Also fixed in passing: the winit window (Windows, macOS) never put copied text on the clipboard and never pasted.

Now: **Ctrl+S** (Cmd+S) saves pages, the Navigation Manager and Files. A segment's editor has **Move Up**, **Move Down**, **Add Below** (focused to type in), **Duplicate**, **Split** at the caret, **Merge Down** and **Delete**, with **Undo Delete**; right-clicking a pencil offers the same without opening the editor. Pages are made, renamed and deleted from the page bar's **Page** menu, a nav link's or folder's right-click menu (also Move Up and Down), and the nav's **New Page** button; a page made opens with a segment ready to type in, and a page deleted goes to the system's trash. The Navigation Manager's Delete asks **Remove Link Only** or **Delete Page**. **Pasting** a picture (Ctrl+V with a picture and no text on the clipboard) or **dropping** files onto a segment copies them into `.taskproxy/media/` (safe, unique names, never replacing a file) and adds `![name](../media/file)` at the caret or the segment's end; pictures show in the page (right-click to copy), videos play in it with the Files player, others say so with **Open in Files**. Help, the private notes, the website's Team Pages tutorial and two loops (`page-new`, `page-picture`; `page-edit-segment` recorded again) are updated.

Check by hand:

- Paste a screenshot (PrtScn, then Ctrl+V in a segment's editor) on KDE in the GTK window and with `--backend winit`; and Copy Image from a browser. The picture goes in at the caret and shows; copying text still pastes text only.
- Drag a picture and a WebM video from Dolphin onto a segment, onto the editor, and below the last segment, in both windows (GTK's drop target sits under the overlay used for websites in pages: check a page with a website block too). Play the video, with sound.
- Copy files in Dolphin and press Ctrl+V in a segment: files go into the page only when the file manager puts no text on the clipboard with them (if Dolphin adds their paths as text, they paste as text, and dropping works instead). Say if pasting files should win over that text.
- Windows and macOS: copy and paste text in any field now that the winit window uses the clipboard, then paste a picture and drop files (only type-checked here).
- The Page menu and the nav's right-click menus: New Page, Rename (a page with unsaved changes keeps them, with the new title), Delete Page (restore it from the trash), Move Up and Down in a folder; and the nav's New Page button.
- Split at the caret, Merge Down and Undo Delete on a long real page, and that Ctrl+S works with focus anywhere on the page.

### Screen Saver

#### Summary

Done 2026-12-06: Settings' **Screen Saver** card (off until turned on, kept in `app-screen-saver`): Rainbow Shimmer (black, a soft rainbow band gliding across every 45 seconds), Drifting Stars, Drifting Clock (the time in dim grey, wandering the whole screen over about a quarter of an hour) and Pure Black, with a live preview; **Start when this computer is idle** with **Idle for** (1 minute to 2 hours); **Start while another computer or browser has screens open here** (after 30 seconds without input on this computer); and **Start Now**, which from a remote screen starts it on this computer. Everything is at most 45% of white, nothing flashes, and anything shown moves and fades. It's a borderless full-screen window on each monitor, kept above, with the pointer hidden, drawn at a few frames a second and none while nothing moves; any key, click, wheel turn or mouse move past a nudge closes it, and it never locks anything. Idle time comes from the system (`native/src/idle.rs`): Wayland's `ext-idle-notify` (input idle, version 2, where offered), else GNOME's Mutter IdleMonitor, X11's XScreenSaver, Windows' `GetLastInputInfo`, macOS' `CGEventSourceSecondsSinceLastEventType`; where none answers it goes by Task Proxy's own window while it has focus. When the system says someone used the computer since it showed (a key that went to another window), it closes too. The website's Make It Yours tutorial has a section and a loop (`screen-saver`).

Check by hand:

- Start Now on your monitors: every monitor covered in true black, no window frame or taskbar over it, the pointer hidden, Rainbow Shimmer's band crossing smoothly, and it closing on a key, a click and a mouse move, but not on a nudge of the mouse. Check each saver, and that keys pressed while it shows don't type into the window under it.
- On your HDR/OLED screens: that the band, stars and clock look dim and soft, with no flash as it shows or closes.
- KDE on Wayland (the GTK window): the idle timer at 1 minute starts it after a minute without input, and input closes it; then the same with `--backend winit` (X11 through XWayland).
- Open a remote screen from another computer or a browser with the remote option on: after 30 seconds the screens here go dark, work on the remote screen carries on, and it doesn't close them.
- Windows and macOS: only type-checked (idle time in a scratch crate); the winit full-screen windows, their focus, the hidden pointer and the idle time need running there.

### Variables and secrets synced between your computers

#### Summary

Done 2026-12-06, on top of Computer to Computer Connections. In the Variables tool, each project and global variable has a sync button in its row (off until switched on; its tooltip says whether it syncs and when it last changed on another computer), and **Sync every global variable** / **Sync every project variable** switches a whole scope on, with single variables left out by their button. Settings' Remote Connections tab has **Sync Variables**: the computers approved for sync with when each last synced and **Remove from Sync**, your connected computers to **Approve for Sync**, and **Sync Now**. Both computers approve each other for sync; it's apart from their level, and browsers never can. Values go only over the connection between your computers, never to a server, and are kept encrypted in `variable-sync.enc`. A change reaches connected computers at once (an exchange, or a nudge that makes the other ask), and a computer that was off catches up from any computer holding the change. Each project environment's values sync to the same environment, the git tokens apart; projects are matched by their root repository's git remote, and one without a match is linked by hand (one without a remote gets an id of its own to link to). Clearing and deleting sync too. A variable changed on two computers before they synced keeps both values, each computer using its own, until a **Keep** button chooses one, which then reaches the others. A computer removed from sync is removed on your other computers when they next sync, so it gets no more changes; it keeps what it has. The website's Variables and Environments tutorial has a section and a loop (`variables-sync`), and the Remote Connections tutorial a line.

Check by hand:

- Two real computers, once the API is deployed: approve each for sync on the other, switch a global token on, change it on one and see it on the other at once; change it on both while disconnected, reconnect, and choose with **Keep** (both screens show the conflict, and the choice reaches the other).
- A project cloned in different folders on the two (Windows and Linux paths if you can): matched by its git remote, each environment's values in the same environment, and a project without a remote linked by hand.
- Three computers: laptop → desk ← tablet, the tablet off while the laptop changes a value, then the tablet connects to the desk and catches up.
- **Remove from Sync** on one computer: the removed one stops getting changes from every computer (including those that only learnt of the removal), and keeps its values.
- A browser connected meanwhile never shows a synced secret, and the Activity log names `sync_exchange` without any value.
- Deleting a global variable on one computer deletes it on the others; clearing a project value clears it there.

### Computer to Computer Connections

#### Summary

Done 2026-12-06 in the app (the API side is in the Apis repository): Task Proxy computers on the same Stoic Dreams account connect to each other exactly as a browser connects to one. Settings' Remote Connections tab has **Your Computers**: **Connect** asks the other computer to approve this one with this computer's code, **Trust New Key** when its key changed, and **Open Screen** shows its screens here at the level it gave this one. Approving goes one way, so each computer decides what the others may do there, and a computer connected to this one shows in the approved list with a computer's icon. A connected computer with the open project too (by git remote) is offered as **Run on** for page scripts, favorites and Terminals' saved scripts, its runs followed in Terminals by its name, and **A provider on another of your computers** on the AI tab writes with one of its providers (such as its Ollama). A command is refused when it comes back to a computer it passed through, or has passed through more than 3. The website's Remote Connections tutorial has a section and a loop (`your-computers`).

Check by hand:

- Two real computers, once the API is deployed: connect, approve with the codes, change levels, Open Screen (typing, clicking, scrolling, links and copying), Disconnect, Remove there, Forget, and a key changed after reinstalling.
- Run on: a page script (with the project open there), a favorite and a saved script, each followed in Terminals with Stop; and the three computers case: A opens C's screen, whose Write with AI uses C's provider on B.
- Over the internet, not only on the same network.

### Ollama installer and model manager

#### Summary

Done 2026-12-06: Settings' **Local Models** tab, reached from the Ollama preset in AI settings and leading back to it. Its **Ollama** tab says whether Ollama is installed and running and its version, installs or updates it with Run steps in the Terminal Manager (Linux's install script, macOS's app, winget on Windows), starts it (or, for the Linux install script's service, a `systemctl` step), sets how long a model stays loaded after its last request, and lists the models loaded with their memory and Unload. **Installed Models** lists each model with its family, parameters, quantization, context length and size, the disk they use, Pull Again, Delete (asked first), and pulling any model by name with progress and Cancel. **Choose a Model** is a catalog of models for commit messages, reviews and page drafts, each marked as fitting this computer's graphics memory, running on the CPU, or too large, from its memory and its graphics cards (NVIDIA's `nvidia-smi`, AMD's driver files on Linux, Apple Silicon's unified memory, DXGI on Windows). A model pulled or deleted is listed again in AI settings at once, and an Ollama model's suggested limits come from its own context length: Task Proxy then asks Ollama's own API with a context to fit what it sends, and the keep-alive chosen.

Ollama has no way to say a newer version of a model is out, so **Pull Again** says what it does: it gets the newest version when there is one, downloading only what changed.

Check by hand:

- With Ollama installed and not: install, update, start, pull, cancel and pull again, delete, unload, and change how long models stay loaded, on Linux, Windows and macOS. Windows' graphics memory reader (DXGI) is only type-checked.
- The catalog is in TaskProxyPlugins' `models/ollama/catalog.json`, signed and published to `https://cdn.myfi.ws/apps/task-proxy/models/ollama/catalog.json` by its CI; until a push there publishes it, the app uses the copy built into it (`services/resources/ollama/catalog.json`, kept the same).

### GitHub plugin

#### Summary

Done 2026-12-06: `plugins/github` in TaskProxyPlugins (0.1.0), with issues (lists with filters and saved searches, changes in place, comments with mentions, a branch from an issue, Fixes #N into the commit message, new issues from text selected in Terminals), pull requests (reviewers, checks, merging, files changed with review threads to answer and resolve, new ones from the current branch or a fork with a description drafted by AI), the branch card and review notes beside a file in the Git Controller, Actions (runs, jobs, a job's log searchable with failed steps first, re-run, cancel, Run workflow with its inputs as a form), releases (notes generated, rewritten with AI, created as drafts), and notifications.

It needed spec 0.1.4, which the native app now supports: the project's repos and remotes, a line added to the commit message, AI drafts for plugins (Settings, AI, Use AI For: Plugins), redirects followed for downloads, notes beside a file in the Git Controller, and pages opened from selected text. The draft's `processes` permission was dropped, since the Task Manager is built in. Its page on TaskProxy.com is `plugins/source-control/github.md`, with six loops.

Check by hand:

- Install it from folder (`pwsh ./scripts/build.ps1` in TaskProxyPlugins, then `dist/github`) in a project whose remote is on GitHub, with a token, and try each page against a real repository, a fork, and an expired token.
- A push to TaskProxyPlugins' `main` publishes it to the catalog; it lists spec 0.1.4, so only the native app runs it. Mark 0.1.4 Released in `spec/README.md` (and the TaskProxy.com Plugin Development page) with the native app's release.

### Performance review of the app

#### Summary

Done 2026-12-06. Settings took seconds mostly because dev builds (RunNative) compiled every dependency unoptimized; they're now optimized in dev builds too (`[profile.dev.package."*"]` in the root `Cargo.toml`), with debug info kept out of the link, which also ends the long `rust-lld` stalls. Then every screen was timed headless against 40 real repos, and what was slow was fixed:

- Settings' and the project picker's git and CI markers stream in project by project instead of waiting for all of them.
- Project logos are decoded and code is highlighted off the window's thread.
- The theme, markdown, page segments, regexes, code blocks, the Git diff's alignment and the Task Manager's rows are no longer worked out again every frame.
- Long pages draw only the segments near the view, and lay out the rest a little at a time.

Most screens now take about 1–2 ms a frame. Check by hand: open Settings, Files, the Git Controller, a long page, Terminals and the Task Manager in the real window (after RunNative's first rebuild, which recompiles the dependencies once) and say if anything still feels slow.

### The isolated web view

#### Summary

From the Native UI Plan's Phase 3b. Done (`native/src/site_view.rs`): a browser-like view that can't reach Task Proxy (wry with no IPC, no initialization script, no custom scheme, no `file:` access), for `taskproxy-website` blocks (`url:`, `height:`) in pages and HTML previews in Files (no scripts, going nowhere). It shows in both windows (GTK over the page in a `Fixed` overlay, winit as children), with its address, back, forward, reload and open in the browser drawn natively, new windows in the system's browser, downloads and permissions refused, and its data folder per project and environment (the setting is in Variables' Manage Environments).

Check by hand: how it looks and scrolls in the real window on Linux, Windows and macOS.

### Audio output on Windows and macOS

#### Summary

From the Native UI Plan. Fabric Media's `fabric_audio` plays through ALSA on Linux (PipeWire and PulseAudio through its `default`), tested. Its WASAPI and Core Audio outputs compile but haven't played sound yet: check them on a Windows computer and a Mac as Fabric Media's own Tasks page says, then play a sound and a video in Files.

### The 0.4 release

#### Summary

From the Native UI Plan's Phase 5 (done 2026-12-05): the Tauri app and the web frontend are gone, and the release workflow (`.github/workflows/deploy.yml`) builds and signs the native app's bundles with cargo-packager and places them as the Tauri app's were, so its last update installs the native app. Before the first push that releases it:

- Publish FabricUI, FabricMedia and FabricRecorder to crates.io (their Publish pages), so the workflow builds without the local patches.
- Commit `Cargo.lock` once it names the published Fabric crates (the workspace's one lock, the native app's included), so builds and the notices check are locked, then run `PowerShell/Notices.ps1` and commit `native/THIRD-PARTY-NOTICES.txt`.
- Watch the first run: cargo-packager's bundles (the AppImage carrying WebKitGTK for website views, the macOS signing and notarization from the `APPLE_` secrets, Windows signing through `native/packaging/sign-windows.ps1`), and that the CDN's catalog lists them. Then update an installed Tauri app and check it becomes the native app, with its data.
- Deploy TaskProxy.com with the release. It now serves the remote viewer itself (its `remote-view/`, built into `/remote/dist/` by its Publish) and speaks the connection's protocol version 3, so a Tauri install connecting is told the two are different versions until it updates. Before deploying, publish FabricUI (the viewer builds against it) and commit the viewer's built files and `webapp/root_files/remote/THIRD-PARTY-NOTICES.txt` there.
- Optionally rename the `TAURI_SIGNING_PRIVATE_KEY` secret and its password (the workflow passes them on as `UPDATE_SIGNING_KEY`).

### Remote screens on a phone and a slow connection

#### Summary

From the Native UI Plan's Phase 5. Remote browsers see the app's own screens, drawn on the computer and shown by the remote viewer TaskProxy.com serves (its `remote-view/`) on a canvas; it was checked in a desktop browser. Check it on a phone (touch, the on-screen keyboard while a field has focus, pinch zoom) and over a slow connection (frames are pulled one at a time and only what changed is sent; if it's slow, compressing frames may help).

### The tray icon on Windows

#### Summary

The tray icon (Settings' Tray Icon card, `native/src/tray.rs`) was checked on Linux (KDE). On Windows it's only type-checked: turn it on, and check the icon shows, its menu lists the open project's favorites and runs them, and Show and Quit work.

### Check the language packs' install steps on Windows and macOS

#### Summary

From the IDE Plan. Each pack's install steps were only run on Linux. On a Windows computer and a Mac, install each pack from Tools, Plugins, Languages, run its install steps with their Run buttons, and press Check Again. Each pack should then say where its server is:

- **Rust:** `rustup component add rust-analyzer`
- **C#:** `dotnet tool install --global csharp-ls`
- **PowerShell:** downloads PowerShell Editor Services into `~/.taskproxy/powershell-editor-services`
- **Biome:** `winget install --exact --id BiomeJS.Biome` on Windows, `brew install biome` on macOS

This checks that each server runs once installed:

```pwsh
foreach ($server in 'rust-analyzer', 'csharp-ls', 'biome') {
    try { Write-Host "${server}: $(& $server --version 2>&1 | Select-Object -Last 1)" }
    catch { Write-Host "${server}: not found" }
}
$editorServices = Join-Path $HOME '.taskproxy/powershell-editor-services/PowerShellEditorServices/Start-EditorServices.ps1'
Write-Host "PowerShell Editor Services: $(if (Test-Path $editorServices) { 'found' } else { 'not found' })"
```


### Check Results

**Linux**: All 4 language packs and servers installed correctly.
**Windows**: All 4 language packs installed; All 4 servers failed to install.
> **Update**: Restarting Task Proxy allowed Biome and PowerShell servers to be installed. C# and Rust still failed after restart.
> C#: `csharp-ls` failed to update due to invalid settings file in tool's NuGet package - DotnetToolSettings.xml was not found in the package. Tool `csharp-ls` failed to install.
> Rust: term `rustup` not recognized. These processes need to make sure the dependencies they require are installed if when absent ask the user if they would like them installed.
**MacOS**: TODO

**Fixed (2026-12-04), to check again once the packs are published:** a pack now lists what its install steps need first (`needs`), and the Languages tab offers to install whatever is missing before the pack's own steps. Rust needs rustup (installed with winget on Windows, rustup's installer on macOS and Linux); C# needs the .NET 10 SDK, which current csharp-ls versions need: the `DotnetToolSettings.xml` error is what an older SDK gives. Publish the packs from TaskProxyPlugins (`scripts/publish.ps1`), then on Windows remove and install the C# and Rust packs, run the steps offered, and check again. Still unexplained: Biome and PowerShell installing only after a restart; if it happens again, note what Check Again said before restarting.

**Fix Failed**: Neither C# nor Rust installers did anything different after the update. Both still fail to recognize requirements are missing and offer to install.

### Screens: the parity pass

#### Summary

From the Native UI Plan. Every native screen looks and works as the web one does, only drawn natively. Done: the window's layout (the nav with its logo, project picker, page links with their icons, folders and the project's screens as icons; the header with its title bar and the Updates, Save, Feedback and Tools icons; the favorites bar under the page; the Tools drawer with the web one's tabs, each side moving and closing), Web UI's icons with their shapes, fills, shades and counts, Files (Files and Search, the name filter, git marks, the tree's menu, Problems and References under the file), the Terminal Manager (Show scripts, the Script list, the script and its runner beside the terminal), the Task Manager, Variables (with its help), Alerts, Theme (tiles and Adjust colors, applied natively), Accessibility, and the Git Controller (its top row, status box, file rows and the aligned diff with Show Full File). Also done: the Task Manager's details open under the chosen row, Web UI's text size (16 px), its widget colours (plain buttons on the surface, tabs in the tabs' colour with the shown one in the active colour, selects as fields, switches outlined in primary, message fields on paper), the diff's look, and the drawers docked beside the page or floating over it (closed by a press elsewhere) with Web UI's dock toggle. The project and repo pickers show each project's icon (or its initials' tile) and its git status as Web UI's badges. Found while recording the videos and fixed: the Git Controller's files step with the arrow keys, a page added to the navigation opens empty (no "File not found"), a segment made a heading before it has text stays one, spaces and lines typed at a segment's end stay, and the Remote URL shows the address the repo's config names, not one an `insteadOf` rule rewrites it to. Compare a screen with `taskproxy-native --snapshot` (built with the `snapshot` feature).

### Media: audio decoders

#### Summary

From the Native UI Plan. AAC is patent-encumbered, so the computer's own decoder decodes it, never one Task Proxy ships (Fabric Media's `fabric_system_codecs`, 2026-12-07): FFmpeg's libavcodec on Linux (loaded when first used; tested here), Media Foundation on Windows and AudioToolbox on macOS (both only compiled so far). To check: on Windows and macOS, open an `.m4a` and an `.aac` file in Files and play them; on Linux without ffmpeg, the player says to install it and the web view plays the file below.

- Done in Fabric Media: WAV, FLAC, Vorbis, MP3 and Opus (`fabric_wav`, `fabric_flac`, `fabric_vorbis`, `fabric_mp3`, `fabric_opus`), each tested against files made from known samples or ffmpeg's or libopus's own decode (Opus's SILK bit-exact, CELT within 2e-7).
- Done: the containers Ogg, MP4 and MOV, Matroska and WebM (`fabric_ogg`, `fabric_mp4`, `fabric_matroska`), with FLAC, MP3 and Opus decoding from each and Vorbis from Ogg and WebM.
- Done: Files plays `.wav`, `.flac`, `.mp3`, `.mp2`, `.ogg`, `.oga`, `.opus`, `.mka`, `.m4a` and `.aac` itself (AAC also in MP4 and Matroska, its encoder's delay and padding left off as the file says).

### Media: video decoders and playback

#### Summary

From the Native UI Plan. H.264 and HEVC are patent-encumbered, so the computer's own decoders decode them (2026-12-07): FFmpeg's libavcodec on Linux (tested here), Media Foundation on Windows (HEVC needs Microsoft's HEVC Video Extensions) and VideoToolbox on macOS (both only compiled so far). To check: on Windows and macOS, open an H.264 MP4 with AAC sound in Files, the Git Controller and a page, play it, seek back and forward, and check its colours and that its sound keeps in step. A format that can't play natively plays in the isolated web view, with why above it. PDF previews come with the PDF writer's reader, or open in the system's viewer.

- Done: fragmented MP4 (`moof` boxes with `mvex`'s defaults, as streamed and recorded video is written) reads as its unfragmented file does, so Files plays it.
- Done: VP9 (`fabric_vp9`, profiles 0 to 3, bit-exact with libvpx on 23 fixtures) and AV1 (`fabric_av1`, main and high profiles with film grain, bit-exact with dav1d on 25 fixtures; profile 2 refused).
- Done: VP8 (`fabric_vp8`, bit-exact with libvpx on every fixture), and playback (`fabric_media::video`: a WebM, Matroska or IVF file's VP8 track, the frame for any moment decoded on from where it is or from the nearest key frame).
- Done: VP9 and AV1 play as VP8 does, from WebM, Matroska, MP4 (`vp09`, `av01` with its `av1C`) and IVF.
- Done: H.264 and HEVC in MP4, MOV and Matroska, with B-frames (frames stored out of the order they're shown), play as VP8 does, with AAC sound; MP4's edit lists are read, so a video's first frame shows at 0 and its sound keeps in step; a page's video decodes its frames off the window's thread as Files' does.
- Done: native Files plays `.webm`, `.mkv`, `.mp4`, `.m4v`, `.mov` and `.ivf` video itself (falling back to the web view, saying why, for a codec the computer can't decode, or for sound it can't) (`files_video.rs`), with its sound in step through Fabric Media's player (the player's position is the clock), Play, Pause, Stop and a seek slider; a video it can't decode goes to the web view. Media files are decided by name, as the web Files decides them.

### Follow changes made on disk

#### Summary

The services still watch the open project's `.taskproxy/` folder (`project_watch.rs`, the `project-files-changed` event), but no native screen listens: a change made through git, an editor or Claude to `Navigation.json`, `Variables.json` or a page doesn't show until the project is opened again. As the Tauri app did: read the navigation and variables again, draw the page shown again from its file when it has no unsaved changes, or keep them and say by Save that the file changed underneath; and before a page's block runs, read a page with no unsaved changes from disk again.

### The release workflow: the AppImage's library notices

#### Summary

`PowerShell/AppImageNotices.ps1` writes `native/LINUX-LIBRARY-NOTICES.txt` for the system libraries an AppImage bundles, but no workflow runs it: run it in `.github/workflows/deploy.yml` on the AppImage cargo-packager makes, and bundle it again with the notices, before the first release (see the [Tasks](/tasks) page, In Review).

### Remote screens: screen readers

#### Summary

Remote browsers see the app's own screens on a canvas (the remote viewer, TaskProxy.com's `remote-view/`), and a screen reader reads nothing on a canvas: give the viewer FabricUI's access tree for each frame (the computer has it in `FrameOutput::access`) as hidden page elements with their roles and labels, and pass their actions back.

### The tray icon on macOS

#### Summary

The tray icon (Settings' Tray Icon card, `native/src/tray.rs`) is on Linux and Windows. macOS needs its menu bar item (`NSStatusItem` with a menu) written and checked on a Mac; Settings says it isn't on macOS yet.

### Database queries in pages

#### Summary

(2026-12-08.) A **Databases** screen (among the project's screens) and `taskproxy-query` blocks on pages.
- **Connections** are in `.taskproxy/databases.json`: SQL Server, PostgreSQL, MySQL, SQLite (a file of the project) and SurrealDB (its HTTP API). Each has one place for every environment, or one place per environment.
- **The dialog offers choices:** the kind, the project's environments, its saved servers' hosts, its SQLite files, and the variables that can hold the password. **Test** lists the tables.
- **A block** names its connection (`@connection`) and can set `@rows` and `@timeout`. Its `{NAME}`s are sent as parameters.
- **Results:** a tab for each result, a sortable table, a hundred rows a page, Copy as CSV and Export CSV. **Tables** lists the tables and columns, and **Write with AI** drafts the query.
- **Safety:**
  - Reads run in a transaction that's rolled back; SQLite also opens read only.
  - A change asks first, and in a protected environment its name must be typed.
  - Rows and time are limited, and only trusted projects run queries.
  - A browser runs only blocks saved on a page, with secrets masked in the answer.
  - What ran is kept per page on this computer (`_queryLog`).
- **Network:** connections go through the computer (`Os::tcp_connect`), so tests reach no database.
  - SQLite is tested for real. SurrealDB is tested through the played network.
  - PostgreSQL, SQL Server and MySQL are checked only up to the connection, refused by the played computer; no unit test can run their protocols.
- **Not yet:**
  - Completions in the page editor. The tables are listed beside the block instead, a column copied on click.
  - Through a project's VPN: that task is still to come.
- New crates: tokio-postgres, tokio-postgres-rustls, tiberius, mysql_async, rusqlite (bundled SQLite), rustls-native-certs. `Notices.ps1` lists them on the next Publish.

**Check by hand:**
1. Add a SQLite connection and run a query block against it.
2. Connect to a real PostgreSQL, SQL Server and MySQL database (dev ones): Test, then run a read and a change.
3. Try a change in a protected environment.

### Choices, not typing: the other screens

#### Summary

(2026-12-08, Erik's rule: offer options and pickers instead of text fields; add and edit forms are dialogs.) The shared pickers are `native/src/pickers.rs`, which now also has the time and interval lists, `choose`, `schedule_ui`, `pattern_ui` (a folder chosen stands for `folder/**`), `script_ui`, `log_searches`, `PORTS` and `PathPicker::files_only`.
- **Servers:** Add and edit in a dialog. Hosts are offered from the project's other servers and its database connections, and users from its other servers. The port is SSH's own, or another that's typed. The key file is picked from the project, or with **Choose a Key File on This Computer** in the desktop's dialog (hidden on remote screens; the host's `pick_file` with no extensions now takes any file). Commands are rows with a name, a command and a remove button, plus **Add Command**.
- **Triggers:** a new dialog (`triggers_edit.rs`) with **Add Trigger** and **Edit …**. It runs a script picked from the project's `.ps1` files, an agent from its agents, or a typed command. Times and intervals come from lists. File patterns come from the folder picker, with typing to narrow them. Log searches come from saved reports. It also covers pipelines, new tickets (none, every one, or matching a search) and Delete. **Edit Triggers** is now **Open triggers.json**.
- **Services:** a new dialog (`project_services_edit.rs`) with **Add Service** and **Edit …**; the Compose file's services have no Edit. It starts with a script picked from the project or a typed command. The port comes from common development ports, or another that's typed. Health is a choice, with **Use http://localhost:…/** offered. **After …** buttons list the other services. The file's `compose` setting is kept on save.
- **Setup:** a new dialog (`setup_edit.rs`) with **Add Requirement** and **Edit …**. Its kinds are a known tool from the services' `known_tools()`, another program, a variable chosen from the project's, a file picked from the project or typed, and a port from the list or typed. Scripts that need it are picked from the `.ps1` files.
- **Agents:** times and intervals now come from the shared lists. **Only when these files changed** and **When files change** use the folder picker. The **Day's limit** is a list that's kept at once; **Keep Limit** is gone.
- **Page inputs** (`kind: file`): the file chosen shows as a chip, the files are buttons, and a field to narrow them appears when there are more than twelve.
- **Favorites:** a parameter read **From data** offers the project's and global variables in a list.
- **Team Notifications:** under **Messages**, each field is a button that puts `{field}` at the end of the message.
- **Runbooks:** **Draft a Runbook with AI** lists the project's run records, newest first. **Use …** puts one in the notes.
- **Variables:** **Add …** buttons offer the keys the page and the other scope use that this scope lacks.
- **Git Controller:** the Ignore tab's **New .gitignore** picks its folder from the repo, and **Check a path** picks from the repo's files, ignored ones included. The ticket **Trailer** and **Template** are lists, and another can still be typed.
- **Git Across Repos:** the script run in each project is picked from the open project's `.ps1` files.
- **Checked, no change needed:** Databases, Parts, Logs' source dialog (already choices), the Navigation Manager (name only; the icon comes from the icon search), Dependencies (no fields), runbook step notes, the ticket timer's minutes (filled in from the timer), Settings' import suggestions (free text), and the remaining fields that are names, descriptions, searches, commands, secrets or addresses (Files, Terminals, Logs' filters and watches, Search, AI settings, Remote, the Task Manager).

**Check by hand:**
1. Servers: add one, choosing a host a database connection uses and a key file from `~/.ssh` in the desktop dialog. Add two commands, remove one, save, and run the other.
2. Triggers: add one that runs a script at a time each day when a folder changes, then edit it to run an agent. Check `.taskproxy/triggers.json`.
3. Services: add one with a script, port 5000, an address health check and **After** another service. In a project with a Compose file, check its services have no Edit and stay out of `services.json`.
4. Setup: add a known tool with a script that needs it, then edit it into a variable. Add a file and a port.
5. Agents: make one with a time, an interval and a folder for **When files change**, and change the day's limit.
6. A page with a `taskproxy-input` of `kind: file` and a filter matching many files: narrow the list, choose one, then remove the chip.
7. Favorites: set a parameter to **From data** and choose a variable from the list.
8. Team Notifications, then Runbooks, then Variables: put fields into a message with the buttons. Draft a runbook from a run's record. Add a key offered from the other scope.
9. Git Controller: make a new `.gitignore` in a folder chosen from the repo, check an ignored file, and choose a trailer and a template. In Git Across Repos, pick the script to run in each.

### UI standards and the Tasks screen

#### Summary

The foundation of the app-wide UI review: the **UI Standards** page (in the nav after The App) sets the rules for headers, dialogs, Delete, lists, filters, spacing, alerts, markdown editors and tabs, and `native/src/layout.rs` holds the shared pieces every screen uses for them. Tasks is the reference screen.

**Shared pieces:** `screen_header`, `toolbar`, `section` and `section_header`, `empty_state`, `list_detail`, `chip_toggles`, `DialogForm`, and `markdown_editor` (the markdown beside its live preview, through the same split Terminals uses: Both, Markdown or Preview, the choice kept for every editor in `app-markdown-view`). FabricUI's split can now show its first pane while only one fits (`SplitOptions::alone_first`), so a narrow editor shows the markdown first and a narrow list shows the list.

**Tasks:**
- "Tasks" heads the screen, with Import Pages and New Item at its right; the empty gap above the toggles is gone.
- The scope switch, then the tabs, then the filters as chip rows (Show, Status, Tags with Quick Tags, Tagged with removable chips and a compact Any tag list).
- An empty list offers New Item; the list and the item chosen share the width, one at a time when narrow (a strip shows the other).
- An item's name has Edit (and Publish Story when it can be) at its right. **Delete moved into the Edit dialog** (now "Edit Item"), at the left beside Cancel, still asking first.
- Links are chips on one row with Add Link; no more "Links None".
- Each field is written beside its live preview.
- Every Tasks dialog uses `DialogForm`: fields scrolling, Cancel left, primary right.

**Markdown editors with a preview:** Tasks' fields, page segments (previewed as the page draws them, every segment tool kept), agent instructions, part descriptions (now markdown, drawn as markdown in the part's view), AI instructions (Settings' AI tab and each row's Instructions for AI dialog), a runbook step's notes, Draft a Runbook's notes, and a pull request's description in Git Across Repos. Left as plain text: commit messages, Team Notifications' wording (chat services' own markup, with its own filled preview), prompts to AI, page inputs, ticket worklog comments and feedback.

#### Testing

Check by hand in the running app:
- Tasks at full width and narrow: the header's buttons stay with the title, the filters sit right under the tabs, Any tag is a short list, narrow shows one pane with a strip to the other.
- Edit an item: Delete Item is beside Cancel and asks first; Save is at the right.
- Type in a field, a page segment, an agent's instructions and the AI instructions: the preview follows. Switch View to Markdown and Preview, use the strip, restart the app: the same view shows.
- A page segment's preview runs its code blocks and shows its pictures as the page does; Split, Merge and paste a picture still work while editing.

#### Notes

Tests: `layout::tests` (header actions, dialog buttons' order, chip toggles, empty state, list and item, the editor's views and that they're kept, a late patch never undoing a newer view, narrow editors showing the markdown), `tasks::tests::an_item_is_edited_beside_its_preview_and_deleted_from_its_edit_dialog_after_asking`, and FabricUI's `split::tests::a_split_can_show_its_first_pane_while_only_one_fits`. FabricUI must be published before the app builds without the local patch.

The rest of the app's screens are being brought to the standard screen by screen.

### UI standards on Settings and the Tools panels

#### Summary

Settings (every tab and card) and the Tools panels follow the UI Standards page: a header with its actions at the right, add and edit in dialogs, Delete asking first and never the most prominent button, empty states, sections, and chips for filters.

**Settings:**
- Projects: "Your Projects" heads the tab, with Git Across Repos, Add Multiple Projects and **Add Project** at its right. Add Project opens a dialog (name, then **Choose Folder**); the name field and buttons are gone from the tab. No projects shows an empty state with Add Project. (The first-run page keeps its own name field and Select Project Folder.)
- Security Key: a header. **Delete Key** is a plain button and asks in a dialog.
- Import: a header, and empty states for no project open or no markdown files. AI suggestions are a section with Clear Suggestions at its right.
- Performance: a header, Priority and CPU Threads as sections.
- AI: a header. Providers is a section with Discard Changes, Add Provider and **Save Providers** at its right; no providers shows an empty state. A provider's buttons are at the right of its card: Refresh Models, Test, then **Remove Provider** (plain, asking first). A model row's Remove is a small trash button; Remove Key is plain.
- Local Models: a header, sections (Keep a Model Loaded, Loaded Now, Writing with Its Models with Open AI Settings at its right). **Pull by Name** at the right of Installed Models opens a dialog; no models shows an empty state leading to Choose a Model. A model's Delete Model is plain, last, and asks in a dialog.
- Keymap: a header with Export and Import at its right; the toolbar has the ready-made set, Reset All (now asking first) and Use This Set.
- Danger: a header and two sections, Remove the Current Project and Update Pages, each with its button at the right of its title (no longer red) and asking in a dialog.
- Application Updates card: the version at the left, Check for Updates then Install Updates at the right.

**Tools panels:**
- Variables: a "Variables" header with **Add Variable** (Project and Global tabs) opening a dialog that offers the keys used elsewhere as chips; the Enabled switches are chips under it. Manage Environments opens a dialog (rename, colour, protected, Delete asking first, Add Environment, .env files and comparison; Done closes it). Each row's Delete is its last button and no longer red. Empty scopes show an empty state.
- Terminals: Kill All is plain and asks first. The runner's buttons end with **Run** as the primary action. Save Script As is a form dialog (Save waits for a name).
- Processes: a header with Refresh; a process's Copy command, Force close and Stop buttons sit at the right, none red, each still asking first. Delete Filter asks first.
- Alerts: a header with Clear All; no alerts is an empty state.
- Theme and Accessibility: headers; Adjust Colors and Text Size are sections, their Reset at the right of the title (Text Size's only while changed).
- Plugins: a plugin's name has Turn on/off, Update and **Remove** (last, plain, asking in a dialog) at its right; Install Plugin asks in a form dialog; no plugins is an empty state leading to Available; settings and "It Can" are sections, Save at the right after any Clear buttons. Languages: sections, a pack's buttons at the right with Remove last, plain and asking first.
- Account: Remote Connections is a section with Sign In at its right when signed out. Remote Connections' sections (Waiting for Approval, Approved Browsers, Your Computers with Refresh, Activity with Show Activity) have their actions at the right; an approved browser's Remove is last, plain, and asks in a dialog; Refuse is no longer red. Sync Variables has Sync Now at its title's right; Remove from Sync asks in a dialog; Link and Unlink sit at the right of the project chosen.
- Search: where it searches and how it matches are rows of toggle chips.
- Feedback: a form dialog; Send Feedback waits for a message, saying why.
- A protected environment's typed-name question is a form dialog.

#### Testing

Check by hand in the running app:
- Settings at full width: each tab's title sits at the top with its buttons at the right; Add Project's dialog adds a project; Delete Key, Remove Project and Update All Pages each ask in a dialog and do nothing on Cancel.
- AI tab: add a provider, change it (the warning shows), Save Providers; Remove Provider asks, and Discard Changes brings it back before saving.
- Local Models: Pull by Name pulls a model; Delete Model asks first.
- Tools at its usual (narrow) width: Variables, Processes, Terminals, Alerts, Theme, Accessibility, Plugins and Account headers keep their buttons with the title or wrap under it at the right; nothing is cut off.
- Variables: Add Variable with a key offered, then one typed; Manage Environments renames, recolours, protects, adds and deletes (asked) an environment; .env import still works from the dialog.
- Terminals: Kill All asks; Run is the last button; Save As needs a name.
- Plugins: Remove asks in a dialog; Install from the Available tab asks in a dialog with what it can reach.
- Keymap: Reset All asks; Export and Import still work.
- The website loops that show these screens (`add-first-project`, `processes-filter`, `variables-*`, `your-computers`, the import loops) still record.

#### Notes

Tests run, each by name: `home::tests` (project tiles and the header, Delete Key's dialog, Update All Pages, Save Key's row, the kept tab and generated key), `settings::tests` (updates, priority), `local_models::tests` (Delete Model's dialog, Pull by Name's dialog), `plugins::tests::installed_plugins_are_listed_beside_the_one_chosen_with_its_settings`, `remote::tests` (removing an approved browser asks), `sync::tests` (Remove from Sync asks), `variables::tests` (Add Variable's dialog, deleting asks), `terminals::tests` (Kill All beside the list), `keys::tests` (Reset All asks), `shell::tests` (Feedback, alerts), `search::tests`, `protect::tests`, `account::tests`.

`record.rs` (outside this batch) still names "Select Project Folder" in the `add-first-project` loop, which the first-run page keeps, and the Processes filter loop's labels are unchanged. The Help panel's chrome (title left, Detach and Close at the right) already matched the standard and is unchanged.

### UI standards on the Git Controller, Files, Pages, Navigation and Favorites

#### Summary

The app-wide UI review for the Git Controller (with its Maintenance tab), Files, Pages, the Navigation Manager, Favorite Scripts and the plugin pages' own chrome, built on the shared pieces in `native/src/layout.rs`.

**Git Controller:**
- "Git Controller" heads the screen, with **Open in GitKraken**, **Open in VS Code** and **Git Across Repos** as buttons at its right (they were a row of underlined links).
- The toolbar under it: **Repo** and the repo picker at the left, **Refresh**, **Stash**, **Pop Stash** and **Revert All** (last, asking first) at the right. The picker takes what the buttons leave, and the buttons go under it, still at the right, when the window is narrow, so the row never runs past the page's edge.
- Changed files are compact plain rows: a small Include choice, the change as a small coloured badge, the name in bold, its folder and size dimmed, the chosen row marked, and an outlined Revert or Delete at the end.
- Run Before Commit's parameters sit under the script choice: switches side by side, as many as fit whole on a row (a checkbox measured its name against what was left of the row, so "SkipScreenshots" broke mid-word), each other field on a row of its own.
- Every question is a `DialogForm` (Cancel left, the action right): Revert All, Force Pull, a file's Revert or Delete, Merge, Delete Branch, Delete Token, and Trust Project and Commit (it was a row under Commit). New Branch asks for its name in its dialog, Create pressable only once named.
- Branches has **New Branch** at the right of its title (from the branch checked out); a branch's Delete stays last in its row.
- Ignore: **New .gitignore** is at the right of the file choice and opens a dialog with the folder picker. "Check a path" and "Authentication Settings" are sections, not headings.
- The tabs under Commit (Branches, Ignore, Auth, Queue, Maintenance) scroll when taller than the window; they were cut off at its bottom.
- Maintenance: a **Repository** section (Compact Repository, Start History Again, Force Push) with what they said under it, and **What takes the room** with Read Again and Remove from History at its right; an empty history says so.

**Files:** New File, New Folder and Refresh are small buttons at the right above the tree; New File, New Folder, Rename and Delete ask in a dialog (Create pressable once named, Enter does it; Delete says the trash keeps it). The tree's message is a closable alert. Rename Symbol and the trust questions (language server, Run, Write with AI) are dialogs. A file changed on disk shows a warning alert above Reload and Overwrite. No project open shows an empty state.

**Pages:** Import and Write the Page with AI use `DialogForm` (hint when Write with AI has nothing to send); a segment's Write with AI asks to trust the project in a dialog.

**Navigation Manager:** "Project Navigation" with **Revert**, **Add Folder**, **Add Page** and **Save** (last) at its right, a warning while there are changes, the list and the item chosen side by side (one at a time when narrow). The item's name is its heading, Delete is small at the bottom and always asks: a folder now asks too (it was deleted at once), saying how many links go with it; a page offers Remove Link Only (right) or Delete Page (beside Cancel). Cancel is now Revert.

**Favorite Scripts:** "Favorite Scripts" with **Add Script** at its right; an empty state offering it; Add Script lists the page's scripts and the project's files in a dialog; messages are closable alerts; the favorite chosen has its name as a heading with **Run** at its right; Remove Favorite is small, last, and asks in a dialog; moving up and down are arrow icons; Trust Project & Run is a dialog.

**Plugin pages (chrome only):** "Set up … for …" is the screen's header; Confirm and the picture opened larger use `DialogForm` (Close left, Copy image right, what copying said above them); Try again sits at the right under its alert.

#### Testing

Check by hand in the running app:
- Git Controller at full width, then narrow the window: the header's three buttons stay at the title's right; the Repo row's buttons drop under the picker instead of running off the edge; nothing is cut off.
- Choose a Run Before Commit script with several switches (Publish.ps1): each switch's name is whole, wrapping to the next row as a whole.
- The changed-file rows: Include choice, badge, name, folder and size are readable in a light and a dark theme; the chosen row is clear; Revert asks first.
- Branches: New Branch opens the name dialog; Create is greyed until a name is typed. Ignore: New .gitignore's dialog picks a folder. Maintenance: the two sections and their buttons.
- Files: New File and Rename in their dialogs, Enter creates; Delete asks and the file goes to the trash.
- Navigation Manager: Add Page shows the warning and enables Save and Revert; deleting a folder asks; narrow the window to see one pane at a time.
- Favorites: Add Script's dialog, Run beside the name, Remove Favorite asking.
- A plugin page's image opened larger: Copy image and Close.

#### Notes

Tests: `git::tests::the_header_holds_the_links_and_the_toolbar_stays_within_the_page`, `git::tests::run_before_commit_switches_stay_whole_on_their_rows`, `git::tests::new_branch_asks_for_its_name_in_a_dialog`, the Git Controller's tests updated for buttons in place of links, `nav_manager::tests::the_header_holds_the_actions_save_last_and_changes_are_said` (replacing the Cancel/Save column test), `favorites::tests::a_favorite_is_added_from_a_dialog_and_removed_only_once_asked`, and `files::tests::new_files_are_made_in_the_folder_chosen_and_a_search_match_opens_at_its_place` (now checking the dialog). Help updated: Git Controller, Documentation & Navigation, Files.

### UI standards on Parts, Agents, Databases, Servers, VPN, Setup, Services and Triggers

#### Summary

Part of the app-wide UI review: eight of the project's screens brought to the UI Standards page with `layout.rs`'s shared pieces.

**Every one of them:**
- The screen's title at the left with its actions at the right of the same row (`screen_header`): its file (Open setup.json, Open services.json, Open triggers.json) first, the Add or New action last. A line under the title says what the screen is.
- An empty list says what it would hold, with its Add action (`empty_state`).
- Items are cards with their name in bold, a line of what they are, and their buttons at the right of the last row: **Edit**, then the one that matters most (Open, Run, Test, Install, Start or Stop, Run Now, a server's commands).
- **Delete moved into each Edit dialog**, at the left beside Cancel, and asks first, naming what goes and what's left as it is. The Edit dialog closes for the question (as Tasks' does), which also fixes Setup, Services and Triggers leaving an Edit dialog open on the wrong item after a delete.
- Every add and edit dialog is a `DialogForm`: fields scroll, a hint says what's missing, Save is at the right and disabled until ready, and a failed save is said in the dialog, above its buttons.
- The lists scroll under a header that stays (before, a long list ran off the bottom of the page).

**By screen:**
- **Parts:** the list beside the part opened (`list_detail`), so All Parts is gone; Delete Part is in its Edit dialog; Errors, Recent commits, Docs, Tickets, Scripts and Code are titled sections, Open in Logs at the right of Errors.
- **Agents:** cards in place of the table, each with its On here switch, Edit and Run; the tokens today and Day's limit in the toolbar; Jobs as cards with Stop at the right. The dialog: Most steps and Most tokens a job are chosen from lists, New tickets is No / Every new ticket / Those matching a search as on Triggers, and a log search is chosen from the saved ones or typed.
- **Databases:** the port is The kind's own or Another port; a saved server is chosen, or one typed. Test's answer shows under its button.
- **Servers:** a server's commands are its card's buttons beside Edit.
- **VPN:** Import Profile is in the header (Import Another Profile once there's one); Remove Profile asks first; Sign In has Revert beside Save Sign In and a warning while there are changes; Add Port Forward is at the right of Port Forwards, and Delete Forward is in a forward's Edit dialog.
- **Setup:** "… of … ready" with Check Again and Install All at its right; what the project needs is chosen from a list with icons.
- **Services:** Start them when this project opens and "… of … healthy" with Stop All and Start All at the right.
- **Triggers:** Pause every trigger under the header; each card's On here switch, Edit and Run Now.

**Bug fixed on the way:** Add Part's Logs section asked the log index for its fields once, as the dialog opened; when the index was still reading, the **Field** list never appeared until the dialog was opened again (and the Parts test failed now and then). It now asks again each second while the index has no fields.

#### Testing

Check by hand in the running app, on a project with a few of each:
- Each screen's header: the title at the left, the buttons at the right of the same row, Add or New last. Narrow the window: the buttons go under the title, still at the right.
- Each screen with nothing in it yet: the card saying what it's for, with its Add button.
- Edit an item on each screen: Delete is beside Cancel, asks first, and the item goes once confirmed; Cancel on the question leaves it.
- Parts: open a part, then narrow the window: one pane shows with a strip to the other, and opening a part shows it.
- Agents: an agent's card shows its On here switch, Edit and Run; Most steps and Most tokens are lists; a ticket search shows only for Those matching a search.
- VPN: Remove Profile asks first; change the username, see the warning, Revert it.
- A long list on any of them scrolls while the header stays.
- Add Part right after opening a project whose logs are indexed: the Logs section's **Field** list appears once the index has read them, without reopening the dialog.
- Help for each screen reads true to what's on it.

#### Notes

Tests changed, each run by name and passing: `parts::tests::a_part_is_added_from_choices_and_shows_its_commits_errors_docs_and_scripts`, `parts::tests::a_part_is_edited_with_a_folders_suggestions_and_deleted_after_confirming`, `parts::tests::a_parts_open_tickets_are_listed_from_its_search`, `agents::tests::agents_are_made_turned_on_here_changed_and_deleted`, `agents::tests::agents_are_listed_and_an_untrusted_projects_refused`, `databases::tests::a_connection_is_made_from_choices_tested_and_deleted`, `servers::tests::a_server_is_added_and_its_command_run_from_a_button`, `vpn::tests::a_profile_is_imported_and_a_forward_made_from_choices`, `setup::tests::a_requirement_is_added_and_edited_from_choices`, `project_services::tests::a_service_is_added_from_choices`, `triggers::tests::a_trigger_is_added_and_edited_from_choices`, `triggers::tests::a_trigger_is_turned_on_here_and_all_paused`, and the forms' own `agents::edit::tests::the_form_reads_an_agent_and_makes_it_again`.

### UI standards: Logs, Runbooks, Dependencies, Git Across Repos and ticket time

#### Summary

Part of the app-wide UI review: Logs (with its Search and Reports tab and the log source dialog), Runbooks, Dependencies, Git Across Repos, the header's ticket timer and the Git Controller's ticket picker brought to the UI Standards page, on the shared pieces in `native/src/layout.rs`.

**Logs:**
- "Logs" heads the screen with **Add Log Source** at its right; with no sources the page says what one is and offers the first.
- **Log source** sits under the header with **Edit Source** at its right; the log source dialog is a `DialogForm` (Cancel and Delete Source at the left, asked first, Save Source at the right).
- Level and Since are chip rows; saved filters are chips too (click one again to turn it off). **Save as Filter** opens a small dialog to name it.
- The line count is at the left of Clear, Copy Link, Copy Selected and Copy Shown, and what copying said shows under those buttons.
- Watched patterns: each with its runbook and **Edit** at its right; **Watch a Pattern** and Edit open a dialog (pattern, runbook chosen from the pages), **Stop Watching** in it asks first. Patterns can now be changed, not only removed.
- Search and Reports: reports are chips with **Edit Report** and **Save as Report** after them, in dialogs; reports can now be renamed, and **Delete Report** asks first. The search's choices are one toolbar; the entries' count is at the left of Export CSV, Copy Selected, Open File, New Ticket and Open part. With nothing indexed, the tab says so and offers Edit Source.

**Runbooks:** "Runbooks" heads the screen with **Draft a Runbook with AI** at its right; each runbook has **Open** at its row's right; an empty project says what a runbook is (and offers drafting); the draft dialog is a `DialogForm` with its notes beside their preview.

**Dependencies:** "Dependencies" with **Update N in Range** and **Check Dependencies / Check Again** at its right; Check Once a Day under it; Show and Manager are chip rows; the dependencies are a sortable table (Dependency, Where, Used, Newest in Range, Newest, Notices, Last Update, then In Range and To Newest at the right); the update dialog is a `DialogForm` with the release notes and the two choices.

**Git Across Repos:** "Git Across Repos" with **Fetch All** and **Refresh** at its right (they were on the Status tab); the projects switch, the group chosen, and **Edit Group**, **New Group** and **Choose Projects** in one toolbar; making, renaming and deleting a group are a dialog (Delete Group asks first) instead of fields across the page; opening pull requests asks in a dialog; an empty table says what to do first.

**Ticket time:** the Log Time dialog is a `DialogForm` (Keep Timing and Discard at the left, Discard now asks first; Keep for Later and Log Time at the right); a failure to log says so in the dialog. The day's entries dialog likewise, each entry's remove at its row's right, Copy the Week at its section's right, what sending said in the dialog.

**Git Controller's tickets:** chosen tickets are chips with a remove button; the search is a toolbar; the team's format is a titled section with **Save Format** at the right, disabled until changed, and a line saying it isn't saved yet.

#### Testing

Check by hand in the running app:
- Logs with no sources: the empty state's Add Log Source opens the dialog; add one, then Edit Source and Delete Source (asks first).
- On Live: click the Level and Since chips, Save as Filter, then click the saved chip off and on. Copy Shown: the note shows under the copy buttons, not at the top.
- Watched patterns: Watch a Pattern with a runbook, Edit it, Stop Watching (asks first).
- Search and Reports: Save as Report, Edit Report to rename, Delete Report (asks first); with no source indexed, the empty state's Edit Source.
- Runbooks: the header's Draft a Runbook with AI, a row's Open, and a project with none.
- Dependencies: Check, the Show and Manager chips, the table at full width and narrow (text fits its columns), In Range and To Newest opening the update dialog.
- Git Across Repos: Fetch All and Refresh at the top; A group: New Group, Edit Group (rename, Delete Group); Picked with none chosen; Open N Pull Requests asking in a dialog.
- Ticket timer: Stop, then Discard (asks first) and Keep for Later; the Entries dialog's remove, Copy the Week and Send.
- Git Controller: choose a ticket (a chip with a remove button), change the format (the unsaved line, Save Format).

#### Notes

Tests run: the Logs tests (`a_source_is_added_followed_filtered_and_watched`, `a_watched_pattern_is_added_and_edited_in_a_dialog_and_stopped_after_asking`, the source dialog's, the link test), `an_indexed_source_is_searched_counted_and_saved_as_a_report`, the Runbooks tests (with `a_project_without_runbooks_says_what_one_is`), `dependencies_are_checked_and_one_updated`, the Git Across Repos tests (with `a_group_is_made_renamed_and_deleted_in_its_dialog`), the ticket timer's, and the Git Controller's ticket tests.

The website loop `logs-server` in `native/src/record.rs` clicks the saved filter "Upload errors" as a Button; it's a ToggleButton chip now, so that step needs `Role::ToggleButton`.

### Setup: build the requirements with AI

#### Summary

(2026-12-08, Erik: "The Setup page needs a button that will use AI to check the project for requirements and automatically build the Setup requirements", then moved to the header's AI Guide.) On the Setup page, the AI Guide's **Build the requirements from the project** sends AI the project's manifests and toolchain files, CI workflows, its `.ps1` scripts with the programs they start, the setup parts of its README and CONTRIBUTING, and its `setup.json`, each cut short and every known secret value masked (command `setup_suggest`, Work, trusted projects only, with the new **Setup** integration in Settings, AI, Use AI For). Its answer is read defensively and checked as a save is, then shown in **Update Setup with AI**: new and changed requirements checked, with kind, name, versions, reason and source file, and what changes; ones AI didn't find offered to remove, unchecked. Apply saves only what's checked; nothing is saved without the dialog.

#### Testing

- Turn on **Setup** in Settings, AI, Use AI For, and give it a model.
- Open a trusted project with a `package.json` (engines), a `global.json` or `.csproj`, and a compose file; open Setup, then the AI Guide's **Build the requirements from the project**.
- Check the dialog: sensible tools with versions only where a file states them, a reason and source file on each, a changed one saying what changes, and nothing listed now proposed for removal unless you check it.
- Uncheck one and Apply: `.taskproxy/setup.json` has the rest, beside what was there, and the page checks again. Cancel saves nothing.
- With a secret variable whose value appears in a project file, check the provider never sees it (masked as `***`).
- Untrusted, or with Setup off in Use AI For: an alert says why, and nothing is sent.

#### Notes

The AI Guide wiring in the header is the AI Guide's own work; this adds `SetupPage::guide_actions`, `guide_run` and `guide_build_requirements` for it.
