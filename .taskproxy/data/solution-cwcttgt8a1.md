---
id: "cwcttgt8a1"
type: "solution"
name: "Worktrees managed by the Git Controller"
tags:
  - "status:concept"
  - "problem:an-urgent-fix-means-stashing-and-switching-branches"
order: "uM0V"
created: "2026-12-09T03:56:09Z"
updated: "2026-12-09T03:56:09Z"
---

## Summary

Git worktrees managed by the Git Controller, so each task gets a folder of its own and switching is instant.

- **Making one:** from a branch, a new branch, a pull request or a ticket, placed beside the project with a name from the branch.
- **Using one:**
  - each worktree is a tab in the Git Controller and the project picker, with its branch, its changes and its CI state;
  - Files, Terminals and scripts run in the worktree chosen;
  - the project's setup steps (installing packages, copying an untracked `.env`) run in a new worktree, if asked.
- **Cleaning up:** a worktree whose branch was merged is offered for removal, kept if it has changes.

**Steps saved:** stashing, switching, rebuilding and switching back become choosing the other worktree. Coding agents in the Agent manager task can use the same worktrees.

## Notes

**Builds on:** the Git Controller (libgit2 supports worktrees), Git Across Repos' project list, and Setup checks.
