---
id: "r0wst9h7ts"
type: "solution"
name: "Keep following the running test when its row is at the edge of the view"
tags:
  - "status:in-review"
  - "problem:a-test-run-from-its-row-can-scroll-out-of-sight"
order: "zzW4"
created: "2026-12-23T06:00:00Z"
updated: "2026-12-23T06:00:00Z"
---

## Summary

A row scrolled right to the edge of the view now counts as in sight, so the page keeps following it.

## Testing

1. On the Tests page, scroll to a test near the bottom of the list and run it from its row.
2. Its row stays in view while the run's parts appear above it.
