---
id: "b6t0jy3p8f"
type: "task"
name: "Place websites in a layer that takes the mouse only where they show"
tags:
  - "status:in-review"
  - "solution:give-a-website-s-dev-tools-the-mouse-where-they-show"
order: "rX0Vj"
created: "2026-12-15T17:50:17Z"
updated: "2026-12-15T17:50:17Z"
---

## Summary

Replace the pass-through layer websites are placed in, inside which GTK looks for a website's dev tools at the wrong place.

## Notes

### Done

Fabric UI has a new `layer_over`, with a check that moves a real pointer over a window inside a layer's widget, and fails with the pass-through layer. Task Proxy places its websites in one.

Fabric UI has to be published before Task Proxy, which uses it.

### To check

The check needs KWin, whose own pointer it moves on a display nothing else uses.
