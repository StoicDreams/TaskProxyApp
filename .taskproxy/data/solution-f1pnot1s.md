---
id: "f1pnot1s"
type: "solution"
name: "Show what PowerShell runs instead as a notice"
tags:
  - "status:in-review"
  - "problem:a-script-proxy-terminal-hands-to-powershell-looks-like-it-failed"
order: "zzXw"
created: "2027-01-02T01:50:00Z"
updated: "2027-01-02T01:50:00Z"
---

## Summary

The notice is yellow when PowerShell takes the script over, and red only when PowerShell isn't there to run it.

## Testing

1. Build Task Proxy with the updated Proxy Terminal.
2. Run TaskProxyPlugins' Before Commit script: the lines about `Scripts.Tests.ps1` are yellow, and the run ends with **Ready to commit.**
