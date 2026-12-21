---
id: "t23h220ct7"
type: "solution"
name: "Keep the Variables list within the room left in the panel"
tags:
  - "status:in-review"
  - "problem:the-tools-panel-s-variables-list-runs-past-the-bottom-of-a-short-window"
order: "rX0WD"
created: "2026-12-20T17:00:00Z"
updated: "2026-12-20T17:00:00Z"
---

## Summary

The list was kept at least three rows tall even when there wasn't room for that, so it ran under the panel's controls. It now takes no more than the room that's left, and scrolls inside it. A test checks that every Tools tab fits a short panel.

## Testing

1. Make the window short, and open Tools, then Variables, on a project with many variables.
2. The list ends above the panel's controls, and scrolling it reaches the last variable.
