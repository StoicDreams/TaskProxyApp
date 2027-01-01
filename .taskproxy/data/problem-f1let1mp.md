---
id: "f1let1mp"
type: "problem"
name: "Scripts that compare files' times fail with Proxy Terminal"
tags:
  - "bug"
order: "zzXr"
created: "2027-01-01T18:45:00Z"
updated: "2027-01-01T18:45:00Z"
---

## Summary

`RunNative.ps1` stops with "can't compare a null with a date" when Proxy Terminal runs it.

## Who

Anyone whose PowerShell scripts run with Proxy Terminal and look at when files changed.

## How

A file had no `LastWriteTimeUtc`, and its `LastWriteTime` was text instead of a date. Finding the newest file with `Measure-Object` gave nothing.
