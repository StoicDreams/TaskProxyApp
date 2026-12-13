---
id: "m1n1mapf1s"
type: "task"
name: "Show a minimap in Files in place of the scrollbar"
tags:
  - "status:in-review"
order: "rX0VX"
created: "2026-12-12T13:42:35Z"
updated: "2026-12-12T13:42:35Z"
---

## Summary

In Files, an option (on by default) to show a minimap instead of a scrollbar.

## Done

FabricUI's code editor has a `minimap` switch: each row's code is drawn small in its highlighting colours, with a thumb over the rows in view. Clicking it goes there, dragging the thumb scrolls, and the wheel over it scrolls. When the text is taller than the map, the map scrolls with the text. An editor narrower than 360 points shows the scrollbar instead, and errors and warnings are marked at the minimap's right edge. Files has a **Minimap** switch beside **Word Wrap**, kept in the app's data as `app-editor-minimap`, on unless switched off.

## To check

1. Open a long file in Files: a minimap shows at the right, with the part in view marked.
2. Click low on the minimap: the file scrolls there. Drag the marked part: the file scrolls with it.
3. Untick **Minimap** beside the file's path: the scrollbar is back, for every open file, and stays so after a restart.
