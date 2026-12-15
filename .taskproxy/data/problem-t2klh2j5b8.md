---
id: "t2klh2j5b8"
type: "problem"
name: "A login fills another variable's password"
tags: []
order: "rX0Vp"
created: "2026-12-15T21:30:00Z"
updated: "2026-12-15T21:30:00Z"
---

## Summary

When two variables have names that differ only in capitals and underscores, such as `admin_pw` and `adminPW`, a website login set to one can fill the other's password.

## Who

Anyone with variables whose names are spelled alike.

## How

1. Give a project the variables `admin_pw` and `adminPW`, with different values.
2. Save a login whose password comes from `admin_pw`, and fill it into its site.
3. The password filled can be `adminPW`'s.
