---
id: "re1eas3fix"
type: "task"
name: "Releases build: macOS link, published crates and failing tests"
tags:
  - "status:in-review"
order: "rX0Va"
created: "2026-12-13T17:00:00Z"
updated: "2026-12-13T17:00:00Z"
---

## Summary

The last release's macOS build failed to link (`___isPlatformVersionAtLeast`), four services tests failed in Publish, and Publish could pass with code that needs a Fabric crate version not published yet, which only the release build found.

## Done

The macOS build links clang's runtime library and targets the oldest macOS the app supports. Each app keeps its own language servers, so tests side by side no longer stop each other's. The other three tests follow what the app does now. Publish checks the app builds with the published crates before it runs the tests. Scripts keep running when the app's own program file is deleted while it runs, as a clean of the target folder does (Linux).

The Tests screen's failures came only with every suite running at once: tests clicked while other reads were still landing and moving what was clicked. Each test now waits for everything it asked for. Three bugs in the app were found with them, each with a test:

- Files could open a tab again just after it was closed, moved or left, and a moved file could show as File not found.
- A search result in the Git Controller's diff could end up out of sight as the page above it loaded.
- An edit to one of the computer's task items could be undone if a sync with another computer ended at that moment. Edits now wait for the sync to finish.

The scripts' tests also failed when Proxy Terminal ran them, as the Tests screen does: it read an object's own Parent property as a file's folder. That is fixed in Proxy Terminal.

The release's CI run then failed one Parts test, from a bug in the app. It and the same mistake elsewhere are fixed, each with a test:

- A part just added could say it isn't in the project's parts until another part was shown.
- A log source picked while it was still being saved was never followed.
- A log source edited to read another file went on showing its old file.
- A save of triggers or services finishing after another project opened was taken as that project's.

## To check

1. Run Publish: its Check the app builds with the published crates step passes, then the tests.
2. Push: the deploy workflow's macOS build links. Only the workflow can show this.
3. Delete the target folder while a debug build runs, then run a script with Proxy Terminal: it runs.
4. In Files, close a tab, or drag an open file to another folder: the tab doesn't come back.
5. In Tests, run the Pester tests: all pass.
6. In Logs, edit the source shown to read another file: its lines start again from the new file.
