---
id: "yq9y22tz8q"
type: "solution"
name: "A guided bisect in the Git Controller"
tags:
  - "status:concept"
  - "problem:finding-the-commit-that-broke-it-means-reading-commits-one-by-one"
order: "vU0V"
created: "2026-12-09T03:56:09Z"
updated: "2026-12-09T03:56:09Z"
---

## Summary

A guided bisect in the Git Controller.

- **Starting:** choose a commit that worked (a tag, a release, or one from the history) and the one that doesn't.
- **Checking each commit:**
  - by hand, with Works and Broken buttons and the commit's message and changes shown;
  - or with a script or test from the project, run for each commit on its own, with its exit code deciding.
- **The answer:** the first broken commit, its diff, its author and the tickets it names, with a button to start a fix branch from it.
- **Safety:** done in a worktree of its own, so the project's own changes and branch are never touched.

**Steps saved:** reading commits one by one becomes a few clicks, or none when a test can decide.

## Notes

**Builds on:** the Git Controller's history and diffs, Tests in one list, Worktrees, and runs.
