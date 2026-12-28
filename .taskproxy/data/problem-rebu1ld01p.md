---
id: "rebu1ld01p"
type: "problem"
name: "Task Proxy has to be closed by hand to open a new build of it"
tags:
  - "bug"
order: "zzXL"
created: "2026-12-28T22:00:00Z"
updated: "2026-12-28T22:00:00Z"
---

## Summary

RunNative.ps1 starts the new build while the running Task Proxy still holds the app to one copy, so the new one only shows the old window and ends. Closing it first means no Task Proxy during a long build, and a terminal outside it to run the script in.

## Who

Anyone developing Task Proxy in Task Proxy.

## How

With Task Proxy running, run PowerShell/RunNative.ps1 -NoWatch: it builds, and the old build is still the one open.
