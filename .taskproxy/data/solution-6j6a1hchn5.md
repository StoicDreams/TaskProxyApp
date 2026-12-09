---
id: "6j6a1hchn5"
type: "solution"
name: "Mark errors and warnings beside the scrollbar"
tags:
  - "status:planned"
  - "problem:files-errors-and-warnings-out-of-view-can-t-be-seen"
order: "zV0V"
created: "2026-12-09T03:56:21Z"
updated: "2026-12-09T03:56:21Z"
---

## Summary

Belongs in FabricUI's `CodeEditor` (`view.rs` draws the scrollbar), from the diagnostics it already holds: marks drawn per pixel row rather than per diagnostic so thousands cost the same as a few, a click on a mark going to its line, and the screen reader told the count. Fabric Creator's editor gets it too.

## Notes

From the IDE Plan (retired 2026-12-08).
