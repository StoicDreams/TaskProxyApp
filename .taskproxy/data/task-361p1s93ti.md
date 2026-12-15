---
id: "361p1s93ti"
type: "task"
name: "Build website logins, first version"
tags:
  - "status:in-review"
  - "solution:keep-logins-for-websites-and-fill-them-in-on-a-click"
order: "rX0Vm"
created: "2026-12-15T18:40:00Z"
updated: "2026-12-15T18:40:00Z"
---

## Summary

The key button and its menu, the dialogs, the logins kept encrypted on this computer, and filling and reading a site's sign-in fields.

## Notes

### Done

Tried in the app with a test sign-in page on Linux: saved what was typed, reloaded, and filled it in. The filling is also checked in a real web view on several kinds of sign-in page.

Fabric UI has a new `button_menu`, and no longer draws a button's tooltip over its own open menu. It has to be published before Task Proxy, which uses it.

### Left out

Filling as a page loads, asking to save after a sign-in, one-time codes, passkeys, and importing from another password manager.

### To check

Not tried on Windows or macOS, or with a real site's sign-in.
