---
id: "p1anl0sts"
type: "solution"
name: "Keep the last Claude plan limits when they cannot be read"
tags:
  - "status:in-review"
  - "problem:claude-plan-usage-disappears-for-a-while"
order: "zzXg"
created: "2026-12-31T03:00:00Z"
updated: "2026-12-31T03:00:00Z"
---

## Summary

When Claude Code can't get the limits, the last ones it gave stay, with when they were read, except any that have started again since. With none to show, Usage says they can't be read just now. Only a sign-in with no plan is said to have none.

## Testing

1. Open the AI tab's **Usage** and leave it open while using Claude: the Claude plan's limits stay.
2. When they can't be read, the card says when they were last read.
