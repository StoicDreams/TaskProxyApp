---
id: "sf8yhpv510"
type: "solution"
name: "Draft a release's notes from its commits"
tags:
  - "status:planned"
  - "problem:release-notes-are-written-by-hand-or-skipped"
order: "w30V"
created: "2026-12-09T03:56:09Z"
updated: "2026-12-09T03:56:09Z"
---

## Summary

A draft of a release's notes from what changed since the last release.

- **What it reads:** the commits since the last tag, the tickets and pull requests they name, and the project's commit format (Task Proxy's own `Feature:`/`Bug:`/`Doc:` lines, or Conventional Commits).
- **The draft:** grouped into features, fixes and other changes, written for people using the software rather than its developers, by AI or straight from the commit lines.
- **Where it goes:**
  - a `CHANGELOG.md` section, a GitHub or GitLab release, or a page;
  - edited before it's saved;
  - a tag made with it, if asked.

**Steps saved:** a release's notes take a review instead of an afternoon.

## Notes

**Builds on:** the Git Controller's history, AI drafts, and the GitHub plugin's and GitLab plugin's releases.
