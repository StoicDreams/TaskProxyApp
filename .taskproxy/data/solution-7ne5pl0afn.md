---
id: "7ne5pl0afn"
type: "solution"
name: "Draw screenshots in lists without leftover list numbers"
tags:
  - "status:in-review"
  - "problem:jira-descriptions-show-empty-code-blocks-under-screenshots"
order: "rX0Vx"
created: "2026-12-18T22:00:00Z"
updated: "2026-12-18T22:00:00Z"
---

## Summary

When a picture is drawn in its line's place, a list number or bullet left alone on that line is dropped, and the text after the picture loses its indent, so nothing reads as code.

## Testing

1. Open the Jira issue IR-10562's parent story, or any issue with screenshots in a nested list.
2. Check each screenshot shows with no code block under it, and the list items after it still read as a list.
