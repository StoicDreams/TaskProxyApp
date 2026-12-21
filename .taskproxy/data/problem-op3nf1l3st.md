---
id: "op3nf1l3st"
type: "problem"
name: "An open file changed outside Files goes on showing its old text"
tags: []
order: "rX0WF"
created: "2026-12-21T19:00:00Z"
updated: "2026-12-21T19:00:00Z"
---

## Summary

Coming back to the window, or choosing **Refresh**, read the folder tree again but not the open files. A file changed by git, an AI agent or another editor was marked as modified in the tree while its tab showed the text from before, with nothing to say so. Copying or running that text used the old version.

## Who

Anyone whose project files are changed by something other than Files.

## How

1. Open a file in Files and change nothing.
2. Change the file in another editor, then come back to Task Proxy.
3. The tab still shows the old text.
