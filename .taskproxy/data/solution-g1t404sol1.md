---
id: "g1t404sol1"
type: "solution"
name: "Say the Git token can't see the repo, and open the Auth tab to set one"
tags:
  - "status:in-review"
  - "problem:pulling-a-private-repo-says-only-unexpected-http-status-code-404"
order: "rX0WH"
created: "2026-12-21T22:00:00Z"
updated: "2026-12-21T22:00:00Z"
---

## Summary

A 404 from the server now says the Git token can't see the repo or the repo has moved, and that Git uses the project's token or else the global one, never another project's or a plugin's. The Auth tab opens, and lists your other projects that have a token of their own: **Use Its Token** saves that project's token for this one, so a repo moved to a new project can be pulled again without finding the token. Git Across Repos says the same on its rows.

## Testing

1. In a project with no Git token of its own, whose private repo the global token can't see, choose Pull: the Auth tab opens with the explanation.
2. Under **Use another project's token**, choose the project the repo came from, and **Use Its Token**: it says the token is saved at Project Level.
3. Pull again: the changes come down.
4. In a project whose repos no other project's token can see, enter a token with access, set **Scope** to **Project Level**, and choose **Save Token**. Pull works the same way.
