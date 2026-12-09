---
id: "k8r3m5x2qw"
type: "problem"
name: "Files: blocks the language server knows can't be folded"
tags: []
order: "z"
created: "2026-12-08T18:00:00Z"
updated: "2026-12-09T03:56:21Z"
---

## Summary

The code editor folds blocks found from brackets and indentation only. A language server's folding ranges (`foldingRange`, which `services/lsp.rs` already answers through `lsp_request`) are never asked for, so blocks a server knows (regions, comment blocks, imports, multi-line strings, languages without brackets such as YAML or Python with odd indentation) can't fold as the language means them.

## Who

Anyone editing code in Files with a language pack installed.

## What

The fold markers in the gutter, and Ctrl+Shift+[ and Ctrl+K Ctrl+0, fold only what brackets and indentation show, not the regions the language server knows.

## How

1. Open a Rust file with `// region`-style or long `use` lists in a trusted project with the Rust pack.
2. Look at the gutter's fold markers: only bracket blocks fold.
