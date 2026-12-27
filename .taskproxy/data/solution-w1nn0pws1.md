---
id: "w1nn0pws1"
type: "solution"
name: "Run scripts on Windows without pwsh"
tags:
  - "status:in-review"
  - "problem:scripts-don-t-run-on-a-windows-computer-without-pwsh"
order: "zzX8"
created: "2026-12-27T21:00:00Z"
updated: "2026-12-27T21:00:00Z"
---

## Summary

Task Proxy runs scripts itself: Proxy Terminal's library runs inside it, with each program a script starts on the script's own screen in Terminals. Nothing needs installing. AI commands and finding tests work without PowerShell too, and Terminals no longer asks to install it. On Windows, the Windows PowerShell that comes with it runs only what Proxy Terminal can't translate, and the setup script knows Windows in either PowerShell.

## Testing

On a Windows computer without `pwsh`:

1. Open Setup and install a missing tool: its output shows in Terminals, colored and redrawn as in a terminal window, and it finishes.
2. Run a script that uses `Read-Host`, and answer it.
3. Run a page's PowerShell block and a `proxsh` block, then stop one that's still running.
4. Run a script with **Separate Window** on: its window opens and stays open until Enter.
