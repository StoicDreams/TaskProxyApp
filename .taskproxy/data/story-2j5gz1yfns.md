---
id: "2j5gz1yfns"
type: "story"
name: "Scripts kept running stop when Task Proxy restarts"
tags:
  - "problem:scripts-kept-running-stop-when-task-proxy-restarts"
order: "zz"
created: "2026-12-10T04:44:43Z"
updated: "2026-12-10T04:44:43Z"
problem: "tp7app0pen4"
solutions: ["tp7app0pen5"]
tasks: ["tp7app0pen6"]
---

## Problem

### Summary

Scripts kept running in Task Proxy, such as each website's localhost server, stop when the app restarts, and have to be started again one project at a time.

### Who

Erik, with several website projects whose localhost scripts he keeps running.

### When

Every time Task Proxy is restarted (an update, a crash, a new login).

## Implemented

### A trigger for Task Proxy opening, in every saved project

#### Summary

Triggers get a "When Task Proxy opens" moment beside "When the project opens". Once the app has read its data and the saved projects, every such trigger of every saved project runs once, each in its own project: only in trusted projects, only where triggers are turned on on this computer, never while triggers are paused, and never on its own in a protected environment.

#### Tasks

- **Run Task Proxy opening triggers in every saved project** (Done): (2026-12-09, Claude.) The trigger moment, its run across saved projects at app start, the dialog's choice and the help.
