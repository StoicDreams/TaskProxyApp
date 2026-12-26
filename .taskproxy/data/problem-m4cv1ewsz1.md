---
id: "m4cv1ewsz1"
type: "problem"
name: "On a Mac the page leaves room at the bottom and clicks land beside what's shown"
tags:
  - "bug"
order: "zzX6"
created: "2026-12-25T23:00:00Z"
updated: "2026-12-25T23:00:00Z"
---

## Summary

On macOS, Task Proxy's window gets into states where there's extra room under the page, and clicks don't line up with what's visible. The page was laid out to one size, drawn at another, and shown in a view of a third, which only agreed most of the time. A frame that couldn't be shown was also dropped, leaving the previous one on the screen.

## Who

Anyone using Task Proxy on a Mac.

## How

Likely after going in or out of full screen, showing a tab bar, moving the window to another monitor, or coming back to a window that was hidden.
