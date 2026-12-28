---
id: "t3xtb0x1s"
type: "solution"
name: "Text boxes scroll, resize, and fit their text"
tags:
  - "status:in-review"
  - "problem:long-text-in-a-text-box-is-cut-off"
order: "zzXC"
created: "2026-12-28T18:00:00Z"
updated: "2026-12-28T18:00:00Z"
---

## Summary

Every text box with more than one line has a working scrollbar when its text is taller, a bottom edge to drag, and a button in its top right corner that makes it as tall as its text. Text that's only read, such as a Jira field's raw markdown or a script waiting for trust, is in the same box. The Text Boxes card in Tools' Settings chooses how every box starts: Fixed Height or Fit the Text.

## Testing

1. Edit a Jira issue with a long Description: a scrollbar shows, and dragging it, or turning the wheel, scrolls the text.
2. Drag the box's bottom edge to make it taller, then double-click the edge to put it back.
3. Press the button in the box's top right corner: the box is as tall as its text and grows as you type. Press it again for the fixed height.
4. Choose Show raw above a Description: the same scrollbar, edge and button, and Ctrl+A then Ctrl+C copies it all.
5. In Tools, Settings, choose Fit the Text on the Text Boxes card: boxes everywhere now start as tall as their text.
6. Write a long message in an AI chat with Fit the Text on: the box stops at half the chat, and Send stays in view.
