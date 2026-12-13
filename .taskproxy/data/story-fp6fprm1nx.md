---
id: "fp6fprm1nx"
type: "story"
name: "Release notes are written by hand, or skipped"
tags:
  - "problem:release-notes-are-written-by-hand-or-skipped"
order: "w3"
created: "2026-12-12T01:36:51Z"
updated: "2026-12-12T01:36:51Z"
problem: "bgc4k6ya12"
solutions: ["sf8yhpv510"]
tasks: ["46trgionb2", "pklh3blb79", "bpu66w0uro"]
---

## Problem

### Summary

Release notes and changelogs are written by hand from the commit log, or skipped.

## Implemented

### Draft a release's notes from its commits

#### Summary

A draft of a release's notes from what changed since the last release.

- **What it reads:** the commits since the last tag, the tickets and pull requests they name, and the project's commit format (Task Proxy's own `Feature:`/`Bug:`/`Doc:` lines, or Conventional Commits).
- **The draft:** grouped into features, fixes and other changes, written for people using the software rather than its developers, by AI or straight from the commit lines.
- **Where it goes:**
  - a `CHANGELOG.md` section, a GitHub or GitLab release, or a page;
  - edited before it's saved;
  - a tag made with it, if asked.

**Steps saved:** a release's notes take a review instead of an afternoon.

#### Testing

### To check

Its tasks say what to try for each part (the draft, the Release tab, releases through the plugins). Across them:

- On this project, the Release tab drafts the notes from the commits since the last tag, grouped from the Feature:/Bug:/Doc: lines, with the version suggested.
- Turn on Release notes in Settings, AI, Use AI For, and Write with AI rewrites them.
- Save Release to CHANGELOG.md, a page under Releases, and a tag (pushed or not), on a scratch repository.
- Once TaskProxyPlugins' GitHub and GitLab plugins are published with `releases`, a release made through each.

#### Notes

**Builds on:** the Git Controller's history, AI drafts, and the GitHub plugin's and GitLab plugin's releases.

#### Tasks

- **Draft release notes from the commits since the last tag** (Done): (2026-12-10, Claude.) `services/src/services/release_notes.rs`: the commits since the tag nearest HEAD, read in the project's format (Task Proxy's `Feature:`/`Bug:`/`Doc:` lines, Conventional Commits with `!` and `BREAKING CHANGE:`, else plain subjects), grouped into Breaking changes, New, Fixed, Documentation and Other changes, each line as written for users, with the tickets and pull requests it names (`#12`, `!4`, `PROJ-12`, `AB#12`, `TDX#12`) linked for GitHub and GitLab; developers' changes (tests, builds, chores) left out and counted. The next version is suggested from the last tag. `release_write` rewrites the notes with AI through the new `release` integration (Settings, AI, Use AI For: Release notes; its own instructions block).
- **The Release tab: edit beside a preview, save to CHANGELOG.md, a page and a tag** (Done): (2026-12-10, Claude.) `native/src/git_release.rs`, a Git Controller tab: the version, the notes in the markdown editor with its live preview, Draft Again (asks first once edited), and Save to: a CHANGELOG.md section (above the releases before, below Unreleased; refused when that version has one), a page under a Releases folder in the navigation, the tag on the commit checked out with the notes as its message, and its push (`release_save`). Each place says how it went.
- **Releases on GitHub and GitLab through their plugins** (Done): (2026-12-10, Claude.) The plugin spec's 0.1.7 draft gains the `releases` contribution and its `create_release` export (`{repo, tag, name, body, target, draft, prerelease}` → `{name, tag, url, draft}`; TaskProxyPlugins' `spec/0.1.md` 13.6). The SDK has `CreateReleaseRequest`, `CreatedRelease` and `Plugin::create_release`; the GitHub plugin makes it (a draft when asked) and the GitLab plugin too (refusing a draft, which GitLab doesn't have), both contributing `releases`. The app calls it through `plugins::commands::create_release_in` (`release_publish`), from the Release tab's "A release on …". The plugins' versions are raised and they're signed and published by their own Publish and CI, not here.
