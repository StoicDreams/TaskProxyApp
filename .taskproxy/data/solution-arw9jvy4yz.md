---
id: "arw9jvy4yz"
type: "solution"
name: "Create custom terminal"
tags:
  - "problem:powershell-is-slow"
  - "status:planned"
order: "zzzl"
created: "2026-12-10T01:02:26Z"
updated: "2026-12-10T01:07:30Z"
---

## Summary

Create a custom terminal app that can be used in place of pwsh for PowerShell scripts.
- The app should have its own shell language based on commonly share naming and workflows.
- The app should have a built-in translator to translate powershell scripts and commands into native shell commands.
- This will be built as a standalone shell that can be used like any other terminal app, as well as built into Task Proxy app as a library.

This would also mean users using Task Proxy would have no requirement to install pwsh onto their machines to run PowerShell scripts in Task Proxy.
