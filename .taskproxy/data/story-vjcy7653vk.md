---
id: "vjcy7653vk"
type: "story"
name: "Finding a use across repositories means opening each one"
tags:
  - "problem:finding-a-use-across-repositories-means-opening-each-one"
order: "uv"
created: "2026-12-12T01:36:33Z"
updated: "2026-12-12T01:36:33Z"
problem: "gqghdx09wp"
solutions: ["g6sw6j1cmx"]
tasks: ["ie9jilaqa6", "nbstr160ed", "yp7in17h5d"]
---

## Problem

### Summary

Finding every place a shared function, a setting or an old API address is used across a team's repositories means opening each one, or a separate code search service.

## Implemented

### Files' search across saved projects

#### Summary

Files' search, run across many saved projects at once.

- **Choosing where:** all projects, a group from Git Across Repos, or picked ones, with file patterns to include or leave out.
- **Searching:** text or a regular expression, matching case or whole words, ignored files left out as Files' search does.
- **Results:** grouped by project and file, each line opened in that project's Files with a click.
- **Replacing:** a replacement previewed as a diff in each project, applied to the ones chosen, then committed and pushed through Git Across Repos with one message.

**Steps saved:** a change across ten repositories becomes one search, one replace and one commit.

#### Notes

**Builds on:** `explorer.rs`' search and its limits, and Git Across Repos (`across_repos.rs`).

## Done (2026-12-10, Claude)

Built as the **Search & Replace** tab of Git Across Repos, using its choice of projects (all, a group, picked); the header's Search has **Search Across Projects**, which opens it with the text and options typed there. Tasks: Search many projects' files at once; Replace across projects, previewed, then committed and pushed; Document searching across projects (help, Files help, website loop `search-across-repos`, not recorded).

## To check

- Git Across Repos → **Search & Replace**: search a word several saved projects use, with and without Match Case / Whole Word / Pattern and a **Files to search** pattern such as `*.md`. Results are grouped by project, then file.
- Click a result line in a project that isn't open: that project opens on Files with the line marked.
- In the header's Search, type something and click **Search Across Projects**.
- Type **Replace with**, **Preview Replace**, open **Changes** on a file, untick a project or a file, then **Replace in N Files**. Edit one previewed file by hand before replacing to see it refused in its row.
- Write a message and **Commit and Push**: only the replaced files are committed, each through its Run Before Commit, then pushed.
- Record the `search-across-repos` loop when the website wants it (`screenshots.ps1 -Only search-across-repos`).

#### Tasks

- **Search many projects' files at once** (Done): The services search every chosen saved project's files as Files' search does (text or pattern, case, whole words, files to search or leave out, ignored files left out), and the Search tab of Git Across Repos shows the results grouped by project and file, a line opening in that project's Files.
- **Replace across projects, previewed, then committed and pushed** (Done): A replacement previewed as a diff for each project, applied to the projects and files chosen (refusing a file changed since the preview), then committed and pushed in each through Git Across Repos with one message.
- **Document searching across projects** (Done): The Git Across Repos and Files help, the app's pages that describe Git Across Repos, and a website loop.
