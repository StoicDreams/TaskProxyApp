---
id: "g6mv43zzme"
type: "task"
name: "Paint an undocked drawer in the window, over websites"
tags:
  - "status:in-review"
  - "solution:show-the-tools-drawer-over-websites"
order: "rX0Vj"
created: "2026-12-15T15:45:22Z"
updated: "2026-12-15T17:50:17Z"
---

## Summary

Let a Fabric UI area paint in its window rather than on a surface under it, and have the drawers do so while they aren't docked.

## Notes

### Done

Fabric UI has a new `paint_in_window`, with a check in a real window that fails without it. Task Proxy uses it for drawers that aren't docked.

Fabric UI has to be published before Task Proxy, which uses it.

### To check

This covers Tools while it isn't docked. The freeze with Tools docked had another cause, with a problem and solution of its own: "A website and its dev tools stop taking the mouse once the dev tools open".
