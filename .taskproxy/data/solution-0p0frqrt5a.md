---
id: "0p0frqrt5a"
type: "solution"
name: "Tasks: the built-in task system"
tags:
  - "status:in-progress"
  - "problem:misc-features-1"
order: "17"
created: "2026-12-08T18:00:00Z"
updated: "2026-12-09T03:56:46Z"
---

## Summary

(2026-12-08, from the Tasks page's "Tasks: a built-in task system", as Erik decided it.) **Tasks** among the project's screens (`/tasks`, `NativePage::Tasks`, `native/src/tasks.rs` with `tasks_dialogs.rs`, help `native/d/help/tasks.md`) keeps a project's Features, Problems, Solutions, Tasks and Stories, one markdown file each in `.taskproxy/data/` (the `taskproxy-items` crate, `items/`; the format is the [Task Items Format](/8ad0f631-2c80-41ee-9b2a-37ce90c1e028) page). The services are `services/src/services/tasks.rs` (`tasks_*` commands: View reads, Work changes; a browser or remote screen can't set Done), with files changed on disk read again through the project watcher (`tasks-changed`). This computer's own items are kept encrypted in `computer-items.enc` and sync between your computers as synced variables do (the `tasks` scope in `remote/variable_sync.rs`), switched on from the page's This Computer scope. Import Pages turns this project's Feature Ideas, Tasks and Review pages into items, with AI (the new **Tasks** integration in Settings, AI, Use AI For) suggesting each solution's problem; the pages are kept. This project's pages were imported into `.taskproxy/data/` for you to look at; the Review and Tasks pages stay as they are until you say the Tasks page replaces them, and Claude's notes change then. Website: the `tasks` and `tasks-story` loops and the Tasks tutorial.

## Testing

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
