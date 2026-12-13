---
id: "t3strunbt1"
type: "task"
name: "Run and Last Result buttons beside each test"
tags:
  - "status:in-review"
order: "rX0Vc"
created: "2026-12-13T19:20:00Z"
updated: "2026-12-13T19:20:00Z"
---

## Summary

Running one test meant clicking its row, then finding Run under the whole list.

## Done

Each test in Tests has two icon buttons before its name. Run runs that test alone. Last Result opens its last failure and its runs in a dialog, with Open in Files and Run Again. The test shows an hourglass while it runs, and stays in sight as the run's parts show above it.

## To check

1. In Tests, open a file far down the list and click a test's play button: only that test runs, and the list doesn't jump away from it.
2. Click its history button: the dialog shows how it went. It can't be clicked for a test that hasn't run.
3. Click Run Again in the dialog: the test runs once more.
