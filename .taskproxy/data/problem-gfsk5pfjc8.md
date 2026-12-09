---
id: "gfsk5pfjc8"
type: "problem"
name: "Running one test means typing its command and filter"
tags: []
order: "tn"
created: "2026-12-08T18:00:00Z"
updated: "2026-12-09T03:56:09Z"
---

## Summary

Each project's tests run from a terminal with a command and a name filter typed by hand (`cargo test name`, `dotnet test --filter`, `npx vitest -t`, Pester's `-Name`). Finding which test failed and where means scrolling the output.
