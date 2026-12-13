---
id: "h1l1teahd1"
type: "task"
name: "Highlight whole files in the background"
tags:
  - "status:in-review"
order: "rX0Vb"
created: "2026-12-13T19:00:00Z"
updated: "2026-12-13T19:00:00Z"
---

## Summary

Only the lines in view, and a little past them, were highlighted. The rest of the minimap was plain, and so was a file just switched to.

## Done

Files highlights the rest of each open file in the background, the file shown first, then the others. After an edit, the lines after it are highlighted again to the end. It covers a file's first 50,000 lines; lines past that are highlighted as they come into view.

## To check

1. Open a long file in Files: its minimap fills with color to the end within moments, without scrolling.
2. Switch to another open file: it's colored at once.
3. Type `<#` at the top of a PowerShell file, then undo: the minimap turns to the comment color and back.
