---
id: "auxvrvblal"
type: "solution"
name: "Give up on git servers that stop answering, and never let stuck work hold the close"
tags:
  - "status:in-review"
  - "problem:task-proxy-freezes-when-i-close-it"
order: "rX0W"
created: "2026-12-19T00:10:00Z"
updated: "2026-12-19T00:10:00Z"
---

## Summary

Git's fetches, pulls and pushes give up when a server takes more than 20 seconds to connect or stops answering for 60 seconds, with an error as any failed fetch has. Before, they waited for ever, so a stalled connection to GitHub held the quiet fetch each minute for good. Closing then waited for that stuck work: once everything is saved, Task Proxy now waits at most 3 seconds for work still running, and ends.

## Testing

1. Open Task Proxy with a project whose repo has a GitHub remote and leave it open a while.
2. Close it with the window's close button: it closes within a few seconds.
3. Start it again and check what you'd changed was kept.
