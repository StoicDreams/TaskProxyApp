---
id: "ag3ntemp1s"
type: "solution"
name: "An agent's step without everything it needs does nothing"
tags:
  - "status:in-review"
  - "problem:an-agent-can-empty-a-file-by-leaving-out-its-text"
order: "rX0WP"
created: "2026-12-22T01:00:00Z"
updated: "2026-12-22T01:00:00Z"
---

## Summary

A step that leaves out something it needs isn't run or asked about. The model is told what's missing, so it can try again. An empty text given on purpose still empties the file.

## Testing

1. Run an agent that writes a file: it's asked about and written as before.
