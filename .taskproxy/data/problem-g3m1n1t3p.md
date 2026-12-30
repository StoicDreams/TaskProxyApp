---
id: "g3m1n1t3p"
type: "problem"
name: "Testing a Gemini provider fails"
tags:
  - "bug"
order: "zzXb"
created: "2026-12-31T01:00:00Z"
updated: "2026-12-31T01:00:00Z"
---

## Summary

**Test** on a Google Gemini provider fails with "Developer instruction is not enabled for models/antigravity-preview-05-2026", though its API key works. Google lists models that can't chat with those that can, and Test asks the first.

## Who

Anyone adding Google Gemini with an API key.

## How

Add Google Gemini in Settings' **AI** tab, save it, and choose **Test**.
