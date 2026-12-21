---
id: "icwe852j09"
type: "problem"
name: "The Windows MSI installer is missing, and an app installed with it starts the old version after updating"
tags: []
order: "rX0WC"
created: "2026-12-20T17:00:00Z"
updated: "2026-12-20T17:00:00Z"
---

## Summary

The downloads offer only the Windows EXE installer: the MSI, which installs for everyone in Program Files, has been missing since the native app replaced the old one. A copy installed with the MSI then updates with the per-user EXE installer. That puts a second copy in the person's own folder, while the shortcuts go on starting the old one, so every start runs the old version and asks to update again.

## Who

Anyone on Windows who installs Task Proxy for everyone, such as on a shared server.

## How

1. Look for the MSI on taskproxy.com's downloads: only the EXE is there.
2. With a copy installed by the MSI, update it from Task Proxy, close it, and start it again from its shortcut: the old version opens.
