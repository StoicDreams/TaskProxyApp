---
id: "w1nn0pwp1"
type: "problem"
name: "Scripts don't run on a Windows computer without pwsh"
tags:
  - "bug"
order: "zzX8"
created: "2026-12-27T21:00:00Z"
updated: "2026-12-27T21:00:00Z"
---

## Summary

On Windows without PowerShell 7 (`pwsh`), Setup's installs and other scripts fail. Proxy Terminal ran as a second copy of Task Proxy's program, which Windows gives no console, so a script printed nothing. Windows PowerShell, used otherwise, is older than the scripts are written for: it misread dashes and curly quotes, and Setup's script found no step for Windows.

## Who

Anyone on Windows who hasn't installed PowerShell 7, such as on a new computer.

## How

Certain on such a computer when Proxy Terminal runs the script, and likely with Windows PowerShell for any script using newer PowerShell. It also blocks installing PowerShell with Setup.
