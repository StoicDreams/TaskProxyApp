---
id: "s0lut1onpk"
type: "task"
name: "Choose the .NET solutions Tests lists and runs"
tags:
  - "status:in-review"
order: "rX0VY"
created: "2026-12-12T13:42:35Z"
updated: "2026-12-12T13:42:35Z"
---

## Summary

Tests found only 8 of opyn-ui's test projects, and a whole run took over 14 minutes. Group the tests by the solution they were found in, and let the person choose the solutions.

## Done

Tests now uses, by default, the solution holding the most test projects, not the first one alphabetically. A **Solutions** row under Repos lets you tick which solutions to list and run, kept with the project (`_testSolutions`). .NET tests show under their solution, then their project. A solution whose test projects all use Microsoft.Testing.Platform with the same options runs as one `dotnet test --solution`, which builds once and runs the projects side by side, instead of one project after another.

## To check

1. Open opyn-ui in Tests: every test project of `opyn-ui-all.slnx` is listed, under the solution's name.
2. Tick another solution in **Solutions**: its tests are listed too, and the choice is still there after a restart.
3. Run all: one `dotnet test --solution` runs, and it takes a few minutes, not 14.
