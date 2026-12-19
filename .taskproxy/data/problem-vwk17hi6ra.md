---
id: "vwk17hi6ra"
type: "problem"
name: "Task Proxy freezes when I close it"
tags: []
order: "rX0W"
created: "2026-12-19T00:10:00Z"
updated: "2026-12-19T00:10:00Z"
---

## Summary

After Task Proxy has been open a while, clicking the window's close button freezes it: the window stays on screen, doesn't respond, and never closes. It has to be killed before Task Proxy can be started again.

## Who

Anyone with projects whose git repos are fetched in the background, when a connection to their git server stalls.

## How

1. Keep Task Proxy open with a project whose repo has a remote on GitHub, long enough for its quiet fetches to run.
2. Click the window's close button: it freezes instead of closing.
