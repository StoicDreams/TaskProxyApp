---
id: "rj95b6ctf3"
type: "solution"
name: "Put GLib's TLS module in the AppImage"
tags:
  - "status:in-review"
  - "problem:https-websites-don-t-load-in-the-linux-appimage"
order: "rX0Vf"
created: "2026-12-15T10:32:45Z"
updated: "2026-12-15T10:32:45Z"
---

## Summary

GLib, which the AppImage carries a copy of, does TLS in a separate module that it looks for in Ubuntu's folders. The AppImage didn't hold it. Copy the module and its libraries into the AppImage, and have the app point GLib at it.

## Testing

Its task is in review and says what to check.
