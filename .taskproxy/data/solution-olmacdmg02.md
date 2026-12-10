---
id: "olmacdmg02"
type: "solution"
name: "Copy Ollama's app with ditto"
tags:
  - "problem:ollama-installed-on-macos-is-damaged"
  - "status:planned"
order: "zzzZb"
created: "2026-12-09T23:00:00Z"
updated: "2026-12-09T23:00:00Z"
---

## Summary

The install step copied the app with PowerShell's Copy-Item, which loses the bundle's links and attributes and so breaks its signature. Copy it with Apple's ditto, over no app left from before.
