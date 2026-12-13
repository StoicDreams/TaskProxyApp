---
id: "jz25wxzev6"
type: "story"
name: "Misc Features 1"
tags:
  - "problem:misc-features-1"
order: "zt"
created: "2026-12-12T01:35:08Z"
updated: "2026-12-12T01:35:08Z"
problem: "a0drwaqkd3"
solutions: ["ynh3zdpyqy", "0p0frqrt5a", "stpdtct9rq"]
tasks: ["bqf9qm7fn1", "jgt377qymt", "v2ayzybzkp", "gvga68p7nq", "9kz1kxp1f6", "xfbyejthgd", "854y23enpq", "gh4p1ugn7v", "stpdetect1"]
---

## Implemented

### Tasks: the built-in task system

#### Summary

(2026-12-08, from the Tasks page's "Tasks: a built-in task system", as Erik decided it.) **Tasks** among the project's screens (`/tasks`, `NativePage::Tasks`, `native/src/tasks.rs` with `tasks_dialogs.rs`, help `native/d/help/tasks.md`) keeps a project's Features, Problems, Solutions, Tasks and Stories, one markdown file each in `.taskproxy/data/` (the `taskproxy-items` crate, `items/`; the format is the [Task Items Format](/8ad0f631-2c80-41ee-9b2a-37ce90c1e028) page). The services are `services/src/services/tasks.rs` (`tasks_*` commands: View reads, Work changes; a browser or remote screen can't set Done), with files changed on disk read again through the project watcher (`tasks-changed`). This computer's own items are kept encrypted in `computer-items.enc` and sync between your computers as synced variables do (the `tasks` scope in `remote/variable_sync.rs`), switched on from the page's This Computer scope. Import Pages turns this project's Feature Ideas, Tasks and Review pages into items, with AI (the new **Tasks** integration in Settings, AI, Use AI For) suggesting each solution's problem; the pages are kept. This project's pages were imported into `.taskproxy/data/` for you to look at; the Review and Tasks pages stay as they are until you say the Tasks page replaces them, and Claude's notes change then. Website: the `tasks` and `tasks-story` loops and the Tasks tutorial.

#### Testing

**Check by hand:**
- Open **Tasks** in this project: the imported items list in order, Review's as Solutions In Review, Tasks' as Planned, Feature Ideas' as Problems in Concept. Check the problems linked to solutions (each solution's Problem line) and fix any by Link to an Item.
- Click the toggles (Show, Status, Tags, Show only items tagged): the list shows only what they say, and they're the same after restarting Task Proxy.
- Drag an item to another place, then look at `git status`: only that item's file changed.
- New Item while showing only a problem's items: the new one is linked to it.
- Edit a field, change the same item's file in an editor before saving, then Save: both versions show; try Keep Mine and Keep the File's.
- Set a problem's solutions to Done or Cancelled and Publish Story: the preview shows Implemented and Dropped, and publishing leaves one story file (Stories tab, searchable).
- This Computer: add a task, switch on Sync with your other computers on two computers approved for sync, and see it arrive; change it on both while apart and choose one of the two shown.
- Every Project lists every saved project's items and this computer's.
- From a remote screen at Work level, setting an item Done is refused; In Review works.
- With AI on for Tasks, Import Pages suggests each solution's problem.
- Once you're happy, say so: the Review and Tasks pages can then be retired and Claude's notes moved to putting finished work In Review on the Tasks page.

### To check

Every task of this solution is done or in review: check those tasks (dropping files into markdown fields).

#### Tasks

- **Tasks screen: less white space, as the UI standards say** (Done): The UI/UX needs a lot of work. A lot of wasted white space. Doesn't seem to follow the expected Task Proxy App UI standards.
- **Markdown fields: drop files, pictures and videos in** (Done): Markdown needs to support drag-n-drop for files, images, videos that would then be embedded where they are dropped with the file saved in a .taskproxy/files/[context] folder.
- **Every Solution and Task links to a Problem or Feature** (Done): (2026-12-09, Claude.) Saving, tagging, deleting, changing a type, publishing and importing are refused when a solution or task would be left without a problem or feature. New Item asks what it belongs to (Belongs to). One without (from before, or written by hand) is marked **No problem or feature** in the list and its details.
- **What's left before a story, said on each item** (Done): (2026-12-09, Claude.) A problem's details list what stops its story (no solutions, each solution and its tasks not Done or Cancelled, a task linked only to it), each with a link to open it; a solution or task says the same of its problem, and the list says "story ready" or how many things are left. Publishing stays a person's choice (Publish Story).
- **The flow: a problem, proposals, one chosen, its tasks** (Done): (2026-12-09, Claude.) Problems and features carry no status; a new solution starts as a Concept and a new task as Planned. Each item's **Next Step** box says what the flow asks next: Propose a Solution (a problem or feature), Choose This Solution (a proposal: Planned, the other proposals Cancelled), Add Task (a chosen solution; the task carries the solution's problem too). Publishing a problem takes its solutions' tasks into the story. This project's items were reorganized into the flow.
- **A plugin's pages show once its settings are saved, and alert links keep the layout** (Done): (2026-12-08, Claude.) Saving a plugin's settings (a GitHub token) left the nav without its pages until something else listed the plugins again: saving, using in a project and choosing a sign-in now tell every screen (`plugins-changed`), and the Plugins screen and a plugin page's setup count a save as a change. Following a link in Alerts no longer closes a docked Tools drawer, and opens its page in a new tab of the focused pane when split.

### Setup finds a project's needs and installs them

#### Summary

(2026-12-10, Erik's request.) The Setup page finds what a project needs from its own files, without AI, and gives each requirement a real script to install it on this computer, the steps that configure the project after, and one setup script for the whole of it saved in the project.

#### Testing

### To check

Every task of this solution is in review: check task "Setup: detect requirements, install and configure scripts, one setup script".

#### Tasks

- **Setup: detect requirements, install and configure scripts, one setup script** (Done): (2026-12-10, Erik's request.) Four parts:

## Dropped

### Logs as reports beyond this computer

#### Summary

Searches and reports are built (2026-12-07; "Logs as reports"). Two more places to use them, one task each.

#### Tasks

- **Show the reports on the admin's server** (Cancelled): The team's admin reading the same `formats.json` and `reports.json` to show the reports on the server.
- **Performance Monitoring Toolset beside the reports** (Cancelled): A plugin showing its data next to the reports, with its sign-in kept as a secret per project, if its data store can be queried.
