---
id: "svgsp4cess"
type: "solution"
name: "SVG previews keep spaces, bold and italics"
tags:
  - "status:in-review"
  - "problem:words-in-an-svg-preview-run-together"
order: "rX0WU"
created: "2026-12-23T04:00:00Z"
updated: "2026-12-23T04:00:00Z"
---

## Summary

An SVG's text is drawn with its spaces, one for any run of them as a browser has it, and with its `font-weight` and `font-style`. Text is still drawn in Noto Sans, whatever font the file names.

## Testing

1. Open an SVG with several words in a `<text>` in Files and choose Preview: the spaces between them show.
2. Text with `font-weight="700"` is bold, and with `font-style="italic"` leans.
