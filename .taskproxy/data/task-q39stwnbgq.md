---
id: "q39stwnbgq"
type: "task"
name: "Make dragging Help out of the window work on Linux"
tags:
  - "solution:help-drag-it-out-of-the-window-to-detach-it"
  - "status:planned"
order: "rX0VV"
created: "2026-12-09T03:56:46Z"
updated: "2026-12-12T01:40:54Z"
---

## Summary

This is not working on Linux. (X11; on Wayland Detach is the way.)

## Done

(2026-12-10.) Why it failed on X11: the GTK window opened help's window and at once asked the window manager to carry it (`begin_move_drag`), but the window manager takes a window on only after mapping it, which comes after that ask, so the ask was dropped and the window stayed where it opened. Now Task Proxy carries it itself (`gtk_window::follow_help`, the step logic in `shell::help_carry`): help's window follows the pointer, held where the panel was taken, until the button is let go, while the app's window keeps the pointer; let go over Task Proxy, help goes back into the page there. Also fixed: where it went back in was measured from the window's frame (title bar included) rather than its inside, so it landed a title bar's height off (`Shell::help_drop_place`). Moving the detached window by its own header still goes through the system, as before. Wayland is unchanged: Detach is the way there.

## To check

On an X11 session (or `GDK_BACKEND=x11` on a Wayland desktop):
1. Open Help, drag the panel by its header past the window's edge: a help window opens under the pointer and follows it until you let go.
2. Do the same with the Help bubble.
3. Drag the help window back over Task Proxy by its header and let go: it's in the page where you let go (not a title bar's height lower).
