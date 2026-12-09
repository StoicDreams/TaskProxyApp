---
id: "tpfav0r1te6"
type: "task"
name: "Run a favorite script from a trigger"
tags:
  - "solution:a-favorite-script-as-what-a-trigger-runs"
  - "status:done"
order: "zzy"
created: "2026-12-09T12:00:00Z"
updated: "2026-12-09T22:44:46Z"
---

## Summary

(2026-12-09, Claude.) The trigger's favorite field, running it as run_favorite does, the dialog's picker and the help.

## Notes

**Check by hand:** Add Trigger, **What it runs: A favorite script**, pick one from the list (another project's shows its folder's name; it names the trigger), save, then **Run Now**: Terminals opens on the favorite's own terminal and its parameters are passed. A favorite of a project in a protected environment asks first on Run Now and never runs on its own; deleting the favorite makes Run Now say it isn't one of this computer's favorites. A favorite that fails (exit code not 0) when a trigger started it raises the same "… failed (exit code N). Its output is in Terminals." alert as a trigger's own run.
