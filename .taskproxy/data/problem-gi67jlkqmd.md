---
id: "gi67jlkqmd"
type: "problem"
name: "SQL block fields don't use Page, Project and Global variables on their own"
tags: []
order: "rX0W3"
created: "2026-12-19T04:00:00Z"
updated: "2026-12-19T04:00:00Z"
---

## Summary

Each value of a SQL block has a field with a Source to pick (Typed, Page, Project or Global) and a variable to choose. Elsewhere on a page, a value comes from the Page, Project or Global variable of its name without any choosing. The field row is also hard to read, and it doesn't show what value a run would use.

## Who

Anyone running SQL blocks on a project's pages, such as the Databases repo's account pages.

## How

1. Open a page with a SQL block that has a `{search}` value.
2. Look under the block: each value has a Source list and a field or a variable picker, and doesn't show the value it would use.
