---
id: "f3yf18stmv"
type: "solution"
name: "A Tests tool that lists and runs each test"
tags:
  - "status:planned"
  - "problem:running-one-test-means-typing-its-command-and-filter"
order: "tn0V"
created: "2026-12-09T03:56:09Z"
updated: "2026-12-09T03:56:09Z"
---

## Summary

A Tests tool that lists a project's tests and runs any of them with a click.

- **Finding them:** from the project's test frameworks: Cargo, .NET, Vitest, Playwright, Pester and pytest to start, each read with the framework's own list command.
- **The list:** a tree by file, module and test, with each test's last result and time, and a search.
- **Running:**
  - all tests, specific groups/types, one test, a file, the tests changed since the last commit, or the ones that failed last time;
  - output in the Terminal Manager, with each failure's message and the line it points to, opened in Files with a click;
  - a test's history across runs, so one that passes and fails without a change shows as flaky, to be fixed.
- **Watching:** the tests for a file run again when it's saved, if asked.

**Steps saved:** remembering the command and the filter, then searching the output, become clicking the test.

## Notes

**Builds on:** runs and the Terminal Manager, Files for opening the line, the language packs' install steps for each framework, and Scripts that run on their own.
