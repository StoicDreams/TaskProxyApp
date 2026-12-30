---
id: "pl4nus3ds"
type: "solution"
name: "Show plan usage beside Stop and in a Usage tab"
tags:
  - "status:in-review"
  - "problem:a-chat-does-not-show-how-much-of-the-plan-is-used"
order: "zzXa"
created: "2026-12-31T00:00:00Z"
updated: "2026-12-31T00:00:00Z"
---

## Summary

At the left of a chat's **Send** or **Stop**, each limit of its model's plan shows with how much of it is used, and when it starts again from 80%. Claude Code and Codex say it themselves, without a model being asked. A **Usage** tab beside the **Guide** shows every connected plan with all its limits.

## Testing

1. Open a chat with a Codex model: its 5 hours and week show at the left of **Send**, as `/status` in Codex says them.
2. Change the chat to a Claude Code model: the Claude plan's show instead.
3. Send a message: they stay beside **Stop**, and are up to date once the reply ends.
4. Open **Usage**: each connected plan shows once, with a bar for each limit and when it starts again.
