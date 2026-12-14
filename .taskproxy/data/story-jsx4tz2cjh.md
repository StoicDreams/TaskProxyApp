---
id: "jsx4tz2cjh"
type: "story"
name: "It's hard to see where you are in a long file"
tags:
  - "problem:it-s-hard-to-see-where-you-are-in-a-long-file"
order: "rX0VX"
created: "2026-12-14T21:32:51Z"
updated: "2026-12-14T21:32:51Z"
problem: "z56rszem65"
solutions: ["z7m6y9m1b0"]
tasks: ["m1n1mapf1s"]
---

## Problem

### Summary

A scrollbar shows how far down a long file you are, but nothing of what is there, so finding a part of it means scrolling through it.

### Who

Anyone reading or editing long files in Files.

## Implemented

### A minimap in Files in place of the scrollbar

#### Summary

Draw the whole file small at the right of the editor, in its highlighting colors, with the part in view marked. Clicking or dragging it scrolls. It's on by default, with a switch to go back to the scrollbar.

#### Testing

Its task is in review and says what to check.

#### Tasks

- **Show a minimap in Files in place of the scrollbar** (Done): Add the minimap to Fabric UI's code editor, and a Minimap switch to Files.
