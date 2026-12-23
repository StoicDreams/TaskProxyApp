---
id: "r0wst9h7tp"
type: "problem"
name: "A test run from its row can scroll out of sight"
tags: []
order: "zzW3"
created: "2026-12-23T06:00:00Z"
updated: "2026-12-23T06:00:00Z"
---

## Summary

On the Tests page, the test you run from its own row is meant to stay in sight while the run's messages grow above it. A rounding difference made the page stop following it, about one run in four on a slow computer.

## Who

Anyone running one test from a long list on the Tests page.

## How

1. Scroll to a test near the bottom of the list and run it from its row.
2. As the run's parts appear above, the row sometimes moves out of view.
