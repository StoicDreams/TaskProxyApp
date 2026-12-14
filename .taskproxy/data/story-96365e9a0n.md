---
id: "96365e9a0n"
type: "story"
name: "Task Proxy can't be released because its builds and tests fail"
tags:
  - "problem:task-proxy-can-t-be-released-because-its-builds-and-tests-fail"
order: "rX0Va"
created: "2026-12-14T21:34:09Z"
updated: "2026-12-14T21:34:09Z"
problem: "9ptx10f6vj"
solutions: ["pqgryet285"]
tasks: ["re1eas3fix"]
---

## Problem

### Summary

No release has gone out in a long time. Tests fail when they all run, and when they pass on this computer, the release's own run fails: the macOS build doesn't link, or a test fails only there.

### Who

Whoever publishes Task Proxy, and everyone waiting for a release.

### How

1. Run Publish.
2. Push, and watch the deploy workflow.

## Implemented

### Fix each failure at its cause, and check the published crates before releasing

#### Summary

Fix the macOS link, the tests that depended on timing, and the bugs in the app those tests found. Have Publish check that the app builds with the published crates, so that isn't first found by the release build.

#### Testing

Its task is in review and says what to check.

#### Tasks

- **Releases build: macOS link, published crates and failing tests** (Done): Fix the macOS link, the failing tests and the bugs behind them, and add the published crates check to Publish.
