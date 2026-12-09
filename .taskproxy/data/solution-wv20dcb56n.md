---
id: "wv20dcb56n"
type: "solution"
name: "Ask the language server for folding ranges"
tags:
  - "status:planned"
  - "problem:files-blocks-the-language-server-knows-can-t-be-folded"
order: "z0V"
created: "2026-12-09T03:56:21Z"
updated: "2026-12-09T03:56:21Z"
---

## Summary

The editor already takes them: FabricUI's `CodeEditor::set_fold_ranges` (kept up to `MOST_FOLDS`, moved with edits). Files would ask for them when a file opens and after edits settle, for a running server whose features include `foldingRange`, and hand them to the editor, falling back to brackets and indentation without one.

## Notes

From the IDE Plan (retired 2026-12-08).
