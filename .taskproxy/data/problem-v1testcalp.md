---
id: "v1testcalp"
type: "problem"
name: "A Vitest file lists a test that never runs"
tags: []
order: "zzW9"
created: "2026-12-23T18:00:00Z"
updated: "2026-12-23T18:00:00Z"
---

## Summary

On the Tests page, a Vitest file can show a test that isn't one, named by a word from its code. It keeps its "not run" circle however often it runs, and its file and Vitest with it.

## Who

Anyone whose test files call something named like `tested.includes(name)`: Vitest's list takes calls on names starting with "test" for tests.

## How

1. In a Vitest test, write `tested.includes(name)`.
2. Open Tests and list the tests: `name` shows beside the real ones.
3. Run it: every real test passes, and `name` stays a circle.
