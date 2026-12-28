---
id: "t3xtb0x1p"
type: "problem"
name: "Long text in a text box is cut off"
tags:
  - "bug"
order: "zzXC"
created: "2026-12-28T18:00:00Z"
updated: "2026-12-28T18:00:00Z"
---

## Summary

A text box with more than one line stays a few rows tall however long its text is, and shows no scrollbar, so the rest of the text is hidden with nothing to say it's there. Its height can't be changed.

## Who

Anyone writing or reading more than a few lines, such as a Jira description, a commit message or a page's markdown.

## How

Edit a Jira issue's long Description: four rows show, the last cut through, with no scrollbar and no way to make the box taller.
