---
id: "t3rmm4p0s"
type: "solution"
name: "Give terminals the editor's minimap scrollbar"
tags:
  - "status:in-review"
  - "problem:long-terminal-output-is-slow-to-scroll-through"
order: "zzXk"
created: "2026-12-31T21:30:00Z"
updated: "2026-12-31T21:30:00Z"
---

## Summary

A minimap at the right of a terminal's output draws every line it holds small, in its colors, with the lines in view marked. Clicking or dragging it scrolls. A terminal too narrow for a minimap has a scrollbar.

## Testing

1. In **Terminals**, run a script that prints several hundred lines, some in red.
2. Drag the marked part of the minimap up and down: the output scrolls with it.
3. Click a red line in the minimap: the output around it shows.
4. Narrow the **Tools** panel: a plain scrollbar takes the minimap's place.
