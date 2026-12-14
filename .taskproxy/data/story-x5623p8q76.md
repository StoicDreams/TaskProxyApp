---
id: "x5623p8q76"
type: "story"
name: "Tests misses a repository's test projects and takes too long to run them"
tags:
  - "problem:tests-misses-a-repository-s-test-projects-and-takes-too-long-to-run-them"
order: "rX0VY"
created: "2026-12-14T21:33:18Z"
updated: "2026-12-14T21:33:18Z"
problem: "n9wfzbsnp3"
solutions: ["wxzxshch4a"]
tasks: ["s0lut1onpk"]
---

## Problem

### Summary

In a repository with several .NET solutions, Tests finds only some of the test projects (8 in one repository), and a whole run takes over 14 minutes.

### Who

Anyone testing a repository that has several .NET solutions.

### How

1. Open a repository with several .NET solutions in Tests.
2. Compare the test projects listed with those in its largest solution.

## Implemented

### Choose the .NET solutions Tests uses, and run each whole

#### Summary

Use the solution holding the most test projects by default, let the person tick others, group the tests by solution, and run a solution in one command where its test platform allows it.

#### Testing

Its task is in review and says what to check.

#### Tasks

- **Choose the .NET solutions Tests lists and runs** (Done): Add the Solutions choice to Tests, list tests under their solution, and run a solution whole.
