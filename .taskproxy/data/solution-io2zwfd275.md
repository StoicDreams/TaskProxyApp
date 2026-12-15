---
id: "io2zwfd275"
type: "solution"
name: "Use the variable whose name is spelled closest"
tags:
  - "status:in-review"
  - "problem:a-login-fills-another-variable-s-password"
order: "rX0Vp"
created: "2026-12-15T21:30:00Z"
updated: "2026-12-15T21:30:00Z"
---

## Summary

A variable is found by its exact name first. Another spelling of it (`API_URL` for `apiUrl`) is used only when none has that name, and it's the same one every time. This holds for website logins, database and VPN passwords, request and query blocks, log sources, team messages and scripts.

## Testing

1. With `admin_pw` and `adminPW` set to different values, fill a login set to each: each gets its own password.
2. Put `{admin_pw}` and `{adminPW}` in a request block: each shows its own value.
3. A block with `{API_URL}` still finds `apiUrl` when that's the only one.
