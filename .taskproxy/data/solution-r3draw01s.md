---
id: "r3draw01s"
type: "solution"
name: "Draw a frame after each one that took input"
tags:
  - "status:in-review"
  - "problem:a-click-in-a-remote-browser-doesn-t-always-show-what-it-changed"
order: "zzXO"
created: "2026-12-29T20:00:00Z"
updated: "2026-12-29T20:00:00Z"
---

## Summary

What a click changes shows at once, in a browser and in the app's own window. Clicks sent together no longer wait on each other, a remote screen no longer draws without pause while something waits to be drawn, and a link opened or text copied there is never lost.

## Testing

1. Connect from a browser and choose from selects, tabs and checkboxes, keeping the pointer still after each click: each choice shows without another click.
2. Do the same on a phone.
3. Open a link and copy some text there: the link opens once, and the text is on the browser's clipboard.
