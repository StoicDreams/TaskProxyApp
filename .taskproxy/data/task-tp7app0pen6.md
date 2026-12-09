---
id: "tp7app0pen6"
type: "task"
name: "Run Task Proxy opening triggers in every saved project"
tags:
  - "solution:a-trigger-for-task-proxy-opening-in-every-saved-project"
  - "status:done"
order: "zzk"
created: "2026-12-09T12:00:00Z"
updated: "2026-12-09T22:44:43Z"
---

## Summary

(2026-12-09, Claude.) The trigger moment, its run across saved projects at app start, the dialog's choice and the help.

## Notes

**Check by hand:** in two or three website projects (trusted), add a trigger that runs the localhost script with **When Task Proxy opens** and turn it **On here**. Restart Task Proxy with another project open: each starts at once in its own project and shows in Terminals under its project's name, saying "Started by Task Proxy opening". With **Pause every trigger** on, or in a project whose active environment is protected, none runs (the protected one says so in an alert). Opening another project afterwards doesn't run them again.
