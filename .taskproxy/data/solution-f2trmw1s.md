---
id: "f2trmw1s"
type: "solution"
name: "Keep wrapped lines in sight while the terminal has room"
tags:
  - "status:in-review"
  - "problem:a-terminal-hides-its-first-lines-when-it-gets-narrower"
order: "zzXzZY"
created: "2027-01-02T06:00:00Z"
updated: "2027-01-02T06:00:00Z"
---

## Summary

Lines wrapped by a narrower terminal stay in sight while there are empty rows under them. Lines that had already scrolled away stay away.

## Testing

1. Run a script that prints a few long lines.
2. Make Tools narrower, then wider: the first line stays at the top.
