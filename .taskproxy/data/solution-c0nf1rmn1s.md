---
id: "c0nf1rmn1s"
type: "solution"
name: "Name the branch, repo, page or project in every confirm message"
tags:
  - "status:in-review"
  - "problem:confirm-messages-dont-name-what-they-act-on"
order: "zzXG"
created: "2026-12-28T20:00:00Z"
updated: "2026-12-28T20:00:00Z"
---

## Summary

Creating a branch asks with its name as typed and the branch it starts from, for every plugin, and the dialog's title and button say what it does instead of Confirm. The Git Controller's, Release's, pages', favorites', VPN's, Git Across Repos' and trust questions name the repo, branch, page, project or script. Plugins can put what was typed in a form into their question.

## Testing

1. On a Jira ticket, change the branch name and press Create branch: the question has the name typed and the branch checked out. Press Cancel.
2. In the Git Controller, press Revert All, then Force Pull: each names the repo and branch. Press Cancel on both.
3. Change a page without saving, and press Revert: the question names the page.
