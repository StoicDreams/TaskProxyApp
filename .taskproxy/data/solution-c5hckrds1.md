---
id: "c5hckrds1"
type: "solution"
name: "Show see-through pictures on a checkerboard"
tags:
  - "status:in-review"
  - "problem:a-faint-see-through-picture-looks-like-no-picture-in-files-and-the-git-controller"
order: "zzX7"
created: "2026-12-26T18:00:00Z"
updated: "2026-12-26T18:00:00Z"
---

## Summary

A picture with any see-through part is previewed on a light and grey checkerboard, as image editors show one. This covers images and SVGs in Files and the Git Controller, and a request block's answered picture. Solid pictures look as before, and pictures in pages still blend with the page.

## Testing

1. In Files, open a picture that's mostly see-through: it shows on a checkerboard.
2. Choose the same picture's change in the Git Controller: it shows the same way.
3. Open a photo: no checkerboard shows.
