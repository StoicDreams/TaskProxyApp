---
id: "scr1ptsh1p"
type: "problem"
name: "Terminals says PowerShell whatever runs a script"
tags:
  - "bug"
order: "zzXD"
created: "2026-12-28T20:00:00Z"
updated: "2026-12-28T20:00:00Z"
---

## Summary

The bar over Terminals' script always says POWERSHELL, also when Proxy Terminal runs the script. A commit's Before Commit run, chosen in the list, says it couldn't be read and shows a command for a file that isn't there.

## Who

Anyone running scripts with Proxy Terminal, or looking at what a commit ran first.

## How

Run a script with Proxy Terminal chosen in Settings, or with no PowerShell installed, and look at the bar under Script Content. Choose a finished Before Commit run in the Script list.
