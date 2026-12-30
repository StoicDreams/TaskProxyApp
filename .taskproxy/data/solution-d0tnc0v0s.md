---
id: "d0tnc0v0s"
type: "solution"
name: "Collect .NET coverage with dotnet-coverage"
tags:
  - "status:in-review"
  - "problem:coverage-needs-a-package-in-every-dotnet-test-project"
order: "zzXY"
created: "2026-12-30T23:00:00Z"
updated: "2026-12-30T23:00:00Z"
---

## Summary

Test projects without a coverage package are measured by `dotnet-coverage` around `dotnet test`, with nothing in the repository changed. Only the repository's own assemblies are measured, not its tests'. When the tool isn't installed, the card offers to install it.

## Testing

1. Open such a project, go to Tests' Coverage tab and press **Run .NET with Coverage**: the card shows its coverage, and Files colours its lines.
2. Check that the repository has no changes from the run.
