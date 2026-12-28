---
id: "g1tslow01p"
type: "problem"
name: "The project picker shows old Git changes long after a commit"
tags:
  - "bug"
order: "zzXJ"
created: "2026-12-28T22:00:00Z"
updated: "2026-12-28T22:00:00Z"
---

## Summary

After a commit and sync, the project picker keeps showing the files changed before it, for 30 seconds or up to five minutes, while the Git Controller beside it says there are none.

## Who

Anyone using the project picker to see which projects have work to commit, push or pull.

## How

Commit a project's changes in the Git Controller, then open the project picker: the project still has its count of changed files.
