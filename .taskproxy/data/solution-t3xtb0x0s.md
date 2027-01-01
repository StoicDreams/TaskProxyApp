---
id: "t3xtb0x0s"
type: "solution"
name: "Fit a text box to its text however short"
tags:
  - "status:in-review"
  - "problem:the-button-that-fits-a-text-box-to-its-text-does-nothing"
order: "zzXo"
created: "2027-01-01T18:00:00Z"
updated: "2027-01-01T18:00:00Z"
---

## Summary

A fitted box is as tall as its text, down to one line. Its tooltip says what a click does, in text that reads on its background. The script's box in Terminals fills the pane.

## Testing

1. Open **Terminals** on the **Live Command** in a tall window: the script's box reaches the bottom of the pane.
2. Type one line and point at the arrows button in its corner: the tooltip can be read.
3. Click it: the box is one line tall. Add lines: it grows with them.
4. Click it again: the box fills the pane.
