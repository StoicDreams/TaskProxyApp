---
id: "rryfm0x6cm"
type: "solution"
name: "Run SQL blocks as query blocks, asking which database when there are several"
tags:
  - "status:in-review"
  - "problem:sql-blocks-on-my-pages-can-t-be-run"
order: "rX0Vw"
created: "2026-12-18T22:00:00Z"
updated: "2026-12-18T22:00:00Z"
---

## Summary

A page's `sql` block runs as a `taskproxy-query` block does, once the project has a database connection: on the only one, or, when there are several and it names none, on the one chosen in a dialog when it first runs, kept for the block across restarts (its database button chooses another). In a project with no connections it stays plain code. Remote screens may run a page's `sql` blocks too.

## Testing

1. In a project with one database, add a ```` ```sql ```` block to a page and choose Run Query.
2. Add a second database, run the block again, choose one in the dialog, and run it once more without being asked.
3. Restart Task Proxy and run the block again: it runs on the same database without asking.
4. In a project with no databases, check a `sql` block has no Run button.
