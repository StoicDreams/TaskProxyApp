---
id: "p3k5whlfw9"
type: "problem"
name: "The same variable can have different values in different parts of a page"
tags: []
order: "rX0W5"
created: "2026-12-19T06:00:00Z"
updated: "2026-12-19T06:00:00Z"
---

## Summary

Scripts, request blocks, SQL blocks, a page's `{PLACEHOLDERS}`, team messages, log and server key paths, setup checks and password variables each look up Page, Project and Global variables their own way. A page variable set empty hides the project's in a script but not in a request; a name spelled another way is found in one place and not another; a scope switched off is still looked in by some. The Variables screen also lists the app's own `session-` values as global variables.

## Who

Anyone using page, project or global variables across a page's blocks, messages or settings.

## How

1. Set a page variable `who` to empty and a project variable `who` to a value.
2. A script block using `$who` keeps its own default, while a request block using `{who}` gets the project's value.
