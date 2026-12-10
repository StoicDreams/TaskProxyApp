---
id: "nwyaxe6cne"
type: "story"
name: "A trigger can't run a favorite script"
tags:
  - "problem:a-trigger-can-t-run-a-favorite-script"
order: "zzt"
created: "2026-12-10T04:44:55Z"
updated: "2026-12-10T04:44:55Z"
problem: "tpfav0r1te4"
solutions: ["tpfav0r1te5"]
tasks: ["tpfav0r1te6"]
---

## Problem

### Summary

A favorite script, with its parameters set up, can't be what a trigger runs: the script or command has to be set up again in the trigger.

### Who

Erik, who keeps the scripts he runs most as favorites.

## Implemented

### A favorite script as what a trigger runs

#### Summary

"What it runs" in the Add/Edit Trigger dialog gets "A favorite script", picked from this computer's favorites shown in the project, and the trigger runs it as the favorites bar does, with its parameters, in its own project, and asking first (Run Now) or not running on its own in a protected environment.

#### Tasks

- **Run a favorite script from a trigger** (Done): (2026-12-09, Claude.) The trigger's favorite field, running it as run_favorite does, the dialog's picker and the help.
