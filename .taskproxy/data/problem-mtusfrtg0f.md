---
id: "mtusfrtg0f"
type: "problem"
name: "Database procedures and functions that change data fail from my pages"
tags: []
order: "rX0Wn"
created: "2026-12-19T02:20:00Z"
updated: "2026-12-19T02:20:00Z"
---

## Summary

On a PostgreSQL connection, a query block that calls a procedure which commits its own change fails with "invalid transaction termination". A `select` of a function that deletes (such as a post's delete function) fails as a read-only transaction, and there was no way to run it at all.

## Who

Anyone running admin procedures and functions from their project's pages, like the Databases project's Companies and Domains and Feature Requests pages.

## How

1. Run a block such as `call public.UpdatePendingDomains(1);` on a PostgreSQL database.
2. Run a block such as `select featurerequests.DeletePost(1, 0);`.
