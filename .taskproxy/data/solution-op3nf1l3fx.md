---
id: "op3nf1l3fx"
type: "solution"
name: "Read open files again when they may have changed"
tags:
  - "status:in-review"
  - "problem:an-open-file-changed-outside-files-goes-on-showing-its-old-text"
order: "rX0WF"
created: "2026-12-21T19:00:00Z"
updated: "2026-12-21T19:00:00Z"
---

## Summary

Open files are looked at once a second and read again when they changed. They are also read again when the window comes back, on **Refresh**, on the new **Refresh File** above the file, and when a file's tab or Files itself comes into view.

- A file with no changes of yours shows its new text, with your place in it kept.
- A file with changes of yours keeps them, and offers **Reload** or **Overwrite** at once instead of when you save.
- A file that was deleted keeps showing what it had.

## Testing

1. Open a file in Files, change it in another editor, and come back: the tab shows the new text where you were.
2. Keep Task Proxy in front and have an AI agent in Terminals change the open file: the tab follows within about a second. **Refresh File** does it at once.
3. Type in the file without saving, change it in the other editor, and come back: your text stays, with **Reload** and **Overwrite** above it.
4. Open an image, replace it outside Task Proxy, and come back: the new image shows.
