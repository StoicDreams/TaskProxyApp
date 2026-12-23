---
id: "h3ldm3m0ryp"
type: "problem"
name: "Task Proxy holds memory it no longer uses"
tags: []
order: "rX0WS"
created: "2026-12-22T20:00:00Z"
updated: "2026-12-22T20:00:00Z"
---

## Summary

After days open, the app held 1.2 GB, about 0.8 GB of it in memory kept by the system's C library for its threads.

## Who

Anyone leaving Task Proxy open on Linux for days.

## How

1. Leave Task Proxy open for a few days while searching, building and using AI.
2. Look at its memory in the Task Manager.
