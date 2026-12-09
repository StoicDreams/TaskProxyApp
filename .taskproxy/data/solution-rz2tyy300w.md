---
id: "rz2tyy300w"
type: "solution"
name: "Check what's about to be committed for secrets"
tags:
  - "status:planned"
  - "problem:secrets-get-committed-and-pushed"
order: "tE0V"
created: "2026-12-09T03:56:09Z"
updated: "2026-12-09T03:56:09Z"
---

## Summary

The Git Controller checks what's about to be committed for secrets, and stops the commit until each is dealt with.

- **What it looks for:**
  - the project's and global secret variables' own values. Task Proxy already knows them, so it finds them exactly, with no guessing;
  - common token shapes, such as GitHub, AWS, Azure, Stripe and Slack keys, private key blocks, and connection strings with passwords;
  - `.env` files and other files that usually hold secrets, when they aren't ignored.
- **What it shows:** each finding with its file and line, the value masked, and which secret variable it matches.
- **Dealing with it:**
  - replace the value with a `{VARIABLE}` or an environment read, with the line drafted;
  - add the file to `.gitignore`;
  - mark it as not a secret, kept in `.taskproxy/` so the team isn't asked again.
- **Already pushed:** a check of the branch's history for the same values, with the steps to remove one.

**Steps saved:** a leaked key, its revoking, and a history rewrite become a warning before the commit.

## Notes

**Builds on:** secret variables (`secrets.rs`), the commit queue's checks before a commit, and Git Across Repos for checking every project at once.
