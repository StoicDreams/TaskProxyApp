---
id: "ixk4y5zyy3"
type: "problem"
name: "PostgreSQL booleans show as t and f in query results"
tags: []
order: "rX0W6"
created: "2026-12-19T16:00:00Z"
updated: "2026-12-19T16:00:00Z"
---

## Summary

A SQL block's results show PostgreSQL true and false values as `t` and `f`, which reads as text rather than yes or no.

## Who

Anyone reading PostgreSQL query results in a page.

## How

1. Run a PostgreSQL `sql` block that selects a boolean column, such as `select true as on, false as off`.
2. The table shows `t` and `f`.
