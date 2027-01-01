---
id: "ph0n3sl0p"
type: "problem"
name: "Task Proxy in a phone's browser doesn't answer taps or switch projects"
tags:
  - "bug"
order: "zzXp"
created: "2027-01-01T20:00:00Z"
updated: "2027-01-01T20:00:00Z"
---

## Summary

On a phone connected to a computer, taps seem to do nothing and the screen stays behind what was done. Choosing another project never opens it.

## Who

Anyone using a computer's Task Proxy from a browser, most of all on a phone or a slow connection.

## How

Each screen was sent uncompressed: opening the start menu sent 17 MB. The next tap waited until all of it arrived. A browser also wasn't allowed to open a project other than the one open on the computer.
