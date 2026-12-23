---
id: "cl0secrshp"
type: "problem"
name: "Task Proxy can crash as it closes"
tags: []
order: "rX0WS"
created: "2026-12-22T23:30:00Z"
updated: "2026-12-22T23:30:00Z"
---

## Summary

As the app ended, the graphics libraries were unloaded while its other threads still ran, which could corrupt memory and end it as a crash. Everything was saved by then.

## Who

Anyone on Linux or macOS, now and then.

## How

1. Show another computer's screen, then close Task Proxy.
2. Now and then the system reports that it crashed.
