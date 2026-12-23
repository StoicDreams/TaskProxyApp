---
id: "cl0secrshs"
type: "solution"
name: "Task Proxy ends without unloading libraries"
tags:
  - "status:in-review"
  - "problem:task-proxy-can-crash-as-it-closes"
order: "rX0WS"
created: "2026-12-22T23:30:00Z"
updated: "2026-12-22T23:30:00Z"
---

## Summary

Once everything is saved, the app ends at once and the system lets go of what it held.

## Testing

1. Change something, then close Task Proxy: it closes, and the change is there when it opens again.
2. Use it for some days: the system reports no crash as it closes.
