---
id: "c0vf1lt0s"
type: "solution"
name: "Repos and Solutions on the Coverage tab"
tags:
  - "status:in-review"
  - "problem:coverage-can-not-be-narrowed-to-a-repository-or-solution"
order: "zzXW"
created: "2026-12-30T22:15:00Z"
updated: "2026-12-30T22:15:00Z"
---

## Summary

The Coverage tab has the Tests tab's **Repos** and **Solutions** rows, with the same choices. The cards, totals, files and tools are of the repositories ticked, and the next .NET run measures the solutions ticked. Each repository's coverage is kept on its own.

## Testing

1. In a project of several repositories, open Tests' Coverage tab and untick a repository: its files and totals go. Tick it again: they come back.
2. Run coverage with one repository ticked, then tick the others: theirs is still there.
3. With several .NET solutions, tick another: the Tests tab shows the same choice.
