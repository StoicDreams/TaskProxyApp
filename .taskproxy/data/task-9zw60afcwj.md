---
id: "9zw60afcwj"
type: "task"
name: "Open a clicked diff line in Files, centered"
tags:
  - "status:in-review"
  - "solution:click-a-line-of-the-diff-to-open-it-in-files"
order: "rX0Vg"
created: "2026-12-15T11:48:35Z"
updated: "2026-12-15T11:48:35Z"
---

## Summary

Make the diff's lines clickable, and let Fabric UI's code editor put a line in the middle of its view.

## Notes

### Done

Either side of a line can be clicked. A removed line opens at the line now in its place, and a deleted file's lines open nothing. A click that takes a text selection away opens nothing either. A place opened in a file shown in Preview, from here or from Search, now switches it to Raw; before, nothing happened until Raw was chosen.

Fabric UI has to be published before Task Proxy, which uses its new `reveal_centered`.

### To check

1. In the Git Controller, click a changed line far down a long file: Files opens with the line in the middle, marked.
2. Click a removed line: Files opens where it was.
3. Drag over some lines: their text is selected, and Files doesn't open.
4. Show a markdown file in Preview in Files, then click a line of its diff: its text shows, at the line.
