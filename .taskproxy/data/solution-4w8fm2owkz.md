---
id: "4w8fm2owkz"
type: "solution"
name: "Keep AI writing, and what was chosen, through a refresh"
tags:
  - "status:in-review"
  - "problem:refreshing-the-git-controller-loses-what-ai-is-writing"
order: "rX0Vo"
created: "2026-12-15T19:30:00Z"
updated: "2026-12-15T19:30:00Z"
---

## Summary

Refresh reads the repos, changes, branches and the rest again in place. What AI is writing goes on and arrives, the files left out stay out, and what's typed stays. What AI finishes after another project is opened is kept, and goes in when its own project opens again.

## Testing

1. Leave a file out, choose **Write with AI**, then **Refresh** before it finishes: it still shows as writing, the file stays out, and the message arrives.
2. Start a review and refresh: the review arrives.
3. Choose **Write with AI**, open another project before it finishes, wait, then open the first again: its message is there.
