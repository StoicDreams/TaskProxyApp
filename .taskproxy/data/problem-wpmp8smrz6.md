---
id: "wpmp8smrz6"
type: "problem"
name: "SQL helpers on my pages need editing before each run"
tags: []
order: "rX0Wm"
created: "2026-12-19T00:30:00Z"
updated: "2026-12-19T00:30:00Z"
---

## Summary

My pages' SQL helpers hold example values (an email, a domain, a company) that I have to change in the SQL itself before every run, as I did when I pasted them into a SQL manager. A `{NAME}` in a block was filled from a variable of that name without showing where its value came from, and a PostgreSQL `DO` block couldn't take a value at all.

## Who

Anyone running database queries from their project's pages, like the account admin helpers in the Databases project.

## How

1. Open a page with a `sql` block such as `select * from identity.Users where lower(email) = lower('someone@example.com');`.
2. Try to run it for another account without editing the page.
