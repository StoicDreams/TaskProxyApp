---
id: "l0ngl1st5p"
type: "problem"
name: "Long chats, lists and file trees slow the app"
tags: []
order: "rX0WS"
created: "2026-12-22T20:00:00Z"
updated: "2026-12-22T20:00:00Z"
---

## Summary

Every message, item, file and test was drawn each frame, in view or not, and a chat's whole reply was read again for each piece that came.

## Who

Anyone with a long chat, a large folder open, or many items, tests, problems or search results.

## How

1. Open a folder of several thousand files in Files, or a long chat.
2. Scroll, or watch a long reply being written: the app uses much of the processor.
