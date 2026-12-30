---
id: "c0vrep0ss"
type: "solution"
name: "Look for coverage tools in each repository"
tags:
  - "status:in-review"
  - "problem:a-missing-coverage-tool-is-not-said-in-a-project-of-several-repositories"
order: "zzXU"
created: "2026-12-30T21:45:00Z"
updated: "2026-12-30T21:45:00Z"
---

## Summary

Each repository's coverage tool is looked for in its own folder, where its tests run. The card says what's missing and in which repository, with a button that installs it there. Repositories that have the tool still run. A .NET run that gives no report because the tool is missing says so.

## Testing

1. Open a project holding a repository whose .NET tests lack the coverage package, and go to Tests' Coverage tab: the card names the repository and the package, and the run is off.
2. Add the package, then press **Check Again**: the run is on, and gives coverage.
