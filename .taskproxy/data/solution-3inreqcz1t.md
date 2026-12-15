---
id: "3inreqcz1t"
type: "solution"
name: "Hide a website while something is open over it on Windows and macOS"
tags:
  - "status:in-review"
  - "problem:on-windows-and-macos-menus-and-dialogs-open-behind-a-website"
order: "rX0Vn"
created: "2026-12-15T18:40:00Z"
updated: "2026-12-15T18:40:00Z"
---

## Summary

On Windows and macOS a website is hidden while a menu, dialog or undocked drawer covers part of it, and shows again once that closes. It keeps its page and what's typed in it.

## Testing

On Windows or macOS (this was found by reading the code, and hasn't been tried there):

1. Open a page with a website, and choose the key button beside its address: the whole menu shows.
2. Open a dialog, and Tools while it isn't docked: each shows whole, and the website comes back when it closes.
