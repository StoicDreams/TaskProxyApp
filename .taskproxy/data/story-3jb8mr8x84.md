---
id: "3jb8mr8x84"
type: "story"
name: "Whole codebase review"
tags:
  - "problem:whole-codebase-review"
order: "zzzn"
created: "2026-12-12T01:40:18Z"
updated: "2026-12-12T01:40:18Z"
problem: "rvw1210all"
solutions: ["rvw1210fix"]
tasks: ["rvw1210app", "rvw1210fui", "rvw1210fmd", "rvw1210frc", "rvw1210psh", "rvw1210plg"]
---

## Problem

### Summary

(2026-12-10, Erik's request.) Task Proxy and the libraries it builds with (FabricUI, FabricMedia, FabricRecorder, Proxy Terminal, the plugins) have not been reviewed as a whole: security, data loss, crashes and hangs, correctness, performance, test isolation, warnings and stale docs.

## Implemented

### Review and fix every area

#### Summary

(2026-12-10, Claude.) Every file in scope is read area by area, each finding confirmed against its callers, fixed, and given a regression test seen to fail without the fix. One task per repository records what was fixed and what to check.

#### Testing

### To check

Every task of this solution is in review: check the six "Review:" tasks.

#### Tasks

- **Review: Task Proxy (services, the app, items, scripts, workflow)** (Done): (2026-12-10, Claude.) Every file of services, the app (native), items, e2e, tools, the scripts and the workflow read and reviewed by about 30 reviewers; each fix has a regression test seen failing then passing unless noted.
- **Review: FabricUI and FabricGtk** (Done): (2026-12-10, Claude.) Every file of FabricUI, FabricGtk and the text, font, shaping and image crates read and reviewed. Fixes, each with a regression test seen failing then passing: 11 SVG hangs, stack overflows and multi-gigabyte allocations from crafted files; remote frames' image count and mis-sized images; Ctrl recorded off macOS written as Control+Ctrl (KeyChord::new); shaping hangs on joiner floods and crafted cursive fonts; markdown tables and unclosed comments per frame; code editor view put back over other text; widgets: NaN/reversed ranges, pagination overflow, unbounded row ids and toasts, colour picker keyboard and screen reader access, text that bled now ends with … and a tooltip (buttons, headings, titles, menu bar wraps, drag ghost), fitted boxes measure natural widths, stale choice popups; per-frame rebuilds (styled icons, tree memory, out-of-sight markdown text, scrollbar marks, page transition quads); zero or infinite scale factors; dropped file://otherhost paths no longer local; e2e tests isolated from this computer's git and input method; tests that checked pixels rewritten on behaviour; Publish's scripts tests and Cargo exclude.
- **Review: FabricMedia** (Done): (2026-12-10, Claude.) Every file of FabricMedia read and reviewed (decoders fuzzed too). Fixes, each with a regression test seen failing then passing unless noted: VP9/AV1 unbounded pictures per packet, AV1 frame size cap; Vorbis codebook blowup and three crafted-packet crashes; MP4 nested boxes stack overflow, sample tables demanding gigabytes, overlapping samples (new samples_data); Matroska one-frame lacing; FLAC channel mismatch; MP4 writer lost the recording when the fast-start copy failed; audio Player stale position after stop/seek, huge seek, NaN samples; Opus mono decode of stereo (libopus disable_inv), noise PLC history, SILK saturation; AAC long configs; Windows Media Foundation hangs, leaks and null dereferences in decoder and encoder (tested against fakes on Linux only); writer tests no longer write outside the repo; Publish's scripts tests and Cargo exclude. You committed parts of this at 17:13 and 18:39.
- **Review: FabricRecorder** (Done): (2026-12-10, Claude.) Every file read and reviewed. Fixes, each with a regression test seen failing then passing: a failed or dropped recording no longer leaves a file at the final path (Windows open-file removal too); a dropped Encoder kills and reaps ffmpeg; ffmpeg run in the background no longer hangs reading the terminal (-nostdin); frame size overflow and NaN/0 fps refused; Windows runs without a console window (compile-checked); docs say FFmpeg 4 or later; Publish's scripts tests and Cargo exclude.
- **Review: Proxy Terminal (proxsh)** (Done): (2026-12-10, Claude.) Every file of Proxy Terminal read and reviewed by six reviewers. Fixes, each with a regression test seen failing then passing unless noted. Security: data from variables acting as wildcards; history file world-readable with secrets; translator text turned into commands (line marks, `${a;b}`, curly quotes, GUID formats, Clear-Item names); Windows `start` through cmd; curl options and secrets on its command line (now a 0600 config file); temp files readable by others; mail header injection; JSON shaped like a splat became flags; zip and XML bombs. Data loss: `rm -r ''` deleted the folder; `cp f f` emptied it; writes now whole (temp then rename); setx cut long variables; mv/cp -n and translations that no longer overwrite; Directory.Delete recursion. Crashes and hangs: parser, JSON, regex, XML nesting; integer edges; regex budgets. Correctness: many mistranslations (ErrorAction after a pipe, wildcards vs literal paths, -as, casts' ranges, compare culture, case); Ctrl+C and job stop end try loops and native programs; paths, dates and env var case follow the played computer so tests pass on every OS; tests no longer touch the real computer (new e2e crate, built but not run).
- **Review: Task Proxy plugins and SDK** (Done): (2026-12-10, Claude.) Every file of the SDK, spec and the Jira, GitHub, GitLab, Azure DevOps, TeamDynamix and test plugins read and reviewed; 35 fixes, each with a regression test seen failing then passing. Highlights: Jira comments like `>text` hung the plugin and deep quotes overflowed the stack; caches kept per account (Jira, GitHub) so one sign-in's data never shows under another; Azure's organization address can't be named by a remote; links only to web addresses; duplicate images kept on save; unreadable views.json never overwritten; JQL keys quoted; GitLab and GitHub quadratic and unbounded readers bounded; TeamDynamix multi-byte crash; build.ps1 catalog kept other plugins' versions out and stops when the published catalog can't be read; publish.ps1 stops when git fails; script tests (Pester) added with TestScripts.ps1; deploy.yml read-only permissions; SDK SPEC_VERSION 0.1.7 and spec tables completed.
