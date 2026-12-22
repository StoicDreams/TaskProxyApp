---
id: "sh0tsw0ngs"
type: "solution"
name: "Recordings follow the app, and fail when a click would miss"
tags:
  - "status:in-review"
  - "problem:some-website-recordings-fail-or-show-the-wrong-thing"
order: "rX0WT"
created: "2026-12-22T06:00:00Z"
updated: "2026-12-22T06:00:00Z"
---

## Summary

The loops use the controls where they are now. A recording scrolls to what it clicks, and checks that the pointer is on it with nothing over it. It fails with the reason otherwise, so a wrong one isn't saved.

## Testing

1. Run the website's screenshots script: every loop and video is recorded.
2. Look at the loops for stopping a process, connecting to a computer, the screen saver and script performance.
