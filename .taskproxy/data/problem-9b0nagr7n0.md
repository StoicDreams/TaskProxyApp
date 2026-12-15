---
id: "9b0nagr7n0"
type: "problem"
name: "A failed database connection doesn't say what is wrong"
tags: []
order: "rX0Vl"
created: "2026-12-15T17:21:43Z"
updated: "2026-12-15T17:21:43Z"
---

## Summary

Testing a database connection that fails says only "error performing TLS handshake" or "db error". Nothing tells an expired certificate from a wrong password, or says what to do.

## Who

Anyone connecting a project to a database.

## How

1. In Databases, add a PostgreSQL connection to a server whose certificate has expired.
2. Choose **Test**.
3. Do the same with a wrong password.
