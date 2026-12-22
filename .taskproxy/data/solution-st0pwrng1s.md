---
id: "st0pwrng1s"
type: "solution"
name: "Stop ends only the run it was meant for"
tags:
  - "status:in-review"
  - "problem:stopping-or-cancelling-can-end-another-script-in-the-same-terminal"
order: "rX0WO"
created: "2026-12-22T01:00:00Z"
updated: "2026-12-22T01:00:00Z"
---

## Summary

Cancelling a commit, a script across repos, a test run, an agent's job or a chat's command stops only the run it started, never a later one in the same terminal.

## Testing

1. Commit in two of a project's repos at once, with a Run Before Commit script that takes a while. Cancel the second commit: the first one's script carries on, and it's committed.
2. Run a script across repos and cancel it while it runs: it ends in each project's Terminals.
3. Run the project's tests and choose **Stop**: every part ends.
