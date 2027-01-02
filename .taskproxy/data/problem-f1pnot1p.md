---
id: "f1pnot1p"
type: "problem"
name: "A script Proxy Terminal hands to PowerShell looks like it failed"
tags:
  - "bug"
order: "zzXv"
created: "2027-01-02T01:50:00Z"
updated: "2027-01-02T01:50:00Z"
---

## Summary

When Proxy Terminal can't translate part of a script, it lists those lines in red and lets PowerShell run it. Nothing failed, but it looks like the run did.

## Who

Anyone running such a script in Terminals with Proxy Terminal.

## How

Run a PowerShell script with a call Proxy Terminal doesn't translate, with PowerShell installed.
