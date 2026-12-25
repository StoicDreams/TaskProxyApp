---
id: "4x8tkehpsn"
type: "problem"
name: "Pushing a large commit fails with an SSL error that explains nothing"
tags:
  - "bug"
order: "zzztV"
created: "2026-12-24T16:23:32Z"
updated: "2026-12-24T16:23:32Z"
---

## Summary

After a large commit, syncing fails with "Commit successful. Syncing failed, so sync it from the Git Controller: SSL error: error:00000000:lib(0)::reason(0); class=Ssl (16)". The commit is kept but never reaches GitHub. The message doesn't say what went wrong or what to do next.

## Who

Anyone pushing a large commit over HTTPS, such as one adding many images.

## What

The commit had 2,654 new objects, 138 MiB packed, the largest file about 0.7 MB. `git push` from a terminal then sent the same commit to GitHub in 19 seconds, so the network, the repository's access and GitHub's limits weren't stopping it. Smaller commits from Task Proxy reached GitHub the same morning.

The cause isn't known. It hasn't been reproduced, and it failed once, so a connection that dropped by chance isn't ruled out.

## Where

The Git Controller, on Linux, in the sync after a commit. Other places that push haven't been checked.

## When

2026-12-24, on the first sync of that commit. Syncing it again from Task Proxy wasn't tried.

## Why

The site can't deploy until the push gets through, and somebody who doesn't use git in a terminal has no way on.

## How

Not reproduced yet. This is what happened, and a safe way to try it is with a test server rather than a real repository:

1. Commit about 140 MB of files that don't compress, such as 2,000 or more images.
2. Commit and sync over HTTPS from the Git Controller.
3. The commit succeeds, and the sync shows the SSL error.
4. Run `git push` in a terminal: it sends the same commit.
