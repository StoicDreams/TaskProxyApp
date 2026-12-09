---
id: "vk2ay9g061"
type: "solution"
name: "Who worked on a file, and how recently"
tags:
  - "status:concept"
  - "problem:nobody-knows-who-to-ask-about-a-piece-of-code"
order: "xB0V"
created: "2026-12-09T03:56:09Z"
updated: "2026-12-09T03:56:09Z"
---

## Summary

A view of who has worked on a file or folder, and how recently.

- **For a file or folder:** the people who changed it most, weighted towards recent changes, with their last change's date and message.
- **For a line:** blame in Files' margin, with the commit's message and its ticket on hover, and the line's earlier versions a click away.
- **For a pull request:** the people who know the files it changes, suggested as reviewers.
- **Code owners:** a `CODEOWNERS` file read and checked, with files that nobody owns listed.

**Steps saved:** knowing who to ask, and why a line is the way it is, without leaving Files.

## Notes

**Builds on:** the Git Controller's history (libgit2's blame), Files' editor margin, and the GitHub and GitLab plugins.
