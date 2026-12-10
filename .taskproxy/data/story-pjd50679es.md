---
id: "pjd50679es"
type: "story"
name: "A page's script can't be made a favorite or a trigger from where it is"
tags:
  - "problem:a-page-s-script-can-t-be-made-a-favorite-or-a-trigger-from-where-it-is"
order: "zzz1"
created: "2026-12-10T04:45:08Z"
updated: "2026-12-10T04:45:08Z"
problem: "tpblk0act01"
solutions: ["tpblk0act02"]
tasks: ["tpblk0act03"]
---

## Problem

### Summary

A script block on a page has Copy and Run, but making it a favorite means opening Tools' Favorites and finding it again in Add Script, and a trigger can't run a page's script at all: it has to be copied into a script file or a command first.

### Who

Erik (2026-12-09): "Next to script Run buttons I want a Favorite button ... and a Trigger Config button ... for any script blocks that get setup with a Run button."

## Implemented

### Favorite and Trigger buttons beside a page script's Run

#### Summary

Every page script block with a Run button gets two more icon buttons beside it: Favorite (a star, filled when it already is one) opens a dialog to save the block as a favorite script, prefilled, or remove it; Trigger opens the Add/Edit Trigger dialog with the block as what it runs, editing the block's trigger when it has one. Triggers learn a new kind of what they run, a page's script, filled and run as the page's Run button runs it.

#### Tasks

- **Favorite and Trigger buttons on page script blocks** (Done): (2026-12-09, Claude.) The two buttons in pages' code block bar, the favorite dialog, the trigger dialog reused from the Triggers page, the trigger's `page` field in services, and the help.
