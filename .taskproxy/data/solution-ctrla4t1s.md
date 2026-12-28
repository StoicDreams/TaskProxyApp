---
id: "ctrla4t1s"
type: "solution"
name: "Ctrl+A selects the text clicked"
tags:
  - "status:in-review"
  - "problem:ctrl-a-does-nothing-in-text-that-isn-t-a-field"
order: "zzXB"
created: "2026-12-28T16:00:00Z"
updated: "2026-12-28T16:00:00Z"
---

## Summary

Once text is clicked, Ctrl+A selects all of the text it belongs to, and Ctrl+C copies it. A Jira field's markdown, raw or rendered, is selected on its own, without the text around it.

## Testing

1. Open a Jira issue, click in its Description and press Ctrl+A, then Ctrl+C: only the description is selected and copied. Do it again with Show raw.
2. Click in a text field and press Ctrl+A: the field's own text is selected, as before.
