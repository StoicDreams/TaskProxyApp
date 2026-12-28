---
id: "c0nf1rmn1p"
type: "problem"
name: "Confirm messages don't name what they act on"
tags:
  - "bug"
order: "zzXF"
created: "2026-12-28T20:00:00Z"
updated: "2026-12-28T20:00:00Z"
---

## Summary

Creating a branch from a Jira ticket asks "Create this branch from the current branch and switch to it?", naming neither branch. Other questions say "this repository", "this page", "this project" or "all local changes" the same way.

## Who

Anyone checking what they're about to do before they confirm it.

## How

Press Create branch on a Jira ticket. Press Revert All or Force Pull in the Git Controller.
