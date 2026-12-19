---
id: "i862g3ieef"
type: "solution"
name: "Show an input block as label: field on one line, the field growing as typed"
tags:
  - "status:in-review"
  - "problem:a-page-s-input-block-puts-its-label-above-a-field-the-page-s-width"
order: "rX0W7"
created: "2026-12-19T16:00:00Z"
updated: "2026-12-19T16:00:00Z"
---

## Summary

Text and choice inputs are `Label: field` on one line, using the same growing field as SQL block fields: 10 characters wide to start, growing as you type, and moving under the label only once it's too wide for the rest of the line (or in a pane narrower than 400 points). Message inputs, of several lines, keep their field under the label at the page's width.

## Testing

1. Open a page with a `taskproxy-input` block: it shows `Days: [field]` on one line, the field about 10 characters wide.
2. Type a long value: the field grows, then moves under the label once it reaches the end of the line.
3. A `kind: choice` input shows its choices beside its label; a `kind: message` input keeps its field under its label.
