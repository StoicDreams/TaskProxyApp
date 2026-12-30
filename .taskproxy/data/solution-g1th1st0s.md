---
id: "g1th1st0s"
type: "solution"
name: "Read incoming commits and history in a History tab"
tags:
  - "status:in-review"
  - "problem:incoming-and-past-commits-cannot-be-read-in-the-git-controller"
order: "zzXQ"
created: "2026-12-30T17:00:00Z"
updated: "2026-12-30T17:00:00Z"
---

## Summary

A History tab beside Commit lists the incoming commits, before they're pulled, and the branch's own history. Choosing a commit shows its message and files, and choosing a file compares it before and after that commit, as the Commit tab does with pending changes.

## Testing

1. Open the Git Controller on a repo with incoming commits: the tab reads **History (1 incoming)**, or however many there are.
2. Open it and choose **All incoming changes**, then one commit, then a file: its changes show beside the list.
3. Pull: the commits move to **History**, and the one being read stays open.
4. In **History**, scroll through older commits, and find one by its message or author with **Find commits**.
5. Choose a picture and a deleted file a commit changed: the picture shows, and the deleted file shows what it held.
