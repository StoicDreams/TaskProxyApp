---
id: "xbacxr8xcp"
type: "story"
name: "Tests pass here and fail on CI"
tags:
  - "problem:tests-pass-here-and-fail-on-ci"
order: "zzzX"
created: "2026-12-10T04:45:23Z"
updated: "2026-12-10T04:45:23Z"
problem: "flk7ci2q9m"
solutions: ["flk7sett1e"]
tasks: ["flk7tsk01a"]
---

## Problem

### Summary

Native tests passed on this computer and failed on CI's slower runners (home's Suggest with AI, Terminals' run shown before the panel's first draw), wasting runs and trust in the tests.

## Implemented

### Tests wait for the work an action started, never a number of frames

#### Summary

Count the background work each test starts (`taskproxy::app::settle`) and have tests draw until it has landed (`crate::ui::settle`); keep each app's ordered patches apart; fix the product races the failures showed; stress Rust tests with StressTests.ps1 (three copies on one processor), which reproduces CI's failures here.

#### Tasks

- **Settle in tests, per-app ordered patches, Rust stress runs** (Done): (2026-12-09, Claude.) `spawn_ordered`'s turns are per app (one queue for the process made each test's patches wait behind every other test's). Tests count their background work and `crate::ui::settle` draws until it has landed. Settings keeps a tab clicked shown until its save lands (it flicked back to the old tab); Terminals keeps a run heard while its runs are read (the older answer dropped it). The flaky tests found (home, terminals, servers, vpn, parts, git, video) settle or wait on a condition, each 0 failures in 90+ stressed runs. StressTests.ps1 (all 26 repos) stresses Rust tests: three copies at once on one processor, `-Repeat`, `-Name`.
