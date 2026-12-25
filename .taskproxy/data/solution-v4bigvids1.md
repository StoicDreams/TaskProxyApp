---
id: "v4bigvids1"
type: "solution"
name: "Read a project's video from its file as it plays"
tags:
  - "status:in-review"
  - "problem:a-large-video-can-t-be-played-in-a-page"
order: "zzX5"
created: "2026-12-25T21:30:00Z"
updated: "2026-12-25T21:30:00Z"
---

## Summary

A project's video of any size plays in pages, Files and the Git Controller. Only its index and its sound (up to 4 hours) are read first, and each frame is read from the file when it's needed. Frames only passed over on the way to another are no longer made ready to show, so large videos play and seek faster.

## Testing

1. Publish Fabric Media, then update the app.
2. Open the page with the Goo Realms video, and press Play: it plays with its sound.
3. Drag the position to the middle, then back: the picture follows after a moment.
4. Play a small video: it plays as before.
