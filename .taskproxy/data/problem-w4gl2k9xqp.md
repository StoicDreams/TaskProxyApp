---
id: "w4gl2k9xqp"
type: "problem"
name: "Games in a page's website say the browser has no WebGL2"
tags: []
order: "zzW1"
created: "2026-12-23T06:00:00Z"
updated: "2026-12-23T06:00:00Z"
---

## Summary

A website in a page that draws from a background worker, as Pocket Goo's games do, says "This browser can't draw games: it has no WebGL2" on Linux, though the computer has it.

## Who

Anyone opening a site like that in a page on Linux.

## How

1. Add a `web:` block for a site whose games draw from a worker.
2. Open a game: it never starts, and the site's console says there is no WebGL2.
