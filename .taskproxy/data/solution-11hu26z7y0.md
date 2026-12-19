---
id: "11hu26z7y0"
type: "solution"
name: "Look every variable up one way, and tell the app's own keys one way"
tags:
  - "status:in-review"
  - "problem:the-same-variable-can-have-different-values-in-different-parts-of-a-page"
order: "rX0W5"
created: "2026-12-19T06:00:00Z"
updated: "2026-12-19T06:00:00Z"
---

## Summary

One lookup finds the variable a name means for scripts, favorites, request blocks, SQL blocks, a page's `{PLACEHOLDERS}`, team messages, log and server key paths, setup checks and password variables. It looks at the Page, then the Project, then the Global variable with a value, passing over empty ones. A name written exactly so comes first, whatever its scope, then one spelled another way (`API_URL` finds `apiUrl`). Scopes switched off are skipped, except for a setting that names its variable, such as a password. The scope switches, the list of variable names for pickers, a page's values and the app's own keys are each kept in one place, so the Variables screen no longer lists `session-` values.

## Testing

1. Set a page variable `who` to empty and a project variable `who` to a value: a script, a request block, a SQL block and `{WHO}` in a page's text all use the project's value.
2. Switch the Project scope off in Variables: all of them skip it.
3. Check the Variables screen's Global list shows no `session-` keys.
