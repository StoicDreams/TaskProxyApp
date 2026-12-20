---
id: "62lyamcv6h"
type: "solution"
name: "Keep each alert with the project it was made in"
tags:
  - "status:in-review"
  - "problem:alerts-stay-after-switching-to-another-project"
order: "rX0WA"
created: "2026-12-20T12:00:00Z"
updated: "2026-12-20T12:00:00Z"
---

## Summary

Alerts now stay with the project they were made in, on every screen:

- **Files** starts afresh when another project opens, so nothing of the last project carries over: alerts, a delete or rename being asked about, references, problems, places to go back to, previews, and answers still on their way. Your own choices carry over (Hide ignored, full paths, wrap and minimap).
- **Logs, Parts, Tasks, Servers, Databases, Setup, Services, Triggers, Dependencies, Runbooks, Agents, Navigation and Variables** let go of their alert, and of their AI Guide's, when another project opens. Logs also lets go of a watch pattern being changed or stopped, and Variables of a variable being changed or deleted.
- **Plugin pages, Favorites, Terminals and Home's Team Notifications** now notice another project opening, and let go of what they said and asked there. A plugin page also lets go of its alerts when another page opens.
- **The Alerts tool** lists the open project's alerts. Each project's come back when it opens again.

## Testing

1. In one project, delete a file in Files and leave its alert showing. Also run something on another screen, such as saving in Servers, so it shows an alert.
2. Switch to another project and open those screens: no alert from the first project shows, and the Alerts tool lists none of them.
3. Switch back: the Alerts tool lists the first project's alerts again, and Files' open files and folders are as you left them.
