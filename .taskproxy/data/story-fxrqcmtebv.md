---
id: "fxrqcmtebv"
type: "story"
name: "Running one test means typing its command and filter"
tags:
  - "problem:running-one-test-means-typing-its-command-and-filter"
order: "tn"
created: "2026-12-12T01:36:08Z"
updated: "2026-12-12T01:36:08Z"
problem: "gfsk5pfjc8"
solutions: ["f3yf18stmv"]
tasks: ["8wkc3c22vu", "qe8o11cmqw", "l960n8vz23", "g6vepn48px", "pivfy5b97k", "tpcov4page", "t5rw0qk2hd", "tpdotnetmtp", "tpparalleltests", "tptestrepos"]
---

## Problem

### Summary

Each project's tests run from a terminal with a command and a name filter typed by hand (`cargo test name`, `dotnet test --filter`, `npx vitest -t`, Pester's `-Name`). Finding which test failed and where means scrolling the output.

## Implemented

### A Tests tool that lists and runs each test

#### Summary

A Tests tool that lists a project's tests and runs any of them with a click.

- **Finding them:** from the project's test frameworks: Cargo, .NET, Vitest, Playwright, Pester and pytest to start, each read with the framework's own list command.
- **The list:** a tree by file, module and test, with each test's last result and time, and a search.
- **Running:**
  - all tests, specific groups/types, one test, a file, the tests changed since the last commit, or the ones that failed last time;
  - output in the Terminal Manager, with each failure's message and the line it points to, opened in Files with a click;
  - a test's history across runs, so one that passes and fails without a change shows as flaky, to be fixed.
- **Watching:** the tests for a file run again when it's saved, if asked.

**Steps saved:** remembering the command and the filter, then searching the output, become clicking the test.

#### Notes

**Builds on:** runs and the Terminal Manager, Files for opening the line, the language packs' install steps for each framework, and Scripts that run on their own.

## To check

- Tools' new **Tests** tab (next to Processes) in this repo: **Find Tests**, then **Run All**, a group's and a test's **Run**, **Run Failed**, **Run Changed**, the search, a failure's line opened in Files, **Show Output** in Terminals, and **Run on Save** with a file saved.
- The same in a project of each other framework you have (.NET, Vitest, Playwright, Pester, pytest): the list commands and reports were written from each framework's documented output and are played in the tests, never run against the real tools here.
- The website loop `tests` (record it: task "A website loop of the Tests tool").

#### Tasks

- **Find each framework's tests with its own list command** (Done): Cargo (`cargo test -- --list` with `cargo metadata`), .NET (`dotnet test --list-tests`), Vitest (`vitest list --json`), Playwright (`playwright test --list --reporter=json`), Pester (its discovery) and pytest (`--collect-only -q`), each run through PowerShell on the computer Task Proxy plays in tests, placed by file, module and test with each test's line.
- **Run tests in Terminals and keep each test's results and history** (Done): All, a group (file, target, module or block), one test, the tests of what changed since the last commit, or last run's failures, run in the `Tests` terminal with the fewest filters that cover them; results read from each framework's own report (Cargo's output), kept per project on this computer with each test's runs, a test that passed and failed with the files the same marked flaky.
- **Run a saved file's tests again with Run on Save** (Done): With Run on Save on for a project, a file saved (the system's file events) runs its own tests and those named for it, once nothing is running; builds', packages' and results' folders never start a run.
- **The Tests tab of Tools** (Done): A tab of Tools listing the tests as a tree by framework, group, module or block and test, each with its last result, time and a flaky mark, with a search; Run All, Run Failed, Run Changed, Find Tests and Run on Save; a chosen row's Run, its runs, its failure's message and a link opening the line in Files; output in Terminals.
- **Document the Tests tool** (Done): The help for the Tests tab, and the app's pages that list Tools' tabs.
- **Tests as a page, with code coverage** (Done): (2026-12-10, Erik's request.) Tests moves from a Tools tab to a full page with tabs: Tests (the current view) and Coverage (code coverage details). A toggle, on by default, colors Files' lines by coverage: covered green, partly covered orange, uncovered red. Also the run summary's count bug: it said "3 tests: tests: 2 passed, 1 failed" while Cargo listed 203 tests with 1 failed.
- **A website loop of the Tests tool** (Done): The `tests` loop in `native/src/record.rs`'s `LOOPS`: the demo project gets a `vitest.config.js` and a played PowerShell (`demo::play_tests`) that answers `vitest list --json` with `tests/checkout.test.js`'s two tests and plays a run whose output comes at its pace and whose JSON report fails the discount test at line 9. The loop opens Tools' Tests tab, Find Tests, opens the file's group, Run All, chooses the failing test and clicks its `tests/checkout.test.js:9` link, opening the line in Files. Nothing runs.
- **Tests for .NET projects on Microsoft.Testing.Platform** (Done): (2026-12-10, Erik's report.) StoicDreams.TestFramework shows no tests on the Tests page. Its `global.json` chooses Microsoft.Testing.Platform (`"test": { "runner": "Microsoft.Testing.Platform" }`), where `dotnet test X.slnx --list-tests` fails at once ("Specifying a solution for 'dotnet test' should be via '--solution'"), and MTP lists, filters, reports and covers differently from VSTest.
- **Run a test run's parts at the same time** (Done): (2026-12-11, Erik's request.) Test runs as parallel as possible: a run on the Tests page was one PowerShell script, each framework's section after the one before in one terminal. Each framework's part (and Cargo's, each Cargo project's) now runs at the same time as the others, each in its own terminal, with each part's progress on the page, Stop for all of them, and the combined result when all end.
- **Choose which repositories the Tests page finds and runs** (Done): (2026-12-11, Erik's request.) A project folder holding several repositories (Opyn: opyn-ui, opyn-developer, opyn-iris-server) had every framework search the whole folder from above the repositories: .NET restored opyn-developer, and read no repository's `global.json` (so it ran with the wrong runner, "MSB1001: Unknown switch --project"), and Vitest found no `package.json`. Erik works in opyn-ui only there, but other projects hold several repositories he runs together.
