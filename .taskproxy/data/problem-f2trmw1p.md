---
id: "f2trmw1p"
type: "problem"
name: "A terminal hides its first lines when it gets narrower"
tags:
  - "bug"
order: "zzXzZX"
created: "2027-01-02T06:00:00Z"
updated: "2027-01-02T06:00:00Z"
---

## Summary

In Terminals, a line wrapped by a narrower pane went up out of sight, though the rest of the terminal was empty. A run's first line showed only its end.

## Who

Anyone running scripts in a narrow Tools drawer.

## How

1. Run a script whose first line is longer than the terminal is wide.
2. Look at the top of its output.
