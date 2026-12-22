---
id: "g1t404prb1"
type: "problem"
name: "Pulling a private repo says only \"unexpected http status code: 404\""
tags: []
order: "rX0WH"
created: "2026-12-21T22:00:00Z"
updated: "2026-12-21T22:00:00Z"
---

## Summary

When the Git token has no access to a repo, Pull, Push and Fetch show "unexpected http status code: 404; class=Http (34)". Nothing says the token is the cause, which token was used, or where to set it. It's easy to meet in a new project: setting the GitHub plugin's token looks like enough, but Git uses its own token, or the global one when the project has none.

## Who

Anyone whose projects use private repos that need different tokens.

## How

1. Save a global Git token for one account, and make a project with a private repo only another account can see.
2. Set the GitHub plugin's token in that project, but no token in the Git Controller's Auth tab.
3. Pull: the alert shows only the 404.
