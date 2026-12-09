---
id: "ykn8gmn9j7"
type: "solution"
name: "Import OneNote sections as pages, kept in sync"
tags:
  - "status:concept"
  - "problem:system-docs-drift-from-the-code"
order: "ys0V"
created: "2026-12-09T03:56:21Z"
updated: "2026-12-09T03:56:21Z"
---

## Summary

Bring a notebook section in as pages through Microsoft Graph, keeping headings, lists, tables and images, the way markdown files are imported now.

**Waiting (2026-12-08):** both need a Microsoft Entra app registration for the Graph sign-in, which Erik is registering. Back to Planned once its client id is in.

## Investigation

**Question:** would it be possible to have a syncing feature, where a user could import a OneNote notebook section is as pages, and as those pages are updated in Task Proxy resync those changes back to OneNote, as well as keep any changes in OneNote syncing back to Task Proxy pages?

**Answer (Claude):** yes, with limits. Microsoft Graph's OneNote API can read a page as HTML, create pages, and change parts of a page by the ids it gives each element. Pages carry a last-modified time.

- **Finding changes:** OneNote has no change notifications in Graph, so Task Proxy would check each linked section for pages modified since the last sync, every few minutes or on demand.
- **Writing back:** each Task Proxy segment would be linked to the OneNote elements it came from. Only the elements that changed get replaced, so OneNote's own layout and anything Task Proxy can't show is kept. A whole page is never rewritten.
- **Both sides changed:** an edit on one side since the last sync is copied to the other. When both sides changed the same part, nothing is overwritten. The page shows both versions and asks which to keep, as the Git Controller does with conflicts.
- **What doesn't round-trip:** ink, drawings, freely placed text boxes, embedded files and some table layouts. These would show as read-only parts, with a link to them in OneNote.
- **Sign-in:** each user signs in with their Microsoft account (a delegated sign-in), since Graph no longer lets apps read OneNote by themselves.
- **Where it lives:** a OneNote plugin, so it ships and updates apart from the app. The plugin spec would need a way for a plugin to read and write a project's pages.

## Notes

Already built for this problem: runnable docs (page scripts with Run, filled from the project's variables), pages that say when they're stale (with Suggest an Edit and It's Still Right), and pages kept with the code in `.taskproxy/pages/`.

**Builds on:** page import, page scripts, and AI drafts. Pages stay readable outside Task Proxy, as the Native UI Plan decides, so the team doesn't have to rely on Task Proxy to read them.
