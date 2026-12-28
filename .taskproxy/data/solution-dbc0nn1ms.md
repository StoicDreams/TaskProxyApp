---
id: "dbc0nn1ms"
type: "solution"
name: "Import a connection from another project in New Connection"
tags:
  - "status:in-review"
  - "problem:a-database-connection-has-to-be-typed-again-in-each-project"
order: "zzXI"
created: "2026-12-28T21:00:00Z"
updated: "2026-12-28T21:00:00Z"
---

## Summary

New Connection starts with Import from another project, listing every other project's connections. Choosing one fills the form, still open to change. Environments are matched by name, and one with no match is said rather than guessed. The password's value is copied too when this project has none, without being shown; when this project has another value, it says so.

## Testing

1. In a project without the connection, open Databases, press New Connection, and choose one under Import from another project: the form is filled.
2. Leave Copy the value of … on, and press Save Connection, then Test: it connects without setting anything in Variables.
3. Import a connection that has a place for each environment into a project with other environments: it says which to fill in.
