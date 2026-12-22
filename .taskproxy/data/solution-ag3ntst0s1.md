---
id: "ag3ntst0s1"
type: "solution"
name: "Stopping an agent ends the script it runs"
tags:
  - "status:in-review"
  - "problem:a-stopped-agent-leaves-its-script-running"
order: "rX0WM"
created: "2026-12-21T23:50:00Z"
updated: "2026-12-21T23:50:00Z"
---

## Summary

**Stop** on a job ends the script it's running, and nothing after it runs.

## Testing

1. Run an agent that runs a long script, and choose **Stop** on its job while it runs: the script ends in Terminals, and the job shows **Stopped**.
