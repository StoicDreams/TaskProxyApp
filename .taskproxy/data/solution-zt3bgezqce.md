---
id: "zt3bgezqce"
type: "solution"
name: "Put the caret where a text field is clicked"
tags:
  - "status:in-review"
  - "problem:clicking-into-a-message-selects-all-of-it"
order: "rX0Vh"
created: "2026-12-15T11:53:20Z"
updated: "2026-12-15T11:53:20Z"
---

## Summary

In Fabric UI's text fields, the click that gives the field focus places the caret where it's clicked, as every later click does. Moving to a field with Tab still selects everything in it.

## Testing

1. In the Git Controller, click in the middle of a commit message: the caret is there, with nothing selected.
2. Click elsewhere, then double-click a word of the message: only that word is selected.
3. Do both in a one-line field with text in it, such as **Filter files**: the same happens.
