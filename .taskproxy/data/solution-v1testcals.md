---
id: "v1testcals"
type: "solution"
name: "Leave out calls Vitest's list takes for tests"
tags:
  - "status:in-review"
  - "problem:a-vitest-file-lists-a-test-that-never-runs"
order: "zzX1"
created: "2026-12-23T18:00:00Z"
updated: "2026-12-23T18:00:00Z"
---

## Summary

Each test Vitest lists is checked in its file, and one that is only a call on something named like a test is left out. Tests made any usual way stay listed.

## Testing

1. Open MyFiCDN's Tests page and press Find Tests: `tests/unit/coverage.test.mjs` has 3 tests, with no `name`.
2. Run the file: it gets its check mark.
