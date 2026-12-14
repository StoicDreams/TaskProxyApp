---
id: "5tkkweqw3k"
type: "story"
name: "The navigation popup jumps when a folder opens or closes"
tags:
  - "problem:the-navigation-popup-jumps-when-a-folder-opens-or-closes"
order: "rX0Vc"
created: "2026-12-14T21:35:24Z"
updated: "2026-12-14T21:35:24Z"
problem: "hyhakkdgvk"
solutions: ["t69xwm9aax"]
tasks: ["navf0ldsm0"]
---

## Problem

### Summary

Opening or closing a folder makes the whole popup jump, with its bottom leaving the favorites bar for a moment, so it's hard to follow what moved.

### Who

Anyone using the navigation popup.

### How

1. Open the navigation popup.
2. Open and close folders.

## Implemented

### Ease folders open and closed with the popup's bottom fixed

#### Summary

Open and close folders over 300 ms with an ease, and place the popup so its bottom never moves.

#### Testing

Its task is in review and says what to check.

#### Tasks

- **Navigation folders open and close smoothly** (Done): Animate the folders in the popup and the docked navigation, and keep the popup's bottom in place.
