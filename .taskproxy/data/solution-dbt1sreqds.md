---
id: "dbt1sreqds"
type: "solution"
name: "Databases elsewhere always use encryption"
tags:
  - "status:in-review"
  - "problem:a-database-can-be-used-without-encryption"
order: "rX0WS"
created: "2026-12-22T22:00:00Z"
updated: "2026-12-22T22:00:00Z"
---

## Summary

Encryption is always on, whatever the project's file says. Only `localhost` and local addresses keep the choice. **When offered** now works for a local MySQL or SurrealDB without encryption, and **Trust the server's own certificate** works for SurrealDB.

## Testing

1. Edit a connection to a server elsewhere: **Encryption** says it's always on.
2. Change its **Server** to `localhost`: the three choices show.
3. Test each connection you use: one whose server has no encryption, or a certificate this computer doesn't know, says so.
