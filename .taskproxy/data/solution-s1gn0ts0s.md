---
id: "s1gn0ts0s"
type: "solution"
name: "Say Claude Code needs signing in to, with Sign In beside it"
tags:
  - "status:in-review"
  - "problem:a-signed-out-claude-code-shows-raw-json"
order: "zzXm"
created: "2027-01-01T16:00:00Z"
updated: "2027-01-01T16:00:00Z"
---

## Summary

A failure of Claude Code shows only the reason it gave. When it isn't signed in, the error says so in plain words with a **Sign In** button beside it, which runs the sign-in in Terminals. Alerts also warns once a day from a week before the sign-in ends, and once it has.

## Testing

1. With Claude Code signed out, choose **Write with AI** for a commit message in the Git Controller: the error says Claude Code isn't signed in.
2. Choose **Sign In**: Terminals opens on the sign-in, and the browser opens.
3. With Claude Code still signed out, start Task Proxy and wait half a minute: **Alerts** says Claude Code isn't signed in, with **Sign In**.
4. Finish signing in, and write the message again: it's written, and the error and the alert are gone within a minute.
