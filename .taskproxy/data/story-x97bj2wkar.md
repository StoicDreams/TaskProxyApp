---
id: "x97bj2wkar"
type: "story"
name: "Finding a changed line in Files means looking for it again"
tags:
  - "problem:finding-a-changed-line-in-files-means-looking-for-it-again"
order: "rX0Vg"
created: "2026-12-28T16:48:48Z"
updated: "2026-12-28T16:48:48Z"
problem: "8r03hdq6dh"
solutions: ["wyp6kj81f2"]
tasks: ["9zw60afcwj"]
---

## Problem

### Summary

The Git Controller shows a file's changed lines, but Open in Files opens the file where it was last, so the line has to be found again by hand.

### Who

Anyone reading their changes in the Git Controller who wants to work on one of them.

### How

1. In the Git Controller, choose a changed file and find a change far down it.
2. Click **Open in Files**.

## Implemented

### Click a line of the diff to open it in Files

#### Summary

Clicking a line of the diff opens its file in Files, with that line in the middle of the editor where the file allows, and marked. Dragging over lines still selects their text.

#### Testing

Its task is in review and says what to check.

#### Tasks

- **Open a clicked diff line in Files, centered** (Done): Make the diff's lines clickable, and let Fabric UI's code editor put a line in the middle of its view.
