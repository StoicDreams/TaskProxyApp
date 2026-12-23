---
id: "t1ckb0xess"
type: "solution"
name: "Click a checkbox to tick it in the markdown"
tags:
  - "status:in-review"
  - "problem:checkboxes-in-pages-cannot-be-clicked"
order: "rX0WT"
created: "2026-12-23T03:00:00Z"
updated: "2026-12-23T03:00:00Z"
---

## Summary

A click on a checkbox, or Space or Enter while it has the focus, ticks or unticks it in the markdown. In a page, a file a page includes, an item's Details and a part's description it's saved at once; with other changes not saved yet, it's one more of them. In Files' Preview and in a markdown editor's preview it's an edit of the text beside it. Markdown that isn't the project's to change (Help, AI replies, release notes) keeps its boxes as they are.

## Testing

1. In a page with a task list, click a box: it's ticked, and the page's file has `[x]` there and no other change.
2. Edit another segment without saving, then click a box: the page says it has unsaved changes, and Save writes both.
3. Click a box in a list inside tabs, and in a file the page includes: each file is updated.
4. In Files, open a markdown file's Preview and click a box: the file shows as changed, Raw has the change, and undo takes it back.
5. In Tasks, click a box in an item's Details: the item's file is updated.
