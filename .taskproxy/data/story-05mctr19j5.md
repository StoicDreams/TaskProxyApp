---
id: "05mctr19j5"
type: "story"
name: "Files: blocks the language server knows can't be folded"
tags:
  - "problem:files-blocks-the-language-server-knows-can-t-be-folded"
order: "z"
created: "2026-12-12T01:37:05Z"
updated: "2026-12-12T01:37:05Z"
problem: "k8r3m5x2qw"
solutions: ["wv20dcb56n"]
tasks: ["ppse334qwf"]
---

## Problem

### Summary

The code editor folds blocks found from brackets and indentation only. A language server's folding ranges (`foldingRange`, which `services/lsp.rs` already answers through `lsp_request`) are never asked for, so blocks a server knows (regions, comment blocks, imports, multi-line strings, languages without brackets such as YAML or Python with odd indentation) can't fold as the language means them.

### Who

Anyone editing code in Files with a language pack installed.

### What

The fold markers in the gutter, and Ctrl+Shift+[ and Ctrl+K Ctrl+0, fold only what brackets and indentation show, not the regions the language server knows.

### How

1. Open a Rust file with `// region`-style or long `use` lists in a trusted project with the Rust pack.
2. Look at the gutter's fold markers: only bracket blocks fold.

## Implemented

### Ask the language server for folding ranges

#### Summary

The editor already takes them: FabricUI's `CodeEditor::set_fold_ranges` (kept up to `MOST_FOLDS`, moved with edits). Files would ask for them when a file opens and after edits settle, for a running server whose features include `foldingRange`, and hand them to the editor, falling back to brackets and indentation without one.

#### Notes

From the IDE Plan (retired 2026-12-08).

## Done

(2026-12-10.) `native/src/files_folds.rs`: when a file's language server says it's running with `foldingRange` among its features, Files asks it for the folds (`lsp_request` `foldingRange`, sent in the language server's turn after the edits before it), and again half a second after edits pause. The answer is used only for the text it was asked about (the editor's revision): an answer for text edited since is dropped, and the ask after the pause brings the right one. A server without folding ranges, or one that can't answer, leaves the editor to find blocks from brackets and indentation. Help: Files' Folding line.

## To check

1. In a trusted project with the Rust language pack, open a Rust file with a long `use` list or a `// region` comment block: the gutter's fold arrows fold the server's blocks (the imports, comment blocks), not only bracket blocks.
2. Type in it, pause: folds still match the text (the server is asked again).
3. A file with no language server (a `.txt`, or the pack removed): folding still works from brackets and indentation.

#### Tasks

- **Files asks the language server for folds on opening and after edits pause** (Done): `native/src/files_folds.rs`: ask a running server with `foldingRange` when its status arrives and after edits pause (in the language server's ordered turn), use an answer only for the text revision it was asked about, fall back to brackets and indentation without one. Tests: `files::folds::tests::*`, `files::tests::the_language_servers_folds_are_asked_for_on_opening_and_after_edits`.
