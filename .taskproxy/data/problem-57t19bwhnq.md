---
id: "57t19bwhnq"
type: "problem"
name: "The installed app can't pull or push"
tags: []
order: "rX0Vs"
created: "2026-12-17T15:00:00Z"
updated: "2026-12-17T15:00:00Z"
---

## Summary

In the installed app, every pull, push and fetch of an https repository fails with "there is no TLS stream available". Repositories reached by ssh fail too.

## Who

Anyone using the Git Controller, the commit queue or Git Across Repos in an installed version.

## How

1. Install Task Proxy, and open a project whose repository is on GitHub.
2. Choose **Pull** in the Git Controller.
3. It fails with the error above. An app built on a computer with git's library installed doesn't show it.
