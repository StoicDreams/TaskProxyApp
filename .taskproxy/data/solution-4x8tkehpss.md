---
id: "4x8tkehpss"
type: "solution"
name: "Upload a push on a fresh connection, and pack it on every core"
tags:
  - "status:in-review"
  - "problem:pushing-a-large-commit-fails-with-an-ssl-error-that-explains-nothing"
order: "zzX4"
created: "2026-12-25T01:10:00Z"
updated: "2026-12-25T01:10:00Z"
---

## Summary

A push opens a new connection for the upload once the commit is packed, so a server that closes idle connections no longer stops it. Packing uses every core, which took about 4 seconds instead of 21 for the commit that failed. If a connection is still lost, the message says so, that the commits are safe, and to try again.

## Testing

1. Update the app.
2. Commit a large change, such as 2,000 or more images, with **Sync after commit** on.
3. The sync succeeds, and the commit is on GitHub.
4. Push a small commit: it still works as before.
