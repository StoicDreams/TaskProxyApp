---
id: "tz00318h9u"
type: "solution"
name: "Draw the page area while a page is dragged from the start menu"
tags:
  - "status:in-review"
  - "problem:a-page-dragged-from-the-start-menu-shows-where-it-will-go-only-as-it-s-let-go"
order: "rX0WB"
created: "2026-12-20T12:00:00Z"
updated: "2026-12-20T12:00:00Z"
---

## Summary

The page area was drawn again during a drag only when the drag came from the docked navigation. The start menu belongs to the favorites bar, so dragging from it never redrew the page until the drag was let go. Drags from the start menu now redraw it too.

## Testing

1. Undock the navigation and open the start menu.
2. Drag a page over the page area: the highlight follows the pointer over each pane's edges and middle.
3. Let go: the page opens where the highlight was.
