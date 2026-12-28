---
id: "rebu1ld01s"
type: "solution"
name: "Have the running Task Proxy close and open the new build itself"
tags:
  - "status:in-review"
  - "problem:task-proxy-has-to-be-closed-by-hand-to-open-a-new-build-of-it"
order: "zzXM"
created: "2026-12-28T22:00:00Z"
updated: "2026-12-28T22:00:00Z"
---

## Summary

The app stays open during the build. Once it works, the running copy is asked to save, close, and open the new build itself, so the script can be run in Task Proxy's own Terminals. A build that fails changes nothing. The app opened is on its own, so closing the terminal it came from leaves it running.

## Testing

1. Once, close Task Proxy by hand and run PowerShell/RunNative.ps1 -NoWatch in a terminal: a copy from before this can't close itself.
2. In that Task Proxy, run Run Task Proxy from the Dev page: keep working while it builds, then it closes and opens again.
3. Close the terminal the first was started from: Task Proxy stays open.
4. Run it with a mistake in the code: the build fails, and Task Proxy stays open.
