---
id: "sxeaot3jk9"
type: "problem"
name: "Refreshing the Git Controller loses what AI is writing"
tags: []
order: "rX0Vo"
created: "2026-12-15T19:30:00Z"
updated: "2026-12-15T19:30:00Z"
---

## Summary

A commit message or review AI is writing never arrives if the Git Controller is refreshed, or another project is opened, before it finishes. Refresh also puts files left out of the commit back in it, and loses a message typed just before.

## Who

Anyone using AI for commit messages or reviews, or leaving files out of a commit.

## How

1. In the Git Controller, leave a file out of the commit.
2. Choose **Write with AI**, then **Refresh** before it finishes.
3. The message never comes, and the file is included again.
