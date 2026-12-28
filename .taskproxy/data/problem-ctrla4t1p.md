---
id: "ctrla4t1p"
type: "problem"
name: "Ctrl+A does nothing in text that isn't a field"
tags:
  - "bug"
order: "zzXB"
created: "2026-12-28T16:00:00Z"
updated: "2026-12-28T16:00:00Z"
---

## Summary

Text outside fields can be selected by dragging, but Ctrl+A doesn't select it. A Jira description shown raw looks like a field, so this reads as a broken one.

## Who

Anyone copying a whole description, message or page of text.

## How

Open a Jira issue, choose Show raw above its Description, click in the text and press Ctrl+A: nothing is selected.
