---
id: "g6sw6j1cmx"
type: "solution"
name: "Files' search across saved projects"
tags:
  - "status:planned"
  - "problem:finding-a-use-across-repositories-means-opening-each-one"
order: "uv0V"
created: "2026-12-09T03:56:09Z"
updated: "2026-12-09T03:56:09Z"
---

## Summary

Files' search, run across many saved projects at once.

- **Choosing where:** all projects, a group from Git Across Repos, or picked ones, with file patterns to include or leave out.
- **Searching:** text or a regular expression, matching case or whole words, ignored files left out as Files' search does.
- **Results:** grouped by project and file, each line opened in that project's Files with a click.
- **Replacing:** a replacement previewed as a diff in each project, applied to the ones chosen, then committed and pushed through Git Across Repos with one message.

**Steps saved:** a change across ten repositories becomes one search, one replace and one commit.

## Notes

**Builds on:** `explorer.rs`' search and its limits, and Git Across Repos (`across_repos.rs`).
