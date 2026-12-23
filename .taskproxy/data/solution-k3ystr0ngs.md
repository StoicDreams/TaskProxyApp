---
id: "k3ystr0ngs"
type: "solution"
name: "Saved data uses a key that is slow to guess"
tags:
  - "status:in-review"
  - "problem:saved-data-is-encrypted-with-a-key-that-is-quick-to-guess"
order: "rX0WS"
created: "2026-12-22T22:00:00Z"
updated: "2026-12-22T22:00:00Z"
---

## Summary

Each guess at the security key now takes far more time and memory. Files saved before are converted when Task Proxy starts. An older Task Proxy can't read them after that.

## Testing

1. Start this version: projects, variables, AI chats and test history are all there.
2. Restart it, and check again.
3. Update every copy of Task Proxy that uses the same data folder.
