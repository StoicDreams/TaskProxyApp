---
id: "zfca6b2np7"
type: "solution"
name: "Draw the file in the same place whether the Problems panel shows or not"
tags:
  - "status:in-review"
  - "problem:the-files-editor-loses-focus-while-typing-when-problems-come-or-go"
order: "rX0W9"
created: "2026-12-19T19:00:00Z"
updated: "2026-12-19T19:00:00Z"
---

## Summary

The Problems panel shows under the file only while there are problems, and the file used to be drawn in a different place depending on whether it showed, which gave the editor a new identity, and with it lost focus. An unclosed `<#` is a problem, so typing it showed the panel, and `#>` hid it. The file is now drawn in its own part either way, and the editor keeps an identity of its own too, so a warning appearing above it doesn't take focus either.

## Testing

1. Open a `.ps1` file in Files with its language server running and no problems.
2. Type `<#` on a line: the Problems panel shows, and the cursor stays where you typed.
3. Type `#>` lines later: the panel hides, and you can keep typing without clicking.
