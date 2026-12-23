---
id: "h3ldm3m0rys"
type: "solution"
name: "Unused memory is given back"
tags:
  - "status:in-review"
  - "problem:task-proxy-holds-memory-it-no-longer-uses"
order: "rX0WS"
created: "2026-12-22T20:00:00Z"
updated: "2026-12-22T20:00:00Z"
---

## Summary

Once a minute, if the app holds 64 MB more than before, it gives what it isn't using back to the system. Claude Code processes kept between a chat's messages end after 10 minutes, and at most 3 are kept.

## Testing

1. Use the app for a day or more, then look at its memory in the Task Manager: it goes back down after heavy work.
2. Send a message in a chat left for over 10 minutes: it carries on where it was.
