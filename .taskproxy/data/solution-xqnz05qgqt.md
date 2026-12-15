---
id: "xqnz05qgqt"
type: "solution"
name: "Keep the last Dependencies check with the project"
tags:
  - "status:in-review"
  - "problem:dependencies-have-to-be-checked-again-every-time"
order: "rX0Vi"
created: "2026-12-15T12:24:09Z"
updated: "2026-12-15T12:24:09Z"
---

## Summary

Each check is saved in the project's `.taskproxy/dependencies.json` and shown when the page next opens, with when it was made. It's shown for the project as it is now: a dependency updated since is at its new version, and one added since is counted as not checked yet. If no registry can be reached, the last check stays.

## Testing

1. In Dependencies, choose **Check Dependencies**, then open another project and come back: the list is there, with when it was checked.
2. Restart Task Proxy and open Dependencies: the same list shows, with nothing looked up.
3. Turn the network off and choose **Check Again**: an alert says no registry could be reached, and the list stays.
