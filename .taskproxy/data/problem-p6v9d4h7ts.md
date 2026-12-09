---
id: "p6v9d4h7ts"
type: "problem"
name: "Files: errors and warnings out of view can't be seen"
tags: []
order: "zV"
created: "2026-12-08T18:00:00Z"
updated: "2026-12-09T03:56:21Z"
---

## Summary

The code editor draws a language server's diagnostics as squiggles and Files lists them under Problems, but the scrollbar shows only its thumb. The plan had a mark for each error and warning in the scrollbar's place, at its line's height in the whole file, coloured by severity, so a long file's problems can be seen and reached without scrolling through it.

## Who

Anyone editing a long file in Files with a language pack installed.

## What

Errors and warnings outside the lines in view can't be seen until scrolled to, or found in the Problems list.

## How

1. Open a long file with an error near its end, with its language server running.
2. The scrollbar shows nothing where the error is.
