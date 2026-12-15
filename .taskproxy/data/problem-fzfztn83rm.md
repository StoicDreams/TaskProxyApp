---
id: "fzfztn83rm"
type: "problem"
name: "Clicking into a message selects all of it"
tags:
  - "bug"
order: "rX0Vh"
created: "2026-12-15T11:53:20Z"
updated: "2026-12-15T11:53:20Z"
---

## Summary

Clicking into a message or another field to change part of it selects all of it, so the next key typed replaces it.

## Who

Anyone editing a commit message or any other text field.

## How

1. In the Git Controller, type a commit message, then click somewhere else.
2. Click in the middle of the message.
