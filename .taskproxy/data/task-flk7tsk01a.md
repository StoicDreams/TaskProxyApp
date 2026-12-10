---
id: "flk7tsk01a"
type: "task"
name: "Settle in tests, per-app ordered patches, Rust stress runs"
tags:
  - "solution:tests-wait-for-the-work-an-action-started-never-a-number-of-frames"
  - "status:in-review"
order: "zzzZ"
created: "2026-12-10T02:00:00Z"
updated: "2026-12-10T02:00:00Z"
---

## Summary

(2026-12-09, Claude.) `spawn_ordered`'s turns are per app (one queue for the process made each test's patches wait behind every other test's). Tests count their background work and `crate::ui::settle` draws until it has landed. Settings keeps a tab clicked shown until its save lands (it flicked back to the old tab); Terminals keeps a run heard while its runs are read (the older answer dropped it). The flaky tests found (home, terminals, servers, vpn, parts, git, video) settle or wait on a condition, each 0 failures in 90+ stressed runs. StressTests.ps1 (all 26 repos) stresses Rust tests: three copies at once on one processor, `-Repeat`, `-Name`.

## Notes

**Check by hand:**
1. Settings: click between tabs quickly; the tab clicked shows at once and never flicks back.
2. Run `pwsh ./PowerShell/StressTests.ps1 -All -Repeat 3` here: every Rust test passes under load.
3. Push and watch CI's test job pass.
