---
id: "f1gitrp1s"
type: "solution"
name: "Open the Git Controller after the window follows the project"
tags:
  - "status:in-review"
  - "problem:recording-the-website-videos-fails-on-the-repo-list"
order: "zzXy"
created: "2027-01-02T03:00:00Z"
updated: "2027-01-02T03:00:00Z"
---

## Summary

The window goes to a project's page when something else opens it, so the recording now opens the Git Controller after that. A run that misses any recordings ends by naming them, with the command that records only those.

## Testing

1. Run `./PowerShell/screenshots.ps1 -Only git-repos`: it says `Recorded git-repos`.
