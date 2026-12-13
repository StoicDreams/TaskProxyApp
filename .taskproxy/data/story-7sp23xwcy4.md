---
id: "7sp23xwcy4"
type: "story"
name: "Secrets get committed and pushed"
tags:
  - "problem:secrets-get-committed-and-pushed"
order: "tE"
created: "2026-12-12T01:35:38Z"
updated: "2026-12-12T01:35:38Z"
problem: "z82wg0kntm"
solutions: ["rz2tyy300w"]
tasks: ["yafc2tqlzp", "shtu1qq6t6", "kj6i64hqcl"]
---

## Problem

### Summary

A token pasted into a config file or a test is committed and pushed. It's found later by GitHub's secret scanning, or not at all, and then it has to be revoked and taken out of the history.

## Implemented

### Check what's about to be committed for secrets

#### Summary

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

#### Testing

### To check

Its tasks say what to try for each part (Check a commit's lines…, The Secrets tab…, Check the branch's history…). Across them:

- Commit a file holding a made-up token from the Git Controller: nothing is committed, and the Secrets tab opens with the finding, its value masked. Use a Variable, Ignore File and Not a Secret each deal with one, and the commit then goes through.
- Commit the same from Git Across Repos: that project's row says where, and nothing is committed there.
- Check History on a scratch repository with a token pushed, then Replace in History, Compact and Force Push.
- Values never show: not in the tab, the alert, the queue, or `.taskproxy/secret-check.json` (which keeps a fingerprint).

#### Notes

**Builds on:** secret variables (`secrets.rs`), the commit queue's checks before a commit, and Git Across Repos for checking every project at once.

#### Tasks

- **Check a commit's lines for secret values, token shapes and secret files** (Done): (2026-12-10, Claude.) `services/src/services/secret_scan.rs`: the lines a commit adds (a new file's every line) are checked for the values of the project's and the global secret variables and the git tokens (their environments' too, 8 characters or more), and the secret settings of the plugins set up for the project (`plugins::commands::secret_settings_for`: a token saved in a plugin's own settings, named as that setting, read on this computer only), common token shapes (`SHAPES`: GitHub, GitLab, AWS, Azure, Stripe, Slack, Discord and Slack webhooks, Google, OpenAI, Anthropic, npm, SendGrid, private key blocks, connection strings with passwords; placeholders and documented examples left alone), and files that usually hold secrets (`.env`, keys, credentials files). The commit queue checks before every commit (`run_job`), so the Git Controller's commits, queued ones and Git Across Repos' are all stopped with "Possible secrets found…" and the findings on the job (`CommitJob.findings`), masked: a finding never carries the value, only a fingerprint (`hash`).
- **The Secrets tab: each finding with Use a Variable, Ignore File and Not a Secret** (Done): (2026-12-10, Claude.) `native/src/git_secrets.rs`, a Git Controller tab: **Check Now** checks the files included; each finding shows its file and line, what it is, its value masked and its line masked. **Use a Variable** (a dialog) drafts the line with the file's own environment read (`$env:NAME`, `process.env.NAME`, `${{ secrets.NAME }}`, …) or a `{NAME}` placeholder, the name chosen from the one suggested and the project's secret variables, and can keep the value as that secret variable; **Replace** writes it (`secrets_draft`, `secrets_fix`, which find the value again on this computer). **Ignore File** adds it to `.gitignore` and, for a file git tracks, always leaves it out of commits. **Not a Secret** keeps it in `.taskproxy/secret-check.json` by file and fingerprint, for the team.
- **Check the branch's history, and replace a value in every commit** (Done): (2026-12-10, Claude.) **Check History** on the Secrets tab looks through the branch's commits, pushed (its upstream, else every remote branch) and not yet pushed, each finding once at the commit it came in with (`secret_scan::history`, at most 2,000 commits). The steps for a pushed one are said: revoke it (a link to where, for a known kind), take it out of the files, tick it and **Replace in History** (asks first; `***REMOVED***` in every commit of every local branch and tag, the rewrite noted in `.git/taskproxy-rewrite.log` and held as the Maintenance tab's rewrites are), then Compact and Force Push from Maintenance.
