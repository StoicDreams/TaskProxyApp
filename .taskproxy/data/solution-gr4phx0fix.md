---
id: "gr4phx0fix"
type: "solution"
name: "Show what draws the window and time its frames in a Graphics quick setting"
tags:
  - "status:in-review"
  - "problem:nothing-says-why-task-proxy-s-window-is-slow-on-a-computer"
order: "rX0WE"
created: "2026-12-20T18:00:00Z"
updated: "2026-12-20T18:00:00Z"
---

## Summary

A **Graphics** card in Tools' **Settings** tool names the graphics adapter, its kind and API, and warns when the processor draws every frame.

- **Measure frames** (off until turned on) shows frames a second and each frame's average and slowest time. On Windows and macOS it splits them into laying out, waiting for the screen, drawing and showing, plus how long input waited for its frame. On Linux it times each part of the window.
- **Graphics API** (Windows: DirectX 12, Vulkan, OpenGL) is used from the next start. When the chosen one can't be used, Automatic is used and the card says so.
- **Wait for the screen to refresh** can be turned off, at once, which may help over Remote Desktop.

## Testing

1. On the server, open Tools, **Settings**, and find the **Graphics** card: it names the adapter and says whether the processor draws the frames.
2. Turn on **Measure frames**, make the window full screen, and move the pointer and type: the card shows which stage takes the time.
3. Turn off **Wait for the screen to refresh** and see whether the figures improve.
4. Choose another **Graphics API**, restart Task Proxy, and compare. Choose Automatic again if it's slower.
5. Turn off **Measure frames**: the figures go.
