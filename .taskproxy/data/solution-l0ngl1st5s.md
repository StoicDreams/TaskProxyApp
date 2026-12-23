---
id: "l0ngl1st5s"
type: "solution"
name: "Only what's near the view is drawn"
tags:
  - "status:in-review"
  - "problem:long-chats-lists-and-file-trees-slow-the-app"
order: "rX0WS"
created: "2026-12-22T20:00:00Z"
updated: "2026-12-22T20:00:00Z"
---

## Summary

Chats, Tasks, the file trees, Problems, References, Tests and Search draw only what's near the view. A long reply is read again ten times a second at most. Output in a terminal that isn't shown no longer redraws the window.

## Testing

1. Open a folder of several thousand files in Files: scrolling is smooth, and Home and End go to the first and last rows.
2. In a long chat, select text over several messages, scroll away and copy: all of it is copied.
3. Watch a long reply being written, and check it's whole when it ends.
