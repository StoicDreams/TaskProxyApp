---
id: "f2pglk1s"
type: "solution"
name: "Follow a page's links to pages, screens, headings and files"
tags:
  - "status:in-review"
  - "problem:links-in-a-page-to-other-pages-and-files-can-t-be-clicked"
order: "zzXzY"
created: "2027-01-02T04:00:00Z"
updated: "2027-01-02T04:00:00Z"
---

## Summary

Links in a page, its headings and the files it includes go to other pages, screens, headings, and files of the project, which open in Files. A heading's `{PLACEHOLDERS}` are filled as other text's are.

## Testing

1. In a page, write `[Settings](/settings)`, `[README](../../README.md)` and `[Install](#install)`, and a heading `## Install` further down.
2. Click each: Settings opens, the README opens in Files, and the page scrolls to the heading.
