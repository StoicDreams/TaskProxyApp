---
id: "7vsvvwmrmy"
type: "solution"
name: "Help: drag it out of the window to detach it"
tags:
  - "problem:failed-review"
  - "status:planned"
order: "rX"
created: "2026-12-08T18:00:00Z"
updated: "2026-12-12T01:34:13Z"
---

## Summary

(2026-12-08.) Dragging the Help bubble or the panel's header past Task Proxy's window opens help in a window of its own under the pointer, and the system carries the drag on. Dropping that window back over Task Proxy puts help back in the page where it was dropped.
- On X11, Windows and macOS. On Wayland an app can't place a window or hand a drag on, so the panel stays in the window there and **Detach** is the way.
- GTK (Linux) attaches when the button is let go with the window's middle over Task Proxy. On X11 Task Proxy carries the window dragged out itself, since the window manager drops an ask to carry a window it hasn't mapped yet (2026-12-10). The winit window (Windows, macOS) can't see the button once the system moves the window, so it attaches when the window rests over Task Proxy for 0.4 s after moving.

## Testing

**Check by hand** (X11, Windows or macOS):
1. Drag the panel's header out past the window's edge: the help window follows the pointer.
2. Drag the bubble out the same way.
3. Drop the help window over Task Proxy: it's back in the page there.

### To check

Every task of this solution is done or in review: check those tasks (dragging Help out on X11).

## Notes

This failed. Testing on Linux the Help bubble was not able to be dragged out of the main window.
