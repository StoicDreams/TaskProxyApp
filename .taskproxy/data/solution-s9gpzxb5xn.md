---
id: "s9gpzxb5xn"
type: "solution"
name: "Read each result column's type, and show booleans as true and false"
tags:
  - "status:in-review"
  - "problem:postgresql-booleans-show-as-t-and-f-in-query-results"
order: "rX0W6"
created: "2026-12-19T16:00:00Z"
updated: "2026-12-19T16:00:00Z"
---

## Summary

Plain SQL runs as text, which carries no column types, so each statement that can answer with rows is described first (never run, in a savepoint so a statement that can't be described leaves the transaction alone). Only columns described as booleans turn `t` and `f` into `true` and `false`; text that happens to be `t` stays as it is.

## Testing

1. Run a PostgreSQL `sql` block such as `select true as on, false as off, 't' as letter`.
2. The table shows `true`, `false` and `t`.
3. Run a block with several statements, one making a temporary table the next reads: it still runs, its booleans shown as `t` and `f` only where the column couldn't be described ahead.
