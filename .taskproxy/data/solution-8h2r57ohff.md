---
id: "8h2r57ohff"
type: "solution"
name: "Build git with https and ssh, the same in every build"
tags:
  - "status:in-review"
  - "problem:the-installed-app-can-t-pull-or-push"
order: "rX0Vs"
created: "2026-12-17T15:00:00Z"
updated: "2026-12-17T15:00:00Z"
---

## Summary

Task Proxy's git is built with https and ssh, and with its own copy of git's library everywhere, so an app built here behaves as the one installed. A test checks both are there.

## Testing

1. Install the next version, and pull, fetch and push a GitHub repository from the Git Controller.
2. Fetch several projects in Git Across Repos.
