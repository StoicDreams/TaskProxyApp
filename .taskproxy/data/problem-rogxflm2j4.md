---
id: "rogxflm2j4"
type: "problem"
name: "Problems in Files can only be fixed with AI, one whole file at a time"
tags: []
order: "rX0W2"
created: "2026-12-19T02:00:00Z"
updated: "2026-12-19T02:00:00Z"
---

## Summary

Files' Problems list only offers Fix with AI. Tools such as Biome and ESLint can fix many of the problems they find themselves, but there's no way to use those fixes. Fix with AI beside one problem often changes other things in the file too, and there's no way to ask for all of a file's problems to be fixed at once.

## Who

Anyone working on code whose language server reports problems, in Files.

## How

1. Open a file with problems a linter can fix, such as a JavaScript file with `let` that Biome wants as `const`.
2. Look under Problems: only Fix with AI is offered.
