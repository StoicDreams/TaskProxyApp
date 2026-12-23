---
id: "w4gl2k9xqs"
type: "solution"
name: "Allow WebGL in the background workers of websites in pages"
tags:
  - "status:in-review"
  - "problem:games-in-a-page-s-website-say-the-browser-has-no-webgl2"
order: "zzW2"
created: "2026-12-23T06:00:00Z"
updated: "2026-12-23T06:00:00Z"
---

## Summary

WebKit, which shows websites on Linux, leaves WebGL off in workers. Task Proxy now turns it on for websites in pages, before the site loads. It's left off where WebKit can't do it, so other WebGL sites keep working there. HTML previews are unchanged.

## Testing

1. Restart Task Proxy with this change and open a page with the Pocket Goo website.
2. Open Puddles and choose **Start**: the game draws and plays.
3. Check a website with ordinary WebGL, and one that signs in, still work.
