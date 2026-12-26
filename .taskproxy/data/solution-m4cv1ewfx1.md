---
id: "m4cv1ewfx1"
type: "solution"
name: "Lay out, draw and press every frame at the size of the Mac's view"
tags:
  - "status:in-review"
  - "problem:on-a-mac-the-page-leaves-room-at-the-bottom-and-clicks-land-beside-what-s-shown"
order: "zzX6"
created: "2026-12-25T23:00:00Z"
updated: "2026-12-25T23:00:00Z"
---

## Summary

Each frame reads the size of the view it's shown in, and its scale, and uses them for the layout, the drawing and the pointer. A frame that couldn't be shown is drawn again, and the window is drawn as soon as it can be seen again. The Help window and the screen saver do the same.

## Testing

On a Mac:

1. Go in and out of full screen with the green button: the page fills the window, and buttons press where they're seen.
2. Resize the window, and zoom it by double clicking its title bar.
3. With a second monitor of another scale, drag the window to it and back.
4. Cover or minimize the window, or change to another space, then come back to it.
