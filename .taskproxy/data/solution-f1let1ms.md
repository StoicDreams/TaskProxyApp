---
id: "f1let1ms"
type: "solution"
name: "Give files' times as dates in Proxy Terminal"
tags:
  - "status:in-review"
  - "problem:scripts-that-compare-files-times-fail-with-proxy-terminal"
order: "zzXs"
created: "2027-01-01T18:45:00Z"
updated: "2027-01-01T18:45:00Z"
---

## Summary

A file's `LastWriteTime`, `CreationTime` and `LastAccessTime` are dates, each with its `Utc` one, to compare, sort and subtract as in PowerShell. `Measure-Object` finds the earliest and latest date.

## Testing

1. Build and open Task Proxy with the updated Proxy Terminal.
2. Run `RunNative.ps1` from Task Proxy with Proxy Terminal chosen in Settings: it builds, and the app opens again.
