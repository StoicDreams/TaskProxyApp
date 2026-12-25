---
id: "v4bigvidp1"
type: "problem"
name: "A large video can't be played in a page"
tags:
  - "bug"
order: "zzX5"
created: "2026-12-25T21:30:00Z"
updated: "2026-12-25T21:30:00Z"
---

## Summary

A page shows "can't be played here: … is too large to preview" for a project's video over 1 GB, such as a 6-minute 1440p recording of 4 GB. Videos were read whole into memory before playing, so they were limited to 1 GB. Large pictures also played and sought slowly, because every frame decoded was made ready to show, even the ones passed over.

## Who

Anyone with long or high quality recordings in a project, such as videos made for YouTube.

## How

1. Put a video over 1 GB in a project, and show it in a page with `![Name](path)`.
2. Press Play: the page says it's too large to preview.
