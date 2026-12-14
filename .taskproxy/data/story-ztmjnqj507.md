---
id: "ztmjnqj507"
type: "story"
name: "Code out of view isn't highlighted"
tags:
  - "problem:code-out-of-view-isn-t-highlighted"
order: "rX0Vb"
created: "2026-12-14T21:34:41Z"
updated: "2026-12-14T21:34:41Z"
problem: "ws9xa80tz8"
solutions: ["9z16k2dgdw"]
tasks: ["h1l1teahd1"]
---

## Problem

### Summary

Only the lines in view, and a few past them, are colored. The rest of the minimap is plain, and so is a file just switched to.

### Who

Anyone using the minimap, or moving between open files.

### How

1. Open a long file in Files.
2. Look at the minimap below the part in view.

## Implemented

### Highlight whole files in the background

#### Summary

Highlight the rest of the file shown, then of the other open files, without holding up the window.

#### Testing

Its task is in review and says what to check.

#### Tasks

- **Highlight whole files in the background** (Done): Highlight the rest of each open file in the background, the file shown first.
