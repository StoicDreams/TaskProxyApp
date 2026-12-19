---
id: "i6bqfckyc4"
type: "solution"
name: "Run a procedure call on its own, and offer Run as a Change for a read that changes data"
tags:
  - "status:in-review"
  - "problem:database-procedures-and-functions-that-change-data-fail-from-my-pages"
order: "rX0Wn"
created: "2026-12-19T02:20:00Z"
updated: "2026-12-19T02:20:00Z"
---

## Summary

A PostgreSQL block that only calls a procedure runs outside a transaction, so a procedure that commits works; every other change still runs in one, committed when done. A read that a database refuses because it tried to change data says so, with **Run as a Change** under it, which asks first (and in a protected environment asks for its name) and runs it as a change.

## Testing

1. On the Databases project's **Companies and Domains** page, run **Verify a pending domain** for a test pending domain: it runs without "invalid transaction termination".
2. On **Feature Requests**, run the delete block for a test post: it says the query tried to change data; choose **Run as a Change**, confirm, and check the post is gone.
3. Run an ordinary read and check it has no **Run as a Change** button.
