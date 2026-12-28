---
id: "g1thead1p"
type: "problem"
name: "Git Controller goes on showing the old branch"
tags:
  - "bug"
order: "zzXA"
created: "2026-12-28T15:30:00Z"
updated: "2026-12-28T15:30:00Z"
---

## Summary

When a branch is made or switched outside the Git Controller, it keeps showing the branch before until Refresh. It also shows only the tracking branch, so a new branch's name never shows.

## Who

Anyone using the Jira plugin's Create branch, a terminal or another git app beside the Git Controller.

## How

With the Git Controller open, create a branch from a Jira issue: the Git Controller still shows the branch before.
