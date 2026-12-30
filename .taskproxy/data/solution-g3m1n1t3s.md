---
id: "g3m1n1t3s"
type: "solution"
name: "List only the Gemini models that chat"
tags:
  - "status:in-review"
  - "problem:testing-a-gemini-provider-fails"
order: "zzXc"
created: "2026-12-31T01:00:00Z"
updated: "2026-12-31T01:00:00Z"
---

## Summary

Gemini's models that can't chat are left out of its list, and out of a list saved before. A model that takes no system message is asked again with it in the first message. Google's errors show as their message, and a failed **Test** says which model was asked.

## Testing

1. In Settings' **AI** tab, look at the Gemini provider's models: Antigravity and the live, image, speech and embedding models are gone, without choosing **Refresh Models**.
2. Choose **Test**: a Gemini model answers.
