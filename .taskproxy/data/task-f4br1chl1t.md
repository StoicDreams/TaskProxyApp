---
id: "f4br1chl1t"
type: "task"
name: "Highlight with our own engine (Fabric Highlighter) in place of syntect"
tags:
  - "status:in-review"
order: "rX0VY"
created: "2026-12-12T18:00:00Z"
updated: "2026-12-12T18:00:00Z"
---

## Summary

syntect's last release reads syntaxes with yaml-rust, which is unmaintained (RUSTSEC-2024-0320). Highlighting moves to Fabric Highlighter, our own: its regex engine, YAML reader, Sublime syntax engine and bundled syntaxes, so Task Proxy no longer depends on syntect, two-face, yaml-rust or fancy-regex.

## Done

The editor's and page code blocks' highlighting (`services/src/services/highlight.rs`) runs on `fabric_highlight` with the syntaxes `fabric_syntax` compiles into the app: bat's, and our PowerShell and Proxy Terminal syntaxes, which moved there from `services/resources/syntaxes`. The engine runs Sublime Text 4's syntaxes as written (`branch_point` and `fail`, `extends`, version 2), so JavaScript, PHP, Julia, Markdown's headings, Kotlin and Typst are highlighted as their authors' tests describe; every bundled `syntax_test_*` file passes. A `fail` can redo lines before the one being highlighted, so the editor keeps a highlighter only at lines no later `fail` can rewind past, highlights on past the lines asked for while a branch is open, and an edit tells Files which lines above it changed, which it colours again. Proxy Terminal's regex is the same engine now (`fabric_regex`, its .NET dialect). OpenAPI files in YAML are read with `fabric_yaml`, with the same limits on aliases and nesting. The third-party notices list each bundled syntax's licence.

## To check

1. Open a Rust, PowerShell, TypeScript, JavaScript and Markdown file in Files: each is coloured as before.
2. In a Markdown file, write a line of text with `===` on the line under it: the text is coloured as a heading.
3. Import requests from an OpenAPI file written in YAML: its operations come in as before.
