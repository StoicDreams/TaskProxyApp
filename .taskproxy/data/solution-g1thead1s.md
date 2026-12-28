---
id: "g1thead1s"
type: "solution"
name: "Git Controller follows the branch checked out"
tags:
  - "status:in-review"
  - "problem:git-controller-goes-on-showing-the-old-branch"
order: "zzXA"
created: "2026-12-28T15:30:00Z"
updated: "2026-12-28T15:30:00Z"
---

## Summary

The Git Controller reads its repo again within about a second of another branch or commit being checked out there, whatever did it, and shows the name of the branch checked out as **Branch**, beside **Tracking Branch**.

## Testing

1. Open the Git Controller beside a Jira issue, and press Create branch: **Branch** changes to the new one by itself, and **Tracking Branch** says None.
2. Switch branches in a terminal: the Git Controller follows.
