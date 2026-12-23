---
id: "dbt1sreqdp"
type: "problem"
name: "A database can be used without encryption"
tags: []
order: "rX0WS"
created: "2026-12-22T22:00:00Z"
updated: "2026-12-22T22:00:00Z"
---

## Summary

A database connection could be set to Off, and When offered went on without encryption when a PostgreSQL server had none, wherever the server was.

## Who

Anyone querying a database that isn't on their own computer or network.

## How

1. In Databases, make a PostgreSQL connection to a server elsewhere.
2. Choose **Off** under **Encryption**: it connects, unencrypted.
