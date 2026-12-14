---
id: "r9057ag1gz"
type: "story"
name: "Ctrl+Shift+F doesn't open Search"
tags:
  - "problem:ctrl-shift-f-doesn-t-open-search"
order: "rX0Ve"
created: "2026-12-14T21:35:57Z"
updated: "2026-12-14T21:35:57Z"
problem: "4yj5qbb35n"
solutions: ["j7vqxhr1r9"]
tasks: ["keysev3ry0"]
---

## Problem

### Summary

On Linux, Ctrl+Shift+F does nothing unless the title bar was clicked last. The keys for the AI Guide, Open Terminals and Open or Close Tools do the same.

### Who

Anyone on Linux using the keyboard shortcuts.

### How

1. Open a project and click in a page.
2. Press Ctrl+Shift+F.

## Implemented

### Listen for shortcuts in every area of the window

#### Summary

Only the title bar listened for these keys, and each area of the window hears only the keys pressed while it has focus. Have every area listen for them.

#### Testing

Its task is in review and says what to check.

#### Tasks

- **Shortcuts for everywhere work wherever focus is on Linux** (Done): Handle the shortcuts for everywhere in the page, the navigation and Tools as well as the title bar.
