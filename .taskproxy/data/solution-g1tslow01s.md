---
id: "g1tslow01s"
type: "solution"
name: "Watch every project's repo and update the picker as it changes"
tags:
  - "status:in-review"
  - "problem:the-project-picker-shows-old-git-changes-long-after-a-commit"
order: "zzXK"
created: "2026-12-28T22:00:00Z"
updated: "2026-12-28T22:00:00Z"
---

## Summary

Every project's repo is looked at once a second, so a commit, push, pull or fetch by anything shows in the project picker and on Home within about a second. Files edited show within a few seconds.

## Testing

1. Commit and sync a project with changes, then open the project picker: its count is gone.
2. Commit in another project from a terminal: its count goes within about a second.
3. Edit a file in a project that isn't open: its count goes up within several seconds.
