---
id: "5091pvbrw3"
type: "solution"
name: "Say why a connection failed, and what to do"
tags:
  - "status:in-review"
  - "problem:a-failed-database-connection-doesn-t-say-what-is-wrong"
order: "rX0Vl"
created: "2026-12-15T17:21:43Z"
updated: "2026-12-15T17:21:43Z"
---

## Summary

A refused certificate says what's wrong with it (when it expired, whose name it's for, or that its issuer isn't known) and what to do. Any other failure shows the server's own message or the underlying cause. Web requests, AI providers and plugins give their underlying cause too.

## Testing

1. In Databases, test a PostgreSQL connection whose server's certificate has expired or is for another name: the alert says what's wrong with the certificate, and names **Trust the server's own certificate**.
2. Edit the connection, turn that on, and test again: it connects.
3. Choose a wrong password and test: the alert has the server's own message.
