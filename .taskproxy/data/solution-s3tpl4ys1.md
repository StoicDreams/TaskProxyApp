---
id: "s3tpl4ys1"
type: "solution"
name: "Play button on Setup's scripts"
tags:
  - "status:in-review"
  - "problem:setup-s-scripts-have-no-play-button"
order: "zzX9"
created: "2026-12-27T23:00:00Z"
updated: "2026-12-27T23:00:00Z"
---

## Summary

Each script on the Setup page, PowerShell or `proxsh`, has a play button beside Copy. It runs the script in Terminals as Install, Update or Run below it does, asking to trust the project first when that's needed.

## Testing

1. Open Setup in a project missing a tool, and press play on its install script: it runs in Terminals.
2. Press play on a step under Configure the project: it runs the same way.
