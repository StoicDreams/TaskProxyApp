---
id: "d0tnc0v0p"
type: "problem"
name: "Coverage needs a package in every dotnet test project"
tags: []
order: "zzXX"
created: "2026-12-30T23:00:00Z"
updated: "2026-12-30T23:00:00Z"
---

## Summary

Task Proxy only collects .NET coverage when each test project references its runner's coverage package. A repository that collects it with the `dotnet-coverage` tool would have to change its projects.

## Who

Anyone in a team whose .NET repository collects coverage with its own scripts.

## How

Open a .NET project whose tests run under Microsoft.Testing.Platform with only `coverlet.collector`, and go to Tests' Coverage tab.
