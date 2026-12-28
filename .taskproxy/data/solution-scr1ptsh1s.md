---
id: "scr1ptsh1s"
type: "solution"
name: "Name what runs the script on its bar, and show runs that have no file"
tags:
  - "status:in-review"
  - "problem:terminals-says-powershell-whatever-runs-a-script"
order: "zzXE"
created: "2026-12-28T20:00:00Z"
updated: "2026-12-28T20:00:00Z"
---

## Summary

The bar names what would run the script now, by Settings and what's installed, or what is running or ran it. In Proxy Terminal, the command under it is in Proxy Terminal's language. A run with no script file shows what it ran, to read and copy only.

## Testing

1. In Settings, set Run PowerShell Scripts With to Proxy Terminal, open Terminals and choose a saved script: its bar says PROXY TERMINAL. Set it to PowerShell: it says POWERSHELL.
2. Commit with a Run Before Commit script, then choose Before Commit in Terminals: it shows what ran, with no error.
