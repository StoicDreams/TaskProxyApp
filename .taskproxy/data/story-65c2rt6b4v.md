---
id: "65c2rt6b4v"
type: "story"
name: "Triggers of a saved project that isn't open never run"
tags:
  - "problem:triggers-of-a-saved-project-that-isn-t-open-never-run"
order: "zzzZg"
created: "2026-12-10T04:44:22Z"
updated: "2026-12-10T04:44:22Z"
problem: "trigsaved01"
solutions: ["trigsaved02"]
tasks: ["trigsaved03"]
---

## Problem

### Summary

FabricUI's commit trigger (Publish Crates, a page script) didn't run after a commit there, because Task Proxy was the open project. Triggers only watched the open project, and opening another project made every project forget the HEAD it had last seen.

## Implemented

### Watch triggers in every trusted saved project

#### Summary

Schedules, files, git events and CI pipelines are watched in every trusted saved project with triggers turned on here, whichever project is open, each running in its own project and keeping its own watched state when another opens. The project opening, logs, tickets and agents stay the open project's.

#### Tasks

- **Look at every saved project's triggers each tick** (Done): (2026-12-09, Claude.) `triggers::tick` looks at the open project and then every trusted saved project (`look_at`), reading each one's `_triggersOn` as `on_here` does, and runs what's due in that project (`run_in` with its path), never on its own in a protected environment. `Watched` is kept per project by `common::path_key`; opening another project only resets the newly open one's opening, logs and tickets, and a project with nothing on here stops being watched. A saved project's CI is asked with its saved token (`ci_status::repos_ci_status`). Logs, tickets, agents, the project opening and team pipeline notices stay the open project's (said in the module doc and the Triggers help). Tests `a_commit_in_a_saved_project_not_open_runs_its_commit_trigger` and `opening_another_project_keeps_a_projects_head_and_watched_files`.
