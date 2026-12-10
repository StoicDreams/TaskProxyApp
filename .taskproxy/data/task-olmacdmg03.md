---
id: "olmacdmg03"
type: "task"
name: "Install Ollama's app on macOS with ditto"
tags:
  - "solution:copy-ollamas-app-with-ditto"
  - "status:in-review"
order: "zzzZc"
created: "2026-12-09T23:00:00Z"
updated: "2026-12-09T23:00:00Z"
---

## Summary

(2026-12-09, Claude.) `ollama::install_steps("macos")` quits a running Ollama, removes the old app, copies the new one with `ditto`, and always detaches the image. Test `macos_copies_ollamas_app_with_ditto_over_none_left_from_before`.

## Notes

**Check by hand:** on the MacBook, trash the damaged Ollama.app, then Install Ollama from Local Models: it opens.
