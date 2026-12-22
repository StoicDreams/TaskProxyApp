---
id: "st0pwrng1p"
type: "problem"
name: "Stopping or cancelling can end another script in the same terminal"
tags: []
order: "rX0WO"
created: "2026-12-22T01:00:00Z"
updated: "2026-12-22T01:00:00Z"
---

## Summary

Stopping a script that had just ended could stop the next one started in its terminal instead. Cancelling one commit could stop the Run Before Commit script of another commit in the same project.

## Who

Anyone who cancels a commit, a script across repos, a test run or an agent's job.

## How

1. Commit in two of a project's repos at once, with a Run Before Commit script.
2. Cancel the second commit while the first one's script runs.
3. The first commit's script is stopped, and it isn't committed.
