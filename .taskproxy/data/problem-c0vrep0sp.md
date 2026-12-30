---
id: "c0vrep0sp"
type: "problem"
name: "A missing coverage tool is not said in a project of several repositories"
tags:
  - "bug"
order: "zzXT"
created: "2026-12-30T21:45:00Z"
updated: "2026-12-30T21:45:00Z"
---

## Summary

In a project whose folder holds repositories, the Coverage tab doesn't notice that a repository is missing its coverage tool. It offers the run, the tests run, and the card then says only that no coverage report was written.

## Who

Anyone whose project is a folder of repositories, such as a .NET one that runs under Microsoft.Testing.Platform.

## How

Open such a project whose .NET tests reference only `coverlet.collector` and use Microsoft.Testing.Platform, and press **Run .NET with Coverage** on Tests' Coverage tab.
