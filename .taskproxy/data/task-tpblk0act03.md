---
id: "tpblk0act03"
type: "task"
name: "Favorite and Trigger buttons on page script blocks"
tags:
  - "solution:favorite-and-trigger-buttons-beside-a-page-script-s-run"
  - "status:done"
order: "zzz3"
created: "2026-12-09T14:00:00Z"
updated: "2026-12-09T22:44:50Z"
---

## Summary

(2026-12-09, Claude.) The two buttons in pages' code block bar, the favorite dialog, the trigger dialog reused from the Triggers page, the trigger's `page` field in services, and the help.

## Notes

**Check by hand:** On a project page with a PowerShell block (also one inside page tabs and one in a layout pane), beside Run are a star and a bolt. Star: **Add to Favorites** dialog, name prefilled from the block's title or the line above; choose This project / Every project; it shows on the favorites bar and runs as Run does; the star is then filled, and its dialog renames it or **Remove Favorite** (asked first). Bolt: the Triggers screen's **Add Trigger** dialog opens with **A page's script** chosen and the block named; pick a moment (e.g. When the project opens), **Save Trigger**; the bolt fills, `.taskproxy/triggers.json` has a `page` entry, and the bolt now opens **Edit Trigger**. On the Triggers page, **Run Now** on it runs the block in "Trigger: name", filled with the page's front-matter values, the project's and global ones, saying "Started by Run Now"; in a protected environment it asks first. A block typed but not yet saved says to save the page first. Check the same buttons on a remote screen. Also: a `ps` block can now be a favorite, and a page's Run from a remote screen/browser is no longer refused for the missing last line end.
