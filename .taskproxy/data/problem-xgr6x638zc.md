---
id: "xgr6x638zc"
type: "problem"
name: "The Files editor loses focus while typing when problems come or go"
tags: []
order: "rX0W9"
created: "2026-12-19T19:00:00Z"
updated: "2026-12-19T19:00:00Z"
---

## Summary

Typing in a file in Files sometimes drops the cursor: the editor loses focus and has to be clicked again. Typing `<#` in a PowerShell script did it, and `#>` did it again.

## Who

Anyone editing a file whose language server reports problems, such as PowerShell, TypeScript or Rust.

## How

1. Open a `.ps1` file in Files with no problems, with its language server running.
2. Type `<#` on a line: the editor loses focus.
3. Click back, and type `#>` lines later: it loses focus again.
