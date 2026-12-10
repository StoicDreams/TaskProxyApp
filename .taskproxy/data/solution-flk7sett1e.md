---
id: "flk7sett1e"
type: "solution"
name: "Tests wait for the work an action started, never a number of frames"
tags:
  - "problem:tests-pass-here-and-fail-on-ci"
  - "status:planned"
order: "zzzY"
created: "2026-12-10T02:00:00Z"
updated: "2026-12-10T02:00:00Z"
---

## Summary

Count the background work each test starts (`taskproxy::app::settle`) and have tests draw until it has landed (`crate::ui::settle`); keep each app's ordered patches apart; fix the product races the failures showed; stress Rust tests with StressTests.ps1 (three copies on one processor), which reproduces CI's failures here.
