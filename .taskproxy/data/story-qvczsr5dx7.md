---
id: "qvczsr5dx7"
type: "story"
name: "Being told to trust a project gives no way to do it"
tags:
  - "problem:being-told-to-trust-a-project-gives-no-way-to-do-it"
order: "rX0VZ"
created: "2026-12-14T21:33:47Z"
updated: "2026-12-14T21:33:47Z"
problem: "yv58dse2g5"
solutions: ["qetyk7yyjp"]
tasks: ["tr4std1alg"]
---

## Problem

### Summary

A screen that won't run because the project isn't trusted shows only an alert, or says to run one of the project's scripts to trust it, with nothing to act on.

### Who

Anyone opening a project they haven't trusted yet.

### How

1. Open a project that isn't trusted.
2. In Tests, click Find Tests.

## Implemented

### Ask to trust the project in a dialog, then do what was asked

#### Summary

Every screen that runs the project's own code asks in the same dialog, and trusting the project there goes on with what was clicked.

#### Testing

Its task is in review and says what to check.

#### Tasks

- **Ask to trust a project in a dialog wherever something needs it trusted** (Done): Add the Trust This Project? dialog and use it in every screen that needs the project trusted.
