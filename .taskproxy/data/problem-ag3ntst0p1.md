---
id: "ag3ntst0p1"
type: "problem"
name: "A stopped agent leaves its script running"
tags: []
order: "rX0WM"
created: "2026-12-21T23:50:00Z"
updated: "2026-12-21T23:50:00Z"
---

## Summary

Stopping an agent's job while it runs one of the project's scripts left the script running in Terminals until it ended by itself, and the job kept waiting for it.

## Who

Anyone with an agent that may run scripts.

## How

1. Run an agent that runs a long script.
2. Choose **Stop** on its job while the script runs.
3. The script carries on in Terminals.
